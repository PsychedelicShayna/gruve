# Write a GRUVE post-processor

A post-processor is a folder. Its graph is always `main.graph.py`. Every other `.py` file is a node. A run starts in that folder, so `Path("memory.json")` is a file in it. [README.md](README.md) has the long form of this page with eight worked examples.

## A node

```python
def process(said: str) -> str:
    return said.strip()
```

- The function is called `process`. Use `async def` when it waits for a model.
- The parameter is what arrives on the wire. From the source that is the dictated words.
- Return any type and write it after `->`. The return type is required. Studio draws it on the node as its output, and the next node receives exactly that value.
  - `-> str`: one output with text. `-> bool`, `-> float`, `-> dict` or a class of your own: one output with that value.
  - `-> str | None` when it may send nothing. `-> None`: no output, and the branch ends there.
  - `-> Route`, where `Route` is a `@dataclass` in the same file with fields such as `roleplay: str | None = None`: one output for each field. A wire names it: `route["roleplay"]`. A field that is `None` sends nothing.
  - `-> Iterator[str]` with `yield`: one output that sends several times.
  - Two parameters, `def process(title: str, body: str) -> str`, are two inputs, one wire each, in that order.
- Each wire is compared with the parameter at its end before anything runs. A node that returns `float` cannot feed `said: str`. `paste` takes text.
- Write `said: Transcript` (from `gruve.post`) for the words with their extras: `said.text`, `said.data`, `said.inputs`. A Transcript never changes: `said.with_text(...)`, `said.with_data(key=...)` and `said.map(str.upper)` return a new one. A Transcript arrives in a `str` parameter as its words, and text arrives in a `Transcript` parameter as a new Transcript.
- Return `None` to send nothing down a wire. Empty text is not `None`.
- A node may return what it received. It can read the words, write a file and let the words flow on.
- `prompt("clean.md")` reads a text file beside the node.
- A `print` shows nothing in a run. Write to a file in the folder to look at something.

## The graph

```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
a = node("first.py", said)
b = node("second.py", said)
delivered = paste(a, b, when="race")
log = node("log.py", delivered)
process = graph()

if __name__ == "__main__":
    run(process)
```

Keep this exact import and main guard, one binding on each line and literal paths. `node("x.py", said)` may also be written `node("x.py")(said)`. Another graph is a node through its file: `node("line/main.graph.py", said)`.

A node runs when a value arrives. `when=` says what several wires mean: `"each"` (the default), `"serial"`, `"first"` (the first arrival), `"race"` (the first text that is not blank) and `"all"` (wait for every wire). `paste(x)` asks for one paste and passes the value on. There is at most one paste in a run. `graph()` runs every branch.

## A request to a model

Nothing is sent that you did not write. You build the conversation, choose the endpoint and append the reply.

```python
from gruve.post import Conversation, Effort, endpoints, prompt


async def process(said: str) -> str:
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said)
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW)
    return reply.text
```

- Text endpoints: `endpoints.ANTHROPIC_MESSAGES`, `OPENAI_RESPONSES`, `OPENAI_COMPLETIONS`, `CODEX_RESPONSES`, `OPENROUTER_COMPLETIONS`, `OPENROUTER_RESPONSES`, `XAI_COMPLETIONS`, `NEOPROXY`. `print(endpoints.CODEX_RESPONSES)` says where it goes and who pays.
- `send(chat, model=, ...)`. Only `model` is required. Every endpoint takes `cache=`, `timeout=`, `headers=` and `body=`. Each adds its own: `effort=` everywhere, `thinking=` and `speed=` on `ANTHROPIC_MESSAGES` only, `tier=` on the OpenAI, Codex and Anthropic endpoints, `max_tokens=` everywhere, `store=` and `previous=` on `OPENAI_RESPONSES` only. Values are `Effort.LOW`, `Thinking.ADAPTIVE`, `Tier.PRIORITY`, `Speed.FAST`. A setting the endpoint or model does not take raises `endpoints.Unsupported` before anything is sent, and the message says what to change.
- Model names are the provider's: `"gpt-6-luna"`, `"claude-haiku-5-5"`, on OpenRouter `"openai/gpt-6-luna"`.
- `reply.text`, `reply.turn`, `reply.usage`, `reply.seconds`, `reply.raw`, `reply.request`. Return `reply.text`, not `reply`.
- `send` does not change the conversation. To remember: `chat.append_assistant(reply.text)`.
- Memory between dictations is a file: `chat = Conversation.load("memory.json", system=...)`, append, send, append the reply, `chat.save("memory.json")`. Each dictation is a new process, so a variable does not survive. When a deferred job changes the same file, both writers wrap load to save in `async with lock("memory.json"):`.
- See or change a request before it goes: `request = endpoint.request(chat, model=...)`, `print(request)`, change `request.body` or `request.headers`, then `reply = await request.send()` or `raw = await request.send_raw()`.
- Never put a key in a file. Keys are saved with `gruve keys set openai`.

## Several at once

```python
first = await race(endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna"),
                   endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5"), timeout=5)
```

`race` returns the first answer and cancels the rest. A failed attempt loses. Add `asyncio.sleep(0.5, result=None)` style fallbacks yourself. `defer(coroutine)` in an async node starts work that may finish after the paste, within the 90 seconds a run may take.

## Judges

A judge answers a question with a probability from 0 to 1. It needs a decision endpoint, `endpoints.OPENAI_DECISIONS` or `endpoints.OPENROUTER_DECISIONS`, never a text endpoint. The words come last. Your code decides what the number means.

```python
from gruve.post import endpoints, judges

p = await judges.ask(endpoints.OPENAI_DECISIONS, "Is this a question?", said, model="gpt-6-luna")
scores = await judges.ask_all(endpoints.OPENAI_DECISIONS, {"question": "Is this a question?"}, said, model="gpt-6-luna")
pick = await judges.pick_one(endpoints.OPENROUTER_DECISIONS, {"notes": "A note to self", "chat": "A message to somebody"},
                             said, model="typesafe/jev-1.16")
```

`pick.name`, `pick.score`, `pick.scores`. `pick_several(..., threshold=0.5)` and `rank(..., rubric="...")` return lists of picks, best first.
