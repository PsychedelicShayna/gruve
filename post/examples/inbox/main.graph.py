#!/usr/bin/env python3
"""Keep the two piles separate. This post-processor never requests a paste."""
from gruve.post import graph, node, paste, run, source

said = source()
sort = node("sort.py", said)
dates = node("line/main.graph.py", sort["calendar"], when="serial")
notes = node("line/main.graph.py", sort["note"])
process = graph(dates, notes)

if __name__ == "__main__":
    run(process)
