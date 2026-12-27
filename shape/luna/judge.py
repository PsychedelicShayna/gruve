"""Route speech with scores and check each proposed edit against independent evidence."""
import asyncio
from dataclasses import asdict, dataclass
import re

from .client import Unavailable
from .draft import Edit, Frame, Refused, Revision
from .policy import (AUTOMATIC, CHECK_POLICY, CUT, CUT_POLICY, DELETION, LATER, LATER_POLICY, MASK, MASK_POLICY, REACTION,
                     REACTION_POLICY, REPAIR, REPLY, ROUTE, SCOPE, SETTING, SHORT_REPLY_POLICY,
                     SPELLING, TARGET, TARGET_POLICY, VERIFY, WORD, WORD_POLICY, WRITE, with_context)

ADDRESS = re.compile(r"\b(?:luna|decisions)\b", re.IGNORECASE)


@dataclass(frozen=True)
class Reading:
    label: str
    score: float | None = None
    complete: float | None = None


def passage(frame, context):
    return dict(earlier=frame.previous.output if frame.previous else "",
                fresh=frame.fresh, mark=asdict(frame.mark) if frame.mark else None, context=context)


def reaction(frame, text):
    # "Undo the folder color" can only be judged if the reader sees the
    # folder. Keep both excerpts aligned around the one reversible span.
    mark = frame.mark
    page = frame.previous.output
    left = page[max(0, mark.start - 160):mark.start]
    end = mark.start + len(mark.after)
    right = page[end:end + 160]
    if frame.previous.edit.kind == "repair":
        # A passive revision consumes only through the corrected term.
        # Complete its excerpt from that snapshot, never from later speech.
        revision = frame.previous
        suffix = revision.evidence[revision.consumed:]
        right = suffix.partition(text)[0][:160]
    return dict(original=left + mark.before + right, revised=left + mark.after + right,
                automatic=frame.previous.edit.kind == "repair", speech=text)


def highlighted_word(frame, text):
    # The deletion question needs the exact highlight, not the whole sentence.
    return dict(original=frame.mark.before, replacement=frame.mark.after,
                automatic=frame.previous.edit.kind == "repair", speech=text)


async def pair(first, second):
    # Cancel the sibling on failure, including during shutdown.
    async with asyncio.TaskGroup() as group:
        a, b = group.create_task(first), group.create_task(second)
    return a.result(), b.result()


async def prefer(api, frame, revision, context):
    source = frame.text
    edited = Frame(frame.raw, revision).text

    async def compare(a, b):
        return await api.score(SPELLING, dict(context=context, A=a, B=b), REPAIR)

    forward, back = await pair(compare(edited, source), compare(source, edited))
    return (forward["better"] >= .9 and back["better"] <= .1
            and max(forward["deliberate"], back["deliberate"]) <= .15)


async def verify_reply(api, evidence, gap, kind):
    # Direct "undo that" and descriptive "restore the folder color" replies
    # score differently. Neither reading can waive the independent vetoes.
    async with asyncio.TaskGroup() as group:
        detailed = group.create_task(api.score(REACTION_POLICY, evidence, REPLY))
        brief = group.create_task(api.score(SHORT_REPLY_POLICY, evidence, REPLY))
        target = group.create_task(api.score(TARGET_POLICY, evidence, TARGET))
        quote = group.create_task(api.score(MASK_POLICY, gap, MASK))
    checks = detailed.result(), brief.result()
    support = [check[kind] for check in checks]
    opposite = "accept" if kind == "undo" else "undo"
    return (max(support) >= .8 and min(support) >= .1
            and max(target.result().values()) < .2 and max(quote.result().values()) < .35
            and all(max(c[opposite], c["quoted"], c["extra"]) < .35 for c in checks))


async def verify(api, frame: Frame, rev: Revision, context, *, resolved=False, removal=False):
    if rev.edit.kind == "repair":
        return await prefer(api, frame, rev, context)
    proposal = asdict(rev.edit)
    data = dict(before=frame.render(frame.raw[frame.consumed:rev.start]),
                aside=proposal.pop("instruction"), after=frame.raw[rev.consumed:],
                mark=asdict(frame.mark) if frame.mark else None, context=context, proposal=proposal)
    gap = dict(before=data["before"], after=frame.raw[rev.consumed:])
    strict = rev.edit.drops_words() or rev.edit.shortens() or (removal and rev.edit.kind == "change")
    if frame.mark and rev.edit.kind in ("change", "remove"):
        start = data["before"].index(rev.edit.find)
        overlap = (start < frame.mark.start + len(frame.mark.after)
                   and start + len(rev.edit.find) > frame.mark.start)
        lost_mark = (overlap and len(rev.edit.replace.split()) < len(rev.edit.find.split())
                     and frame.mark.after.casefold() not in rev.edit.replace.casefold())
        strict = strict or lost_mark
        if overlap and not resolved and (rev.edit.drops_words() or removal or lost_mark):
            # A rewrite like "A yellow apple" -> "An apple" can delete the
            # mark even though the changed article makes it a substitution.
            if len(rev.edit.find) <= len(frame.mark.after):
                return False
            scope = await api.score(CHECK_POLICY, dict(aside=data["aside"], mark=data["mark"],
                                                       before=data["before"]), SCOPE)
            if scope["larger"] < .96 or scope["highlight"] > .1:
                return False
    if resolved:
        if (rev.edit.kind != "remove" or not frame.mark or rev.edit.find != frame.mark.after
                or len(rev.edit.find.split()) != 1 or rev.edit.retain):
            return False
        request = dict(highlighted=frame.mark.after, reaction=data["aside"], page=data["before"])
        check, quote = await pair(api.score(CUT_POLICY, request, CUT), api.score(MASK_POLICY, gap, MASK))
        return (check["word"] >= .9 and check["only"] >= .96
                and max(check["other"], *quote.values()) < .2)
    if rev.edit.kind in ("accept", "undo"):
        return not rev.edit.retain and await verify_reply(
            api, reaction(frame, data["aside"]), gap, rev.edit.kind)
    if rev.mark and rev.edit.kind in ("change", "remove"):
        result = Frame(frame.raw, rev).text
        data["edited_excerpt"] = result[max(0, rev.mark.start-100):rev.mark.start+len(rev.mark.after)+100]
    check, quote = await pair(api.score(with_context(CHECK_POLICY, context), data, VERIFY),
                              api.score(MASK_POLICY, gap, MASK))
    confidence = min(check["direct"], check["faithful"], check["bounded"])
    # A destructive edit needs stronger agreement. A score is a signal, not
    # a calibrated probability of user satisfaction.
    threshold = .96 if strict else .7 if rev.edit.kind == "keep" else .8
    return (confidence >= threshold
            and max(quote.values()) < .5 and check["uncertain"] < .35
            and (check["retain"] >= .8 if rev.edit.retain else check["retain"] < .5))


async def still_valid(api, raw, rev, later):
    """Later speech cannot quietly turn a previewed quotation into a command."""
    # Remove only subsequent validated commands, never the ordinary words
    # between or after them. Several edits can share one evidence snapshot.
    # Include the whole intervening sentence. The original evidence can end
    # halfway through a word or a phrase such as "end quote".
    start = rev.consumed
    parts = []
    for other in later:
        if other.edit.kind == "repair" or other.consumed <= start:
            continue
        parts.append(raw[start:other.start])
        start = other.consumed
    continuation = " ".join([*parts, raw[start:]]).strip()
    if not continuation:
        return True
    change = dict(selected=rev.evidence[rev.start:rev.consumed], edit=asdict(rev.edit),
                  continuation=continuation)
    check = await api.score(LATER_POLICY, change, LATER)
    return max(check.values()) < .5


async def speculative_word(api, data):
    try:
        return await api.score(WORD_POLICY, data, WORD)
    except Unavailable:
        # A failed spelling lookup must not cancel a valid reply.
        return None


async def consider(api, frame, context, repairs, report, *, visible=True, published=None):
    """A new snapshot re-scores all unconsumed speech, including doubtful requests."""
    named = bool(ADDRESS.search(frame.fresh))
    if published is None:
        published = frame.previous.shown if frame.mark and visible else ""
    followup = frame.raw[len(published):] if published and frame.raw.startswith(published) else ""
    if len(followup) > 480:
        followup = ""  # Distant prose no longer answers an old mark implicitly.
    if not (named or followup.strip() or repairs) or not any(c.isalnum() for c in frame.fresh):
        return None
    data = passage(frame, context)
    reaction_ready = False
    route_policy = with_context(SETTING, context)
    scores = None
    spelling = None
    if followup.strip():
        async with asyncio.TaskGroup() as group:
            route = group.create_task(api.score(route_policy, data, ROUTE))
            reply_check = group.create_task(api.score(REACTION_POLICY, reaction(frame, followup), REACTION))
            if repairs and not named:
                spelling = group.create_task(speculative_word(api, data))
            scores, reply = await route, await reply_check
            reaction_ready = max(reply.values()) >= .85 and min(reply.values()) < .2
            if spelling and (scores["address"] >= .35 or (reaction_ready and scores["quotation"] < .4)):
                spelling.cancel()
        if reaction_ready:
            data["reaction"] = max(reply, key=reply.get)
        if scores["address"] >= .9 and scores["remove"] >= .9:
            resolution = await api.score(SETTING, highlighted_word(frame, followup), DELETION)
            if resolution["remove"] >= .95 and resolution["dismiss"] < .15:
                reaction_ready = True
                data["reaction"] = "remove"
    elif named:
        scores = await api.score(route_policy, data, ROUTE)
    removal = False
    if scores and (scores["address"] >= .55 or reaction_ready) and scores["quotation"] < .4:
        address, complete = scores["address"], scores["complete"]
        if complete < .65 and not reaction_ready:
            report(Reading("Listening", address, complete))
            return None
        mode = "command"
        removal = scores["remove"] >= .9
        reading = Reading("Checking request", address, complete)
    elif repairs and not named and (not scores or scores["address"] < .35):
        # A question about quoting a command has no useful answer in plain
        # dictation. Ask about intentional wording before proposing a repair.
        word = spelling.result() if spelling else await api.score(WORD_POLICY, data, WORD)
        if word is None:
            raise Unavailable
        if word["repair"] < .6 or max(word["verbatim"], word["deliberate"]) >= .35:
            report(Reading(""))
            return None
        mode = "repair"
        reading = Reading("Checking word", word["repair"])
    else:
        if scores and (named or scores["address"] >= .25):
            report(Reading("Kept as spoken", scores["address"], scores["complete"]))
        else:
            report(Reading(""))
        return None
    report(reading)
    try:
        policy = with_context(WRITE, context) if mode == "command" else WRITE
        if mode == "command" and frame.mark and frame.previous.edit.kind == "repair":
            data["automatic"] = True
            policy += "\n" + AUTOMATIC
        edit = Edit.parse(await api.write(policy, dict(**data, mode=mode)))
        if (edit.kind == "repair") != (mode == "repair"):
            raise Refused
        if edit.drops_words() and not removal:
            raise Refused
        if mode == "command" and not (ADDRESS.search(edit.instruction)
                                      or edit.instruction and edit.instruction in followup):
            raise Refused
        revision = frame.propose(edit)
        if not await verify(api, frame, revision, context, resolved=data.get("reaction") == "remove",
                            removal=removal):
            raise Refused
    except Refused:
        report(Reading("Kept as spoken", reading.score, reading.complete))
        return None
    report(Reading("Word" if mode == "repair" else "Request", reading.score, reading.complete))
    return revision
