"""Ordered, replaceable contributions to a single dictation."""
import re

from .repair import REACH, resolve


def letters(word):
    return re.fullmatch(r"[^\W\d_](?:[-.,][^\W\d_])*[.,;:!?]*", word)


def key(word):
    return re.sub(r"\W", "", word.casefold())


def boundary(left, right):
    """Return the exclusive left end and inclusive right start in words."""
    a, b = list(map(key, left)), list(map(key, right))
    # A 2.4 s overlap can clip the first word on the right and the last on
    # the left. Anchor on intact words between them. With no reliable match
    # keep both, since a deliberate repetition is better than missing speech.
    best = (0, 0, 0)
    for i in range(max(0, len(a) - 16), len(a)):
        for j in range(min(len(b), 2)):
            length = 0
            while (i + length < len(a) and j + length < len(b)
                   and a[i + length] and a[i + length] == b[j + length]):
                length += 1
            if not length:
                continue
            end = i + length
            if end == len(a) or (end == len(a) - 1 and j + length < len(b)
                                 and b[j + length].startswith(a[-1])):
                best = max(best, (length, -j, i))
    length, negative_start, i = best
    j = -negative_start
    if length >= 2 or (length and j == 0 and i + length == len(a)):
        return i, j
    return len(a), 0


class MissingSegments(RuntimeError):
    """Only recognition failed. The audio capture itself was complete."""


class Draft:
    def __init__(self, emit, *, resolve_corrections=False):
        self.resolve_corrections = resolve_corrections
        self.emit = emit
        self.pending = {}
        self.raw = {}
        self.cuts = {}
        self.parts = {}
        self.revisions = {}

    def heard(self, event):
        if event["state"] == "pending":
            self.pending[event["id"]] = event
        self.emit(event)

    def answer(self, number, words):
        self.raw[number] = words.split()
        for right in (number, number + 1):
            left = right - 1
            if (left in self.raw and right in self.raw and
                    self.pending[left]["to"] - self.pending[right]["from"] > 5120):
                self.cuts[right] = boundary(self.raw[left], self.raw[right])
        # Aligning a cut can change either neighbor. A spoken correction
        # can reach across a few more replies if they arrived out of order.
        radius = 1 + REACH if self.resolve_corrections else 1
        for index in range(number - radius, number + radius + 1):
            if index in self.raw:
                self.refresh(index)

    def aligned(self, index):
        if index not in self.raw:
            return []
        words = self.raw[index]
        start = self.cuts.get(index, (0, 0))[1]
        end = self.cuts.get(index + 1, (len(words), 0))[0]
        return words[start:end] if start <= end else words

    def original(self, index):
        if self.resolve_corrections:
            return resolve(index, self.aligned, self.raw)
        return " ".join(self.aligned(index))

    def refresh(self, index):
        text = self.original(index)
        if index in self.revisions:
            previous, revised, _ = self.revisions[index]
            if text == previous:
                text = revised
            else:
                del self.revisions[index]
        if self.parts.get(index) == text:
            return
        state = "corrected" if index in self.parts else "text"
        self.parts[index] = text
        self.emit(dict(self.pending[index], state=state, text=text))
        # A join needs only the copied phrase. A contextual edit depends on
        # the whole excerpt. A later cut outside that evidence is harmless.
        # A spelling can also continue a second segment away.
        check = [index - 2, index - 1]
        while check:
            earlier = check.pop()
            if earlier not in self.revisions:
                continue
            _, _, support = self.revisions[earlier]
            if self.supported(earlier, support):
                continue
            del self.revisions[earlier]
            self.parts[earlier] = self.original(earlier)
            self.emit(dict(self.pending[earlier], state="corrected", text=self.parts[earlier]))
            check.extend((earlier - 2, earlier - 1))

    def supported(self, index, support):
        following = self.parts[index + 1].split()
        if following[:len(support)] != support:
            return False
        # A provider may put a full stop after an incomplete name. Treat
        # a letter on each side of the excerpt or cut as ambiguous.
        more = following[len(support):] or self.parts.get(index + 2, "").split()
        return not (support and more and letters(support[-1]) and letters(more[0]))

    def revise(self, index, text, support):
        if not self.supported(index, support):
            return  # An out-of-order result changed the evidence in flight.
        self.revisions[index] = (self.original(index), text, support)
        self.refresh(index)

    def finish(self):
        self.emit({"type": "done"})

    def transcript(self):
        if self.pending.keys() != self.parts.keys():
            missing = sorted(self.pending.keys() - self.parts.keys())
            raise MissingSegments(f"Incomplete dictation, missing segments {missing}")
        return " ".join(self.parts[i] for i in sorted(self.parts) if self.parts[i])
