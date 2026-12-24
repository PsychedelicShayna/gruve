# Spoken orders

Repairs what the speech recogniser got wrong in an order, before the assistant gets it: "paws the video" becomes "Pause the video."

**Nothing uses it yet.** How well models do this has not been measured either.

A model at OpenRouter repairs the text, and plain code then reads both texts side by side. Every word has to be the same or sound alike, in the same place. Only "uh", "the" and a false start such as "press the press the button" may differ. The order goes out as it was heard if

- a word is gone, new or somewhere else, as when the model answers the order instead of repairing it,
- anything but a plain word is not the same letter for letter: digits, signs, colons, "A1", "Taxes.txt", or everything from the first quotation mark to the last,
- a number is written in another way, because "seven fifty" can be a time or a price, and "one hundred and five" one number or two,
- it mentions a file, a folder, a branch or anything else with an exact name, or asks to change, replace or swap something, and a word or a capital changed,
- a word got an apostrophe that is no contraction such as "don't": "the client's invoices" are those of one client,
- a word such as "not", "only", "left", "delete", "send" or "June" was made from another one that sounds like it, or into one,
- a word got or lost a beginning that turns it into its opposite, as in "answered" and "unanswered",
- a sentence ends where none ended before, because "Type the sentence. Close this document." is another order,
- a word is left out of a text that is to be typed, read aloud or searched for,
- more than about one place in four words is changed,
- the answer is cut off or refused, or takes longer than 3.5 seconds.

What still gets through is another word that sounds alike and is not on a list in [`check.rs`](src/check.rs): "delete the ball" can become "Delete the bill.", "those tabs" can become "These tabs.", and "Dan" can become "Don". New commas, question marks and capitals do too. So the assistant also has to get the text as it was heard. On the other hand, many good repairs are refused: "press the write arrow" stays as it is, and so does an order with "3 times" for "three times".

The words go to OpenRouter and from there to whoever runs the model. Providers that keep them for training are excluded with every request.

To try a model with the key that is stored for OpenRouter, type orders, one per line. Each costs one request:

```sh
cargo run --example repair -- PROVIDER/MODEL
```

What the model is told is in [`instructions.md`](instructions.md). The tests ask nobody: `cargo test`.
