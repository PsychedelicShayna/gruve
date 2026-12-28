"""Everything that somebody does to files and to the functions in them: new, rename, move, delete, restore."""
from pathlib import Path
import time

from gruve.nodes import links, reader
from gruve.nodes.writer import CannotEdit, add_graph, find_pins_start, is_name, make_function, read_pins, \
    remove_function, write_pins

from .sheet import Sheet

SAMPLES = {"post-processor": "notes", "python": "text", "text": "prompts/tidy.md", "folder": "shared"}
TITLES = {"post-processor": "New post-processor", "python": "New functions file", "text": "New prompt",
          "folder": "New folder"}


def count(number, thing):
    return f"{number} {thing}{'' if number == 1 else 's'}"


def list_names(paths, most=3):
    return ", ".join(sorted(paths)) if len(paths) <= most else count(len(paths), "file")


def say_where(uses, most=6):
    """Places as lines for a question."""
    said = [f"{path}, line {line}: {text}" for path, line, text in uses[:most]]
    return "\n".join([*said, *([f"and {len(uses) - most} more"] if len(uses) > most else [])])


class Filing:
    def __init__(self, window):
        self.window, self.folder, self.buffers = window, window.folder, window.buffers

    def ask(self, title, text="", **options):
        Sheet(self.window.root, title, text, **options)

    def try_to(self, work, *values):
        """Do something to the disk, and say why if that does not go."""
        try:
            return work(*values)
        except CannotEdit as refusal:
            self.window.say(str(refusal), is_bad=True)
        except reader.Refused as problem:
            self.window.say(f"Line {problem.line}: {problem.why}", is_bad=True)
        except OSError as error:
            self.window.say(f"{error.filename or 'The file'}: {error.strerror}.", is_bad=True)
        return None

    # Something new ---------------------------------------------------------------------------

    def create(self, kind, folder=""):
        """Ask for a name, and make a file or folder of this kind."""
        sample = SAMPLES[kind]
        suffix = {"text": ".md", "folder": ""}.get(kind, ".py")
        inside, _, stem = sample.removesuffix(suffix).rpartition("/")
        free = self.folder.make_free_path("/".join(filter(None, (folder, inside))), stem, suffix)
        value = free.removeprefix(f"{folder}/" if folder else "").removesuffix("" if kind == "text" else suffix)

        def find_path(typed):
            path = self.folder.make_path(folder, typed, kind)
            self.folder.check_free(path)
            return path

        def make(typed):
            path = self.try_to(find_path, typed)
            work = {"post-processor": self.folder.create_post_processor, "folder": self.folder.create_folder}
            if path and self.try_to(work.get(kind, self.folder.create), path):
                self.window.reread()
                if kind != "folder":
                    self.window.open_file(path, focuses=kind != "post-processor")
                self.window.say(f"Created {path}.")
        text = {"post-processor": "It gets the words that you said, and pastes what you make of them.",
                "python": "Functions that every post-processor can import.",
                "text": "Instructions for a model, as text.", "folder": ""}[kind]
        self.ask(TITLES[kind] + (f" in {folder}" if folder else ""), text, field="Name", value=value, check=find_path,
                 buttons=[("Create", make, "primary"), ("Cancel", None, "")])

    def add_example(self, example):
        """Copy an example into the folder, and put words on the bench to try it with."""
        path = self.try_to(self.folder.add_example, example)
        if path:
            self.window.reread()
            self.window.open_file(path)
            self.window.bench.words.setPlainText(example.words)
            self.window.say(f"Created {path}. Press Run to see what it does.")

    def create_function(self, path):
        """Write a new function at the end of a file, and go there."""
        def check(typed):
            if not is_name(typed.strip()):
                raise CannotEdit("Use letters, digits and _, and start with a letter.")
            if typed.strip() in {one.name for one in self.folder.describe(path).functions}:
                raise CannotEdit(f"There already is a function `{typed.strip()}` in this file.")

        def write(text, name):
            start = find_pins_start(text)
            body, rest = text[:start].rstrip(), text[start:]
            return f"{body}{chr(10) * 3 * bool(body)}{make_function(name)}\n" + (f"\n\n{rest}" if rest else "")

        def make(name):
            self.buffers.edit(path, lambda text: write(text, name), lambda: self.window.go_to_body(path, name))
        self.ask(f"New function in {path}", field="Name", value="tidy", check=check,
                 buttons=[("Create", make, "primary"), ("Cancel", None, "")])

    def create_graph(self, path):
        """Write a new graph at the end of a file, and show it."""
        known = {one.name for one in self.folder.describe(path).functions}

        def check(typed):
            if not is_name(typed.strip()):
                raise CannotEdit("Use letters, digits and _, and start with a letter.")
            if typed.strip() in known:
                raise CannotEdit(f"There already is a function `{typed.strip()}` in this file.")

        def make(name):
            self.buffers.edit(path, lambda text: add_graph(text, name), lambda: self.window.open_file(path, name))
        self.ask(f"New graph in {path}", "The graph `process` is what runs when you dictate.", field="Name",
                 value="process" if "process" not in known else "polish", check=check,
                 buttons=[("Create", make, "primary"), ("Cancel", None, "")])

    # Names and places -----------------------------------------------------------------------

    def rename(self, row):
        if row.kind == "function":
            self.rename_function(row.path, row.function)
            return
        kind = "folder" if row.kind == "folder" else "python" if row.path.endswith(".py") else "text"

        def find_path(typed):
            path = self.folder.make_path("", typed, kind)
            if path != row.path:
                self.folder.check_free(path)
            return path
        self.ask(f"Rename {row.path}", "Everything that uses it follows." if kind != "folder" else
                 "Everything that uses what is in it follows.", field="Name", value=row.path, check=find_path,
                 buttons=[("Rename", lambda typed: self.move(row.path, find_path(typed)), "primary"),
                          ("Cancel", None, "")])

    def move(self, old, new):
        """Give a file or folder another path. Whatever names it follows, in saved files and in open ones."""
        def work():
            changed, unread = self.folder.move(old, new)
            moves = {old: new}
            unread += self.buffers.follow_moves(moves)
            self.window.follow_moves(lambda path: links.move_path(path, moves))
            others = [path for path in changed if links.move_path(old, moves) != path]
            is_moved = Path(old).parent != Path(new).parent
            said = f"{'Moved' if is_moved else 'Renamed'} {old} to {new}"
            said += f", and changed {list_names(others)}." if others else "."
            if unread:
                said += f" {', '.join(sorted({*unread}))} could not be read and may still use the old name."
            self.window.say(said, is_bad=bool(unread))
            self.window.reread()
        self.try_to(work)

    def move_into(self, path, folder):
        """Put a file or folder into another folder, or '' for the root."""
        name = path.rpartition("/")[2]
        new = f"{folder}/{name}" if folder else name
        if new != path:
            kind = "folder" if self.folder.place(path).is_dir() else "python" if path.endswith(".py") else "text"
            checked = self.try_to(self.folder.make_path, folder, name, kind)
            if checked:
                self.move(path, checked if kind != "text" else new)

    def rename_function(self, path, old):
        """Call a function something else, in every file that uses it. All of that is saved together."""
        def check(typed):
            new = typed.strip()
            if not is_name(new):
                raise CannotEdit("Use letters, digits and _, and start with a letter.")
            module = self.folder.read_module(path)
            if new != old and (new in module.functions or new in module.imports):
                raise CannotEdit(f"There already is a `{new}` in this file.")

        def follow(text, file, new):
            text = links.apply(text, links.rename_function(reader.read(text), file, path, old, new))
            pins = read_pins(text).get(old) if file == path else None
            return write_pins(write_pins(text, old, {}), new, pins) if pins else text

        def work(new):
            files = {file for file, _, _ in self.folder.find_uses(path, old)} | {path}
            for file in sorted(files):
                self.buffers.edit(file, lambda text, file=file: follow(text, file, new))
            self.window.wiring.rename_function(path, old, new)
            self.window.say(f"Renamed {old} to {new} in {count(len(files), 'file')}. Nothing is saved yet.")
        self.ask(f"Rename function {old}", "Every file that uses it follows.", field="Name", value=old, check=check,
                 buttons=[("Rename", lambda new: new != old and self.try_to(work, new), "primary"),
                          ("Cancel", None, "")])

    def duplicate(self, path):
        copy = self.try_to(self.folder.duplicate, path)
        if copy:
            self.window.reread()
            if not self.folder.place(copy).is_dir():
                self.window.open_file(copy)
            self.window.say(f"Created {copy}.")

    # Away with it ---------------------------------------------------------------------------

    def delete(self, row):
        if row.kind == "function":
            self.delete_function(row.path, row.function)
            return
        inside = [row.path] if row.kind == "file" else [
            path for path in self.folder.find_files() if path.startswith(row.path + "/")]
        uses = [use for path in inside for use in self.folder.find_uses(path) if use[0] not in inside]
        unsaved = [path for path in inside if path in self.folder.drafts]
        dictating = self.window.dictating
        listed = [path for path in inside if path in dictating.links]

        def work():
            if not all([dictating.stop(path) for path in listed]):
                return
            for path in inside:
                self.buffers.close(path)
            self.window.forget(inside)
            deleted = self.try_to(self.folder.delete, row.path)
            self.window.reread()
            if deleted:
                self.window.say(f"Deleted {row.path}. Right-click the files and choose Restore deleted to get it back.")
        if uses or unsaved or listed:
            text = "\n\n".join(filter(None, [
                f"GRUVE dictates through {dictating.used}, and that ends too." if dictating.used in listed else
                f"GRUVE has {', '.join(listed)} in its list, and that ends too." if listed else "",
                f"It is still used here:\n{say_where(uses)}" if uses else "",
                f"It has changes that are not saved: {', '.join(unsaved)}." if unsaved else ""]))
            self.ask(f"Delete {row.path}?", text, buttons=[("Delete", work, ""), ("Cancel", None, "")])
        else:
            work()

    def delete_function(self, path, name):
        uses = self.folder.find_uses(path, name)

        def work():
            self.buffers.edit(path, lambda text: remove_function(text, name), self.window.reread)
            self.window.say(f"Deleted the function {name}. Undo in {path} brings it back.")
        if uses:
            self.ask(f"Delete the function {name}?", f"It is still used here:\n{say_where(uses)}",
                     buttons=[("Delete", work, ""), ("Cancel", None, "")])
        else:
            work()

    def restore(self, deleted):
        path = self.try_to(self.folder.restore, deleted)
        if path:
            self.window.reread()
            if not self.folder.place(path).is_dir():
                self.window.open_file(path)
            self.window.say(f"{path} is back.")

    @staticmethod
    def describe_deleted(deleted):
        return f"{deleted.path}  ({time.strftime('%d %b %H:%M', time.localtime(deleted.when))})"

    def find_folders(self, path):
        """Every folder that something can move to."""
        def search(entries):
            for entry in entries:
                if entry.kind == "folder" and entry.path != path:
                    yield entry.path
                    yield from search(entry.items)
        here = Path(path).parent.as_posix().removeprefix(".")
        return [one for one in ["", *search(self.folder.scan())] if one != here]
