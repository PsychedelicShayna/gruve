# eva-ears

`eva-ears` is a local speech-segment daemon: it listens to a microphone or WAV
file, rejects non-speech, runs ASR on accepted speech spans, and emits finalized
transcripts to stdout or a Unix socket.

The installed default home is:

```sh
~/.local/share/eva-ears
```

That directory holds the default config, Unix socket, routes, recipes, logs, and model
link:

- `~/.local/share/eva-ears/eva-ears.toml`
- `~/.local/share/eva-ears/eva-ears.sock`
- `~/.local/share/eva-ears/routes/`
- `~/.local/share/eva-ears/recipes/`
- `~/.local/share/eva-ears/models`

`EVA_MODELS_DIR` or `--models-dir` can override that location.

## Build

The build links the system's ONNX Runtime through `pkg-config`, version 1.24 or
newer. The speech models are not included.

```sh
cargo build --release
```

## Verify

```sh
cargo test
python3 -m unittest discover -s tests
EVA_MODELS_DIR=~/.local/share/eva-ears/models ./verify.sh target/release/eva-ears
```

The scripts and their tests need Python 3.11 or newer and the `requests` package.

`verify.sh` runs real clips through the binary and needs the models. It looks for
them in `models/` beside itself unless `EVA_MODELS_DIR` is set. Most are
generated with `espeak-ng`; [`fixtures/README.md`](fixtures/README.md) lists them
and says how to add your own recordings.

## Self Documentation

The binary is meant to be recoverable from itself:

```sh
target/release/eva-ears --help
target/release/eva-ears completions fish > ~/.config/fish/completions/eva-ears.fish
target/release/eva-ears config
target/release/eva-ears config --output -
```

`config` writes `~/.local/share/eva-ears/eva-ears.toml` when `--output` is
omitted. Use `--force` if you intentionally want to replace it. Use
`--output -` to print the embedded default config to stdout.

## Run On A WAV

```sh
target/release/eva-ears --source file:fixtures/known/jfk.wav --output stdout --format jsonl
```

## Run Live

JSONL output, one finalized speech segment per line:

```sh
eva-ears --source mic --output stdout --format jsonl
```

Plain transcript text:

```sh
eva-ears --source mic --output stdout --format text
```

Stop it with `Ctrl-C`. Diagnostic logs go to stderr; stdout is reserved for
transcripts so it can be piped into another process.

## Systemd User Unit

Preview the unit first:

```sh
eva-ears systemd print
```

Install, enable, and start it:

```sh
eva-ears systemd install --enable --start
```

Control it later:

```sh
eva-ears systemd status
eva-ears systemd restart
eva-ears systemd stop
eva-ears systemd start
```

## i3 Toggle And Routes

The i3 hotkey wrapper lives in the shared data directory:

```sh
~/.local/share/eva-ears/i3eva.py
```

Bind `$mod+Home` to it:

```sh
bindsym $mod+Home exec --no-startup-id ~/.local/share/eva-ears/i3eva.py
```

When `eva-ears` is already running, it sends `SIGUSR1` to toggle mute/unmute.
When it is not running, it starts the active route and then starts the daemon.

Pick the active route with:

```sh
evaroute
evaroute --list
evaroute --set composer-please:default
evaroute --set dictation:paste
evaroute --set acp-dictation:bash-raw
evaroute --set acp-dictation:terminal
evaroute --set terminal-grok-acp:composer-to-grok
evaroute --set grok-tts:chat-submit
evaroute --set grok-tts:intent-submit
```

Routes live under `~/.local/share/eva-ears/routes/<route>/` and each route owns
its own `main.py` plus `route.toml`. The active route is:

```text
~/.local/share/eva-ears/routes/active.toml -> <route>/route.toml
~/.local/share/eva-ears/routes/active-preset
```

The old `~/.local/bin/eva-ears-toggle` path remains only as a compatibility shim
to `i3eva.py`.

Wrapper commands:

```sh
~/.local/share/eva-ears/i3eva.py --status
~/.local/share/eva-ears/i3eva.py --restart
~/.local/share/eva-ears/i3eva.py --stop
~/.local/share/eva-ears/i3eva.py --print-default-config
```

A short sound can play when listening starts and stops. None are included. Put
`start_record.mp3` and `stop_record.mp3` in `~/.local/share/eva-ears/sounds/`, or
set `start` and `stop` under `[sounds]` in `i3eva.toml` to any files `mpv` can
play. A missing file means no sound, and `enabled = false` turns both off.

The default socket is `~/.local/share/eva-ears/eva-ears.sock`; wrapper logs go
to `~/.local/share/eva-ears/i3eva.log` and route logs go to
`~/.local/share/eva-ears/route.log`.

## Routes And Recipes

See `routes/README.md` for the route system. `recipes/README.md` contains the
lower-level reusable socket/API/ACP helpers that routes import:

- desktop paste/type actions with `xdotool`
- xAI Responses or Chat Completions rewriting
- Grok 4.3 Responses chat with bnuuy clipboard TTS playback
- raw ACP dictation through `~/.grok/agents/composer-dictation*.md`
- xAI rewriting followed by desktop output
- Grok ACP session input using the same `grok agent ... stdio` shape as `bnuuy-please`
- `composer-please`, a route-local voice UI for a Composer ACP pager with a
  visible pending prompt queue and `dictation:paste` fallback while hidden

## Microphone Device

The mic source uses ALSA `arecord`:

```sh
arecord -L
```

Pick the device name you want and set it in
`~/.local/share/eva-ears/eva-ears.toml`:

```toml
[capture]
device = "default"
```

## Mute Toggle

Send `SIGUSR1` to toggle mute/unmute while it is running:

```sh
kill -USR1 "$(pgrep -n eva-ears)"
```

## Output Sink

Stdout is the explicit terminal/debug sink:

```sh
eva-ears --source mic --output stdout --format jsonl
```

A Unix socket sink is also accepted:

```sh
eva-ears --source mic --output unix:~/.local/share/eva-ears/eva-ears.sock --format jsonl
```
