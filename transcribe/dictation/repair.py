"""Optional local handling of explicit, short calendar corrections."""

DAYS = frozenset("monday tuesday wednesday thursday friday saturday sunday".split())
MONTHS = frozenset("january february march april may june july august september october november december".split())
CUES = (("no",), ("i", "mean"), ("make", "that"), ("no", "make", "that"))
# One old word, at most three cue words, then the replacement.
REACH = 1 + max(map(len, CUES))


def resolve(index, aligned, raw):
    """Return the contribution of one segment. Leave the replacement in place."""
    words = []
    for number in range(index - REACH, index + REACH + 1):
        # Unanswered and silent clips break a possible correction. A clip
        # repeated entirely in its neighbor contributes no tokens.
        contribution = aligned(number) if raw.get(number) else [""]
        words.extend((number, word) for word in contribution)
    drop = set()
    for pos, (owner, original) in enumerate(words):
        old = original.rstrip(",.").casefold()
        group = DAYS if old in DAYS else MONTHS if old in MONTHS else None
        if not group:
            continue
        for cue in CUES:
            end = pos + len(cue) + 1
            if end >= len(words) or words[end][0] - owner > REACH:
                continue
            if tuple(w.rstrip(",").casefold() for _, w in words[pos + 1:end]) != cue:
                continue
            replacement = words[end][1]
            new = replacement.rstrip(",.!").casefold()
            if new == old or new not in group:
                continue
            # In "Tuesday, no Wednesday shifts", no modifies Wednesday.
            if cue == ("no",) and not words[pos + 1][1].endswith(","):
                same_sentence = (not replacement.endswith((".", "!")) and end + 1 < len(words)
                                 and words[end + 1][0] - owner <= REACH and words[end + 1][1])
                if original.endswith(".") or same_sentence:
                    continue
            drop.update(range(pos, end))
            break
    return " ".join(word for i, (owner, word) in enumerate(words) if owner == index and i not in drop)
