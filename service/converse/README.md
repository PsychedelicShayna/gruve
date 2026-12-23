# The conversation service

Joins GRUVE's parts into a conversation: it takes what happened, asks the [machine](../../converse/machine) what to do about it, and does that.

```text
an event ─► number ─► journal ─► everyone who follows ─► machine ─► effects ─► more events
```

So far this is a library. A typed order goes in and is kept, because the assistant is not connected yet. Every part that does not exist answers at once and says so, so that nothing waits for it.

| File | What it does |
|---|---|
| `conversation.rs` | the loop, and what each effect leads to |
| `timers.rs`, `clock.rs` | timers on the wall clock, and on the microphone's clock, which stands still while nobody listens |
| `stream.rs`, `handle.rs` | the numbered events, and how to follow them |
| `socket.rs` | the same for other programs |

## The socket

One JSON object per line in both directions.

| Write | Receive |
|---|---|
| `{"subscribe":true,"after":null}` | a snapshot, and then every event |
| `{"event":{"type":"typed","text":"What time is it?"}}` | `{"v":1,"seq":41}`, the number that this event got |

- With `"after":41`, the snapshot is followed by the events since number 41, as far as the last 256 reach. The snapshot already contains what they changed.
- Whoever falls more than 256 events behind receives a new snapshot in place of what is missing.
- A client can send what a person does: `typed`, `user` and `kept.chosen`.

If the disk is full, orders go on and a notice says that they are not saved.

```sh
cargo test
```
