"""Offline JSONL runner tests with real capture files and a synthetic scanner session."""
import contextlib
import io
import json
import os
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import wave

from . import batch
from .cloud import xai
from .cloud.test_remote import Socket, reply
from ..hear import recorder, recordings, vad
from ..hear.test_vad import Scores
from ..core.engines import AFTER_STOP
from ..core.gates import CaptureOptions


class BatchTests(unittest.TestCase):
    pcm = b"\x01\x00" * (512 * 48)

    def setUp(self):
        state = tempfile.TemporaryDirectory()
        self.addCleanup(state.cleanup)
        self.enterContext(patch.dict(os.environ, {"XDG_STATE_HOME": state.name}))
        self.enterContext(patch.object(recorder.shutil, "which", return_value="fixture"))
        self.spawn = self.enterContext(patch.object(recorder.subprocess, "Popen", side_effect=self.recorder))
        self.peer = self.enterContext(patch.object(batch.socket, "socket")).return_value
        self.enterContext(patch.object(batch.select, "select", return_value=([0], [], [])))
        self.load = self.enterContext(patch.object(vad, "load_session", return_value=Scores([0] * 48)))
        self.provider = SimpleNamespace(TRIM_SILENCE=True, preflight=Mock(return_value="fixture"),
                                        transcribe_recording=Mock(return_value="speech"))
        self.output = io.StringIO()
        self.args = SimpleNamespace(socket="/unused", backend="pw-record", device=None,
                                    max_seconds=0, timeout=1, language="de")

    def recorder(self, command, *, stdout, **kwargs):
        stdout.write(self.pcm)
        stdout.flush()
        process = Mock()
        process.poll.return_value = None
        process.wait.side_effect = [subprocess.TimeoutExpired(command, 0.1), 0]
        process.send_signal.side_effect = process.terminate.side_effect = lambda *args: setattr(process.poll, "return_value", 0)
        self.process = process
        return process

    def events(self):
        return list(map(json.loads, self.output.getvalue().splitlines()))

    def drive(self, *commands):
        chunks = [(json.dumps({"command": command, "id": str(index)}) + "\n").encode()
                  for index, command in enumerate((*commands, "shutdown"))]
        with patch.object(batch.os, "read", side_effect=chunks), contextlib.redirect_stdout(self.output):
            self.assertEqual(batch.serve(self.args, self.provider), 0)
        return self.events()

    def archive(self):
        directory = recordings.recordings_dir()
        self.assertFalse(list(directory.glob("inprogress-*")))
        audio, = directory.glob("*.wav")
        with wave.open(str(audio), "rb") as source:
            self.assertEqual(source.readframes(source.getnframes()), self.pcm)
        return audio

    def test_drafts_are_opt_in_scoped_to_start_and_never_counted_as_speech(self):
        segment = dict(type="segment", id=1, state="pending", text="private draft")

        class Provider(batch.FollowingProvider):
            def preflight(self):
                pass

            def begin_capture(self, raw, *, updates=None):
                if updates:
                    updates(segment)

            def transcribe_recording(self, *args):
                return "spoken"

        commands = [dict(id="one", command="start", draft=True), dict(id="end1", command="stop"),
                    dict(id="two", command="start"), dict(id="end2", command="stop"),
                    dict(id="bye", command="shutdown")]
        data = b"".join((json.dumps(cmd)+"\n").encode() for cmd in commands)
        with patch.object(batch.os, "read", return_value=data), contextlib.redirect_stdout(self.output):
            self.assertEqual(batch.serve(self.args, Provider()), 0)
        messages = [json.loads(c.args[0]) for c in self.peer.sendall.call_args_list]
        self.assertEqual(messages[0], dict(label="draft", id="one", segment=segment))
        self.assertEqual([p["label"] for p in messages], ["draft", "speech", "speech"])
        self.assertEqual([e["emitted_segments"] for e in self.events() if e.get("type") == "completion"], [1, 2])
        self.assertNotIn("private draft", self.output.getvalue())

    def test_a_voice_take_says_whether_silence_is_measured_and_forwards_it(self):
        quiet = dict(type="quiet", ms=1536)
        measured = iter([True, False])
        seen = []

        class Provider(batch.FollowingProvider):
            def preflight(self):
                pass

            def quiet_evidence(self):
                return next(measured)

            def begin_capture(self, raw, *, updates=None, **voice):
                seen.append(voice)
                if voice.get("quiet"):
                    updates(quiet)

            def transcribe_recording(self, *args):
                return "spoken"

        starts = [dict(id="one", draft=True, voice=True, preview=True, hint="over"),
                  dict(id="two", voice=True, preview=True),  # Nowhere to send it without drafts.
                  dict(id="three", draft=True, voice=True, hint=7),
                  dict(id="four", draft=True, preview=True, hint="over")]
        commands = [cmd for start in starts for cmd in (dict(start, command="start"),
                                                         dict(id="end", command="stop"))]
        data = b"".join((json.dumps(cmd)+"\n").encode() for cmd in (*commands, dict(id="bye", command="shutdown")))
        with patch.object(batch.os, "read", return_value=data), contextlib.redirect_stdout(self.output):
            self.assertEqual(batch.serve(self.args, Provider()), 0)
        replies = {e["id"]: e for e in self.events() if e["state"] == "recording"}
        self.assertEqual(replies["one"], dict(state="recording", id="one", quiet=True, gated=False))
        self.assertEqual(replies["two"], dict(state="recording", id="two", quiet=False, gated=False))
        self.assertEqual(replies["three"], dict(state="recording", id="three", quiet=False, gated=False))
        self.assertEqual(replies["four"], dict(state="recording", id="four"))
        self.assertEqual(seen, [dict(voice=True, quiet=True, preview=True, hint="over"), {},
                                dict(voice=True, quiet=False, preview=False, hint=None), {}])
        messages = [json.loads(c.args[0]) for c in self.peer.sendall.call_args_list]
        self.assertEqual(messages[0], dict(label="draft", id="one", segment=quiet))
        self.assertEqual([p["label"] for p in messages], ["draft"] + ["speech"] * 4)
        self.assertEqual(self.events()[-2]["emitted_segments"], 4)

    def test_silence_skips_provider_and_preserves_original(self):
        events = self.drive("start", "stop")
        self.assertEqual(events[1:4], [{"state": "recording", "id": "0"},
                                       {"state": "transcribing", "id": "1"},
                                       {"state": "idle", "type": "completion", "emitted_segments": 0}])
        self.provider.transcribe_recording.assert_not_called()
        self.peer.sendall.assert_not_called()
        self.archive()

    def test_saved_capture_controls_apply_to_the_next_take_in_a_warm_worker(self):
        with tempfile.TemporaryDirectory() as root, patch.dict(
                os.environ, GRUVE_ENGINE_SETTINGS=root, GRUVE_ENGINE_ID="xai"):
            CaptureOptions("off", max_seconds=8, timeout=42).store("xai", AFTER_STOP, root)
            def first(*_):
                self.load.assert_not_called()
                CaptureOptions().store("xai", AFTER_STOP, root)
                return "one"
            self.provider.transcribe_recording.side_effect = first
            self.drive("start", "stop", "start", "stop")
            self.provider.transcribe_recording.assert_called_once()
            self.assertEqual(self.provider.transcribe_recording.call_args.args[1], 42)
            clip = json.loads(self.peer.sendall.call_args.args[0])["clip"]
            self.assertEqual(clip, {"ms": len(self.pcm) // 32, "peaks": [1] * 120})
            command = self.spawn.call_args_list[0].args[0]
            self.assertEqual(command[command.index("--sample-count")+1], str(8*16000))
            self.assertNotIn("--sample-count", self.spawn.call_args_list[1].args[0])
            self.load.assert_called_once()

    def test_level_gate_can_skip_upload_without_a_model(self):
        with tempfile.TemporaryDirectory() as root, patch.dict(
                os.environ, GRUVE_ENGINE_SETTINGS=root, GRUVE_ENGINE_ID="soniox"):
            CaptureOptions("off", floor_db=-48).store("soniox", AFTER_STOP, root)
            completed = self.drive("start", "stop")[3]
            self.assertIn("excluded all audio", completed["warning"])
            self.assertIn("saved locally", completed["warning"])
            self.load.assert_not_called()
            self.provider.transcribe_recording.assert_not_called()
            self.archive()

    def test_a_replaced_model_keeps_the_words_and_warns_on_completion(self):
        def transcribe(path, timeout, key, cleanup, language):
            cleanup.model_warning = "Soniox used stt-async-v6 instead of stt-async-v5"
            return "speech"
        self.provider.TRIM_SILENCE = False
        self.provider.transcribe_recording.side_effect = transcribe
        events = self.drive("start", "stop")
        self.assertEqual(events[3]["emitted_segments"], 1)
        self.assertEqual(events[3]["warning"], "Soniox used stt-async-v6 instead of stt-async-v5")
        self.peer.sendall.assert_called_once()

    def assert_uncut_with_warning(self, reason):
        events = self.drive("start", "stop")
        self.assertEqual(events[1:3], [{"state": "recording", "id": "0"}, {"state": "transcribing", "id": "1"}])
        self.assertEqual(events[3], {"state": "idle", "type": "completion", "emitted_segments": 1,
                                     "warning": f"silence not removed, sent the uncut recording: {reason}"})
        self.assertEqual(self.provider.transcribe_recording.call_args.args[0], self.archive())
        self.peer.sendall.assert_called_once()

    def test_failed_scan_sends_the_uncut_recording(self):
        self.load.return_value.run = Mock(side_effect=RuntimeError("model failure"))
        self.assert_uncut_with_warning("Silero VAD scan failed")

    def test_missing_model_sends_the_uncut_recording(self):
        self.load.side_effect = RuntimeError("missing VAD")
        self.assert_uncut_with_warning("missing VAD")

    def test_failed_scan_setup_sends_the_uncut_recording(self):
        with patch.object(vad, "SpeechScan", side_effect=RuntimeError("scan setup")):
            self.assert_uncut_with_warning("scan setup")

    def test_failed_trimming_sends_the_uncut_recording(self):
        self.load.return_value = Scores([1] + [0] * 46 + [1])
        with patch.object(vad.SpeechScan, "_copy", side_effect=OSError("disk full")):
            self.assert_uncut_with_warning("disk full")

    def test_provider_receives_prepared_audio_after_ack_and_cleans_after_completion(self):
        self.load.return_value = Scores([1] + [0] * 46 + [1])
        observed = []

        def transcribe(path, timeout, key, cleanup, language):
            observed.append((path, cleanup.workdir, timeout, key, language, self.events()[-1]))
            cleanup.callback(lambda: observed.append((self.events()[-1], path.exists())))
            return "  words  "

        self.provider.transcribe_recording.side_effect = transcribe
        self.drive("start", "stop")
        (path, workdir, timeout, key, language, ack), (completion, existed) = observed
        self.assertEqual((path.parent, timeout, key, language), (workdir, 1, "fixture", "de"))
        self.assertEqual(ack, {"state": "transcribing", "id": "1"})
        self.assertEqual(completion, {"state": "idle", "type": "completion", "emitted_segments": 1})
        self.assertTrue(existed)
        self.assertFalse(path.exists())
        self.peer.sendall.assert_called_once()
        self.assertEqual(json.loads(self.peer.sendall.call_args.args[0]),
                         {"text": "words", "start_ms": 0, "end_ms": 1536, "label": "speech"})
        self.archive()

    def test_local_engine_gets_a_head_start_at_pauses_but_nothing_is_delivered_before_stop(self):
        guesses = []

        def prepare(raw, spans, pauses):
            self.peer.sendall.assert_not_called()
            guesses.append((spans, pauses))

        self.provider.PREPARES, self.provider.on_segment, self.provider.prepare = True, None, prepare
        heard, pauses = [], []

        def transcribe(path, *args):
            pauses.append(self.provider.pauses)
            with wave.open(str(path), "rb") as audio:
                heard.append(audio.readframes(audio.getnframes()))
            return "words"

        self.provider.transcribe_recording.side_effect = transcribe
        # Speech, a pause, and nothing more: the guess is what is transcribed.
        self.load.return_value = Scores([1] * 20 + [0] * 28)
        self.drive("start", "stop")
        end = 20 * 512 + vad.PADDING
        self.assertEqual(guesses, [([(0, end)], [])])
        self.assertEqual(pauses, [[end]])
        self.assertEqual(heard, [self.pcm[:end * 2]])
        self.peer.sendall.assert_called_once()

    def test_speaking_again_abandons_the_guess(self):
        self.provider.PREPARES, self.provider.on_segment, self.provider.prepare = True, None, Mock()
        self.load.return_value = Scores([1] * 20 + [0] * 13 + [1] * 15)
        self.drive("start", "unknown", "stop")
        self.assertEqual([call.args[1] for call in self.provider.prepare.call_args_list],
                         [[(0, 20 * 512 + vad.PADDING)], None])

    def test_a_pause_that_ends_within_one_read_is_still_noticed(self):
        self.provider.PREPARES, self.provider.on_segment, self.provider.prepare = True, None, Mock()
        self.load.return_value = Scores([1] * 10 + [0] * 16 + [1] * 22)
        self.drive("start", "stop")
        end = 10 * 512 + vad.PADDING
        self.assertEqual([call.args[1:] for call in self.provider.prepare.call_args_list],
                         [([(0, end)], []), ([(0, end)], [end]), (None, [])])

    def test_preflight_failure_never_opens_microphone(self):
        self.provider.preflight.side_effect = RuntimeError("missing key")
        events = self.drive("start")
        self.assertEqual(events[1], {"state": "error", "id": "0", "error": "missing key"})
        self.spawn.assert_not_called()

    def test_microphone_opens_before_the_silence_detector_loads(self):
        self.load.side_effect = lambda: self.spawn.assert_called_once() or Scores([0] * 48)
        events = self.drive("start", "stop")
        self.load.assert_called_once()
        self.assertNotIn("warning", events[-1])

    def test_begin_failure_finalizes_without_transcribing(self):
        self.provider.TRIM_SILENCE = False
        self.provider.begin_capture = Mock(side_effect=RuntimeError("begin failed"))
        events = self.drive("start")
        self.assertEqual(events[1], {"state": "error", "id": "0", "error": "begin failed"})
        self.load.assert_not_called()
        self.provider.transcribe_recording.assert_not_called()
        self.archive()

    def test_shutdown_discards_unfinished_capture(self):
        events = self.drive("start")
        self.assertEqual(events[-1], {"state": "stopped", "id": "1"})
        self.process.terminate.assert_called_once()
        self.assertFalse(list(recordings.recordings_dir().iterdir()))

    def test_losing_the_controller_keeps_the_recording(self):
        start = b'{"command":"start","id":"0"}\n'
        for lost in (b"", KeyboardInterrupt):
            with (self.subTest(lost), patch.object(batch.os, "read", side_effect=[start, lost]),
                  contextlib.redirect_stdout(self.output),
                  contextlib.suppress(KeyboardInterrupt)):
                batch.serve(self.args, self.provider)
            self.process.terminate.assert_called_once()
            raw, = recordings.recordings_dir().glob("inprogress-*/capture.pcm")
            self.assertEqual(raw.read_bytes(), self.pcm)
            raw.unlink()
            raw.parent.rmdir()

    def test_stop_reports_a_recorder_that_had_already_exited(self):
        def dying(command, **kwargs):
            process = self.recorder(command, **kwargs)
            process.poll.side_effect = [None, 0, 0, 0]  # Alive when polled, dead at the stop.
            return process
        self.spawn.side_effect = dying
        self.assertIn({"state": "transcribing", "id": "1", "ended": True}, self.drive("start", "stop"))

    def test_natural_end_with_a_lost_controller_keeps_the_recording(self):
        def dead(command, **kwargs):
            process = self.recorder(command, **kwargs)
            process.poll.return_value = 0
            return process
        self.spawn.side_effect = dead

        def emit(state, *args, **kwargs):
            if state not in ("idle", "recording"):
                raise BrokenPipeError
        with (patch.object(batch, "emit", side_effect=emit), self.assertRaises(BrokenPipeError),
              patch.object(batch.os, "read", side_effect=[b'{"command":"start","id":"0"}\n'])):
            batch.serve(self.args, self.provider)
        raw, = recordings.recordings_dir().glob("inprogress-*/capture.pcm")
        self.assertEqual(raw.read_bytes(), self.pcm)

    def test_failed_pinning_reports_archived_original(self):
        self.provider.TRIM_SILENCE = False
        self.provider.transcribe_recording.side_effect = RuntimeError("upload failed")
        with patch.object(recordings, "retain_failed_audio", side_effect=OSError("disk full")):
            events = self.drive("start", "stop")
        self.assertEqual(events[3]["error"], f"upload failed; recording retained at {self.archive()}")

    def test_finalize_failure_is_stop_error_and_preserves_raw(self):
        with patch.object(batch.os, "replace", side_effect=OSError("disk full")):
            events = self.drive("start", "stop")
        raw, = recordings.recordings_dir().glob("inprogress-*/capture.pcm")
        self.assertEqual(raw.read_bytes(), self.pcm)
        self.assertEqual(events[2], {"state": "error", "id": "1", "error": f"disk full; recording retained at {raw}"})
        self.assertFalse(any(event.get("type") == "completion" for event in events))

    def test_interrupted_stop_preserves_raw(self):
        capture = recorder.Capture("pw-record", None, None)
        with patch.object(batch.os, "replace", side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt):
                capture.stop()
        capture.close()
        self.assertEqual(capture.raw.read_bytes(), self.pcm)

    def test_recording_sent_to_xai_twice_is_delivered_once(self):
        sockets = [Socket(ConnectionResetError()), Socket(reply({"text": "delete one line"}))]
        opened = iter(sockets)
        self.provider.TRIM_SILENCE = False
        self.provider.transcribe_recording = lambda path, timeout, *_: xai.transcribe_with_retry(path, "bearer", timeout)
        with (patch.object(xai.http.client.HTTPSConnection, "connect", autospec=True,
                           side_effect=lambda connection: setattr(connection, "sock", next(opened))),
              patch("time.sleep"), contextlib.redirect_stderr(io.StringIO())):
            events = self.drive("start", "stop")
        for sock in sockets:  # The first was complete, so xAI may have accepted it.
            self.assertIn(self.pcm, sock.parse()[2])
        self.peer.sendall.assert_called_once()
        self.assertEqual(json.loads(self.peer.sendall.call_args.args[0])["text"], "delete one line")
        self.assertEqual([event for event in events if event.get("type") == "completion"],
                         [{"state": "idle", "type": "completion", "emitted_segments": 1}])

    def test_interrupted_start_preserves_raw(self):
        def flush():
            raw, = recordings.recordings_dir().glob("inprogress-*/capture.pcm")
            raw.write_bytes(expected)
            self.process.poll.return_value = 0
        expected = self.pcm
        for pcm, late in ((self.pcm, False), (b"", True), (b"", False)):
            with self.subTest(recorded=len(pcm), late=late), patch.object(self, "pcm", pcm):
                def interrupted(command, **kwargs):
                    process = self.recorder(command, **kwargs)
                    process.wait.side_effect = [KeyboardInterrupt, 0]
                    if late:
                        process.terminate.side_effect = flush
                    return process
                self.spawn.side_effect = interrupted
                with self.assertRaises(KeyboardInterrupt):
                    recorder.Capture("pw-record", None, None)
                self.process.terminate.assert_called_once()
                kept = list(recordings.recordings_dir().glob("inprogress-*"))
                self.assertEqual(len(kept), int(bool(pcm or late)))  # Nothing is left of an empty one.
                for directory in kept:
                    self.assertEqual((directory/"capture.pcm").read_bytes(), expected)
                    recorder.shutil.rmtree(directory)

    def test_nonzero_cap_does_not_retry_failed_finalization(self):
        capture = recorder.Capture("pw-record", None, 1)
        self.process.poll.return_value = 7
        with patch.object(batch.os, "replace", side_effect=OSError("disk full")) as replace:
            with self.assertRaises(RuntimeError) as caught:
                capture.stop()
        capture.close()
        replace.assert_called_once()
        self.assertIn(str(capture.raw), str(caught.exception))
        self.assertEqual(capture.raw.read_bytes(), self.pcm)

    def test_post_commit_failure_closes_reader_before_pinning(self):
        scans = []

        class Scan(vad.SpeechScan):
            def __init__(self, raw, session):
                super().__init__(raw, session)
                scans.append(self)

        reader_closed = []

        def pin(audio):
            reader_closed.append(scans[0].reader.closed)
            raise OSError("disk full")

        with (
            patch.object(vad, "SpeechScan", Scan),
            patch.object(recordings, "prune_recordings", side_effect=OSError("prune failed")),
            patch.object(recordings, "retain_failed_audio", side_effect=pin),
        ):
            events = self.drive("start", "stop")
        self.assertEqual(reader_closed, [True])
        self.assertEqual(events[2], {"state": "error", "id": "1",
                                     "error": f"prune failed; recording retained at {self.archive()}"})

    def test_cleanup_failure_does_not_duplicate_reply_or_leak_key(self):
        self.provider.TRIM_SILENCE = False
        self.provider.preflight.side_effect = ["first-key", "second-key"]
        seen = []

        def transcribe(path, timeout, key, cleanup, language):
            seen.append(key)
            cleanup.callback(Mock(side_effect=RuntimeError(key)))
            return "words"

        self.provider.transcribe_recording.side_effect = transcribe
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            events = self.drive("start", "stop", "start", "stop")
        self.assertEqual(seen, ["first-key", "second-key"])
        self.assertEqual([event["state"] for event in events],
                         ["idle", "recording", "transcribing", "idle", "recording", "transcribing", "idle", "stopped"])
        self.assertEqual(events[-2]["emitted_segments"], 2)
        self.assertEqual(self.peer.sendall.call_count, 2)
        self.assertNotIn("-key", stderr.getvalue() + self.output.getvalue())

    def test_parameterized_provider_receives_language_and_closes_on_exit(self):
        factory = Mock()
        argv = ["engine", "--socket", "/unused", "--model", "model", "--language", "es"]
        with (
            patch.object(batch.sys, "argv", argv),
            patch.object(batch.signal, "signal"),
            patch.object(batch, "serve", return_value=0) as serve,
        ):
            self.assertEqual(batch.main(factory, models=("model",)), 0)
        factory.assert_called_once_with("model", "es")
        self.assertEqual(serve.call_args.args[0].language, "es")
        self.assertIs(serve.call_args.args[1], factory.return_value)
        factory.return_value.close.assert_called_once_with()
