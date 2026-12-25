# The conversation machine

Decides everything that happens in a hands-free conversation: which sound is played, when an order is sent, what happens after a failure. It does none of it itself. One event goes in, and a list of things to do comes out.

```rust
let mut machine = Machine::new(Limits::default());
for effect in machine.step(&envelope) {
    // The service carries it out. What comes of it returns as another event.
}
```

An answer carries the number of the event whose step asked for it as its `cause`. `new_session.done` counts only with it, because a late answer to an earlier request looks the same otherwise.

It has no clock, microphone, network or speaker. The same events always give the same effects, so every situation can be tested, ten minutes of silence included.

## What works so far

Typed orders: they reach the assistant one after the other, and its reports become sounds. Lost, late and repeated answers, a program that dies or falls silent, a provider out of usage, "stop", "never mind", "try again" and "fresh conversation" are covered. "Explain" goes to the assistant.

Still to come, each in its own part: workers and questions about the desktop, speech and music, orders that are spoken, restoring everything after a restart. Until then the assistant is told that it has no helpers, and what it wants to say aloud is shown on the screen. GRUVE cannot explain its own failures aloud either; the notice on the screen says why.

## Where things are

| File | What it decides |
|---|---|
| `utterance.rs` | an order, from the first moment to a resting place |
| `turn.rs` | the assistant: starting it, and the beginning and end of its turn |
| `prompts.rs` | what it is sent, and what becomes of what does not arrive |
| `restart.rs` | "stop" and "fresh conversation" |
| `reports.rs` | what each report sounds like and leads to |
| `run.rs` | when a matter is over, and the soft sign that work goes on |
| `phrases.rs`, `limits.rs` | what GRUVE understands by itself, and how long it waits for what |

The rules are tables with numbered rows. `self.row("U22")` stands where row U22 is carried out, and `Machine::rows()` tells which rows a step used.

## Traces

A trace in [`bench/converse/traces`](../../bench/converse/traces) is a conversation written down: every event, the rows it went through, and every effect. The tests play all of them on a virtual clock, and fail if one goes differently or a row has none.

To add one, write only what happens, with the time in milliseconds:

```json
{"about":"A typed question gets its answer as a single sound."}
{"at":0,"event":{"type":"typed","text":"Is the library open on Sundays?"}}
{"until":30000}
```

Then let the machine fill in the rest, and read whether it is what should happen:

```sh
RECORD_TRACES=1 cargo test
git diff ../../bench/converse/traces
cargo test
```
