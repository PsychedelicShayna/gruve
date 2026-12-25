# Folders are named for what they do

The older voice projects are taken apart, and every piece goes into a folder named for its job: `hear`, `transcribe`, `shape`, `deliver`, `speak` and so on. The [README](../../README.md) has the full list. This replaces the layout in [0001](0001-one-repository.md), which kept each project whole under a new path.

## Why

- **The old projects each did several jobs.** Dictation also managed sign-ins, filters and pasting. The listener also pasted, rewrote text and talked to agents. Side by side, they would have remained separate projects that happen to share a repository.
- **Duplicates only become visible when they are neighbours.** There were seven copies of the code that reads a phrase from the listener, and two of the rule for when a listener is stuck. Each now exists once.
- **A name should say what something is.** Nobody can guess what a project name contains.

## Rules

- **A folder is a job, not a program or a language.** One job can hold Python, Rust and Go until it is ported.
- **Python is one package, `gruve`.** `hear/vad.py` is `gruve.hear.vad`. Only `core/python` goes on `PYTHONPATH`, because names like `core` are too general to offer to every filter and agent that the service starts.
- **Each Rust package has its own workspace.** What one of them needs, such as the library of `apps/bar`, must not keep the others from being built.
- **Tests are beside the code they test.**
- **What someone runs or reads gets a new name. What an installation stores keeps its old one for now**: folders, sockets, stored sign-ins and engine ids. In Python the folders are in `core/paths.py`. The names of single files and programs are where they are used: search for `bnuuy`. The listener already has a new folder, `gruve/listener`; the older one is used while the new one has no models.

## Where the old projects went

| Older project | Now in |
|---|---|
| `bnuuy-stt`, dictation | `service`, `core`, `hear`, `transcribe`, `shape`, `deliver`, `apps/filter_studio` |
| the older listener | `hear/listener`, `transcribe/local/parakeet`, `service/listen`, `shape/styles`, `deliver`, `converse` |
| `bnuuy-tts`, local voices | `speak/local`, `speak/phonon`, `sound/player`, `deliver/clipboard` |
| `bnuuy-voice`, choosing a voice | `speak/dispatch`, `speak/cloud` |
| `voiceportald`, the phone receiver | `link`, `apps/phone` |
| `gruve-block`, the status bar | `apps/bar` |
| `voice-whiteboard` | `archive/whiteboard` |

## Consequences

- Installed programs and services still run from the old projects. Each is switched on purpose, not by this change.
- A repository that is itself installed must not simply be updated to this layout. The programs that run from it would be gone.
- Old filters that say `from bnuuy_stt` still work, through `core/python/bnuuy_stt.py`. That file goes when none is left.
