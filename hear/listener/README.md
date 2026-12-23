# The listener

`gruve-listen` hears a microphone or a WAV file all the time. It cuts the sound into phrases, drops music and noise, transcribes the rest on this computer with Parakeet, and writes each finished phrase to stdout or a Unix socket. It has no wake word: everything said while it is not muted is transcribed.

`gruve listen` starts it together with something that uses the phrases; see [docs/listening.md](../../docs/listening.md). Dictation's two Parakeet engines start it by themselves.

## Build

The build links the system's ONNX Runtime through `pkg-config`, version 1.24 or newer. The speech models are not included.

```sh
cargo build --release --locked
install -Dm755 target/release/gruve-listen ~/.local/bin/gruve-listen
```

## Settings

The settings, models and socket are in `~/.local/share/gruve/listener`, or in `$GRUVE_LISTENER_HOME`.

- `listener.toml`: the settings. `gruve-listen config` writes the default ones there, and `gruve-listen config --output -` prints them.
- `models/`: the models. `GRUVE_LISTENER_MODELS` or `--models-dir` names another place.

The microphone is read with ALSA's `arecord`. `arecord -L` lists the devices; put the name of yours under `[capture]` as `device`.

## Use it by itself

```sh
gruve-listen --source mic --output stdout --format text
gruve-listen --source file:fixtures/known/jfk.wav --output stdout --format jsonl
```

`--output unix:/path.sock` sends the phrases to a socket that something else is already listening on.

Ctrl-C or SIGTERM ends it. Everything recorded until then is still transcribed, so it can take a moment. Messages go to stderr, so stdout can be piped.

SIGUSR1 mutes and unmutes it. Muting in the middle of a phrase discards that whole phrase, also the words before the mute. This is deliberate: someone who mutes to say something private should not find the start of it transcribed. A phrase has ended after about a second of silence, and phrases that ended before the mute are still transcribed.

`gruve-listen systemd install --enable --start` runs it as a user service, and `gruve-listen systemd print` shows the unit first. The service needs a program that is already listening on its socket, or it fails and tries again. `gruve listen` is something else: it starts a listener of its own together with a program that receives the phrases. If you have an always-on listener from before GRUVE, disable it first, because both would use the microphone, and move its folder as described below, because the service looks only in the new one.

## Moving from an older listener

GRUVE's own commands use the older folder until the new one has models; `gruve-listen` by itself does not. To move for good, stop the older listener, make sure that `~/.local/share/gruve/listener` does not exist, and rename the older folder to that. In it, rename the settings file to `listener.toml` and the settings of `gruve listen` to `listen.toml`. Both can name the older folder or socket, for example as `sink`; change those too. The variables all start with `GRUVE_LISTENER_` now. The older ones are not read any more, and a route of your own does not get them either. `gruve-listen completions fish` prints completions for a shell.

## Check it

```sh
cargo test --locked
GRUVE_LISTENER_MODELS=~/.local/share/gruve/listener/models ./verify.sh target/release/gruve-listen
```

`verify.sh` runs real clips through the program and needs the models. Most clips are generated with `espeak-ng`; [fixtures/README.md](fixtures/README.md) lists them and says how to add your own recordings.
