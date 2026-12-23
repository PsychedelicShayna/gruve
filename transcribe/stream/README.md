# GRUVE live dictation

This optional English dictation command uses Soniox by default. Choose AssemblyAI
with `--provider assemblyai`. It does not change the settings of other commands.

From the repository root, with the provider already signed in to GRUVE, run

```sh
cargo build --release --locked --manifest-path transcribe/stream/Cargo.toml
export PYTHONPATH="$PWD/core/python"
transcribe/stream/target/release/gruve-stream --wav speech.wav
transcribe/stream/target/release/gruve-stream --mic --provider assemblyai
```

Use a mono 16 kHz 16-bit PCM WAV. Replay follows the recording clock.
Only `--mic` starts the default PipeWire microphone with `pw-record`.
**Press Ctrl+C once to finish.** The command drains the recorder and waits for
the last provider confirmation. Once capture stops, another Ctrl+C cancels transcription and keeps the recording. It writes one transcript to standard output
and timing and recording details to standard error. It never types or pastes.

Use `--events` for the overlay instead of the plain transcript. Each output
line is a [dictation event](../dictation/src/lib.rs). Replace the entire preview
for a matching ID, even after reconnecting. Only a successful exit with
`done` and no pending entries can be used for delivery. Treat each session
as one submission. Keep the draft editable until then.

## What gets saved and sent

All input, including pauses, is saved in a private raw PCM file under
`$XDG_STATE_HOME/gruve/stream` (default `~/.local/state/gruve/stream`).
The path is printed at startup. Files are retained until you remove them.
An hour takes about 115 MB. To recover a recording as WAV, run

```sh
ffmpeg -f s16le -ar 16000 -ac 1 -i capture.pcm recovered.wav
```

The shared voice detector runs locally. The first speech opens a connection
and includes up to 750 ms of preceding audio. Two seconds of detected quiet
end that connection. A pause can last as long as needed.

The command retries a dropped connection with increasing delays for about a minute, replaying the current span
from disk under the same ID. Previously confirmed spans stay closed. A long
uninterrupted speech span can take time to replay and incur additional charges.
If retries fail, recording continues to disk until Stop and the command exits
with an error instead of submitting a partial transcript.
