# Post-processors

A post-processor is a Python function of what you said. If its body is a tuple, that tuple is a graph, and this program draws it, lets you change it by hand, and runs it. The canvas and the code are the same text.

```python
from gruve import *


@node
def everyday(said):
    """A quick model corrects what you said. If it takes too long, your own words go instead."""
    return (
        named := swap(said, words='jason: JSON, pie test: pytest'),
        answer := ask(named, rules=Text('prompts/cleanup.md')),
        in_time := within(answer, seconds=4),
        paste(prefer(in_time, named)),
    )[-1]
```

Each element is a node, each name before `:=` is a wire, and the last element is what comes out. Python runs it as it stands. There is no graph file, no export and nothing to keep in step.

## Try it

```sh
apps/nodes/gruve-post-processors                       # The window.
echo "um so hello" | apps/nodes/gruve-post-processors run everyday.py     # Without a window: a rehearsal.
apps/nodes/gruve-post-processors --home /some/folder   # Another folder of post-processors.
```

It needs PySide6 and was built with Python 3.14. Vim keys, checking and names while you type come from [the editor](../editor/README.md) and need what is listed there. Coconut and Hy files need Coconut and Hy.

Your folder is `~/.local/share/gruve-post-processors-trial/post_processors`, or the one in `GRUVE_POST_PROCESSORS`. It is not the folder of the GRUVE that is installed. Nothing here reads or changes that one, and dictation does not use this yet.

## What was misunderstood

An early design said: drop the wires, a pipeline is a line. What came later took that for granted, and four problems followed from it.

- A step could only be text in, text out. So a choice, a race, or “nothing” had to be hidden inside of a script.
- What happens at the end was a row of the window, outside of what a script could decide. So the script was never in control.
- The window read the body of a script and guessed what it was, to show a form for a model. So it rearranged itself while someone typed.
- A shared prompt belonged to one pipeline. So folders on screen were not folders.

Here the graph decides everything, also where the words go and whether they go anywhere. The window looks only at the first line of a function, never at its body. And a folder is a folder.

## The old words

| Before | Now |
| --- | --- |
| Pipeline, preset, filter | A post-processor: a function of what you said. |
| Step, stage, script | A node. Large or small, one file or ten. |
| Linked pipeline | A node that is made of nodes. It is called like any other. |
| Folder of a pipeline | A folder. |
| Deliver, action | Nodes such as `paste`, `append` or `speak`. Use none of them, one, or several. |
| Model form | `Model('gpt-6-luna', effort='high')`, with a list to pick from wherever that is written. |
| Prompt of a step | `Text('prompts/cleanup.md')`, from as many nodes as you like. |
| Settings of a step | Arguments that have a default. |
| Timeout, fallback, retry options | Nodes and rules: `within`, `prefer`, `first`. |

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

Several nodes become one with Ctrl+G. That writes a function above this one and calls it. Reusing it is calling it twice, with other settings if you like. Use it in another file and the import is written for you.

One long script is as good as twenty small nodes. It is one box then.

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

Work happens because something further on wants it, and it stops when nothing does any more. That one sentence is all the scheduling there is:

- What `prefer` never gets to is never started, so a fallback model costs nothing.
- When `first` has its answer, the others lose their only listener. Their requests are closed.
- If something else still wants the loser, such as a node that writes a log, it goes on.
- Whatever is not in anybody's way runs at the same time.

A failure is nothing, with a reason. `prefer` goes on to the next. If the words end up nowhere, `run` says so with its exit code, so that whoever called it keeps them.

## What you see

| | |
| --- | --- |
| Box | A node. Its name in blue above it is the name of its wire. |
| Box with a second edge and a small picture | A node made of nodes. The picture lights up while it runs. Enter goes inside. |
| Box with a closed right side | It acts on the world. Nothing goes on from there. |
| Gold | A rule, or an input that still waits for a wire. |
| Green | Words that were on their way here, and what became of them. |
| Dotted | Nothing came this way. |
| Dim | Stopped, or not needed. It says which. |
| Red | A problem, on the node that has it. |

The Keys button lists all keys. A graph can be built, changed and run without a mouse: A adds, W leads a wire, V changes a value, M chooses a rule, arrows follow the wires, Enter goes in and Esc goes out. Only taking off a single wire needs the mouse, or the code.

## Trying it out

Rehearse, or Ctrl+Enter, runs what is on screen, saved or not. Nothing is pasted, written or sent. Stand-ins answer for the models: they take about as long as the model would and leave out the ums. They show what a graph does, not how good a model is.

Any node can pretend a certain answer, or that it takes long. That is how to see what happens when a model hangs.

For real lists first what will leave, for each node inside of nodes too, and then does it. What your own Python code does is not in that list, only that it runs.

## Files

```
post_processors/
    everyday.py            from gruve import *
    prompts/cleanup.md     Text('prompts/cleanup.md')
    words/names.py         from mine.words.names import fix
    .gruve/                Where nodes stand, what they pretend, and the trash.
```

Drag files between folders. Every line that imports or names them is corrected. Delete moves to the trash. The library and its examples cannot be changed or deleted, and “Copy to my folder” gives you one that can.

A file may be Python, Coconut (`.coco`) or Hy (`.hy`), and each can import the others. All of them become Python in one process. The canvas shows a graph in any of them and changes it in Python.

## Limits

- Dictation does not run these yet. `gruve-post-processors run` reads words from its input and is what it would call.
- No provider was asked while this was built. The requests go through the same code as the cleanup presets. A test shows that losing a race closes the connection, with a server on the same computer. Whether a provider then stops counting is not known.
- `matches`, `choose` and `weigh` for real go through the decisions that GRUVE has, which name one winner. So `matches` finds one way at most then, and in a rehearsal it can find several.
- A node that waits inside of foreign code cannot be ended from outside. Its result is ignored, and the process does not wait for it.
- Only a body that is one tuple is drawn. Anything else is a box with its code, on purpose.
- What a node pretends is kept by its name, and is lost when that is changed.
- Pasting for real has only been tried up to the point where the program is called.

## The parts

| File | |
| --- | --- |
| `document.py` | The open text with its versions. Everything else shows it or changes it. |
| `canvas.py`, `pieces.py`, `arrange.py`, `cards.py`, `look.py` | The canvas, what stands on it, where, and the cards that open there. |
| `source.py`, `about.py`, `bench.py`, `folder.py` | The code, the description, trying it, and the files. |
| `window.py`, `__main__.py` | What brings them together. |
| [`shape/nodes`](../../shape/nodes) | The library and the engine, without any window: `tuples.py` reads and writes graphs, `running.py` runs them, `shelf.py` is the folder. |

```sh
core/python/run_tests.py apps/nodes shape/nodes
```
