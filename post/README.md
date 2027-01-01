# Writing a post-processor

A post-processor is a folder. GRUVE runs it on the words of each dictation.

This page is about writing one in Python. To build one by dragging nodes, without code, read [Nodes](../nodes/README.md).

- `main.graph.py` wires the nodes together. Studio draws it.
- Every other `.py` file is a node: one function called `process`.
- Text files beside them are prompts and state. A run starts in this folder, so `Path("memory.json")` is a file in it.

Everything comes from one import:

```python
from gruve.post import (Conversation, Turn, Role, Request, Reply, endpoints, judges, Transcript,
                        Effort, Thinking, Tier, Speed, prompt, race, fastest, defer, lock)
```

Nothing in the library decides for you what is sent. You build the conversation, you choose the
endpoint, you append the reply and you save the file. Each example below shows every one of those steps.

## A node

```python
def process(said: str) -> str:
    return said.strip()
```

- The parameter is what arrives on the wire. From the source that is what you dictated.
- What you return is what leaves the node. **Return any type you like, and write it after `->`.** The next node receives exactly that value.
- **The return type is required.** Studio reads it and draws it on the node as its output. Without it the node shows an error that says what to write.
- Write `async def process` when the node waits for a model.

| You write | The node has |
| --- | --- |
| `-> str` | one output that carries text |
| `-> bool`, `-> float`, `-> dict`, `-> Mine` | one output that carries that value. The next node gets the value itself |
| `-> str \| None` | one output. Return `None` to send nothing on |
| `-> None` | no output. The node reads, writes a file or calls something, and the branch ends there |
| `-> Route`, a class in the same file with fields | one output for each field, named as the field. A field that is `None` sends nothing |
| `-> Iterator[str]` | one output that sends once for every `yield` |
| `def process(title: str, body: str) -> str` | two inputs, named as the parameters. Connect one wire to each, in that order |

Before anything runs, GRUVE compares each wire with the parameter at its end. A node that returns `bool` cannot feed a node that takes `said: str`, and the error names both. A parameter without a type takes anything.

```text
loud: count sends int, but shout.py takes said: str. Change one of the two types, or put a node between them.
```

`paste` takes text. Return `None` to send nothing down a wire. Empty text is not `None`: `""` flows on.

A node may always return what it received. That is how it looks at the words, does something
else (writes a file, updates a counter) and lets the words flow on.

### The transcript with its extras

Write `said: Transcript` when you want more than the words.

```python
from gruve.post import Transcript


def process(said: Transcript) -> Transcript:
    return said.with_text((said.text or "").strip()).with_data(words=len((said.text or "").split()))
```

- `said.text` is the words. `said.data` is a dictionary of extra fields that travels with them. Studio shows it when you test.
- A `Transcript` never changes. `said.with_text("new")` and `said.with_data(words=3)` return a new one.
- `said.inputs` is what the node before received, and `said.history()` goes all the way back.
- The two kinds mix. A `Transcript` on a wire arrives in a `said: str` node as its words. Text arrives in a `said: Transcript` node as a new `Transcript`.

## Where a request goes

An endpoint is an address, the protocol spoken there and the sign-in that pays. The constant's name is the provider and the protocol. `print(endpoints.CODEX_RESPONSES)` prints all three:

```text
CODEX_RESPONSES: POST https://chatgpt.com/backend-api/codex/responses · Responses protocol · paid by the ChatGPT subscription (npi token openai-codex)
```

<!-- endpoints -->
| Constant | The request goes to | Protocol | Paid by |
| --- | --- | --- | --- |
| `endpoints.ANTHROPIC_MESSAGES` | `https://api.anthropic.com/v1/messages` | Messages | the saved anthropic key |
| `endpoints.OPENAI_RESPONSES` | `https://api.openai.com/v1/responses` | Responses | the saved openai key |
| `endpoints.OPENAI_COMPLETIONS` | `https://api.openai.com/v1/chat/completions` | Chat Completions | the saved openai key |
| `endpoints.CODEX_RESPONSES` | `https://chatgpt.com/backend-api/codex/responses` | Responses | the ChatGPT subscription (npi token openai-codex) |
| `endpoints.OPENROUTER_COMPLETIONS` | `https://openrouter.ai/api/v1/chat/completions` | Chat Completions | the saved openrouter key |
| `endpoints.OPENROUTER_RESPONSES` | `https://openrouter.ai/api/v1/responses` | Responses | the saved openrouter key |
| `endpoints.XAI_COMPLETIONS` | `https://api.x.ai/v1/chat/completions` | Chat Completions | the xAI sign-in that npi keeps |
| `endpoints.NEOPROXY` | `https://127.0.0.1:8800/v1/chat/completions` | Chat Completions | the saved neoproxy key |
| `endpoints.OPENAI_DECISIONS` | `https://api.openai.com/v1/decisions` | Decisions | the saved openai key |
| `endpoints.OPENROUTER_DECISIONS` | `https://openrouter.ai/api/v1/decisions` | Decisions | the saved openrouter key |
<!-- /endpoints -->

The first eight answer with text: use `send`. The last two answer with a probability: use them with `judges`. They are different classes, so one cannot be passed where the other is expected.

Keys are saved with `gruve keys set openai` (or `anthropic`, `openrouter`). Never write a key in a file.
`CODEX_RESPONSES` and `XAI_COMPLETIONS` have no key. They run `npi token ...` for a token, so `npi` must be signed in.

`NEOPROXY` is a server on your own computer that passes the request on to whichever provider has the model. Its model names are the ones it lists, such as `"neoproxy/claude/claude-haiku-5-5"`. Save its key with `gruve keys set neoproxy`. It is looked for at `https://127.0.0.1:8800/v1`, with the certificate in `~/.config/neoproxy/tls/root-ca.crt`; to change either, write `{"url": "...", "ca": "..."}` to `neoproxy.json` in GRUVE's settings folder. The other endpoints do not go through it.

One call sends a conversation. It is the same on every text endpoint:

```python
reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW, tier=Tier.PRIORITY, cache=True)
```

`chat` is a `Conversation`. It is sent as it is. Nothing is added to it and it is not changed.
Everything after it is a setting. Leave a setting out and it is not sent, so the provider uses its own default.

Every text endpoint takes these:

| Setting | What it is |
| --- | --- |
| `model=` | the model's name as that provider writes it. Required. `"gpt-6-luna"`, `"claude-haiku-5-5"`, on OpenRouter `"openai/gpt-6-luna"` |
| `cache=` | `True` asks the provider to reuse the unchanged start of the request |
| `timeout=` | seconds until the whole answer must be there. Left out, 60 |
| `headers=` | extra HTTP headers. They win over GRUVE's |
| `body=` | fields of the JSON in the provider's own words. They win over GRUVE's. `None` removes a field |

Each endpoint adds its own. Its `send` lists exactly these, so the editor completes them and marks one that does not belong:

| Endpoint | `effort=` | `thinking=` | `tier=` | `speed=` | and |
| --- | --- | --- | --- | --- | --- |
| `ANTHROPIC_MESSAGES` | `LOW` `MEDIUM` `HIGH` `XHIGH` `MAX` | `ADAPTIVE` `DISABLED` | `AUTO` `STANDARD_ONLY` | `STANDARD` `FAST` | `max_tokens` |
| `OPENAI_RESPONSES` | `NONE` `MINIMAL` `LOW` `MEDIUM` `HIGH` `XHIGH` | none | `AUTO` `DEFAULT` `FLEX` `PRIORITY` `SCALE` `FAST` | none | `max_tokens` `store` `previous` |
| `OPENAI_COMPLETIONS` | `NONE` `MINIMAL` `LOW` `MEDIUM` `HIGH` `XHIGH` | none | `AUTO` `DEFAULT` `FLEX` `PRIORITY` `SCALE` `FAST` | none | `max_tokens` |
| `CODEX_RESPONSES` | `NONE` `MINIMAL` `LOW` `MEDIUM` `HIGH` `XHIGH` | none | `PRIORITY` `ULTRAFAST` | none | `max_tokens` |
| `OPENROUTER_COMPLETIONS` | all seven | none | none | none | `max_tokens` |
| `OPENROUTER_RESPONSES` | all seven | none | none | none | `max_tokens` |
| `XAI_COMPLETIONS` | none | none | none | none | `max_tokens` |
| `NEOPROXY` | all seven | none | `AUTO` `DEFAULT` `FLEX` `PRIORITY` `SCALE` `FAST` `ULTRAFAST` `STANDARD_ONLY` | none | `max_tokens` |

- The values are `Effort.LOW`, `Thinking.ADAPTIVE`, `Tier.PRIORITY`, `Speed.FAST`. Import the class and type `Effort.` and the editor lists them. The table leaves the class name out to stay narrow.
- `max_tokens=` is the longest answer allowed, a whole number.
- `store=True` lets OpenAI keep the answer. `previous=reply.id` continues from it, and then the conversation holds only the new turns.
- The saved model list narrows `effort=` and `thinking=` for a model it knows. A model it does not know is never refused by GRUVE.

A setting the endpoint or the model does not take is an error **before** anything is sent. The error names the endpoint and the setting, says what works, and says how to send it anyway:

```text
CODEX_RESPONSES does not take tier=Tier.FLEX. It takes Tier.PRIORITY or Tier.ULTRAFAST. To send it anyway, use body={"service_tier": "flex"}.
CODEX_RESPONSES does not take store=. Leave it out. It takes model, effort, tier, max_tokens, cache, timeout, headers and body. To send the provider's own field anyway, use body={"store": ...}.
ANTHROPIC_MESSAGES: claude-opus-5-5 does not take thinking=Thinking.DISABLED. It takes Thinking.ADAPTIVE. That is what the saved model list says. To send it anyway, write the provider's own field in body={...}.
```

`endpoints.CODEX_RESPONSES.check(model="gpt-6-luna", tier=Tier.FLEX)` runs the same check without sending.

### See a request before it goes

`send` is two steps: `request`, then `send`. Stop after the first and look.

```python
request = endpoints.ANTHROPIC_MESSAGES.request(chat, model="claude-opus-5-5", effort=Effort.LOW)
print(request)
```

```text
POST https://api.anthropic.com/v1/messages
sign-in: the saved anthropic key
anthropic-version: 2023-06-01

{
  "model": "claude-opus-5-5",
  "max_tokens": 16000,
  "system": "Fix the spelling. Return only the text.",
  "messages": [
    {
      "role": "user",
      "content": "teh cat"
    }
  ],
  "output_config": {
    "effort": "low"
  }
}
```

| | |
| --- | --- |
| `request.url` | where it goes |
| `request.headers` | the HTTP headers, without the sign-in. The secret is added while sending and is never printed |
| `request.body` | the JSON as a dictionary. Change anything in it |
| `await request.send()` | send it and get a `Reply` |
| `await request.send_raw()` | send it and get the provider's JSON as it is |

`Request(endpoints.OPENAI_RESPONSES, {"model": ..., "input": [...]})` is a request written entirely by hand. Nothing in it is checked.

A `print` inside a node shows nothing during a dictation. GRUVE throws a node's output away, so that your words do not end up in a log. To look at a request from a node, write it to a file in the folder: `Path("last-request.txt").write_text(str(request))`.

`send` returns a `Reply`:

| | |
| --- | --- |
| `reply.text` | what the model wrote |
| `reply.turn` | the same as an assistant `Turn`, for `chat.append(reply.turn)` |
| `reply.usage` | `.input`, `.output`, `.cached`, `.cache_written`, `.thinking` token counts. `.cached` above zero means the cache worked |
| `reply.seconds` | how long the request took |
| `reply.endpoint`, `reply.model` | who answered |
| `reply.id`, `reply.raw` | the provider's id and its whole JSON answer |
| `reply.request` | the `Request` that was sent |

When a request fails, `send` raises one of these. All are `endpoints.PostError`.

| Error | Meaning |
| --- | --- |
| `Unsupported` | a setting this endpoint or model does not take. Nothing was sent |
| `NoSignIn` | no key is saved, or the sign-in command failed |
| `Refused` | the provider said no. `.status` is the HTTP code and `.reason` its own sentence |
| `Incomplete` | the answer stopped early or has no text |
| `Unreachable` | no connection, a timeout or an unreadable answer |

Catch `PostError` to try somewhere else:

```python
try:
    reply = await endpoints.CODEX_RESPONSES.send(chat, model="gpt-6-luna")
except endpoints.PostError:
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
```

## A conversation

```python
chat = Conversation(system="Fix the spelling. Return only the text.")
chat.append_user("teh cat")
```

- `chat.system` is the system prompt. Each endpoint puts it where its protocol wants it.
- `chat.turns` is an ordinary list of `Turn`. Index it, slice it, delete from it.
- `chat.append_user(text)`, `chat.append_assistant(text)` and `chat.append_system(text)` add a turn at the end. Each returns the conversation, so they chain: `Conversation(system=...).append_user(text)`. The new turn is `chat.turns[-1]`.
- `chat.append_system(...)` in the middle is sent as a system turn where the model accepts one. Claude Haiku 4.5 does not, and Anthropic then refuses the request with a sentence that says so.
- `send` never appends the reply. You do, when you want the model to remember it.

## Examples

Each example is a complete file. The tests run every one of them against a stand-in provider, so they are known to work.

### 1. A cleaner, with every turn in plain sight

The system prompt comes from a file. The words are one user turn. The reply becomes the text.

<!-- file: cleaner/clean.py -->
```python
from gruve.post import Conversation, Effort, endpoints, prompt


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said)
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW)
    return reply.text
```

`prompt("system-prompt.md")` reads the file beside this node. It is only a file read.
`Path("system-prompt.md").read_text()` does the same.
The file must exist, so create it with the node. For a short instruction, write the text instead:
`Conversation(system="Shorten this. Return only the text.")`.

The graph that runs it and pastes the result:

<!-- file: cleaner/main.graph.py -->
```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
cleaned = node("clean.py", said)
deliver = paste(cleaned)
process = graph()

if __name__ == "__main__":
    run(process)
```

### 2. Memory between dictations

Each dictation is a new Python process. A variable does not survive to the next one. A file does.
So memory is: load the turns, append the new words, send, append the reply, save.

**With `save` and `load`:**

<!-- file: memory/clean.py -->
```python
from gruve.post import Conversation, endpoints, prompt


async def process(said: str) -> str:
    chat = Conversation.load("memory.json", system=prompt("system-prompt.md"))
    chat.append_user(said)
    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", cache=True)
    chat.append_assistant(reply.text)
    chat.save("memory.json")
    return reply.text
```

- `Conversation.load` returns an empty conversation when the file does not exist yet.
- The system prompt is not in the file. You pass it each time, so you can change it.
- `cache=True` asks the provider to reuse the part of the prompt it has seen before. `reply.usage.cached` says how many tokens it reused.
- Delete `memory.json` to forget.

**The same with `to_data()` and `json`.** Use this when the turns live in a file of your own, next to other state. Here the node also forgets when the memory is long or old:

<!-- file: memory-json/clean.py -->
```python
import json
import time
from pathlib import Path

from gruve.post import Conversation, endpoints, prompt

STATE = Path("state.json")


async def process(said: str) -> str:
    state = json.loads(STATE.read_text()) if STATE.exists() else {"turns": [], "saved": 0}
    if len(state["turns"]) > 40 or time.time() - state["saved"] > 3600:
        state["turns"] = []                     # too long, or an hour old: start again
    chat = Conversation.from_data(state["turns"], system=prompt("system-prompt.md"))
    chat.append_user(said)
    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", cache=True)
    chat.append_assistant(reply.text)
    state["turns"] = chat.to_data()
    state["saved"] = time.time()
    STATE.write_text(json.dumps(state))
    return reply.text
```

`chat.to_data()` is a list of `{"role": "user", "content": "..."}` dictionaries. `chat.save(path)` is `json.dumps(chat.to_data())` written to a file, and nothing more.

**Kept in memory.** Inside one dictation a conversation is an ordinary object. Send it twice and the second request has the first answer:

<!-- file: memory-in-run/clean.py -->
```python
from gruve.post import Conversation, endpoints, prompt


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said)
    draft = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
    chat.append(draft.turn)
    chat.append_user("Read your answer again. Fix anything you changed that I did not say. Return only the text.")
    final = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
    return final.text
```

Nothing is written, so the next dictation starts empty.

### 3. A system prompt that depends on a condition

The system prompt is an argument. Choose it with ordinary Python.

<!-- file: by-condition/clean.py -->
```python
from gruve.post import Conversation, endpoints, prompt


async def process(said: str) -> str:
    words = said
    if words.lower().startswith("terminal"):
        system = prompt("terminal.md")
        words = words[len("terminal"):].strip()
    else:
        system = prompt("prose.md")
    chat = Conversation(system=system)
    chat.append_user(words)
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
    return reply.text
```

### 4. The same turn to three endpoints. The fastest one pastes

`race` takes calls that have not been awaited yet. It returns the first one that answers and cancels the others.

<!-- file: fastest/clean.py -->
```python
from gruve.post import Conversation, Effort, Transcript, endpoints, prompt, race


async def process(said: Transcript) -> Transcript:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said.text or "")
    first = await race(
        endpoints.CODEX_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW),
        endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW),
        endpoints.OPENROUTER_COMPLETIONS.send(chat, model="openai/gpt-6-luna", effort=Effort.LOW),
        timeout=5,
    )
    return said.with_text(first.text).with_data(winner=first.endpoint.name, seconds=first.seconds)
```

- `race` is plain `asyncio`: three requests start, the first answer wins.
- An endpoint that fails loses. The race fails only when all of them fail or five seconds pass.
- A request that was already sent may still be billed.
- OpenRouter writes the model's name with the company in front.

**When nobody answers.** `race` raises `TimeoutError` when the time is up and an `ExceptionGroup` when every attempt failed. Catch them to paste the words as they were said:

<!-- file: fastest-or-original/clean.py -->
```python
from gruve.post import Conversation, endpoints, prompt, race


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said)
    try:
        first = await race(
            endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna"),
            endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5"),
            timeout=1,
        )
    except (TimeoutError, ExceptionGroup):
        return said                               # nobody in time, or everybody failed: keep the words
    return first.text
```

**The same race as one step.** `fastest` takes senders and returns a function of the conversation. A sender is `send` with its settings already given:

<!-- file: fastest-step/clean.py -->
```python
from functools import partial

from gruve.post import Conversation, Effort, Transcript, endpoints, fastest, prompt

codex = partial(endpoints.CODEX_RESPONSES.send, model="gpt-6-luna", effort=Effort.LOW)
openai = partial(endpoints.OPENAI_RESPONSES.send, model="gpt-6-luna", effort=Effort.LOW)
openrouter = partial(endpoints.OPENROUTER_COMPLETIONS.send, model="openai/gpt-6-luna", effort=Effort.LOW)


async def process(said: Transcript) -> Transcript:
    chat = Conversation(system=prompt("system-prompt.md")).append_user(said.text or "")
    first = await fastest(codex, openai, openrouter, timeout=5)(chat)
    return said.with_text(first.text).with_data(winner=first.endpoint.name)
```

`fastest(a, b)(chat)` is `race(a(chat), b(chat))`. Nothing else happens in it.

**The same race as wires.** Make three nodes, each like example 1 with another endpoint, and let the graph race them:

<!-- file: fastest-wired/main.graph.py -->
```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
codex = node("codex.py", said)
openai = node("openai.py", said)
openrouter = node("openrouter.py", said)
deliver = paste(codex, openai, openrouter, when="race")
process = graph()

if __name__ == "__main__":
    run(process)
```

### 5. A judge decides. The node picks the endpoint

A judge is a model that answers a question with a probability from 0 to 1. It does not write text.
It needs a decision endpoint and a decision model. The words to judge come last.

<!-- file: judge-route/clean.py -->
```python
from gruve.post import Conversation, Transcript, endpoints, judges, prompt


async def process(said: Transcript) -> Transcript:
    words = said.text or ""
    roleplay = await judges.ask(endpoints.OPENROUTER_DECISIONS, "Is the speaker playing a character in a story?",
                                words, model="typesafe/jev-1.16")
    if roleplay > 0.5:
        endpoint, model, system = endpoints.OPENROUTER_COMPLETIONS, "anthropic/claude-opus-5.6", prompt("roleplay.md")
    else:
        endpoint, model, system = endpoints.OPENAI_RESPONSES, "gpt-6-luna", prompt("system-prompt.md")
    chat = Conversation(system=system)
    chat.append_user(words)
    reply = await endpoint.send(chat, model=model)
    return said.with_text(reply.text).with_data(roleplay=roleplay)
```

You decide what the number means. `0.5` here is your threshold, not the library's.

**The same decision as two wires.** The judge is its own node. It returns a class with two fields, and Studio draws one output for each.

<!-- file: judge-wired/route.py -->
```python
from dataclasses import dataclass

from gruve.post import endpoints, judges


@dataclass
class Route:
    roleplay: str | None = None
    other: str | None = None


async def process(said: str) -> Route:
    score = await judges.ask(endpoints.OPENROUTER_DECISIONS, "Is the speaker playing a character in a story?",
                             said, model="typesafe/jev-1.16")
    if score > 0.5:
        return Route(roleplay=said)
    return Route(other=said)
```

<!-- file: judge-wired/main.graph.py -->
```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
route = node("route.py", said)
story = node("story.py", route["roleplay"])
plain = node("plain.py", route["other"])
deliver = paste(story, plain, when="first")
process = graph()

if __name__ == "__main__":
    run(process)
```

A field left as `None` sends nothing down that wire, so only one of `story.py` and `plain.py` runs. A wire without a name, `node("log.py", route)`, carries the whole `Route`.

A node can also return the number itself and let the next node decide:

```python
async def process(said: str) -> float:
    return await judges.ask(endpoints.OPENROUTER_DECISIONS, "Is the speaker playing a character in a story?",
                            said, model="typesafe/jev-1.16")
```

The node after it is `def process(roleplay: float, said: str) -> str:`, with one wire from the judge and one from the source.

In a graph file `node("story.py", route["roleplay"])` can also be written `node("story.py")(route["roleplay"])`. Both are the same wire.

More judges. The order is always the same: the endpoint, the question or the choices, then the words.

```python
scores = await judges.ask_all(endpoints.OPENAI_DECISIONS, {"question": "Is this a question?", "command": "Is this an order?"},
                              words, model="gpt-6-luna")
pick = await judges.pick_one(endpoints.OPENAI_DECISIONS, {"cooking": "Something about cooking", "code": "Something about programming"},
                             words, model="gpt-6-luna")
pick.name, pick.score, pick.scores       # "code", 0.93, {"cooking": 0.02, "code": 0.93}
```

`pick_several(..., threshold=0.5)` returns every choice at or above the threshold. `rank(..., rubric="Does this continue the topic?")` returns all of them, most likely first.

### 6. The raw request

Build the request, change anything in it, then send it.

<!-- file: raw/clean.py -->
```python
from pathlib import Path

from gruve.post import Conversation, Transcript, endpoints, prompt


async def process(said: Transcript) -> Transcript:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said.text or "")
    request = endpoints.ANTHROPIC_MESSAGES.request(chat, model="claude-opus-5-5")
    request.body["speed"] = "fast"                                   # a field in Anthropic's own words
    request.headers["anthropic-beta"] = "fast-mode-2026-02-01"
    Path("last-request.txt").write_text(str(request))                # what goes out, without the key
    raw = await request.send_raw()                                   # Anthropic's JSON, untouched
    text = "".join(block["text"] for block in raw["content"] if block["type"] == "text")
    return said.with_text(text).with_data(speed=raw["usage"].get("speed"))
```

- `request` builds the JSON and sends nothing.
- `send_raw` sends exactly what is in the request, with the endpoint's sign-in. It returns the provider's own answer.
- `await request.send()` instead gives a `Reply`, with `reply.raw` and `reply.request` on it.

The same request in one line, with a setting or with the provider's own words:

```python
reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5", speed=Speed.FAST)
reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5", body={"speed": "fast"},
                                                headers={"anthropic-beta": "fast-mode-2026-02-01"})
```

### 7. Choose the endpoint from a request of your own

A node is Python. Call anything. Here the node asks how much of the ChatGPT subscription is used,
and goes to the paid API when it is above 95%.

<!-- file: by-usage/clean.py -->
```python
import asyncio
import json
import urllib.request

from gruve.post import Conversation, Transcript, endpoints, prompt


def codex_used() -> float:
    """Percent of the subscription's limit used in the current window. Your own HTTP request."""
    request = urllib.request.Request("https://chatgpt.com/backend-api/wham/usage",
                                     headers=endpoints.CODEX_RESPONSES.signin.headers())
    with urllib.request.urlopen(request, timeout=3) as answer:
        return json.load(answer)["rate_limit"]["primary_window"]["used_percent"]


async def process(said: Transcript) -> Transcript:
    try:
        used = await asyncio.to_thread(codex_used)
    except OSError:
        used = 100                                # no answer: do not count on the subscription
    endpoint = endpoints.OPENAI_RESPONSES if used > 95 else endpoints.CODEX_RESPONSES
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said.text or "")
    reply = await endpoint.send(chat, model="gpt-6-luna")
    return said.with_text(reply.text).with_data(endpoint=endpoint.name, used=used)
```

`endpoints.CODEX_RESPONSES.signin.headers()` gives the sign-in headers for a request of your own to the same service.

### 8. A slower reviewer that teaches the fast model

The fast cleaner is example 2: it keeps `memory.json`. A second node hangs on the same source.
Every tenth dictation it shows the memory to a stronger model and writes the advice into
`memory.json` as two turns that never happened. The fast model reads them next time.

Now two things change `memory.json`: the cleaner, and a review that can still be running when the
next dictation starts. Both hold `lock("memory.json")` from loading the file until it is saved.
Whoever comes second waits, so no turn is lost.

<!-- file: reviewer/clean.py -->
```python
from gruve.post import Conversation, endpoints, lock, prompt


async def process(said: str) -> str:
    async with lock("memory.json"):
        chat = Conversation.load("memory.json", system=prompt("system-prompt.md"))
        chat.append_user(said)
        reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", cache=True)
        chat.append_assistant(reply.text)
        chat.save("memory.json")
    return reply.text
```

<!-- file: reviewer/main.graph.py -->
```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
cleaned = node("clean.py", said)
deliver = paste(cleaned)
reviewed = node("review.py", said)
process = graph()

if __name__ == "__main__":
    run(process)
```

<!-- file: reviewer/review.py -->
```python
from pathlib import Path

from gruve.post import Conversation, Effort, defer, endpoints, lock, prompt

COUNT = Path("count.txt")


async def review() -> None:
    memory = Conversation.load("memory.json")
    if not memory.turns:
        return
    shown = "\n\n".join(f"{turn.role.value}: {turn.content}" for turn in memory.turns[-20:])
    chat = Conversation(system=prompt("reviewer.md"))
    chat.append_user(shown)
    advice = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-6", effort=Effort.HIGH)
    async with lock("memory.json"):                    # wait for a cleaner that is in the middle of its turn
        memory = Conversation.load("memory.json")      # read it again: the cleaner may have saved meanwhile
        memory.append_user("A reviewer read your last corrections. This is its advice:\n" + advice.text)
        memory.append_assistant("Understood. I will follow that advice from now on.")
        memory.save("memory.json")


async def process(said: str) -> None:
    count = int(COUNT.read_text()) + 1 if COUNT.exists() else 1
    COUNT.write_text(str(count))
    if count % 10 == 0:
        defer(review())
```

- `-> None` makes this a node without an output. It never touches the paste.
- `defer(...)` starts the review and lets the paste go out at once. The review finishes afterwards, within the 90 seconds a run may take.
- `lock` only holds back code that asks for the same lock. The review does not hold it while the slow model thinks, so the cleaner never waits for that.
- Without the lock, two writers close together both save, and the later save wins.

## An endpoint of your own

Call the class of the protocol your server speaks, with a name and the address.

```python
from gruve.post import Anonymous, CompletionsEndpoint, Key, ResponsesEndpoint, TokenCommand

LOCAL = CompletionsEndpoint("LOCAL", "http://localhost:8080/v1/chat/completions")
GROQ = CompletionsEndpoint("GROQ_COMPLETIONS", "https://api.groq.com/openai/v1/chat/completions", TokenCommand(("pass", "show", "groq")))
```

- `MessagesEndpoint`, `ResponsesEndpoint` and `CompletionsEndpoint` are the three protocols. `print(LOCAL)` shows what you built.
- The third argument is the sign-in. Left out, none is sent.
- `Key("openai")` is a key saved with `gruve keys set openai`.
- `TokenCommand((...))` runs a command that prints a token.
- An endpoint of your own takes every setting its protocol has. Your server decides which ones it accepts.

## Testing a node without a provider

`StandIn` answers in place of every provider and records what was sent. No request leaves the machine.

```python
from gruve.post.stand_in import StandIn

with StandIn("Clean text.") as provider:
    result = await process("teh text")
request = provider.requests[0]
request.url, request.model, request.system, request.turns     # where it went and what was in it
```

`StandIn(score=0.9)` sets what a judge answers. `StandIn(lambda request: ...)` answers by request.

## Running a node in a terminal

Put these two lines at the end of a node or a graph, with `run` in its import:

```python
if __name__ == "__main__":
    run(process)
```

Then `echo "teh words" | python clean.py` prints the result. Nothing is pasted, and requests to models are real.
A failure is one line and exit status 1. The four cleaners that come with GRUVE are written this way.

## In Studio

Open **Studio** in the GRUVE menu. **+ Post-processor** creates a folder with a graph and one node.

- Select a node to edit its file. The prompt opens as a tab beside it.
- A node's outputs are drawn from its return type. A node with a signature Studio cannot read shows the reason in red.
- Under the code, a button names the request in the file: the endpoint, the model and the effort. It opens a form with the endpoint (and where it goes), the model and the settings that endpoint takes. **Update draft** rewrites only that call.
- Type a phrase in the test bar and press Ctrl+Enter. A test runs your Python and really calls the providers. It does not paste.
- Ctrl+S saves. **Use for dictation** selects the saved post-processor.

The [authoring guide](AUTHORING.md) is the short form of this page. Studio's chat sends it to the model that drafts a post-processor for you.

Run only code you trust. A node runs with your permissions.
