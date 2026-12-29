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

Some words act at once, without the assistant, when they are all you say: *stop*, *undo*, *redo*, *numbers*, *hide numbers*, *show everything*, *light*, *dark*, *voice on*, *voice off*, *talk to me*, *hang up*, *settings*.

## Settings

The glyph beside the words, `Ctrl+,` or the word *settings* opens a sheet with everything the command line sets. Opened by the glyph or the word, it leaves the focus in the words, so you can go on dictating; opened by the key, the focus is inside, `Tab` goes round its controls and the arrows go through a row of choices. `Escape` or *close settings* closes it. A click anywhere but in a field of the sheet asks for what was typed there and gives the focus back to the words.

The model, how long it thinks, the voice and the port are kept for the next start in `$XDG_CONFIG_HOME/gruve/canvas-settings.json`. An option on the command line comes before what is kept, for that run, and the sheet says so. Where the canvas is saved, which assistant runs and where the page comes from are only ever set on the command line; the sheet shows them with the option that sets them, and a click on it copies the command line. With `--no-file` nothing is kept, the settings neither. Several canvases share the one file, and each changes only the setting it was asked to; of two changes made in the same instant, the later one is kept. A saved port that cannot be used does not keep the canvas from starting: it says so and listens on the usual one.

Other parts of the page add their own sections and dock buttons through [`web/controls.js`](web/controls.js), and their own settings through [`src/settings.rs`](src/settings.rs).

## Voice

```sh
gruve-canvas --voice phonon      # GRUVE's own voice
```

The canvas then says what the assistant writes, sentence by sentence. It sounds in the page you used last. The words brighten as they are said, and whatever they mention lights up on the canvas. Saying something, *stop* or `Escape` silences it at once. A browser allows sound only after a key or a click in the page.

![A bar glows while the voice names its day](docs/voice.png)

**Out.** `--voice` takes any program that follows a small protocol ([`voice/`](src/voice/mod.rs)): it reads a sentence per line and answers with samples, and never plays anything itself. The canvas runs its own copy and leaves GRUVE's running speech services alone. `phonon` stands for `bnuuy-phonon` with its model in `~/.local/share/bnuuy-tts`. A script that starts an engine has to `exec` it. Kokoro does not mark the end of a sentence in its output and needs an adapter first.

**In.** Unless you [talk live](#talking-live), the canvas does not listen to a microphone. Dictate into the page with any program: words that arrive all at once and end in a space, as GRUVE's dictation writes them, are sent after a short pause without a key press. A line burns down meanwhile, and any change or key stops it. Typed words wait for `Enter`, and so do corrections. A program that types instead of pasting cannot be told from quick fingers in a word of up to three letters, so that waits, too. A program can also send words directly, with `POST /say {"text": "…"}`.

## Talking live

Click the microphone, press `Ctrl+Space` or say *talk to me*, and you can just talk, without sending anything. A second voice, NeoPi's live voice, listens and answers right away. It hands what there is to do to the assistant and tells you what comes of it. You can interrupt it. The button is filled for as long as the microphone is open, and swells with your voice. Another click, *hang up*, *mute* or *stop listening* closes the microphone.

![The board fills while the live voice speaks](docs/live.png)

It needs a NeoPi with `live_connect` and an account that has a live voice. That voice, and who it is, are set in NeoPi (`live.voice`, `live.persona`). What the microphone hears goes from the browser straight to the voice service that NeoPi uses, and not through the canvas. A page has to be opened as `127.0.0.1` or `localhost`, or browsers refuse the microphone. Only one page can talk at a time, and `--voice` is silent meanwhile.

Clicking something and saying "this" works here, too. The words then reach the assistant without what you point at and what changed. So it is told when it looks at the canvas, or, if it tries to change something without looking, its first attempt is refused with that information.

## Design

**Surfaces and things.** The canvas holds surfaces. A surface is painted by one module and holds *things*: a card, a link, a series of numbers. Everything about addressing, checking, undo, storage and animation works on things and is shared by all modules.

**Every thing has a number.** The assistant names things by an id it chose. A person says the number on the screen: "move 3 below 7". The numbers stay with their things and are never reused, so pointing with a mouse is optional.

**One kind of change.** The assistant, a dragging hand and a script all send the same edits. A batch applies completely or not at all, and an error says what would have worked, because its reader is a model that will try again.

**A module is a function from things to shapes.** It declares its vocabulary and returns a display list ([`scene.rs`](src/scene.rs)). One painter in the browser animates from any list to the next, so a module needs no frontend code. Only scenes in space have a view of their own ([`space.js`](web/space.js)), which draws bodies with WebGL2. To add one, implement [`Module`](src/modules/mod.rs) and add it to `ALL`; the assistant's guide is generated from the declaration.

**Layout happens in Rust.** Text is measured with the font files the browser uses. The assistant can therefore know where everything is without a browser, and says what belongs together instead of computing coordinates.

**Things stay where they are.** New things are fitted in around the old ones. Only a person, or a request to tidy up, moves what has been placed.

**The assistant is a separate process.** NeoPi runs without its coding tools and speaks RPC over its standard input and output ([`assistant/`](src/assistant)). The canvas gives it two tools: `canvas_paint` takes edits, and `canvas_look` returns the canvas in words.

**You see it paint.** Tool calls arrive piece by piece, and each edit shows as soon as it has been written. Until the call is complete this is only a draft: it is not saved, cannot be undone, and disappears if the call turns out to be wrong or you say stop.

**You see what it talks about.** A thing lights up when the assistant mentions its name, its number or a word that only its name has. The page works this out itself ([`mentions.js`](web/mentions.js)), because only the page knows which word is being heard.

**Captions follow the sound.** Words light up when you hear them, not when they are written, so when you interrupt you see how far it got.

**It knows what you did.** The canvas remembers what the assistant last knew. With your next words it passes on what is different since then: what you moved, removed or undid, and what you point at. Its own edits are not repeated to it.

## Modules

**`board`** is for ideas and how they relate: cards, notes, groups and links. It arranges them along their links, folds long chains into rows, and leads links around what is in the way. A board can also show another surface in a frame, such as a chart among the cards: say "put the spending chart on the plan". The frame follows the chart when its numbers change, has one number of its own, and opens the chart on a double click.

**`chart`** is for numbers: bars, lines, areas and donuts, with goals and remarks. "March was forty" changes one bar. Click a bar or a slice and say "this" to mean that one value.

![Bars with a target line and a remark](docs/chart.png)

**`kanban`** is for work: tasks in columns, with who does them and until when. "Tom is done with the lights" moves the task, and "the candles come first" puts it on top.

![Three columns with tasks for a party](docs/kanban.png)

**`sketch`** is for what things look like: scenes, floor plans, how something works. The assistant writes exact shapes, as SVG path data where it needs to, and the canvas draws them with a wobbling pen and scribbled fills. That looks like a proposal rather than a result, so it invites changes. Parts belong to a whole and move with it.

![A drawing of how a rain barrel works](docs/sketch.png)

**`space`** is for things in three dimensions: how something is built, rooms, molecules, planets, geometry. The assistant puts simple solids together, by coordinates or by saying "on the table". Glass shows what is inside. Drag to turn the scene, or ask to see it from above.

![A windmill with a see-through tower](docs/space.png)

## Chats: an experiment, off by default

A chat shows what other people or programs wrote, beside your boards: a group chat, or the answers of another agent. It is switched on only by starting the canvas with a feed, and without one nothing of it exists: no tool, no word to the assistant, and a chat cannot be opened.

```sh
# from apps/canvas, where the programs are
gruve-canvas --feed 'demo=bun feeds/played.js feeds/fixtures/standup.jsonl'
```

`--feed 'NAME=PROGRAM ARGUMENTS'` starts a program that prints one message per line and shows them as the feed `NAME`; give it more than once for more feeds. With a feed the canvas is kept in `canvas-feeds.json` and not in your everyday file. Say "open the demo chat beside the board" and a page of six rows appears, each with its number written large on it. The page never moves by itself: a line at its top says how much is kept and how many are newer. "Latest", "earlier" and "open row three" turn it. "Put two and four on the board" copies those rows to the kanban in view as tasks, each with a line that says who wrote it and when; you can also click a row and say "put this on the board". The assistant says what happened in a sentence, also when nothing was copied and why.

Nothing of a feed is saved, undone or told to the assistant, which learns only that a chat is there and which row you point at. That changes for a row when you copy it: a copied row is a task like any other, saved with the canvas and read by the assistant from then on.

The programs are in [`feeds/`](feeds/README.md): a played file, the answers of one NeoPi session, a Telegram bot and an IRC channel, each a single file that needs only [bun](https://bun.sh), and how to write one of your own.

## In the viewport

Click something and say "this". Everything has a number while you type, so you can also say it. Dragging moves things or pans, scrolling zooms, and a double click brings everything into view, or opens what an embed shows. `Tab` goes to the next surface, `Ctrl+Z` undoes, `Escape` stops the assistant. On a board, `Alt+L` or the word "connect" lets you draw a link yourself: drag from one thing to another, or click the first and then the second. `Escape`, `Alt+L` again or "connect off" leaves, and that `Escape` does nothing else.

Say or type *export*, or press `Ctrl+E`, and choose with a number, a click or a word what the surface in view becomes: a picture in 1080p (1920 × 1080), 2K (2560 × 1440) or 4K (3840 × 2160), a web page, or a vector drawing. *Export 4K*, *export HTML* and *export SVG* do it right away. A flat surface is painted whole for the size of the picture and not copied from the window, so it does not matter where the camera is. The web page is one file with its fonts inside and no script: it looks like the canvas and does nothing. Flat surfaces become real shapes in the web page and the SVG. A surface in three dimensions is the picture its renderer makes, also inside those two, and it is seen as you have turned it. Pictures on a surface are in every export: the web page and the SVG carry their bytes, so they need nothing from the canvas.

Drop a picture on a board or a sketch, or paste one, and it becomes a thing like any other, with a number and a place. PNG, JPEG, WebP and GIF are taken, up to 12 MB each, and told by their bytes; anything else is refused, SVG too, because it can carry script. The assistant can show a picture again or move and size it, but it cannot bring one in.

For scripts, `GET /guide` returns the vocabulary, `GET /look` the canvas in words, `GET /session` the assistant's model and what else it offers, `POST /edit` applies edits, and `POST /say` speaks to the assistant. Edits that name no surface are for the one opened before them in the list, or else for the first in view. `bun test web` runs the page's tests.

The server listens on this machine only and refuses requests from other websites. The canvas is saved in `~/.local/share/gruve/canvas.json` after every change. Pictures are not part of that file: they are kept beside it in `canvas.json.assets`, each as a file named by the SHA-256 of its bytes, and a thing names its picture by that hash. `POST /assets` takes the bytes of a picture and answers with its hash, `GET /assets/HASH` gives them back.

The fonts in `web/fonts` are Figtree, Newsreader and Patrick Hand, under the SIL Open Font License.
