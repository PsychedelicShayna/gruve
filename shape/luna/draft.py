"""One unsent recording. Only exact, unambiguous source spans can become edits."""
from dataclasses import dataclass, replace
import re
import unicodedata

MAX_TEXT = 48_000
MAX_EDITS = 32


class Refused(ValueError):
    """No change. This is also the safe default for an incomplete proposal."""


def inside_word(text, at):
    if not 0 < at < len(text):
        return False
    left, right = text[at-1:at+1]
    if unicodedata.category(right).startswith("M"):
        return True  # Never split a combining character from its base.
    # A boundary between adjacent ideographs need not contain whitespace.
    unspaced = ("CJK ", "HIRAGANA ", "KATAKANA ", "THAI ", "LAO ", "KHMER ", "MYANMAR ")
    if any(unicodedata.name(c, "").startswith(unspaced) for c in (left, right)):
        return False
    return all(c.isalnum() or c == "_" or unicodedata.category(c).startswith("M") for c in (left, right))


def unique(text, needle):
    start = text.find(needle)
    if not needle.strip() or start < 0 or text.find(needle, start + 1) >= 0:
        raise Refused
    if inside_word(text, start) or inside_word(text, start + len(needle)):
        raise Refused
    return start


def ends_in_list(value):
    """Keep continuing speech out of the last item without breaking prose."""
    lines = value.rstrip().splitlines()
    return len(lines) >= 2 and all(
        re.match(r"^[ \t]*(?:[-*+•]|[0-9]+[.)])[ \t]+\S", line) for line in lines[-2:])


def join(left, right):
    """Close the gap left by a spoken instruction, preserving dictated newlines."""
    if not left:
        return right.lstrip(" \t")
    if left.endswith("\n"):
        return left + right.lstrip(" \t")
    if right.startswith((".", ",", ";", "!", "?", ":")) or not right:
        left = left.rstrip(" \t")
    elif left.endswith((" ", "\t")) and right[0].isspace():
        left = left.rstrip(" \t")
    if not right:
        return left
    if left and not (left[-1].isspace() or right[0].isspace() or right[0] in ".,;!?:"):
        return left + " " + right
    return left + right


@dataclass(frozen=True)
class Mark:
    start: int
    before: str
    after: str


@dataclass(frozen=True)
class Edit:
    kind: str
    instruction: str
    find: str
    replace: str
    retain: bool = False

    def drops_words(self):
        """Anchoring a removal in a longer phrase can look like replacement."""
        if self.kind not in ("repair", "change"):
            return self.kind == "remove"
        before, after = (re.findall(r"\w+", s.casefold()) for s in (self.find, self.replace))
        remaining = iter(before)
        return len(after) < len(before) and all(word in remaining for word in after)

    def shortens(self):
        return (self.kind in ("change", "repair") and (len(self.find.split()) > 1 or len(self.find) > 30)
                and len(self.replace.strip()) * 3 <= len(self.find.strip()))

    @classmethod
    def parse(cls, data):
        if type(data) is not dict or set(data) - {"kind", "instruction", "find", "replace", "retain"}:
            raise Refused
        if type(data.get("retain", False)) is not bool:
            raise Refused
        for key, limit in (("kind", 12), ("instruction", 2400), ("find", 4096), ("replace", 6000)):
            value = data.get(key)
            if (type(value) is not str or len(value) > limit
                    or any(ord(c) < 32 and c not in "\t\n" for c in value)
                    or any(0xd800 <= ord(c) <= 0xdfff for c in value)):
                raise Refused
        if data["kind"] not in ("change", "remove", "insert", "repair", "undo", "accept", "keep"):
            raise Refused
        return cls(**data)


@dataclass(frozen=True)
class Revision:
    # Keep the evidence horizon as well as the consumed span. If recognition
    # changes a later clarification the entire interpretation needs a new look.
    evidence: str
    consumed: int
    output: str
    mark: Mark | None
    edit: Edit
    start: int
    shown: str = ""


@dataclass(frozen=True)
class Frame:
    raw: str
    previous: Revision | None = None

    @property
    def mark(self):
        return self.previous.mark if self.previous else None

    @property
    def consumed(self):
        return self.previous.consumed if self.previous else 0

    @property
    def fresh(self):
        return self.raw[self.consumed:]

    def render(self, fresh):
        if self.previous is None:
            return fresh
        if self.previous.edit.kind == "repair":
            return self.previous.output + fresh
        return join(self.previous.output, fresh)

    @property
    def text(self):
        return self.render(self.fresh)

    def propose(self, edit):
        if edit.kind == "repair":
            # Passive repairs are single short substitutions in new speech.
            if (edit.drops_words() or edit.shortens() or edit.instruction or edit.retain
                    or not edit.replace.strip() or edit.find == edit.replace
                    or max(len(edit.replace), len(edit.find)) > 80
                    or max(len(edit.replace.split()), len(edit.find.split())) > 5
                    or "\n" in edit.find + edit.replace):
                raise Refused
            start = self.consumed + unique(self.fresh, edit.find)
            end = start + len(edit.find)
            source = self.render(self.raw[self.consumed:end])
            pos = unique(source, edit.find)
            if pos + len(edit.find) != len(source):
                raise Refused
            output = source[:pos] + edit.replace
            mark = Mark(pos, edit.find, edit.replace)
        else:
            start = self.consumed + unique(self.fresh, edit.instruction)
            end = start + len(edit.instruction)
            if inside_word(self.raw, start) or inside_word(self.raw, end):
                raise Refused
            source = self.render(self.raw[self.consumed:start]).rstrip(" \t")
            output, mark = self._apply(edit, source)
            if edit.retain:
                output = join(output, edit.instruction)
        result = output + self.raw[end:] if edit.kind == "repair" else join(output, self.raw[end:])
        if not result.strip() or len(result) > MAX_TEXT:
            raise Refused
        return Revision(self.raw, end, output, mark, edit, start)

    def _apply(self, edit, source):
        if edit.kind in ("change", "remove"):
            if (edit.kind == "remove" and edit.replace) or (edit.kind == "change" and not edit.replace.strip()):
                raise Refused
            pos = unique(source, edit.find)
            if edit.find == edit.replace:
                raise Refused
            right = source[pos + len(edit.find):]
            if edit.kind == "remove":
                # Include any redundant space in the reversible span.
                if pos == 0 or source[pos-1].isspace():
                    right = right.lstrip(" ")
                if not right or right.startswith((".", ",", ";", ":", "?", "!")):
                    pos = len(source[:pos].rstrip(" "))
                removed = source[pos:len(source)-len(right)]
                return source[:pos] + right, Mark(pos, removed, "")
            # The writer may append a block by repeating the last sentence
            # as an anchor, instead of using an insert at the same boundary.
            value = edit.replace
            append = value.startswith(edit.find + "\n") and "\n" in value[len(edit.find):].strip()
            if not right and not value.endswith("\n") and (append or ends_in_list(value)):
                value += "\n"
            return source[:pos] + value + right, Mark(pos, edit.find, value)
        if edit.kind == "insert" and not edit.find and edit.replace.strip():
            value = edit.replace
            if "\n" in value.strip():
                if source and not value.startswith("\n"):
                    value = "\n" + value
                if not value.endswith("\n"):
                    value += "\n"
            output = join(source, value)
            return output, Mark(len(source), "", output[len(source):])
        if edit.kind == "keep" and not edit.replace:
            unique(source, edit.find)
            return source, None
        if edit.find or edit.replace or self.mark is None:
            raise Refused
        if edit.kind == "accept":
            return source, None
        if edit.kind == "undo":
            m = self.mark
            if m.start > len(source) or not source.startswith(m.after, m.start):
                raise Refused
            left = source[:m.start] + m.before
            end = m.start + len(m.after)
            # A newline at the end of a block absorbed the leading space
            # before later speech. Rejoin that boundary when restoring it.
            # A retained instruction also used join() at that boundary.
            tail = self.previous.output[end:]
            prior = self.previous.edit
            retained = prior.retain and tail == prior.instruction.lstrip(" \t")
            if m.after.endswith("\n") and (not tail or retained):
                return join(left, source[end:]), None
            return left + source[end:], None
        raise Refused


class Document:
    def __init__(self):
        self.revisions = []
        self.frame = Frame("")

    def update(self, raw):
        while self.revisions:
            evidence = self.revisions[-1].evidence
            if raw.startswith(evidence) and not (self.revisions[-1].consumed == len(evidence)
                                                 and inside_word(raw, len(evidence))):
                break
            self.revisions.pop()
        self.frame = Frame(raw, self.revisions[-1] if self.revisions else None)
        return self.frame

    def commit(self, frame, revision, *, allow_append=False):
        current = self.frame.raw
        if (self.frame is not frame and not (allow_append and frame.previous is self.frame.previous
                                            and current.startswith(frame.raw) and current != frame.raw
                                            and not (revision.consumed == len(frame.raw)
                                                     and inside_word(current, len(frame.raw))))):
            raise Refused
        if (revision.evidence != frame.raw
                or len(self.revisions) >= MAX_EDITS or revision.consumed <= frame.consumed):
            raise Refused
        self.revisions.append(replace(revision, shown=current))
        return self.update(current)
