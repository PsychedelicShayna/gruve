# Improvements

An inventory from reading the older projects on 2026-12-23. The dictation and speech engines [have not been imported yet](../README.md), so most of these items apply once they are here. Nothing here has been built. Times marked *measured* come from one workstation and will differ elsewhere.

## 1. Dictation speed

The goal is for text to appear almost as soon as recording stops. Removing dead air before upload was the first step. Every cloud engine still does all its network work after stop. Soniox has the longest path:

> finish the recording → finish silence detection → upload → submit → poll → fetch text → filters → paste

AssemblyAI returns the text with the last poll. OpenAI and xAI answer the upload itself, so they do not submit or poll.

### Small fixes that keep this design

| Change | Why it helps |
|---|---|
| **Reuse one connection per dictation, opened while recording** | Each request opens a new one. *Measured*: 0.31 to 0.44 s to connect to Soniox and 0.32 to 0.37 s to AssemblyAI. Soniox needs at least four requests, so about 1.2 to 1.8 s of every dictation is spent connecting |
| **Poll faster at first** | AssemblyAI is checked every 1.1 s and Soniox every 0.5 s, so a finished transcript can sit unnoticed for that long. AssemblyAI's documented limits set how far this can go |
| **Compress before upload** | Audio goes up as uncompressed WAV at 256 kbit/s, about 1.9 MB a minute. FLAC is lossless and usually about half the size. It is only used today when OpenAI's size limit is exceeded |
| **Load the silence detector before the first recording** | It loads after start is pressed and before the microphone opens, on the first recording after an engine starts. *Measured*: about 0.15 s, so this is a small one |
| **Trim silence for xAI too** | It is the only cloud engine without it |

### The larger step: work during recording

Three ways to have most of the work finished by the time recording stops:

1. **Stream to the provider and hold the text until stop.** Send audio over a live connection as it is spoken. On stop, ask the provider to finalise and paste once. Soniox has a [`finalize` message](https://soniox.com/docs/stt/rt/real-time-transcription) and AssemblyAI has [`ForceEndpoint`](https://www.assemblyai.com/docs/streaming/turn-detection) for this. The provider keeps the whole context, so nothing has to guess where a sentence ends. Real-time models may be less accurate than batch ones; that has to be measured.
2. **Upload during recording, transcribe after stop.** This hides the upload but not the recognition. It keeps batch accuracy, if the provider accepts an upload whose length is not known in advance.
3. **Cut at pauses and transcribe the pieces.** Works with any batch engine. A cut in the middle of a thought costs accuracy at the join, and short recordings gain nothing.

In every case the recording on disk stays the source of truth. If the live path is known to have failed, the current batch path runs on it. If the outcome is unknown, technique 7 applies: keep the recording and say so.

### Measure first

There is no evaluation set, and the only timings are single runs on synthetic speech. A small set of consented recordings with correct transcripts, plus stop-to-text broken down by stage, would show which change matters and whether it costs accuracy.

## 2. Applying techniques everywhere

From the table in [techniques](techniques.md):

- **xAI speech waits for the entire file before playing.** The other voices start on the first line.
- **Eva Ears reloads its models for every session.** Keeping it resident would remove that wait, and the memory cost needs measuring.
- **xAI dictation retries after any error**, even when the first request may have succeeded. It should only retry when the request is known to have failed.
- **Whisper and Parakeet v3 recognise only after stop.** They could transcribe finished phrases during recording.
- **How text is cut into lines for speech** is fixed: punctuation first, then spaces. Different strategies have not been compared.

## 3. Structure

- **The dictation engines, speech engines and `eva-ears` still have to be imported.** The [decision record](adr/0001-one-repository.md) lists where each one goes.
- **The status bar block cannot be built from a public clone.** It depends on `bnuuy-rustblocks`, which is private. Importing that as a crate would fix it.
- **Engine names live in two places.** `bnuuy-stt` and `gruve-block` each hold a list of labels that must be kept in step. The controller could send the label with the engine name.
- **Tests do not run automatically.** There is no CI. It can start with `gruve-block` once that builds without private access.
- **Go is being replaced by Rust.** The Go parts are `bnuuy-tts`, the daemon in `apps/portal`, whose Rust replacement has begun, and one route in `eva-ears`.
- **Three transcription models are due to shut down on 2027-02-26**, according to OpenAI's notice as recorded when they were added: `gpt-4o-transcribe`, `gpt-4o-mini-transcribe` and `whisper-1`. `gpt-transcribe` is the replacement already in the selector. Check the notice again before removing them.
