# Post-processors

A post-processor gets what you said and gives back what should go into your window. Each one is a Python file. If the body of its function is a tuple, that tuple is a graph, and this program draws it, lets you change it by hand, and runs it. The canvas and the code are the same text.

```python
from gruve import *


@node
def as_tasks(said: str):
    """One line for each sentence."""
    return '\n'.join(f'- [ ] {part}' for part in said.rstrip('.').split('. '))


@node
def field_notes(said):
    """What I say becomes a list, in the window and in a file."""
    return (
        without_stumbles := unstumble(said),
        tasks := as_tasks(without_stumbles),
        append(tasks, file='todo.md'),
        tasks,
    )[-1]
```

Each element is a node, each name before `:=` is a wire, and the last element is what comes out. Python runs it as it stands. There is no graph file, no export and nothing to keep in step.

## Make one and use it

```sh
apps/nodes/gruve-post-processors                       # The window, with your folder.
apps/nodes/gruve-post-processors --home /some/folder   # Another folder.
```

1. **New graph…** makes a file with what you say on the left and your window on the right.
2. Right-click the canvas, or press A, and choose a node. It goes in between. **New Python node…** makes one of your own, and you write what it does next to the canvas.
3. Write some words below and press Ctrl+Enter. Every node shows what it gave. What would leave the graph, such as a line for a file, waits with a button. **Copy** and **Add to todo.md** do the real thing.
4. **Use in dictation…** puts the file into the menu of the GRUVE on this computer, and GRUVE uses it from the next dictation on. What you save later counts at once. The same button stops it.

It is also a filter for any shell, script or shortcut. It reads words and writes the result, and does what the graph says on the way:

```sh
echo "um call the the plumber" | apps/nodes/gruve-post-processors run field_notes.py
```

The file is looked for where you are, and then in your usual folder. Only the result is written to stdout. What a node prints goes to stderr. `--rehearse` asks no model or program and does nothing outside; it writes what it would have done to stderr. The exit code is 1 if something failed on the way to the end and nothing came out. If nothing was meant to come out, there is no output and the exit code is 0.

The window needs PySide6 and was built with Python 3.14. Vim keys, checking and names while you type come from [the editor](../editor/README.md) and need what is listed there. Your folder is `~/.local/share/gruve-post-processors-trial/post_processors`, or the one in `GRUVE_POST_PROCESSORS`.

## Nodes

The first line says it all. An argument is an input. One with a default is a setting. `-> None` means that nothing goes on from here. `out=` names several ways out.

```python
@node(out=('short', 'long'))
def length(said: str):
    """Short words need no second opinion."""
    return Out(short=said) if len(said.split()) < 12 else Out(long=said)
```

`Out` with one name is an “or”. With several names it is an “and”, and all of those ways go on at the same time. `None` passes nothing on. `yield` passes on several values, one after another.

A plain node gets the value. A node whose argument is an `Envelope` also gets where it came from, how long that took, and what earlier nodes noted about it. What a plain node returns is put in an envelope again, so nothing is lost on the way.

`command(said, run='sort')` gives the words to any program and passes on what it writes. `ask(said, rules=Text('tone.md'), model=Model('claude-haiku-5-5'))` asks a model. The library is the folder `gruve` in the tree, with examples to copy.

Several nodes become one with Ctrl+G. That writes a function above this one and calls it. Reusing it is calling it twice, with other settings if you like. Use it in another file and the import is written for you. One long script is as good as twenty small nodes. It is one box then.

## Where wires meet

Two wires into one input need an answer to what happens there. It is a word in the code and on the canvas.

| Rule | |
| --- | --- |
| `first` | Take whichever arrives first. The others are told to stop. |
| `prefer` | Try them from the top. Go on to the next only if one gives nothing. |
| `every` | Wait for all of them and hand them on together. |
| `queue` | Take each as it comes, one at a time. |
| `each` | Take each as it comes, all at once. The node runs once for each. |

`within(answer, seconds=4)` gives up after a while.

## What starts and what stops

Work happens because something further on wants it, and it stops when nothing does any more:

- What `prefer` never gets to is never started, so a fallback model costs nothing.
- When `first` has its answer, the others lose their only listener. Their requests are closed, and programs that they started are ended.
- If something else still wants the loser, such as a node that writes a log, it goes on.
- Whatever is not in anybody's way runs at the same time.

A failure is nothing, with a reason. `prefer` goes on to the next.

## What you see

| | |
| --- | --- |
| Box | A node. The name above it is the name of its wire. Select it to read its code. |
| Box with a small picture | A node made of nodes. Enter goes inside, Esc comes out. |
| Box with a closed right side | It acts on the world. Nothing goes on from there. |
| Gold | A rule, or an input that still waits for a wire. |
| Green | Words that were on their way here, and what became of them. |
| Dotted | Nothing came this way. |
| Dim | Stopped, or not needed. It says which. |
| Red | A problem, on the node that has it. |

The right button offers what can be done with whatever is under it, with the keys for the same things. The Keys button lists all of them. Only taking off a single wire needs the mouse, or the code.

Without **Ask models and programs**, no model is asked in the window and no `command` is run. Words pass by them unchanged, a decision takes its first option, and the results say so. Your own Python code always runs for real, also in a rehearsal, so what it does by itself does not wait for a click. Use the nodes that act, such as `append`, for whatever should.

## Files

The tree shows what is on disk, and nothing else. Drag files between folders, and every line that imports or names them is corrected. Delete moves to the trash in `.gruve`, which also keeps where nodes stand. Nothing in there changes what a post-processor does.

`from mine.words.names import fix` brings in a node from `words/names.py` in your folder. A text such as `tone.md` can be dropped on the setting of a node, and several nodes can share it.

## In dictation

**Use in dictation…** writes `presets/NAME.post.py` and `presets/NAME/run.py` into the settings folder of GRUVE and selects them, as its own menu does. They run `gruve-post-processors run` with one node of your file, always the same one. Nothing else there is changed, and taking it out of the menu removes both. The entry follows the file when you move it in the window. If you give the node another name in the code, use it in dictation again; until then nothing is pasted.

When you stop, GRUVE goes back to what it used before anything from here. A pipeline that sends your words to a model while you speak has to be chosen in the menu of GRUVE itself each time, so then you get your words as you say them.

- What comes out is pasted. If nothing comes out, nothing is pasted. If it fails or takes longer than 85 seconds, nothing is pasted either, and GRUVE keeps your words in its history.
- This needs a GRUVE that has `gruve.post`. An older one pastes your words as you said them.
- The entry has the full path of the launcher. If this checkout moves away, the entry fails until it is put in again. An installed `gruve-post-processors` on your PATH is preferred.

## Limits

- No provider was asked while this was built, and no real paste, speech or notification was made. The requests go through the same code as the cleanup presets. A test shows that losing a race closes the connection, with a server on the same computer. Whether a provider then stops counting is not known.
- `matches`, `choose` and `weigh` go through the decisions that GRUVE has, which name one winner. So `matches` finds one way at most.
- A node that waits inside of foreign code cannot be ended from outside. Its result is ignored, and the process does not wait for it.
- Only a body that is one tuple is drawn. Anything else is a box with its code, on purpose.
- Python is the only language for now.

## The parts

| File | |
| --- | --- |
| `document.py` | The open text with its versions. Everything else shows it or changes it. |
| `canvas.py`, `pieces.py`, `arrange.py`, `cards.py`, `look.py` | The canvas, what stands on it, where, and the cards that open there. |
| `source.py`, `bench.py`, `folder.py`, `start.py` | The code, trying it, the files, and how to begin. |
| `window.py`, `__main__.py` | What brings them together. |
| [`shape/nodes`](../../shape/nodes) | The library and the engine, without any window: `tuples.py` reads and writes graphs, `running.py` runs them, `world.py` does what leaves them, `shelf.py` is the folder, `dictation.py` the menu of GRUVE. |

```sh
core/python/run_tests.py apps/nodes shape/nodes
```
