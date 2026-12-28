"""A single Python worker per take. Return data to GRUVE, never keystrokes."""
from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path
import sys
import traceback

from ..core.files import prompt_drafts
from ..core.process import run
from .files import checked, program
from .runtime import Runtime
from .value import Value, plain


async def execute(plan, text, *, trace=False):
    return await launch(plan.root, plan.file, text, revision=plan.revision, trace=trace)


async def launch(root, file, text, *, revision="", draft=None, linked=None, trace=True):
    """Use stdin for source and speech. Kill the whole worker group on timeout or cancellation."""
    if revision and (draft is not None or linked):
        raise ValueError("A recording must run its saved version.")
    payload = dict(text=text, revision=revision, trace=trace, draft=draft,
                   linked={str(path): source for path, source in (linked or {}).items()})
    raw = await run([sys.executable, "-BP", "-m", "gruve.post.worker", str(root), str(file)],
                    json.dumps(payload, ensure_ascii=False), 90, cwd=checked(root, file, exists=draft is None).parent,
                    private=True)
    reply = json.loads(raw)
    if reply.get("error"):
        raise ValueError(reply["error"])
    return reply


async def evaluate(root, entry, data):
    entry = checked(root, entry, exists=data["draft"] is None)
    if data["revision"] and program(root, entry).revision != data["revision"]:
        raise ValueError("A referenced file changed.")
    engine = Runtime(root, trace=data["trace"])
    if data["draft"] is not None:
        engine.drafts[entry] = data["draft"]
    prompts = {}
    for name, source in data.get("linked", {}).items():
        path = checked(root, Path(name))
        if path == entry or data["revision"] or path.suffix not in (".py", ".md", ".txt"):
            raise ValueError("Invalid linked draft.")
        drafts = engine.drafts if path.suffix == ".py" else prompts
        drafts[path] = source
    token = prompt_drafts.set(prompts)
    try:
        outcome = await engine.evaluate(entry, Value(data["text"]))
    finally:
        prompt_drafts.reset(token)
    items = [dict(text=v.text, data=plain(v.data), ports=v.ports, origin=v.origin) for v in outcome.values]
    return dict(values=items, delivery=outcome.delivery, events=outcome.events)


def output(reply):
    """The intended paste wins. No text, an empty string and a failed run are distinct."""
    if reply["delivery"] is not None:
        return reply["delivery"]
    texts = [v["text"] for v in reply["values"] if v["text"] is not None]
    return "\n".join(texts) if texts else None


def explain(error, root):
    while isinstance(error, BaseExceptionGroup):
        error = error.exceptions[0]
    # Exception messages can echo the transcript, headers or a model response.
    # Return only a type and a source location to the recorder or editor.
    for frame in reversed(traceback.extract_tb(error.__traceback__)):
        path = Path(frame.filename)
        if path.is_relative_to(root):
            return f"{path.name} · line {frame.lineno} · {type(error).__name__}"
    if isinstance(error, SyntaxError):
        return f"Python syntax error on line {error.lineno}"
    if isinstance(error, FileNotFoundError):
        return "Missing file. Check the script paths and prompts."
    return f"Post-processor stopped · {type(error).__name__}"


def main():
    root, entry = map(Path, sys.argv[1:])
    # A print in a user module cannot corrupt the protocol or leak speech to an app log.
    with os.fdopen(os.dup(1), "wb") as output_stream, open(os.devnull, "wb") as null:
        os.dup2(null.fileno(), 1)
        try:
            result = asyncio.run(evaluate(root, entry, json.load(sys.stdin)))
            data = json.dumps(result, allow_nan=False, ensure_ascii=False).encode()
            if len(data) > 16 * 1024 * 1024:
                data = b'{"error":"Post-processor output is too large."}'
        except BaseException as exc:
            data = json.dumps(dict(error=explain(exc, root))).encode()
        output_stream.write(data)


if __name__ == "__main__":
    main()
