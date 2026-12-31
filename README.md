# GRUVE

The Grand Unified Voice Engine: dictation, speech and voice control for a Linux desktop, in one repository. What makes one engine fast or reliable is written down and applied to the others.

Every folder is named for what it does.

| Folder | What it does |
|---|---|
| [`service`](service) | the background service and the `gruve` command: starts engines, follows a recording from key press to text |
| [`core`](core) | what every part needs: settings, paths, sign-in, starting programs, sockets |
| [`hear`](hear) | records, finds speech and silence, and contains the [listener](hear/listener/README.md) |
| [`transcribe`](transcribe) | speech to text, with providers in `cloud` and models on this computer in `local` |
| [`shape`](shape) | changes the text before it is used: filters, writing styles, Vim commands |
| [`nodes`](nodes/README.md) | the visual editor's nodes: what each one does, how a graph is saved and how it runs |
| [`deliver`](deliver) | puts text where it belongs: pasting, typing, the clipboard. [`desk`](deliver/desk) presses keys and takes pictures in one window |
| [`converse`](converse) | conversations with a model or a coding agent, and the first parts of an assistant that needs no hands |
| [`sound`](sound) | the short sounds that say where things stand, and the player that `speak` uses |
| [`speak`](speak/README.md) | text to speech, with local voices and xAI |
| [`link`](link/README.md) | connects a phone: microphone, clipboard and input; `gruve pair` adds one |
| [`apps`](apps) | what you look at: status bar, phone app, filter studio, and a [canvas](apps/canvas) for an assistant to paint on |
| [`bench`](bench/README.md) | measures the delay from a key press to text or sound |
| [`archive`](archive) | the original voice whiteboard, for reference only |

Still to come: `apps/overlay`, for an assistant that needs no hands.

## Start here

- [Dictation](docs/dictation.md): press a key, speak, press again, and the text is pasted
- [Nodes](nodes/README.md): decide what happens to a dictation by dragging nodes and connecting them
- [Listening](docs/listening.md): leave the microphone open, and every phrase is handled as you finish it
- [Speaking](speak/README.md): have selected text read aloud
- [Phone](link/README.md): use a phone as the microphone
- [Canvas](apps/canvas/README.md): talk to an assistant that draws what it means

`gruve --help`, `gruve listen --help`, `gruve speak --help` and `gruve pair --help` list the commands.

**Settings and sign-ins** live under `~/.config/gruve`. Models and the xAI sign-in live under `~/.local/share/gruve`. Run `gruve migrate` to preview the [upgrade from an existing installation](docs/dictation.md#moving-an-existing-installation).

## Documentation

- [Techniques](docs/techniques.md): the rules, and which engines follow them
- [Improvements](docs/improvements.md): what to work on next
- [Glossary](CONTEXT.md): what the terms mean
- [Decisions](docs/adr): why things are the way they are

## Tests

```sh
core/python/run_tests.py                 # all Python, or name folders: hear shape
go test -buildvcs=false ./...            # Go; needs the mpv headers
(cd link/go && go test -race ./...)
(cd link && cargo test --locked)
(cd hear/listener && cargo test --locked)
cargo test --locked -p gruve-bar
```

The Rust parts are separate packages on purpose, so that each can be built without the others. The status bar uses [bunny-i3blocks](https://github.com/PsychedelicShayna/bunny-i3blocks), which cargo fetches.

## Licence

GRUVE is free software under the [GNU General Public License, version 2](LICENSE). Vendored code and the sound pack keep their own licences.
