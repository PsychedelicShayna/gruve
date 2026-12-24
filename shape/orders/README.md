# Spoken orders

Repairs what the speech recogniser got wrong in an order, before the assistant gets it: "paws the video" becomes "Pause the video."

**Nothing uses it yet.** How well models do this has not been measured either.

A model at OpenRouter repairs the text, and plain code then reads both texts side by side. Every word has to be the same or sound alike, in the same place. Only "uh", "the" and a false start such as "press the press the button" may differ. The order goes out as it was heard if

- a word is gone, new or somewhere else, as when the model answers the order instead of repairing it,
- a number, a sign, a unit or the name of a file is not the same ("two times", "twice" and "2 times" are),
- a word such as "not", "only", "left", "delete" or "send" was made from another one that sounds like it, or into one,
- a sentence ends where none ended before, because "Type the sentence. Close this document." is another order, or quotation marks are new,
- a word is left out of a text that is to be typed, read aloud or searched for,
- more than about one place in four words is changed,
- the answer is cut off or refused, or takes longer than 3.5 seconds.

What still gets through is another word that sounds alike and is not on the list in [`check.rs`](src/check.rs): "Jon" can become "Jan", and "test" can become "toast". New commas and question marks do too. So the assistant also has to get the text as it was heard. On the other hand, a good repair is refused if the words sound different ("arc" for "Arch"), if it writes "dot md" as ".md", or if it writes "one hundred and five" as 105, because that could also be 100 and 5.

The words go to OpenRouter and from there to whoever runs the model. Providers that keep them for training are excluded with every request.

To try a model with the key that is stored for OpenRouter, type orders, one per line. Each costs one request:

```sh
cargo run --example repair -- PROVIDER/MODEL
```

What the model is told is in [`instructions.md`](instructions.md). The tests ask nobody: `cargo test`.
