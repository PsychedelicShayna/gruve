"""One real dictation: run a post-processor on the words, and give back what to paste.

GRUVE gets here through the files that dictation.py writes for it. What became of every node is kept until
the next dictation, so that the editor can show what happened and try the same words again. That is only for
you to read, only until you log out, and only while GRUVE keeps a history at all.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from gruve.core import paths

from . import now
from .worker import perform, take_output

LONGEST = 80  # Seconds. GRUVE gives up after 90, and then nobody would know which node it was.


def find_folder():
    """Where the last dictations are kept. None if there is no place that is only for this user."""
    private = os.environ.get("XDG_RUNTIME_DIR")
    return Path(private) / "gruve-nodes" if private else None


def find_last(name):
    """The file with the last dictation through a post-processor, by its name in GRUVE, or None."""
    folder = find_folder()
    return folder and folder / f"{name}.json"


def is_history_on():
    from gruve.service.history import History
    try:
        return History(paths.state_folder() / "selection.json").enabled()
    except ValueError:  # GRUVE itself does not know which folder is the right one.
        return False


def keep(request, events):
    """Remember this dictation, in place of the one before."""
    place = find_last(request["name"])
    if not place:
        return
    if not is_history_on():
        place.unlink(missing_ok=True)
        return
    place.parent.mkdir(mode=0o700, exist_ok=True)
    texts = {now.folder.shorten(path): text for path, text in now.folder.loaded.items()}
    record = {**request, "when": time.time(), "texts": texts,
              "events": [event for event in events if event.get("state") != "running"]}
    descriptor, temporary = tempfile.mkstemp(dir=place.parent)  # Only its owner can read such a file.
    with os.fdopen(descriptor, "w", encoding="utf-8") as file:
        json.dump(record, file, ensure_ascii=False)
    os.replace(temporary, place)


def tell_failure(done):
    """Say which line did not work. The reason can contain what was dictated, so it stays in the editor."""
    where = f"{done['file']}, line {done['line']}" if done["file"] else "It could not be started"
    message = f"{where}. Choose Last dictation in gruve-nodes to see why."
    try:
        subprocess.Popen(["notify-send", "--app-name=GRUVE", "--", "The post-processor failed", message],
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except OSError:
        pass  # There is no desktop to say it on.


def main():
    request = json.loads(sys.stdin.buffer.read())
    channel, events = take_output(), []
    perform({**request, "real": True, "seconds": LONGEST}, events.append)
    done = events[-1]
    try:
        keep(request, events)
    except OSError:
        pass  # The words matter more than what we remember of them.
    print(json.dumps({"paste": done["paste"], "failed": done["state"] == "failed"}), file=channel, flush=True)
    if done["state"] == "failed":
        tell_failure(done)
    os._exit(0)


if __name__ == "__main__":
    main()
