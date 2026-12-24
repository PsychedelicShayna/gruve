# Spoken orders

Repairs what the speech recogniser got wrong in an order, before the assistant gets it: "paws the video" becomes "Pause the video."

**Nothing uses it yet.** How well models do this has not been measured either.

A model at OpenRouter repairs the text, and plain code then compares it with what was heard. The order goes out as it was heard if

- a number, or a word such as "not", "only", "before" or "left" is gone, new or somewhere else,
- more than about a quarter of the words are gone or new, as when the model answers the order instead of repairing it,
- the answer is cut off, or takes longer than 3.5 seconds.

The comparison cannot know what somebody meant. A name that was replaced by another one gets through. So the assistant also gets the text as it was heard.

The words go to OpenRouter and from there to whoever runs the model. Providers that keep them for training are excluded with every request.

To try a model with the key that is stored for OpenRouter, type orders, one per line. Each costs one request:

```sh
cargo run --example repair -- PROVIDER/MODEL
```

What the model is told is in [`instructions.md`](instructions.md). The tests ask nobody: `cargo test`.
