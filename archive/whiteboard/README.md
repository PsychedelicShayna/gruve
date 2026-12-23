# Idea board

> [!IMPORTANT]
> **Reference only.** This is a snapshot of the original whiteboard, kept so its behaviour can be studied while
> GRUVE Canvas is built from scratch. New work goes in [`apps/canvas`](../../apps/canvas). The instructions below and in
> the linked documents are the original ones. If you already use the whiteboard, following them can change your
> installation:
>
> - Do not run `install.sh` from this copy: it replaces the installed launcher and skill.
> - `boardctl.py` uses port 8770 by default and acts on whatever board is already running there. To try this copy,
>   pass an unused `--port` to every `boardctl.py` command, and a separate `--data` directory to `start`.
> - Do not use the `bin/voice-whiteboard` launcher to try it. Its `--stop` stops the board on port 8770 unless
>   `--port` comes first.
> - The older prototype in `COMMANDS.md` always uses port 8769.

A local idea sandbox driven by compact JSON commands. The browser draws, animates and simulates shapes, text, code, links and compound props independently of the model. Its first use is TOML schema design, but it has no domain-specific data model.

```sh
python3 boardctl.py start
python3 boardctl.py open
```

Runtime requirements: Python 3 and a modern browser. No package install, build, CDN or cloud service. `open` uses Linux xdg-open. `board_server.py --port N --data PATH` runs in the foreground; `boardctl.py start --data PATH` (or `$VOICE_WHITEBOARD_DATA`) picks the scene directory.

`./install.sh` links the `voice-whiteboard` launcher into `~/.local/bin` and rebuilds the self-contained agent skill (`~/.bnuuy-agents/skills/voice-whiteboard`, linked from `~/.agents/skills`) from this checkout. Rerun it after changing the board. The launcher starts or attaches to the board, opens it, and prints the one line to give an agent (`voice-whiteboard --help`).

- [Fast model prompt](QUICKSTART.md)
- [Command reference](DRIVER.md)
- [Design](PLAN.md)
- [Verification](VERIFICATION.md)

Mouse support is optional: drag objects/canvas, zoom, edit text by double-clicking, undo/redo, pause motion. The command console accepts the same JSON as the CLI. Voice recognition and model invocation remain in the existing conversation.

Tests: `python3 -m unittest -v test_model.py` and `node --test test_engine.js test_camera.js`. Browser tests are served only with `board_server.py --test` at `/test-browser.html`; use isolated data because the harness clears its scene. State is under `data/`; prototype files remain separate.

## v2: sets, radial menu, laser, library
Left click selects/moves/resizes, middle-drag pans anywhere, right click opens a radial menu of tools (inner ring: Select, Laser, Mark; outer ring: Card, Text, Label, Code, List, Table, Rect, Ellipse, Connector, Set). Right-click a tool in the menu for its properties. Ctrl+G puts the selection in a titled, coloured set. Movable panels hold the minimap, the set tree and the library (`data/library`, `.vwset.json` export/import). A tool is one file in `ui/tools/`: export a class extending `Tool` and it appears in the menu. The agent has a JSON command for each of these; see DRIVER.md.
