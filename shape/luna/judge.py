"""Route speech with scores and check each proposed edit against independent evidence."""
import asyncio
from dataclasses import asdict, dataclass
import re

from .draft import Edit, Frame, Refused, Revision
from .policy import (CHECK_POLICY, CUT, CUT_POLICY, DELETION, LATER, LATER_POLICY, MASK, MASK_POLICY, REACTION,
                     REACTION_POLICY, REPAIR, REPLY, ROUTE, SETTING, SPELLING, VERIFY, WRITE)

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


async def verify(api, frame: Frame, rev: Revision, context, *, resolved=False):
    if rev.edit.kind == "repair":
        return await prefer(api, frame, rev, context)
    proposal = asdict(rev.edit)
    data = dict(before=frame.render(frame.raw[frame.consumed:rev.start]),
                aside=proposal.pop("instruction"), after=frame.raw[rev.consumed:],
                mark=asdict(frame.mark) if frame.mark else None, context=context, proposal=proposal)
    gap = dict(before=data["before"], after=frame.raw[rev.consumed:])
    if (resolved and rev.edit.kind == "remove" and frame.mark and rev.edit.find == frame.mark.after
            and len(rev.edit.find.split()) == 1 and not rev.edit.retain):
        request = dict(highlighted=frame.mark.after, reaction=data["aside"], page=data["before"])
        check, quote = await pair(api.score(CUT_POLICY, request, CUT), api.score(MASK_POLICY, gap, MASK))
        return (check["word"] >= .9 and check["only"] >= .96
                and max(check["other"], *quote.values()) < .2)
    if rev.edit.kind in ("accept", "undo"):
        check, quote = await pair(api.score(REACTION_POLICY, reaction(frame, data["aside"]), REPLY),
                                  api.score(MASK_POLICY, gap, MASK))
        opposite = "accept" if rev.edit.kind == "undo" else "undo"
        return (not rev.edit.retain and check[rev.edit.kind] >= .8
                and max(check[opposite], check["quoted"], check["extra"], *quote.values()) < .35)
    check, quote = await pair(api.score(CHECK_POLICY, data, VERIFY), api.score(MASK_POLICY, gap, MASK))
    confidence = min(check["direct"], check["faithful"], check["bounded"])
    # A destructive edit needs stronger agreement. A score is a signal, not
    # a calibrated probability of user satisfaction.
    return (confidence >= {"remove": .96, "keep": .7}.get(rev.edit.kind, .8)
            and max(quote.values()) < .5 and check["uncertain"] < .35
            and (check["retain"] >= .8 if rev.edit.retain else check["retain"] < .5))


async def still_valid(api, raw, rev, until):
    """Later speech cannot quietly turn a previewed quotation into a command."""
    continuation = raw[len(rev.evidence):until].strip()
    if not continuation:
        return True
    change = dict(selected=rev.evidence[rev.start:rev.consumed], edit=asdict(rev.edit),
                  continuation=continuation)
    check = await api.score(LATER_POLICY, change, LATER)
    return max(check.values()) < .5


async def consider(api, frame, context, repairs, report, *, visible=True):
    """A new snapshot re-scores all unconsumed speech, including doubtful requests."""
    named = bool(ADDRESS.search(frame.fresh))
    followup = frame.raw[len(frame.previous.evidence):] if frame.mark and visible else ""
    if not frame.fresh.strip() or not (named or followup.strip() or repairs):
        return None
    data = passage(frame, context)
    reaction_ready = False
    if followup.strip():
        scores, reply = await pair(api.score(SETTING, data, ROUTE), api.score(
            REACTION_POLICY, reaction(frame, followup), REACTION))
        support = max(reply.values())
        if support >= .85 and min(reply.values()) < .2:
            reaction_ready = True
            data["reaction"] = max(reply, key=reply.get)
        if scores["address"] >= .9 and scores["remove"] >= .9:
            resolution = await api.score(SETTING, reaction(frame, followup), DELETION)
            if resolution["remove"] >= .95 and resolution["dismiss"] < .15:
                reaction_ready = True
                data["reaction"] = "remove"
    else:
        scores = await api.score(SETTING, data, ROUTE)
    address, complete = scores["address"], scores["complete"]
    if (named or followup.strip()) and (address >= .55 or reaction_ready) and scores["quotation"] < .4:
        if complete < .65 and not reaction_ready:
            report(Reading("Listening", address, complete))
            return None
        mode = "command"
        reading = Reading("Checking request", address, complete)
    elif repairs and not named and address < .35 and scores["quotation"] < .35 and scores["repair"] >= .6:
        mode = "repair"
        reading = Reading("Checking word", scores["repair"])
    else:
        report(Reading("Kept as spoken", address, complete) if named or address >= .25 else Reading(""))
        return None
    report(reading)
    try:
        edit = Edit.parse(await api.write(WRITE, dict(**data, mode=mode)))
        if (edit.kind == "repair") != (mode == "repair"):
            raise Refused
        if edit.kind == "remove" and scores["remove"] < .9:
            raise Refused
        if mode == "command" and not (ADDRESS.search(edit.instruction)
                                      or edit.instruction and edit.instruction in followup):
            raise Refused
        revision = frame.propose(edit)
        if not await verify(api, frame, revision, context, resolved=data.get("reaction") == "remove"):
            raise Refused
    except Refused:
        report(Reading("Kept as spoken", reading.score, reading.complete))
        return None
    report(Reading("Word" if mode == "repair" else "Request", reading.score, reading.complete))
    return revision
