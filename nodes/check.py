"""What keeps the files of a folder from working, as far as that shows without running them.

An import that leads nowhere, a name that nothing gives a meaning to, a prompt whose file is gone: a run says so
too, but that may be in the middle of a dictation. We only judge what is in the folder and in the library. What
Python's own and installed modules have to offer does not show from outside, so there we never miss anything.
"""
import ast
from functools import cache

from . import links, reader
from .outside import LIBRARY_FILE, Found, is_known_to_python, library_names, read_library


class Check:
    """One look at the files as they are now. It remembers what it saw, so after a change it takes a new one."""

    def __init__(self, folder):
        self.folder = folder
        self.stops = {}  # What find_stop() gave, for each file that was looked at.
        self.find_names, self.follow_import = cache(self.find_names), cache(self.follow_import)

    # Imports ------------------------------------------------------------------------------

    def find_names(self, path):
        """What a file gives a meaning to, or None if we cannot tell."""
        try:
            return self.folder.read_module(path).names
        except (reader.Refused, OSError, UnicodeDecodeError):
            return None

    def follow_import(self, dotted, is_module=False):
        """Go to `shared.text.tidy` as the loader does. Gives why there is no such thing or '', and the files it runs.

        With `is_module`, a function at the end would not do.
        """
        folder, parts, files, file = self.folder, dotted.split("."), [], ""
        if is_known_to_python(parts[0]):
            name = parts[2] if dotted.startswith(f"{reader.LIBRARY}.") else ""
            is_there = not name or name in library_names() or LIBRARY_FILE.with_name(f"{name}.py").is_file()
            return "" if is_there else f"the library has no `{name}`.", files
        for number, part in enumerate(parts, 1):
            wanted = "/".join(parts if is_module or number == len(parts) else parts[:-1]) + ".py"
            if file:
                names = self.find_names(file)
                if not is_module and (names is None or part in names or part.startswith("__")):
                    break
                if not file.endswith("/__init__.py"):
                    hidden = file.removesuffix(".py")
                    return (f"{file} hides the folder {hidden}." if folder.has_folder(hidden) else
                            f"there is no {wanted}." if is_module else f"{file} has no `{part}`."), files
            place = "/".join(parts[:number])
            file = next(filter(folder.has_file, (f"{place}/__init__.py", f"{place}.py")), "")
            if file:
                files.append(file)
            elif not folder.has_folder(place):
                more = f", and Python has no module `{part}`" if number == 1 else ""
                return f"there is no {wanted}{more}.", files
        return "", files

    def follow_imports(self, path, module):
        """(its name here, line, why it fails or '', the files that it runs) for each import at the top of a file.

        Those inside of `try`, `if` or a function are left out, because they may be meant to fail.
        """
        for part in module.tree.body:
            for alias in part.names if isinstance(part, (ast.Import, ast.ImportFrom)) else ():
                name = alias.name
                if isinstance(part, ast.Import):
                    name, found = name.partition(".")[0], self.follow_import(name, True)
                elif part.level > path.count("/"):
                    said = f"from {part.module} import {name}" if part.module else f"import {name}"
                    found = f"write `{said}`, without dots in front.", []
                else:
                    package = links.find_package(path, part)
                    found = self.follow_import(package, True) if name == "*" else \
                        self.follow_import(f"{package}.{name}")
                yield alias.asname or name, part.lineno, *found

    def find_stop(self, path):
        """What keeps a file from being loaded: Refused, or None. That can be in another file, which it imports."""
        if path not in self.stops:
            self.stops[path] = None  # For files that import each other.
            self.stops[path] = self._look_for_stop(path)
        return self.stops[path]

    def _look_for_stop(self, path):
        try:
            for _, line, why, files in self.follow_imports(path, self.folder.read_module(path)):
                found = [*filter(None, map(self.find_stop, files))]
                if found or why:
                    return found[0] if found else reader.Refused(line, why, path)
        except reader.Refused as problem:
            return problem
        except (OSError, UnicodeDecodeError) as error:
            return reader.Refused(0, f"{error}.", path)
        return None

    # Graphs -------------------------------------------------------------------------------

    def find_gaps(self, path, module, graph):
        """{id: why} for each node of a graph that needs something which is not there."""
        lost = {name: why for name, _, why, _ in self.follow_imports(path, module) if why}
        missing = {one.name for one in graph.missing}
        reads_prompts = self.folder.find(path, module, "prompt") == Found(
            LIBRARY_FILE, read_library().functions["prompt"])

        def explain(node):
            wires = {one.key for one in node.arguments if one.kind == "mention"}
            for code in filter(None, (node.code, *(one.code for one in node.arguments))):
                for name in reader.find_free_names(code):
                    if name.id in wires:
                        continue
                    if name.id in lost:
                        yield lost[name.id]
                    if name.id in missing and code is node.code:  # Anywhere else, the input shows it.
                        yield f"nothing here is called `{name.id}`."
                    if name.id in module.imports and name.id not in module.constants:
                        said = reader.find_chain(code, name)
                        yield self.follow_import(self.folder.resolve(path, module, said))[0]
            for text in links.find_prompts(node) if reads_prompts else ():
                if not self.folder.has_file(text):
                    yield f"there is no {text}."
        found = {node.id: next(filter(None, explain(node)), "") for node in graph.nodes.values()}
        return {id: why for id, why in found.items() if why}

    def find_graph_problem(self, path, module, graph):
        """The first thing in a graph that cannot work: Refused, or None."""
        if isinstance(graph, reader.Refused):
            return graph
        found = [(graph.nodes[id].line, why) for id, why in self.find_gaps(path, module, graph).items()]
        found += [(one.line, f"nothing here is called `{one.name}`.") for one in graph.missing]
        return reader.Refused(*min(found)) if found else None

    def find_problem(self, path):
        """What keeps a file from being loaded, or else the first thing in its graphs that cannot work, or None."""
        problem = self.find_stop(path)
        if problem:
            return problem
        module = self.folder.read_module(path)
        found = (self.find_graph_problem(path, module, graph) for graph in module.graphs.values())
        return next(filter(None, found), None)
