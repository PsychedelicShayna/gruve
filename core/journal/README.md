# Journal

Keeps every order you speak or type, and what happened to it. If the network, the assistant or GRUVE itself fails, the order is still there and can be sent again.

| Where | What |
|---|---|
| `log/2026-03-09.jsonl` | what happened that day, without any text that somebody wrote or said |
| `words/2026-03-09.jsonl` | the same events in full, if they carry text: what the assistant, a worker or GRUVE itself wrote |
| `orders/2026-03-09-41/` | one order: `order.json`, `audio.wav`, and `heard.jsonl` with what you said or typed |

**Words follow one rule.** An utterance begins in memory-backed storage. It moves to disk only once it is meant for the assistant. If it was not, or if GRUVE stops before that is decided, it is deleted and the log knows only that something was set aside. Speech that belongs to no utterance is not written at all.

**The log never holds text.** At most it says which command or wake name was used. It has to reach back as far as your oldest unsent order, which can be months. So it says that a worker came back, but not what it wrote. That is in `words/` for a week. After that, the same event is still known, with its text empty.

**Dropping a kept order** deletes its folder at once, with everything you said or typed for it. What the assistant or a worker wrote about it can quote you, and stays in `words/` until its week is over.

**A crash costs at most one second of a recording.** If GRUVE stops at any moment, the files can still be read. After a power cut, the last few events can be missing.

**Clean-up:** finished orders stay for 7 days or until they fill 500 MB. A day in `words/` is deleted once all of it is older than 7 days. Orders that were set aside or cancelled stay for a day. An order that was never carried out stays until you send it or drop it.

```sh
cargo test
```
