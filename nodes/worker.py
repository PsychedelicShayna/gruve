"""One run in a process of its own. The request arrives as JSON, and each event leaves as a line of JSON.

The process ends as soon as the last event is written. What a node still does by then, such as a model
call that lost a race, ends with it.
"""
import json
import os
from pathlib import Path
import sys

from . import engine, loader, now, reader


class Printer:
    """Turns what a node prints into events, line by line."""

    encoding, errors = "utf-8", "replace"

    def __init__(self, tell):
        self.tell, self.pieces = tell, {}

    def write(self, text):
        task = now.running.get()
        name = task.id if task else ""
        *lines, rest = (self.pieces.pop(name, "") + text).split("\n")
        for line in lines:
            self.tell({"event": "print", "node": name, "text": line})
        if rest:
            self.pieces[name] = rest
        return len(text)

    def flush(self):
        pass

    def isatty(self):
        return False


def take_output():
    """Standard output for us alone. What nodes start writes to the errors instead, and reads nothing."""
    channel = os.fdopen(os.dup(1), "w", encoding="utf-8")
    os.dup2(2, 1)
    os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
    return channel


def fail(tell, error, file):
    """The post-processor could not even be loaded."""
    outcome = engine.explain(error, file, 1, "")
    tell({"event": "done", "ms": 0, "state": "failed", "paste": None, "returned": None, "why": outcome.why,
          "file": outcome.file, "line": outcome.line, "node": outcome.node})


def perform(request, tell):
    """Run request["file"] of the folder request["home"] on request["words"]."""
    folder = now.Folder(Path(request["home"]).resolve(), request.get("drafts") or ())
    loader.use_folder(folder)
    sys.stdout = sys.stderr = Printer(tell)
    file, name = str(folder.resolve(request["file"])), request.get("function") or "process"
    try:
        os.chdir(folder.home)  # A plain open("names.txt") is about this folder, whoever started us.
        reader.read(folder.read(file))  # Names the line of a syntax error in our own words.
        module = loader.load_file(file)
        function = getattr(module, name, None)
        if not callable(function):
            raise engine.Problem(f"there is no function `{name}` in this file")
    except reader.Refused as problem:
        fail(tell, engine.Failed(engine.Outcome("failed", None, problem.why, folder.shorten(file), problem.line)), file)
    except BaseException as error:
        fail(tell, error, file)
    else:
        engine.run_process(function, request["words"], tell, real=bool(request.get("real")),
                           seconds=request.get("seconds"))


def main():
    request = json.loads(sys.stdin.buffer.read())
    if request.get("alone"):
        os.setsid()  # So that whoever started us can end what the nodes started, too.
    channel = take_output()

    def tell(event):
        channel.write(json.dumps(event, ensure_ascii=False) + "\n")
        channel.flush()

    perform(request, tell)
    os._exit(0)


if __name__ == "__main__":
    main()
