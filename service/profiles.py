"""Post-processors by name, for callers without a window: list, inspect, create, duplicate, live editing.

Everything is done by the functions that Studio and the menu use. Nothing here runs a post-processor
or makes one active: that is the post_processor setting. Nothing here needs Qt. A description in
words is the business of authoring.py.
"""

import ast
import os
from pathlib import Path
import re

from ..post import files, models, studio
from ..shape.filters import chain, gallery, library, source_files, stages
from . import settings

COMPANIES = dict(openai="OpenAI", anthropic="Anthropic", openrouter="OpenRouter")
DIRECT = "Luna direct"
KNOWN = {key: value for key, value in vars(models).items() if isinstance(value, (models.Model, models.DecisionModel))}

# What code can use and still contact nobody but the models that it names.
LOCAL = {"gruve", *"""__future__ abc ast asyncio base64 bisect calendar collections contextlib copy csv dataclasses
    datetime decimal difflib enum fractions functools hashlib heapq html inspect io itertools json locale logging math
    operator os pathlib random re statistics string sys textwrap time traceback types typing unicodedata uuid
    zoneinfo""".split()}
# Ways out through os and asyncio, or to code that is not in the file.
WAYS_OUT = re.compile(r"system|popen|exec[lv]\w*|(posix_)?spawn\w*|startfile|open(_unix)?_connection|"
                      r"create_(unix_)?(connection|datagram_endpoint)|(create_)?subprocess\w*|__import__|exec|eval")


def find(home, name=None):
    """The exact name of a post-processor. No name, or current, means the active one."""
    names = home.processor_names()
    if name is None or name == "current" and "current" not in names:
        if active := home.preset():
            return active
        raise ValueError("No post-processor is active. Name one from list.")
    return settings.pick("post-processor", name, dict.fromkeys(names, ()))


def kind(home, name):
    """A graph, a list of steps, or programs that run in order."""
    path = home.presets / name
    if stages.post_entry(path):
        return "graph"
    return "steps" if chain.has_manifest(path) else "scripts"


def opaque(row):
    return any(step["kind"] in ("custom", "command") for step in row["step_info"])


def companies(row):
    """The model companies that its steps name. A program of its own may contact others."""
    found = ["unknown"] if opaque(row) else []
    for step in row["step_info"]:
        found += step.get("providers", ())
        if company := step.get("provider"):
            found.append(COMPANIES.get(company, company))
    return sorted(set(found))


def editing(row):
    """The Luna options of a post-processor, in the form that status uses."""
    if step := chain.luna_step(row["stages"]):
        return {key: value for key, value in step.items() if key != "type"}
    return dict(mode="off")


def summary(home, row):
    name = row["name"]
    result = dict(name=name, active=row["selected"], providers=companies(row), live_editing=editing(row))
    try:
        result["kind"] = kind(home, name)
        if result["kind"] == "graph":
            result["providers"] = contents(home, row)[2]
    except (OSError, ValueError, RecursionError):
        pass  # The row has its own explanation.
    if row["action"]:
        result["runs_command"] = True
    if row["error"]:
        result["problem"] = row["error"]
    return result


def rows(home):
    return {row["name"]: row for row in gallery.catalog(home, include_graphs=True)}


def listing(home):
    """What can be selected, with the active one marked."""
    known = rows(home)
    return dict(active=home.preset() or "none",
                profiles=[summary(home, known[name]) for name in home.processor_names() if name in known])


def model_names(text):
    """Models written out in a source file. One that is computed or imported from elsewhere is not seen."""
    if info := source_files.model_info(text):
        return {f"{info['provider']} {info['model']}"}
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return set()
    names, found = files.bindings(tree), set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and node.id in KNOWN:
            found.add(f"{KNOWN[node.id].provider} {KNOWN[node.id].name}")
        elif (isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
              and names.get(node.func.id) in ("Model", "DecisionModel")):
            given = dict(zip(("provider", "name"), node.args)) | {item.arg: item.value for item in node.keywords}
            values = [getattr(given.get(key), "value", None) for key in ("provider", "name")]
            if all(isinstance(value, str) for value in values):
                found.add(" ".join(values))
    return found


def reaches_out(text):
    """Whether this code could contact somebody by itself, as far as its imports and calls show."""
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return True
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            modules = [item.name for item in node.names]
        elif isinstance(node, ast.ImportFrom):
            # A file beside it is not read here, so it counts as unknown.
            modules = ["." if node.level else node.module]
            if any(WAYS_OUT.fullmatch(item.name) for item in node.names):
                return True
        else:
            name = node.attr if isinstance(node, ast.Attribute) else node.id if isinstance(node, ast.Name) else ""
            if WAYS_OUT.fullmatch(name):
                return True
            continue
        if any(module.split(".")[0] not in LOCAL for module in modules):
            return True
    return False


def contacts(texts):
    """The companies and models named in these files, which need not be saved yet.

    `unknown` stands for code that may contact somebody without naming a model.
    """
    found, named = set(), set()
    for path, text in texts.items():
        if path.suffix != ".py":
            continue
        names = model_names(text)
        named |= names
        if reaches_out(text):
            found.add("unknown")
        found |= {COMPANIES.get(name.split()[0], name.split()[0]) for name in names}
        try:
            found.update(files.describe_text(path, text)[1])  # Also sees a provider whose model is computed.
        except (ValueError, RecursionError):
            pass  # A script of the older kind.
    return found, named


def users(home, paths):
    """The post-processors that would behave differently if these files changed."""
    paths, known, found = set(paths), rows(home), set()
    for name, row in known.items():
        folder = home.presets / name
        used = {path for path in paths if path == folder or path.parent == folder}
        try:
            used |= paths.intersection(map(Path, contents(home, row)[0]))
        except (OSError, ValueError, RecursionError):
            pass
        if used:
            found.update((name, *row.get("callers", ())))
    return sorted(found)


def contents(home, row):
    """Its files, and the models and companies named in them. A graph also counts the files it links to."""
    path = home.presets / row["name"]
    found = {f"{step['provider']} {step['model']}" for step in row["step_info"] if step.get("model")}
    if entry := stages.post_entry(path):
        sources, _ = files.source_bundle(home.presets, entry)
        named, models_named = contacts(sources)
        return sorted(map(str, sources)), sorted(found | models_named), sorted(named.union(companies(row)))
    folder = path if path.is_dir() else path.parent
    return [str(folder / item["name"]) for item in row["files"]], sorted(found), companies(row)


def show(home, name=None):
    """What one post-processor consists of. Its text is not included, only where it is."""
    name = find(home, name)
    row = rows(home).get(name)
    if row is None:
        raise ValueError(f"{name} is outside the post-processor library.")
    result = summary(home, row)
    try:
        result["files"], result["models"], result["providers"] = contents(home, row)
    except (OSError, ValueError, RecursionError) as error:
        result.setdefault("problem", str(error))
    result["steps"] = [step["name"] for step in row["step_info"]]
    if "unknown" in result["providers"]:
        result["note"] = "It has code or programs of its own that may contact others. Whom is not known here."
    return result


def unselected(home, name):
    """A selection can outlive its files. Something new under that name would be active at once."""
    active = library.active_path(home)
    if active is not None and active.is_relative_to(home.presets.resolve() / name):
        raise ValueError(f"{name} is still selected although its files are gone, so a new one would be active at once. "
                         "Use another post-processor or none first, or choose another name.")


def new_name(home, name):
    if not isinstance(name, str) or not name.strip():
        raise ValueError("Give the new post-processor a name.")
    name = name.strip()
    if settings.plain(name) in ("current", "none"):
        raise ValueError(f"{name} has a special meaning here. Choose another name.")
    if os.path.lexists(home.presets / name):
        raise FileExistsError(f"{name} already exists. Choose another name.")
    unselected(home, name)
    return name


def saved(home, name):
    return dict(show(home, name), saved=True)


def create(home, name, *, race=False):
    """A new post-processor that is not active: one that only tidies spaces, or a race of two models."""
    home.ensure_presets()
    race = settings.boolean(race)
    return saved(home, studio.make_processor(home, new_name(home, name), race=race).owner)


def single_file(home, name):
    try:
        return studio.direct_file(home.presets, name).suffix == ".py"
    except (OSError, ValueError):
        return False


def duplicate(home, name, copy):
    """An independent copy that is not active. A graph or a single Python file becomes its own graph."""
    name, copy = find(home, name), new_name(home, copy)
    if single_file(home, name):
        made = studio.duplicate_processor(home, name, copy)
    else:
        row = rows(home).get(name)
        if row is None:
            raise ValueError(f"{name} is outside the post-processor library.")
        if row["error"]:
            raise ValueError(f"{name} cannot be copied. {row['error']}")
        made = gallery.duplicate(home, name, row["revision"], copy)["name"]
    return dict(saved(home, made), copied_from=name)


def only_luna(home):
    """The profile for Luna with no other step. Made once, then reused."""
    if not os.path.lexists(home.presets / DIRECT):
        return None
    row = rows(home).get(DIRECT)
    if row is None or row["error"] or row["stages"] not in ([], [chain.luna_step(row["stages"])]):
        raise ValueError(f"{DIRECT} already exists and does more than live editing. Rename it, or name another one.")
    return row


def luna_stage(before, mode, repairs, context):
    """The wanted step. An option that is not given keeps its value, and starts as off."""
    if mode is None and before is None:
        raise ValueError("Live editing is off here. Choose the mode preview or apply.")
    mode = before["mode"] if mode is None else settings.pick("mode", mode, dict.fromkeys(("off", "preview", "apply"), ()))
    options = {}
    for key, value in dict(repairs=repairs, context=context).items():
        if mode == "off" and value is not None:
            raise ValueError("Spelling and memory belong to preview and apply.")
        options[key] = settings.boolean(value) if value is not None else bool(before and before[key])
    return None if mode == "off" else dict(type="luna", mode=mode, **options)


def live_editing(home, name=None, mode=None, *, repairs=None, context=None, allow_luna=False):
    """Set Luna as the first step of one post-processor. No name, or current, means the active one.

    `none`, or no active post-processor, means Luna with nothing after it. That profile is made when
    needed and is not active yet. For the active one, the change counts from the next recording.
    """
    home.ensure_presets()
    if name is None or name == "current":
        name = home.preset() or "none"
    if name == "none":
        row = only_luna(home)
        name = DIRECT
        if row is None and mode == "off":
            raise ValueError("No post-processor is active, so live editing is already off.")
    else:
        name = find(home, name)
        row = rows(home).get(name)
        if row is None:
            raise ValueError(f"{name} is outside the post-processor library.")
    now = row["stages"] if row else []
    before = chain.luna_step(now)
    step = luna_stage(before, mode, repairs, context)
    changed = row is None or step != before
    if changed and step:
        about = stages.Luna(step["mode"], step["repairs"], step["context"]).disclosure()
        if not settings.boolean(allow_luna):
            raise ValueError(f"This needs her approval, given as allow_luna. {about}")
        if row is None:
            unselected(home, name)
            gallery.create(home, name, [step])
    if changed and row:
        # A window for the preview is part of what she approved, as in the menu.
        gallery.save(home, name, row["revision"], [*([step] if step else []), *now[1 if before else 0:]], [],
                     native=True, allow_luna=True, separate_preview=bool(step) and step["mode"] == "preview")
    result = dict(show(home, name), changed=changed)
    if changed and step:
        result["sends"] = about
    if step and not result["active"]:
        result["next"] = f"{name} is not active. Call use with allow_luna to dictate with it."
    elif not changed and row["needs_approval"] and step:
        result["next"] = f"{name} was selected without approval for Luna. Call use with allow_luna before she dictates."
    return result
