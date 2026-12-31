# NeoPi client

Starts NeoPi, the program that runs the assistant, and talks to it over its RPC protocol: one JSON object per line in each direction.

| Type | What it does |
|---|---|
| `NeoPi` | the process and the protocol: start, greet, send a command, receive a frame. It knows nothing about conversations, so any program can use it. `NeoPi::run` starts one with other tools and settings than the assistant's |
| `Assistant` | the assistant that directs a hands-free conversation. It turns frames into GRUVE's events and carries out what the conversation machine asks: prompt, stop, answer a tool call, begin a new session |
| `Conversation` | remembers which session file is the current one |

- A finished `report` is announced as `report.seen` while the assistant is still writing, before NeoPi runs it. The `tool.call` that follows has the same call id.
- NeoPi's own `--continue` is not used. After "fresh conversation" and a restart it brings the old conversation back, and if another process holds the session it silently begins an empty one. The file is named instead, so the first cannot happen and the second is an error that says who holds it.
- NeoPi ends when our end of its input closes, however GRUVE ends. To start it again with the same conversation, wait for `end` first, or the old process may still hold the session.
- Basic mode gives Number One NeoPi’s native `bash` and `read` alongside GRUVE’s `report`, `speak` and `delegate`. Operator mode keeps NeoPi’s configured tools, extensions, tasks, IRC and MCP connections and appends the [voice instructions](../../service/converse/operator.md). It also registers `voice_window` and `voice_threads`. Bash runs with the user’s access to their files and desktop. Only enable the assistant if you want it to have that authority.
- Long Bash calls stay in the foreground. NeoPi would otherwise report the end of the tool call while its command kept running. Keeping the call open lets Stop reach it and prevents a second order from overtaking it. A script that starts its own background children can still outlive the call.
- An explicit, temporary [session extension](src/number-one.js) selects the built-ins in basic mode. GRUVE checks the names in `get_state` before the first prompt. In operator mode this check allows additional harness tools. The scout starts separately and gets neither the extension nor shell access.
- For a complete full-screen or restore instruction with a known target, the order renderer includes a step in the header. The extension runs it with Bash as the turn begins and feeds the verified i3 result back into the same conversation. The model can handle other desktop orders with its regular tools. The extension checks run with `node --test tests/number-one.test.mjs`.
- After a lost connection NeoPi tries twice more and gives up after about 100 seconds. By default it would try ten times. This and the settings above are in a small file that only our process gets, on top of the person's own settings. The rest of those still count: if they name other models to fall back on, each of these gets its own tries, and if they switch the repeats off, there are none.
- A used-up quota can take about 16 seconds to be noticed. Some providers are asked six times before NeoPi says anything, and nothing that can be passed at the start changes that. It is faster when the provider says that the quota comes back in more than a minute.

The command line for a basic conversation in `<state>` uses `--new-session` in place of `--session` the first time.

```text
PI_AUTO_QA=0 npi-nightly --approval-mode yolo -e <temporary number-one.js> --session-dir <state> --session <file>
  --model <model> --thinking <effort> --system-prompt <text> --mode rpc --exit-with-parent --no-title --no-lsp
  --no-mcp --no-extensions --no-skills --no-rules --no-context-files --config <settings>
```

Most tests play NeoPi's part and need nothing installed. Five start the real program and stand in for the provider. They call no model and cost nothing, and take about two minutes, because that is how long NeoPi tries when the connection is lost:

```sh
cargo test
NEOPI=npi-nightly cargo test --test real -- --ignored
```

In these five tests, NeoPi gets a home folder of its own, so that it neither uses your settings nor leaves anything in your home folder. If your `npi-nightly` is a script that starts NeoPi from your home folder, let `NEOPI` name the file that the script starts.
