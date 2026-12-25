"""Counts how many calls the second listen accepts, per condition: with one question, and with a
second one a little later.

usage: report_confirmed.py CALLS CONFIRMED

CONFIRMED is a folder with <condition>.tsv from `gruve-wake-bench confirm`.
"""

import pathlib
import statistics
import sys

from report_calls import LATEST, RATE, find_middle_and_late
from report_speech import read_rows

GROUPS = ["Computer", "NumberOne", "alone"]
calls_folder, confirmed_folder = map(pathlib.Path, sys.argv[1:3])

print("condition\tcalls\tnoticed\taccepted at once\taccepted", *GROUPS, "median ms", "95% ms", sep="\t")
for path in sorted(confirmed_folder.glob("*.tsv")):
    hits = [(row[0], int(row[1]), row[2] == "found", row[3] == "found", int(row[6])) for row in read_rows(path)]
    results = []
    for begin, end, _, phrase, place, *_ in read_rows(calls_folder / path.name):
        own = [hit for hit in hits if hit[0] == phrase and int(begin) <= hit[1] <= int(end) + LATEST]
        at_once = [hit for hit in own if hit[2]]
        accepted = [hit for hit in own if hit[3]]
        delay = None
        if accepted and place in ("alone", "end"):
            delay = (accepted[0][1] - int(end)) * 1000 / RATE + accepted[0][4]
        results.append((phrase, place, bool(own), bool(at_once), bool(accepted), delay))

    def share(column, group=None):
        rows = [row for row in results if group in (None, row[0], row[1])]
        return f"{100 * statistics.mean(row[column] for row in rows):.1f}%"

    delays = [row[5] for row in results if row[5] is not None]
    times = [f"{delay:.0f}" for delay in find_middle_and_late(delays)]
    print(path.stem, len(results), share(2), share(3), share(4), *(share(4, group) for group in GROUPS), *times, sep="\t")
