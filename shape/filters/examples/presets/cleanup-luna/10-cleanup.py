#!/usr/bin/python3 -PS
"""Luna on the priority OpenAI API. Edit system-prompt.md beside this file to change cleanup."""

from gruve.shape.filters.cleanup import clean, instructions, run


def transform(text: str) -> str:
    return clean(text, prompt=instructions(__file__), provider='openai', model='gpt-6-luna',
                 effort='low', tier='priority')


if __name__ == '__main__':
    raise SystemExit(run(transform))
