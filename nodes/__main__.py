"""The command: `gruve-nodes` opens the editor, and `gruve-nodes run notes.py < words` runs a post-processor."""
import argparse
import os
from pathlib import Path
import sys

from gruve.core import paths


def default_home():
    """A folder for your post-processors. It starts empty, and GRUVE's own stay where they are."""
    return paths.data_home() / "gruve-nodes"


def parse(arguments):
    if arguments[:1] == ["run"]:
        parser = argparse.ArgumentParser(prog="gruve-nodes run", description=(
            "Run a post-processor on the words from standard input. What it would paste goes to standard output. "
            "GRUVE previews @effect functions unless you use --real. Other Python runs normally. "
            "Model calls send text to providers and may cost money."))
        parser.add_argument("file", type=Path, help="the post-processor, from here or from the folder")
        parser.add_argument("--home", type=Path,
                            help="where its imports start (default: your folder, or the one that the file is in)")
        parser.add_argument("--function", default="process", help="run another graph or function of the file")
        parser.add_argument("--real", action="store_true", help="also copy, notify, append and so on")
        parser.add_argument("--trace", action="store_true", help="say what became of every node")
        return parser.parse_args(arguments[1:])
    parser = argparse.ArgumentParser(prog="gruve-nodes", description=(
        "Edit post-processors: files on the left, the graph in the middle, its source on the right."),
        epilog="gruve-nodes run --help says how to run one without the editor.")
    parser.add_argument("file", nargs="?", type=Path, help="open this file")
    parser.add_argument("--home", type=Path, default=default_home(), help="the folder to edit (default: %(default)s)")
    parser.add_argument("--gruve-presets", type=Path, default=paths.config_home() / "gruve/presets", metavar="DIR",
                        help="where GRUVE looks for post-processors to dictate with (default: %(default)s)")
    parser.add_argument("--ui-map", type=Path, metavar="FILE",
                        help="keep a list of what is on the screen, and where, in FILE")
    return parser.parse_args(arguments)


class Report:
    """Shows a run to somebody at a terminal: the paste as output, and all else as messages."""

    def __init__(self, output, messages, is_tracing):
        self.output, self.messages, self.is_tracing, self.done = output, messages, is_tracing, None

    def say(self, words):
        print(words, file=self.messages, flush=True)

    def hear(self, event):
        kind = event["event"]
        if kind == "print":
            self.say(event["text"])
        elif kind == "effect" and event["name"] != "paste":
            others = "".join(f", {other}" for other in event["others"])
            self.say(f"{'would ' if event['held'] else ''}{event['name']}: {event['value']}{others}")
        elif kind == "node" and self.is_tracing and event["state"] != "running":
            for name, what in self.describe(event):
                self.say(f"{event['ms']:>6} ms  {name} = {what}")
        elif kind == "done":
            self.done = event

    @staticmethod
    def describe(event):
        """What a node gave, for each of its wires."""
        if event.get("parts"):
            return [(name, "nothing" if value is None else repr(value)) for name, value in event["parts"].items()]
        if "value" in event:
            what = repr(event["value"])
        elif event["why"].startswith("did not run"):  # The reason is in another line.
            what = event["why"]
        else:
            place = f" ({event['file']}:{event['line']})" if event["state"] == "failed" else ""
            what = f"{event['state']}: {event['why']}{place}"
        return [(event["node"], what)]

    def finish(self):
        """Say how it ended, as text and as a status."""
        done = self.done
        if done["paste"]:
            print(done["paste"], file=self.output, flush=True)
        elif done["state"] != "failed":
            self.say("Nothing to paste.")
        if done["state"] == "failed":
            self.say(f"{done['file']}:{done['line']}: {done['why']}")
        return int(done["state"] == "failed")


def run(options):
    from .worker import perform, take_output
    home = options.home or default_home()
    file = options.file if options.file.is_file() else home / options.file
    if not file.is_file():
        raise SystemExit(f"There is no {options.file} here or in {home}.")
    file = file.resolve()
    if not file.is_relative_to(home.resolve()):
        if options.home:
            raise SystemExit(f"{file} is not in {home}.")
        home = file.parent
    words = sys.stdin.read().removesuffix("\n")
    report = Report(take_output(), sys.stderr, options.trace)
    perform({"home": str(home), "file": str(file), "words": words, "function": options.function, "real": options.real},
            report.hear)
    os._exit(report.finish())  # A node that lost a race may still be at work, and nobody waits for it.


def main():
    options = parse(sys.argv[1:])
    if sys.argv[1:2] == ["run"]:
        run(options)
    from .editor.window import start
    raise SystemExit(start(options))


if __name__ == "__main__":
    main()
