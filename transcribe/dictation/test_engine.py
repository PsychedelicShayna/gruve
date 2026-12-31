"""An explicit stop must include the last PCM write, with no second recorder."""
import asyncio
import contextlib
import os
import subprocess
import sys
from pathlib import Path
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import wave

from . import engine
from .compose import MissingSegments
from .__main__ import CUTTER
from .. import follow
from ..follow import Follower
from .. import batch
from ...hear import recorder, vad
from ...hear.test_vad import Scores
from ...core.segmentation import Segmentation
from ...core.gates import CaptureOptions
from ...core.process import remember


class GrowingFile(unittest.TestCase):
    def setUp(self):
        root = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(patch.dict(os.environ, XDG_CONFIG_HOME=root, XDG_STATE_HOME=root))
        self.raw = Path(root) / "capture.pcm"
        self.raw.touch()

    def test_drain_the_final_write_even_after_the_archive_unlinks_pcm(self):
        first = threading.Event()
        data = bytearray()

        async def work(session, emit):
            async for part in session.audio():
                data.extend(part)
                first.set()
            return "all words"

        session = Follower(self.raw, work, overlay=False)
        with self.raw.open("ab", buffering=0) as recorder:
            recorder.write(b'a' * 32)
            self.assertTrue(first.wait(2))
            recorder.write(b'b' * 90001)
        self.raw.unlink()
        self.assertEqual(session.finish(2), "all words")
        self.assertEqual(data, b'a' * 32 + b'b' * 90001)
        session.thread.join(2)
        self.assertFalse(session.thread.is_alive())
        self.assertTrue(session.source.closed)

    def test_cancel_discards_and_terminates_a_reader_even_during_startup(self):
        async def blocked(session, emit):
            await asyncio.Event().wait()

        for timeout in (True, False):
            session = Follower(self.raw, blocked, overlay=False)
            if timeout:
                with self.assertRaises(TimeoutError):
                    session.finish(0.025)
            else:
                session.cancel()
            session.thread.join(2)
            self.assertFalse(session.thread.is_alive())
            self.assertTrue(session.source.closed)
            self.assertIsNone(session.text)

    def test_a_voice_take_keeps_the_window_and_only_its_controller_hears_silence(self):
        segment = {"type": "segment", "id": 1, "from": 0, "to": 1, "state": "pending", "text": ""}
        quiet = dict(type="quiet", ms=1536)

        async def work(session, emit):
            emit(segment)
            if session.quiet:
                session.voice(quiet)
            return "words"

        def take(**options):
            shown, sent = [], []
            window = SimpleNamespace(update=shown.append, instruct=Mock())
            with patch.object(follow, "window", return_value=contextlib.nullcontext(window)) as opened:
                session = Follower(self.raw, work, updates=sent.append, **options)
                self.assertEqual(session.finish(2), "words")
                session.thread.join(2)
            return shown, sent, window.instruct.call_args, opened.called

        voice = dict(voice=True, quiet=True)
        self.assertEqual(take(overlay=True, preview=True, hint="over", **voice),
                         ([segment], [segment, quiet], unittest.mock.call("over"), True))
        # The words are hidden, or the live editor has the screen.
        self.assertEqual(take(overlay=False, preview=True, hint="over", **voice),
                         ([], [segment, quiet], None, False))
        self.assertEqual(take(overlay=True, **voice), ([], [segment, quiet], None, False))
        # An older cutter measures nothing. The take goes on without it.
        self.assertEqual(take(overlay=True, voice=True, preview=True), ([segment], [segment], None, True))
        # Without a voice take, drafts stay as they were.
        self.assertEqual(take(overlay=True, quiet=True, preview=True, hint="over"), ([], [segment], None, False))

    def test_early_result_does_not_wait_for_cleanup(self):
        async def work(session, emit):
            await session.stop.wait()
            session.ready("all done")
            await asyncio.Event().wait()

        session = Follower(self.raw, work, overlay=False)
        self.assertEqual(session.finish(2), "all done")
        session.cancel()
        session.thread.join(2)
        self.assertFalse(session.thread.is_alive())

    def test_saved_timing_is_per_provider_validated_and_overridable(self):
        custom = Segmentation(8, 13, False)
        custom.store("soniox")
        self.assertEqual(Segmentation.read("soniox"), custom)
        self.assertEqual(Segmentation.read("xai"), Segmentation())
        with patch.object(engine.job, "preflight"), patch.object(engine.dictation, "CUTTER", Path(sys.executable)):
            provider = engine.Segments("soniox", soft=5)
            provider.preflight()
            self.assertEqual(provider.settings, Segmentation(5, 13, False))
            self.assertFalse(provider.SPEECH_ONLY)
            Segmentation().store("soniox")
            provider.preflight()
            self.assertEqual(provider.settings, Segmentation(5, 10))
        for args in ((0, 5), (4, 4), (8, 7), (8, 31), (True, 10), (6, 10, 1)):
            with self.assertRaises(ValueError):
                Segmentation(*args)
        with self.assertRaises(ValueError):
            Segmentation.read("../escape")

    @unittest.skipUnless(CUTTER.is_file(), "build the GRUVE cutter for PCM tests")
    def test_service_runs_the_cutter_against_the_archive_and_joins_in_order(self):
        with wave.open(str(CUTTER.parents[3] / "listener/fixtures/known/jfk.wav")) as audio:
            self.raw.write_bytes(audio.readframes(audio.getnframes()))
        seen = []

        class Workers:
            def __init__(self, options):
                self.options = options

            async def __aenter__(self):
                return self

            async def __aexit__(self, *_):
                pass

            async def recognize(self, options, path, accept):
                seen.append((options.provider, options.model))
                if path.stem == "1":
                    await asyncio.sleep(0.04)
                accept(path.stem)

        with patch.object(engine.job, "preflight"), patch.object(engine.dictation, "Workers", Workers):
            selected = engine.Segments("assemblyai", "en", 5, 5, "universal-2")
            selected.preflight()
            selected.begin_capture(self.raw)
            text = selected.transcribe_recording(self.raw, 5, "fixture", SimpleNamespace(), "en")
        self.assertGreaterEqual(len(seen), 2)
        self.assertEqual(set(seen), {("assemblyai", "universal-2")})
        self.assertEqual(text, " ".join(str(i) for i in range(1, 1 + len(seen))))

    def test_partial_failure_retries_whole_recording_on_exact_original_model(self):
        selected = engine.Segments("soniox", model="stt-async-v5")
        worker = Mock(spec=["transcribe_recording"])
        worker.transcribe_recording.return_value = "whole"
        selected.session = Mock(warnings=[], **{"finish.side_effect": MissingSegments("missing segment")})
        with patch.object(engine.job, "recognizer", return_value=worker) as load:
            with contextlib.ExitStack() as cleanup:
                self.assertEqual(selected.transcribe_recording(self.raw, 20, "key", cleanup, "en"), "whole")
                self.assertIn("whole recording", cleanup.model_warning)
            load.assert_called_once_with("soniox", "stt-async-v5", "en")
            worker.transcribe_recording.assert_called_once_with(self.raw, 20, "key", cleanup, "en")
        self.assertIsNone(selected.session)

    def test_missing_or_non_executable_cutter_fails_before_capture_or_provider(self):
        with patch.object(engine.job, "preflight") as sign_in, patch.object(batch, "Capture") as capture:
            for path in (self.raw, self.raw.with_name("absent")):
                with patch.object(engine.dictation, "CUTTER", path), self.assertRaisesRegex(RuntimeError, "gruve-segments"):
                    batch.Recording(SimpleNamespace(), engine.Segments("soniox"))
            sign_in.assert_not_called()
            capture.assert_not_called()

    def test_cli_merges_each_override_with_saved_settings(self):
        for saved, argument, want in ((Segmentation(8, 20), ["--soft", "12"], Segmentation(12, 20)),
                                      (Segmentation(4, 12), ["--hard", "5"], Segmentation(4, 5))):
            saved.store("soniox")
            with patch.object(sys, "argv", ["engine", "--provider", "soniox", *argument]), \
                    patch.object(batch, "main") as main, patch.object(engine.job, "preflight"), \
                    patch.object(engine.dictation, "CUTTER", Path(sys.executable)):
                engine.main()
                provider = main.call_args.args[0]
                provider.preflight()
                self.assertEqual(provider.settings, want)

    def test_warn_for_near_floor_gaps_but_allow_ordinary_pauses(self):
        spans = [{"from": 0, "to": 1000}, {"from": 4000, "to": 4500}]
        for level, expected in ((0, 0), (200, 3000)):
            self.raw.write_bytes(level.to_bytes(2, "little") * 4500)
            with self.raw.open("rb") as source:
                source.seek(0, 2)
                self.assertEqual(engine._skipped_sound(source, spans, -40), expected)
                self.assertEqual(source.tell(), 9000)
        self.raw.write_bytes(bytes(240000))
        spans = [{"from": i * 2500, "to": i * 2500 + 700} for i in range(45)]
        with self.raw.open("rb") as source:
            source.seek(0, 2)
            with patch.object(engine.os, "pread", wraps=os.pread) as read:
                self.assertEqual(engine._skipped_sound(source, spans, -40), 0)
                self.assertEqual(read.call_count, 128)
        for count in (10, 160):
            spans = [{"from": i * 17000, "to": i * 17000 + 1000} for i in range(count)]
            self.raw.write_bytes(bytes(2 * spans[-1]["to"]) + b"\xc8\x00" * 16000)
            with self.raw.open("rb") as source:
                source.seek(0, 2)
                self.assertEqual(engine._skipped_sound(source, spans, -40), 16000 * count)

    def test_only_a_matching_cutter_promises_measured_silence(self):
        self.assertFalse(follow.FollowingProvider().quiet_evidence())
        for features, measured in ((b"detect-v1 level-db\n", False), (b"detect-v1 level-db quiet\n", True)):
            reply = SimpleNamespace(returncode=0, stdout=features)
            with patch.object(engine.subprocess, "run", return_value=reply):
                self.assertIs(engine.Segments("soniox").quiet_evidence(), measured)
        with patch.object(engine.subprocess, "run", side_effect=OSError):
            self.assertIs(engine.Segments("soniox").quiet_evidence(), False)

    def test_an_old_cutter_cannot_silently_ignore_level_pauses(self):
        Segmentation(pause_db=-40).store("soniox")
        with patch.object(engine.dictation, "CUTTER", Path(sys.executable)), \
                patch.object(engine.subprocess, "run", return_value=SimpleNamespace(returncode=1)), \
                patch.object(engine.job, "preflight") as sign_in, \
                self.assertRaisesRegex(RuntimeError, "Rebuild"):
            engine.Segments("soniox").preflight()
        sign_in.assert_not_called()

    @unittest.skipUnless(CUTTER.is_file(), "build the GRUVE cutter for PCM tests")
    def test_strict_gate_keeps_the_original_separate_from_recognition(self):
        quiet = b"\x03\x00" * (16000 * 6)
        loud = b"\x00\x10\x00\xf0" * 8000
        commands = []

        class Workers:
            def __init__(self, options):
                pass
            async def __aenter__(self):
                return self
            async def __aexit__(self, *_):
                pass
            async def recognize(self, options, path, accept):
                commands.append(path.stat().st_size)
                accept("heard")

        popen = subprocess.Popen
        def fake(command, *args, **kwargs):
            if command[0] == "pw-record":
                return popen([sys.executable, "-c",
                              "import sys;sys.stdout.buffer.write(open(sys.argv[1],'rb').read())",
                              str(self.raw)], *args, **kwargs)
            return popen(command, *args, **kwargs)

        for signal, floor, expected, count in ((quiet, -40, "all audio", 0),
                                               (quiet+loud, -40, None, 1),
                                               (quiet+loud, -10, "pause floor", 0)):
            with self.subTest(floor=floor, warning=expected), \
                    patch.object(engine.job, "preflight"), patch.object(engine.job, "recognizer") as retry, \
                    patch.object(engine.dictation, "Workers", Workers), patch.object(recorder.shutil, "which", return_value="fixture"), \
                    patch.object(recorder.subprocess, "Popen", side_effect=fake):
                commands.clear()
                self.raw.write_bytes(signal)
                Segmentation(capture=CaptureOptions("off", floor_db=-45), pause_db=floor).store("soniox")
                provider = engine.Segments("soniox")
                take = batch.Recording(SimpleNamespace(backend="pw-record", device=None, max_seconds=0), provider)
                try:
                    take.capture.process.wait(timeout=5)
                    gated, _ = take.stop()
                    archive = take.capture.final_path
                    self.assertEqual(archive.stat().st_mode & 0o777, 0o600)
                    with wave.open(str(archive), "rb") as source:
                        self.assertEqual(source.readframes(source.getnframes()), signal)
                    if signal == quiet:
                        self.assertIsNone(gated)
                        self.assertIn(expected, take.capture.gate_warning)
                    else:
                        self.assertNotEqual(gated, archive)
                        with wave.open(str(gated), "rb") as source:
                            accepted = source.readframes(source.getnframes())
                            self.assertLess(len(accepted), len(signal))
                            self.assertTrue(accepted.endswith(loud))
                        provider.transcribe_recording(gated, 4, "fixture", take.cleanup, "en")
                        if expected:
                            self.assertIn(expected, take.cleanup.model_warning)
                        else:
                            self.assertFalse(getattr(take.cleanup, "model_warning", None))
                            with patch.object(provider, "finish", side_effect=MissingSegments("retry")):
                                provider.transcribe_recording(gated, 4, "fixture", take.cleanup, "en")
                            fallback = retry.return_value.transcribe_recording.call_args.args[0]
                            self.assertEqual(fallback, gated)
                            self.assertNotEqual(fallback, archive)
                    self.assertEqual(len(commands), count)
                    if expected:
                        retry.assert_not_called()
                finally:
                    take.close()
                self.assertFalse(take.capture.workdir.exists())
                self.assertTrue(archive.exists())

    def test_cancel_during_final_wait_stops_queued_work_before_retry(self):
        for cause in ("timeout", "interrupt"):
            started, ended = [], []
            active = threading.Event()

            async def capture(options, folder, draft, stop, submit):
                for number in range(1, 6):
                    draft.heard({"id": number, "from": 0, "to": 1, "state": "pending"})
                    submit(number)

            async def request(options, path, accept):
                started.append(path.stem)
                active.set()
                try:
                    await asyncio.Event().wait()
                finally:
                    ended.append(path.stem)

            async def work(session, emit):
                return await engine.dictation.dictate(SimpleNamespace(events=True, provider="local"),
                                                      directory, session.stop, emit, request)

            with tempfile.TemporaryDirectory() as root, patch.object(engine.dictation, "capture", capture), \
                    patch.object(engine.job, "recognizer") as retry:
                directory = Path(root)
                selected = engine.Segments("local", model="whisper-small")
                session = selected.session = Follower(self.raw, work, overlay=False)
                self.assertTrue(active.wait(2))
                with contextlib.ExitStack() as stack:
                    if cause == "interrupt":
                        stack.enter_context(patch.object(session.done, "wait", side_effect=KeyboardInterrupt))
                    with self.assertRaises(TimeoutError if cause == "timeout" else KeyboardInterrupt):
                        selected.transcribe_recording(self.raw, 0.05, None, stack, "en")
                self.assertFalse(session.thread.is_alive())
                self.assertEqual(started, ["1"])
                self.assertEqual(started, ended)
                self.assertIsNone(session.text)
                retry.assert_not_called()

    def test_retry_pause_suspends_the_deadline(self):
        async def slow(session, emit):
            await session.stop.wait()
            await asyncio.sleep(0.08)
            return "ready"
        session = Follower(self.raw, slow, overlay=False)
        self.assertEqual(session.finish(0.02, lambda: True), "ready")
        session.thread.join(1)

    @unittest.skipUnless(CUTTER.is_file(), "build the GRUVE cutter for PCM tests")
    def test_missing_or_failing_gate_keeps_silence_local_and_warns(self):
        class IdleWorker:
            def __init__(self, options):
                pass
            async def __aenter__(self):
                return self
            async def __aexit__(self, *_):
                pass
            async def recognize(self, options, path, accept):
                raise AssertionError("silence reached the recognizer")

        # Keep real file descriptors and the actual cutter. Only substitute the
        # recorder constructor and the provider at the edges.
        popen = subprocess.Popen
        def fake(command, *args, **kwargs):
            if command[0] == "pw-record":
                return popen([sys.executable, "-c", "import os;os.write(1,bytes(32000))"], *args, **kwargs)
            return popen(command, *args, **kwargs)

        for error, scores, warning in ((RuntimeError, None, "unavailable"), (None, Scores([0, 0]), "stopped")):
            with patch.object(vad, "load_session", side_effect=error, return_value=scores), \
                    patch.object(engine.job, "preflight"), patch.object(engine.job, "recognizer") as retry, \
                    patch.object(engine.dictation, "Workers", IdleWorker), patch.object(recorder.shutil, "which", return_value="fixture"), \
                    patch.object(recorder.subprocess, "Popen", side_effect=fake):
                provider = engine.Segments("soniox")
                take = batch.Recording(SimpleNamespace(backend="pw-record", device=None, max_seconds=0), provider)
                try:
                    take.capture.process.wait(timeout=3)
                    path, _ = take.stop()
                    self.assertIn(warning, take.capture.gate_warning)
                    self.assertEqual(provider.transcribe_recording(path, 5, "fixture", take.cleanup, "en"), "")
                    retry.assert_not_called()
                finally:
                    take.close()


class ProcessOwnership(unittest.IsolatedAsyncioTestCase):
    async def test_newly_freed_slot_never_starts_another_request_during_cancellation(self):
        for provider, limit in (("local", 1), ("soniox", 4)):
            active, release = asyncio.Event(), asyncio.Event()
            started = []

            async def capture(options, folder, draft, stop, submit):
                for i in range(1, 7):
                    draft.heard({"id": i, "from": 0, "to": i, "state": "pending"})
                    submit(i)

            async def request(options, path, accept):
                started.append(path.stem)
                if len(started) == limit:
                    active.set()
                await release.wait()
                accept("word")

            with tempfile.TemporaryDirectory() as root, patch.object(engine.dictation, "capture", capture):
                owner = asyncio.create_task(engine.dictation.dictate(
                    SimpleNamespace(provider=provider, events=True), Path(root), asyncio.Event(),
                    lambda event: None, request))
                await asyncio.wait_for(active.wait(), 1)
                # Queue the active workers' wakeups before cancelling gather.
                release.set()
                owner.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await owner
                self.assertEqual(len(started), limit)

    async def test_terminate_closes_the_native_child_as_well_as_the_job(self):
        # The native stand-in inherits stdout. Killing just its parent leaves
        # that descriptor open and would keep the reader waiting.
        child = "import time; print('child active', flush=True); time.sleep(5)"
        parent = "import subprocess, sys; subprocess.run([sys.executable, '-c', sys.argv[1]])"
        process = remember(await asyncio.create_subprocess_exec(
            sys.executable, "-c", parent, child, stdout=asyncio.subprocess.PIPE, start_new_session=True))
        try:
            self.assertEqual(await asyncio.wait_for(process.stdout.readline(), 2), b"child active\n")
        finally:
            await asyncio.wait_for(engine.dictation.terminate(process), 2)
        self.assertEqual(await asyncio.wait_for(process.stdout.read(), 1), b"")
