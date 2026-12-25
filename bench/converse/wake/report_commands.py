"""Counts how often "stop" and "over" are heard in the commands of `commands.py`, by the spotter
and by the recogniser, with and without the condition that the word stands alone between two
silences. "written" counts that one word, "all written" the whole command, such as "computer, stop".
A text that goes over several calls says nothing about one of them. Those calls are "unclear", and the
shares of the recogniser are without them.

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


def contains(words, command):
    """Whether the words of the command follow each other in the text."""
    places = range(len(words) - len(command) + 1)
    return any(words[place : place + len(command)] == command for place in places)


def report_condition(condition, calls, hits, texts):
    counts = collections.defaultdict(collections.Counter)
    spans = [(int(call[0]), int(call[1])) for call in calls]
    texts = [(int(row[0]), int(row[1]), say_words(row[3])) for row in texts]
    for (begin, end), (_, _, _, _, group, _, _, _, text) in zip(spans, calls):
        word = "over" if "over" in group else "stop"
        count = counts[group]
        count["calls"] += 1

        times = [at for name, at in hits if name.lower() == word and begin <= at <= end + LATEST]
        near = [row for row in texts if row[0] < end and row[1] > begin]
        is_short = any(last - first <= SHORT for first, last, _ in near)
        count["spotted"] += bool(times)
        count["spotted, short"] += bool(times) and is_short
        if any(sum(first < b and last > a for a, b in spans) > 1 for first, last, _ in near):
            continue
        words = [row for _, _, row in near]
        count["clear"] += 1
        count["written"] += any(word in row for row in words)
        command = say_words(text)
        count["all written"] += any(contains(row, command) for row in words)
        count["written alone"] += any(row == command for row in words)
        count["written last"] += any(row and row[-1] == word for row in words)

    def share(count, column, of):
        return f"{100 * count[column] / count[of]:.0f}%" if count[of] else "-"

    for group, count in counts.items():
        shares = [share(count, column, "calls") for column in ("spotted", "spotted, short")]
        shares += [share(count, column, "clear") for column in ("written", "all written", "written alone", "written last")]
        print(condition, group, count["calls"], *shares, count["calls"] - count["clear"], sep="\t")


print("condition\tgroup\tcalls\tspotted\tspotted, short\twritten\tall written\twritten alone\twritten last\tunclear")
calls_folder, hits_folder, texts_folder = map(pathlib.Path, sys.argv[1:4])
for path in sorted(hits_folder.glob("*.tsv")):
    hits = [(row[0], int(row[1])) for row in read_rows(path)]
    report_condition(path.stem, read_rows(calls_folder / path.name), hits,
                     read_rows(texts_folder / path.name))
