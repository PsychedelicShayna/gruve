"""Puts the spoken calls into one long recording per condition.

usage: mix.py DATA PART CONDITION...

Writes DATA/calls/<part>/<condition>.s16, and .tsv with the first and last sample of each call,
its name, phrase, place and words. The calls are 2.5 s apart. Noise, music and speech run
through the pauses as well, as they would in a room.
"""

import csv
import pathlib
import sys

import numpy
import scipy.signal
import soundfile

RATE = 16_000
PAUSE = RATE * 5 // 2
# The usual level of a close microphone: the loudness of speech while it lasts, in dBFS.
LEVEL = -26.0

# Condition: level of the call in dB, seconds of echo, what is underneath, and how far below
# the call that is in dB.
CONDITIONS = {
    "clean": (0, 0, None, 0),
    "quiet": (-20, 0, None, 0),
    "echo-0.4s": (0, 0.4, None, 0),
    "echo-0.8s": (0, 0.8, None, 0),
    "noise-15dB": (0, 0, "noise", 15),
    "noise-5dB": (0, 0, "noise", 5),
    "music-15dB": (0, 0, "music", 15),
    "music-5dB": (0, 0, "music", 5),
    "speech-15dB": (0, 0, "speech", 15),
    "speech-5dB": (0, 0, "speech", 5),
    "echo-0.4s-noise-15dB": (0, 0.4, "noise", 15),
    # Only for the part `commands`: GRUVE itself speaks in the room.
    "own-speech-10dB": (0, 0, "own-speech", 10),
    "own-speech-0dB": (0, 0, "own-speech", 0),
}


def measure_level(samples):
    """The loudness of the loud parts, so that pauses do not count."""
    frames = samples[: len(samples) // 320 * 320].reshape(-1, 320)
    energy = (frames**2).mean(axis=1)
    loud = energy[energy > energy.max() / 1000]
    return 10 * numpy.log10(loud.mean())


def set_level(samples, level):
    return samples * 10 ** ((level - measure_level(samples)) / 20)


def read_call(path):
    samples, rate = soundfile.read(path)
    samples = scipy.signal.resample_poly(samples, RATE, rate)
    loud = numpy.flatnonzero(numpy.abs(samples) > numpy.abs(samples).max() / 100)
    return samples[loud[0] : loud[-1] + 1]


def make_echo(seconds, chance):
    """The answer of a room: a direct sound, and noise that fades by 60 dB in that time."""
    if not seconds:
        return numpy.ones(1)
    times = numpy.arange(int(RATE * seconds)) / RATE
    tail = chance.normal(size=len(times)) * 10 ** (-3 * times / seconds)
    tail[: RATE // 400] = 0
    # In a living room, at two metres, the echo is about as strong as the direct sound.
    tail /= numpy.sqrt((tail**2).sum())
    tail[0] = 1
    return tail


def make_noise(length, chance):
    """Noise that falls by 3 dB per octave, like a fan or traffic."""
    # One minute of it, repeated.
    size = 60 * RATE
    spectrum = numpy.fft.rfft(chance.normal(size=size))
    spectrum[1:] /= numpy.sqrt(numpy.arange(1, len(spectrum)))
    spectrum[: 50 * size // RATE] = 0
    return numpy.resize(numpy.fft.irfft(spectrum, size), length)


def read_background(data, kind, part, length, chance):
    if kind == "noise":
        return make_noise(length, chance)
    path = data / "background" / f"{kind}-{part}.s16"
    samples = numpy.fromfile(path, "<i2") / 32768
    return numpy.resize(samples, length)


def mix(data, part, condition):
    change, echo_seconds, kind, below = CONDITIONS[condition]
    chance = numpy.random.default_rng(1)
    calls = list(csv.reader(open(data / "calls" / part / "calls.tsv"), delimiter="\t",
                            quoting=csv.QUOTE_NONE))
    out = data / "calls" / part / condition
    pieces, rows, position = [], [], 0

    for name, phrase, place, voice, accent, speed, text in calls:
        dry = set_level(read_call(data / "spoken" / part / f"{name}.wav"), LEVEL + change)
        wet = scipy.signal.fftconvolve(dry, make_echo(echo_seconds, chance))
        pieces += [numpy.zeros(PAUSE), wet]
        begin = position + PAUSE
        position = begin + len(wet)
        rows.append([begin, begin + len(dry), name, phrase, place, voice, accent, speed, text])
    pieces.append(numpy.zeros(PAUSE))
    samples = numpy.concatenate(pieces)

    if kind:
        background = read_background(data, kind, part, len(samples), chance)
        samples += set_level(background, LEVEL + change - below)
    # A microphone is never perfectly silent.
    samples += chance.normal(0, 4 / 32768, len(samples))
    numpy.round(samples * 32768).clip(-32768, 32767).astype("<i2").tofile(f"{out}.s16")
    with open(f"{out}.tsv", "w") as table:
        for row in rows:
            print(*row, sep="\t", file=table)


if __name__ == "__main__":
    for condition in sys.argv[3:] or CONDITIONS:
        mix(pathlib.Path(sys.argv[1]), sys.argv[2], condition)
