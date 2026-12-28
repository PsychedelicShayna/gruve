# Post-processors as functions and wires

A post-processor gets the words that you dictate and decides what is pasted. Here it is an ordinary Python file. Functions do the work, and one function under `@graph` says which of them gets which words. The editor draws that function, and you can change it in the drawing or in the source. Both are the same text.

![A dictated note goes into a file and into a notification, and nothing is pasted](docs/editor.png)

```sh
nodes/gruve-nodes              # your own folder, ~/.local/share/gruve-nodes
nodes/gruve-nodes --home DIR   # another one
```

The folder starts empty. The post-processors that GRUVE already has stay where they are and are not shown here.

## The first one

1. Press **New post-processor** and give it a name. `heard` is what you say, and `paste` puts it at the cursor.
2. Double-click the wire between them, type `tidy` and press Enter. There is no function with this name yet, so one is written, and the cursor is in it. Make it `return " ".join(text.split())`.
3. Type a sentence into the field below the graph and press **Run** or Ctrl+Enter. Every wire shows its value. GRUVE previews the paste. Run executes your Python, including unsaved edits. Only run code you trust.
4. Press **Use for dictation**. From now on, what you say goes through this file. A change counts from the next dictation on, as soon as it is saved.

**New ▸ Examples** copies a finished one into your folder: a dictated list, notes that go into a file, or names that are often misheard.

## The graph is the code

```python
from gruve.nodes import *


def sort(text):
    """A note, or words to paste. The other one is None."""
    first, _, rest = text.partition(" ")
    return (rest, None) if first.lower() == "note" else (None, text)


@graph
def process(heard):
    note, words = sort(heard)
    append(note, "notes.md")
    return paste(words)
```

Every call is a node, and every name is a wire. The rest follows from that.

- **At the same time.** A line runs as soon as its wires have brought something. One wire can go to as many places as you like.
- **One way or the other.** Return `None` for a way that is not taken. Whatever needs that wire does not run.
- **Something to fall back on.** `polished or heard` only starts the second one if the first brings nothing or fails. `within(polished, 3) or heard` also stops waiting after three seconds.
- **Graphs in graphs.** A graph is a function, so another graph can call it. Double-click its node to look inside.
- **Any expression** can be a node, such as `heard.strip()` or `f"{greeting} {name}"`.
- **`if`, `for` and `while`** go into a function. A graph only connects.

A function can be in another file of the folder. Drag it onto the graph, and the import is written for you. What cannot be drawn is never guessed: the editor names the line and the reason, and keeps the last graph in sight until the text is right again.

Nodes find their places by themselves. If you drag one, its place is noted in a comment at the end of the file.

## On the canvas

![A wire was pulled to a free place, and the new function gets a name](docs/pull.png)

| | |
| --- | --- |
| Click a node | Its code is on the right, whichever file it is in. The line above the code is the one that uses it, and you can change it there. |
| Pull a wire to an input | Connect them. If the input is taken, you can replace the old wire, use one of the two if the other brings nothing, or take whichever comes first. |
| Pull a wire to a free place | Add a node behind it: a function of any file, an expression, or a new function. |
| Double-click a free place, or press A | Add a node there, or behind the one that is selected. |
| Double-click a wire, or drop a function on it | Put a node in between. |
| Right-click anything | Whatever else can be done with it. |
| F2, Ctrl+D, Del | Rename the wire, duplicate, delete. |
| Ctrl+Z, Ctrl+Shift+Z | Undo and redo. Drawing and typing share one history. |
| Wheel, Ctrl+wheel, F | Scroll, zoom, show everything. By itself, a graph is never drawn too small to read. |

The source has the keys of a real Vim if [the editor](../apps/editor/README.md) finds Neovim. `:w` saves that file, and Ctrl+S saves all of them.

Files can be renamed and moved in the list on the left. Whatever imports or names them follows. What you delete can be restored from the menu of the free space below the files.

## When something goes wrong

A node that needs something that is not there turns red before anything runs. It may be a file, a function or a prompt, and the node says which. The file turns red in the list as well, as it does if its graph cannot be drawn.

![The last dictation failed in one line, and the results name it](docs/failed.png)

If a post-processor fails while you dictate, a notification names the file and the line. GRUVE keeps your words in its history, unless you turned that off. **Last dictation** shows what became of them on every wire, and puts them into the field so that you can try again.

One branch that fails does not stop the others. If they still have something to paste, it is pasted, and the notification comes as well.

Only the last dictation is kept, in a private folder that is gone when you log out, and only while GRUVE's history is on.

## What comes with it

| | |
| --- | --- |
| `paste(text)` | Paste at the cursor once the whole graph is done. A list is pasted as lines. |
| `copy(text)`, `notify(text)` | Put text on the clipboard, or show it as a notification. |
| `append(text, "notes.md")` | Add a line to a file, in your folder or anywhere else. |
| `first(a, b)` | Take whichever comes first, and stop the other. |
| `within(value, seconds=4)` | Stop waiting for something. |
| `each(function, items)` | Call a function on every item at the same time. |
| `prompt("tidy.md")` | The text of a file in your folder. |
| `ask(text, instructions)` | Ask a model to work on the text. |
| `score(text, urgent="Is it urgent?")["urgent"]` | Ask a model a yes-or-no question. The answer is a number from 0 to 1. |

**Run** previews `paste`, `copy`, `notify`, `append` and your own functions marked `@effect`. Other Python executes normally. It can write files and contact services. In particular, `ask` and `score` send text to the provider using your GRUVE keys and may incur charges. These rules also apply to the command-line runner.

Words are ordinary text. They can carry more with them: `return Value(text, language="en")` in one function, and `text.data["language"]` in a later one. `text.origin` names the node that made them, also after `or` and `first`.

## What dictation needs

**Use for dictation** writes a small file and a folder with the same name into `~/.config/gruve/presets`, and selects them in GRUVE. The folder has a copy of what runs a graph, so dictation goes on whatever happens to this source tree. Your post-processor itself stays in your folder.

**Stop using for dictation** removes exactly those files and goes back to what GRUVE used before. A file that something else wrote is never replaced or removed.

## Without the window

With the example for notes in your folder:

```sh
echo "note buy oat milk" | nodes/gruve-nodes run notes_to_a_file.py --trace
```

This prints what would be pasted, and names the other effects. `--real` lets them happen, except for the paste. `--trace` says what became of every wire.

`gruve-nodes --ui-map FILE` keeps a list of everything on the screen in FILE, with names and places, for a program that tests the window with a real mouse.

## How it is made

The text is all there is. Typing and drawing both change the text of an open editor, and the graph is read from that text again. What runs is read by the same code as what is drawn.

| File | |
| --- | --- |
| `library.py`, `now.py` | What `import *` brings, and what a running node can reach. |
| `reader.py`, `ports.py` | From Python to a graph, or to the line that is in the way. The inputs of a node. |
| `writer.py` | From something done on the canvas to the smallest change of the text. |
| `folder.py`, `links.py` | The files: moving, deleting, restoring, and the imports that follow. |
| `check.py`, `outside.py` | What is missing, and what a file can use although it is not in the folder. |
| `engine.py`, `loader.py`, `worker.py` | Running a graph in a process of its own, also with texts that are not saved. |
| `dictation.py`, `take.py` | What GRUVE gets, and the record of the last dictation. |
| `editor/window.py` | The window, which connects all of the following. |
| `editor/wiring.py`, `drawing.py`, `canvas.py`, `cards.py`, `layout.py` | The graph: reading, drawing and arranging it. |
| `editor/buffers.py`, `source.py` | The open texts, and the one on the right. |
| `editor/tree.py`, `filing.py`, `menus.py`, `sheet.py` | The files on the left, the menus, and the questions. |
| `editor/palette.py`, `choices.py` | Adding a node by name. |
| `editor/bench.py`, `trying.py`, `runner.py` | Trying words, and the results. |
| `editor/dictating.py` | Using a file for dictation. |
| `editor/look.py`, `memory.py`, `uimap.py` | Colours and fonts, what the window remembers, and the list for tests. |

Nothing outside of `editor/` needs Qt.

```sh
core/python/run_tests.py nodes
```
