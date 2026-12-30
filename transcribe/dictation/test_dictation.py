import asyncio
import contextlib
import io
from itertools import permutations
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import wave

from .__main__ import CUTTER, dictate
from .compose import Draft
from .preview import Preview


class Composition(unittest.TestCase):
    def test_every_response_order_keeps_the_complete_word(self):
        for order in permutations([1, 2, 3]):
            events = []
            draft = Draft(events.append)
            words = ["Look for the yel", "for the yellow submarine at sea", "at sea today."]
            for index in (1, 2, 3):
                draft.heard({"id": index, "from": index * 80000, "to": index * 80000 + 118400, "state": "pending"})
            for index in order:
                draft.answer(index, words[index - 1])
            draft.finish()
            self.assertEqual(draft.transcript(), "Look for the yellow submarine at sea today.")
            self.assertEqual(events[-1], {"type": "done"})
            self.assertEqual(events.count({"type": "done"}), 1)

    def test_equal_matches_keep_the_extra_digit(self):
        for order in ([1, 2], [2, 1]):
            draft = Draft(lambda event: None)
            for i in (1, 2):
                draft.heard({"id": i, "from": i * 80000, "to": i * 80000 + 118400, "state": "pending"})
            for i in order:
                draft.answer(i, ["dial five five five", "five five five five two"][i - 1])
            self.assertEqual(draft.transcript(), "dial five five five five two")

    def test_deliberate_repetition_at_a_pause(self):
        draft = Draft(lambda event: None)
        for i in (1, 2):
            draft.heard({"id": i, "from": i * 80000, "to": i * 80000 + 82048, "state": "pending"})
            draft.answer(i, "yes")
        self.assertEqual(draft.transcript(), "yes yes")


@unittest.skipUnless(CUTTER.is_file(), "build hear/segments in release mode for capture tests")
class Capture(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name)
        self.options = SimpleNamespace(
            soft=5, hard=5, realtime=False, events=False,
            wav=CUTTER.parents[3] / "listener/fixtures/known/jfk.wav")
        self.events = []
        self.stdout = io.StringIO()

    async def record(self, request):
        with contextlib.redirect_stdout(self.stdout):
            await asyncio.wait_for(dictate(self.options, self.path, asyncio.Event(),
                                           self.events.append, request), 5)

    async def test_level_based_pauses_do_not_need_an_earshot_onset(self):
        self.options.pause_db = -45
        self.options.wav = self.path / "tone.wav"
        quiet = bytes(16000)
        audible = (b"\x00\x10\x00\xf0" * 4000)
        with wave.open(str(self.options.wav), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            output.writeframes(quiet + audible + quiet + audible + quiet)

        async def request(options, path, accept):
            accept(path.stem)

        await self.record(request)
        self.assertEqual(len([e for e in self.events if e.get("state") == "pending"]), 2)

    async def test_a_voice_take_counts_silence_in_samples_and_marks_a_lost_segment(self):
        def tone(frames):
            return b"\x00\x10\x00\xf0" * (128 * frames)

        def silence(frames):
            return bytes(512 * frames)

        self.options.pause_db = -45
        self.options.wav = self.path / "tone.wav"
        self.options.voice = self.events.append
        self.options.quiet = True
        with wave.open(str(self.options.wav), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            # Two phrases. One 16 ms click between them opens no segment.
            output.writeframes(silence(20) + tone(30) + silence(100) + tone(1) + silence(50)
                               + tone(30) + silence(130))

        async def request(options, path, accept):
            if path.stem == "2":
                raise TimeoutError()
            accept("")

        with self.assertRaisesRegex(RuntimeError, "Incomplete"):
            await self.record(request)
        steps = list(range(192, 1921, 192))
        self.assertEqual([e["ms"] for e in self.events if e["type"] == "quiet"],
                         [192, 0, *steps[:8], 0, *steps[:4], 0, *steps])
        self.assertGreaterEqual(steps[7], 1500)
        # Speech withdraws the silence before its segment is announced.
        order = [(e["type"], e.get("ms"), e.get("id")) for e in self.events]
        self.assertLess(order.index(("quiet", 0, None)), order.index(("segment", None, 1)))
        cuts = [e for e in self.events if e.get("state") == "pending" and "failed" not in e]
        self.assertEqual([e["id"] for e in cuts], [1, 2])
        # No words is an answer. No answer is marked, so nothing waits for it.
        self.assertIn(dict(cuts[0], state="text"), self.events)
        self.assertEqual([e for e in self.events if e.get("failed")], [dict(cuts[1], failed=True)])

    async def test_measured_silence_is_only_reported_when_asked_for(self):
        self.options.pause_db = -45
        self.options.wav = self.path / "tone.wav"
        self.options.voice = self.events.append  # The cutter is too old to count.
        with wave.open(str(self.options.wav), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            output.writeframes(bytes(16000) + b"\x00\x10\x00\xf0" * 4000 + bytes(64000))

        async def request(options, path, accept):
            accept("word")

        await self.record(request)
        self.assertEqual({e["type"] for e in self.events}, {"segment", "done"})

    async def test_stop_retains_the_last_partial_frame_and_parallel_answers(self):
        second = asyncio.Event()
        async def request(options, path, accept):
            if path.stem == "1":
                await second.wait()
            else:
                second.set()
            accept(path.stem)

        await self.record(request)
        cuts = [e for e in self.events if e.get("state") == "pending"]
        self.assertGreaterEqual(len(cuts), 2)
        self.assertIn(2048, [a["to"] - b["from"] for a, b in zip(cuts, cuts[1:])])
        self.assertEqual(self.stdout.getvalue(), " ".join(str(e["id"]) for e in cuts) + "\n")
        with wave.open(str(self.options.wav)) as original:
            self.assertEqual(cuts[-1]["to"], original.getnframes())
            for event in cuts:
                length = event["to"] - event["from"]
                self.assertLessEqual(length, 80000)
                original.setpos(event["from"])
                with wave.open(str(self.path / f"{event['id']}.wav")) as batch:
                    self.assertEqual(batch.readframes(length), original.readframes(length))

    async def test_failure_keeps_audio_and_suppresses_incomplete_submission(self):
        async def request(options, path, accept):
            if path.stem == "1":
                raise TimeoutError()
            accept("later")

        with self.assertRaisesRegex(RuntimeError, "Incomplete"):
            await self.record(request)
        self.assertTrue((self.path / "1.wav").is_file())
        self.assertEqual(self.stdout.getvalue(), "")

        self.assertIn("later", (self.path / "recovery.json").read_text())

    async def test_truncated_file_closes_preview_without_submitting(self):
        broken = self.path / "truncated.wav"
        broken.write_bytes(self.options.wav.read_bytes()[:-1000])
        self.options.wav = broken

        async def request(options, path, accept):
            accept("good")

        with self.assertRaisesRegex(ValueError, "Truncated"):
            await self.record(request)
        self.assertTrue(any(e.get("state") == "text" for e in self.events))
        self.assertEqual(self.events[-1], {"type": "done"})
        self.assertEqual(self.events.count({"type": "done"}), 1)
        preview = Preview(lambda line: None)
        for entry in self.events:
            preview.update(entry)
        with self.assertRaises(ValueError):
            preview.transcript()
        self.assertEqual(self.stdout.getvalue(), "")

    async def test_silence_never_submits(self):
        self.options.wav = self.path / "silence.wav"
        with wave.open(str(self.options.wav), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", ""))
            output.writeframes(bytes(32000 * 90))
        await self.record(self.fail)
        self.assertEqual(self.events, [{"type": "done"}])
