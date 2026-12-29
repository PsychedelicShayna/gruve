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

Some words act at once, without the assistant, when they are all you say: *stop*, *undo*, *redo*, *numbers*, *hide numbers*, *show everything*, *light*, *dark*, *voice on*, *voice off*, *talk to me*, *hang up*, *settings*, and the few about the model below.

## Settings

The glyph beside the words, `Ctrl+,` or the word *settings* opens a sheet. It is folded: every part is one row with its name and a line that says how it stands, a click on the row opens it, and opening one closes the other, so the sheet stays short. *Canvas* has a large row for each thing the page does that has no button, such as drawing a link, exporting, the laser pointer or Home; *Runtime* has everything the command line sets. Opened by the glyph or the word, the sheet leaves the focus in the words, so you can go on dictating; opened by the key, the focus is inside. The up and down arrows go from row to row, from the empty words too, `Enter` or `Space` opens and closes a row, `Tab` goes round the controls of the open part and the arrows go through a row of choices. `Escape` or *close settings* closes it. A click anywhere but in a field of the sheet asks for what was typed there and gives the focus back to the words.

The model, how long it thinks, the voice and the port are kept for the next start in `$XDG_CONFIG_HOME/gruve/canvas-settings.json`. An option on the command line comes before what is kept, for that run, and the sheet says so. Where the canvas is saved, which assistant runs and where the page comes from are only ever set on the command line; the sheet shows them with the option that sets them, and a click on it copies the command line. With `--no-file` nothing is kept, the settings neither. Several canvases share the one file, and each changes only the setting it was asked to; of two changes made in the same instant, the later one is kept. A saved port that cannot be used does not keep the canvas from starting: it says so and listens on the usual one.

**Model.** The sheet's Model part offers a short list and nothing else: GPT-6.3 Astra, GPT-6.2 Sol, GPT-6.1 Terra and GPT-6 Luna, and Claude Sonnet 5.6, Opus 5.6, Opus 5.5, Haiku 5.5 and Fable 5.2; of these only what the account lists, and of the faster or longer servings (fast, ultra-fast, 900K) only those it has for that model. One click changes the running conversation: the request under way ends on the old model, the next one uses the new. The filled choice moves when NeoPi has confirmed it, a line says what runs now, and the choice is kept for the next start. Another model starts at its usual thinking, low for OpenAI and medium for Claude, and at its standard serving. The same works in words, when they are all you say: *use Sol*, *switch to Opus*, *use Claude*, *use Terra fast*, *think harder*, *think less*, *think high*, *fast mode*, *fast mode off*, *which model*. *Fast mode* and *fast mode off* keep the 900K context if that is what runs. `--model` and `--thinking` still decide what a run starts with; a choice made during it holds for that run. If the assistant has to start again within the run, it starts with that choice; while it is not running, a choice is kept for when it starts. ([`src/assistant/models.rs`](src/assistant/models.rs), [`web/models.js`](web/models.js))

Other parts of the page add their own sections, rows of *Canvas* and dock buttons through [`web/controls.js`](web/controls.js), and their own settings through [`src/settings.rs`](src/settings.rs).

## Voice

```sh
gruve-canvas --voice phonon      # GRUVE's own voice
```

The canvas then says what the assistant writes, sentence by sentence. It sounds in the page you used last. The words brighten as they are said, and whatever they mention lights up on the canvas. Saying something, *stop* or `Escape` silences it at once. A browser allows sound only after a key or a click in the page.

![A bar glows while the voice names its day](docs/voice.png)

**Out.** `--voice` takes any program that follows a small protocol ([`voice/`](src/voice/mod.rs)): it reads a sentence per line and answers with samples, and never plays anything itself. The canvas runs its own copy and leaves GRUVE's running speech services alone. `phonon` stands for `bnuuy-phonon` with its model in `~/.local/share/bnuuy-tts`. A script that starts an engine has to `exec` it. Kokoro does not mark the end of a sentence in its output and needs an adapter first.

**In.** Unless you [talk live](#talking-live), the canvas does not listen to a microphone. Dictate into the page with any program: words that arrive all at once and end in a space, as GRUVE's dictation writes them, are sent after a short pause without a key press. A line burns down meanwhile, and any change or key stops it. Typed words wait for `Enter`, and so do corrections. A program that types instead of pasting cannot be told from quick fingers in a word of up to three letters, so that waits, too. A program can also send words directly, with `POST /say {"text": "…"}`.

## Talking live

Click the microphone in the dock beside the words, press `Ctrl+Space` or say *talk to me*, and you can just talk, without sending anything. A second voice, NeoPi's live voice, listens and answers right away. It hands what there is to do to the assistant and tells you what comes of it. You can interrupt it. The button says where the conversation is: *Connecting* while the voice is being reached, *Listening* and filled for as long as the microphone is open, when it also swells with your voice, and *Ended* for a moment afterwards. Another click, *hang up*, *mute* or *stop listening* closes the microphone. The part *Voice* of the settings shows the same, together with whether answers are read aloud and by which engine.

Two models take part in a conversation: the live voice speaks and listens, and the assistant's model does the work. *Voice* names both and has a row that opens *Model*, where the working one is chosen. It can be changed while you talk, there or with the same words as otherwise (*use Sol*, *think harder*), and the conversation stays open: the canvas carries the words out, and an idle assistant does not answer them. If the assistant is in the middle of an answer, that work goes on and the change is made beside it; the live voice may then still pass the words on to it. The live voice itself cannot be changed during a conversation, and not from the canvas.

The loudspeaker in the dock mutes what you hear in this window, the reading voice and the live voice, and nothing else: the words are still written, a conversation stays open and the microphone keeps listening. The browser remembers it. The word *mute* does more: it ends a live conversation, or turns reading aloud off when there is none. *Unmute* and *voice on* bring the sound back either way.

![The board fills while the live voice speaks](docs/live.png)

It needs a NeoPi with `live_connect` and an account that has a live voice. That voice, and who it is, are set in NeoPi (`live.voice`, `live.persona`). What the microphone hears goes from the browser straight to the voice service that NeoPi uses, and not through the canvas. A page has to be opened as `127.0.0.1` or `localhost`, or browsers refuse the microphone. Only one page can talk at a time, and `--voice` is silent meanwhile.

Clicking something and saying "this" works here, too. The words then reach the assistant without what you point at and what changed. So it is told when it looks at the canvas, or, if it tries to change something without looking, its first attempt is refused with that information.

## What the assistant may do

Out of the box the assistant looks at this canvas and paints on it, asks before it takes a picture of it, and does nothing else. What more it may do is yours to set, one level for each kind of thing:

| Kind | What it covers |
| --- | --- |
| `paint` | changing this canvas |
| `canvases` | reading and opening other canvases |
| `external` | data from outside, and the web |
| `shell` | commands and files |
| `messages` | messages to other agent sessions |
| `pictures` | pictures of this canvas for the assistant |
| `export` | a picture of this canvas for you: on your clipboard, or as a file in your downloads |

A level is `allow`, `ask` or `deny`. `--grant KIND=LEVEL` sets one at the start, and it is kept with your settings, in `$XDG_CONFIG_HOME/gruve/canvas-permissions.json`, never beside a drawing. With `--no-file` nothing is read or kept. A file that cannot be read grants nothing beyond painting and is left as it is: the page says so, what you change lasts until the canvas ends, and saying **reset permissions** starts afresh and writes over the file.

```sh
gruve-canvas --grant paint=ask
```

**In the settings.** The sheet has a part called Permissions, with a line for each kind that a tool of the assistant needs and three choices beside it: Ask, Allow, Never. A kind without a tool has no line, so there is nothing to grant that does not exist yet. For `shell` the sheet offers only Ask and Never, and Allow as well while that already holds; the sheet does not offer to allow all of it, which `--grant shell=allow` does. Under the lines stand the answers that were remembered, such as *always: paint on the canvas*, each with Forget. While the saved file cannot be read, the part says why and offers Reset permissions, which does what the spoken words do. While the canvas is not running, the part offers nothing. The sheet shows what the server says and nothing else: a choice shows as made when the server has made it.

With `ask`, one line appears above the words: *May the assistant paint on the canvas?* Say or type **yes**, **always**, **no** or **never** as your only words, or press Enter for yes, Shift and Enter for always, Escape for no. A yes is for that one call. "Always" and "never" are remembered for exactly that operation on exactly that thing: a yes to reading a file is none to writing it. The question shows all of what it is about; something too long to show is refused without asking. No answer within a minute is a no. Until you have answered, nothing is done and nothing is shown, not even a draft.

Words answer only the question that was on the screen when they began. The page sends its number along (`question` in `say`), and words that began before the question appeared, or under an earlier one, go to the assistant as ordinary words. So do words from `POST /say` that name no question. They also count only two seconds after the question appeared, because dictated words arrive late; before that they go to the assistant. While the canvas is speaking, a no counts and a yes does not, since a microphone may be hearing the canvas itself: the page tells you to say it again. The same holds for **reset permissions**, and a "never" said then is a no for that one call and is not remembered. Enter answers only from the empty composer, and Enter and a click on yes only once the question has been there for a moment. "Stop" ends every open question with a no, and a yes that was given just before it is not carried out either.

**Where it is decided.** One function on the server, `authorize` in [`permissions.rs`](src/permissions.rs), decides about every call of a tool before anything is carried out ([`assistant/tools.rs`](src/assistant/tools.rs)). A page only shows the question and carries the answer back. Denying wins: a kind that is switched off is refused whatever was remembered, its tools are not even offered to the assistant, and a call that comes anyway is refused all the same.

**What NeoPi has to do with it.** Nothing, on purpose. NeoPi can restrict its own tools (`--tools a,b`), but a session started that way refuses the tools of its host, and painting is one. So NeoPi is always started without any tool of its own (`--no-tools`), whatever you grant, and everything the assistant can do is a tool that the canvas carries out after asking `authorize`. A grant never becomes a NeoPi flag.

NeoPi's own settings can still switch tools on that `--no-tools` leaves in, such as those for learning and memory. The canvas lays settings over them that switch these off, and does not rely on that: once NeoPi is ready it is asked which tools it has (`get_state`), and if there is one the canvas did not give it, or it does not say, the assistant is not started and the page says why.

**What this cannot promise.**
- So far only `paint`, `pictures` and `export` have tools. The other kinds are in the policy so that tools for them can be added; granting them changes nothing yet.
- `shell` can never be granted in part. Nothing confines a command once it runs: it can read files, reach the web and other sessions, and talk to the canvas itself. Allowing it means allowing everything.
- Looking at this canvas has no switch, because the canvas is part of every message the assistant gets.
- The canvas trusts every program on this machine that can reach its port. Such a program can answer the question as you would, and change a grant as the settings do.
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

**The assistant is a separate process.** NeoPi runs without its coding tools and speaks RPC over its standard input and output ([`assistant/`](src/assistant)). The canvas gives it its tools from a small list ([`assistant/tools.rs`](src/assistant/tools.rs)): `canvas_paint` takes edits, and `canvas_look` returns the canvas in words. `canvas_measure` gives exact places from the layout the server computes ([`measure.rs`](src/measure.rs)): where each thing is drawn, which movable things overlap or stand closer than a gap, how far one has to go to be clear, and what of it the person has in view. `canvas_picture` gives a picture of a surface, a region, some things or the person's view ([`assistant/eyes.rs`](src/assistant/eyes.rs)). The server cannot draw, so it sends the scene to the window whose person last spoke or typed, which draws it off-screen in its own theme and sends back a PNG. With no window open, or none that answers within six seconds, the assistant is told at once that there is no picture and is pointed to the numbers. A picture is refused unless it is a PNG of the size asked for, from the window that was asked, for the canvas that is still open.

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
gruve-canvas --feed 'demo=bun feeds/played.js feeds/fixtures/standup.jsonl' --grant messages=ask
```

`--feed 'NAME=PROGRAM ARGUMENTS'` starts a program that prints one message per line and shows them as the feed `NAME`; give it more than once for more feeds. With a feed the canvas is kept in a folder of its own, `feeds/canvas.json` beside your everyday file, with its own other canvases, so no chat comes to be painted on an everyday one. Say "open the demo chat beside the board" and a page of six rows appears, each with its number written large on it. Beside a board the things there have numbers too, so the rows are written and said as "row one" to "row six", and a bare number means a thing on the board. The page never moves by itself: a line at its top says how much is kept and how many are newer. "Latest", "earlier" and "open row three" turn it. "Put row two and row four on the board" copies those rows to the kanban in view as tasks, each with a line that says who wrote it and when; you can also click a row and say "put this on the board". The assistant says what happened in a sentence, also when nothing was copied and why.

Copying is decided like everything else the assistant does: it takes the grant for `messages`, which is off out of the box, and painting has to be allowed. With `messages=ask` you are asked for each copy until you say always. Turning a page shows the assistant nothing and needs no grant.

Nothing of a feed is saved, undone or told to the assistant, which learns only that a chat is there and which row you point at. That changes for a row when you copy it: a copied row is a task like any other, saved with the canvas and read by the assistant from then on.

The programs are in [`feeds/`](feeds/README.md): a played file, the answers of one NeoPi session, a Telegram bot and an IRC channel, each a single file that needs only [bun](https://bun.sh) and one small helper they share, and how to write one of your own.

## Pages: an experiment, off by default

A page is a web page as a thing on a board: a tile with a name that you can open, use by hand and cover. It is switched on only by starting the canvas with a browser and at least one page. Without that nothing of it exists: the guide does not name the kind, a new tile is refused, and a tile in a file that was saved with the switch on is drawn as a blank frame that says "not connected".

```sh
gruve-canvas --no-file --browser /path/to/chrome --page docs=https://docs.example/start
```

`--browser PROGRAM` is a Chromium-based browser. The canvas starts it itself when a page is first opened: without a window, without sound, on a new empty folder that is removed when the canvas ends, and reachable only over a pipe that the canvas holds. It is never your everyday browser or its profile, so no sign-in exists there and none survives: this is for pages that need none. `--page NAME=URL` names a page, at most two; origins it may also visit follow after commas (`docs=https://docs.example/start,https://cdn.example`). With the switch on, the canvas refuses to keep its drawing in the everyday file: name a `--file` for the trial or pass `--no-file`.

The canvas prints its address with a code behind `#`. Only a window opened with that address shows pages or uses them; the code is taken out of the address at once. The code holds for as long as that canvas runs and lets in every window that comes with it; the address also works in a tab that shows the canvas already. Any other window, `/edit` and `/say` can place a tile (`{"kind":"page","id":"p","name":"docs"}`), move it and cover it, and nothing more. The assistant learns that a page called `docs` is there and never what it shows.

- **Covered is the rule.** Every tile starts covered, also after a reload or a new window. The page itself is first loaded when you open it.
- **Use it.** Double-click anywhere on the tile, or say or type *use the page docs*. The page fills the window, laid out 960 points wide so that its own targets are about twice their size. Pointer, wheel and every key but `Escape` go to the page and not to the board, and so does text that arrives whole, as dictated words do.
- **Let go.** `Escape`, or the word *done*. The tile is back in its place with a still picture and the time it was taken; it says *changed* when the page's title has changed since. While you use a page, *go back* and *reload* said in a live conversation of that window do that to the page; at any other time these three are ordinary words for the assistant. *Done* and *hide the pages* also work when a dictation program writes them into the page: they are ways out then, and are not typed.
- **Cover.** `Escape` once more covers every page, in the window first and then for everyone. *Hide the pages* does the same from anywhere, also through `/say`. A page is also covered when its last tile is removed and when another canvas is opened, so a new tile and another canvas start covered.
- **Kept on its way.** A link or a redirect to an origin that was not listed fails, and the tile says so. New windows are closed, downloads and permissions are denied. A click with the middle button is not passed on, and a click with Control, Meta or Shift held counts as a plain one, because those open a link in a tab of its own. A page whose tab stops working, or that can no longer be kept on its way, is closed and says *stopped*; opening it again starts it afresh.

What a page shows is never part of the canvas. It is drawn in an element above it and travels on a socket of its own, so it is in no saved file, no export, no picture the assistant can order and not in what the assistant reads. The latest still is kept in memory only and dropped when the page is covered.

Left out on purpose: sign-in and a kept profile, reading a page's text, anything a model does in a page, uploads and the clipboard. A site can tell that this browser is led by a program. Why it is built this way is in [the decision](../../docs/adr/0003-pages-in-a-private-browser.md).

## Canvas groups: an experiment, off by default

A group is a name for some of your canvases, such as *Budget* or *Travel*. A canvas can be in several groups, and a group changes no canvas: deleting one deletes nothing but the name. It is switched on only by starting the canvas with `--groups`, and without that nothing of it exists: no route, no tool, no sentence that acts at once, and Home and the switcher are as they always were.

```sh
gruve-canvas --groups --grant canvases=ask
```

**In Home** the canvases stand under their groups, in the order the groups were made, and those in no group under *Ungrouped*. A canvas keeps the number it has everywhere. A click on a tile, or an arrow key while nothing is typed, chooses it: a line of chips appears with *Open*, one chip for every group, filled when the canvas is in it, and *New group*. A chip puts the canvas into its group or takes it out. *New group* writes *new canvas group* into the words for you to finish with a name, and the chosen canvas goes into the group once it is there. `Enter`, *Open* or a second click opens the chosen canvas; a digit and *open three* open at once as before.

**In the switcher** a line of names stands above the other canvases: *All*, then each group. A click, or the left and right arrows while nothing is typed, shows only the canvases of one group, numbered as shown.

**Two sentences act at once**, when they are all you say: *add this canvas to group Budget* and *new canvas group Travel*. Everything else about groups is said to the assistant.

**The assistant**, with the grant for `canvases` and only then, lists your canvases with their groups (`canvas_list`, also for one group), reads another canvas in words without opening it (`canvas_read`), keeps the groups (`canvas_organize`), and copies or moves a surface, or some things of one, between the open canvas and another (`canvas_transfer`). What crosses arrives as a new surface. A move copies first, checks that everything asked for arrived and that the other side is saved, and only then takes away the original; it is refused if taking away would remove something that did not cross. Bringing something to the open canvas also needs painting to be allowed. Being in a group grants nothing: each canvas is asked about by itself. A chat never crosses, and the assistant is told of one only that it is there. There is no undo across canvases: ask the assistant to move the thing back. So that an undo cannot leave something on neither canvas, what a move brought to the open canvas is not taken away by undo, and the steps before it can no longer be undone.

The groups are kept in `canvases/_groups.json` beside your canvases, a name no canvas can have. Two canvases that run beside the same files change it one after the other. A file that cannot be read is left as it is, and nothing is changed until it is put right. With `--no-file` there are no groups. For scripts, `GET /groups` lists them and `POST /groups` takes one change, such as `{"do":"add","group":"Budget","canvas":"main"}`.

## In the viewport

Click something and say "this". Everything has a number while you type, so you can also say it. Dragging moves things or pans. What you have clicked can be taken: with several things clicked, dragging one of them moves them all; a clicked group moves with everything in it, and a clicked kanban column goes to the slot you drop it in, with its tasks. A card, note or frame dropped inside a group joins it. A clicked box, oval or picture of a sketch, or a frame on a board, shows a dot at its lower right corner, and dragging the dot changes the size; a picture keeps its shape. Each of these is one step for `Ctrl+Z`. Scrolling zooms, and a double click brings everything into view, or opens what an embed shows. `Tab` goes to the next surface, `Ctrl+Z` undoes, `Escape` stops the assistant. On a board, `Alt+L` or the word "connect" lets you draw a link yourself: drag from one thing to another, or click the first and then the second. `Escape`, `Alt+L` again or "connect off" leaves, and that `Escape` does nothing else.

Say or type *export*, or press `Ctrl+E`, and choose with a number, a click or a word what the surface in view becomes: a picture in 1080p (1920 × 1080), 2K (2560 × 1440) or 4K (3840 × 2160), a web page, or a vector drawing. *Export 4K*, *export HTML* and *export SVG* do it right away. A flat surface is painted whole for the size of the picture and not copied from the window, so it does not matter where the camera is. The web page is one file with its fonts inside and no script: it looks like the canvas and does nothing. Flat surfaces become real shapes in the web page and the SVG. A surface in three dimensions is the picture its renderer makes, also inside those two, and it is seen as you have turned it. Pictures on a surface are in every export: the web page and the SVG carry their bytes, so they need nothing from the canvas.

Right-click a thing for a picture of it: *Copy as a picture* or *Save as a picture*, by a click or with `1` and `2`. The menu opens with the first row under the pointer, or wholly above it where there is no room below. Click a few things first and the menu on one of them, or on empty canvas, is about all of them. A column brings its tasks, a group its members, an embed what it shows, and a link comes along when both of its ends are in the picture. The things need not be in view. The assistant can do the same by number, as in *save a picture of cards two and three*, and the canvas asks you first. If the browser does not let the picture onto the clipboard, one line offers Enter to copy it.

Drop a picture on a board or a sketch, or paste one, and it becomes a thing like any other, with a number and a place. PNG, JPEG, WebP and GIF are taken, up to 12 MB each, and told by their bytes; anything else is refused, SVG too, because it can carry script. The assistant can show a picture again or move and size it, but it cannot bring one in.

For scripts, `GET /guide` returns the vocabulary, `GET /look` the canvas in words, `GET /session` the assistant's model and what else it offers, `POST /edit` applies edits, and `POST /say` speaks to the assistant. `GET /measure?surface=&things=a,3&gap=` gives what `canvas_measure` answers, and `GET /picture?surface=&things=&region=x,y,w,h&view=1&width=` a picture as JSON with the PNG in base64, drawn by an open window. Edits that name no surface are for the one opened before them in the list, or else for the first in view. `bun test web` runs the page's tests.

## Several canvases

Say *home*, or press `Home` while nothing is typed, to see every canvas you have: the one changed last first, each with a small picture, its title, when it changed and which kinds of surfaces it holds. Every canvas has a number. While Home shows, say *open three*, press `3`, or click anywhere on its tile; *open canvas three* works from anywhere. *New canvas* makes an empty one. `Escape` or *close home* goes back. Home comes up by itself when the page loads, there are several canvases, and nobody has chosen one since the canvas was started. Until then the canvas that was changed last is open, or with `--file PATH` the one in that file. Going on with the open canvas, by speaking to the assistant for example, is a choice of it, and Home steps aside.

**Finding the way.** Say *back* to return to what was in view before: another surface, or another canvas if that is where you were. *Forward* undoes that, as in a browser. `Alt+Left` and `Alt+Right` do the same while nothing is typed. A surface that was only passed on the way to another is no stop. *Go to two* or *surface two* shows the second surface of the open canvas.

Say *switcher*, or press `Alt+Down`, for a list under the title of where you can go from here: back, every surface of this canvas, and the canvases used last. Surfaces and canvases have one run of numbers. While it shows, say *open two*, press `2`, move with the arrows and take a row with `Enter`, or click anywhere on a row. `Escape` or *close switcher* puts it away, and so does going anywhere. The trail is kept while the canvas runs and is not saved.

With the grant for canvases, the assistant has two tools of its own: `canvas_list` names your canvases, and `canvas_open` opens one for you. After it opened one, it paints nothing more in that answer: your words were said to the canvas that was put away, so it tells you that the other one is open and waits for what you say next. For scripts, `POST /go/back` and `POST /go/forward` step along the trail, and stage messages name the nearest place each way in `trail`.

One canvas is open at a time, in every window. Opening another puts away the undo history of the one before. The conversation with the assistant goes on, and the assistant is told which canvas it now sees. A canvas does not remember its own conversation.

The canvas you always had is saved in `~/.local/share/gruve/canvas.json` after every change, in the format it always had. Further canvases are files in the folder `canvases` beside it, one each, in the same format with an `id` added, so each can be copied or given to `--file` by itself. With `--file PATH` that folder is beside `PATH`. With `--no-file` there is one canvas and nothing is kept. Pictures are not part of those files: they are kept beside each in a folder called like the file with `.assets` added (`canvas.json.assets`), each as a file named by the SHA-256 of its bytes, and a thing names its picture by that hash. A canvas shows the pictures beside its own file.

For scripts, `GET /canvases` lists them, `POST /canvases` makes one and opens it, and `POST /canvases/{id}/open` opens one. `/edit` and `/look` are about the canvas that is open. Stage messages on `/live` name it in `doc` and count up in `rev`. A page may send `doc` with what it does, and is refused if another canvas was opened since. `POST /assets` takes the bytes of a picture for the open canvas and answers with its hash, `GET /assets/HASH` gives them back.

The server listens on this machine only and refuses requests from other websites.

The fonts in `web/fonts` are Figtree, Newsreader and Patrick Hand, under the SIL Open Font License.
