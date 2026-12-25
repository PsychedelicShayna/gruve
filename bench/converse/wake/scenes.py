"""Mixes a person and a playing video into what the microphone and the PC's own output carry.

usage: scenes.py DATA PART

Writes DATA/scenes/<part>/microphone.s16, monitor.s16 and scenes.tsv. The columns are the scene,
how much louder the person is than the video in dB, the phrase, the first sample of the scene,
the end of the phrase, the end of the scene, and the words of the person.

The video reaches the microphone 150 ms late, through a small speaker and a room.
"""

import csv
import pathlib
import sys

import numpy
import scipy.signal

from mix import LEVEL, RATE, make_echo, read_call, set_level

LOUDER = [15, 5, 0, -5]
SCENES_PER_LEVEL = 40
DELAY = RATE * 15 // 100
LEAD = RATE * 3
PAUSE = RATE * 2


def read_table(path):
    return list(csv.reader(open(path), delimiter="\t", quoting=csv.QUOTE_NONE))


def play_through_speaker(samples, chance):
    band = scipy.signal.butter(4, [200, 7000], "band", fs=RATE, output="sos")
    heard = scipy.signal.sosfilt(band, scipy.signal.fftconvolve(samples, make_echo(0.4, chance)))
    return numpy.concatenate([numpy.zeros(DELAY), heard])


def add(target, samples, begin):
    end = min(len(target), begin + len(samples))
    target[begin:end] += samples[: end - begin]


def build_scene(kind, talk, video_call, person_call, louder, chance):
    """Returns the microphone, the monitor and the end of the phrase."""
    length = LEAD + max(len(video_call), len(person_call)) + RATE
    monitor = set_level(talk[:length], LEVEL)
    if kind in ("video says it", "both say it"):
        # The sentence with the phrase takes the place of the talk.
        monitor[LEAD - RATE // 4 :] = 0
        add(monitor, set_level(video_call, LEVEL), LEAD)

    microphone = numpy.zeros(length + RATE)
    add(microphone, play_through_speaker(monitor, chance), 0)
    if kind in ("person over video", "both say it"):
        add(microphone, set_level(person_call, LEVEL + louder), LEAD)
    microphone += chance.normal(0, 4 / 32768, len(microphone))

    call = person_call if kind != "video says it" else video_call
    late = DELAY if kind == "video says it" else 0
    monitor = numpy.concatenate([monitor, numpy.zeros(RATE)])
    return microphone, monitor, LEAD + len(call) + late


def main():
    data, part = pathlib.Path(sys.argv[1]), sys.argv[2]
    chance = numpy.random.default_rng(3)
    # Only calls that end with the phrase, so that its end is known.
    calls = [row for row in read_table(data / "calls" / part / "calls.tsv") if row[2] in ("alone", "end")]
    talk = numpy.fromfile(data / "background" / f"speech-{part}.s16", "<i2") / 32768
    out = data / "scenes" / part
    out.mkdir(parents=True, exist_ok=True)
    position = 0

    with (open(out / "microphone.s16", "wb") as microphone_file,
          open(out / "monitor.s16", "wb") as monitor_file,
          open(out / "scenes.tsv", "w") as table):
        for kind in ("video says it", "person over video", "both say it"):
            for louder in LOUDER if kind != "video says it" else [0]:
                for _ in range(SCENES_PER_LEVEL):
                    person = calls[chance.integers(len(calls))]
                    video = calls[chance.integers(len(calls))]
                    while video[1] != person[1] or video[0] == person[0]:
                        video = calls[chance.integers(len(calls))]
                    begin = chance.integers(len(talk) - 20 * RATE)
                    spoken = [read_call(data / "spoken" / part / f"{call[0]}.wav") for call in (video, person)]
                    microphone, monitor, phrase_end = build_scene(
                        kind, talk[begin : begin + 20 * RATE], *spoken, louder, chance)
                    for file, samples in ((microphone_file, microphone), (monitor_file, monitor)):
                        samples = numpy.concatenate([samples, numpy.zeros(PAUSE)])
                        numpy.round(samples * 32768).clip(-32768, 32767).astype("<i2").tofile(file)
                    words = "" if kind == "video says it" else person[6]
                    print(kind, louder, person[1], position, position + phrase_end,
                          position + len(microphone), words, sep="\t", file=table)
                    position += len(microphone) + PAUSE


if __name__ == "__main__":
    main()
