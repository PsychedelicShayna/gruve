"""A single Python worker per take. Return data to GRUVE, never keystrokes."""
from __future__ import annotations

import asyncio
from contextlib import nullcontext
import json
import os
from pathlib import Path
import re
import sys
import tempfile

from ..core.files import prompt_drafts
from ..core.process import run
from .files import checked, program
from .runtime import Runtime, cause, drawn, place
from .transcript import NodeError, Transcript, plain


class Failed(ValueError):
    """A post-processor that stopped. `events` is what a trace saw until then."""

    def __init__(self, message, events=()):
        super().__init__(message)
        self.events = events


async def execute(plan, text, *, trace=False, supervise=None):
    if supervise is None:
        return await launch(plan.root, plan.file, text, revision=plan.revision, trace=trace)

    # Only the recorder can take ownership of the worker after a foreground
    # reply. A normal worker must still exit successfully before delivery.
    ready = asyncio.get_running_loop().create_future()

    def publish(raw):
        result = json.loads(raw)
        if result.get("deferred") and not result.get("error"):
            ready.set_result(result)

    task = asyncio.create_task(launch(plan.root, plan.file, text, revision=plan.revision,
                                      trace=trace, on_output=publish))
    try:
        await asyncio.wait((ready, task), return_when=asyncio.FIRST_COMPLETED)
        if ready.done():
            supervise(task)
            return ready.result()
        return task.result()
    except BaseException:
        task.cancel()
        await asyncio.gather(task, return_exceptions=True)
        raise


# How long a whole run may take. A graph that gives a request longer is given longer too.
SECONDS = 90


def allowed(sources):
    """Ninety seconds, plus every timeout= written in these sources.

    A timeout that is not written out as a number, because it is wired from another node, allows for the
    longest a request can ask for.
    """
    asked = [value.strip() for source in sources for value in re.findall(r"\btimeout\s*=\s*([^,)\n]+)", source)]
    asked = [value for value in asked if value != "None"]
    try:
        return SECONDS + sum(float(value) for value in asked)
    except ValueError:
        return SECONDS + 600 * len(asked)


async def launch(root, file, text, *, revision="", draft=None, linked=None, trace=True, on_output=None):
    """Use stdin for source and speech. On timeout or cancellation, kill the whole worker group and what it started."""
    if revision and (draft is not None or linked):
        raise ValueError("A recording must run its saved version.")
    payload = dict(text=text, revision=revision, trace=trace, draft=draft, early=on_output is not None,
                   linked={str(path): source for path, source in (linked or {}).items()})
    entry = checked(root, file, exists=draft is None)
    folder = entry.parent
    seconds = allowed([draft if draft is not None else entry.read_text(encoding="utf-8"), *payload["linked"].values()])
    # A post-processor that was never saved has no folder yet. Its files must not
    # land in the library before that, so give the trial an empty one.
    with (nullcontext(folder) if folder.is_dir() else tempfile.TemporaryDirectory(prefix="gruve-trial-")) as cwd:
        raw = await run([sys.executable, "-BP", "-m", "gruve.post.worker", str(root), str(file)],
                        json.dumps(payload, ensure_ascii=False), seconds, cwd=cwd, private=True, on_output=on_output, family=True)
    reply = json.loads(raw)
    if reply.get("error"):
        raise Failed(reply["error"], reply.get("events", ()))
    return reply


async def evaluate(root, entry, data, stream=None):
    entry = checked(root, entry, exists=data["draft"] is None)
    if data["revision"] and program(root, entry).revision != data["revision"]:
        raise ValueError("A referenced file changed.")
    engine = Runtime(root, trace=data["trace"])
    if data["draft"] is not None:
        engine.drafts[entry] = data["draft"]
    prompts = {}
    for name, source in data.get("linked", {}).items():
        path = checked(root, Path(name), exists=data["draft"] is None)
        if path == entry or data["revision"] or path.suffix not in (".py", ".md", ".txt"):
            raise ValueError("Invalid linked draft.")
        drafts = engine.drafts if path.suffix == ".py" else prompts
        drafts[path] = source
    def release(outcome):
        # Closing the sole protocol fd lets the daemon unblock the queue while
        # the same worker finishes its pending jobs under the original deadline.
        write(stream, dict(serialize(outcome), deferred=True))
        stream.close()

    token = prompt_drafts.set(prompts)
    try:
        if data["revision"] and drawn(engine.load(entry)):
            # Every node is in memory now. What was read must be what was recorded, also when a file changed just then.
            if program(root, entry).revision != data["revision"]:
                raise NodeError("A node was changed while this was starting. Nothing was run.")
            sys.modules["gruve.nodes.mine"].hold()
        outcome = await engine.evaluate(entry, Transcript(data["text"]), release=release if data.get("early") else None)
    except Exception as error:
        if stream and stream.closed:
            raise
        return dict(error=explain(error, root), events=engine.events)
    finally:
        prompt_drafts.reset(token)
    return None if stream and stream.closed else serialize(outcome)


def serialize(outcome):
    items = [dict(text=v.text, data=plain(v.data), ports=v.ports, origin=v.origin) for v in outcome.values]
    return dict(values=items, pastes=outcome.pastes, delivery=outcome.delivery, events=outcome.events)


def output(reply):
    """The intended paste wins. No text, an empty string and a failed run are distinct."""
    if reply["delivery"] is not None:
        return reply["delivery"]
    texts = [v["text"] for v in reply["values"] if v["text"] is not None]
    return "\n".join(texts) if texts else None


def explain(error, root):
    error = cause(error)
    # Exception messages can echo the transcript, headers or a model response.
    # Return only a type and a source location to the recorder or editor. The library's own errors
    # are the exception: they say what to change, and without them the cause cannot be found.
    from .endpoints import PostError
    written = (NodeError, nodes.NodeProblem) if (nodes := sys.modules.get("gruve.nodes.spec")) else NodeError
    if isinstance(error, written):
        return str(error)
    # These two kinds are written to be shown. They describe the request or the node, never the words.
    what = str(error) if isinstance(error, PostError) else type(error).__name__
    if at := place(error, root):
        return f"{at[0]} · line {at[1]} · {what}"
    if isinstance(error, SyntaxError):
        return f"Python syntax error on line {error.lineno}"
    if isinstance(error, FileNotFoundError):
        return "Missing file. Check the script paths and prompts."
    return what if isinstance(error, PostError) else f"Post-processor stopped · {type(error).__name__}"


def write(stream, result):
    data = json.dumps(result, allow_nan=False, ensure_ascii=False).encode()
    if len(data) > 16 * 1024 * 1024:
        raise ValueError("Post-processor output is too large.")
    stream.write(data)


def main():
    root, entry = map(Path, sys.argv[1:])
    # A print in a user module cannot corrupt the protocol or leak speech to an app log.
    with os.fdopen(os.dup(1), "wb") as output_stream, open(os.devnull, "wb") as null:
        os.dup2(null.fileno(), 1)
        try:
            result = asyncio.run(evaluate(root, entry, json.load(sys.stdin), output_stream))
            if not output_stream.closed:
                write(output_stream, result)
        except BaseException as exc:
            if output_stream.closed:
                raise SystemExit(1) from None
            write(output_stream, dict(error=explain(exc, root)))


if __name__ == "__main__":
    main()
