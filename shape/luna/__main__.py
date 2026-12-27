"""Explicit typed replay. No microphone, real delivery, history or command dispatch."""
import argparse
import asyncio
import json
import sys

from .session import Session


async def replay(transcripts, *, repairs=False, context="", emit=print, api=None, timeout=6):
    def show(frame, reading):
        emit(json.dumps(dict(draft=frame.text, signal=reading.label, score=reading.score,
                             complete=reading.complete), ensure_ascii=False))

    editor = Session(show, repairs=repairs, context=context, api=api)
    try:
        for text in transcripts[:-1]:
            editor.update(text, stable=True)
            if editor.task:
                await editor.task
        result = await editor.finish(transcripts[-1], timeout=timeout)
        emit(json.dumps(dict(result=result.text, warning=result.warning), ensure_ascii=False))
        return int(bool(result.warning))
    finally:
        await editor.close()


def main():
    p = argparse.ArgumentParser(description=__doc__, epilog=(
        'Pass one JSON array of cumulative transcript strings on stdin. '
        'Use synthetic examples. Drafts and scores are printed on stdout.'))
    p.add_argument("--openai", required=True, action="store_true",
                   help="Send this replay to OpenAI for scoring and editing (uses API credits)")
    p.add_argument("--repairs", action="store_true", help="Also try passive name corrections")
    args = p.parse_args()
    try:
        transcripts = json.load(sys.stdin)
        if not (type(transcripts) is list and transcripts and all(type(t) is str for t in transcripts)):
            raise ValueError
    except (ValueError, UnicodeError):
        p.error("Expected a nonempty JSON array of strings")
    return asyncio.run(replay(transcripts, repairs=args.repairs))


if __name__ == "__main__":
    raise SystemExit(main())
