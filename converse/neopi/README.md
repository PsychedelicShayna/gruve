# NeoPi client

Starts NeoPi, the program that runs the assistant, and talks to it over its RPC protocol: one JSON object per line in each direction.

| Type | What it does |
|---|---|
| `NeoPi` | the process and the protocol: start, greet, send a command, receive a frame. It knows nothing about conversations, so any program can use it |
| `Assistant` | the assistant that directs a hands-free conversation. It turns frames into GRUVE's events and carries out what the conversation machine asks: prompt, stop, answer a tool call, begin a new session |
| `Conversation` | remembers which session file is the current one |

- A finished `report` is announced as `report.seen` while the assistant is still writing, before NeoPi runs it. The `tool.call` that follows has the same call id.
- NeoPi's own `--continue` is not used. After "fresh conversation" and a restart it brings the old conversation back, and if another process holds the session it silently begins an empty one. The file is named instead, so the first cannot happen and the second is an error that says who holds it.
- NeoPi ends when our end of its input closes, however GRUVE ends.

The command line for a conversation in `<state>`, with `--new-session` in place of `--session` the first time:

```text
npi-nightly --mode rpc --exit-with-parent --no-tools --approval-mode yolo --no-title --no-lsp --no-mcp
  --no-extensions --no-skills --no-rules --no-context-files --session-dir <state> --session <file>
  --model <model> --thinking <effort> --system-prompt <text>
```

Most tests play NeoPi's part and need nothing installed. Three start the real program in a temporary folder. They call no model and cost nothing. One of them stands in for the provider and lets requests fail, which takes less than a minute:

```sh
cargo test
NEOPI=npi-nightly cargo test --test real --test failures -- --ignored
```

The program that fails gets a home folder of its own, so that it leaves nothing in yours. If your `npi-nightly` is a script that starts NeoPi from your home folder, let `NEOPI` name the file that the script starts.
