"""Create and change post-processors from a description, for callers without a review screen.

A model writes the files. The code is checked but never run here, and nothing here makes a
post-processor active. A new one is saved in a folder of its own. A change to existing files waits
as a private draft until save() is called with its id.

The authoring backend is post/author.py, which Studio's chat uses too.
"""

import asyncio
from dataclasses import dataclass
import json
import os
import re
import secrets

from ..core.files import save as save_file
from ..post import author, files, library, models, studio
from ..shape.filters import chain, stages
from . import profiles, settings

WRITERS = dict(luna=models.LUNA, haiku=models.HAIKU)
SECONDS = 100  # The voice tool gives up after 120.
KEPT = 20
SHOWN = 24_000
NOTE = ("GRUVE checked that it is well formed. It did not run it. "
        "It is Python that runs with her permissions, so tell her what it does.")


@dataclass(frozen=True)
class Source:
    """An existing post-processor and the files of it that the writer gets to see."""

    name: str
    path: object
    row: dict
    targets: tuple


def source(home, name):
    name = profiles.find(home, name)
    row = profiles.rows(home).get(name)
    if row is None:
        raise ValueError(f"{name} is outside the post-processor library.")
    path = home.presets / name
    targets = [path]
    try:
        if entry := stages.post_entry(path):
            linked, _ = files.source_bundle(home.presets, entry)
        else:
            linked = studio.linked_paths(studio.open_file(home.presets, path)) if path.is_file() else ()
        # The folder stands for the files directly in it. Others are named one by one.
        targets += [file for file in linked if file != path and file.parent != path]
    except (OSError, ValueError, RecursionError):
        pass  # It is broken. A change may be meant to repair it, so show what is there.
    return Source(name, path, row, tuple(targets))


def copyable(old):
    """Steps that are no files, and a final command, would be missing from a new graph."""
    if old.row["error"]:
        raise ValueError(f"{old.name} cannot be copied. {old.row['error']}")
    luna = chain.luna_step(old.row["stages"])
    if old.row["action"] or any(step["type"] != "file" for step in old.row["stages"][1 if luna else 0:]):
        raise ValueError(f"{old.name} has steps that a new graph cannot take over. "
                         "Use duplicate, or describe a new one without based_on.")
    return luna


def generate(context, instruction, writer):
    """Ask for one proposal. Every refusal leaves the library as it was."""
    payload = context.payload(instruction)
    try:
        proposal = asyncio.run(asyncio.wait_for(author.generate(WRITERS[writer], context, payload), SECONDS))
        staged = {}
        proposal.stage(staged)  # Checks once more that nothing changed while the model was writing.
    except TimeoutError:
        raise RuntimeError(f"No draft after {SECONDS} seconds. Nothing was written.") from None
    except (OSError, ValueError) as error:
        raise ValueError(f"The draft was refused and nothing was written. {error}") from None
    return proposal, staged


def refuse(why):
    raise ValueError(f"The draft was refused and nothing was written. {why}")


def answer(proposal, context, writer):
    return dict(summary=proposal.summary, sent=dict(
        to=profiles.COMPANIES[WRITERS[writer].provider], files=[context.name(path) for path in context.files]))


def draft(home, folder, request, *, name=None, new_name=None, based_on=None, writer="luna"):
    """Describe a new post-processor (new_name) or a change to an existing one. No name means the active one.

    `folder` holds the drafts that wait for save(). The request and the files named in the reply
    under `sent` go to the writer's provider.
    """
    if not isinstance(request, str) or not request.strip():
        raise ValueError("Say in request what the post-processor should do.")
    writer = settings.pick("writer", writer, {key: (model.name,) for key, model in WRITERS.items()})
    home.ensure_presets()
    if new_name is None:
        if based_on is not None:
            raise ValueError("based_on belongs to a new post-processor. Give it a new_name.")
        return change(home, folder, request, source(home, name), writer)
    if name is not None:
        raise ValueError("With new_name, say in based_on which post-processor to start from.")
    return create(home, request, profiles.new_name(home, new_name),
                  source(home, based_on) if based_on not in (None, "none") else None, writer)


def create(home, request, name, old, writer):
    root = home.presets
    folder = library.destination(root, root, name)
    luna = copyable(old) if old else None
    context = author.collect(root, old.targets if old else (), {})
    instruction = f'Make one new post-processor in the new folder "{name}". Change no existing file.\n'
    if old:
        if not context.files:
            raise ValueError(f"{old.name} has no Python or text files to start from.")
        instruction += (f'Start from the attached "{old.name}". Put a copy of every file it needs directly in '
                        f'"{name}", so that it does not depend on "{old.name}", and apply the request to the copy.\n')
    proposal, staged = generate(context, instruction + "Request: " + request, writer)
    result = dict(answer(proposal, context, writer), saved=False)
    if not staged:
        return dict(result, next="Nothing was written. The summary answers or asks something.")
    if tuple(proposal.created) != (folder,) or any(path.parent != folder for path in staged):
        refuse(f"It did not keep to the new folder {name}.")
    author.save(home, staged.values(), live=luna)
    result.update(profiles.saved(home, name), written=sorted(map(str, staged)), note=NOTE)
    if outside := [file for file in result.get("files", ()) if not file.startswith(f"{folder}/")]:
        result["shares"] = outside  # A later change to these changes the new one too.
    result["next"] = f"{name} is saved but not active. Call use when she wants to dictate with it."
    return result


def change(home, folder, request, old, writer):
    context = author.collect(home.presets, old.targets, {})
    if not context.files:
        raise ValueError(f"{old.name} has no Python or text files to change.")
    instruction = (f'Change the attached post-processor "{old.name}". Do not make another post-processor, '
                   "and put new files only in its own folder.\nRequest: ")
    proposal, staged = generate(context, instruction + request, writer)
    result = dict(answer(proposal, context, writer), name=old.name, saved=False)
    if not staged:
        return dict(result, next="Nothing was changed. The summary answers or asks something.")
    if proposal.created:
        refuse("It made another post-processor. Use new_name for that.")
    if any(path not in context.files and path.parent != old.path for path in staged):
        refuse(f"It added a file outside {old.name}.")
    texts = {path: item.text for path, item in context.files.items()} | {p: doc.source for p, doc in staged.items()}
    companies, named = profiles.contacts(texts)
    if profiles.opaque(old.row):
        companies.add("unknown")
    if chain.luna_step(old.row["stages"]):
        companies.add("OpenAI")
        named.add("openai gpt-6-luna")
    diffs = {path: proposal.diff(path) for path in staged}
    record = dict(version=1, name=old.name, request=request, summary=proposal.summary,
                  sources={context.name(path): item.stamp for path, item in context.files.items()},
                  changes={context.name(path): doc.source for path, doc in staged.items()},
                  diffs={context.name(path): text for path, text in diffs.items()})
    key = secrets.token_hex(4)
    file = folder / f"{key}.json"
    save_file(file, json.dumps(record, ensure_ascii=False))
    prune(folder)
    result.update(draft=key, active=old.row["selected"], providers=sorted(companies), models=sorted(named),
                  changes=[dict(file=str(path), new=path not in context.files) for path in staged],
                  affects=profiles.users(home, staged), note=NOTE)
    if home.preset() in result["affects"]:  # Also when it only links to one of these files.
        result["warning"] = f"{home.preset()} is active and uses these files. Saving changes its next recording."
    text = "".join(diffs.values())
    result["diff"] = text[:SHOWN]
    if len(text) > SHOWN:
        result["diff_shortened"] = f"The whole diff is in {file}."
    result["next"] = f"Nothing in {old.name} has changed. Tell her what would change, then call save with this draft."
    return result


def prune(folder):
    """Keep the newest drafts. One that was never saved is of no use for long."""
    waiting = sorted(folder.glob("*.json"), key=lambda file: file.stat().st_mtime_ns, reverse=True)
    for file in waiting[KEPT:]:
        file.unlink(missing_ok=True)


def save(home, folder, key):
    """Write one draft, if every file that its writer saw is still the same."""
    if not isinstance(key, str) or not re.fullmatch(r"[0-9a-f]{8}", key):
        raise ValueError("Give the draft id from the reply to draft.")
    file = folder / f"{key}.json"
    try:
        record = json.loads(file.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise ValueError("There is no such draft. It was saved already, or newer ones replaced it.") from None
    root, name = home.presets, record["name"]
    stamps = {root / path: tuple(stamp) for path, stamp in record["sources"].items()}
    changes = {root / path: (text, stamps.get(root / path)) for path, text in record["changes"].items()}
    for path in {**stamps, **changes}:
        try:
            now = files.identity(path) if os.path.lexists(path) else None
        except (OSError, ValueError):
            now = "changed"
        if now != stamps.get(path):
            raise ValueError(f"{path.relative_to(root)} changed after this draft was made. "
                             "Nothing was written. Make a new draft.")
    docs = []
    for path, (text, stamp) in changes.items():
        doc = studio.open_file(root, path) if stamp else studio.Document(path, text, None)
        doc.stamp = stamp  # A change since the check above is refused under the library's lock.
        doc.edit(text)
        docs.append(doc)
    if entry := stages.post_entry(root / name):  # Also when the draft only changes one of its functions.
        files.validate_edits(root, entry, {doc.path: doc.source for doc in docs})
    author.save(home, docs)
    file.unlink(missing_ok=True)
    affected = profiles.users(home, changes)
    result = dict(profiles.saved(home, name), written=sorted(map(str, changes)), summary=record["summary"],
                  affects=affected, note=NOTE)
    if home.preset() in affected:
        result["warning"] = f"{home.preset()} is active and uses these files. The change counts from the next recording."
    return result
