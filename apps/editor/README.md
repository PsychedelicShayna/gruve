# Editor

A small text editor for Qt windows, with the keys of a real Vim. It is one widget, `CodeEditor`. The keys are not imitated: a hidden Neovim does the editing, so counts, registers, macros, `.`, undo, search and `:s` work as they do in a terminal. Python is colored by Tree-sitter, checked by Pyright and completed while you type.

The package imports nothing from GRUVE, so another project can take over the folder as it is.

## Use

```python
from PySide6.QtCore import QTimer
from gruve.apps.editor import CodeEditor, EditorServices

services = EditorServices(parent=window)  # One for all editors of the window.
editor = CodeEditor(services)
editor.open(path.read_bytes().decode(), 'python', path.name)

def save(text):
    if text is not None:  # None: the text was not certain. It is put right, so the next try works.
        path.write_text(text)
        editor.mark_saved(text)

editor.save_requested.connect(lambda: editor.read(save))
editor.close_requested.connect(close)  # Ask first if editor.modified, unless its argument is True.
QTimer.singleShot(0, services.prepare)  # After the first paint. The next editor opens faster.
```

The editor never opens or writes a file. It gives a text back exactly as it got it, with its line endings and with or without a final newline. Do not read a file with `read_text()`, which changes CRLF. What cannot be kept exactly raises `ValueError` in `open`: a NUL character, half a surrogate pair, or a line of more than 100,000 characters.

| `CodeEditor` | |
| --- | --- |
| `open(text, language, name, read_only=, wrap=)` | Show a text. Undo starts here. `language` is a name from `LANGUAGES` or your own `Language`. |
| `read(done)` | The text once every key so far has been carried out, or `None`. Use it to save. |
| `text()` | The text on screen now. |
| `mark_saved(text)`, `modified` | What was saved last, and whether the text differs from it. |
| `insert(text, done)` | Put text at the cursor, as one step to undo. `done` hears whether that worked. |
| `replace_all(text)` | Show another version, as one step to undo. |
| `is_typing` | Whether text that is typed or spoken now would go into the text. It is false in Normal mode. |
| `set_vim(on)`, `vim`, `vim_mode`, `vim_problem` | Vim keys on or off, the mode, and why there are none. |
| `go_to(row, column)`, `problems`, `go_to_problem(step)`, `complete()` | |
| `undo`, `redo`, `cut`, `copy`, `paste`, `select_all`, `set_read_only`, `set_font_size`, `zoom` | |
| `dispose()` | End what runs for it. This also happens when the widget is deleted. |

Signals: `changed`, `modified_changed(bool)`, `save_requested`, `close_requested(bool)`, `cursor_moved(int, int)`, `mode_changed(str)`, `problems_changed`, `font_size_changed(int)`.

After `:wq` and `ZZ`, `close_requested` follows `save_requested` at once, so the window has to finish saving before it closes. `close_requested(True)` stands for `:q!`: changes may be lost without asking.

`EditorServices(palette, libraries, parent)` holds the colors and the language server. `libraries` says what the edited code can import, such as `{'orchard': Path('/usr/share/orchard')}`. One file is enough too: `{'orchard/pick.py': Path(pick.__file__)}`. Name only what the code needs, because all of it becomes readable in the sandbox.

## Keys

With Vim keys, every key goes to Vim except these.

| Key | |
| --- | --- |
| Ctrl+Space | Offer names. They also come after a dot and after two letters. |
| Tab, Ctrl+Y | Take the marked name. Enter does so only after you moved in the list. |
| Down, Up, Ctrl+N, Ctrl+P | Move in the list. |
| F8, Shift+F8 | Next or previous problem. |
| Ctrl+Shift+C, Ctrl+Shift+V | Copy and paste with the clipboard, as Ctrl+Insert and Shift+Insert do. |
| Ctrl+=, Ctrl+-, Ctrl+0, Ctrl+wheel | Text size. |
| Ctrl+S, Ctrl+Enter, Ctrl+Tab, F keys, Alt, other Ctrl+Shift keys | Left to the window. |

Without Vim keys, Ctrl+F searches, F3 goes on, and the usual keys of Qt work.

`:w`, `:q`, `:wq`, `ZZ` and `:e!` reach the window as signals or bring back the saved text. What makes no sense in one text says so in the line below it: other files, windows and tabs, folds and the window of old commands. Yanks stay in the editor. Only the `"+` and `"*` registers use the clipboard.

## What it needs

PySide6. The rest is optional and only ever taken from `/usr/bin`:

- Vim keys: Neovim 0.11 or later, Bubblewrap, `prlimit` from util-linux and python-msgpack. Without them it is a plain editor with search and colors, and says what is missing.
- Colors: the Tree-sitter parser of a language, where Neovim can find it. Python falls back to its own tokenizer.
- Problems and completion: Pyright and Bubblewrap.

Neovim and Pyright each run in a sandbox. They have no network, no home folder and none of your files. They see `/usr`, the text that is open and `libraries`, all of it only to read. Nothing that you write is stored or logged.

If Neovim stops or hangs, the text stays and another one starts with it. Undo begins anew then. After four accidents within 30 seconds the Vim keys turn off, until `set_vim(True)`. A command that takes long can be stopped with Ctrl+C.

## Limits

- Problems and completion are for Python, in texts of up to 256 KB. At most 100 problems are shown.
- Names that would also have to be imported are not offered.
- At most 1,000 matches of a search are marked, all of them near what is on screen.
- In wrapped text, one word of tens of thousands of letters is slow, up to half a second for a key. Long lines of ordinary words are not.
- Neovim may use 1 GB of memory.

## Tests and measurements

```sh
core/python/run_tests.py apps/editor
PYTHONPATH=core/python python -m gruve.apps.editor.measure
```

The tests compare the editor with a bare Neovim, key by key. The measurements fail if something takes longer than it should. Other work on the computer shows in them.

| File | |
| --- | --- |
| `editor.py`, `services.py` | The widget, and what several of them share. |
| `surface.py`, `viewport.py` | The text on screen, and scrolling. |
| `mirror.py`, `exact_text.py`, `columns.py` | The text as lines, exact and in Qt's or Neovim's columns. |
| `vim.py`, `engine.lua`, `neovim.py`, `patience.py`, `keys.py` | Neovim, and staying in step with it. |
| `checking.py`, `language_server.py`, `completion.py` | Pyright, its problems and names. |
| `colors.py`, `tokens.py`, `queries/` | Colors. |
| `strip.py`, `find.py`, `indenting.py` | The line under the text, and what is there without Vim keys. |
| `processes.py`, `sandbox.py` | Starting and ending programs, shut in. |
| `drive.py`, `testing.py`, `stand_in.py`, `measure.py` | A person at the keyboard for tests, and measurements. |
