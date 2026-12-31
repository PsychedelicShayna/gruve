"""One authoring conversation, without any window.

The Chat tab drives this, and so can anything else that wants a model to draft post-processors,
such as a voice assistant. It decides what is sent, states the limit the person chose, and
says whether a reply stayed inside that limit. It never writes a file: `Proposal.stage` makes
unsaved drafts in the caller's open documents, and saving those is the caller's own step.
"""
from __future__ import annotations

from dataclasses import dataclass

from ...post import author

REMEMBER = 6  # Earlier exchanges sent along with a request.


@dataclass(frozen=True)
class Scope:
    """What a reply may change: one folder, a set of files, only a new folder, or nothing."""
    kind: str = "none"       # "folder", "files", "new" or "none"
    anchor: object = None    # The folder, or the set of files.

    def limit(self, root):
        if self.kind == "folder":
            return f"You may change or add files only inside {self.anchor.relative_to(root)}/."
        if self.kind == "files":
            names = sorted(str(path.relative_to(root)) for path in self.anchor)
            return "You may change only " + " and ".join(names) + "."
        if self.kind == "new":
            return "Create a new post-processor folder. Do not change any existing file."
        return "Answer in the summary only. Do not change or add any file."

    def outside(self, proposal):
        """The proposed files that the chosen limit does not cover."""
        created = tuple(getattr(proposal, "created", ()) or ())
        if self.kind == "folder":
            return [p for p in proposal.changes if not p.is_relative_to(self.anchor)]
        if self.kind == "files":
            return [p for p in proposal.changes if p not in self.anchor]
        if self.kind == "new":
            return [p for p in proposal.changes if not any(p.is_relative_to(folder) for folder in created)]
        return list(proposal.changes)


@dataclass(frozen=True)
class Draft:
    """A request that is ready to send, exactly as a preview shows it."""
    words: str
    instruction: str
    scope: Scope
    context: object
    previous: tuple
    payload: str


class Conversation:
    def __init__(self, root):
        self.root = root
        self.turns = []  # (request, summary) pairs, oldest first.

    def prepare(self, opened, reads, words, scope):
        """Collect what would be sent. `opened` are the caller's documents, drafts included."""
        words = words.strip()
        instruction = f"{words}\n\n{scope.limit(self.root)}"
        context = author.collect(self.root, tuple(reads), opened)
        previous = tuple(self.turns[-REMEMBER:])
        return Draft(words, instruction, scope, context, previous, context.payload(instruction, previous))

    async def ask(self, writer, draft):
        return await author.generate(writer, draft.context, draft.payload)

    def record(self, draft, proposal):
        """Remember the exchange. Returns the files that break the limit, which bar using the reply."""
        self.turns.append((draft.words, proposal.summary))
        return draft.scope.outside(proposal) if proposal.changes else []

    def clear(self):
        self.turns.clear()
