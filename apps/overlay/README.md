# The live overlay

Shows speech on screen while it is being recognised.

While somebody speaks, a line of grey random letters grows: something is being said, but the words are not known yet. The letters are as frequent as in English, and are drawn anew twice a second. As soon as a piece of speech is recognised, its letters settle into the words from left to right, and a green line follows them. The next piece may already be growing beside it.

- A correction changes only the letters that differ. The words after them glide into place.
- A cough, a hum or the voice of a video fades away.
- Dictation shows up to three rows. Live calls show up to six recent rows.
- A small line below says what is happening, and what can be said next. A step that waits for permission is shown in full.
- For the first 50 sounds, a word beside it says what the sound means. The count begins anew with the program.

During a held sequence the panel shows the current draft. Each edit replaces it in place. Say “drop the last part” to remove the most recent addition. Say “end sequence” to send what remains. A reconnect cannot recover an unsent draft.

The overlay reads [conversation events](../../core/events) or a private editing stream. It has no command or delivery channel.

## Dictation edits

Use `gruve-overlay edit -` with one JSON update per line on standard input, in real time. Each page replaces the preceding page in this recording. This separate input stays out of the conversation journal.

```jsonl
{"text":"The kite was red.","active":true,"pending":7}
{"text":"The kite was blue.","mark":{"start":13,"before":"red","after":"blue"},"active":true,"label":"Request","score":0.94,"complete":0.98}
{"text":"The kite was blue. We went home.","active":false}
```

The position counts Unicode characters in the resulting text. An empty replacement strikes out the original in red, fades it away and closes the gap. A replacement or insertion is yellow, with movement on the letters that actually changed. The ordinary speech underline stays green. Newlines and indentation survive.

An older edit can open up to ten rows, with the latest speech below an ellipsis if necessary. Clear the mark to collapse the panel. Scores are optional model outputs, shown as percentages. A word score refers to a possible correction, a request score to whether the speaker addressed the editor, and completeness to whether the request has ended. Preview mode is labeled explicitly.

Send one final page with `active` false. After a screen lock the player ignores all remaining pages of this recording because any one could show words from before the lock. The next recording uses its own player.

## Try it

You need X11, `fc-match`, and a compositor if the panel should be translucent with round corners.

```sh
cargo run --release -- play streams/one-order.jsonl
```

`--font <family>` chooses the font, which should have letters of equal width (default: `monospace`), and `--size <pixels>` its size from 6 to 100 (default: 21). When a question is so long that it does not fit on the monitor, everything is drawn smaller. A row has 64 letters, or as many as fit on the narrowest monitor.

The panel starts on the primary monitor regardless of pointer position or focus. A Live call can select a different connected monitor by name. The next call starts on primary again. If the server has no primary flag, the monitor containing the screen origin is preferred. Clicks and keys go to the windows below, and the focus stays where it is. The program ends with the recording, at most three seconds after its last event.

### Live calls

The operator launcher uses `events --live-preview` for the local panel. This stream carries transient text and should never be redirected to a log. Ordinary status and event requests exclude it. Speech arrives as a complete replacement for a speaker and turn number. A cursor marks a partial. Corrections replace the same line even when the other speaker has interjected. A separate color identifies what the backend writes. There is no per-character timer when a caption is steady.

The overlay shows the recent end of a long turn. The companion desktop menu provides scrollback. Turning preview off or hanging up clears the displayed call text. A muted microphone continues to show the existing exchange.

## Screen locks

The player hides the panel and forgets the conversation when logind reports a locked session
(`LockedHint`) or an unmanaged X11 window covers an entire monitor. It watches both even while
idle. It discards events during the lock. After unlocking, start a new dictation with new
`speech.start` events. Late corrections for older pieces are ignored. For the rest of this stream,
a snapshot clears the panel because it may include older text without a segment number.
Pending questions disappear on lock. New questions and notices can appear after unlock,
even before new speech.

A full-screen video or game inside a managed window, including an i3 frame, can still show the
panel. An unmanaged full-screen game looks like a locker. Leave full screen and begin a new
dictation to see the panel again.

X11 has no universal lock signal. A locker that neither sets the session hint nor covers a
monitor with an override-redirect window can go undetected. Without logind the player still
watches X11 but never raises itself when covered. If the session monitor disconnects, restart
the player after unlocking. Building the bundled D-Bus library needs a C compiler.

`cargo test --test lock` starts its own Xvfb and runs the player against a stand-in locker.
It skips the check if Xvfb is missing.

## Feed it from another program

Any program can show speech with it. It writes [conversation events](../../core/events) as one JSON line each, when they happen, and nothing else of GRUVE has to run:

```sh
your-program | gruve-overlay play -
```

Six kinds of event are enough. In this example the text of a piece of speech comes and is corrected, a second piece fails, and the whole is delivered while a third one has just begun:

```json
{"v":1,"seq":1,"mono_ms":1000,"audio":0,"cause":null,"event":{"type":"dictation","active":true}}
{"v":1,"seq":2,"mono_ms":1000,"audio":0,"cause":null,"event":{"type":"speech.start","seg":1,"sample":0}}
{"v":1,"seq":3,"mono_ms":1100,"audio":0,"cause":null,"event":{"type":"speech.level","seg":1,"sample":1600,"prob":0.9}}
{"v":1,"seq":4,"mono_ms":2000,"audio":0,"cause":null,"event":{"type":"speech.end","seg":1,"from":0,"to":16000}}
{"v":1,"seq":5,"mono_ms":2700,"audio":0,"cause":null,"event":{"type":"text.segment","seg":1,"rev":1,"text":"Water the firms.","last":true,"witness":"clear"}}
{"v":1,"seq":6,"mono_ms":3600,"audio":0,"cause":null,"event":{"type":"text.segment","seg":1,"rev":2,"text":"Water the ferns.","last":true,"witness":"clear"}}
{"v":1,"seq":7,"mono_ms":4000,"audio":0,"cause":null,"event":{"type":"speech.start","seg":2,"sample":48000}}
{"v":1,"seq":8,"mono_ms":4800,"audio":0,"cause":null,"event":{"type":"speech.end","seg":2,"from":48000,"to":60800}}
{"v":1,"seq":9,"mono_ms":5500,"audio":0,"cause":null,"event":{"type":"text.failed","seg":2,"problem":"recognition"}}
{"v":1,"seq":10,"mono_ms":6500,"audio":0,"cause":null,"event":{"type":"speech.start","seg":3,"sample":88000}}
{"v":1,"seq":11,"mono_ms":7000,"audio":0,"cause":null,"event":{"type":"dictation","active":false}}
```

- `mono_ms` is the time in milliseconds on any steady clock. The first line sets it, so start the overlay before that line, or everything is shown late.
- `speech.level` makes the grey letters grow. Send about ten a second while somebody speaks, and none after `speech.end`. Without levels, a piece may stay hidden until its text comes.
- `sample`, `from` and `to` count samples of the recording. For dictation they may all be 0.
- Pieces are numbered in the order of speech (`seg`). The numbers go on across dictations: while the overlay runs, none is used twice, or the second piece is not shown.
- Texts may come in any order, also while a piece is still being spoken. `text` is always the whole text of the piece, and a higher `rev` replaces it.
- After `text.failed`, the grey letters of the piece fade away. Words that were there already stay. Without any answer, the grey letters fade eight seconds after `speech.end`.
- When the levels show at most 0.15 seconds of speech in a piece, it is taken for a click. It fades as soon as a later piece gets its text.
- `"active":false` says that the text was delivered. Everything disappears soon after that, even if a piece is still open, and does not come back with the next dictation.
- Write out every line at once, not in blocks. The program ends when its input ends.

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

The program around it knows the time and the screen:

| File | What |
|---|---|
| `stream.rs` | reads the events, from a file at their original pace |
| `picture.rs`, `lettering.rs`, `paint.rs` | turn a picture of letters into pixels |
| `window.rs` | the window, monitor covers and stacking |
| `session.rs` | follows the login session’s lock signal |
| `main.rs` | waits for the next event or the next change, then draws |

It draws at most 60 times a second, sends only the pixels that changed, and sleeps while nothing moves. Whoever wants to show the pictures somewhere else than on X11 implements `Surface`.

A file and the input from another program are read the same way, and the first event sets the clock. Use `gruve-converse events | gruve-overlay play -` to follow a live conversation. With wake words enabled, the preview shows activity as soon as a name is heard and reveals only the accepted order. The separate desktop trial connects this automatically. A live stream begins with a snapshot.

## Example streams

`streams/` holds four recorded conversations with invented sentences:

- `one-order`: a full stop at a thinking pause is corrected, then the text is tidied and sent
- `hum-and-echo`: a hum, a click and the voice of a video between the words, and an order that has to wait
- `three-rows`: a long letter, dictated in eight pieces
- `waiting`: everything the status line can say while nobody speaks
