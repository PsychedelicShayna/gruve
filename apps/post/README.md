# Post-processors

A post-processor is what happens to your words after you have said them. This is an editor for
them, and the small library they are written in.

    PYTHONPATH=core/python python3 -m gruve.apps.post

It opens with a folder of its own, `gruve-post-prototype/post` in your data folder, and never
reads or writes the folders of the GRUVE you dictate with. `--home FOLDER` keeps the files
somewhere else, `--open examples/fastest` opens one, and `--try "some text"` runs it once.

![A race of three models, after a run](shots/03-race-done.png)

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

So the earlier design that dropped the wires did not simplify the graph. It dropped the names, and
with them everything a graph can say that a list cannot: one result going to two places, two
results meeting, and what should happen when they meet.

The file above is the whole post-processor, and it is plain Python: a tuple of walrus bindings.
`heard` is the edge your words arrive on. `edge | node` does not call the node. It notes that the
node is fed by that edge and gives back the edge that leaves it, so running the tuple once draws
the graph. The canvas and the source are two views of this one file. A change on the canvas is
written into the tuple, and what you type in the tuple is drawn.

When it runs, each name holds an envelope, and the result reads as the same tuple with its values:

    (
        words := Just('so I think we should ship it today'),
        haiku := cancelled,
        luna  := Just('So I think we should ship it today.', model='openai/gpt-6-luna'),
        quick := Just('So I think we should ship it today.', model='openai/gpt-6-luna', winner='luna'),
        final := Just('So I think we should ship it today.', model='openai/gpt-6-luna', winner='luna'),
    )
    would paste 'So I think we should ship it today.'

## The words

Seven words are enough. Each old word is one of them.

| Before | Now |
| --- | --- |
| pipeline, filter, preset, timeline | **post-processor**: a folder with a `graph.py`, or one file |
| step, stage, script | **node**: a function that takes an envelope |
| text tools, the built-in filters | functions of the **prelude**, such as `tidy` and `replace` |
| a linked or nested pipeline | a **graph** used as a node, by its name |
| action, endpoint | a node that gives nothing back |
| Deliver, input method | the nodes `paste`, `type_out`, `copy`, `speak` |
| Raw words, Off | the post-processor `plain`: `heard | paste` |
| the system prompt of a pipeline | a file. `asset("system-prompt.md")` finds the nearest one upward |
| the model panel | `Model(...)`, a class of the library. Double-click it for its form |
| the `active-preset` link | one line in the file `in-use` |
| Gallery, Home | the folders, and the list of names in reach |
| what a node does when two things arrive | a **gate**, written around the edges that meet |

An **envelope** is what travels along an edge: `Just(text, …)` with whatever the nodes before
added, or `Nothing("why")`. After a Nothing, nothing runs. A node whose first parameter is called
`text` gets the text and gives text back. Any other node gets the envelope.

## Reading the canvas

![A decision with three ways out](shots/05-decision-routes.png)

- `heard` is the one way in. There is no fixed way out: `paste` is a node like any other, and a
  graph may end without one.
- A card shows the name its output is bound to, and under it the node as it is written.
- The stripe says what kind of thing it does: blue changes the text, violet asks a model, gold
  chooses the way, mint does something in the world, aqua is a graph inside, white is your Python.
- A gold badge where edges meet is the gate. Click it to choose another.
- A node with several outputs has one dot for each, with its name.
- After a run each node keeps what it gave under its card. A dashed gold border means cancelled.
  A faded node was not reached. A mint edge carried an envelope, a dashed one did not.

| Gate | What the node does as envelopes arrive |
| --- | --- |
| `each` | runs once for every envelope, side by side |
| `queue` | runs once for every envelope, one after the other |
| `first` | runs for the first one; later ones are ignored, their work goes on |
| `race` | runs for the first one and cancels the work behind the others |
| `prefer` | runs for the first edge in the list that brings something: a fallback |
| `gather` | waits for every edge, then runs once with all of them as `parts` |

Select an edge and the gate of the node it leads into is offered there too.

![An edge selected, a graph entered from the graph that uses it](shots/06-graph-inside.png)

A graph is a node. `sort_it_out` uses `fastest` by its name, as one card. Double-click it to go
inside and see what it did in the last run. Back returns.

## Folders

    post/
    ├── system-prompt.md     a prompt every post-processor below may use
    ├── house_style.py       nodes every post-processor below may use
    ├── quick.py             a post-processor in one file
    ├── in-use               one line: the post-processor dictation uses
    └── careful/
        ├── graph.py         its edges, one tuple
        └── second_look.py   a node only this one sees

The tree on the left is this folder and nothing else. A Python file that ends with a tuple is a
graph. Every other Python file gives nodes: its top-level functions. A name is looked for in the
file, then its folder, then each folder above, then the prelude. So a node or a prompt is shared by
moving its file one folder up, and nothing is imported. The examples come with GRUVE and cannot be
changed. "Duplicate to edit" copies one into your folder.

## Doing things

| | |
| --- | --- |
| Add a node | drag from a dot and let go, double-click the canvas, or press A. Type a name, or any Python that is a node |
| Wire | drag from a dot onto a node |
| Remove | select a node or an edge, press Delete |
| Go to a definition | double-click a node, or press Enter |
| Choose a model | double-click `Model(...)` in the source, or "Model…" on the node |
| Run | F5. Stop is the same key |
| Save typed source | Ctrl+S. Changes made on the canvas are saved at once |
| Undo, redo | Ctrl+Z, Ctrl+Shift+Z, for the canvas and the source together |
| Move the view | middle mouse button. Ctrl+wheel zooms, Ctrl+0 shows everything |

![Adding a node by typing](shots/08-add-a-node.png)
![The form of a Model](shots/09-model-form.png)

A run in the editor is a rehearsal. Models are stand-ins that wait about as long as the real ones
and tidy the text with a few rules. A paste, a spoken word or a logged line is only written down
as "would paste". A `judge` or `score` node can be told what to answer, so every way through a
graph can be tried on purpose.

If the source has a mistake, the canvas keeps the last graph that could be read and waits. Nothing
on it can be changed until the source is right again, and the file on disk is still the last text
you saved.

![A mistake in the source](shots/10-a-mistake.png)

## Without the window

    PYTHONPATH=core/python python3 -m gruve.shape.post run shape/post/examples/fastest --text "um so I think we should ship it"
    PYTHONPATH=core/python python3 -m gruve.shape.post compile shape/post/examples/sort_it_out

`compile` writes the whole post-processor as one Python file: the files of its nodes one after the
other, each graph as a function that returns its tuple, and the prompts it reads as text. "As one
file" in the editor shows the same.

## The parts

| | |
| --- | --- |
| `shape/post/envelope.py` | `Just`, `Nothing` |
| `shape/post/wiring.py` | nodes, edges, gates: running a tuple draws the graph |
| `shape/post/running.py` | runs a graph on one envelope, with cancelling |
| `shape/post/world.py` | `Model`, and the rehearsal that stands in for the world |
| `shape/post/prelude.py` | every name a post-processor has without importing |
| `shape/post/folders.py` | reads the folders, writes a changed tuple back, compiles |
| `apps/post/document.py` | one open graph file and every change a canvas can make to it |
| `apps/post/canvas.py`, `inspector.py`, `palette.py` | the canvas and what is selected on it |
| `apps/post/source.py` | the source editor and the form for `Model(...)` |
| `apps/post/files.py`, `library.py` | the folders and the names in reach |
| `apps/post/trying.py` | Try |
| `apps/post/window.py` | the window |

Tests:

    PYTHONPATH=core/python python3 core/python/run_tests.py shape/post apps/post

## What it does not do

- It is not connected to dictation. "Use for dictation" writes the file `in-use` of its own folder
  and nothing reads that yet. Outside a rehearsal a graph can paste once to standard output and
  cannot ask a model.
- No real model is ever asked. The waiting times of the stand-ins are guesses.
- The source editor is a plain one. It is not the Neovim editor of the Studio.
- Coconut is not read. `edge |> node` in Coconut means `node(edge)`, which already wires, but no
  `.coco` file was tried.
- A comment written inside the tuple is lost when the canvas rewrites the tuple. Everything outside
  the tuple is kept.
- Edges made by a loop or a helper function are drawn and run, but the canvas will not change them
  and says so. They are changed in the source.
- A file of nodes can use the prelude, but not the nodes of other files. A graph can use both.
- A change made to the folders by another program is noticed only after the next change made here.
