#!/usr/bin/python3 -PS
"""Haiku on the Anthropic API. Edit system-prompt.md beside this file to change cleanup."""

import os
from gruve.shape.filters.cleanup import clean, instructions, run


def transform(text: str) -> str:
    return clean(text, prompt=instructions(__file__), provider='anthropic', model='claude-haiku-5-5',
                 effort=os.getenv('CLEANUP_EFFORT', 'low'), thinking=os.getenv('CLEANUP_THINKING', 'disabled'))


if __name__ == '__main__':
    raise SystemExit(run(transform))
