# A visual graph is one Coconut function

A post-processor made with nodes and wires is saved as a single function in [Coconut](https://coconut-lang.org), `main.graph.coco`. Each node is a call and each wire is a value that goes from one call to the next. What it compiles to is saved beside it as `main.graph.py`, and that is what runs. A node of your own is saved in exactly the same way.

## Why

- **The graph is what someone edits. The code is how it is kept.** The earlier graph could only be changed through its source, which defeats the purpose for anyone who chose a graph to avoid typing.
- **A node is a function and a wire has a type.** The first line of a function already says what goes in, what can be set and what comes out. The editor draws that line and needs no second description that could disagree with it.
- **A pipeline reads in the order it runs.** `transcript |> strip |> paste` can be followed without keeping names in your head. Plain nested calls read backwards.
- **One format at every depth.** A node made of nodes is the same thing as a graph, so there is nothing new to learn or to maintain for the second level.

## Rules

- **No node is special to the graph or the editor.** Paste is a function like any other. Only the input and Return stand for the function itself.
- **A property is a value or an input**, and any property can become an input.
- **Opening a file never runs what is in it.** Only calls to nodes, names and plain values are accepted. Anything else is refused with the line it is on.
- **The compiled file carries a digest of its source.** When the two differ, the source counts, and it is compiled again.
- **An empty wire is `None`**, and a node that needs the value does not run. Types say which wires can be empty.
- **Presets for nodes belong to the editor.** A graph has the values and never the name of a preset.

## What it costs

Saving needs Coconut on the computer (`pipx install coconut`). GRUVE does not install it. Running does not need it, because the compiled file is kept. Post-processors written in Python stay as they are, and the two kinds are not converted into each other.
