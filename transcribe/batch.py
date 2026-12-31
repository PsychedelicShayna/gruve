"""Explicit start/stop capture, disk-backed WAV, batch STT, Unix JSONL output.

stdin: {"command":"start"|"stop"|"shutdown","id":"..."}
stdout: matching id and state recording/transcribing/stopped, or error.
Stop acknowledges finalized capture before transcription, with "ended": true
if the recorder had already exited by itself; later unsolicited
completion reports idle/error and cumulative emitted_segments for draining.
With --segments, Parakeet and Whisper also report state recording, type segment, with
start_ms, end_ms, text, final and failed at each pause. Times count from the
first recorded sample. Unless final, a later segment with the same start
replaces it. Sound without words has an empty text. If failed, it is tried
again at the next pause. With --segments=each, every pause of half a second
makes a segment final and the next one starts after it; otherwise segments grow
to about 20 s, or with Whisper to 28 s, after which it reports nothing more.
Only a start with draft=true can request provisional segment updates on
the private speech socket. They carry the start id and never count toward
emitted_segments. Only the speech packet after stop represents delivery.
A start with draft=true and voice=true is a voice take. Its reply says with
"quiet" whether silence will be measured, and with "gated" whether the capture
withholds long silence. Its drafts then also carry {"type":"quiet","ms":N}:
N ms of captured samples since the last frame the detector took for speech, 0
once for such a frame, then about every 200 ms for two seconds and once a
second after that. Only measured samples count. A gated voice capture keeps
the clock advancing across long gaps. A segment whose recognition failed is sent once
more with "failed": true. preview=true keeps the floating preview, if the words
are shown at all, and "hint" names the spoken ending in its status line.
Shutdown discards an unfinished recording. Losing the controller (EOF or a
signal) keeps its raw PCM in the recordings directory.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
from pathlib import Path
import select
import signal
import socket
import sys
import threading

from .follow import FollowingProvider
from ..hear.recorder import Capture, rejection_warning
from ..hear.envelope import preview
from ..hear.recordings import retained_path
from ..core.engines import RECOGNITION, AFTER_STOP, STREAMING
from ..core.gates import CaptureOptions


def emit(state: str, command_id=None, **fields):
    message = {"state": state, **fields}
    if command_id is not None:
        message["id"] = command_id
    print(json.dumps(message, ensure_ascii=False), flush=True)


class RecordingCleanup(contextlib.ExitStack):
    def __init__(self, workdir: Path):
        super().__init__()
        self.workdir = workdir


def capture_options(provider):
    # The same process may serve many starts. Read the selected mode again
    # each time, after Segments.preflight has taken its settings snapshot.
    options = getattr(provider, "capture_options", None)
    if isinstance(options, CaptureOptions):
        return options
    route = RECOGNITION.get(os.environ.get("GRUVE_ENGINE_ID"))
    if route and route.mode in (AFTER_STOP, STREAMING):
        return CaptureOptions.read(route.provider, route.mode, os.environ.get("GRUVE_ENGINE_SETTINGS"))
    return CaptureOptions(detector="silero" if provider.TRIM_SILENCE
                          or getattr(provider, "SPEECH_ONLY", False) else "off")


class Recording:
    """One capture and its credentials, scan, and post-completion cleanup."""

    def __init__(self, args, provider, updates=None, voice=None):
        self.key = provider.preflight()
        self.quiet = False  # Whether this take reports measured silence.
        options = capture_options(provider)
        self.timeout = options.timeout
        self.capture_warning = getattr(provider, "capture_warning", None)
        self.scan = None
        self.untrimmed = None  # Why silence could not be removed.
        self.link = None
        # Local engines get a head start whenever the speaker pauses.
        self.provider = provider if getattr(provider, "PREPARES", False) else None
        self.prepared = None, []
        if self.provider is not None:
            self.provider.pauses = []  # The last recording may have ended without using them.
        # The microphone opens before anything slow, or the first words are lost.
        flags = {"speech_only": True, "gate": options} if getattr(provider, "SPEECH_ONLY", False) else {}
        if flags and voice is not None:
            flags["voice_clock"] = True
        limit = args.max_seconds if options.max_seconds is None else options.max_seconds
        self.capture = Capture(args.backend, args.device, limit, **flags)
        self.cleanup = RecordingCleanup(self.capture.workdir)
        self.cleanup.callback(self.capture.close)
        try:
            connect = getattr(provider, "connect", None)
            if connect is not None:
                # Entered first, so it closes last: remote deletions still use it.
                self.link = self.cleanup.enter_context(connect())
            if provider.TRIM_SILENCE and options.enabled:
                try:
                    from ..hear import vad
                    self.scan = vad.SpeechScan(self.capture.raw, options)
                    self.scan.at_pauses = self.provider is not None
                    self.cleanup.callback(self.scan.close)
                except Exception as error:
                    self.untrimmed = str(error)
            begin = getattr(provider, "begin_capture", None)
            if begin is not None:
                if updates and voice is not None and isinstance(provider, FollowingProvider):
                    self.quiet = provider.quiet_evidence() is True
                    begin(self.capture.feed, updates=updates, voice=True, quiet=self.quiet, **voice)
                elif updates and isinstance(provider, FollowingProvider):
                    begin(self.capture.feed, updates=updates)
                else:
                    begin(self.capture.feed)
                cancel = getattr(provider, "cancel_capture", None)
                if cancel is not None:
                    # Silence, shutdown or a failed stop can skip transcribe_recording.
                    self.cleanup.callback(cancel)
        except BaseException:
            try:
                self.stop()
            finally:
                self.close()
            raise

    def advance(self) -> None:
        if self.capture_warning and (warning := self.capture_warning()):
            emit("recording", type="warning", warning=warning)
            self.capture_warning = None
        if self.link is not None:
            self.link.refresh()
        if self.scan is None:
            return
        if self.provider is None:
            self.scan.advance()
            return
        # Frame by frame, or a pause that ends within one call goes unseen.
        for _ in range(32):
            before = self.scan.samples
            self.scan.advance(limit=1)
            if self.scan.samples == before:
                break
            spans = self.scan.if_stopped_now()
            pauses = self.scan.pauses() if spans else []
            if (spans, pauses) != self.prepared:
                self.prepared = spans, pauses
                self.provider.prepare(self.capture.raw, spans, pauses)
        if self.provider.on_segment is not None:
            self.provider.read_segments()

    def stop(self) -> tuple[Path | None, int]:
        try:
            return self.capture.stop()
        except Exception as error:
            if self.capture.final_path is None:
                raise
            if self.scan is not None:
                self.scan.close()
            retained = retained_path(self.capture.final_path)
            raise RuntimeError(f"{error}; recording retained at {retained}") from error

    def speech(self, audio: Path) -> Path | None:
        """Audio to send: without long silences, uncut if those can't be removed."""
        if self.scan is None:
            return audio
        try:
            prepared = self.scan.finish(audio)
            if self.scan.gate.options.custom_gate:
                removed = sum(end - start for start, end in self.scan.cuts)
                kept = self.scan.samples - removed if prepared is not None else 0
                self.capture.gate_warning = rejection_warning(kept, self.scan.samples)
            if self.provider is not None:
                self.provider.pauses = self.scan.pauses()
            return prepared
        except Exception as error:
            # Only an optimisation; it must not cost the dictation.
            self.untrimmed = str(error)
            return audio

    def close(self):
        try:
            self.cleanup.close()
        except Exception:
            # Never turn a delivered completion into a second command reply.
            print("Recording cleanup failed", file=sys.stderr, flush=True)


def serve(args, provider) -> int:
    recording = None
    emitted_segments = 0
    peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    peer.settimeout(10)
    writing = threading.Lock()

    def packet(obj):
        data = (json.dumps(obj, ensure_ascii=False) + "\n").encode()
        # A follower thread may be completing a segment at the same time
        # the recorder thread reports a final transcript.
        with writing:
            peer.sendall(data)

    def forward(ident):
        def update(segment):
            packet(dict(label="draft", id=ident, segment=segment))
        return update

    def finish_capture(command_id=None):
        nonlocal recording, emitted_segments
        finished, recording = recording, None
        audio = None
        completion_pending = command_id is None
        try:
            if completion_pending:
                finished.capture.preserve()  # The controller may be gone already.
                emit("transcribing", type="status")
            audio, duration = finished.stop()
            if command_id is not None:
                emit("transcribing", command_id, **({"ended": True} if finished.capture.ended else {}))
                completion_pending = True
            prepared = finished.speech(audio) if audio is not None else None
            text = ""
            if prepared is not None:
                text = provider.transcribe_recording(
                    prepared, finished.timeout or args.timeout, finished.key, finished.cleanup, args.language
                ).strip()
            if text:
                phrase = {"text": text, "start_ms": 0, "end_ms": duration, "label": "speech"}
                if os.environ.get("GRUVE_ENGINE_ID"):
                    clip = preview(finished.capture.final_path or audio)
                    if clip:
                        phrase["clip"] = clip
                packet(phrase)
                emitted_segments += 1
            warnings = []
            if isinstance(getattr(finished.capture, "gate_warning", None), str):
                warnings.append(finished.capture.gate_warning)
            if finished.untrimmed is not None:
                warnings.append(f"silence not removed, sent the uncut recording: {finished.untrimmed}")
            if message := getattr(finished.cleanup, "model_warning", None):
                warnings.append(message)
            emit("idle", type="completion", emitted_segments=emitted_segments,
                 **({"warning": "; ".join(warnings)} if warnings else {}))
        except Exception as error:
            message = str(error)
            if audio is not None:
                message += f"; recording retained at {retained_path(finished.capture.final_path or audio)}"
            if completion_pending:
                emit("error", type="completion", error=message, emitted_segments=emitted_segments)
            else:
                emit("error", command_id, error=message)
        finally:
            finished.close()

    try:
        peer.connect(args.socket)
        # No credentials, recognizer session or microphone until "start".
        emit("idle", standby=True)
        pending = b""
        while True:
            if recording is not None:
                if recording.capture.process.poll() is not None:
                    finish_capture()
                else:
                    recording.advance()
            # A pause must be noticed quickly for its head start to be worth much.
            tick = 0.05 if recording is not None and recording.provider is not None else 0.2
            ready, _, _ = select.select([sys.stdin.fileno()], [], [], tick)
            if not ready:
                continue
            chunk = os.read(sys.stdin.fileno(), 4096)
            if not chunk:
                return 0
            pending += chunk
            if len(pending) > 65536:
                raise RuntimeError("Control input exceeds 64 KiB")
            while b"\n" in pending:
                line, pending = pending.split(b"\n", 1)
                command_id = None
                try:
                    request = json.loads(line)
                    if not isinstance(request, dict) or not isinstance(request.get("id"), str):
                        raise ValueError("Each command requires a string id")
                    command_id = request["id"]
                    command = request.get("command")
                    if command == "start":
                        if recording is not None:
                            raise ValueError("Already recording")
                        updates = forward(command_id) if request.get("draft") is True else None
                        voice = None
                        if request.get("voice") is True:
                            if request.get("require_quiet") and (
                                    not updates or not isinstance(provider, FollowingProvider)
                                    or not provider.quiet_evidence()):
                                raise ValueError("Update gruve-segments before starting a voice recording.")
                            hint = request.get("hint")
                            voice = dict(preview=request.get("preview") is True,
                                         hint=hint if isinstance(hint, str) and 0 < len(hint) <= 80 else None)
                        recording = Recording(args, provider, updates, voice)
                        emit("recording", command_id, **({} if voice is None else {
                            "quiet": recording.quiet,
                            "gated": bool(getattr(provider, "SPEECH_ONLY", False))}))
                    elif command == "stop":
                        if recording is None:
                            # A natural cap may finish while stop is queued on stdin.
                            emit("idle", command_id, emitted_segments=emitted_segments)
                        else:
                            finish_capture(command_id)
                    elif command == "shutdown":
                        if recording is not None:
                            recording.close()
                            recording = None
                        emit("stopped", command_id)
                        return 0
                    else:
                        raise ValueError("Unknown command; expected start, stop, or shutdown")
                except Exception as error:
                    emit("error", command_id, error=str(error))
    finally:
        if recording is not None:
            recording.capture.preserve()
            recording.close()
        peer.close()


def main(provider, *, models=None, default_model=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", required=True)
    parser.add_argument("--backend", choices=("auto", "pw-record", "arecord"), default="auto")
    parser.add_argument("--device", help="PipeWire target name/serial or ALSA device")
    parser.add_argument("--max-seconds", type=int, default=0,
                        help="Optional capture cap in seconds; 0 (default) means unlimited")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--language", choices=("en", "es", "de", "auto"), default="en")
    if models is not None:
        parser.add_argument("--model", choices=models, required=default_model is None, default=default_model)
    if getattr(provider, "SEGMENTS", False):
        parser.add_argument("--segments", nargs="?", const="growing", choices=("growing", "each"),
                            help="Report text at each pause while recording; the full text still comes after stop")
    args = parser.parse_args()
    if not (args.max_seconds == 0 or 1 <= args.max_seconds <= 1209600) or not 0 < args.timeout <= 600:
        parser.error("max-seconds must be 0 (unlimited) or 1..1209600 and timeout must be >0..600")
    def interrupted(signum, frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    try:
        if models is not None:
            provider = provider(args.model, args.language)
            segments = getattr(args, "segments", None)
            if segments:
                provider.each = segments == "each"
                provider.on_segment = lambda segment: emit("recording", type="segment", **segment)
        with contextlib.ExitStack() as cleanup:
            close = getattr(provider, "close", None)
            if close is not None:
                cleanup.callback(close)
            if models is not None and segments and not provider.PREPARES:
                raise RuntimeError(f"{args.model} reports no segments")
            return serve(args, provider)
    except KeyboardInterrupt:
        return 130
    except Exception as error:
        emit("error", error=str(error))
        return 1
