# The conversation service

You type an order, and an assistant answers with short sounds. This service joins GRUVE's parts for that: it takes what happened, asks the [machine](../../converse/machine) what to do about it, and does that.

## Try it

It needs PipeWire, `clang` to build, and NeoPi as `npi-nightly`. It is off until you set it up, and you choose the model. In `~/.config/bnuuy-stt/config.toml`:

```toml
[converse]
enabled = true
model = "…"       # which model directs, as `npi-nightly models` lists it: provider/model
thinking = "…"    # off, minimal, low, medium, high, xhigh or max
```

```sh
cd service/converse
cargo build --release --locked
install -Dm755 target/release/gruve-converse ~/.local/bin/gruve-converse
gruve-converse on
```

It stays in that terminal. In another one:

| Command `gruve-converse …` | What it does |
|---|---|
| `say "what can you do?"` | gives an order and follows it to its end: each sound with its meaning, and the notes of the assistant |
| `stop` | stops everything that is going on |
| `status` | shows where things stand |
| `kept` | lists orders that were not carried out. `kept send 3` sends one again, `kept drop 3` gives it up |
| `events` | prints everything that happens as JSON, one object per line |
| `off` | ends it, as Ctrl+C does in the first terminal |

## What is missing

- There is no voice. What the assistant wants to say aloud is shown as text.
- There are no workers, so it cannot search, read or operate anything.
- There is no microphone.

Every part that does not exist answers at once and says so, so that nothing waits for it.

**Every start is a new beginning.** The assistant does not remember what was said before it, and orders that were kept can only be read in `kept` and typed again. They stay in that list even then. To empty it, end the service and give the folder `~/.local/state/gruve/converse/starts/` another name. The next start makes a new one. Deleting it instead also deletes the orders that were carried out, the logs and what the assistant said. All of this ends when the machine can restore itself.

## Where things are

| Place | What |
|---|---|
| `~/.local/state/gruve/converse/starts/` | one folder per start: the orders, a log, and the assistant's conversation |
| `$XDG_RUNTIME_DIR/gruve/` | the socket, a lock so that only one service runs, what could not be saved yet, and an empty folder in which the assistant works |

## How it works

```text
an event ─► number ─► journal ─► everyone who follows ─► machine ─► effects ─► more events
```

| File | What it does |
|---|---|
| `conversation.rs` | the loop, and what each effect leads to |
| `main.rs`, `client.rs`, `story.rs` | the command, its side of the socket, and the words that `say` prints |
| `service.rs`, `settings.rs`, `folders.rs`, `earlier.rs` | start and end, the settings, where the files are, and orders from earlier starts |
| `agent.rs` | the assistant's program: starts it, stops it, and keeps what belongs to a stopped turn away from the machine |
| `speaker.rs` | plays the sounds, and says when each has been heard |
| `timers.rs`, `clock.rs` | timers on the wall clock, and on the microphone's clock, which stands still while nobody listens |
| `stream.rs`, `handle.rs` | the numbered events, and how to follow them |
| `socket.rs` | the same for other programs |

## The socket

One JSON object per line in both directions.

| Write | Receive |
|---|---|
| `{"subscribe":true,"after":null}` | a snapshot, and then every event |
| `{"event":{"type":"typed","text":"What time is it?"}}` | `{"v":1,"seq":41}`, the number that this event got |
| `{"status":true}` | `{"v":1,"status":{…}}`, for the commands `status` and `kept` |
| `{"end":true}` | nothing. The connection closes when the conversation has ended |

- With `"after":41`, the snapshot is followed by the events since number 41. It already contains what they changed. If one of them is no longer among the last 256, only the snapshot comes.
- After `subscribe`, a connection only receives. Send orders over another one.
- Whoever falls more than 256 events behind receives a new snapshot in place of what is missing.
- A client can send what a person does: `typed`, `user` and `kept.chosen`. An order that is not kept any more cannot be chosen, and the answer is `{"v":1,"error":"order 7 is not kept"}`. The event `user` with the command `off` is what the person says to close the ear; the service goes on. The command line's `off` sends `end` instead.

If the disk is full, orders go on and a notice says that they are not saved.

Later the machine can restore itself after a restart. What it then does has no event that asked for it, so it goes into the journal without a `cause`. A `worker.done` without a `cause` means that the worker was lost in the restart.

## Tests

They need PipeWire's headers and `clang` to build, but nothing is played aloud: sounds are recorded in memory. `tests/commands.rs` runs the real command in a home of its own, without NeoPi and without PipeWire. `tests/typed_orders.rs` runs whole orders against a scripted NeoPi that speaks the real protocol.

```sh
cargo test
```

### The real NeoPi without a real model

`tools/scripted-model.py` stands in for the provider of the model. NeoPi itself is the real one, and no order costs anything. It listens on localhost only and needs nothing but Python. A word in the order chooses the answer:

| Word | What the model does |
|---|---|
| `library` | reports "yes" with a note |
| `aloud` | reports that it understood, and wants to speak |
| `detail` | reports that it understood, and writes for half a minute, so that you can stop it |
| `quota` | refuses, because the usage is spent |
| `vanish` | closes the connection without an answer |

Everything else gets a short report, also what GRUVE tells it by itself.

Give NeoPi a home folder made for this, so that it finds nobody's sign-in or settings. Copy `tools/scripted-model.yml` to `.omp/agent/models.yml` in it, and put a small script named `npi-nightly` first in `PATH`, which sets `HOME` to that folder and starts the real one. In GRUVE's settings the model is then `standin/scripted`. `unshare -rn sh -c "ip link set lo up; exec sh"` opens a shell without any network but localhost, in which you can be sure that nothing reaches a real provider.

NeoPi tries again by itself after some failures. With `quota` it takes about 16 seconds until the order is given back. With `vanish` it takes about 100 seconds, although GRUVE lets NeoPi begin again only twice.
