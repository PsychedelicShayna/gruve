"""Batch dictation using one resident native ASR worker per engine."""
from __future__ import annotations

import contextlib
import json
import math
import os
from pathlib import Path
import select
import subprocess
import sys
import time
import wave

from . import weights
from .weights import MODEL_KEYS
from .. import batch
from ...core.paths import command_line
from ...core.process import installed

NEMOTRON = "nemotron-streaming-en-0.6b"
BINARY = installed("gruve-asr", "gruve-asr")  # Not the old bnuuy-asr: that one exits at the first pause of a recording.
LOAD_TIMEOUT = 120
BEGIN_TIMEOUT = 5


class WorkerFailed(RuntimeError):
    """The worker exited or answered wrongly, rather than taking too long."""


def require_model(model, language, root):
    """Check availability without starting a second inference worker."""
    if model not in MODEL_KEYS:
        raise ValueError("Unsupported local model")
    if model == NEMOTRON and language not in ("en", "auto"):
        raise RuntimeError("Nemotron is English only")
    if not BINARY.is_file() or not os.access(BINARY, os.X_OK):
        raise RuntimeError(f"{model}: gruve-asr not installed")
    if not all((root / model / name).is_file() for name in weights.filenames(model)):
        raise RuntimeError(f"{model}: missing model files; run {command_line('gruve.transcribe.local.worker')} --prefetch")


class LocalProvider:
    SEGMENTS = True  # Can report text while recording.

    def __init__(self, model: str, language: str):
        if model not in MODEL_KEYS:
            raise ValueError("Unsupported local model")
        self.model = model
        self.language = language
        self.TRIM_SILENCE = self.PREPARES = model != NEMOTRON
        self.root = weights.model_root()
        self.worker = None
        self.pending = bytearray()
        self.ready = False
        self.started = False
        self.pauses = []  # Where the next recording may be split; used once.
        self.each = False  # Split at every pause, also in the full text.
        self.on_segment = None  # Called with each segment's text while recording.
        # Warm up before the runner advertises idle. Installation errors belong
        # to start, so an unprovisioned engine can still be switched away from.
        with contextlib.suppress(RuntimeError):
            self.preflight()

    def preflight(self) -> None:
        require_model(self.model, self.language, self.root)
        # A recorder finalization error can bypass finish. Never reuse its stream.
        if self.worker is not None and (self.started or self.worker.poll() is not None):
            self.close()
        if self.worker is None:
            try:
                self.worker = subprocess.Popen(
                    [BINARY, "--model", self.model, "--root", self.root, "--language", self.language],
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
                )
            except OSError:
                raise RuntimeError(f"{self.model}: worker launch failed") from None

    def close(self) -> None:
        worker, self.worker = self.worker, None
        self.pending.clear()
        self.ready = self.started = False
        if worker is not None:
            with worker:
                if worker.poll() is None:
                    worker.terminate()
                    try:
                        worker.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        worker.kill()

    def _reply(self, deadline: float) -> dict:
        # Segments still arriving after Stop are part of the full text anyway.
        while (reply := self._line(deadline)).get("state") == "segment":
            pass
        return reply

    def _line(self, deadline: float) -> dict:
        # Buffered readline can block beyond the deadline on a partial line,
        # or hide a second complete reply from select when ready races started.
        stream = self.worker.stdout
        while b"\n" not in self.pending:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([stream], [], [], remaining)[0]:
                raise TimeoutError
            chunk = os.read(stream.fileno(), 65536)
            if not chunk:
                raise EOFError
            self.pending.extend(chunk)
        line, _, self.pending = self.pending.partition(b"\n")
        reply = json.loads(line)
        if not isinstance(reply, dict):
            raise ValueError
        return reply

    def _exchange(self, stage: str, timeout: float, **request) -> str:
        deadline = time.monotonic() + timeout
        try:
            if self.worker is None:
                raise EOFError
            if request:
                data = (json.dumps(request, ensure_ascii=False) + "\n").encode()
                if self.worker.stdin.write(data) != len(data):
                    raise OSError
            reply = self._reply(deadline)
            if not self.ready and reply == {"state": "ready"}:
                self.ready = True
                if stage == "load":
                    return ""
                reply = self._reply(deadline)
            if stage == "begin" and reply == {"state": "started"}:
                self.started = True
                return ""
            if stage in ("finish", "transcribe") and reply.get("state") == "done" and isinstance(reply.get("text"), str):
                self.started = False
                return reply["text"]
            raise ValueError
        except (OSError, EOFError, ValueError, RecursionError) as error:
            self.close()
            kind = RuntimeError if isinstance(error, TimeoutError) else WorkerFailed
            raise kind(f"{self.model}: {stage} failed") from None

    def begin_capture(self, raw: Path) -> None:
        if self.model == NEMOTRON:
            self._exchange("begin", BEGIN_TIMEOUT, command="begin", path=str(raw))

    def prepare(self, raw: Path, spans: list | None, pauses: list) -> None:
        """Let the worker decode what the recording would be if it ended now.

        Only a head start: the worker answers nothing, and transcribe_recording
        reuses the text only for exactly the same audio.
        """
        request = {"command": "abandon"} if spans is None else {
            "command": "prepare", "path": str(raw), "spans": spans, "pauses": pauses,
            "each": self.each, "report": self.on_segment is not None}
        self.started = True
        # transcribe_recording replaces a worker that is dead or dies of this.
        with contextlib.suppress(OSError):
            self.worker.stdin.write((json.dumps(request, ensure_ascii=False) + "\n").encode())

    def read_segments(self) -> None:
        """Pass on what the worker has reported so far, without waiting for more."""
        with contextlib.suppress(OSError, EOFError, ValueError, RecursionError):
            while b"\n" in self.pending or select.select([self.worker.stdout], [], [], 0)[0]:
                reply = self._line(time.monotonic() + 1)
                if reply == {"state": "ready"}:
                    self.ready = True
                elif reply.pop("state") == "segment":
                    self.on_segment(reply)

    def wait_ready(self) -> None:
        if not self.ready:
            self._exchange("load", LOAD_TIMEOUT)

    def transcribe_recording(self, path: Path, timeout: float, key: str | None,
                             cleanup: contextlib.ExitStack, language: str) -> str:
        guessed, pauses = self.PREPARES and self.started, self.pauses
        try:
            return self._transcribe(path, timeout)
        except WorkerFailed:
            if not guessed:
                raise
        # A head start must not cost the text, so try once more without one.
        self.preflight()
        self.pauses = pauses
        return self._transcribe(path, timeout)

    def _transcribe(self, path: Path, timeout: float) -> str:
        self.wait_ready()
        if self.model == NEMOTRON:
            return self._exchange("finish", timeout, command="finish")
        try:
            with wave.open(str(path), "rb") as audio:
                # At least 20 s each, except those that end at a pause.
                windows = max(1, math.ceil(audio.getnframes() / (20 * audio.getframerate())))
            if self.each:
                windows += len(self.pauses)
            # An outdated guess may have to finish first.
            windows += self.started
        except (OSError, EOFError, wave.Error, ZeroDivisionError):
            raise RuntimeError(f"{self.model}: WAV read failed") from None
        pauses, self.pauses = self.pauses, []
        return self._exchange("transcribe", timeout * windows, command="transcribe", path=str(path),
                              pauses=pauses, each=self.each)


def _verify(model: str) -> None:
    with contextlib.closing(LocalProvider(model, "en")) as provider:
        provider.preflight()
        provider.wait_ready()


if __name__ == "__main__":
    if sys.argv[1:] == ["--prefetch"]:
        sys.exit(weights.prefetch(_verify))
    sys.exit(batch.main(LocalProvider, models=MODEL_KEYS))
