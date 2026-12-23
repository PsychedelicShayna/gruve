"""Optional local handling of explicit, short calendar corrections."""

DAYS = frozenset("monday tuesday wednesday thursday friday saturday sunday".split())
MONTHS = frozenset("january february march april may june july august september october november december".split())
CUES = (("no",), ("i", "mean"), ("make", "that"), ("no", "make", "that"), ("no", "i", "mean"))
SPAN = 1 + max(map(len, CUES))
# A correction can span four boundaries. Inspect up to four more replies
# for context, always relative to the same old and new words.
CONTEXT = 4
REACH = SPAN + CONTEXT


def calendar(word):
    name = word.casefold()
    if name in {"may", "march"} and not word[0].isupper():
        return None
    return DAYS if name in DAYS else MONTHS if name in MONTHS else None


def negated(words, pos):
    owner = words[pos][0]
    following = ""
    for i in range(pos - 1, -1, -1):
        number, word = words[i]
        if owner - number > CONTEXT or not word or word.endswith((".", "?", "!")):
            break
        term = word.rstrip(",").casefold()
        if (term in {"not", "never"} or term.endswith(("n't", "n’t"))
                or (term, following) in {("instead", "of"), ("rather", "than")}):
            return True
        following = term
    return False


def cue_word(words, i):
    owner, word = words[i]
    # A recognizer can add a period to a cue just because its clip ended.
    return word.rstrip(",." if owner != words[i + 1][0] else ",").casefold()


def replacement_at(words, pos):
    owner, original = words[pos]
    old = original.rstrip(",.")
    group = calendar(old)
    if not group or negated(words, pos):
        return None
    for cue in CUES:
        end = pos + len(cue) + 1
        if end >= len(words) or words[end][0] - owner > SPAN:
            continue
        if tuple(cue_word(words, i) for i in range(pos + 1, end)) != cue:
            continue
        first, marker = words[pos + 1]
        if cue[0] != "no" and first == owner and not original.endswith((",", ".")):
            continue
        number, replacement = words[end]
        new = replacement.rstrip(",.!?;:")
        if calendar(new) != group or new.casefold() == old.casefold():
            continue
        # Leave a new clause or a noun such as "Wednesday shifts" intact.
        if (not replacement.endswith((".", "!", "?", ";", ":")) and end + 1 < len(words)
                and words[end + 1][0] - number <= CONTEXT and words[end + 1][1]):
            following = words[end + 1][1].rstrip(",.").casefold()
            if original.endswith(".") or (cue == ("no",) and not marker.endswith((",", "."))):
                continue
            if following not in {"at", "in", "morning", "afternoon", "evening", "night", "no"}:
                continue
        if cue == ("no",) and original.endswith(".") and not marker.endswith((",", ".")):
            continue
        return end
    return None


def resolve(index, aligned, raw):
    """Return the contribution of one segment. Leave the replacement in place."""
    words = []
    for number in range(index - REACH, index + REACH + 1):
        # A missing or silent clip breaks a correction. A clip repeated
        # entirely in its neighbor contributes no tokens.
        contribution = aligned(number) if raw.get(number) else [""]
        words.extend((number, word) for word in contribution)
    drop = set()
    for pos, (owner, _) in enumerate(words):
        if index - SPAN <= owner <= index:
            end = replacement_at(words, pos)
            if end is not None:
                drop.update(range(pos, end))
    return " ".join(word for i, (owner, word) in enumerate(words) if owner == index and i not in drop)
