# Orders

What the assistant is told, and how its answers are read. The conversation machine deals in facts; this crate turns facts into words and tool calls back into facts. It does nothing else: no clock, no network, no files.

| File | What it holds |
|---|---|
| [`prompts/number-one.md`](prompts/number-one.md) | the instructions of the assistant that directs |
| [`tools.json`](tools.json) | its three tools: `report`, `speak` and `delegate` |
| [`result.json`](result.json) | the tool with which a worker hands in its work |
| [`tests/examples`](tests/examples) | what the assistant receives, word for word |

- `render` writes the message for an order or for news. The caller adds what only it knows: the window title, running times, a worker's last line, and a random mark.
- `read_call` turns the arguments of a tool call into a `Tool`. A bad call becomes `Tool::Invalid` with a sentence that tells the model what to correct.
- News that comes with an order stands above it, in the same message.
- A worker's report may come from a hostile page. It stands between two data marks that it cannot contain, so it cannot end its own block, and every line begins with `>`, so none can pose as one of our headings. What was asked or refused can name a window's title, so it gets such a line too. Titles and other short quotes stay on their line.

To see a prompt, open an example. To change the wording, change the code and the example together:

```sh
cargo test
```
