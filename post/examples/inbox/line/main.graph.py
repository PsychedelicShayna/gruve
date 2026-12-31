#!/usr/bin/env python3
"""A graph can be a node. The parent uses this one twice."""
from gruve.post import graph, node, paste, run, source

said = source()
format_line = node("line.py", said)
process = graph(format_line)

if __name__ == "__main__":
    run(process)
