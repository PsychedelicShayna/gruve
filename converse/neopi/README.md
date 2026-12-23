# NeoPi client

Starts NeoPi, the program that runs the assistant, and talks to it over its RPC protocol: one JSON object per line in each direction.

| Type | What it does |
|---|---|
| `NeoPi` | the process and the protocol: start, greet, send a command, receive a frame. It knows nothing about conversations, so any program can use it |
| `Assistant` | the assistant that directs a hands-free conversation. It turns frames into GRUVE's events and carries out what the conversation machine asks: prompt, stop, answer a tool call, begin a new session |
| `Conversation` | remembers which session file is the current one |

- A finished `report` is announced as `report.seen` while the assistant is still writing, before NeoPi runs it. The `tool.call` that follows has the same call id.
- NeoPi's own `--continue` is not used. After "fresh conversation" and a restart it brings the old conversation back, and if another process holds the session it silently begins an empty one. The file is named instead, so the first cannot happen and the second is an error that says who holds it.
- NeoPi ends when our end of its input closes, however GRUVE ends. To start it again with the same conversation, wait for `end` first, or the old process may still hold the session.
- The assistant has only the tools that it is given. NeoPi 19.1.1 adds one of its own in spite of `--no-tools`: `report_issue`, which can send reports to NeoPi's makers. `PI_AUTO_QA=0` turns it off. The person's NeoPi settings can add more: `autolearn`, `speechgen`, and a memory when it is switched on while NeoPi runs. A memory would also keep what is said, and can hold up the first turn. With some models, `externalThinking` can add a tool later. All of them are off for the assistant and stay as they are for the person. Another version may add another tool, so NeoPi is asked at the start which ones there are, and if there is any other, the start fails and names it. NeoPi is not asked again later.
- Only the model that plays the assistant hears the conversation. NeoPi can let others follow it: an advisor, and a chronicler that keeps a record. The person may have them for their own work; for the assistant they are off.
- After a lost connection NeoPi tries twice more and gives up after about 100 seconds. By default it would try ten times. This and the other settings are in a small file that only our process gets, on top of the person's own settings. The rest of those still count: if they name other models to fall back on, each of these gets its own tries, and if they switch the repeats off, there are none.
- A used-up quota can take about 16 seconds to be noticed. Some providers are asked six times before NeoPi says anything, and nothing that can be passed at the start changes that. It is faster when the provider says that the quota comes back in more than a minute.

The command line for a conversation in `<state>`, with `--new-session` in place of `--session` the first time:

```text
PI_AUTO_QA=0 npi-nightly --mode rpc --exit-with-parent --no-tools --approval-mode yolo --no-title --no-lsp --no-mcp
  --no-extensions --no-skills --no-rules --no-context-files --config <settings> --session-dir <state>
  --session <file> --model <model> --thinking <effort> --system-prompt <text>
```

Most tests play NeoPi's part and need nothing installed. Six start the real program and stand in for the provider. They call no model and cost nothing, and take about two minutes, because that is how long NeoPi tries when the connection is lost:

```sh
cargo test
NEOPI=npi-nightly cargo test --test real -- --ignored
```

In these six tests, NeoPi gets a home folder of its own, so that it neither uses your settings nor leaves anything in your home folder. If your `npi-nightly` is a script that starts NeoPi from your home folder, let `NEOPI` name the file that the script starts.
