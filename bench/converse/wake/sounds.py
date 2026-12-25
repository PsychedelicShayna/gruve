"""Prepares sounds in which nobody calls: silence, a hum, music, and the cues.

usage: sounds.py DATA

Expects DATA/sounds/cues.s16 from `gruve-wake-bench cues`.
"""

import pathlib
import sys

import numpy
import scipy.signal

from mix import RATE, make_echo, make_noise, set_level

SECONDS = 600


def make_hum(chance):
    """Mains hum with its overtones, a fan, and a slow change in loudness."""
    times = numpy.arange(SECONDS * RATE) / RATE
    tones = sum(numpy.sin(2 * numpy.pi * 50 * part * times) / part for part in range(1, 12))
    return (tones / 20 + set_level(make_noise(len(times), chance), -36)) * (1.2 + numpy.sin(times / 3))


def make_voice_hum():
    """Somebody hums a melody: a voice without words."""
    notes = numpy.repeat([110, 123, 147, 131, 165, 147, 123, 110], RATE * 6 // 10)
    pitch = numpy.resize(notes, SECONDS * RATE).astype(float)
    phase = 2 * numpy.pi * numpy.cumsum(pitch) / RATE
    source = sum(numpy.sin(part * phase) / part for part in range(1, 20))
    throat = scipy.signal.butter(2, [200, 500], "band", fs=RATE, output="sos")
    return scipy.signal.sosfilt(throat, source) / 8


def main():
    folder = pathlib.Path(sys.argv[1]) / "sounds"
    chance = numpy.random.default_rng(1)
    cues = numpy.fromfile(folder / "cues.s16", "<i2") / 32768
    sounds = {
        "silence": chance.normal(0, 4 / 32768, SECONDS * RATE),
        "hum": make_hum(chance),
        "hummed-melody": make_voice_hum(),
        "cues-echo": scipy.signal.fftconvolve(cues, make_echo(0.4, chance)),
    }
    for part in ("choose", "final"):
        music = numpy.fromfile(folder.parent / "background" / f"music-{part}.s16", "<i2") / 32768
        sounds[f"music-{part}"] = music / 2
        sounds[f"music-{part}-echo"] = scipy.signal.fftconvolve(music / 6, make_echo(0.4, chance))
    for name, samples in sounds.items():
        numpy.round(samples * 32768).clip(-32768, 32767).astype("<i2").tofile(folder / f"{name}.s16")


if __name__ == "__main__":
    main()
