# GRUVE

The Grand Unified Voice Engine: one repository for the voice stack, and one set of techniques applied to every engine in it.

## Language

**Part**: one job of the stack, with a folder that is named for it. See the table in the [README](README.md).
_Avoid_: component, module, the names of older projects

**Service**: the background program that runs dictation. It starts engines and follows each recording until its text is delivered.

**Listener**: the program that hears speech, cuts it into phrases and transcribes them on this computer. It has no wake word: while it runs and is not muted, it transcribes everything.
_Avoid_: wake word engine

**Phrase**: what is said between two pauses, as the listener hands it over.

**Route**: the program that receives the listener's phrases and does something with them.

**Engine**: something that turns speech into text or text into speech. It can be a local model or a cloud provider.
_Avoid_: backend, model (when the whole engine is meant)

**Voice**: one way an engine can sound, for example a Kokoro voice or one of xAI's.

**Dispatcher**: the part that speaks with the voice that was chosen, and starts the engine for it. It is not an engine itself.

**Batch engine**: a speech-to-text engine that receives one recording after stop and returns one transcript.

**Live engine**: a speech-to-text engine that delivers each phrase while recording continues.

Some engines are in between: Nemotron and Parakeet recognise speech during recording and deliver the text after stop.

**Resident**: loaded once and kept in memory between uses.

**Dead air**: a stretch of a recording in which nobody is speaking.

**Stop-to-text**: the time from pressing stop to the text appearing. It includes filters and the input method.

**Text-to-first-sound**: the time from requesting speech to hearing it.

**Preset**: an ordered set of filters applied to a transcript before delivery.

**Action**: a final preset stage that acts on the transcript itself, so nothing is pasted.

**Post-processor**: a Python function of what was said, made in the graph editor of `apps/nodes`. It decides everything that happens to the words, also where they go. An entry in the menu of presets can run one.
_Avoid_: pipeline, which suggests a line

**Node**: a function with one common form that a post-processor is made of. It can be code, or a graph of other nodes.
_Avoid_: step, stage, block

**Wire**: what one node gives to another. It has the name that stands before `:=` in the code.

**Rule**: the word for what happens where wires meet: `first`, `prefer`, `every`, `queue` or `each`.

**Rehearsal**: a run in which nothing leaves the post-processor and no model is asked. It says what would have left.

**Input method**: the program that puts the final text into the focused window.

**Technique**: a rule in `docs/techniques.md` that every suitable engine should follow.
