"""Record the microphone to a file that survives a crash."""
from __future__ import annotations

import contextlib
import os
from pathlib import Path
import shutil
import signal
import subprocess
import threading
import uuid
import wave

from . import recordings
from ..core import process as _  # In a test, it replaces the recorders with ones that refuse.

RATE = 16000


def rejection_warning(kept, size):
    if kept < size / 4:
        amount = "all audio" if kept == 0 else f"{100 * (1 - kept / size):.0f}% of the audio"
        return f"Recording gate excluded {amount}. The original WAV is saved locally."


class _KeepOriginal:
    """Write through to the private recovery file before testing the gates."""
    def __init__(self, source, archive):
        self.source, self.archive = source, archive

    def read(self, size):
        data = self.source.read(size)
        if self.archive.write(data) != len(data):
            raise OSError("Could not save all of the original recording")
        return data


class Capture:
    """Persistent disk-backed capture.

    Raw PCM streams straight to a file under XDG_STATE_HOME (never /tmp, so a
    crash or reboot cannot vaporize the in-progress recording) with constant
    memory. max_seconds of 0/None means unlimited: no --sample-count/--duration
    is passed, so you can talk for a week if you want to.
    """

    def __init__(self, backend: str, device: str | None, max_seconds: int | None, *,
                 speech_only=False, gate=None, voice_clock=False):
        self.workdir = recordings.recordings_dir() / f"inprogress-{uuid.uuid4().hex[:8]}"
        self.workdir.mkdir(mode=0o700, exist_ok=True)
        self.workdir.chmod(0o700)
        self.raw = self.workdir / "capture.pcm"
        self.wav = self.workdir / "capture.wav"
        self.final_path: Path | None = None
        self.keep_raw = False
        self.ended = False  # Exited by itself, so the speech may be cut off.
        self.process = None
        self.writer = self.write_error = self.gate_warning = None
        self.received = False
        self.speech_only = speech_only
        self.voice_clock = voice_clock
        self.gate = gate
        # A custom gate can be too strict. Keep the original in the normal
        # WAV archive and isolate both recognition paths from that extra audio.
        self.feed = (self.workdir / "filtered.pcm" if speech_only and gate and (gate.custom_gate or voice_clock)
                     else self.raw)
        self.capped = bool(max_seconds and max_seconds > 0)
        if backend == "auto":
            backend = "pw-record" if shutil.which("pw-record") else "arecord"
        if not shutil.which(backend):
            shutil.rmtree(self.workdir, ignore_errors=True)
            raise RuntimeError(f"Audio capture executable not installed: {backend}")
        if backend == "pw-record":
            command = [backend, "--raw", "--rate", str(RATE), "--channels", "1", "--format", "s16"]
            if self.capped:
                command += ["--sample-count", str(RATE * max_seconds)]
            if device:
                command += ["--target", device]
            command += ["-"]
        else:
            command = [backend, "--quiet", "--file-type", "raw", "--format", "S16_LE", "--rate", str(RATE), "--channels", "1"]
            if self.capped:
                command += ["--duration", str(max_seconds)]
            if device:
                command += ["--device", device]
        try:
            if self.feed != self.raw:
                self.feed.touch(mode=0o600, exist_ok=False)
            with self.raw.open("wb", buffering=0) as output:
                os.fchmod(output.fileno(), 0o600)
                self.process = subprocess.Popen(
                    command, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                    stdout=subprocess.PIPE if speech_only else output)
                if speech_only:
                    self.writer = threading.Thread(target=self._write_speech, daemon=True)
                    self.writer.start()
            # Detect immediate configuration failures; this is not an audio-readiness guarantee.
            try:
                code = self.process.wait(timeout=0.1)
            except subprocess.TimeoutExpired:
                pass
            else:
                self._drain()
                if code != 0 and self.raw.stat().st_size == 0 and not self.received:
                    raise RuntimeError(f"Audio capture exited during startup ({code})")
                # Nonzero exit with audio already on disk (e.g. an instant cap
                # hit) is a finished recording, not a failure; stop() sorts it.
        except BaseException:
            # Interrupted, it may hold speech, also what the recorder writes as it ends.
            self.keep_raw = True
            self.close()
            self.preserve()
            self.close()
            raise

    def _write_speech(self):
        try:
            from .vad import record_speech
            with self.process.stdout as source, self.feed.open("ab", buffering=0) as output, \
                    contextlib.ExitStack() as stack:
                self.received = bool(source.peek(1))
                if self.feed != self.raw:
                    original = stack.enter_context(self.raw.open("ab", buffering=0))
                    source = _KeepOriginal(source, original)
                if self.voice_clock:
                    self.gate_warning = record_speech(source, output, self.gate, keep_clock=True)
                else:
                    self.gate_warning = (record_speech(source, output, self.gate) if self.gate
                                         else record_speech(source, output))
        except Exception as error:
            self.write_error = error

    def _drain(self):
        if self.writer is not None:
            self.writer.join()
            if self.write_error is not None:
                raise RuntimeError(f"Recording failed: {self.write_error}") from self.write_error

    def stop(self) -> tuple[Path | None, int]:
        try:
            return self._stop()
        except BaseException as error:
            if self.final_path is not None:
                raise
            # A failed or interrupted finalization is not a discard.
            if not self.preserve() or not isinstance(error, Exception):
                raise
            raise RuntimeError(f"{error}; recording retained at {self.raw}") from error

    def preserve(self) -> bool:
        """Keep nonempty PCM on close, also if the filesystem won't report a size."""
        self.keep_raw = True
        with contextlib.suppress(OSError):
            self.keep_raw = self.raw.stat().st_size > 0 or bool(self.writer and self.writer.is_alive())
        return self.keep_raw

    def _stop(self) -> tuple[Path | None, int]:
        code = self.process.poll()
        self.ended = code is not None
        if self.ended:
            self._drain()
        if code is not None and code != 0:
            # pw-record exits 1 after writing a complete buffer when its
            # --sample-count cap is reached (verified: correct bytes, empty
            # stderr, exit 1). A nonzero exit with audio on disk is a natural
            # closure (cap reached, device closed); only an empty buffer is a
            # genuine capture failure. This also covers brief mic disconnects
            # that leave partial audio: keep what was recorded, transcribe it.
            if self.raw.stat().st_size == 0 and not self.received:
                raise RuntimeError(f"Audio capture exited unexpectedly ({code})")
        if code is not None:
            return self.finalize()
        self.process.send_signal(signal.SIGINT)
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
            self.finalize()
            raise RuntimeError("Audio capture failed to stop cleanly") from None
        # SIGINT can produce a nonzero exit for both supported backends.
        return self.finalize()

    def finalize(self) -> tuple[Path | None, int]:
        # Raw PCM needs no backend header finalization. The finished WAV is
        # moved into the persistent recordings dir (timestamped) so every
        # recording -- success or failure -- survives crashes and reboots;
        # prune enforces budget.
        self._drain()
        size = self.raw.stat().st_size
        size -= size % 2
        if size == 0 and self.speech_only:
            return None, 0
        if size == 0:
            raise RuntimeError("Recording contains no audio samples")
        self._wav(self.raw, self.wav, size)
        destination = recordings.recordings_dir() / f"{recordings.recording_stamp()}.wav"
        os.replace(self.wav, destination)
        self.final_path = destination
        with contextlib.suppress(OSError):
            self.raw.unlink()
        recordings.prune_recordings()
        if self.feed != self.raw:
            kept = self.feed.stat().st_size // 2 * 2
            if warning := rejection_warning(kept, size):
                self.gate_warning = " ".join(filter(None, [self.gate_warning, warning]))
            if not kept:
                return None, 0
            # A whole-file fallback must use only samples the gate accepted.
            self._wav(self.feed, self.wav, kept)
            return self.wav, kept * 1000 // (RATE * 2)
        return destination, size * 1000 // (RATE * 2)

    @staticmethod
    def _wav(raw, path, size):
        with wave.open(str(path), "wb") as output, raw.open("rb") as source:
            output.setnchannels(1)
            output.setsampwidth(2)
            output.setframerate(RATE)
            remaining = size
            while remaining:
                chunk = source.read(min(65536, remaining))
                if not chunk:
                    raise RuntimeError("Recording truncated while finalizing")
                output.writeframesraw(chunk)
                remaining -= len(chunk)
        os.chmod(path, 0o600)

    def close(self):
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        # Explicit shutdown discards unfinished audio, not recovery PCM.
        if self.writer is not None and self.writer.ident is not None:
            self.writer.join()
        if not self.keep_raw:
            with contextlib.suppress(OSError):
                self.raw.unlink(missing_ok=True)
        if self.feed != self.raw:
            with contextlib.suppress(OSError):
                self.feed.unlink(missing_ok=True)
        with contextlib.suppress(OSError):
            self.wav.unlink(missing_ok=True)
        with contextlib.suppress(OSError):
            self.workdir.rmdir()
