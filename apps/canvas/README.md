# GRUVE Canvas

A viewport a voice assistant can paint on while you talk to it. You say what you mean; it draws, and you change the drawing by asking.

![A board that was drawn while the assistant explained how a letter travels abroad](docs/talk.png)

```sh
cargo run --release      # http://127.0.0.1:8790
```

Then just type, or dictate into the page: the place for words always has the focus. The assistant is [NeoPi](https://github.com/PsychedelicShayna/neopi), or OMP if NeoPi is not installed, and uses the model it is set to. A conversation needs a fast one. Of those tried, Claude Sonnet 5.6 was the best mix of speed and pictures; its first card appeared about 1.3 seconds after the question:

```sh
gruve-canvas --model anthropic/claude-sonnet-5-6
```

It can also speak:

```sh
gruve-canvas --voice phonon
```

The sound plays in the page you used last. Speaking again or pressing `Escape` ends them. GRUVE's `bnuuy-phonon` does the speaking; any program that keeps to the few rules in [`voice/mod.rs`](src/voice/mod.rs) can take its place. Words you dictate send themselves after a moment, which the line below them shows, so no key is needed. Typed ones wait for `Enter`, and so do corrections. If your dictation program types instead of pasting, a single word of up to three letters waits, too, because quick fingers look the same.

Some words act at once, without the assistant, when they are all you say: *stop*, *undo*, *redo*, *numbers*, *hide numbers*, *show everything*, *light*, *dark*.

## Design

**Surfaces and things.** The canvas holds surfaces. A surface is painted by one module and holds *things*: a card, a link, a series of numbers. Everything about addressing, checking, undo, storage and animation works on things and is shared by all modules.

**Every thing has a number.** The assistant names things by an id it chose. A person says the number on the screen: "move 3 below 7". The numbers stay with their things and are never reused, so pointing with a mouse is optional.

**One kind of change.** The assistant, a dragging hand and a script all send the same edits. A batch applies completely or not at all, and an error says what would have worked, because its reader is a model that will try again.

**A module is a function from things to shapes.** It declares its vocabulary and returns a display list ([`scene.rs`](src/scene.rs)). One painter in the browser animates from any list to the next, so a module needs no frontend code. To add one, implement [`Module`](src/modules/mod.rs) and add it to `ALL`; the assistant's guide is generated from the declaration.

**Layout happens in Rust.** Text is measured with the font files the browser uses. The assistant can therefore know where everything is without a browser, and says what belongs together instead of computing coordinates.

**Things stay where they are.** New things are fitted in around the old ones. Only a person, or a request to tidy up, moves what has been placed.

**The assistant is a separate process.** NeoPi runs without its coding tools and speaks RPC over its standard input and output ([`assistant/`](src/assistant)). The canvas gives it two tools: `canvas_paint` takes edits, and `canvas_look` returns the canvas in words.

**You see it paint.** Tool calls arrive piece by piece, and each edit shows as soon as it has been written. Until the call is complete this is only a draft: it is not saved, cannot be undone, and disappears if the call turns out to be wrong or you say stop.

**Captions follow the sound.** Words light up when you hear them, not when they are written, so when you interrupt you see how far it got.

**It knows what you did.** The canvas remembers what the assistant last knew. With your next words it passes on what is different since then: what you moved, removed or undid, and what you point at. Its own edits are not repeated to it.

## Modules

**`board`** is for ideas and how they relate: cards, notes, groups and links. It arranges them along their links, folds long chains into rows, and leads links around what is in the way.

**`chart`** is for numbers: bars, lines, areas and donuts, with goals and remarks. "March was forty" changes one bar. Click a bar or a slice and say "this" to mean that one value.

![Bars with a target line and a remark](docs/chart.png)

**`kanban`** is for work: tasks in columns, with who does them and until when. "Tom is done with the lights" moves the task, and "the candles come first" puts it on top.

![Three columns with tasks for a party](docs/kanban.png)

**`sketch`** is for what things look like: scenes, floor plans, how something works. The assistant writes exact shapes, as SVG path data where it needs to, and the canvas draws them with a wobbling pen and scribbled fills. That looks like a proposal rather than a result, so it invites changes. Parts belong to a whole and move with it.

![A drawing of how a rain barrel works](docs/sketch.png)

## In the viewport

Click something and say "this". Everything has a number while you type, so you can also say it. Dragging moves things or pans, scrolling zooms, and a double click brings everything into view. `Tab` goes to the next surface, `Ctrl+Z` undoes, `Escape` stops the assistant.

For scripts, `GET /guide` returns the vocabulary, `GET /look` the canvas in words, and `POST /edit` applies edits. Edits that name no surface are for the one opened before them in the list, or else for the first in view.

The server listens on this machine only and refuses requests from other websites. The canvas is saved in `~/.local/share/gruve/canvas.json` after every change.

The fonts in `web/fonts` are Figtree, Newsreader and Patrick Hand, under the SIL Open Font License.
