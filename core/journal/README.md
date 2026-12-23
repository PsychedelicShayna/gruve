# Journal

Keeps every order you speak or type, and what happened to it. If the network, the assistant or GRUVE itself fails, the order is still there and can be sent again.

| Where | What |
|---|---|
| `log/2026-03-09.jsonl` | what happened that day, without anything that was heard |
| `orders/2026-03-09-41/` | one order: `order.json`, `audio.wav`, and `heard.jsonl` with its words |

**Words follow one rule.** An utterance begins in memory-backed storage. It moves to disk only once it is meant for the assistant. If it was not, or if GRUVE stops before that is decided, it is deleted and the log knows only that something was set aside. Speech that belongs to no utterance is not written at all.

What you type was not overheard, so the log has it like any other event, even if you then cancel the order.

**A crash costs at most one second of a recording.** If GRUVE stops at any moment, the files can still be read. After a power cut, the last few events can be missing.

**Clean-up:** finished orders stay for 7 days or until they fill 500 MB. Orders that were set aside or cancelled stay for a day. An order that was never carried out stays until you send it or drop it.

```sh
cargo test
```
