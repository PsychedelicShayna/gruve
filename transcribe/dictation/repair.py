"""Optional local handling of explicit, short calendar corrections."""

DAYS = frozenset("monday tuesday wednesday thursday friday saturday sunday".split())
MONTHS = frozenset("january february march april may june july august september october november december".split())
CUES = (("no",), ("i", "mean"), ("make", "that"), ("no", "make", "that"), ("no", "i", "mean"))
SPAN = 1 + max(map(len, CUES))
# A correction can span four boundaries. Inspect up to four more replies
# for context, always relative to the same old and new words.
CONTEXT = 4
CONTINUATIONS = frozenset("""
at in with and for to on by the please
""".split())
DAYPARTS = {"morning", "afternoon", "evening", "night"}
# A second explicit correction can supply the missing pause after the
# first replacement. Include both cues and the same trailing context.
REACH = 2 * SPAN + CONTEXT
CLAUSE_VERBS = {"is", "are", "was", "were", "works", "work", "would", "will", "can", "has", "have"}


def calendar(word):
    name = word.casefold()
    if name in {"may", "march"} and not word[0].isupper():
        return None
    return DAYS if name in DAYS else MONTHS if name in MONTHS else None


def continues(words, i, limit):
    """A clip-final period before a lowercase continuation can be automatic."""
    if i + 1 >= len(words):
        return False
    owner, word = words[i]
    number, following = words[i + 1]
    if number > limit or not following or word.endswith(("?", "!", ";", ":")):
        return False
    return not word.endswith(".") or (number != owner and following[0].islower())


def negated(words, pos):
    owner = words[pos][0]
    following = ""
    for i in range(pos - 1, -1, -1):
        number, word = words[i]
        if owner - number > CONTEXT or not word or not continues(words, i, owner):
            break
        term = word.rstrip(",.").casefold()
        if term == "no" and not word.endswith(",") and following not in {"make", "i"}:
            return True
        if (term in {"not", "never", "cannot"} or term.endswith(("n't", "n’t"))
                or (term, following) in {("instead", "of"), ("rather", "than")}):
            return True
        following = term
    return False


def cue_word(words, i):
    owner, word = words[i]
    # A recognizer can add a period to a cue just because its clip ended.
    return word.rstrip(",." if owner != words[i + 1][0] else ",").casefold()


def starts_clause(words, end, limit):
    for i in range(end + 1, min(len(words), end + 7)):
        if not continues(words, i - 1, limit):
            break
        word = words[i][1]
        term = word.rstrip(",.!?;:").casefold()
        if term in CLAUSE_VERBS or term.endswith(("n't", "n’t")):
            return True
        if word.endswith(","):
            break
    return False


def fits_sentence(words, pos, end, cue, group, allow_chain):
    owner, original = words[pos]
    first, marker = words[pos + 1]
    number, replacement = words[end]
    if cue[0] != "no" and first == owner and not original.endswith((",", ".")):
        return False
    if cue == ("i", "mean") and pos and owner - words[pos - 1][0] <= CONTEXT:
        if words[pos - 1][1].casefold() in {"say", "says", "said", "saying"}:
            return False

    # "We work Tuesday. No Wednesday." and "Tuesday no Wednesday shifts"
    # can both exclude Wednesday. Leave them intact.
    bare_no = cue == ("no",) and not marker.endswith((",", "."))
    if bare_no and original.endswith("."):
        return False
    limit = number + CONTEXT
    if not continues(words, end, limit):
        return True
    if bare_no:
        return False
    if replacement.endswith(","):
        return True
    if allow_chain and replacement_at(words, end, allow_chain=False) is not None:
        return True
    if (original.endswith(".") and first == owner) or starts_clause(words, end, limit):
        return False
    following = words[end + 1][1].rstrip(",.").casefold()
    if following in DAYPARTS:
        return (words[end + 1][1].endswith(",") or not continues(words, end + 1, limit)
                or words[end + 2][1].casefold() in {"at", "in"})
    return following in CONTINUATIONS or (group == MONTHS and following[:1].isdigit())


def replacement_at(words, pos, *, allow_chain=True):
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
        new = words[end][1].rstrip(",.!?;:")
        if (calendar(new) == group and new.casefold() != old.casefold()
                and fits_sentence(words, pos, end, cue, group, allow_chain)):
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
