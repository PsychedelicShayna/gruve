"""What can be added to a graph: functions of every file, and whatever somebody types.

This knows nothing of Qt. The quick add, the menus and the lists that functions are dragged from all give
a Choice, and `prepare` turns that into code.
"""
import ast
from collections import namedtuple
from pathlib import Path

from gruve.nodes import links, reader
from gruve.nodes.folder import LIBRARY_FILE, find_in_python, library_names, read_library
from gruve.nodes.writer import CannotEdit, is_name

# `kind` is 'function', 'graph', 'effect' or 'class' for what a file defines, 'python' for what Python has,
# 'expression', 'prompt' for a file with instructions, or 'new' for a function that has yet to be written.
# `path` is a text for a file of the folder, and the Path of any other one. `name` is what it is called there.
Choice = namedtuple("Choice", "kind title note tip path name", defaults=("", "", None, ""))

# Inputs that a function of the library is of no use without. This is somewhere to start.
STARTS = {"ask": 'instructions="Correct the spelling. Answer with the text alone."',
          "score": 'urgent="Is this urgent?"', "each": "function=str.strip", "append": 'path="notes.md"'}
TEXTS = ".md", ".txt"
BESIDE = {"graph", "effect", "prompt", "Value", "Model"}  # Of the library, but not something to put on a canvas.


def describe_inputs(function):
    """The parameters as they are written, but without their types."""
    stars = {"rest": "*", "others": "**"}
    return ", ".join(f"{stars.get(one.kind, '')}{one.name}" + (f"={one.default}" if one.default is not None else "")
                     for one in function.parameters)


def explain(function):
    """What a function takes and what it is for, for a tooltip."""
    return "\n\n".join(filter(None, [f"{function.name}({describe_inputs(function)})", function.doc]))


def find_library():
    """The functions of the library that can be a node, in the order of its file."""
    names = library_names() - BESIDE
    return [function for name, function in read_library().functions.items() if name in names]


def list_choices(folder, path, graph):
    """Everything that is there already: this file first, then the others, then the library."""
    found = []
    files = [path, *(one for one in folder.find_files(".py") if one != path)]
    for file in files:
        for function in folder.describe(file).functions:
            if (file, function.name) == (path, graph):
                continue
            # The main graph of another file is better known by the name of that file.
            title = function.name if file == path or function.name != "process" else Path(file).stem
            found.append(Choice(function.kind, title, "this file" if file == path else file, explain(function), file,
                                function.name))
    found += [Choice("prompt", one, "instructions", f'prompt("{one}")', one, "prompt")
              for one in folder.find_files() if one.endswith(TEXTS)]
    found += [Choice(function.kind, function.name, "library", explain(function), LIBRARY_FILE, function.name)
              for function in find_library()]
    return found


def search(choices, typed, module, graph, wire=""):
    """What fits the typed text: names first, then what else it could mean, then what only talks about it."""
    words = typed.lower().split()

    def rank(choice):
        title = choice.title.lower()
        if all(word in title for word in words):
            return 0 if title == typed.strip().lower() else 1 if title.startswith(words[0]) else 2
        said = f"{title} {choice.note} {choice.tip}".lower()
        return 3 if len(words[0]) > 2 and all(word in said for word in words) else None
    if not words:
        return list(choices)
    ranked = sorted((found, number, choice) for number, choice in enumerate(choices)
                    if (found := rank(choice)) is not None)
    return [*(choice for found, _, choice in ranked if found < 3), *read_typed(typed, module, graph, wire),
            *(choice for found, _, choice in ranked if found == 3)]


def read_typed(typed, module, graph, wire=""):
    """What else the typed text could mean: something of Python, an expression, or a new function.

    `wire` is where the new node gets its words from, so `.upper()` is short for `heard.upper()`.
    """
    typed, found = typed.strip(), []
    if not typed:
        return found
    if typed.startswith(".") and wire:
        typed = wire + typed
    is_dotted = all(is_name(part) for part in typed.split("."))
    wires = {name for node in graph.nodes.values() for name in node.names}
    if is_dotted and typed not in wires and not typed.partition(".")[0] in wires:
        known = find_in_python(typed)
        if known and typed not in module.functions:
            found.append(Choice("python", typed, "Python", explain(known.function), known.path, typed))
    elif not is_dotted or "." in typed:
        try:
            expression = ast.parse(typed, mode="eval").body
        except (SyntaxError, ValueError):
            return found
        if any(name.id in wires for name in reader.find_free_names(expression)) or isinstance(expression, ast.Call):
            found.append(Choice("expression", typed, "expression", "Write this into the graph as it is", None, typed))
    if is_name(typed) and not {typed} & (wires | module.functions.keys() | module.imports.keys()) \
            and not find_in_python(typed):
        found.append(Choice("new", f"Create function {typed}", "this file", "Write a new function, and use it here",
                            None, typed))
    return found


def make_choice(folder, path, name, home):
    """The Choice for a function that was dragged from a list. `home` is the file of the graph."""
    if name == "prompt" and isinstance(path, str) and not path.endswith(".py"):
        return Choice("prompt", path, path=path, name="prompt")
    if path == str(LIBRARY_FILE):
        return Choice(read_library().functions[name].kind, name, path=LIBRARY_FILE, name=name)
    function = folder.read_module(path).functions[name]
    return Choice(function.kind, name, "this file" if path == home else path, path=path, name=name)


def prepare(sketch, choice, path):
    """Make a choice usable in the file `path`. Gives the code of its node, and the function that it calls."""
    if choice.kind == "expression":
        return choice.name, None
    if choice.kind == "new":
        sketch.add_function(choice.name)
        return f"{choice.name}()", sketch.module.functions[choice.name]
    if choice.kind == "prompt":
        return f'{sketch.use_library("prompt")}("{choice.path}")', read_library().functions["prompt"]
    if choice.kind == "python":
        module, _, name = choice.name.rpartition(".")
        function = find_in_python(choice.name).function
        is_built_in = not module or find_in_python(module) is not None and "." not in module
        return f"{choice.name if is_built_in else sketch.bring_in(module, name)}()", function
    if choice.path == LIBRARY_FILE:
        function = read_library().functions[choice.name]
        return f"{sketch.use_library(choice.name)}({STARTS.get(choice.name, '')})", function
    if choice.path == path:
        function = sketch.module.functions.get(choice.name)
        if not function:
            raise CannotEdit(f"`{choice.name}` is not in this file any more.")
        return f"{choice.name}()", function
    wish = Path(choice.path).stem if choice.name == "process" else choice.name
    local = sketch.bring_in(links.make_dotted(choice.path), choice.name, wish)
    return f"{local}()", sketch.find(sketch.module, local)
