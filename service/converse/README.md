# The conversation service

Joins GRUVE's parts into a conversation: it takes what happened, asks the [machine](../../converse/machine) what to do about it, and does that.

```text
an event ─► number ─► journal ─► everyone who follows ─► machine ─► effects ─► more events
```

So far this is a library. A typed order goes to the assistant, and its reports come back as sounds. There is no voice, there are no workers and there is no microphone. Every part that does not exist answers at once and says so, so that nothing waits for it.

| File | What it does |
|---|---|
| `conversation.rs` | the loop, and what each effect leads to |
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
| `{"end":true}` | nothing. The connection closes when the conversation has ended |

- With `"after":41`, the snapshot is followed by the events since number 41. It already contains what they changed. If one of them is no longer among the last 256, only the snapshot comes.
- After `subscribe`, a connection only receives. Send orders over another one.
- Whoever falls more than 256 events behind receives a new snapshot in place of what is missing.
- A client can send what a person does: `typed`, `user` and `kept.chosen`. The command `off` closes the ear and nothing else.

If the disk is full, orders go on and a notice says that they are not saved.

The numbers of events and orders begin at 1, so every start needs an empty journal. This ends when the machine can restore itself.

What the machine then does to restore itself has no event that asked for it, so it goes into the journal without a `cause`. A `worker.done` without a `cause` means that the worker was lost in the restart.

## Tests

They need PipeWire's headers and `clang` to build, but nothing is played aloud: sounds are recorded in memory. `tests/typed_orders.rs` runs whole orders against a scripted NeoPi that speaks the real protocol.

```sh
cargo test
```
