# Segmented dictation

In **Segmented**, GRUVE listens for pauses, sends overlapping pieces to a
file recognizer, and joins them in recording order. **After stop** gives a
file recognizer the recording as one job. Provider **Streaming** sends audio
to an ongoing recognition session and lets the provider revise its answer.

Use `gruve engine segments-assemblyai`, `gruve engine segments-soniox`, or
`gruve engine segments` for the default AssemblyAI, Soniox or Grok route.
For another file model, prefix its [engine name](../../docs/dictation.md)
with `segmented/`, for example `gruve engine segmented/assemblyai/universal-2`
or `gruve engine segmented/local/whisper-small`. A custom engine command
with the same id still takes precedence.

The service defaults to a preferred cut after 6 seconds and a hard limit
of 10 seconds. Each provider can have its own settings. By default it keeps
two seconds of padding on either side of detected speech. A fully silent
recording stays local. If the speech detector is unavailable, GRUVE warns,
retains the untrimmed audio and still requires a detected piece before
upload. A missing cutter prevents recording in this mode. A timeout or
cancellation stops pending jobs without starting a second submission. Cloud
retry pauses suspend the service's final recognition timeout. If an individual
piece is missing after the cutter finishes normally, the service can submit
the archived recording again to the same model, which can incur another
charge. It never appends that answer to a half-finished transcript.
Local recognizers use one worker, so slower models can build up a backlog.

The service can change the recording gate and the pause finder separately.
The gate decides what reaches the pause finder. The pause finder chooses
which pieces meet its speech or level threshold. A high level can skip
quiet words entirely, even with the gate off. GRUVE warns if no span
qualified or a sample of the gaps contains sound close to the custom
pause floor. It keeps an uncut local recovery WAV when a
custom gate trims the audio. Use the level pause finder with the speech
model off for model-free cuts. See [Audio controls](../../docs/dictation.md#audio-controls).

## Standalone recorder

This standalone command only records when started with `--mic`. It prints one
transcript on stdout and never types into another application. It uses the
same saved sign-ins as the existing cloud clients. It requires Python 3.11+
and PipeWire for microphone capture.

From the repository root, build the detector once.

```sh
cargo build --release --locked --manifest-path hear/segments/Cargo.toml
```

Choose a file (16 kHz mono, signed 16-bit PCM WAV) or the default microphone.

```sh
PYTHONPATH="$PWD/core/python" python3 -P -m gruve.transcribe.dictation --provider soniox --wav speech.wav --realtime
PYTHONPATH="$PWD/core/python" python3 -P -m gruve.transcribe.dictation --provider assemblyai --mic
```

**Press Ctrl-C once to stop.** Microphone capture continues for 320 ms to
catch a word in progress. WAV input ends at EOF or Ctrl-C. A file cannot
supply sounds beyond its end. Without `--realtime`, file processing runs
as fast as possible. Use `--provider xai` for Grok or `--provider openai` for GPT-4o mini
transcription. Pick a specific file model with `--model`, for example
`--provider local --model parakeet-tdt-0.6b-v3`. The standalone OpenAI
default remains the mini model. The command opens a provider connection when recording starts
and reuses available connections for later files. Idle time sends no audio.
The language defaults to English. xAI handles language selection itself. Use `--language auto`
for Soniox automatic detection. AssemblyAI requires a fixed language here
because short segments can contain too little speech for language detection.

A pause of 320 ms closes the current recording even when short. After
`--soft 8` seconds, 128 ms of quiet is enough. At `--hard 15` seconds the
recorder cuts regardless, rounding down to a 16 ms frame. If speech continues,
the next file repeats 2.4 seconds. The soft limit is at least one second
and at most the hard limit, which must be between 5 and 30 seconds.
Idle silence opens no files or requests. There is no session timer.

Up to four separate requests run concurrently. The draft joins matching
words only where audio overlaps. If no reliable match is found, both pieces
stay visible. Use `--events` to receive ordered JSON lines of
`DictationEvent` instead of the final text. Replace entries by id and read
in ascending id order. A pending entry at Done means recognition failed.
Check the exit status before delivering any text.

Audio stays in a private session directory under
`$XDG_STATE_HOME/gruve/dictation` (default `~/.local/state/gruve/dictation`)
until success. Failure leaves the files there, prints the location on stderr
and withholds incomplete final text. The recovery.json file includes ranges and successful replies. Each missing numbered WAV can be replayed
with `--wav`. Replaying can incur a new charge.

Run the checks after building the release binary.

```sh
cargo test --locked --manifest-path hear/segments/Cargo.toml
python3 core/python/run_tests.py transcribe/dictation
```

## Show the overlay

Build the X11 window with
`cargo build --release --locked --manifest-path apps/overlay/Cargo.toml`.
Add `--overlay` to the batch command to see speech as it arrives. The
command still prints only the final transcript unless you choose `--events`.

Other producers can send the same replacement events to
`PYTHONPATH="$PWD/core/python" python3 -P -m gruve.transcribe.dictation.preview --overlay`.
The filter waits for Done and EOF. It prints the ordered text once if every
entry has been recognized. Producers must leave a pending entry on failure,
including a capture failure after a successful reply. Without `--overlay`
the filter writes conversation envelopes for `gruve-overlay play /dev/stdin`.

## Optional decisions

Build with `cargo build --release --locked --manifest-path converse/judge/Cargo.toml --bin gruve-joins`.
Add `--judge` to send short excerpts of adjacent transcripts to Jev through
OpenRouter using the saved sign-in. Without this switch no text goes to a
decision service. Neither mode runs a general cleanup filter.

The recorder determines whether the audio overlaps. The judge can approve
an alternative join for a repeated phrase with matching ends and one
differently recognized word. A capital at the start of the next clip is
allowed. The proposal keeps the spelling and capitalization of that clip.
The candidate filter skips digits, common English cardinal numbers and
words immediately following such amounts inside each excerpt.
For contextual corrections, the draft considers similar words heard in the
next segment, including names spelled one letter at a time. It can combine
two short fragments of a name. For example, a later “spelled M A R C” can
correct “Mark” in the previous segment. Each request includes at most 24
words on each side. The model must agree that later speech clarifies the
earlier term (at least 0.90) and that the proposed reading is right (at
least 0.95). It returns probabilities, never free-form text. If the
supporting words change, the draft restores the original reading.

The draft accepts revisions only while recognition is underway. A late
decision cannot hold up Stop, so the final pair may keep its deterministic
join. This also happens when the service is unavailable or its queue fills.

## Spoken changes of mind

By default GRUVE keeps both parts of “Tuesday, no, Wednesday” even with
`--judge`. Add `--resolve-corrections` to keep just “Wednesday”. This
independent option runs locally, with no extra service or sign-in.

The rule recognizes a weekday followed by another weekday, or a month
followed by another month. The cues are “no”, “I mean”, “make that”,
“no, I mean” and “no, make that”. The old and new words can be in one
result or up to four segment boundaries apart. For “I mean” and “make
that” alone, GRUVE looks for punctuation or a clip boundary before the cue.

The rule relies on English wording, capitalization and punctuation. It
skips likely negations and new clauses, which can also leave a real
correction unresolved. Ambiguous speech can still be misread. Names,
quantities and general rewrites remain outside this rule.

For example, “We’re open Monday, no Tuesday.” can become “We’re open
Tuesday.” If you use “no” to list exclusions, leave this option off.
