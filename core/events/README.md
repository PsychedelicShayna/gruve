# Conversation events

The types that GRUVE's parts exchange while you talk to it. Listening, recognition, the assistant, sound and the overlay do not know each other. Each publishes events, or follows them.

```text
event ─► the conversation machine ─► effects ─► the service carries them out ─► more events
```

- An **event** is something that happened: `speech.end`, `tool.call`, `timer.fired`.
- An **effect** is something to do: play a cue, transcribe a segment, prompt the assistant. `leaves_machine()` tells whether it can take what was said, or anything made from it, off this computer.
- On the wire, each event is one JSON line with a sequence number. A new subscriber receives a snapshot first.

There is at least one example of every event and effect in [`tests/examples`](tests/examples). They are the wire format: a test reads each line, writes it again, and fails if anything changed or a name has no example. The lines are separate examples, not a conversation, so their `cause` and `audio` tell no story.

```sh
cargo test
```
