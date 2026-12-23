"""Single-label judgments through the native Decisions APIs, never chat."""
from __future__ import annotations

import http.client
import json

from ..core.signin.keys import load_key

_MAX_REPLY = 1024 * 1024


def _post(provider: str, host: str, path: str, payload: dict) -> dict:
    key = load_key(provider)
    connection = http.client.HTTPSConnection(host, timeout=10)
    try:
        connection.request("POST", path, json.dumps(payload).encode(), {
            "Authorization": f"Bearer {key}", "Content-Type": "application/json",
        })
        response = connection.getresponse()
        if response.status != 200:
            raise RuntimeError(f"{provider} Decisions HTTP {response.status}")
        raw = response.read(_MAX_REPLY + 1)
    except (OSError, http.client.HTTPException, ValueError):
        raise RuntimeError(f"{provider} Decisions request failed") from None
    finally:
        connection.close()
    try:
        if len(raw) <= _MAX_REPLY:
            result = json.loads(raw)
            if isinstance(result, dict) and "error" not in result:
                return result
    except (ValueError, RecursionError):
        pass
    raise RuntimeError(f"{provider} Decisions invalid response")


def decide(provider: str, instructions: str, text: str, options: list[str]) -> str:
    """Return exactly one supplied label or fail without falling back to another model."""
    if (not isinstance(options, list) or not 2 <= len(options) <= 255
            or not all(isinstance(label, str) and label.strip() for label in options)
            or len(set(options)) != len(options)):
        raise RuntimeError("Decisions requires 2–255 distinct nonblank labels")

    question = {"type": "choice", "instructions": instructions}
    if provider == "openai":
        # NeoPi's gpt-6-luna-decisions catalog row uses this wire ID on /decisions.
        result = _post(provider, "api.openai.com", "/v1/decisions", {
            "model": "gpt-6-luna", "input": text,
            "questions": [{**question, "name": "intent",
                           "choices": [{"value": label} for label in options]}],
        })
        answers = result.get("answers")
        answer = answers[0] if isinstance(answers, list) and len(answers) == 1 else None
        if not isinstance(answer, dict) or answer.get("name") != "intent":
            raise RuntimeError("openai Decisions invalid answer")
    elif provider == "openrouter":
        result = _post(provider, "openrouter.ai", "/api/v1/decisions", {
            "model": "typesafe/jev-1.16", "state": text,
            "questions": {"intent": {**question, "criteria": dict.fromkeys(options)}},
        })
        answers = result.get("answers")
        answer = answers.get("intent") if isinstance(answers, dict) and len(answers) == 1 else None
    else:
        raise RuntimeError("Unknown Decisions provider")

    if isinstance(answer, dict) and answer.get("type") == "choice":
        choice = answer.get("choice")
        if isinstance(choice, str) and choice in options:
            return choice
    raise RuntimeError(f"{provider} Decisions refused or returned an invalid choice")
