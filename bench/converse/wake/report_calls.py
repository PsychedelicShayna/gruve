"""Counts how many calls were noticed, per condition.

usage: report_calls.py CALLS HITS

CALLS is a folder with <condition>.tsv from `mix.py`, HITS one with <condition>.tsv from
`gruve-wake-bench spot`.
"""

import collections
import math
import pathlib
import statistics
import sys

RATE = 16_000
# A call counts as noticed until this long after its last sound.
LATEST = RATE * 2


def read_rows(path):
    return [line.rstrip("\n").split("\t") for line in open(path) if not line.startswith("#")]


def find_delay(hits, begin, end, phrase):
    """How long after the end of the call its phrase was noticed, in ms. None if it was not."""
    times = [at for name, at in hits if name == phrase and begin <= at <= end + LATEST]
    return (times[0] - end) * 1000 / RATE if times else None


def find_middle_and_late(delays):
    """The median, and the delay that 95% stay within."""
    return statistics.median(delays), sorted(delays)[math.ceil(0.95 * len(delays)) - 1]


def report(calls_folder, hits_folder):
    print("condition\tcalls\tnoticed\tcomputer\tnumber one\talone\tin a sentence\tmedian ms\t95% ms")
    for table in sorted(calls_folder.glob("*.tsv")):
        if not (hits_folder / table.name).exists():
            continue
        hits = [(row[0], int(row[1])) for row in read_rows(hits_folder / table.name)]
        found = collections.defaultdict(list)
        delays = []
        for begin, end, _, phrase, place, *_ in read_rows(table):
            delay = find_delay(hits, int(begin), int(end), phrase)
            groups = ["all", phrase, "alone" if place == "alone" else "in a sentence"]
            for group in groups:
                found[group].append(delay is not None)
            # Only where the phrase comes last is the end of the call the end of the phrase.
            if delay is not None and place in ("alone", "end"):
                delays.append(delay)
        shares = [f"{100 * statistics.mean(found[group]):.1f}%"
                  for group in ["all", "Computer", "NumberOne", "alone", "in a sentence"]]
        times = [f"{delay:.0f}" for delay in find_middle_and_late(delays)] if delays else ["-", "-"]
        print(table.stem, len(found["all"]), *shares, *times, sep="\t")


if __name__ == "__main__":
    report(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
