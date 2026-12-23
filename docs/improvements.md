# Improvements

An inventory from reading the code on 2026-12-23. Nothing here has been built. Times marked *measured* come from one workstation and will differ elsewhere.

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

[`bench`](../bench/README.md) measures stop-to-text by stage, against stand-ins for the providers. What is missing is a measure of accuracy: a small set of consented recordings with correct transcripts would show whether a change costs any.

## 2. Applying techniques everywhere

From the table in [techniques](techniques.md):

- **The listener loads its models for every session**, also when dictation uses it as the Parakeet engine. Keeping it resident would remove that wait, and the memory cost needs measuring.
- **xAI dictation retries after any error**, even when the first request may have succeeded. It should only retry when the request is known to have failed.
- **Whisper does nothing early once a recording holds more than 28 s of speech.** Transcribing it in parts made slightly more mistakes. Parakeet v3 has no such limit.
- **Whisper and Parakeet v3 read the whole recording again at each pause.** For very long recordings it would be cheaper to read only what is new.
- **How text is cut into lines for speech** is fixed: punctuation first, then spaces. Different strategies have not been compared.

## 3. Structure

- **Some jobs are still done in more than one way**, because the code is in different languages. Sound is played by a library in Go and by starting `mpv` in Python. Recording exists in Python and in Rust. The phone receiver has its own code for pasting. Each needs one owner, in Rust.
- **Old names on disk have to change in one step.** Settings, sockets and stored sign-ins are in folders named after older projects. That needs a migration that moves them while nothing runs. The key that hides a stored sign-in contains such a name too, and must stay as it is.
- **A second phrase can overtake the first.** Pasting replaces the clipboard, even if the application has not yet taken the phrase before. An owner of the clipboard that sees when text is taken could wait for that.
- **The status bar cannot be built from a public clone.** It depends on `bnuuy-rustblocks`, which is private. Importing that as a crate would fix it.
- **Engine names live in two places**, `core/engines.py` and `apps/bar`. A test checks that they agree. The service could send the label with the engine name.
- **Tests do not run automatically.** There is no CI. It can start with everything except the status bar, which needs a private crate.
- **Go is being replaced by Rust.** The Go parts are the local voices with their player and clipboard reader, the phone receiver in `link/go`, whose Rust replacement has begun, and the agent pager.
- **Three transcription models are due to shut down on 2027-02-26**, according to OpenAI's notice as recorded when they were added: `gpt-4o-transcribe`, `gpt-4o-mini-transcribe` and `whisper-1`. `gpt-transcribe` is the replacement already in the selector. Check the notice again before removing them.
