# Techniques

Rules that made one engine better and should hold for every engine they suit. When adding an engine, go through this list. When a new trick works, add it here with the place it was proven.

The dictation and speech engines these rules come from [have not been imported yet](../README.md), except for the Eva Ears listener, which is in [`apps/eva-ears`](../apps/eva-ears). Names such as `bnuuy-tts` are the older projects, as they were on 2026-12-23. That is newer than the two submodules pinned here: they have no Phonon, and their only dictation engines are xAI and Eva Ears.

## Speed

**1. Play the first piece while making the next.** Split text into sentence-sized lines, synthesise one, start playing, and use its playback time to prepare the next. Text-to-first-sound then depends on one line, not the whole text, and CPU use is spread out.
Proven in `bnuuy-tts` with Kokoro and Phonon.

**2. Keep one engine resident.** Load the selected engine once and keep it between uses. Release it when another is selected, so memory holds one engine, not all of them.
Proven in `bnuuy-tts` and in the local engines of `bnuuy-stt`.

**3. Open the microphone before the model is ready.** Record to disk immediately and let the model catch up. Otherwise a cold start loses the opening words.
Proven in `bnuuy-stt` local engines.

**4. Do not send dead air.** Silences of 1.2 s or more shrink to 0.5 s in the copy that is uploaded. Shorter pauses stay, because they help recognition. An all-silent recording is not sent.
Proven in `bnuuy-stt` for AssemblyAI, Soniox and OpenAI.

**5. Do the work while the user is speaking.** Anything that waits for stop is felt as delay. Nemotron and the Eva engines recognise speech during recording. AssemblyAI, Soniox, OpenAI, Parakeet v3 and Whisper only detect silence then, and do the rest after stop. xAI dictation does nothing until stop.
Proven only in part. See [improvements](improvements.md).

## Reliability

**6. Never lose a recording.** The original audio is kept unmodified, and failures say where it is.

**7. Never repeat a request that may have succeeded.** If the outcome of an upload or submission is unknown, report it. Repeating it can bill or transcribe twice.
Not followed by xAI dictation, which retries after any error.

**8. Show only what is true.** The status bar follows the controller's published state. It does not assume that a command worked.

**9. A failed action must not become typing.** If a filter fails in a preset that delivers text, deliver the raw transcript. If any stage fails in a preset that ends in an action, deliver nothing, because the transcript was a command.

## Who follows what

| Engine | 1 | 2 | 3 | 4 | 5 |
|---|---|---|---|---|---|
| Kokoro | yes | yes | n/a | n/a | n/a |
| Phonon | yes | yes | n/a | n/a | n/a |
| xAI speech | **no**, waits for the whole file | n/a | n/a | n/a | n/a |
| AssemblyAI, Soniox, OpenAI | n/a | n/a | **no**, silence detector loads first | yes | **silence detection only** |
| xAI dictation | n/a | n/a | n/a | **no** | **no** |
| Nemotron | n/a | yes | yes | n/a, runs locally | yes |
| Parakeet v3, Whisper | n/a | yes | partly, silence detector loads first | n/a, runs locally | **silence detection only** |
| Eva Ears, Eva Live | n/a | **no**, loads every session | partly, recogniser loads on the first phrase | n/a, runs locally | yes |
