"""Let GRUVE dictate through a post-processor of the folder.

GRUVE runs what is in a folder of its own. So that folder gets a small graph with a single node, which hands
the words to the real file, and a copy of what runs a graph. The real file stays where it is, and what you
save there counts for the next dictation. A list of everything that was written, with a checksum for each,
stays next to it: only that is ever changed or removed again.
"""
import ast
from collections import namedtuple
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

from gruve.core.process import installed, refuse_in_test

from . import links, reader, take
from .folder import read_text, write_text
from .writer import CannotEdit

RUNNER = "__init__", "now", "library", "reader", "engine", "loader", "worker", "take"
RECORD = "gruve-nodes.json"
# The models that GRUVE knows by name, for whoever they belong to, and those that the library asks by itself.
OWNERS = {"anthropic": "HAIKU", "openai": "LUNA", "openrouter": "JEV"}
USUAL = {"ask": "HAIKU", "score": "JEV"}

ENTRY = '''\
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

heard = source()
answer = node("{name}/run.py", heard)
out = paste(answer)
process = graph(out)

if __name__ == "__main__":
    run(process)
'''
NODE = '''\
"""Hands what you dictate to the post-processor in TARGET.

The editor gruve-nodes wrote this, and removes it when you choose "Stop using for dictation" there. What runs
the post-processor is in the folder `nodes` next to this file, so dictation does not need the editor.
"""
import json
import os
from pathlib import Path
import subprocess
import sys

from gruve.core.paths import python_path
{models}
TARGET = {target}
BEGIN = "import sys, gruve; gruve.__path__.insert(0, sys.argv[1]); from gruve.nodes.take import main; main()"


def process(value):
    done = subprocess.run([sys.executable, "-BP", "-c", BEGIN, str(Path(__file__).parent)], check=True,
                          input=json.dumps({{**TARGET, "words": value.text}}).encode(), stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, env={{**os.environ, "PYTHONPATH": python_path()}})
    reply = json.loads(done.stdout)
    if reply["paste"]:
        return value.with_text(reply["paste"])
    if reply["failed"]:
        raise RuntimeError("The post-processor failed.")
    return None
'''
MODELS = '''\
from gruve.post import {names}

ASKS = {names}  # GRUVE looks for these names, to say who gets to read what you dictate.
'''

# A file that GRUVE can dictate through. `name` is what GRUVE calls it, `before` what it used until then, and
# `files` are the checksums of everything that was written, by its path in GRUVE's folder.
Link = namedtuple("Link", "name file before files")


def find_sum(data):
    return hashlib.sha256(data).hexdigest()


def find_models(folder, path):
    """The models by which GRUVE knows whom a file can ask, together with everything that it imports."""
    found, waiting, known = set(), [path], set()
    while waiting:
        file = waiting.pop()
        if file in known:
            continue
        known.add(file)
        try:
            module = folder.read_module(file)
        except (reader.Refused, OSError, UnicodeDecodeError):
            continue
        waiting += links.find_imports(module, file)
        for node in ast.walk(module.tree):
            if isinstance(node, ast.Name) and node.id in OWNERS.values():
                found.add(node.id)
            elif isinstance(node, ast.Call):
                name = node.func.id if isinstance(node.func, ast.Name) else getattr(node.func, "attr", "")
                named = {one.arg: one.value for one in node.keywords}
                if name == "Model":
                    owner = named.get("provider") or next(iter(node.args), None)
                    found.add(OWNERS.get(getattr(owner, "value", None)))
                elif name in USUAL and "model" not in named and len(node.args) < (3 if name == "ask" else 2):
                    found.add(USUAL[name])
    return sorted(found - {None})


class Dictation:
    """What GRUVE dictates through, of the files in one folder. `presets` is where GRUVE looks for it."""

    def __init__(self, folder, presets):
        self.folder, self.presets = folder, Path(presets).expanduser().absolute()

    # What is there -------------------------------------------------------------------------

    def find_links(self):
        """{path: Link} for each file of this folder that GRUVE knows."""
        found = {}
        for place in sorted(self.presets.glob(f"*/{RECORD}")):
            try:
                made = json.loads(read_text(place))
                if made["home"] == str(self.folder.home):
                    found[made["file"]] = Link(place.parent.name, made["file"], made["before"], made["files"])
            except (OSError, ValueError, KeyError, TypeError):
                continue  # Not one of ours.
        return found

    def find_active(self):
        """What GRUVE dictates through now, as the name of a file in its folder, or ''."""
        try:
            return Path(os.readlink(self.presets.parent / "active-preset")).name
        except OSError:
            return ""

    def is_active(self, link):
        return self.find_active() == f"{link.name}.post.py"

    def read_last(self, link):
        """The last dictation through a file, or None. See take.keep."""
        place = take.find_last(link.name)
        try:
            last = json.loads(read_text(place)) if place else None
        except (OSError, ValueError):
            return None
        return last if last and (last["home"], last["file"]) == (str(self.folder.home), link.file) else None

    # Writing -------------------------------------------------------------------------------

    def use(self, path, name=""):
        """Put a file into GRUVE's list. Raises CannotEdit if something else has that name there."""
        link = self.find_links().get(path)
        if not link:
            name = name or Path(path).stem
            self.check_free(name)
            if not self.presets.exists():
                self.ask_gruve()  # It puts its own examples there, but only into a new folder.
            link = Link(name, path, self.find_active(), {})
        self.write(link)
        return self.find_links()[path]

    def check_free(self, name):
        if not name.replace("-", "_").isidentifier():
            raise CannotEdit("Use letters, digits, - and _, and start with a letter.")
        if any(os.path.lexists(self.presets / one) for one in (name, f"{name}.post.py")):
            raise CannotEdit(f"GRUVE already has a `{name}`, which was not made here.")

    def make_texts(self, link):
        """Everything that GRUVE needs for a link. The part that it looks for comes last."""
        target = {"home": str(self.folder.home), "file": link.file, "name": link.name}
        models = ", ".join(find_models(self.folder, link.file))
        texts = {f"{link.name}/nodes/{one}.py": read_text(Path(__file__).with_name(f"{one}.py")) for one in RUNNER}
        texts[f"{link.name}/run.py"] = NODE.format(target=target, models=MODELS.format(names=models) if models else "")
        texts[f"{link.name}.post.py"] = ENTRY.format(name=link.name)
        return texts

    def write(self, link):
        """Write what is missing or out of date. What somebody else changed there stays as it is."""
        texts = self.make_texts(link)
        wanted = {path: find_sum(text.encode()) for path, text in texts.items()}
        there = {path: self.read_sum(path) for path in (*wanted, *link.files)}
        ours = {path: known for path, known in wanted.items() if there[path] in (None, known, link.files.get(path))}
        old = [path for path in link.files if path not in wanted and there[path] == link.files[path]]
        kept = {path: known for path, known in link.files.items() if path not in old}
        record = {"home": str(self.folder.home), "file": link.file, "before": link.before, "files": {**kept, **ours}}
        text = json.dumps(record, ensure_ascii=False, indent=1) + "\n"
        place = self.presets / link.name / RECORD
        if self.read_sum(place) != find_sum(text.encode()):
            place.parent.mkdir(parents=True, exist_ok=True)
            write_text(place, text)  # First, so that nothing is ever there that we do not know of.
        for path in ours:
            if there[path] != wanted[path]:
                (self.presets / path).parent.mkdir(exist_ok=True)
                write_text(self.presets / path, texts[path])
        entry = self.presets / f"{link.name}.post.py"
        if entry.name in ours and not os.access(entry, os.X_OK):
            entry.chmod(entry.stat().st_mode | 0o111)
        for path in old:
            (self.presets / path).unlink()

    def read_sum(self, path):
        try:
            return find_sum((self.presets / path).read_bytes())
        except FileNotFoundError:
            return None

    def refresh(self):
        """Bring everything up to date with this version of the runner, and with the models that the files ask."""
        for link in self.find_links().values():
            self.write(link)

    def follow_moves(self, move):
        """Files of the folder have other paths now. `move` gives the new one, or None."""
        for link in self.find_links().values():
            if new := move(link.file):
                self.write(link._replace(file=new))

    def remove(self, link):
        """Take back exactly what was written. Gives the paths that somebody else changed, which stay."""
        changed = []
        for path, known in reversed(link.files.items()):  # What GRUVE looks for goes first.
            is_inside = path == f"{link.name}.post.py" or path.startswith(f"{link.name}/") and ".." not in path
            there = self.read_sum(path) if is_inside else None
            if there == known:
                (self.presets / path).unlink()
            elif there:
                changed.append(path)
        (self.presets / link.name / RECORD).unlink()
        for folder in (f"{link.name}/nodes", link.name):
            try:
                (self.presets / folder).rmdir()
            except OSError:
                pass  # Something is still in there, and it is not ours.
        last = take.find_last(link.name)
        if last:
            last.unlink(missing_ok=True)
        return changed

    # GRUVE itself --------------------------------------------------------------------------

    def ask_gruve(self, *words):
        """Let GRUVE's own command look at its folder, or choose what it dictates through. Gives why not, or ''."""
        if self.presets.name != "presets":
            return "it would look in another folder"
        try:
            program = shutil.which("gruve") or installed("gruve", "bnuuy-stt")
            refuse_in_test(program)
            done = subprocess.run([program, "--config", self.presets.parent / "config.toml", "preset", *words],
                                  stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10)
        except FileNotFoundError:
            return "it is not installed here"
        except (OSError, subprocess.TimeoutExpired):
            return "it did not answer"
        said = done.stderr.strip().splitlines()
        return "" if not done.returncode else said[-1].removeprefix("gruve: ") if said else "it did not say why"

    def select(self, link):
        """From now on, dictate through this. Gives why that did not work, or ''."""
        return self.ask_gruve(f"{link.name}.post.py")

    def let_go(self, link):
        """If GRUVE dictates through this, let it use what it used before. Gives (that name or '', why not or '')."""
        if not self.is_active(link):
            return "", ""
        before = link.before if link.before and (self.presets / link.before).exists() else ""
        return before, self.ask_gruve(before or "none")
