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

**Graph post-processor**: a preset that is a folder whose graph is the file `main.graph.py`. When it was made with nodes and wires, that file is compiled from `main.graph.coco`, which is the one to edit. It is selected by the folder's name. A graph calls another graph only through that folder's `main.graph.py`.

**Node**: a function that is drawn as a box: inputs on the left, outputs on the right. Built-in nodes are in `nodes/prelude.py`. A **node of your own** is a graph that is used as a node.

**Wire**: carries a value of one type from an output to an input. It can be empty, and then a node that needs the value does not run.

**Property**: a setting of a node. It is either a value or an input, which gives it a socket.

**Pass through**: return an input of a node as one more output, unchanged.

**Node preset**: saved values for one kind of node, for the editor only. Not to be confused with a preset, which is a set of filters.

**Action**: a final preset stage that acts on the transcript itself, so nothing is pasted.

**Input method**: the program that puts the final text into the focused window.

**Technique**: a rule in `docs/techniques.md` that every suitable engine should follow.
