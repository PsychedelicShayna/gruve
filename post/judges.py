"""Judges: ask a decision model a question about a text and get numbers back.

    from gruve.post import endpoints, judges

    p = await judges.ask(endpoints.OPENAI_DECISIONS, "Is this roleplay?", said.text, model="gpt-6-luna")
    if p > 0.7: ...

Each kind of question is its own function with its own kind of answer. A judge never decides
for you: it returns probabilities and your code acts on them. The order is always the same:
a decision endpoint (`endpoints.OPENAI_DECISIONS` or `endpoints.OPENROUTER_DECISIONS`), then the
question or the choices, then the text. The text comes last so that a judge with its question
already given is a step that takes the text: `functools.partial(judges.ask, endpoint, question, model=...)`.
How the request is shaped for each endpoint is the endpoint's business.

Every function also takes headers= and body= for the provider's own extras.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field

from .endpoints import DecisionEndpoint, Unsupported


@dataclass(frozen=True)
class Pick:
    """One chosen option.

    name:   the option's name, as you wrote it in the dictionary.
    score:  the probability that this option fits, between 0 and 1.
    scores: the score of every option that was offered, by name.
    """
    name: str
    score: float
    scores: dict = field(repr=False, default_factory=dict)


def _endpoint(endpoint):
    if not isinstance(endpoint, DecisionEndpoint):
        raise TypeError("A judge needs a decision endpoint: endpoints.OPENAI_DECISIONS or "
                        "endpoints.OPENROUTER_DECISIONS. A text endpoint cannot score.")
    return endpoint


def _options(options, what="options"):
    if not isinstance(options, dict) or not options:
        raise Unsupported(f'Pass {what} as a dictionary of name to description, such as '
                          '{"notes": "A note to self", "chat": "A message to somebody"}.')
    return options


async def ask(endpoint: DecisionEndpoint, question: str, text: str, *, model: str,
              headers: dict | None = None, body: dict | None = None) -> float:
    """One yes-or-no question. Returns the probability of yes, from 0 to 1."""
    result = await _endpoint(endpoint).scores({"answer": question}, text, model=model, headers=headers, body=body)
    return result["answer"]


async def ask_all(endpoint: DecisionEndpoint, questions: dict[str, str], text: str, *, model: str,
                  headers: dict | None = None, body: dict | None = None) -> dict[str, float]:
    """Several named yes-or-no questions in one request. Returns {name: probability of yes}."""
    return await _endpoint(endpoint).scores(_options(questions, "questions"), text, model=model,
                                           headers=headers, body=body)


async def rank(endpoint: DecisionEndpoint, candidates: dict[str, str], text: str, *,
               rubric: str | Callable[[str], str], model: str,
               headers: dict | None = None, body: dict | None = None) -> list[Pick]:
    """Score every candidate against one rubric. Returns a Pick for each, best first.

    candidates: {name: description}.
    rubric:     the question asked of each candidate, such as "Does the text continue this topic?".
                The candidate's description is added below it. Pass a function of the description
                to write each question yourself.
    """
    candidates = _options(candidates, "candidates")
    names = list(candidates)
    # Short keys keep a candidate's name, which may be any text, out of the request's field names.
    questions = {f"c{index}": rubric(candidates[name]) if callable(rubric) else f"{rubric}\nCandidate: {candidates[name]}"
                 for index, name in enumerate(names)}
    result = await _endpoint(endpoint).scores(questions, text, model=model, headers=headers, body=body)
    scores = {name: result[f"c{index}"] for index, name in enumerate(names)}
    return [Pick(name, score, scores) for name, score in sorted(scores.items(), key=lambda item: -item[1])]


def _fits(description):
    return f"Does the text fit this description?\nDescription: {description}"


async def pick_one(endpoint: DecisionEndpoint, options: dict[str, str], text: str, *, model: str,
                   headers: dict | None = None, body: dict | None = None) -> Pick:
    """Choose the option that fits the text best. Returns one Pick.

    options: {name: description}. Each is scored by itself and the highest wins. Look at
    `pick.score` before you trust it: when nothing fits, the best score is still low.
    """
    return (await rank(endpoint, _options(options), text, rubric=_fits, model=model, headers=headers, body=body))[0]


async def pick_several(endpoint: DecisionEndpoint, options: dict[str, str], text: str, *, threshold: float = 0.5,
                       model: str, headers: dict | None = None, body: dict | None = None) -> list[Pick]:
    """Choose every option whose score reaches the threshold. Returns a list of Pick, best first.

    The list is empty when nothing reaches it.
    """
    if type(threshold) not in (int, float) or not 0 <= threshold <= 1:
        raise Unsupported("threshold= is a number from 0 to 1.")
    ranked = await rank(endpoint, _options(options), text, rubric=_fits, model=model, headers=headers, body=body)
    return [pick for pick in ranked if pick.score >= threshold]
