# Nodes

Build a post-processor by dragging nodes and connecting them. Open **Studio → Post-processors**, choose **Post-processor**, give it a name, and leave **Nodes and wires** chosen.

A post-processor that is written in Python shows **Open as nodes** beside its name when it can be drawn: it sends the words with a prompt file to one model and pastes the answer. The drawing sends the same request and replaces the Python files in the folder, which are kept under `presets/.before-conversion/`. `gruve migrate-graphs --nodes` lists every one in the library that can be drawn, and `--apply` draws them. Code that does anything else stays Python.

## In the window

| To do this | Do that |
|---|---|
| Add a node | Drag it from the list, or press `Space` or double-click an empty place and type its name |
| Connect two nodes | Drag from one socket to the other. Or click the first, move, and click the second |
| See what fits | Pick up a wire. Sockets that take it light up. Drop it on an empty place to get a list of nodes that take it |
| Take a wire out | Drag it off its input, or right-click it |
| Set a property | Select the node. Its properties are on the right |
| Find a model | Select an **Endpoint** and press **Browse models** beside its provider. **All Models** has everything the provider lists; right-click one to keep it in **Curated**, which the window opens on. Search for part of a name, or `/a regular expression/` |
| Feed a property from another node | Switch it from **Value** to **Input**. It gets a square socket |
| Keep an input for later nodes | Tick it under **Pass through**. It also comes out of the node |
| Keep a set of values | **Presets**, in the properties. They belong to the kind of node, and are not part of the graph |
| See what a node does | Point at it, or click it |
| Go inside a node | Double-click it. A built-in node made of nodes opens as a graph too, and **Make it your own** gives you a copy to change. The others show their definition |
| Try it | Type something at the bottom and press `Ctrl+Enter`. Files are written and models are called, but nothing is pasted |
| Make room | The buttons at the top left and top right close the side panels, also `Ctrl+B` and `Ctrl+Alt+B`. A click on a node opens its properties again |

A wire carries one type, such as `str` or `list[dict[str, str]]`. When two do not fit, the message says what is carried and what is taken.

## Generate

With nothing selected, the right panel has a field for saying what the graph should do. Pick a model, how hard it reasons, and its speed, then press **Generate** or `Ctrl+Enter`. Ask for one change after another: the same conversation carries on.

[NeoPi](https://github.com/PsychedelicShayna/neopi) does the work, with its own models and sign-ins, so it needs the `npi` command. It gets a copy of the graph in `~/.cache/gruve/generate` and only its file tools. Each change is drawn as it is made. Nothing is saved until you press **Save**, and one request is one step of Undo.

The canvas is also drawn again when another program changes the graph's file, unless you have unsaved changes of your own.

## NeoProxy

The provider list has your direct routes, each with its own key or sign-in, and apart from them **NeoProxy**, a proxy on your own computer that reaches whatever it is signed in to. Its models are the ones it lists, and **Browse models** shows them by the provider behind it. [The endpoints guide](../post/README.md) says where it is looked for and how to change that.

## Nodes of your own

**New node of your own…** starts one. Whatever you connect to **Return** comes out of the node, and there can be several outputs. Go back with the name at the top, and it is in the list under **My nodes**. It can go inside another node of yours, to any depth, but not inside itself. To make one from nodes that are there already, select them with `Shift` and drag, then right-click and choose **Make one node of these…**.

**For Each**, **Keep If** and **Fold** run a node for every item in a list. Choose which one in their properties.

## Empty wires

`str | None` means that there may be nothing. A node that needs a value does not run when nothing arrives, and neither does what comes after it. **Or Else** and **First Present** give a value for that case. **When** and **Route** make a wire empty on purpose, which is how a graph takes one way or another. The nodes that go through a list treat an empty item in the same way: **For Each** has nothing in that place, **Keep If** puts it with the rest, and **Fold** passes over it.

## The files

A graph is a folder in `presets`:

- `main.graph.coco` is the graph as [Coconut](https://coconut-lang.org), one function made of nodes
- `main.graph.py` is what it compiles to, and what runs
- `.main.graph.layout.json` is where the boxes are

```coconut
from gruve.nodes import *

@node
def process(transcript: str) -> None:
    transcript |> split |> for_each$(node=strip) |> join_items |> paste
```

You can edit the Coconut by hand. Studio compiles it again when it opens it, and shows it as long as it only has nodes and wires in it. Nodes of your own are in `nodes`, beside `presets`, in the same form. A Python file there with one function of the same name is a node as well.

A node of your own with several inputs or outputs is called with their names: `pair(left=transcript, right=words).first`. You can change such a node while other graphs that use it are closed. They find the right socket by its name, and say so when it is gone. A node with one input is called without it, `transcript |> tidy`, so give it further inputs after the first one.

Two dictations can be worked on at the same time. When a graph loads files and also saves them, the second one waits until the first has finished, so that a conversation keeps every turn. This covers the file nodes and one post-processor. Files that your own Python nodes write, or that two post-processors share, are not covered.

Saving needs Coconut on your computer: `pipx install coconut`. Running a graph does not.

`PYTHONPATH=core/python python3 -m gruve.nodes` lists every built-in node.

## Adding a built-in node

Write a function in [`prelude.py`](prelude.py). Its first line is the whole description:

```python
@primitive("Text", "Shorten", noun="shortened", out="text")
def shorten(text: str, *, limit: int = 200, ending: str = "…") -> str:
    """The text cut off when it is too long, with an ending that shows it."""
```

Before the `*` are inputs, after it are properties, and what it returns is the output. The editor needs nothing else, and no node is a special case. Paste is one of these functions.

A built-in node that is made of nodes goes into [`ready.py`](ready.py), written as a graph.
