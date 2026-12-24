"""Counts how often "stop" and "over" are heard in the commands of `commands.py`, by the spotter
and by the recogniser, with and without the condition that the word stands alone between two
silences.

usage: report_commands.py CALLS HITS TRANSCRIPTS

The last two are folders with <condition>.tsv from `gruve-wake-bench` with `spot` and
`transcribe`.
"""

import collections
import pathlib
import re
import sys

from report_calls import LATEST, RATE
from report_speech import read_rows

# The longest stretch that can hold one word: the detector adds 0.1 s in front.
SHORT = RATE * 13 // 10


def say_words(text):
    return re.findall(r"[a-z0-9']+", text.lower())


def report_condition(condition, calls, hits, texts):
    counts = collections.defaultdict(collections.Counter)
    for begin, end, _, _, group, *_ in calls:
        begin, end = int(begin), int(end)
        word = "over" if "over" in group else "stop"
        count = counts[group]
        count["calls"] += 1

        times = [at for name, at in hits if name.lower() == word and begin <= at <= end + LATEST]
        near = [row for row in texts if int(row[0]) < end and int(row[1]) > begin]
        is_short = any(int(row[1]) - int(row[0]) <= SHORT for row in near)
        words = [say_words(row[3]) for row in near]
        count["spotted"] += bool(times)
        count["spotted, short"] += bool(times) and is_short
        count["written"] += any(word in row for row in words)
        count["written alone"] += any(row == [word] for row in words)
        count["written last"] += any(row and row[-1] == word for row in words)

    columns = ["spotted", "spotted, short", "written", "written alone", "written last"]
    for group, count in counts.items():
        shares = [f"{100 * count[column] / count['calls']:.0f}%" for column in columns]
        print(condition, group, count["calls"], *shares, sep="\t")


print("condition\tgroup\tcalls\tspotted\tspotted, short\twritten\twritten alone\twritten last")
calls_folder, hits_folder, texts_folder = map(pathlib.Path, sys.argv[1:4])
for path in sorted(hits_folder.glob("*.tsv")):
    hits = [(row[0], int(row[1])) for row in read_rows(path)]
    report_condition(path.stem, read_rows(calls_folder / path.name), hits,
                     read_rows(texts_folder / path.name))
