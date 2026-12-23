"""Optional, bounded decisions about adjacent pieces of a live draft."""
import asyncio
from difflib import SequenceMatcher
import json
from pathlib import Path
import re
import sys

JUDGE = Path(__file__).resolve().parents[2] / "converse/judge/target/release/gruve-joins"


# English cardinal numbers are particularly easy to confuse by spelling.
NUMBERS = frozenset("""
zero one two three four five six seven eight nine ten eleven twelve thirteen
fourteen fifteen sixteen seventeen eighteen nineteen twenty thirty forty fifty
sixty seventy eighty ninety hundred thousand million billion trillion
""".split())


def quantity(word):
    term = word.strip(".,!?;:").casefold()
    return any(c.isdigit() for c in term) or all(
        part.removesuffix("s") in NUMBERS for part in term.split("-"))


def join_key(word):
    # Preserve case even for alphabetic tokens such as mW and MW.
    # Amounts, units and identifiers must agree exactly.
    plain = word.rstrip(".,!?;:")
    return plain if plain.isalpha() else word


def alternative_join(left, right):
    """Match an overlap with one different reading between intact anchors."""
    a, b = list(map(join_key, left)), list(map(join_key, right))
    for size in range(min(16, len(a), len(b)), 2, -1):
        pairs = list(zip(a[-size:], b[:size]))
        if not pairs[0][0] or not pairs[-1][0]:
            continue
        # A separate request often capitalizes its first word. Do not
        # relax case for acronyms, interior words or units after amounts.
        first, onset = pairs[0]
        if (first.islower() and first.isalpha() and onset.istitle()
                and first == onset.lower() and (len(a) == size or not quantity(a[-size - 1]))):
            pairs[0] = first, first
        different = [i for i, (x, y) in enumerate(pairs) if x != y]
        if len(different) != 1 or pairs[0][0] != pairs[0][1] or pairs[-1][0] != pairs[-1][1]:
            continue
        i = different[0]
        x, y = pairs[i]
        if x.casefold() == y.casefold() or quantity(x) or quantity(y) or quantity(pairs[i - 1][0]):
            continue
        if (x.isalpha() and y.isalpha() and min(len(x), len(y)) >= 4
                and SequenceMatcher(None, x, y).ratio() >= 0.6):
            return left[:-size]
    return None


# These frequent near-matches tend to outrank names and misheard nouns.
COMMON = frozenset("""
that this these those then them there their they what when where with have from
some more the and for his her was has you but out are our use why who how
""".split())
ENDINGS = ".,!?;:"


def candidates(words):
    for i, word in enumerate(words):
        plain = word.rstrip(ENDINGS)
        if quantity(plain) or (i and quantity(words[i - 1])):
            continue
        if plain.isalpha() and 3 <= len(plain) <= 40 and plain.casefold() not in COMMON:
            yield i, plain, plain.casefold()


def spelling(words):
    """Read explicitly introduced letters like 'spelled A N N E'."""
    for i, word in enumerate(words):
        if word.casefold().rstrip(":,") not in {"spells", "spelled", "spelt", "spelling"}:
            continue
        letters = []
        for j, item in enumerate(words[i + 1:], i + 1):
            token = item.rstrip(ENDINGS)
            parts = re.split(r"[-.,]", token)
            if all(len(c) == 1 and c.isalpha() for c in parts):
                if letters and letters[0].isupper() and token.islower():
                    break
                if (item == "I" and len(letters) >= 3 and j + 1 < len(words)
                        and words[j + 1].rstrip(ENDINGS).casefold() in {"think", "mean", "guess", "believe"}):
                    break
                letters.extend(parts)
                if item.endswith((".", "!", "?")):
                    # Only continue a dotted series such as M. A. R. C.
                    if not (len(item) == 2 and j + 1 < len(words)
                            and re.fullmatch(r"[^\W\d_]\.", words[j + 1])):
                        break
            elif letters or token.casefold() not in {"his", "her", "name", "it", "is"}:
                break
        else:
            # Both the excerpt limit and a pause between letters can
            # produce a convincing prefix. Never use an unfinished run.
            return None
        if 3 <= len(letters) <= 20:
            return "".join(letters).casefold()
    return None


def readings(words, i, term):
    """Allow two short fragments of a name, never across punctuation."""
    yield term, 1
    if i + 1 >= len(words) or len(term) > 5 or not words[i].isalpha():
        return
    tail = words[i + 1].rstrip(ENDINGS)
    if 3 <= len(tail) <= 8 and tail.isalpha() and not quantity(tail) and tail.casefold() not in COMMON:
        yield term + tail.casefold(), 2


def alternative_word(left, right):
    """Propose only a word heard or explicitly spelled in the later excerpt."""
    best = None
    spelled = spelling(right)
    later = list(candidates(right))
    if spelled and not quantity(spelled):
        later.append((None, spelled, spelled))
    for i, original, term in candidates(left):
        # Do not expand one half of a split word while leaving the other
        # half in place, even when punctuation prevents a combined edit.
        preceding = left[i - 1].rstrip(ENDINGS).casefold() if i else ""
        following = left[i + 1].rstrip(ENDINGS).casefold() if i + 1 < len(left) else ""
        for piece, size in readings(left, i, term):
            for j, replacement, other in later:
                if term == other or term + "s" == other or other + "s" == term:
                    continue
                if size == 1 and len(other) > len(term):
                    if other.startswith(term) and len(following) >= 2 and other.endswith(following[-2:]):
                        continue
                    if other == spelled:
                        if other == preceding + term:
                            continue
                    elif other.endswith(term) and preceding and other.startswith(preceding[0]):
                        continue
                if size == 2 and (piece != other or not replacement[0].isupper()):
                    continue
                similarity = SequenceMatcher(None, piece, other).ratio()
                if similarity < 0.60:
                    continue
                # Prefer an explicit spelling, then a name within a sentence.
                rank = similarity + (0.35 if spelled == other else 0)
                if replacement.istitle() and original.istitle() and i > 0:
                    rank += 0.18
                if best is None or rank > best[0]:
                    best = rank, i, j, size, original, replacement
    if best is None:
        return None
    _, i, j, size, original, replacement = best
    if original[0].isupper():
        replacement = replacement[0].upper() + replacement[1:]
    elif j is not None and replacement.istitle():
        confirmed_name = (replacement.casefold() == spelled and j + 1 < len(right)
                          and right[j + 1].casefold() == "spells")
        onset = j == 0 or right[j - 1].endswith((".", "!", "?"))
        previous = left[i - 1].casefold() if i else ""
        destination = (previous == "to" and i >= 2 and left[i - 2].casefold() in
                       {"way", "flight", "train", "trip", "drove", "flying", "going", "travel"})
        location = (destination or previous in {"at", "in", "from", "near"}
                    or previous not in {"a", "the", "some"} and
                    [word.casefold() for word in right[j + 1:j + 3]] == ["is", "in"])
        if onset and not confirmed_name and not location and replacement not in {"Git", "Python", "Docker"}:
            replacement = replacement.lower()
    final = left[i + size - 1]
    return left[:i] + [replacement + final[len(final.rstrip(ENDINGS)):]] + left[i + size:]


class Decisions:
    """One judge per recording. Its queue and answers never hold up Stop."""
    def __init__(self, draft):
        self.draft = draft
        self.queue = asyncio.Queue(maxsize=2)
        self.task = None
        self.process = None

    def heard(self, number):
        for right in (number, number + 1):
            if not self.draft.parts.get(right - 1) or not self.draft.parts.get(right):
                continue
            if not self.queue.full():
                self.queue.put_nowait(right)
                if self.task is None:
                    self.task = asyncio.create_task(self.run())

    async def run(self):
        try:
            while True:
                await self.review(await self.queue.get())
        except (OSError, ValueError, TimeoutError):
            print("Decision service unavailable, keeping the draft", file=sys.stderr)

    async def ask(self, pair):
        if self.process is None:
            self.process = await asyncio.create_subprocess_exec(
                JUDGE, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL, start_new_session=True)
        async with asyncio.timeout(3.5):
            self.process.stdin.write((json.dumps(pair) + "\n").encode())
            await self.process.stdin.drain()
            return json.loads(await self.process.stdout.readline())

    async def review(self, right):
        left = right - 1
        earlier, later = self.draft.parts[left], self.draft.parts[right]
        before, after = earlier.split(), later.split()[:24]
        a = before[-24:]
        if not a or not after or any(len(word) > 128 for word in a + after):
            return
        if not self.draft.supported(left, after):
            return
        unmatched = self.draft.cuts.get(right) == (len(self.draft.raw[left]), 0)
        join = alternative_join(a, after) if unmatched else None
        correction = alternative_word(a, after)
        if join is None and correction is None:
            return
        pair = {"earlier": " ".join(a), "later": " ".join(after),
                "current": " ".join(a + after),
                "proposed_join": " ".join(join + after) if join is not None else None,
                "proposed_correction": " ".join(correction) if correction else None}
        scores = await self.ask(pair)
        if (not isinstance(scores, list) or len(scores) != 3 or
                not all(type(p) in (float, int) and 0 <= p <= 1 for p in scores)):
            return
        if earlier != self.draft.parts[left]:
            return
        prefer_join, meaning, prefer_word = scores
        if join is not None and prefer_join >= 0.95:
            chosen = join
            support = after[:len(a) - len(join)]
        elif correction and meaning >= 0.90 and prefer_word >= 0.95:
            chosen = correction
            support = after
        else:
            return
        self.draft.revise(left, " ".join(before[:-24] + chosen), support)

    async def close(self):
        if self.task:
            self.task.cancel()
            await asyncio.gather(self.task, return_exceptions=True)
        if self.process:
            if self.process.returncode is None:
                try:
                    self.process.kill()
                except ProcessLookupError:
                    pass
            await self.process.wait()
