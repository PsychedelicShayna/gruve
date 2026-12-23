# GRUVE

The Grand Unified Voice Engine: one repository for the voice stack, and one set of techniques applied to every engine in it.

## Language

**Component**: one part of the stack with its own directory under `crates/`, `engines/` or `apps/`. Several began as separate projects and are still being imported.
_Avoid_: module, package

**Snapshot**: the files of an older project as they were on the day of import, without that project's history.

**Engine**: something that turns speech into text or text into speech. It can be a local model or a cloud provider.
_Avoid_: backend, model (when the whole engine is meant)

**Dispatcher**: the component that chooses which voice speaks. It is not an engine itself.

**Batch engine**: a speech-to-text engine that receives one recording after stop and returns one transcript.

**Live engine**: a speech-to-text engine that delivers each phrase while recording continues.

**Resident**: loaded once and kept in memory between uses.

**Dead air**: a stretch of a recording in which nobody is speaking.

**Stop-to-text**: the time from pressing stop to the text appearing. It includes filters and the input method.

**Text-to-first-sound**: the time from requesting speech to hearing it.

**Preset**: an ordered set of filters applied to a transcript before delivery.

**Action**: a final preset stage that acts on the transcript itself, so nothing is pasted.

**Input method**: the program that puts the final text into the focused window.

**Technique**: a rule in `docs/techniques.md` that every suitable engine should follow.
