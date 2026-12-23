# GRUVE

The Grand Unified Voice Engine: dictation, speech and voice control for a Linux desktop, in one repository. What makes one engine fast or reliable is written down and applied to the others.

**The stack is still being moved in.** The dictation and speech engines are the main parts still missing.

| Path | Role | State |
|---|---|---|
| [`apps/bar`](apps/bar) | i3blocks speech indicator and dictation engine selector | here |
| `engines/stt` | speech to text | not here yet; older version in the [`bnuuy-stt`](bnuuy-stt) submodule |
| `engines/tts` | text to speech | not here yet; older version in the [`bnuuy-tts`](bnuuy-tts) submodule |
| [`engines/dispatch`](engines/dispatch) | chooses which voice speaks | here |
| [`sound`](sound) | short sounds for dictation and conversation | here |
| [`link`](link), [`apps/phone`](apps/phone) | phone microphone and input, and the phone's app | here; the Go receiver is being replaced by Rust |
| `apps/eva-ears` | wake word and conversation listening | not here yet |
| [`archive/whiteboard`](archive/whiteboard) | the original voice whiteboard | here, for reference only |
| [`apps/canvas`](apps/canvas) | its replacement: a viewport for a voice assistant to paint on | here; the assistant is not connected yet |

The two submodules are private and will be removed when their code is imported. They are also older than the status bar block: selecting an engine from the bar and the Phonon voice need the versions still to come.

## Documentation

- [Techniques](docs/techniques.md): the rules, and which engines follow them
- [Improvements](docs/improvements.md): what to work on next
- [Glossary](CONTEXT.md): what the terms mean
- [Decisions](docs/adr): why things are the way they are, starting with [one repository](docs/adr/0001-one-repository.md)

## Tests

```sh
cargo test -p gruve-bar
```

This needs access to `bnuuy-rustblocks`, which is still private.
