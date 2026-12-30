"""Turn one dictation event stream into live GRUVE overlay events."""
import argparse
import contextlib
import json
import queue
import threading
from pathlib import Path
import signal
import subprocess
import sys
import time

OVERLAY = Path(__file__).resolve().parents[2] / "apps/overlay/target/release/gruve-overlay"


class Preview:
    def __init__(self, send):
        self.send = send
        self.seq = self.audio = 0
        self.segments = {}
        self.revisions = {}
        self.done = False
        self.event("dictation", active=True)

    def event(self, kind, **fields):
        self.seq += 1
        self.send({"v": 1, "seq": self.seq, "mono_ms": time.monotonic_ns() // 1_000_000,
                   "audio": self.audio, "cause": None, "event": {"type": kind, **fields}})

    def instruct(self, words):
        """Name the spoken ending of a voice take in the status line."""
        self.event("notice", text="voice take", hint=words, problem=None)

    def update(self, entry):
        if self.done:
            raise ValueError("Update after Done")
        if entry["type"] == "done":
            self.done = True
            for number in self.unfinished():
                self.event("text.failed", seg=number, problem="recognition")
            self.event("dictation", active=False)
            return
        if entry["type"] != "segment" or entry["state"] not in ("listening", "pending", "text", "corrected"):
            raise ValueError("Unknown preview update")

        if (not isinstance(entry["text"], str)
                or any(type(entry[k]) is not int or not 0 <= entry[k] < 2**64
                       for k in ("id", "from", "to"))
                or entry["from"] > entry["to"]):
            raise ValueError("Invalid preview segment")
        entry["text"].encode("utf-8")
        number, state = entry["id"], entry["state"]
        old = self.segments.get(number)
        self.segments[number] = entry
        self.audio = max(self.audio, entry["to"])
        if old is None:
            self.event("speech.start", seg=number, sample=entry["from"])
        if state == "listening":
            self.event("speech.level", seg=number, sample=entry["to"], prob=1.0)
        elif old is None or old["state"] == "listening":
            self.event("speech.end", seg=number, **{"from": entry["from"], "to": entry["to"]})
        final = state in ("text", "corrected")
        if final or entry["text"] or (old and old["text"]):
            rev = self.revisions.get(number, 0) + 1
            self.revisions[number] = rev
            self.event("text.segment", seg=number, rev=rev, text=entry["text"],
                       last=final, witness="clear")

    def unfinished(self):
        return [i for i, e in self.segments.items() if e["state"] in ("pending", "listening")]

    def transcript(self):
        if not self.done or self.unfinished():
            raise ValueError("Incomplete dictation")
        return " ".join(e["text"] for _, e in sorted(self.segments.items()) if e["text"])


@contextlib.contextmanager
def window():
    """The display can fall behind or disappear without holding up recognition."""
    try:
        process = subprocess.Popen([OVERLAY, "play", "/dev/stdin"], stdin=subprocess.PIPE,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                   start_new_session=True, bufsize=0)
    except OSError:
        print("Overlay unavailable, continuing dictation", file=sys.stderr)
        yield Preview(lambda line: None)
        return

    # The writer can wait for font loading or a busy X server. The recognizer
    # never waits for it. Reserve space for text during fast WAV playback.
    lines = queue.Queue(maxsize=512)
    closed = threading.Event()
    drained = threading.Event()

    def write():
        try:
            with process.stdin:
                while (line := lines.get()) is not None:
                    data = memoryview((json.dumps(line, ensure_ascii=False) + "\n").encode())
                    while data:
                        data = data[process.stdin.write(data):]
        except OSError:
            print("Overlay disconnected, continuing dictation", file=sys.stderr)
        finally:
            closed.set()
            drained.set()
            process.wait()

    def send(line):
        if closed.is_set():
            return
        if lines.qsize() >= 128 and line["event"]["type"] == "speech.level":
            return
        try:
            lines.put_nowait(line)
        except queue.Full:
            closed.set()
            print("Overlay fell behind, continuing dictation", file=sys.stderr)
            process.kill()

    threading.Thread(target=write, daemon=True).start()
    try:
        yield Preview(send)
    finally:
        if not closed.is_set():
            try:
                lines.put_nowait(None)
            except queue.Full:
                process.kill()
            # Do not wait for the window to finish fading after EOF.
            drained.wait(0.05)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--overlay", action="store_true", help="Display the preview and print final text once")
    args = parser.parse_args()
    # Ctrl-C on the pipeline asks the producer to stop. Drain its final replies.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    with contextlib.ExitStack() as stack:
        preview = (stack.enter_context(window()) if args.overlay else
                   Preview(lambda line: print(json.dumps(line), flush=True)))
        for line in sys.stdin:
            preview.update(json.loads(line))
        if args.overlay:
            print(preview.transcript(), flush=True)
        elif not preview.done:
            raise ValueError("Missing Done")


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, ValueError, TypeError):
        sys.exit("Could not finish the dictation preview")
