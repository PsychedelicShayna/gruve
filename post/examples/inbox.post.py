#!/usr/bin/env python3
"""Keep the two piles separate. This post-processor never requests a paste."""
from gruve.post import graph, node, paste, run, source

said = source()
sort = node("inbox/sort.py", said)
dates = node("inbox/line.post.py", sort["calendar"], when="serial")
notes = node("inbox/line.post.py", sort["note"])
process = graph(dates, notes)

if __name__ == "__main__":
    run(process)
