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

## Live: speech as events

```sh
gruve-listen live --source file:fixtures/known/jfk.wav
```

It prints the [shared events](../../core/events), one JSON line each, for a program that must react while somebody still speaks:

| Event | When |
|---|---|
| `mic.up`, `mic.down` | audio arrives, or stopped arriving: nothing for 2 s, or the recorder or the file ended |
| `speech.start` | somebody began to speak |
| `speech.level` | ten times a second until the end, also while earlier speech is being transcribed |
| `speech.end` | after 0.75 s of silence, or after 20 s of speech. `to` is where the silence began |
| `text.segment` | the text of that speech. It is empty if there were no words |
| `text.failed` | the recogniser broke, or is so far behind that 16 pieces already wait |

Positions count samples, 16,000 a second. They go on when the microphone is closed and opened again, so none is used twice. `seq` and the segment numbers begin at 1 whenever the program starts.

If the events are not read, about a minute and a half of speech is held back. Then the program ends, and closes the microphone. If the program that reads them is gone, the microphone closes within a second, also in silence, and the program ends as soon as the recogniser is done with what it has begun.

A file plays at the pace of speech, so it can stand in for a microphone.

SIGUSR1 mutes and unmutes here too, but it does not discard a phrase: muted sound counts as silence, and the words before the mute are still transcribed and can be read back.

### Control

With `--control PATH` the microphone stays closed until another program opens it. That program connects to the Unix socket at PATH and sends one JSON line per request:

| Request | Answer |
|---|---|
| `{"microphone":"open"}` | `"done"` |
| `{"microphone":"close"}` | `"done"`, once the recorder has ended. The last `speech.end` and texts can still follow. There is no `mic.down` |
| `{"samples":{"from":5600,"to":36000}}` | `{"samples_from":5600}` and a newline, then signed 16-bit little-endian samples. The connection closes after the last one |
| `{"samples":{"from":5600}}` | the same, but the samples go on as they are heard, until the microphone closes or you disconnect |
| `{"recognise":{"samples":48000}}` and a newline, then so many samples in the same format | `{"text":"…"}`, empty if there were no words. It needs no microphone |

Whatever cannot be done is answered with `{"error":"…"}`.

A recording of more than 21 s is recognised in pieces, cut where nobody speaks, or after 20 s if somebody speaks without a pause. If one piece fails, the answer is an error. A piece without words, like a cough, adds nothing to the text, and the answer does not say so. Whatever is shorter than a second is filled up with silence, because the recogniser tends to make up a word otherwise. Live speech goes first: it waits for one piece at most. If you disconnect, the rest is not recognised. If a recording that you announced does not go on for 3 s, you get an error and the connection closes.

The last 15 s can still be asked for, and speech as a whole until 15 s after its end. This is kept in memory only, never on disk. Once the microphone is closed it cannot be asked for any more; whoever is reading still gets the rest. If fewer samples come than you asked for, the microphone was closed, or you read nothing for a few seconds or fell 15 s behind.

## Check it

```sh
cargo test --locked
GRUVE_LISTENER_MODELS=~/.local/share/gruve/listener/models ./verify.sh target/release/gruve-listen
```

`verify.sh` runs real clips through the program and needs the models. Most clips are generated with `espeak-ng`; [fixtures/README.md](fixtures/README.md) lists them and says how to add your own recordings.
