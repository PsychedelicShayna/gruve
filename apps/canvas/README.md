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

Some words act at once, without the assistant, when they are all you say: *stop*, *undo*, *redo*, *numbers*, *hide numbers*, *show everything*, *light*, *dark*, *voice on*, *voice off*, *talk to me*, *hang up*.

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

## What the assistant may do

Out of the box the assistant looks at this canvas and paints on it, and nothing else. What more it may do is yours to set, one level for each kind of thing:

| Kind | What it covers |
| --- | --- |
| `paint` | changing this canvas |
| `canvases` | reading and opening other canvases |
| `external` | data from outside, and the web |
| `shell` | commands and files |
| `messages` | messages to other agent sessions |

A level is `allow`, `ask` or `deny`. `--grant KIND=LEVEL` sets one at the start, and it is kept with your settings, in `$XDG_CONFIG_HOME/gruve/canvas-permissions.json`, never beside a drawing. With `--no-file` nothing is read or kept. A file that cannot be read grants nothing beyond painting and is left as it is: the page says so, what you change lasts until the canvas ends, and saying **reset permissions** starts afresh and writes over the file.

```sh
gruve-canvas --grant paint=ask
```

With `ask`, one line appears above the words: *May the assistant paint on the canvas?* Say or type **yes**, **always**, **no** or **never** as your only words, or press Enter for yes, Shift and Enter for always, Escape for no. A yes is for that one call. "Always" and "never" are remembered for exactly that operation on exactly that thing: a yes to reading a file is none to writing it. The question shows all of what it is about; something too long to show is refused without asking. No answer within a minute is a no. Until you have answered, nothing is done and nothing is shown, not even a draft.

Words count as an answer two seconds after the question appeared, because dictated words arrive late and may be older than it; before that they go to the assistant. While the canvas is speaking, a no counts and a yes does not, since a microphone may be hearing the canvas itself: the page tells you to say it again. The same holds for **reset permissions**, and a "never" said then is a no for that one call and is not remembered. Enter answers only from the empty composer, and Enter and a click on yes only once the question has been there for a moment. "Stop" ends every open question with a no, and a yes that was given just before it is not carried out either.

**Where it is decided.** One function on the server, `authorize` in [`permissions.rs`](src/permissions.rs), decides about every call of a tool before anything is carried out ([`assistant/tools.rs`](src/assistant/tools.rs)). A page only shows the question and carries the answer back. Denying wins: a kind that is switched off is refused whatever was remembered, its tools are not even offered to the assistant, and a call that comes anyway is refused all the same.

**What NeoPi has to do with it.** Nothing, on purpose. NeoPi can restrict its own tools (`--tools a,b`), but a session started that way refuses the tools of its host, and painting is one. So NeoPi is always started without any tool of its own (`--no-tools`), whatever you grant, and everything the assistant can do is a tool that the canvas carries out after asking `authorize`. A grant never becomes a NeoPi flag.

NeoPi's own settings can still switch tools on that `--no-tools` leaves in, such as those for learning and memory. The canvas lays settings over them that switch these off, and does not rely on that: once NeoPi is ready it is asked which tools it has (`get_state`), and if there is one the canvas did not give it, or it does not say, the assistant is not started and the page says why.

**What this cannot promise.**
- So far only `paint` has tools. The other kinds are in the policy so that tools for them can be added; granting them changes nothing yet.
- `shell` can never be granted in part. Nothing confines a command once it runs: it can read files, reach the web and other sessions, and talk to the canvas itself. Allowing it means allowing everything.
- Looking at this canvas has no switch, because the canvas is part of every message the assistant gets.
- The canvas trusts every program on this machine that can reach its port. Such a program can answer the question as you would.
- In a live conversation the spoken answer goes to the live voice, not to the question. Use a key there.
- NeoPi's tools are checked when it starts, not again before every message. The canvas never changes NeoPi's settings while it runs.
- A tool that takes longer than a minute is told that nobody waits any more. Whether it stops is up to the tool.

## Design

**Surfaces and things.** The canvas holds surfaces. A surface is painted by one module and holds *things*: a card, a link, a series of numbers. Everything about addressing, checking, undo, storage and animation works on things and is shared by all modules.

**Every thing has a number.** The assistant names things by an id it chose. A person says the number on the screen: "move 3 below 7". The numbers stay with their things and are never reused, so pointing with a mouse is optional.

**One kind of change.** The assistant, a dragging hand and a script all send the same edits. A batch applies completely or not at all, and an error says what would have worked, because its reader is a model that will try again.

**A module is a function from things to shapes.** It declares its vocabulary and returns a display list ([`scene.rs`](src/scene.rs)). One painter in the browser animates from any list to the next, so a module needs no frontend code. Only scenes in space have a view of their own ([`space.js`](web/space.js)), which draws bodies with WebGL2. To add one, implement [`Module`](src/modules/mod.rs) and add it to `ALL`; the assistant's guide is generated from the declaration.

**Layout happens in Rust.** Text is measured with the font files the browser uses. The assistant can therefore know where everything is without a browser, and says what belongs together instead of computing coordinates.

**Things stay where they are.** New things are fitted in around the old ones. Only a person, or a request to tidy up, moves what has been placed.

**The assistant is a separate process.** NeoPi runs without its coding tools and speaks RPC over its standard input and output ([`assistant/`](src/assistant)). The canvas gives it its tools from a small list ([`assistant/tools.rs`](src/assistant/tools.rs)): `canvas_paint` takes edits, and `canvas_look` returns the canvas in words.

**You see it paint.** Tool calls arrive piece by piece, and each edit shows as soon as it has been written. Until the call is complete this is only a draft: it is not saved, cannot be undone, and disappears if the call turns out to be wrong or you say stop.

**You see what it talks about.** A thing lights up when the assistant mentions its name, its number or a word that only its name has. The page works this out itself ([`mentions.js`](web/mentions.js)), because only the page knows which word is being heard.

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

**`space`** is for things in three dimensions: how something is built, rooms, molecules, planets, geometry. The assistant puts simple solids together, by coordinates or by saying "on the table". Glass shows what is inside. Drag to turn the scene, or ask to see it from above.

![A windmill with a see-through tower](docs/space.png)

## In the viewport

Click something and say "this". Everything has a number while you type, so you can also say it. Dragging moves things or pans, scrolling zooms, and a double click brings everything into view. `Tab` goes to the next surface, `Ctrl+Z` undoes, `Escape` stops the assistant.

For scripts, `GET /guide` returns the vocabulary, `GET /look` the canvas in words, `POST /edit` applies edits, and `POST /say` speaks to the assistant. Edits that name no surface are for the one opened before them in the list, or else for the first in view. `bun test web` runs the page's tests.

The server listens on this machine only and refuses requests from other websites. The canvas is saved in `~/.local/share/gruve/canvas.json` after every change.

The fonts in `web/fonts` are Figtree, Newsreader and Patrick Hand, under the SIL Open Font License.
