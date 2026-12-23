"""Optional, bounded decisions about adjacent pieces of a live draft."""
import asyncio
from difflib import SequenceMatcher
import json
from pathlib import Path
import sys

from .compose import key

JUDGE = Path(__file__).resolve().parents[2] / "converse/judge/target/release/gruve-joins"


def alternative_join(left, right):
    """Match an overlap with one different reading between intact anchors."""
    a, b = list(map(key, left)), list(map(key, right))
    for size in range(min(16, len(a), len(b)), 2, -1):
        pairs = list(zip(a[-size:], b[:size]))
        if not pairs[0][0] or not pairs[-1][0]:
            continue
        different = [(x, y) for x, y in pairs if x != y]
        if len(different) != 1 or pairs[0][0] != pairs[0][1] or pairs[-1][0] != pairs[-1][1]:
            continue
        x, y = different[0]
        if (x.isalpha() and y.isalpha() and min(len(x), len(y)) >= 4
                and SequenceMatcher(None, x, y).ratio() >= 0.6):
            return left[:-size]
    return None


def alternative_word(left, right):
    """Only propose a spelling the recognizer itself heard in later context."""
    best = None
    for i, original in enumerate(left):
        term = key(original)
        if not term.isalpha() or not 4 <= len(term) <= 40:
            continue
        for word in right:
            other = key(word)
            if not other.isalpha() or not 4 <= len(other) <= 40 or term == other:
                continue
            similarity = SequenceMatcher(None, term, other).ratio()
            if similarity >= 0.6 and (best is None or similarity > best[0]):
                best = similarity, i, word.strip(".,!?;:")
    if best is None:
        return None
    _, index, replacement = best
    original = left[index].rstrip(".,!?;:")
    if not replacement.isalpha() or not original.isalpha():
        return None
    if left[index][0].isupper():
        replacement = replacement[0].upper() + replacement[1:]
    return left[:index] + [replacement + left[index][len(original):]] + left[index+1:]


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
        if (earlier, later) != (self.draft.parts[left], self.draft.parts[right]):
            return  # An out-of-order result has already changed the boundary.
        prefer_join, meaning, prefer_word = scores
        if join is not None and prefer_join >= 0.95:
            chosen = join
        elif correction and meaning >= 0.90 and prefer_word >= 0.95:
            chosen = correction
        else:
            return
        self.draft.revise(left, " ".join(before[:-24] + chosen))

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
