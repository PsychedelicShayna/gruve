# Write a GRUVE post-processor

Studio opens ordinary files. **+ Post-processor** creates a folder. The folder is the post-processor and its name is what you select. Its graph is always the file `main.graph.py`, next to an editable function in `edit.py`. Select a node to edit its function. Use the prompt tab to edit linked instructions. In the test bar at the bottom, enter a phrase and click **Run test**. Pick a node to inspect the values it received and returned. Tests hold GRUVE paste requests. Your Python still runs with your permissions and provider calls can cost money. Save writes files. **Use for dictation** selects the saved post-processor.

## One editable function

In a file like `words.py` write an ordinary synchronous or asynchronous function with this signature.

```python
from gruve.post import Value

def process(v: Value) -> Value:
    text = (v.text or "").strip()
    return v.with_text(text).with_data(count=len(text.split()))
```

- The initial value carries the transcript in `v.text`. Return `v` to pass it through, `v.map(str.upper)` to change only present text, or `v.with_data(key=...)` to add JSON-compatible fields. Read with `v.data.get("key")`. Values are immutable. Lists in data become tuples.
- Return `None` to end this branch, `Value(None)` for an arrival without words, or a tuple of Values for multiple arrivals. A bare string is invalid.
- Use `return v.to("edit") if condition else v.to("keep")` to route. A wire like `choice["edit"]` receives only that port. A plain `choice` wire receives every arrival. Ports stay on a value until you change them with `.to(...)`. Read earlier inputs with `v.inputs` or walk `v.history()`.
- You choose how to store state. The working directory is the entry's folder, even in a shared node. A file such as `Path("memory.json")` can persist across takes. A Python global lives only in one worker. Coordinate concurrent writes. A literal `prompt("clean.md")` from `gruve.post` reads UTF-8 text beside the calling source and includes its unsaved Studio draft in tests.

## Wiring

A drawable entry has this exact import and main guard. Use one binding per line and literal file paths relative to the graph. Put your logic in the function files. An entry can call the same file twice. It can call another graph as a node only through that folder’s file, for example `node("line/main.graph.py", said)`.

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

Each node starts on arrival. Fan out by reusing a binding. Branches can overlap. For multiple inputs, `node("join.py", a, b, when="all")` calls once with arrivals in wire order in `v.inputs`. The other rules are `"each"` (the default), `"serial"`, `"first"` (first arrival) and `"race"` (first nonblank text). A race can survive errors in direct functions used only by races. Errors in shared work and nested graphs propagate. Unneeded losers are cancelled. Already started requests may be billed.

`graph()` runs every connected branch. Its unconsumed values are available to callers. Only use `graph(a, b)` to limit execution to those bindings and their ancestors. `paste(x)` requests one ordered paste and passes the same value along. There can be zero or one paste per run. A second request fails. The foreground graph must succeed before GRUVE delivers. For work that can finish later, call `defer(your_async_function(v))` from an async node, then return `v` or `None`. Studio and History wait for deferred work. Recorder workers have a 90-second total lifetime.

## Optional model helpers

All helpers below come from `gruve.post`. They use GRUVE's provider keys. Never put a key in a file or prompt. Use async functions and await calls.

```python
from gruve.post import LUNA, HAIKU, ask, prompt, race

async def process(v):
    policy = prompt("clean.md")
    first = await race(ask(LUNA, v.text, instructions=policy),
                       ask(HAIKU, v.text, instructions=policy), timeout=5)
    return v.with_text(first)
```

- `race(*awaitables, accept=..., timeout=...)` takes the first acceptable result. By default it accepts nonblank text and other non-None results. Omit the optional arguments for the defaults. A timeout raises TimeoutError. For an original-text fallback add `asyncio.sleep(0.5, result=v.text)` as another competitor.
- `Model("openai", "gpt-6-luna", effort="low", tier="priority")` is LUNA. HAIKU uses Anthropic. You can also choose `Model("openrouter", "provider/id")`. For Anthropic, leave `thinking` out unless you need it: unset, the request does not mention thinking and the model follows its own default. Some models refuse `thinking="disabled"`. `await ask(model, text, instructions=..., history=..., headers=..., body=..., api=...)` returns text. All keyword arguments are optional.
- `await respond(...)` takes the same arguments and returns a Reply with `.text`, `.id`, `.usage` and `.raw`. Supply earlier role/content dictionaries in `history`. Use `body` for native top-level fields such as cache options. A value of None removes a default. OpenAI Responses defaults to `store=False`. If you opt into provider storage for continuation, use the appropriate `previous_response_id` on the next request. Choose `api="chat/completions"` to use chat on OpenAI. `await request(model, body, headers=..., api=...)` returns the native reply.
- Decisions return scores. You decide when and how to act. `await score(LUNA_DECISIONS, v.text, addressed="Is the speaker addressing the editor?")` returns a dictionary with a float under `"addressed"`. Use `await judge(JEV, v.text, {"a": question_a, "b": question_b})` for a mapping. `await rank(LUNA_DECISIONS, v.text, {"old": summary_a, "new": summary_b}, rubric="Is this a continuation?")` returns independent scores in descending order. Use `DecisionModel` for custom scoring models. Keep generation separate.
