"""Direct OpenAI transport, with one short-lived connection pool per recording."""
import asyncio
import json
import math

from ...core.signin.keys import load_key

MAX_REPLY = 1_048_576


class Unavailable(RuntimeError):
    def __init__(self):
        super().__init__("Luna did not return a usable response")


def payload(policy, data):
    return {
        "model": "gpt-6-luna",
        "input": [
            {"role": "developer", "content": [
                {"type": "input_text", "text": policy, "prompt_cache_breakpoint": {"mode": "explicit"}}
            ]},
            {"role": "user", "content": json.dumps(data, ensure_ascii=False, separators=(",", ":"))},
        ],
        "prompt_cache_options": {"mode": "explicit"},
    }


def probabilities(reply, questions):
    result = {}
    for answer in reply["answers"]:
        name, value = answer["name"], answer["probability"]
        if (name not in questions or name in result or answer["type"] != "predicate"
                or type(value) not in (int, float) or not math.isfinite(value) or not 0 <= value <= 1):
            raise Unavailable
        result[name] = float(value)
    if result.keys() != questions.keys():
        raise Unavailable
    return result


async def lines(response):
    # Bound decoded bytes even if a malformed response contains no newline.
    remaining = MAX_REPLY
    pending = bytearray()
    async for chunk in response.aiter_bytes():
        remaining -= len(chunk)
        if remaining < 0:
            raise Unavailable
        pending.extend(chunk)
        while (end := pending.find(b"\n")) >= 0:
            yield bytes(pending[:end]).rstrip(b"\r")
            del pending[:end+1]
    if pending:
        yield bytes(pending)


async def completion(response):
    pieces = []
    async for line in lines(response):
        if not line.startswith(b"data:"):
            continue
        data = line[5:].strip()
        if data == b"[DONE]":
            break
        event = json.loads(data)
        kind = event["type"]
        if kind in ("error", "response.failed", "response.incomplete", "response.refusal.delta") or event.get("error"):
            raise Unavailable
        if kind == "response.output_text.delta":
            pieces.append(event["delta"])
        if kind == "response.completed":
            if event["response"]["status"] != "completed" or event["response"].get("error"):
                raise Unavailable
            return json.loads("".join(pieces))
    raise Unavailable


class OpenAI:
    def __init__(self):
        self.client = None
        self.opening = asyncio.Lock()

    @staticmethod
    def connect():
        # The optional import and TLS setup can take longer than a frame.
        import httpx
        return httpx.AsyncClient(
            base_url="https://api.openai.com/v1/", trust_env=False, follow_redirects=False,
            timeout=5, headers={"Authorization": "Bearer " + load_key("openai")})

    async def request(self, path, body, read):
        try:
            async with asyncio.timeout(6):
                async with self.opening:
                    if self.client is None:
                        self.client = await asyncio.to_thread(self.connect)
                async with self.client.stream("POST", path, json=body) as response:
                    if response.status_code != 200:
                        raise Unavailable
                    return await read(response)
        except Exception:
            # Provider error bodies, prompts and credentials stay out of diagnostics.
            raise Unavailable from None

    async def score(self, policy, data, questions):
        body = payload(policy, data)
        body["questions"] = [dict(type="predicate", name=k, instructions=v) for k, v in questions.items()]

        async def read(response):
            raw = b"\n".join([line async for line in lines(response)])
            return probabilities(json.loads(raw), questions)

        return await self.request("decisions", body, read)

    async def write(self, policy, data):
        body = payload(policy, data)
        body.update(stream=True, store=False, service_tier="fast", reasoning={"effort": "low"},
                    max_output_tokens=1800)
        return await self.request("responses", body, completion)

    async def close(self):
        if self.client is not None:
            await self.client.aclose()
            self.client = None
