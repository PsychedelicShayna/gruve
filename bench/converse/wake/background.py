"""Prepares the music and the speech that `mix.py` puts underneath the calls. GRUVE's own speech
goes through a small speaker and a room first.

usage: background.py DATA
"""

import pathlib
import sys

import numpy
import scipy.signal
import soundfile

from mix import set_level
from scenes import play_through_speaker

RATE = 16_000
PAUSE = RATE // 4
MUSIC = {
    "choose": ["sunflower-slow-drag.mp3", "washington-post.ogg"],
    "final": ["stars-and-stripes.ogg", "eternal-father.ogg"],
}
# Read speech, one clip straight after the other.
SPEECH = {"choose": "choose-libri-1", "final": "final-libri-1"}
SPEECH_CLIPS = 120


def read_music(path):
    samples, rate = soundfile.read(path, always_2d=True)
    return scipy.signal.resample_poly(samples.mean(axis=1), RATE, rate)


def read_speech(data, name):
    samples = numpy.memmap(data / "sets" / f"{name}.s16", "<i2", "r")
    clips = [line.split("\t") for line in open(data / "sets" / f"{name}.tsv")]
    return numpy.concatenate([
        samples[int(begin) : int(end)]
        for begin, end, _, text, *_ in clips[:: len(clips) // SPEECH_CLIPS]
        if "COMPUTER" not in text and "NUMBER ONE" not in text
    ]) / 32768


def read_own_speech(data):
    sentences = [read_music(path) for path in sorted((data / "spoken" / "own-speech").glob("*.wav"))]
    pieces = [piece for sentence in sentences
              for piece in (set_level(sentence, -26), numpy.zeros(PAUSE))]
    return play_through_speaker(numpy.concatenate(pieces), numpy.random.default_rng(1))


def write(data, kind, part, samples):
    samples = numpy.round(samples / abs(samples).max() * 32000).astype("<i2")
    samples.tofile(data / "background" / f"{kind}-{part}.s16")
    print(kind, part, f"{len(samples) / RATE:.0f} s")


data = pathlib.Path(sys.argv[1])
(data / "background").mkdir(exist_ok=True)
for part in MUSIC:
    write(data, "music", part, numpy.concatenate([read_music(data / "music" / name) for name in MUSIC[part]]))
    write(data, "speech", part, read_speech(data, SPEECH[part]))
write(data, "own-speech", "commands", read_own_speech(data))
