"""A pretend provider, so a node can be run without the network, a key or a bill.

    from gruve.post.stand_in import StandIn

    with StandIn(answer=lambda request: request.text.upper()) as provider:
        result = await process(Transcript("hello"))
    print(provider.requests[0].url, provider.requests[0].turns)

Inside the block every endpoint in `gruve.post.endpoints`, and any you made yourself, answers
from here. The stand-in reads each protocol's JSON and replies in the same protocol, so the
endpoint's own code runs as it would against the provider.
"""
from __future__ import annotations

import asyncio
from dataclasses import dataclass
import json
from unittest import mock

from . import endpoints


@dataclass
class Request:
    """One request the stand-in received.

    url, headers, body: what the endpoint posted, as posted.
    protocol: "messages", "responses", "chat" or "decisions".
    model:    the model the body names.
    system:   the system prompt, wherever the protocol put it.
    turns:    the turns as (role, text) pairs, the same for every protocol.
    text:     the last user turn, or the judged text for a decision.
    questions: for a decision, {name: question}.
    """
    url: str
    headers: dict
    body: dict
    protocol: str
    model: str
    system: str | None
    turns: list
    text: str
    questions: dict


def _plain(content):
    if isinstance(content, str):
        return content
    return "".join(part.get("text", "") for part in content)


def _read(url, headers, body):
    system, turns, questions, text = None, [], {}, ""
    address = url.rstrip("/")
    if "questions" in body:
        protocol, text = "decisions", body.get("input", body.get("state", ""))
        asked = body["questions"]
        questions = ({q["name"]: q["instructions"] for q in asked} if isinstance(asked, list)
                     else {name: q["instructions"] for name, q in asked.items()})
    elif address.endswith("/responses"):
        protocol, system = "responses", body.get("instructions")
        turns = [(item["role"], _plain(item["content"])) for item in body.get("input", ())]
    elif address.endswith("/messages"):
        protocol, system = "messages", body.get("system")
        turns = [(item["role"], _plain(item["content"])) for item in body.get("messages", ())]
    else:
        protocol = "chat"
        turns = [(item["role"], _plain(item["content"])) for item in body.get("messages", ())]
        if turns and turns[0][0] == "system":
            system, turns = turns[0][1], turns[1:]
    if protocol != "decisions":
        text = next((said for role, said in reversed(turns) if role == "user"), "")
    return Request(url, dict(headers), body, protocol, body.get("model", ""), system, turns, text, questions)


class StandIn:
    """Answers every endpoint while the `with` block runs.

    answer: the text to reply with, or a function of the Request that returns it. A function may
            also return (status, message) to refuse, for example (400, "No such model").
    score:  for decisions, a probability, or a function of (Request, name, question).
    delay:  seconds before answering, or a function of the Request. For a race.
    usage:  token counts to report: input, output, cached.
    """

    def __init__(self, answer="ok", *, score=0.5, delay=0.0, usage=(10, 5, 0)):
        self.answer, self.score, self.delay, self.usage = answer, score, delay, usage
        self.requests: list[Request] = []
        self._patches = []

    def __enter__(self):
        signed = lambda _self, *, fresh=False: {"authorization": "Bearer stand-in"}  # noqa: E731
        self._patches = [mock.patch.object(endpoints, "_exchange", self._exchange),
                         mock.patch.object(endpoints.Key, "headers", signed),
                         mock.patch.object(endpoints.TokenCommand, "headers", signed)]
        for patch in self._patches:
            patch.start()
        return self

    def __exit__(self, *_):
        for patch in reversed(self._patches):
            patch.stop()

    async def _exchange(self, url, headers, body):
        request = _read(url, headers, json.loads(json.dumps(body)))
        self.requests.append(request)
        wait = self.delay(request) if callable(self.delay) else self.delay
        if wait:
            await asyncio.sleep(wait)
        if request.protocol == "decisions":
            return 200, "application/json", json.dumps(self._decide(request)).encode()
        said = self.answer(request) if callable(self.answer) else self.answer
        if isinstance(said, tuple):
            status, message = said
            return status, "application/json", json.dumps({"error": {"message": message}}).encode()
        given, made, cached = self.usage
        ident = f"stand-in-{len(self.requests)}"
        if request.protocol == "messages":
            reply = {"id": ident, "model": request.model, "stop_reason": "end_turn",
                     "content": [{"type": "text", "text": said}],
                     "usage": {"input_tokens": given - cached, "cache_read_input_tokens": cached, "output_tokens": made}}
        elif request.protocol == "chat":
            reply = {"id": ident, "model": request.model,
                     "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": said}}],
                     "usage": {"prompt_tokens": given, "completion_tokens": made,
                               "prompt_tokens_details": {"cached_tokens": cached}}}
        else:
            reply = {"id": ident, "model": request.model, "status": "completed",
                     "output": [{"type": "message", "role": "assistant", "status": "completed",
                                 "content": [{"type": "output_text", "text": said}]}],
                     "usage": {"input_tokens": given, "output_tokens": made,
                               "input_tokens_details": {"cached_tokens": cached}}}
            if body.get("stream"):
                events = [{"type": "response.output_text.delta", "delta": said},
                          {"type": "response.completed", "response": reply}]
                raw = "".join(f"data: {json.dumps(event)}\n\n" for event in events)
                return 200, "text/event-stream", raw.encode()
        return 200, "application/json", json.dumps(reply).encode()

    def _decide(self, request):
        def p(name, question):
            return float(self.score(request, name, question) if callable(self.score) else self.score)
        asked = request.body["questions"]
        if isinstance(asked, list):
            return {"model": request.model, "answers": [
                {"type": "predicate", "name": name, "probability": p(name, question)}
                for name, question in request.questions.items()]}
        return {"model": request.model, "answers": {
            name: {"type": "noul", "noul": p(name, question)} for name, question in request.questions.items()}}
