"""The folder of post-processors on the disk: what is in it, and changing it without breaking what is there.

Paths are texts from the root of the folder, such as `shared/text.py`. Text that the editor has not saved
yet is in `drafts` and counts instead of the file wherever something is read.
"""
import ast
import builtins
from collections import namedtuple
from functools import lru_cache
import importlib
import importlib.util
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
import time

from . import library, links, reader
from .writer import CannotEdit, is_name, make_post_processor

LIBRARY_FILE = Path(library.__file__).resolve()
EXAMPLES = Path(__file__).with_name("examples")
TRASH = ".trash"
# Something in the folder. `kind` is 'folder', 'post-processor', 'python', 'text' or 'other'. `items` are what
# is in a folder, and `functions` those of a Python file. `problem` says why it cannot be read.
Entry = namedtuple("Entry", "path kind items functions problem", defaults=((), (), None))
# A function that a node calls. `path` is a text for a file of the folder and a Path for any other, or None.
Found = namedtuple("Found", "path function")
# Something deleted: when, and where it was.
Deleted = namedtuple("Deleted", "place path when")
# A post-processor to begin from: what it does, words to try, and its file.
Example = namedtuple("Example", "title doc words place")
# A file with a syntax error can be recognized by this only.
RUNNABLE = re.compile(r"^(async\s+)?def\s+process\b", re.MULTILINE)
TEXTS = {".md", ".txt", ".json", ".toml", ".yaml", ".yml", ".csv", ""}


def write_text(path, text):
    """Replace a file as a whole, so that nobody ever reads half of it. A link stays a link."""
    path = Path(path).resolve()
    mode = path.stat().st_mode & 0o777 if path.exists() else 0o666 & ~_umask()
    descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="") as file:
            file.write(text)
        os.chmod(temporary, mode)
        os.replace(temporary, path)
    except BaseException:
        os.unlink(temporary)
        raise


def _umask():
    mask = os.umask(0)
    os.umask(mask)
    return mask


def read_text(path):
    with open(path, encoding="utf-8", newline="") as file:
        return file.read()


# Functions that are not in the folder ---------------------------------------------------------


@lru_cache
def read_library():
    return reader.read(read_text(LIBRARY_FILE))


@lru_cache(maxsize=None)
def find_in_python(dotted):
    """A function of Python's own library or of an installed module, such as `textwrap.dedent`."""
    if "." not in dotted or hasattr(builtins, dotted.partition(".")[0]):
        value = builtins
        for name in dotted.split("."):
            value = getattr(value, name, None)
        return Found(None, _inspect(dotted, value)) if callable(value) else None
    module, _, name = dotted.rpartition(".")
    try:
        spec = importlib.util.find_spec(module)
        if spec and spec.origin and spec.origin.endswith(".py"):
            function = reader.read(read_text(spec.origin)).functions.get(name)
            if function:
                return Found(Path(spec.origin), function)
        if module.partition(".")[0] in sys.stdlib_module_names:
            value = getattr(importlib.import_module(module), name, None)
            return Found(None, _inspect(name, value)) if callable(value) else None
    except (ImportError, ValueError, OSError, reader.Refused):
        pass
    return None


def _inspect(name, value):
    import inspect
    kinds = "positional", "plain", "rest", "named", "others"
    try:
        parameters = tuple(
            reader.Parameter(one.name, kinds[one.kind], None if one.default is one.empty else repr(one.default), "")
            for one in inspect.signature(value).parameters.values())
    except (TypeError, ValueError):
        parameters = (reader.Parameter("value", "plain", None, ""),)
    return reader.Function(name, "function", parameters, inspect.getdoc(value) or "", 0, 0, 0, 0, ())


@lru_cache(maxsize=None)
def is_known_to_python(name):
    """Whether `import name` already means something without our folder."""
    if name in sys.stdlib_module_names or name == "gruve":
        return True
    try:
        return importlib.util.find_spec(name) is not None
    except (ImportError, ValueError):
        return True


def find_examples():
    """The examples, as their own files describe them."""
    found = []
    for place in sorted(EXAMPLES.glob("*.py")):
        doc, _, words = (ast.get_docstring(reader.read(read_text(place)).tree) or "").partition("Try: ")
        title = place.stem.replace("_", " ").capitalize()
        found.append(Example(title, " ".join(doc.split()), words.strip(), place))
    return found


# The folder --------------------------------------------------------------------------------


class Folder:
    def __init__(self, home):
        self.home = Path(home).expanduser().absolute()
        self.drafts = {}
        self.known = {}      # Path to (text, Module or Refused), so that each text is read once.
        self.last_good = {}  # Path to the last Module that could be read.

    # Reading ------------------------------------------------------------------------------

    def place(self, path):
        return self.home / path

    def read(self, path):
        return self.drafts[path] if path in self.drafts else read_text(self.place(path))

    def read_module(self, path):
        """What a Python file defines. Raises Refused for a syntax error, and an OSError without a file."""
        text = self.read(path)
        known = self.known.get(path)
        if not known or known[0] != text:
            try:
                module = self.last_good[path] = reader.read(text)
            except reader.Refused as problem:
                module = problem
            known = self.known[path] = text, module
        if isinstance(known[1], reader.Refused):
            raise known[1]
        return known[1]

    def find_files(self, suffix=""):
        """Every visible file, as paths."""
        for folder, folders, files in os.walk(self.home):
            folders[:] = sorted(name for name in folders if self.is_shown(name))
            start = Path(folder).relative_to(self.home)
            for name in sorted(files):
                if self.is_shown(name) and name.endswith(suffix):
                    yield (start / name).as_posix()

    @staticmethod
    def is_shown(name):
        return not name.startswith(".") and name != "__pycache__"

    def scan(self, folder=""):
        """Everything that is shown of a folder: folders first, then files."""
        try:
            found = [one for one in os.scandir(self.place(folder)) if self.is_shown(one.name)]
        except OSError:
            return ()
        entries = []
        for one in sorted(found, key=lambda one: (not one.is_dir(), one.name.lower())):
            path = f"{folder}/{one.name}" if folder else one.name
            if one.is_dir():
                entries.append(Entry(path, "folder", self.scan(path)))
            elif one.is_file():
                entries.append(self.describe(path))
        return tuple(entries)

    def describe(self, path):
        """One file. After a syntax error, its functions are those from before it."""
        if not path.endswith(".py"):
            return Entry(path, "text" if Path(path).suffix.lower() in TEXTS else "other")
        problem = None
        try:
            module = self.read_module(path)
        except reader.Refused as error:
            module, problem = self.last_good.get(path), error
        except (OSError, UnicodeDecodeError) as error:
            return Entry(path, "python", problem=reader.Refused(0, str(error)))
        functions = tuple(module.functions.values()) if module else ()
        is_runnable = any(one.name == "process" and one.kind != "class" for one in functions) if module \
            else RUNNABLE.search(self.read(path))
        return Entry(path, "post-processor" if is_runnable else "python", (), functions, problem)

    def find_newest(self):
        """The post-processor that was changed last, or None."""
        found = [path for path in self.find_files(".py") if self.describe(path).kind == "post-processor"]
        return max(found, key=lambda path: self.place(path).stat().st_mtime, default=None)

    # Finding what a call means -------------------------------------------------------------

    def find(self, path, module, title):
        """The function that a node of this file calls: Found, or None if we cannot tell."""
        head, _, rest = title.partition(".")
        if head in module.functions:
            return None if rest else Found(path, module.functions[head])
        if head in module.imports:
            source = module.imports[head]
            origin = source.module
            if origin.startswith("."):
                level = len(origin) - len(origin.lstrip("."))
                parts = path.split("/")[:-1]
                origin = ".".join([*parts[:len(parts) - level + 1], *filter(None, [origin.lstrip(".")])])
            return self.find_dotted(".".join(filter(None, (origin, source.name, rest))))
        if module.has_library and not rest and title in library_names():
            return Found(LIBRARY_FILE, read_library().functions[title])
        if hasattr(builtins, head) and head not in module.constants:
            return find_in_python(title)
        return None

    def find_dotted(self, dotted):
        """`shared.text.tidy`, wherever the file ends and the function begins."""
        if dotted.startswith(f"{reader.LIBRARY}."):
            function = read_library().functions.get(dotted.removeprefix(f"{reader.LIBRARY}."))
            return Found(LIBRARY_FILE, function) if function else None
        module, _, name = dotted.rpartition(".")
        file = module.replace(".", "/") + ".py"
        if self.place(file).is_file() or file in self.drafts:
            try:
                function = self.read_module(file).functions.get(name)
            except (reader.Refused, OSError, UnicodeDecodeError):
                known = self.last_good.get(file)
                function = known and known.functions.get(name)
            return Found(file, function) if function else None
        return find_in_python(dotted)

    def find_uses(self, path, name=None):
        """[(path, line, text of the line)] wherever a file, or one function of it, is used."""
        found = []
        for file in self.find_files(".py"):
            try:
                module = self.read_module(file)
            except (reader.Refused, OSError, UnicodeDecodeError):
                continue
            rows = module.text.splitlines()
            found += [(file, line, rows[line - 1].strip()) for line in links.find_uses(module, file, path, name)]
        return found

    # Names --------------------------------------------------------------------------------

    def make_path(self, folder, name, kind):
        """The path for what somebody typed: `my notes` becomes `my_notes.py`. Raises CannotEdit with a reason.

        `kind` is 'post-processor', 'python', 'text' or 'folder'.
        """
        name = name.strip().strip("/")
        *between, name = name.split("/")
        folder = "/".join(filter(None, [folder, *(self.make_name(one, "folder", "") for one in between)]))
        name = self.make_name(name, kind, folder)
        return f"{folder}/{name}" if folder else name

    def make_name(self, name, kind, folder):
        if not name or name.startswith("."):
            raise CannotEdit("Give it a name." if not name else "A name cannot start with a dot.")
        if kind == "text":
            return name if Path(name).suffix else f"{name}.md"
        stem = re.sub(r"\W+", "_", name.removesuffix(".py").strip()).strip("_") or "_"
        if stem[0].isdigit():
            stem = f"_{stem}"
        if not is_name(stem):
            raise CannotEdit(f"`{stem}` is a word of Python itself. Choose another name.")
        if not folder and is_known_to_python(stem):
            raise CannotEdit(f"Python already has a module `{stem}`, so nothing could import this one. "
                             "Choose another name.")
        return stem if kind == "folder" else f"{stem}.py"

    def make_free_path(self, folder, stem, suffix):
        """The first path that does not exist yet: notes.py, notes_2.py, …"""
        number = 1
        while True:
            name = stem if number == 1 else f"{stem}_{number}"
            path = f"{folder}/{name}{suffix}" if folder else f"{name}{suffix}"
            is_free = not os.path.lexists(self.place(path)) and path not in self.drafts
            if is_free and (folder or suffix != ".py" or not is_known_to_python(name)):
                return path
            number += 1

    def check_free(self, path):
        if os.path.lexists(self.place(path)):
            raise CannotEdit(f"There already is a `{path}`.")

    # Changing -----------------------------------------------------------------------------

    def create(self, path, text=""):
        """Write a new file, and the folders that it is in."""
        self.check_free(path)
        self.place(path).parent.mkdir(parents=True, exist_ok=True)
        write_text(self.place(path), text)
        return path

    def create_post_processor(self, path):
        return self.create(path, make_post_processor())

    def add_example(self, example):
        """Copy an example here, with the texts that it reads unless there are some with these names. Gives its path."""
        text = read_text(example.place)
        for path in links.find_paths(reader.read(text)):
            if (EXAMPLES / path).is_file() and not os.path.lexists(self.place(path)):
                self.create(path, read_text(EXAMPLES / path))
        return self.create(self.make_free_path("", example.place.stem, ".py"), text)

    def create_folder(self, path):
        self.check_free(path)
        self.place(path).mkdir(parents=True)
        return path

    def save(self, path, text):
        write_text(self.place(path), text)

    def duplicate(self, path):
        """A copy next to a file or folder. Nothing refers to it yet."""
        place = Path(path)
        folder = place.parent.as_posix().removeprefix(".")
        is_folder = self.place(path).is_dir()
        suffix = "" if is_folder else place.suffix
        stem = re.sub(r"_\d+$", "", place.name.removesuffix(suffix))
        copy = self.make_free_path(folder, stem, suffix)
        if is_folder:
            shutil.copytree(self.place(path), self.place(copy), symlinks=True,
                            ignore=shutil.ignore_patterns("__pycache__", ".*"))
        else:
            self.create(copy, self.read(path))
        return copy

    def move(self, old, new):
        """Rename or move a file or folder. Imports and prompt paths that name it follow, in every file.

        Gives the paths that were changed, and those that could not be read and were left alone. A draft of a
        file has to follow too: see `follow`.
        """
        if new == old:
            return [], []
        if new.startswith(old + "/"):
            raise CannotEdit("A folder cannot go into itself.")
        self.check_free(new)
        moves, changes, unread = {old: new}, {}, []
        for path in self.find_files(".py"):
            try:
                text = read_text(self.place(path))
                followed = self.follow(text, path, moves)
            except (reader.Refused, OSError, UnicodeDecodeError):
                unread.append(path)
                continue
            if followed != text:
                changes[links.move_path(path, moves) or path] = followed
        self.place(new).parent.mkdir(parents=True, exist_ok=True)
        os.rename(self.place(old), self.place(new))
        for path, text in changes.items():
            write_text(self.place(path), text)
        self.forget(old)
        return [*changes], unread

    @staticmethod
    def follow(text, path, moves):
        """A text after files moved. `path` is where it was before."""
        return links.apply(text, links.follow_moves(reader.read(text), path, moves))

    def forget(self, path):
        for known in (self.known, self.last_good):
            for one in [one for one in known if one == path or one.startswith(path + "/")]:
                del known[one]

    def delete(self, path):
        """Put a file or folder into the trash of this folder. Gives the Deleted to restore it."""
        base = self.place(TRASH)
        when, number = time.strftime("%Y%m%d-%H%M%S"), 1
        place = base / when
        while place.exists():
            number += 1
            place = base / f"{when}-{number}"
        (place / path).parent.mkdir(parents=True)
        os.rename(self.place(path), place / path)
        self.forget(path)
        return Deleted(place.name, path, time.time())

    def find_deleted(self, count=12):
        """What was deleted last, newest first."""
        found = []
        try:
            places = sorted(os.scandir(self.place(TRASH)), key=lambda one: one.name, reverse=True)
        except OSError:
            return found
        for place in places[:count]:
            path = Path(place.path)
            while path.is_dir():  # The first folder with more than one thing in it is what was deleted.
                inside = [*path.iterdir()]
                if len(inside) != 1:
                    break
                path = inside[0]
            if path != Path(place.path):
                found.append(Deleted(place.name, path.relative_to(place.path).as_posix(), place.stat().st_mtime))
        return found

    def restore(self, deleted):
        """Put something deleted back where it was, or next to what is there by now."""
        place = Path(deleted.path)
        path = deleted.path
        if os.path.lexists(self.place(path)):
            path = self.make_free_path(place.parent.as_posix().removeprefix("."), place.stem, place.suffix)
        self.place(path).parent.mkdir(parents=True, exist_ok=True)
        base = self.place(TRASH) / deleted.place
        os.rename(base / deleted.path, self.place(path))
        while place.parent != Path("."):  # Only the empty folders around it are left.
            place = place.parent
            (base / place).rmdir()
        base.rmdir()
        return path


def library_names():
    from . import __all__ as names
    return set(names)
