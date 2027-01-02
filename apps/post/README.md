# Post-processors

A post-processor is what happens to your words after you have said them. This is an editor for
them, the small library they are written in, and the two ways to use one: as a command, and in
GRUVE dictation.

    apps/post/gruve-post

It keeps your post-processors in a folder of its own, `gruve-post` in your data folder
(`~/.local/share/gruve-post`), and opens the one you changed last. `--home FOLDER` keeps them
somewhere else. The editor writes to GRUVE’s dictation folder only when you choose Write in “Use…”.

Open only folders of Python you trust. Drawing a graph evaluates its top-level code and looks up
shared Python in the same folder and its parents within the workspace. This happens before F5.
The "For real" switch controls model calls in built-in nodes. It does not sandbox your code.

![A post-processor after a run, with one node selected](shots/02-a-run.png)

## The idea

A node graph is not a picture that has to be turned into a program. It is a program already, of
the simplest kind there is: a list of names, each bound once.

    (
        words := heard | tidy,
        haiku := words | rewrite(Model("anthropic/claude-haiku-5-5")),
        luna  := words | rewrite(Model("openai/gpt-6-luna")),
        quick := race(haiku, luna) | name_the_winner,
        final := prefer(quick, words) | paste,
    )

- A **node** is one use of a function. `tidy` is a node.
- An **edge** is one use of a name. `words` is used twice, so two edges leave it.
- A row of steps is the special case where every name is used once.

This is plain Python: a tuple of walrus bindings. `heard` is the edge your words arrive on.
`edge | node` does not call the node. It notes that the node is fed by that edge and gives back the
edge that leaves it, so running the tuple once draws the graph. The canvas and the source are two
views of the one file. A change on the canvas is written into the tuple, and what you type in the
tuple is drawn.

An **envelope** is what travels along an edge: `Just(text, …)` with whatever the nodes before
added, or `Nothing("why")`. After a Nothing, nothing runs. A node whose first parameter is called
`text` gets the text and gives text back. Any other node gets the envelope.

## One rule for files

**A post-processor is one Python file.** Its own functions are written above its tuple, and its
name is the name of the file. A folder is only a folder.

    ~/.local/share/gruve-post/
    ├── notes.py             a post-processor
    ├── cleanup.py           another one. `cleanup` is a node in every graph beside or below it
    ├── house_style.py       no tuple: its functions are nodes for the graphs beside or below it
    ├── prompt.md            text. A graph beside or below reads it with asset("prompt.md")
    └── work/
        └── tickets.py       sees everything above it

The tree on the left shows this folder and nothing else. A name is looked for in the file, then
in its folder, then in each folder above, then in the library. Nothing is imported, and there is
no file that says which post-processor is "in use": a post-processor is used by naming its file.

A file that cannot be read, such as one saved half-written, holds up only the post-processors that
use a name from it. The others say so in a line above the canvas, and run.

## The window

    files │ graph           │ source
          │                 │
          │ try             │ the code of the selected node, if it is written elsewhere

- Select a node, and the line that places it and the function it runs are marked in the source.
  Put the cursor on a line of the source, and its node is selected.
- If the code of the node is not in this file, it shows under the source without being asked for.
  For a node of the library, "Change a copy" writes that code into your file, where it is yours.
  For a node of another file, "Open" goes there.
- The edge under the pointer shows a plus. A click on it puts a node into the edge, and what is
  behind makes room.
- Right-click does the rest. On the canvas it adds a node. On an edge it puts a node there or
  deletes the edge. On a node it adds after it, renames, chooses the model, sets what a decision
  answers in a test, or deletes.
- "New Python node" writes a function above the tuple and puts the cursor in it.

![The menu of an edge](shots/03-menu.png)

Nothing is written to disk until you save. Ctrl+S saves every changed file, and closing asks about
what is not saved. The saved file is what the command and dictation run. Renaming or moving a file
in the tree is not a save: what was not saved stays not saved, under the new name.

The files are plain files, and another editor may change them. When the window comes to the front
it reads the folder again. A file with no changes here is shown as it now is. A file that was
changed both here and there is left alone, and Save asks which of the two to keep. If a file
disappears while you have unsaved changes, its draft stays open. Save asks before recreating it.

## From nothing to a post-processor in use

1. Start `apps/post/gruve-post`. An empty folder shows one button.

   ![An empty folder](shots/01-empty.png)

2. "New post-processor", and a name. You get `pasted := heard | paste`: what you say is pasted.
3. Click the plus on the line between the two and choose a node, or type a name for a new
   function and write it.
4. Type something into SAID and press F5. Each node shows what it gave.
5. Ctrl+S.
6. "Use…" shows the command that runs the file and writes the files for dictation.

## Trying it: a test, or for real

A run is a **test** unless "For real" is ticked. In a test, models are stand-ins that tidy the
text with a few rules, and `paste`, `log`, `notify` and `command` are only written down as "would
paste". A `judge` or `score` node can be told what to answer, so every way through a graph can be
tried on purpose. Your own Python and `through(...)` run in a test too.

**For real**, programs run, lines are logged, and models are asked if this GRUVE can ask them.
What is pasted is shown in the box and goes nowhere else: putting text into another program is
what dictation does.

A run is of this file as the source shows it, saved or not. Other files it takes names from are
read as they were last saved, and the run says so if one of them has changes that are not.

If the source has a mistake, the canvas keeps the last graph that could be read, behind a veil,
and waits. The file on disk is still the last text you saved.

## Using it

**As a command.** Text goes in on standard input, and what the post-processor pastes comes out.

    printf '%s' 'um so the groove build is ready' | apps/post/gruve-post run ~/.local/share/gruve-post/notes.py

| | |
| --- | --- |
| `--text "…"` | the text, instead of standard input |
| `--test` | a test: prints what every node gave and what it would paste |
| `--trace` | what every node gave, on standard error |
| `--home FOLDER` | for a file in a folder below your home that uses names from above |

It ends with 0 if something was pasted or nothing failed, with 1 if a node failed and nothing was
pasted, and with 2 if the file cannot be run. Standard output carries only what is pasted. What a
node prints goes to standard error.

**In GRUVE dictation.** “Use…” suggests the last destination or your installed GRUVE folder
if it exists. The Write button adds two small files there, `NAME.post.py` and `NAME.editor.py`.
Your active choice stays the same until you change it. GRUVE then offers `NAME` like any
other post-processor. Each dictation runs your file as it is saved, GRUVE pastes what it pastes,
and a model is asked by GRUVE itself, with its keys. Nothing of the installed GRUVE is changed, and
deleting the two files undoes it. `gruve-post use FILE FOLDER` does the same without the window.

The two files name your file by its path. If you rename, move or delete it, the editor says which
files dictation still has. Write them again with "Use…". A name that dictation already runs is not
given to another post-processor of the same name while the first one is still there.

## The nodes that come with it

| | |
| --- | --- |
| Text | `tidy` `strip_fillers` `sentences` `replace` `prefix` `suffix` `lower` `upper`, and `through("fmt", "-w", "72")`, which sends the text through a program |
| Models | `rewrite(Model(…))` `ask("…")` |
| Decisions | `judge("…", ("yes", "no"))` has one output for each answer. `score` `when` `branch` `best` |
| Doing something | `paste` `log` `notify` `command` |
| For writing nodes | `node` `outputs` `compose` `same` `tap` `asset` `now` |

`Model(…)` is a class of the library. "Choose the model…" on a node, or a double-click on
`Model(` in the source, opens its form.

![The form of a Model](shots/04-model.png)

A post-processor is a node too. `tickets` may use `cleanup` by its name, as one card. "Go inside"
shows what it did in the last run, and Back returns. As a node it does all that it does, pasting
included, and gives what its last node gives, or the node chosen with "Used as a node, the graph
gives this". If both graphs call `paste`, GRUVE joins the two results without a separator.
In the test pane, hover over **WOULD JOIN 2 PASTES** to find the steps involved. If you want
only the final result, remove `paste` from the inner graph and let the outer graph deliver it.

Where edges meet, a **gate** says what the node does. It is written around the edges, and shown as
a gold badge. Click the badge to choose another.

| Gate | What the node does as envelopes arrive |
| --- | --- |
| `each` | runs once for every envelope, side by side |
| `queue` | runs once for every envelope, one after the other |
| `first` | runs for the first one; later ones are ignored, their work goes on |
| `race` | runs for the first one and cancels the work behind the others |
| `prefer` | runs for the first edge in the list that brings something: a fallback |
| `gather` | waits for every edge, then runs once with all of them as `parts` |

## Reading the canvas

- `heard` is the one way in. There is no fixed way out: `paste` is a node like any other.
- A card shows the name its output is bound to, and under it the node as it is written.
- The stripe says what kind of thing it does: blue changes the text, violet asks a model, gold
  chooses the way, mint does something in the world, aqua is a post-processor inside, white is
  your Python.
- After a run each node keeps what it gave under its card. Red failed. A dashed gold border means
  cancelled. A faded node was not reached. A mint edge carried an envelope, a dashed one did not.

## Keys

| | |
| --- | --- |
| F5, Ctrl+Enter | run, and stop |
| Ctrl+S | save every changed file |
| Ctrl+Z, Ctrl+Shift+Z | undo and redo, for the canvas and the source together |
| Ctrl+N | new post-processor |
| A or Tab | add a node after the selected one, or into the selected edge |
| F2 | rename what the selected node gives; in the file tree, rename the file |
| Enter, or a double-click on a node | go to its code |
| Delete | remove the selected node or edge. A node in a row leaves no gap |
| Ctrl+wheel, Ctrl+0 | zoom, and show the whole graph. The middle mouse button moves the view |
| Alt+Left | back out of a post-processor that was entered |

## The parts

| | |
| --- | --- |
| `shape/post/envelope.py` | `Just`, `Nothing` |
| `shape/post/wiring.py` | nodes, edges, gates: running a tuple draws the graph |
| `shape/post/running.py` | runs a graph on one envelope, with cancelling |
| `shape/post/world.py` | `Model`, the test world and the real one |
| `shape/post/prelude.py` | every name a post-processor has without importing |
| `shape/post/folders.py` | reads the folder, writes a changed tuple back |
| `shape/post/daily.py`, `__main__.py` | the command, and the two files for dictation |
| `shape/post/examples/` | five post-processors that "New from an example" copies in |
| `apps/post/document.py` | one open post-processor and every change a canvas can make to it |
| `apps/post/canvas.py`, `palette.py` | the canvas, and the list for finding a node |
| `apps/post/source.py` | the source editor and the form for `Model(...)` |
| `apps/post/files.py` | the folder |
| `apps/post/trying.py` | Try |
| `apps/post/using.py` | Use |
| `apps/post/window.py` | the window |

Tests:

    PYTHONPATH=core/python python3 core/python/run_tests.py shape/post apps/post

## What it does not do

- On its own, this branch cannot ask a model: its GRUVE has no client for text models. "For real"
  in the editor and the command then fail at the model node, and a `prefer` fallback still pastes.
  Under GRUVE dictation the model is asked through `gruve.post.models`.
- The two files for dictation name this checkout as the place of the library. Move the checkout
  and they have to be written again.
- GRUVE's own list of the providers a post-processor sends to stays empty for one that runs
  through these two files. It does not see which models your graph asks.
- A value is named after its node. If that name is taken, as it is for a function of the same
  file, it gets a number: `fix_names_1`. F2 renames it.
- The source editor is a plain one. It is not the Neovim editor of the Studio.
- If the wiring contains comments or shares a line with a preceding statement, edit it in Source.
  Move the comments above the tuple and start the tuple on a fresh line to make it editable on the canvas.
- Edges made by a loop, a helper function or a condition are drawn and run, but the canvas will
  not change such a graph and says which line stops it. It is changed in the source.
- A file of nodes can use the library, but not the nodes of other files. A graph can use both.
- A `judge` that loses a race is still waited for: the decisions client cannot be interrupted.
  `rewrite`, `ask` and `score` are given up at once.
