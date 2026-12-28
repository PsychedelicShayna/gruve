# Python post-processors

Open **Studio** in the native GRUVE menu. **Edit** beside the selected post-processor opens the same workspace. **Post-processor** is the quick picker for dictation.

## First run

1. Choose **Inbox** at the bottom of Files, then **Run**. The local example splits a note into separate calendar and note entries. Select a wire to see what passed along it. Double-click a purple node to open its graph.
2. Choose **Make a copy**. The tree now contains a `.post.py` file and a folder with the functions it calls. Select the dates node and change **One at a time** to **First only**. Run again to see the second calendar entry disappear. **Source** shows the changed `when` argument.
3. **Reading card** demonstrates a join followed by one request to paste. Both examples work offline. **Test** suppresses GRUVE delivery. **Copy** places the result on the clipboard.
4. **Save** writes code. **Apply** selects a saved post-processor for dictation. Editing a file shared with an already selected post-processor affects future runs of that file. The menu shows the current and next selections separately when they differ.

For a past take, open **History**, choose the original words or saved result, optionally highlight a passage, then open **Post-processor…**. Pick a saved processor and press **Run**. Inspect **Changes** or **Copy output**. Replays leave the saved take, active selection and delivery queue alone. Studio can also load a take into **Test** to try a draft.

Run only scripts you trust. A test holds GRUVE's own paste request. Python runs with your permissions and can contact providers, incur charges, modify files or operate other programs itself.

## What the canvas edits

A graph is an ordinary Python file. The connections live in its function calls. Only visual placement is stored separately. Drag nodes to arrange them, drag an output dot to an input to connect them, or drop the wire on blank space to start a new branch. **+ Node** can insert a function ahead of a single Paste destination. Select a wire to name its port, change input order or disconnect it.

```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
formatted = node("format_note.py", said)
deliver = paste(formatted)
process = graph(deliver)

if __name__ == "__main__":
    run(process)
```

Save the following function beside it as `format_note.py`.

```python
from gruve.post import Value


def process(value: Value) -> Value:
    return value.map(str.strip).with_data(kind="note")
```

For the drawable part, keep the import, one assignment per binding, the final `process = graph(...)` and the main guard. The editor parses that form without importing user code. Use any Python in a function file. It can also have an `async def process(value)`. Existing `transform(text)` functions can receive plain text. Another graph can be a node using the same relative-path syntax.

- A function can return a Value, several Values as a tuple, or None to send nothing. `Value(None)` sends an arrival without text. Empty text is distinct from both.
- `value.data` holds immutable JSON-like fields. `value.inputs` holds the immediate inputs. Walk `value.history()` for earlier results. Use `value.to("note")` and `item["note"]` to send and receive a named output. An unqualified wire gets every arrival.
- **Return** chooses what the graph returns. Only those nodes and their dependencies run. Returning text alone keeps it available without pasting. A reachable `paste(...)` requests one ordered delivery. Multiple paste requests fail the take. A graph failure never causes GRUVE to paste the unprocessed transcript.

| Input rule | Python | What runs |
| --- | --- | --- |
| Each arrival | `each` | A separate call per value. Calls can overlap. |
| One at a time | `serial` | Calls in arrival order, waiting for each one to finish. |
| First only | `first` | One call on the first value. Shared work continues for other consumers. |
| Join all | `all` | Wait for every connected input to finish. Run once with the values in wire order in `.inputs`. No values means no call. |

Each take runs in one Python worker. Synchronous calls use threads. Cancelling their results cannot undo an external action or forcibly stop an already-running Python thread. Module globals are shared between calls to the same file in that worker.

## Files, prompts and models

**Files** shows the real presets folder. A top-level executable `.post.py` is selectable. Use **+** to create a graph, function, model function, folder or prompt. A compatible existing folder opens as a graph draft with links to the original functions. Saving a graph copy keeps those links. Its old sequence remains available under the document menu's **Step settings**.

A path such as `prompt("../shared.md")` is relative to the file containing that call. Moving a file through Studio updates recognized literal GRUVE references. Check calculated paths and custom file access yourself. **Show uses** lists direct links. If another program edits the same file, reopen it or save your draft as a copy.

Double-click a literal `Model(...)` in Source to edit its arguments. **Reference** has snippets and opens the installed definitions. `ask` sends text to an OpenAI or Anthropic model. `score` returns named Decisions probabilities for a supported model. Your Python chooses how to act on the scores. Both use GRUVE's saved provider keys.

Try a top-level file from the repository root or with the installed command. The trace includes the test text and intermediate values.

```sh
printf '%s' 'Return the book tomorrow. I liked it.' | gruve post post/examples/inbox.post.py --trace
```
