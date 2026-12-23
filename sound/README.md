# Sound

Short sounds that tell you where a dictation or conversation stands, so that you do not have to look.

This folder has the sounds. Nothing plays them yet.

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

Keep your own pack outside of this repository. A test fails if there is an audio file here, or a pack without `publishable = true`.

```sh
cargo test
```
