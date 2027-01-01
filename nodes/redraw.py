"""Draw a post-processor that was written in Python as a graph of nodes that sends the same request.

Most post-processors do one thing: they put the words between <transcript> tags, send them with a prompt
file to one model, take the tags off the answer and paste it. GRUVE wrote two versions of that file, and
people changed the model, its settings and the prompt. Both versions are recognised here to the letter,
apart from those values. Any other file stays as it is, because a drawing that does almost the same is worse
than code that does the right thing.
"""
from __future__ import annotations

import ast
from contextlib import suppress
from dataclasses import dataclass, field
import os
from pathlib import Path
import time

from ..core import files as disk
from ..post import calls, migrate
from ..shape.filters import chain
from ..shape.filters.stages import DRAWING, ENTRY
from . import prelude, store
from .graph import INTO, Graph, Link
from .mine import put

SHAPES = ("""
async def process(said: str) -> str:
    chat = Conversation(system=prompt("F"))
    chat.append_user(f"<transcript>\\n{said.strip()}\\n</transcript>")
    reply = await endpoints.E.send(chat)
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()
""", """
async def process(value: Transcript) -> Transcript:
    instructions = prompt("F")
    words = (value.text or "").strip()
    if not words or not instructions.strip():
        raise ValueError("M")
    transcript = f"<transcript>\\n{words}\\n</transcript>"
    chat = Conversation(system=instructions)
    chat.append_user(transcript)
    reply = (await endpoints.E.send(chat)).text
    cleaned = unwrap_transcript(reply)
    if not cleaned or "\\x00" in cleaned:
        raise ValueError("M")
    return value.with_text(cleaned)
""")
IMPORTS = ("gruve.post", "gruve.shape.filters.prelude")
SETTINGS = {"effort": "reasoning", "thinking": "thinking", "tier": "tier"}  # As the Endpoint node names them.


@dataclass(frozen=True)
class Recipe:
    """What one of those files says: which prompt goes to which model, and how that is set."""
    folder: Path
    script: Path
    prompt: str
    provider: str
    model: str
    settings: dict = field(default_factory=dict)


class _Blank(ast.NodeTransformer):
    """Take out what people change, so that only the steps are left to compare."""

    def visit_Call(self, node):
        self.generic_visit(node)
        if isinstance(node.func, ast.Attribute) and node.func.attr == "send" and isinstance(node.func.value, ast.Attribute):
            node.func.value.attr, node.keywords = "E", []
        elif isinstance(node.func, ast.Name) and node.func.id == "prompt":
            node.args = [ast.Constant("F")]
        elif isinstance(node.func, ast.Name) and node.func.id == "ValueError":
            node.args = [ast.Constant("M")]
        return node


def _steps(function):
    return ast.dump(_Blank().visit(ast.parse(ast.unparse(function))))


_KNOWN = {_steps(ast.parse(shape).body[0]) for shape in SHAPES}


def _node_of(text):
    """The one file that the graph runs between the words and the paste, or None."""
    try:
        lines = [ast.unparse(stmt) for stmt in ast.parse(text).body]
    except (SyntaxError, ValueError, RecursionError):
        return None
    if len(lines) != 6 or lines[5] != "if __name__ == '__main__':\n    run(process)":
        return None
    if lines[0] != "from gruve.post import graph, node, paste, run, source":
        return None
    names = [line.partition(" = ")[0] for line in lines[1:5]]
    said, step, pasted, _ = names
    if (len(set(names)) < 4 or not all(name.isidentifier() for name in names) or lines[1] != f"{said} = source()"
            or lines[3] != f"{pasted} = paste({step})" or lines[4] not in ("process = graph()", f"process = graph({pasted})")):
        return None
    call = ast.parse(lines[2]).body[0].value
    if isinstance(call, ast.Call) and call.args and isinstance(call.args[0], ast.Constant) and isinstance(call.args[0].value, str):
        file = call.args[0].value
        if lines[2] == f"{step} = node({file!r}, {said})" and file == Path(file).name:
            return file
    return None


def recipe(folder) -> Recipe | None:
    """What to draw for this folder, or None when it is not exactly such a post-processor."""
    folder = Path(folder)
    try:
        if (folder / DRAWING).exists() or chain.has_manifest(folder) or (folder / ENTRY).is_symlink():
            return None
        name = _node_of((folder / ENTRY).read_text(encoding="utf-8"))
        if name is None or (folder / name).is_symlink():
            return None
        tree = ast.parse((folder / name).read_text(encoding="utf-8"))
        sent, = calls.find(tree)
    except (OSError, UnicodeError, SyntaxError, ValueError, RecursionError):
        return None
    body = tree.body[int(ast.get_docstring(tree) is not None):]
    while body and isinstance(body[0], ast.ImportFrom) and not body[0].level and body[0].module in IMPORTS:
        if any(item.asname for item in body.pop(0).names):
            return None
    if len(body) == 2 and ast.unparse(body[1]) == "if __name__ == '__main__':\n    run(process)":
        body.pop()
    if len(body) != 1 or not isinstance(body[0], ast.AsyncFunctionDef) or _steps(body[0]) not in _KNOWN:
        return None
    asked = next(node for node in ast.walk(body[0]) if isinstance(node, ast.Call) and ast.unparse(node.func) == "prompt")
    settings = {key: value for key, value in calls.settings(sent, calls.names(tree)).items() if value not in (None, False)}
    if (sent.model is None or set(sent.keywords) != {"model", *settings} or len(sent.call.keywords) != len(sent.keywords)
            or set(settings) - set(SETTINGS) or calls.UNREAD in settings.values()
            or len(asked.args) != 1 or asked.keywords or not isinstance(asked.args[0], ast.Constant)
            or not isinstance(asked.args[0].value, str) or sent.endpoint not in {item.value for item in prelude.Provider}):
        return None
    return Recipe(folder, folder / name, asked.args[0].value, sent.endpoint, sent.model, settings)


def drawing(made: Recipe) -> store.Document:
    """The same steps as nodes, each with its name, its settings and its wires in plain sight."""
    specs, graph = store.catalogue(), Graph()

    def place(kind, values=None, name=None, **wires):
        nonlocal graph
        graph, box = graph.add(specs[kind], values=values, name=name)
        for key, link in wires.items():
            graph = graph.connect(link if isinstance(link, Link) else Link(link, graph.outputs(link, specs)[0].key), box, key, specs)
        return box

    words = place("strip", name="words", text=Link(INTO, "transcript"))
    tagged = place("wrap_tag", {"tag": "transcript"}, text=words)
    settings = {SETTINGS[key]: value for key, value in made.settings.items()}
    provider = place("endpoint", {"provider": prelude.Provider(made.provider), "model": made.model, **settings})
    instructions = place("load_file", {"file": made.prompt}, name="instructions")
    answer = place("ask", name="answer", endpoint=provider, text=tagged, system=instructions)
    cleaned = place("strip_tag", {"tag": "transcript"}, name="cleaned", text=answer)
    place("paste", content=cleaned)
    return store.Document(made.folder / DRAWING, graph, specs)


def review(home) -> list[Recipe]:
    """Every post-processor in the library that can be drawn. Only reads."""
    if not home.presets.is_dir():
        return []
    folders = sorted(path for path in home.presets.iterdir() if path.is_dir() and not path.is_symlink() and not path.name.startswith("."))
    return [made for folder in folders if (made := recipe(folder))]


def apply(home, recipes) -> Path | None:
    """Draw these, or change nothing. Returns the folder that keeps the Python files as they were."""
    recipes = list(recipes)
    if not recipes:
        return None
    made = []
    for item in recipes:  # Compiling takes a moment, so it is done before anything is locked.
        doc = drawing(item)
        if problems := store.problems(doc):
            raise ValueError(f"{item.folder.name} cannot be drawn: {next(iter(problems.values()))}")
        made.append((item, doc, store.source(doc), store.python(doc)))
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True):
        if any(recipe(item.folder) != item for item in recipes):
            raise ValueError("The library changed since this was read. Try again.")
        kept = _fresh(home.presets / migrate.KEPT / time.strftime("%Y%m%d-%H%M%S"))
        used = migrate._called(home.presets, skip={item.folder / ENTRY for item in recipes})
        done = []
        try:
            for item, doc, text, python in made:
                for file in (item.folder / ENTRY, item.script):
                    copy = kept / file.relative_to(home.presets)
                    copy.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
                    copy.write_bytes(file.read_bytes())
                    copy.chmod(0o600)
                done.append((item, item.script.stat().st_mode & 0o777))
                put(doc.path, text)
                put(item.folder / ENTRY, python, 0o700)
                if item.script not in used:  # Another graph may run the same file.
                    item.script.unlink()
            return kept
        except BaseException:
            for item, mode in done:
                with suppress(OSError):
                    for file, bits in ((item.folder / ENTRY, 0o700), (item.script, mode)):
                        disk.save(file, (kept / file.relative_to(home.presets)).read_text(encoding="utf-8"))
                        file.chmod(bits)
                    (item.folder / DRAWING).unlink(missing_ok=True)
            raise


def _fresh(folder):
    """Two changes within one second must not share the folder that keeps the earlier files."""
    number, path = 1, folder
    while os.path.lexists(path):
        number += 1
        path = folder.with_name(f"{folder.name}-{number}")
    return path
