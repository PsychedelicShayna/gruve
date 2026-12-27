# Sound

Short sounds that tell you where a dictation or conversation stands, so that you do not have to look.

## Try it

It needs PipeWire, and `clang` to build.

```sh
cd sound
cargo build --release --locked
target/release/gruve-sound learn
```

`learn` plays every sound with its meaning, then asks you to guess twelve of them. Press the number of your answer, space to hear it again, or `q` to stop. `gruve-sound play engine.listening error.send` plays single sounds.

## Beeps for dictation

`gruve-sound follow` plays a sound for each stage of a dictation until you stop it:

| You hear | The dictation service |
|---|---|
| `engine.listening` | records; you can speak |
| `engine.transcribing` | has closed the microphone and recognises |
| `engine.transcribed` | has the text and starts to clean it up |
| `engine.sent` | has delivered it |
| `engine.raw`, then `engine.sent` | delivered the raw text, because clean-up failed |
| `engine.closed` | has ended the dictation, because you cancelled it |
| `error.engine` | could not record, or stopped working |
| `error.transcribe` | could not turn the recording into text |
| `error.send` | could not deliver the text |
| `error.action` | could not carry out a command that takes the place of delivery |

An engine that delivers while you speak, such as Parakeet phrases, usually closes the microphone silently. You may hear `engine.transcribing` if it needs longer to finish.

It only reads the state that the service publishes on its control socket, and changes nothing there. It waits when the service is not running and comes back after a restart. If the service uses another socket, name it with `--socket`.

To start it with your session, copy the program to `~/.local/bin` and [`gruve-sound-follow.service`](gruve-sound-follow.service) to `~/.config/systemd/user`, then run `systemctl --user enable --now gruve-sound-follow`. If the dictation service already plays sounds of its own, remove `start` and `stop` under `[sounds]` in its configuration.

## Two families and a buzz

- **Glass** (`engine.*`), high and held: GRUVE itself. It listens, it recognised the text, it delivered it.
- **Bell** (`say.*`), lower and struck: the assistant. Bells that end *high* wait for you. Bells that come *home low* are finished.
- A **buzz** means that something broke. In `error.*`, one, two or three short buzzes, or a single long one, say what. A short buzz in `engine.raw` only means that clean-up failed.

[`packs/default/pack.toml`](packs/default/pack.toml) lists every cue with its meaning. The sounds are written as notes and synthesized when they are loaded. They have short, straight tones without glides, because speech detectors take glides for words.

## Your own pack

A pack is a folder with a `pack.toml`. It only needs the cues that you want to change:

```toml
format = 1
name = "Mine"
extends = "default"
root = "~/Sounds/mine"

[cue."engine.listening"]
file = "chirp.wav"
trim_db = -6.0

[cue."engine.sent"]
voice = "bell"
notes = "C5:80 .40 F5:120"
peak_dbtp = -24.0

[cue."engine.working"]
silent = true
```

- `voice` is `glass` or `bell`. In `notes`, `C5:80` is a note of 80 ms, `.40` a gap of 40 ms, and `buzz:100` a buzz.
- Files are WAV and lie in `root`, or beside `pack.toml` if there is no `root`.
- The loudest point of a sound lies between -60 and -2 dBTP. Many files are louder; lower them with `trim_db`.
- `extends` names another pack folder, or `default`. Like `root`, it starts from the folder of the pack.
- A broken cue keeps the sound of the pack below it and is mentioned in the log. An error cannot be made silent.
- Engine cues last at most 2 seconds, assistant cues 3.

Use it with `--pack`, for example `gruve-sound --pack ~/Sounds/mine learn`. `gruve-sound --pack ~/Sounds/mine check` lists length, peak and the most similar other sound of each. It fails if something is broken or two sounds are more than 90 % alike. That compares the tones between 200 Hz and 11 kHz over time and is only a guess at what an ear confuses. It does not line sounds up, so the same sound with a short pause in front is not recognised.

Keep your own pack outside of this repository. A test fails if there is an audio file here, or a pack without `publishable = true`.

## How it plays

Cues never overlap. Engine cues go first, with a pause of 120 ms between two cues. A passing remark such as "recognising" is dropped if it had to wait for more than 1.5 seconds, or if its text is already there. "Stop" fades out what plays, forgets the rest, and confirms.

Speech and cues share the speaker:

- An engine cue plays at once, and speech is 12 dB quieter meanwhile.
- A cue of the assistant waits for the end of the sentence, but never longer than 1.5 seconds. The next sentence is quieter while it plays.
- Speech that is ready while a cue plays starts 120 ms after it.
- `engine.listening` ends all speech that was asked for before it, also what was not heard yet, so that nothing talks into the open microphone.

A limiter keeps the sum of cues and speech below about -2 dBTP. The height between two samples is an
estimate, so an extreme signal can come out slightly louder. The limiter looks ahead, so everything
comes out one millisecond later.

The mixer runs inside the audio callback and never waits for anything. Tests give it a tape in memory instead of a speaker.

```sh
cargo test
```
