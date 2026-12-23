# The live overlay

Shows speech on screen while it is being recognised.

While somebody speaks, a line of grey random letters grows: something is being said, but the words are not known yet. The letters are as frequent as in English, and are drawn anew twice a second. As soon as a piece of speech is recognised, its letters settle into the words from left to right, and a green line follows them. The next piece may already be growing beside it.

- A correction changes only the letters that differ. The words after them glide into place.
- A cough, a hum or the voice of a video fades away.
- At most three rows are visible. Older ones move out at the top.
- A small line below says what is happening, and what can be said next. A step that waits for permission is shown in full.
- For the first 50 sounds, a word beside it says what the sound means. The count begins anew with the program.

The overlay only reads the [conversation events](../../core/events). It can influence nothing.

## How it works

`View` follows the events and plans what they change. `frame(view, now_ms, seed)` draws any moment of it, and gives the same picture for the same input. There is no clock and no window in either, so every moment can be tested. `View::next_change` tells when the picture changes next; until then there is nothing to do.

| File | What |
|---|---|
| `view.rs` | the events, the status line, when things come and go |
| `status.rs` | what the status line and the names of the sounds say |
| `line.rs`, `wrap.rs` | the pieces of speech and the place of every letter |
| `matching.rs` | which letters survive a correction |
| `unknown.rs` | the grey letters |
| `motion.rs` | numbers that move smoothly |
| `frame.rs` | the picture of one moment |

## Example streams

`streams/` holds four recorded conversations with invented sentences:

- `one-order`: a full stop at a thinking pause is corrected, then the text is tidied and sent
- `hum-and-echo`: a hum, a click and the voice of a video between the words, and an order that has to wait
- `three-rows`: a long letter, dictated in eight pieces
- `waiting`: everything the status line can say while nobody speaks
