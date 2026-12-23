"""Recorder completion is audio to finalize, not a reason to delete it."""
import contextlib
import io
import json
import os
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import wave

from . import compress, xai
from .. import batch
from ...hear import recorder


class CaptureCapTests(unittest.TestCase):
    def setUp(self):
        # Finalized recordings persist under XDG_STATE_HOME; never touch the real one.
        state = tempfile.TemporaryDirectory()
        self.addCleanup(state.cleanup)
        environment = patch.dict(os.environ, {"XDG_STATE_HOME": state.name})
        environment.start()
        self.addCleanup(environment.stop)

    @staticmethod
    def recorder(exit_code=0):
        def spawn(*args, **kwargs):
            kwargs["stdout"].write(b"\x01\x00" * 16000)
            kwargs["stdout"].flush()
            return SimpleNamespace(returncode=exit_code, wait=lambda **options: exit_code, poll=lambda: exit_code)
        return spawn

    def test_clean_already_exited_recorder_still_finalizes_on_stop(self):
        with patch.object(recorder.shutil, "which", return_value="fixture"), patch.object(recorder.subprocess, "Popen", side_effect=self.recorder()):
            capture = recorder.Capture("pw-record", None, 1)
            try:
                audio, duration = capture.stop()
                self.assertEqual(duration, 1000)
                with wave.open(str(audio), "rb") as recording:
                    self.assertEqual(recording.readframes(16000), b"\x01\x00" * 16000)
            finally:
                capture.close()

    def test_natural_cap_completes_and_queued_stop_is_idempotent(self):
        control = [b'{"command":"start","id":"start"}\n', b'{"command":"stop","id":"stop"}\n{"command":"shutdown","id":"end"}\n']
        output = io.StringIO()
        def upload(audio, bearer, timeout):
            with wave.open(str(audio), "rb") as recording:
                self.assertEqual(recording.getnframes(), 16000)
            return "cap recording survived"
        with (
            patch.object(recorder.shutil, "which", return_value="fixture"),
            patch.object(recorder.subprocess, "Popen", side_effect=self.recorder()),
            patch.object(xai, "external_access_token", return_value="fixture"),
            patch.object(xai, "access_token", return_value="fixture"),
            patch.object(xai, "transcribe", side_effect=upload),
            # The fixture is a constant signal; trimming and compression are tested elsewhere.
            patch.object(xai, "TRIM_SILENCE", False),
            patch.object(compress, "flac", side_effect=lambda path, cleanup: path),
            patch.object(xai, "connect", contextlib.nullcontext),  # Its threads could outlive these patches.
            patch.object(batch.socket, "socket") as connection,
            patch.object(batch.select, "select", return_value=([0], [], [])),
            patch.object(batch.os, "read", side_effect=control),
            contextlib.redirect_stdout(output),
        ):
            args = SimpleNamespace(socket="/unused", backend="pw-record", device=None, max_seconds=1, timeout=1, language="en")
            result = batch.serve(args, xai)
        self.assertEqual(result, 0)
        speech = json.loads(connection.return_value.sendall.call_args.args[0])
        self.assertEqual(speech, {"text": "cap recording survived", "start_ms": 0, "end_ms": 1000, "label": "speech"})
        events = list(map(json.loads, output.getvalue().splitlines()))
        self.assertIn({"state": "transcribing", "type": "status"}, events)
        self.assertIn({"state": "idle", "type": "completion", "emitted_segments": 1}, events)
        self.assertIn({"state": "idle", "id": "stop", "emitted_segments": 1}, events)
        self.assertFalse(any(event["state"] == "error" for event in events))

    def test_error_exit_with_audio_is_a_finished_recording(self):
        # pw-record exits nonzero when its cap is reached; audio on disk is kept and transcribed.
        with patch.object(recorder.shutil, "which", return_value="fixture"), patch.object(recorder.subprocess, "Popen", side_effect=self.recorder(7)):
            capture = recorder.Capture("pw-record", None, 1)
            try:
                audio, duration = capture.stop()
                self.assertEqual(duration, 1000)
                with wave.open(str(audio), "rb") as recording:
                    self.assertEqual(recording.readframes(16000), b"\x01\x00" * 16000)
                self.assertEqual(audio.stat().st_mode & 0o777, 0o600)
            finally:
                capture.close()


if __name__ == "__main__":
    unittest.main()
