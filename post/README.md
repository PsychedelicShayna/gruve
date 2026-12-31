# Python post-processors

Open **Studio** in the native GRUVE menu. **Edit** beside the selected post-processor opens the same workspace. **Post-processor** is the quick picker for dictation.

The [authoring guide](AUTHORING.md) has a complete entry, editable functions and the provider and Decisions interfaces. In Studio, **Docs → Authoring guide → Open guide** opens the same file.

## Make a post-processor from scratch

1. In **Studio**, choose **+ Post-processor** or press Ctrl+Shift+N. Name it `Journal`, pick **Tidy spaces** and choose **Create and open**. The two filenames under **Creates** are the files GRUVE writes. Nothing gets selected for dictation yet.
2. In **Both**, select the middle node. Its **edit.py** tab contains the function. Replace its return line with `return value.with_text("Entry · " + value.text.title())`. Enter `violet notebook` as the test input. Press Ctrl+Enter and copy the result, `Entry · Violet Notebook`.
3. Open the **main.graph.py** tab to see the wiring. Right-click the wire into **Paste** and choose **Insert node on wire** to add another function. A new file is created immediately. The wiring and subsequent code edits stay in the draft until saved.
4. Press Ctrl+S to save the entry and its edited dependencies. **Use for dictation** selects the saved post-processor. If an active post-processor already uses a file you edited, saving affects its future runs too. The menu shows the current and next selections separately when they differ.

The new folder is the post-processor. It holds `main.graph.py` for the wiring, `edit.py` for the function and, for the OpenAI rewrite, `system-prompt.md` for the instructions. Python runs in the entry's folder, so relative paths such as `Path("state.json")` keep state beside the graph. Select the folder name for dictation. Expand it in **Files** to see the actual files.

To change an existing cleanup, right-click its folder in **Files** and choose **Clone…**. Name the copy. Select the function that calls the model, click the model button under its code, choose your provider, model and settings, then **Update draft**. Open the prompt tab to edit the instructions. Run a test, save and choose **Use for dictation** when ready. The copy includes Python and text files linked by literal GRUVE calls. Arbitrary paths computed by Python and custom state files need your own handling. A single file's **Duplicate** command in the tree copies just that file.

**First usable reply** creates a graph, two functions (`luna.py` and `haiku.py`) and a shared `clean.md`. Run sends text to OpenAI and Anthropic. The first nonblank reply wins. A failed provider can lose to a working one. To also use your original words after a delay, check the option and set the number of seconds. This adds an ordinary editable `original.py` branch. Its timer begins inside the worker. A request that was already sent may still be billed.

If you change post-processors while recording, **Use now** switches this take and later ones while the affected steps can still change. **Start with next recording** leaves this take alone. If a step that would change has already started, GRUVE says why the current take must keep it and offers **Use from next recording**. The picker shows both names.

**Run test** uses the open entry and the edited Python and prompt files linked through GRUVE. A script that opens files itself reads the disk. For a same-name Markdown file opened directly with `Path(__file__).with_suffix(".md")`, Studio asks you to save the prompt before running. To test just one function, right-click its node and choose **Test this node**. The test status names the file that ran.

After **Run test** in the test bar at the bottom, each node shows a short preview of its output and the full result opens above the bar. The status line says what ran, how many results dictation would paste and that nothing was pasted. `1/3` means the first of three results. Select the node to read the full text, or hover over it for the count and elapsed time. **Fields** shows additional fields. Changing the test phrase clears the result.

For a multi-output example, choose **+ Post-processor**, start from **Example · Inbox** and press **Run test**. The new folder contains the graph and its functions, and they are yours to change. Select a wire to see the value that travelled along it. Change the dates node from **One at a time** to **First only** to drop the second calendar entry. **Reading card** demonstrates a join and one held paste. Both examples work offline.

For a past take, open **History**, choose the original words or saved result, optionally highlight a passage, then open **Post-processor…**. Pick a saved processor and press **Run**. Inspect **Changes** or **Copy output**. Replays leave the saved take, active selection and delivery queue alone. If processing failed and history was enabled, choose **Original** and try a different post-processor. The **History** button in Studio's test bar loads a take as the test phrase to try a draft.

Run only scripts you trust. A test holds GRUVE's own paste request. Python runs with your permissions and can contact providers, incur charges, modify files or operate other programs itself.

## What the canvas edits

A graph is an ordinary Python file. The connections live in its function calls. Only visual placement is stored separately. Drag nodes to arrange them, drag an output dot to an input to connect them, or drop the wire on blank space to start a new branch. **+ Node** adds a function to the open graph, and a node's **Insert after** or a wire's **Insert node on wire** puts one in the path, also ahead of a single Paste destination. Select a wire to name its port, change input order or disconnect it.

```python
#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
formatted = node("format_note.py", said)
deliver = paste(formatted)
process = graph()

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
- `graph()` runs every connected branch. A logger may return `None`, or pass its input to another function with `return value`. Unconsumed values come back to callers in binding order. To expose only part of a graph, use `graph(formatted)`. Only the named nodes and their dependencies run in that form, including in older graphs.
- `paste(formatted)` requests one ordered delivery and passes the same value on. Drag from its output dot or choose **Continue from paste**. Downstream changes leave the queued text alone. The request waits for the foreground graph to succeed. Two requests fail the take. A graph failure never causes GRUVE to paste the unprocessed transcript.

| Input rule | Python | What runs |
| --- | --- | --- |
| Each arrival | `each` | A separate call per value. Calls can overlap. |
| One at a time | `serial` | Calls in arrival order, waiting for each one to finish. |
| First only | `first` | One call on the first value. Shared work continues for other consumers. |
| First usable text | `race` | Ignore blanks and failures of direct functions used only by races. Grab the first nonblank text. Shared errors, nested graph errors and paste errors still stop the take. |
| Join all | `all` | Wait for every connected input to finish. Run once with the values in wire order in `.inputs`. No values means no call. |

For a race inside one function use `await race(a(), b(), timeout=2)`. The first nonempty text wins. `accept=lambda result: ...` supplies your own rule for structured results. Add `asyncio.sleep(0.5, result=value.text)` as another competitor if the original words should win after half a second. A timeout by itself raises `TimeoutError`. Losing coroutines are cancelled. A request already sent may still be billed.

Each take runs in one Python worker. The working directory is the folder containing the entry file. A relative `open("notes.json")` in any of its functions refers to that folder. Entries in the same folder share that file. Choose distinct names or separate folders for unrelated state. `prompt()` and `node()` paths are always relative to the file containing the call. Synchronous calls use threads. Cancelling their results cannot undo an external action or forcibly stop an already-running Python thread. Module globals are shared between calls to the same file in that worker.

### Keep an observer off the delivery path

Connect a second node to the transcript or to the output of Paste. Use an async function and defer the part that may finish later.

```python
from gruve.post import defer

async def process(value):
    defer(review(value))  # Your own async function, for example a second opinion.
    return value          # Or return None to end this branch.
```

Ordinary branches finish before a paste. A deferred coroutine can outlive the paste and overlap the next recording. Its return value is ignored. The recorder supervises the worker under the same 90-second total limit. Shutdown can cancel it. A background error cannot recall text already delivered. Studio and History wait for the work and report errors. Each take allows up to 64 deferred calls. Pass self-contained inputs and coordinate concurrent edits to shared files in your code.

## Ask for a draft

Open the **Chat** tab beside **Files** and **Docs**, or press Alt+3, to request a change from OpenAI Luna or Anthropic Haiku. These use your GRUVE provider keys. Type a request and press Enter to send it. Shift+Enter starts a new line. Ctrl+Enter still tests the current post-processor.

1. **Reads** lists what the model is sent. It starts with the open post-processor, including your unsaved edits. **+ Add files…** attaches other files or whole folders, and the cross on a chip removes one. **May change** limits what a reply can touch: the open folder, the selected node and its prompt, a new post-processor, or nothing.
2. The line beside **Send** says how many files go to which provider. Click it to see every file, the request and the authoring guide exactly as they will be sent. Earlier requests and replies of the same chat are sent along. **New chat** starts without them.
3. You can keep typing while the request runs. A reply that proposes files opens a review beside the conversation. It lists each changed and new file by folder, with its diff. A file outside **May change** is listed apart as outside it and is left out unless you tick it. A change to the post-processor that is in use for dictation is named as such. The model can add linked files in the folder. Removing a node leaves its files alone.
4. **Use as draft** puts the proposal in the open buffers and writes nothing. If a file changed in the meantime, keep your edits and ask again. Inspect the code, make manual changes and try it on a test phrase. **Save** writes the graph and edited dependencies together. Generated Python has the same access and side effects as your own code.

## Files, prompts and models

**Files** shows the real presets folder. Double-click a folder to expand it. A folder that holds an executable `main.graph.py` is a post-processor, named after the folder. Every graph has that file name, so rename the folder to rename the post-processor. A post-processor inside another folder is selected by its path, such as `Notes/Journal`. A node calls another graph by pointing at that folder’s file, for example `node("line/main.graph.py", said)`. Use Shift for a range or Ctrl for individual files. Drag the selection to another folder. A loose file's menu also has **Move into**. Studio updates the active selection and literal GRUVE node and prompt links together. Check any custom paths after a move. New functions and prompts are support files. A folder's **New in this folder** menu creates them individually. A single click on a linked file keeps the graph open. Use **Open** in its context menu or press Enter to work on it separately. Select a node for its code, a wire for the corresponding assignment or **Enter graph** for a nested graph. Drag the divider to resize either pane.

Graphs that an earlier version saved under other file names no longer run as graphs. `gruve migrate-graphs` lists where each one would go and names anything it will not decide for you. It also proposes a folder for every file that lies loose at the top of the library: an executable script gets a folder of its own name together with files of the same stem, a file with one user goes beside it, and the rest go to `unsorted/`. `gruve migrate-graphs --apply` converts everything, with the links between files, the active selection and saved canvas layouts, or changes nothing. In Studio, **Sort into folders…** beside **Loose files** shows the same plan as a list of each file, where it goes and why, and moves all of it or none when you confirm.

A selection can also be a folder of scripts or a single executable. For a single executable, Studio shows the exact file and the path taken by dictation. **Make a post-processor…** creates a new folder with a graph around a copy of the script. **Edit recording steps…** opens the sequence of a script folder. Empty folders and folders of support files stay out of the picker.

**Move to Trash** hands one file or empty folder to your desktop. Restore it in the file manager. The editor protects active selections and recognized links. It cannot infer every use by arbitrary Python.

A path such as `prompt("../shared.md")` is relative to the file containing that call. Moving a file through Studio updates recognized literal GRUVE references. Check calculated paths and custom file access yourself. **Find uses** lists direct links. Studio refreshes unedited files when you select their nodes. If another program edits a file that has a draft, right-click the file and choose **Duplicate** to keep your version before reloading.

Double-click a literal `Model(...)` or `DecisionModel(...)` in the code, or click the model button under it. **Update draft** changes only that call and writes only the settings you chose or had already written. The model list is the provider's own. Studio shows the saved copy at once and asks the provider for a fresh one when this form opens. That request sends your key and no text. Opening a file or starting Studio sends nothing. Type part of a name to narrow the list, or type any name in full. Reasoning and Thinking offer what the provider reports for the chosen model, and everything when it reports nothing. **Automatic** thinking writes no `thinking=` argument, so the model follows its own default. Without a saved key the list holds only the model in the code, and one line says so. OpenAI's list does not say what a model can do, so it also contains its image, audio and embedding models. No provider lists which models score decisions, so a `DecisionModel` form has no list. **Docs** has snippets and opens the installed definitions. **New model call…** and **New decision score…** create ordinary editable Python files. Both use GRUVE’s saved provider keys and can incur charges.

### Text, earlier turns and cache controls

```python
from gruve.post import LUNA, prompt, respond

async def process(value):
    turns = value.data.get("turns", ())  # A role/content list from your own earlier node.
    reply = await respond(LUNA, value.text, instructions=prompt("clean.md"), history=turns,
                          body={"prompt_cache_key": "dictation-v1"})
    return value.with_text(reply.text).with_data(usage=reply.usage, response_id=reply.id)
```

`ask(...)` returns only the text. `respond(...)` also gives you the ID, usage and native response in `.raw`. You choose how to assemble and retain history. Responses defaults to `store=False`. To use [server-side conversation state](https://developers.openai.com/api/docs/guides/conversation-state), explicitly set `body={"store": True}` on the first call and pass `{"store": True, "previous_response_id": previous.id}` on the next. This allows the provider to store those responses. Keep sending the instructions you want applied. [Prompt caching](https://developers.openai.com/api/docs/guides/prompt-caching) reuses computation for a matching prefix. A cache key alone cannot restore a conversation. Inspect `reply.usage` to see what the provider actually reused.

- The defaults are OpenAI Responses, Anthropic Messages and OpenRouter Chat Completions. Pass `api="chat/completions"` or `api="responses"` to select either format with OpenAI or OpenRouter.
- Use `headers={"anthropic-beta": ...}` and `body={...}` for new provider features. A body field replaces the entire top-level default. Passing `None` removes that field. GRUVE sets the host and authentication. Store keys with `gruve keys`, outside scripts.
- For native payloads use `await request(model, payload, api=..., headers=...)`. It returns the full JSON object. Use JSON for Chat and Messages. Streamed Responses check the complete text against the final event.

### Decide how to act on scores

```python
from gruve.post import LUNA_DECISIONS, rank, score

async def process(value):
    evidence = await score(LUNA_DECISIONS, value.text,
                           addressed="Is the speaker talking to the editor?",
                           quoted="Is the speaker quoting a command?")
    subjects = {"studio": "Designing a graph editor", "other": "An unrelated subject"}
    matches = await rank(LUNA_DECISIONS, value.text, subjects, rubric="Does this continue the topic?")
    return value.with_data(evidence=evidence, matches=matches)
```

`score` asks named predicate questions together. `judge(model, text, questions)` accepts a dictionary plus optional headers and body fields. `rank` returns all independent scores ordered from highest to lowest. Its rubric can also be a function of the candidate. The scores need not sum to one. Keep them, compare them across turns or choose a port in Python. Use `JEV` to score through OpenRouter instead. To request a single distribution over mutually exclusive choices or ordered rubric levels, use `request(LUNA_DECISIONS, payload)` with the [Decisions API question format](https://developers.openai.com/api/docs/guides/decisions).

Try a graph from the repository root or with the installed command. The trace includes the test text and intermediate values.

```sh
printf '%s' 'Return the book tomorrow. I liked it.' | gruve post post/examples/inbox/main.graph.py --trace
```
