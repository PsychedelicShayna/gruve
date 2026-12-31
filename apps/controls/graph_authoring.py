"""One authoring conversation, without any window.

The Chat tab drives this, and so can anything else that wants a model to draft post-processors,
such as a voice assistant. It decides what is sent, states the limit the person chose, and
sorts a reply's files into those inside that limit and those outside it. Files outside are left
out of what is used unless the person includes them one by one. It never writes a file: `Proposal.stage` makes
unsaved drafts in the caller's open documents, and saving those is the caller's own step.
"""
from __future__ import annotations

from dataclasses import dataclass, field, replace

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
        created = proposal.created
        if self.kind == "folder":
            return [p for p in proposal.changes if not p.is_relative_to(self.anchor)]
        if self.kind == "files":
            return [p for p in proposal.changes if p not in self.anchor]
        if self.kind == "new":
            return [p for p in proposal.changes if not any(p.is_relative_to(folder) for folder in created)]
        return list(proposal.changes)


@dataclass
class Reply:
    """A proposal, sorted by the limit its request stated.

    `inside` files are used as they come. `outside` files broke the limit: each is left out until the
    person includes it, so one click can never change something the request did not allow.
    """
    proposal: object
    inside: tuple
    outside: tuple
    included: set = field(default_factory=set)

    def include(self, path, wanted=True):
        if path in self.outside:
            (self.included.add if wanted else self.included.discard)(path)

    def chosen(self):
        """The part of the proposal that would become drafts now."""
        keep = {*self.inside, *self.included}
        return replace(self.proposal, changes={p: text for p, text in self.proposal.changes.items() if p in keep})

    def touches(self, folder):
        """Existing files of `folder` that this reply changes, such as those of the post-processor in use."""
        if folder is None:
            return []
        known = self.proposal.context.files
        return [p for p in self.proposal.changes if p in known and (p == folder or p.is_relative_to(folder))]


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
        """Remember the exchange. Returns the reply with its files sorted by the limit of the request."""
        self.turns.append((draft.words, proposal.summary))
        outside = tuple(draft.scope.outside(proposal))
        return Reply(proposal, tuple(p for p in proposal.changes if p not in outside), outside)

    def clear(self):
        self.turns.clear()
