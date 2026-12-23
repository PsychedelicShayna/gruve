# One repository for the whole voice stack

> The layout below was replaced by [0002](0002-folders-by-function.md) before all parts had been imported. The rest still holds.

Every component of GRUVE lives in this repository. The older voice projects are imported and developed here from then on. This replaces the submodules GRUVE started with.

## Why

- **A technique has to reach every engine.** With a repository per component, sharing one meant a change in each, a release order between them, and a pin to move here afterwards. In one repository it is one change with one review.
- **Shared code needs a home.** The list of engine names, for example, exists twice today and has to be kept in step by hand. A crate in `crates/` can be used by every Rust component directly.
- **The parts only work together.** The status bar needs commands that a particular version of the dictation controller provides. One commit can now describe a set of parts that match.

## How components arrive

Each one is imported as a **snapshot without its old history**. GRUVE is public and the older repositories are private, so their history would have to be checked commit by commit for credentials, addresses and recordings. A snapshot only needs one check, of the files being added. The old repositories keep their history.

The imported code is a starting point and a reference. It is not a specification, and it can be rewritten.

## Languages

**Rust is the main language.** It suits long-running audio work, and one language is what makes shared crates possible. Existing Go code is replaced over time and no new Go is added.

**Python or Lua** is for parts that should change quickly without compiling, such as the filters applied to a transcript.

Platform code follows its platform: the Android app is Kotlin.

## Layout

| Path | What | Comes from |
|---|---|---|
| `crates/` | Rust crates, including shared libraries | `gruve-block`, already here |
| `engines/stt` | speech to text | `bnuuy-stt` |
| `engines/tts` | text to speech | `bnuuy-tts` |
| `engines/dispatch` | chooses which voice speaks | `bnuuy-voice` |
| `apps/portal` | phone microphone and input: daemon and Android app | `voiceportald` |
| `apps/listener` | listening all the time, without a wake word | an older listener |
| `apps/whiteboard` | the original whiteboard, kept as reference | `voice-whiteboard` |
| `apps/canvas` | the new viewport, written from scratch | new |

## Consequences

- The `bnuuy-stt` and `bnuuy-tts` submodules stay until the pull request that imports each one removes it.
- Everything imported becomes public. Credentials, personal details, real addresses, voice recordings and transcripts must be removed before the import is committed, because deleting them later leaves them in the history.
- Installed launchers and services still run from the old locations. Importing a component does not move them; switching is a separate step for each one.
- `gruve-block` depended on a private crate at first, so this repository could not be built from a public clone alone. That crate is now the public library [bunny-i3blocks](https://github.com/PsychedelicShayna/bunny-i3blocks).
