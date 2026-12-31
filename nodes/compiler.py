"""Compile Coconut to Python when a graph is saved. Running a graph never needs Coconut.

Coconut lives in its own environment. One helper process stays open while the editor is, because
loading the compiler takes longer than using it.
"""
from __future__ import annotations

import atexit
import json
import os
from pathlib import Path
import shutil
import site
import subprocess
import threading

from .code import digest
from .spec import NodeProblem

HELPER = r'''
import json, sys
from coconut import api
from coconut.constants import VERSION
from coconut.exceptions import CoconutException
api.setup(target="sys", no_tco=True)
print(json.dumps({"version": VERSION}), flush=True)
for line in sys.stdin:
    try:
        reply = {"python": api.parse(json.loads(line), "block")}
    except CoconutException as error:
        reply = {"error": str(error)}
    except Exception as error:
        reply = {"error": type(error).__name__ + ": " + str(error)}
    print(json.dumps(reply), flush=True)
'''


def places():
    """Where Coconut can be: GRUVE's own environment first, then the one the person installed."""
    if chosen := os.environ.get("GRUVE_COCONUT"):
        yield Path(chosen)
    data = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    yield data / "gruve/coconut/bin/python"
    for command in (shutil.which("coconut"), Path(site.getuserbase()) / "bin/coconut"):
        if command and Path(command).is_file():
            first = Path(command).read_bytes().split(b"\n", 1)[0].decode(errors="replace")
            if first.startswith("#!") and " " not in first.strip():
                yield Path(first[2:].strip())


def interpreter():
    return next((path for path in places() if path.is_file() and os.access(path, os.X_OK)), None)


class Compiler:
    def __init__(self):
        self.process, self.version, self.lock = None, "", threading.Lock()
        self.memory = {}

    def start(self):
        python = interpreter()
        if python is None:
            raise NodeProblem("Coconut is not installed, so this graph cannot be saved. Install it with: pipx install coconut")
        self.process = subprocess.Popen([str(python), "-c", HELPER], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, text=True)
        atexit.register(self.close)
        greeting = self.process.stdout.readline()
        if not greeting:
            self.close()
            raise NodeProblem("Coconut did not start.")
        self.version = json.loads(greeting)["version"]

    def close(self):
        process, self.process = self.process, None
        if process:
            process.stdin.close()
            try:
                process.wait(2)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            process.stdout.close()
            atexit.unregister(self.close)

    def body(self, text):
        """The Python of one file. The same text is compiled once."""
        with self.lock:
            if text in self.memory:
                return self.memory[text]
            if self.process is None or self.process.poll() is not None:
                self.start()
            self.process.stdin.write(json.dumps(text) + "\n")
            self.process.stdin.flush()
            reply = self.process.stdout.readline()
            if not reply:
                self.close()
                raise NodeProblem("Coconut stopped while it compiled this graph.")
            reply = json.loads(reply)
            if "error" in reply:
                raise NodeProblem("Coconut: " + reply["error"].strip())
            if len(self.memory) > 200:
                self.memory.clear()
            self.memory[text] = reply["python"]
            return reply["python"]


compiler = Compiler()

RUN = '''
if __name__ == "__main__":
    from gruve.nodes.run import terminal
    terminal({name})
'''


def compiled(text: str, name: str, *, entry=False) -> str:
    """The complete Python file for a .coco file."""
    body = compiler.body(text)
    lines = ["#!/usr/bin/env python3"] if entry else []
    lines.append(f"# Compiled from {name} by Coconut {compiler.version}. Edit that file, or the graph in Studio. sha256:{digest(text)}")
    used = [word for word in ("_coconut_partial", "_coconut_base_compose") if word in body]
    if used:
        lines.append(f"from gruve.nodes.operators import {', '.join(used)}")
    unknown = {word for word in __import__("re").findall(r"\b_coconut\w*", body)} - set(used) - {"_coconut_x"}
    if unknown:
        raise NodeProblem(f"This Coconut needs its own helper library ({', '.join(sorted(unknown)[:3])}), which a graph does not carry. "
                          "Write that part as a Python node.")
    return "\n".join(lines) + "\n" + body.strip() + "\n" + (RUN.format(name="process") if entry else "")
