"""Scan growing capture PCM with Silero, trimming only sustained low scores.

With at_pauses, the silence at the end is trimmed however short it is, and up to
two loud frames in a silence are taken for a breath or a click.
"""
from functools import cache
import hashlib
import math
from pathlib import Path
import tempfile
import wave

from ..core.paths import DICTATION, data_home


RATE = 16000
FRAME = 512
CONTEXT = 64
THRESHOLD = 0.15
MIN_GAP = RATE * 1200 // 1000
PADDING = RATE // 4
PAUSE = RATE // 2  # Long enough to transcribe both sides separately.
SPEECH = 3  # Loud frames that end a pause. Fewer may be a breath or a click.
MODEL_SHA256 = "1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3"


def _inputs(np):
    return {
        "input": np.zeros((1, CONTEXT + FRAME), dtype=np.float32),
        "sr": np.array(RATE, dtype=np.int64),
        "state": np.zeros((2, 1, 128), dtype=np.float32),
    }


def _predict(session, inputs) -> float:
    score, state = session.run(None, inputs)
    probability = float(score.item())
    if not math.isfinite(probability):
        raise RuntimeError("Silero VAD returned a nonfinite score")
    inputs["state"] = state
    return probability


@cache
def load_session():
    """Preflight once per engine process, never during unrelated commands."""
    try:
        import numpy
        import onnxruntime as ort
    except Exception:
        raise RuntimeError("Silero VAD requires working Python numpy and onnxruntime packages") from None
    model = data_home() / DICTATION / "silero-v6.2.onnx"
    try:
        with model.open("rb") as source:
            if hashlib.file_digest(source, "sha256").hexdigest() != MODEL_SHA256:
                raise ValueError("model checksum mismatch")
        options = ort.SessionOptions()
        options.intra_op_num_threads = options.inter_op_num_threads = 1
        session = ort.InferenceSession(str(model), sess_options=options, providers=["CPUExecutionProvider"])
        _predict(session, _inputs(numpy))
        return session
    except Exception:
        raise RuntimeError(f"Cannot load Silero VAD; install the verified v6.2 model at {model}") from None


class SpeechScan:
    def __init__(self, raw: Path, session):
        import numpy as np

        self.session = session
        # For engines that work during pauses: a pause already looks like the end.
        self.at_pauses = False
        self.workdir = raw.parent
        self.temporary = None
        self.buffer = bytearray(FRAME * 2)
        self.pcm = np.frombuffer(self.buffer, dtype="<i2")
        self.filled = 0
        self.inputs = _inputs(np)
        self.samples = 0
        self.quiet_start = 0
        self.sounds = []  # Loud frames that this silence has ignored so far.
        self.sound_start = None  # Where the ignored sound that is still going on began.
        self.cuts = []
        self.removed = 0
        self.ended_pauses = []
        self.failed = False
        # Independent descriptor survives the recorder's finalize-and-unlink.
        self.reader = raw.open("rb", buffering=0)

    def pauses(self) -> list:
        """Where a pause began, plus padding, in samples of the trimmed audio."""
        return self.ended_pauses + self._pause()

    def _pause(self) -> list:
        end = self.samples if self.sound_start is None else self.sound_start
        if not self.quiet_start or end - self.quiet_start < PAUSE:
            return []
        return [self.quiet_start + PADDING - self.removed]

    def _end_gap(self, end: int, trailing: bool = False):
        shortest = PADDING + 1 if trailing and self.at_pauses else MIN_GAP
        if self.quiet_start is not None and end - self.quiet_start >= shortest:
            start = self.quiet_start + (PADDING if self.quiet_start else 0)
            end -= 0 if trailing else PADDING
            self.cuts.append((start, end))
            self.removed += end - start
        self.quiet_start = None

    def _sound(self):
        """A loud frame in a silence: ends it, unless it may be a breath or a click.

        Those must not undo the head start. But a silence ignores only two loud
        frames in all, and none before the first speech, so speech that is
        noticed only in places is never cut out.
        """
        if self.sound_start is None:
            self.sound_start = self.samples
        self.sounds.append(self.samples)
        if self.at_pauses and self.quiet_start and len(self.sounds) < SPEECH:
            return
        self.ended_pauses += self._pause()
        # Every sound counts now, with the silences between them.
        heard = self.sounds[0]
        for sound in self.sounds:
            if sound > heard:
                self.quiet_start = heard
            self._end_gap(sound)
            heard = sound + FRAME
        self.sounds, self.sound_start = [], None

    def _infer(self, count: int):
        window = self.inputs["input"][0]
        window[CONTEXT:] = self.pcm
        window[CONTEXT:] /= 32768
        probability = _predict(self.session, self.inputs)
        window[:CONTEXT] = window[-CONTEXT:]
        if probability < THRESHOLD:
            self.sound_start = None
            if self.quiet_start is None:
                self.quiet_start = self.samples
        elif self.quiet_start is not None:
            self._sound()
        self.samples += count

    def _read_frame(self) -> bool:
        while self.filled < len(self.buffer):
            size = self.reader.readinto(memoryview(self.buffer)[self.filled:])
            if not size:
                return False
            self.filled += size
        self._infer(FRAME)
        self.filled = 0
        return True

    def advance(self, limit: int = 32) -> None:
        if self.failed:
            return
        try:
            for _ in range(limit):
                if not self._read_frame():
                    break
        except Exception:
            # Keep recording. Report failure only after the original is archived.
            self.failed = True

    def if_stopped_now(self) -> list | None:
        """The parts finish would keep, or None while someone is speaking.

        Stays the same for the whole pause when the end is trimmed.
        """
        if self.failed or not self.quiet_start or self.samples - self.quiet_start < PADDING:
            return None
        kept, offset = [], 0
        for start, end in self.cuts:
            if start > offset:
                kept.append((offset, start))
            offset = end
        return kept + [(offset, self.quiet_start + PADDING)]

    def finish(self, audio: Path) -> Path | None:
        try:
            if self.failed:
                raise RuntimeError("Silero VAD scan failed")
            while self._read_frame():
                pass
            count = self.filled // 2
            if count:
                self.pcm[count:] = 0
                self._infer(count)
        except Exception:
            raise RuntimeError("Silero VAD scan failed") from None
        finally:
            self.reader.close()
        if self.quiet_start == 0:
            return None
        self.ended_pauses += self._pause()
        self._end_gap(self.samples, trailing=True)
        if not self.cuts:
            return audio
        try:
            with tempfile.NamedTemporaryFile(dir=self.workdir, suffix=".wav", delete=False) as target:
                self.temporary = Path(target.name)
                with wave.open(str(audio), "rb") as source, wave.open(target, "wb") as output:
                    output.setparams(source.getparams())
                    offset = 0
                    for start, end in self.cuts:
                        self._copy(source, output, offset, start)
                        offset = end
                    self._copy(source, output, offset, self.samples)
            return self.temporary
        except BaseException:
            self.close()
            raise

    @staticmethod
    def _copy(source, output, start: int, end: int):
        if start == end:
            return
        source.setpos(start)
        remaining = end - start
        while remaining:
            data = source.readframes(min(remaining, 32768))
            if not data or len(data) % 2:
                raise RuntimeError("Recording truncated while trimming silence")
            output.writeframesraw(data)
            remaining -= len(data) // 2

    def close(self):
        self.reader.close()
        if self.temporary is not None:
            self.temporary.unlink(missing_ok=True)
            self.temporary = None


def record_speech(source, output):
    """Keep the union of detected frames plus two seconds on either side.

    Only pre-roll waits in RAM. Write post-roll immediately, so a long pause
    can still close a live segment. On detector failure keep the pending audio
    and pass through the rest rather than losing the dictation.
    """
    from collections import deque
    import shutil
    import sys

    pending = deque()
    try:
        import numpy as np
        session = load_session()
        inputs = _inputs(np)
    except Exception as error:
        print(f"Recording without silence removal: {error}", file=sys.stderr, flush=True)
        shutil.copyfileobj(source, output, FRAME * 2)
        return "Speech detection unavailable. Recorded without trimming silence."

    padding = RATE * 2 * 2  # two seconds of signed 16-bit mono
    queued = tail = 0
    while data := source.read(FRAME * 2):
        try:
            window = inputs["input"][0]
            window[CONTEXT:] = 0
            pcm = np.frombuffer(data, dtype="<i2")
            window[CONTEXT:CONTEXT + len(pcm)] = pcm
            window[CONTEXT:] /= 32768
            speech = _predict(session, inputs) >= THRESHOLD
            window[:CONTEXT] = window[-CONTEXT:]
        except Exception as error:
            print(f"Silence removal stopped: {error}", file=sys.stderr, flush=True)
            output.write(b"".join(pending))
            output.write(data)
            shutil.copyfileobj(source, output, FRAME * 2)
            return "Speech detection stopped. Kept the remaining audio without trimming."
        if speech:
            if pending:
                output.write(b"".join(pending))
                pending.clear()
                queued = 0
            output.write(data)
            tail = padding
        else:
            if tail:
                count = min(tail, len(data))
                output.write(data[:count])
                data = data[count:]
                tail -= count
            if data:
                pending.append(data)
                queued += len(data)
                while queued > padding:
                    first = pending.popleft()
                    drop = min(queued - padding, len(first))
                    if drop < len(first):
                        pending.appendleft(first[drop:])
                    queued -= drop
