"""Compact previews for the private history. Never put samples on the status socket."""
import array
import math
import sys
import wave

BARS = 120


def preview(path):
    """Sample up to 32 ms in each bar. Even a multi-hour take costs at most 120 KiB."""
    try:
        with wave.open(str(path), "rb") as recording:
            if (recording.getsampwidth(), recording.getnchannels(), recording.getframerate()) != (2, 1, 16000):
                return None
            count = recording.getnframes()
            bars = min(BARS, count)
            peaks = []
            for i in range(bars):
                left, right = i * count // bars, (i + 1) * count // bars
                size = min(512, right - left)
                recording.setpos(left + (right - left - size) // 2)
                pcm = array.array("h", recording.readframes(size))
                if len(pcm) != size:
                    return None
                if sys.byteorder != "little":
                    pcm.byteswap()
                peaks.append(round(100 * math.sqrt(max(map(abs, pcm)) / 32768)))
            return checked({"ms": count // 16, "peaks": peaks})
    except (EOFError, OSError, ValueError, wave.Error):
        # Pruning a WAV must never interrupt delivery of its transcript.
        return None


def checked(data):
    if not isinstance(data, dict):
        return None
    ms, peaks = data.get("ms"), data.get("peaks")
    if (type(ms) is int and 0 <= ms <= 2**31 and
            isinstance(peaks, list) and 0 < len(peaks) <= BARS and
            all(type(n) is int and 0 <= n <= 100 for n in peaks)):
        return {"ms": ms, "peaks": peaks}
    return None
