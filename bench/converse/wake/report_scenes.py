"""Counts in how many scenes the three checks let a call through, and how often something else.

usage: report_scenes.py ANSWERS

ANSWERS is what `gruve-wake-bench witness` printed.
"""

import collections
import sys

from report_speech import read_rows

scenes = collections.defaultdict(lambda: collections.defaultdict(set))
other_wakes = collections.Counter()
for kind, louder, number, noticed, found, witness, whole, *_ in read_rows(sys.argv[1]):
    seen = scenes[kind, louder]
    seen["all"].add(number)
    wakes = found == "found" and witness != "Echo"
    if noticed == "call":
        seen["noticed"].add(number)
        if found == "found":
            seen["found"].add(number)
        if wakes:
            seen["wakes"].add(number)
        if wakes and whole == "Echo":
            seen["wakes, whole scene is an echo"].add(number)
    elif wakes:
        other_wakes[kind, louder] += 1

columns = ["all", "noticed", "found", "wakes", "wakes, whole scene is an echo"]
print("scene", "person louder by", *columns, "other wakes", sep="\t")
for key, seen in scenes.items():
    print(*key, *(len(seen[column]) for column in columns), other_wakes[key], sep="\t")
