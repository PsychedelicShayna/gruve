#!/usr/bin/env python3
"""Collect the subject and open questions in a reading note. Everything runs locally."""
from gruve.post import graph, node, paste, run, source

said = source()
headline = node("headline.py", said)
questions = node("questions.py", said)
card = node("card.py", headline, questions, when="all")
deliver = paste(card)
process = graph(deliver)

if __name__ == "__main__":
    run(process)
