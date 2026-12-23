"""Optional, bounded decisions about adjacent pieces of a live draft."""
import asyncio
from difflib import SequenceMatcher
import json
from pathlib import Path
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
COMMON = frozenset("that this these those then them there their they what when where with have from some more".split())


def candidates(words):
    for i, word in enumerate(words):
        plain = word.rstrip(".,!?;:")
        if quantity(plain) or (i and quantity(words[i - 1])):
            continue
        if plain.isalpha() and 4 <= len(plain) <= 40 and plain.casefold() not in COMMON:
            yield i, plain, plain.casefold()


def alternative_word(left, right):
    """Only propose a spelling the recognizer itself heard in later context."""
    best = None
    later = list(candidates(right))
    for i, original, term in candidates(left):
        for j, replacement, other in later:
            if term == other or term + "s" == other or other + "s" == term:
                continue
            similarity = SequenceMatcher(None, term, other).ratio()
            if similarity >= 0.6 and (best is None or similarity > best[0]):
                best = similarity, i, j, original, replacement
    if best is None:
        return None
    _, i, j, original, replacement = best
    if original[0].isupper():
        replacement = replacement[0].upper() + replacement[1:]
    elif replacement.istitle() and (j == 0 or right[j-1].endswith((".", "!", "?"))):
        replacement = replacement.lower()
    return left[:i] + [replacement + left[i][len(original):]] + left[i+1:]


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
