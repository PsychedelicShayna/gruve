# Speaking

Reads text aloud. Two programs work together:

- **`gruve-voices`** (`speak/local/`, Go) speaks with voices that run on this computer: Kokoro, and Phonon through its small helper in `speak/phonon/`. It is a service that keeps one voice loaded. It plays through `sound/player` and reads the selected text through `deliver/clipboard`.
- **`gruve speak`** (`speak/dispatch/`, Python) lets you choose between those voices and the ones at xAI (`speak/cloud/`), and makes sure that only one of them speaks at a time.

## Install

```sh
make -C speak install
make -C speak models
install -Dm644 speak/gruve-voices.service ~/.config/systemd/user/gruve-voices.service
mkdir -p ~/.config/bnuuy-tts && cp --no-clobber speak/config.example.toml ~/.config/bnuuy-tts/config.toml
python3 speak/dispatch/install-source.py            # the gruve command and its service
```

`make install` needs Go (the version in `go.mod`), Rust, a C toolchain, pkg-config and the libmpv development files. It puts `gruve-voices` and `gruve-phonon` in `~/.local/bin`. Keep them together: the service looks for the helper beside itself. It restarts nothing and changes no selected voice.

`make models` downloads the files below, checks each against a pinned SHA-256, and never replaces an existing file. `speak/scripts/fetch-models kokoro` or `phonon` fetches one set. The service needs the Kokoro voice file to start. Kokoro also needs the `koko` program from [Kokoros](https://github.com/lucasjinreal/Kokoros), which is not included. Phonon is offered only when both its helper and its model exist, so restart the service after installing them.

For the smaller picker and for completion in fish:

```sh
install -Dm755 speak/scripts/kokoswap ~/.local/bin/kokoswap       # needs a configuration file
install -Dm644 speak/completions/gruve-voices.fish ~/.config/fish/completions/gruve-voices.fish
```

`install-source.py --hotkeys` also puts the two key bindings from `speak/dispatch/integration/i3.conf` into an existing i3 configuration, and keeps a backup. No installer starts a service:

```sh
systemctl --user daemon-reload
systemctl --user enable --now gruve-voices.service gruve-speak.service
```

xAI's voices need a sign-in, described in [docs/dictation.md](../docs/dictation.md), and `mpv`. The picker needs `rofi`. Reading the selected text needs `xclip` or `xsel` on X11 and `wl-paste` on Wayland.

Settings and state still live in folders called `bnuuy-tts` and `bnuuy-voice`, and some variables start with `BNUUY_`. Those names are from before GRUVE and are temporary: running installations depend on them.

## Choose a voice and speak

```sh
gruve speak select                      # choose from a list
gruve speak choose local:phonon-31m     # choose by name
gruve speak toggle                      # read the selected text, or stop
gruve speak stop
gruve speak status
gruve speak voices                      # every voice; --refresh asks xAI again
```

`toggle` reads whichever of the selected text and the clipboard changed last. If both changed since it last looked, it takes the clipboard. Pressing it again stops.

Choosing a Kokoro voice opens a card before anything changes. `Select` accepts it. Its speed (0.5 to 2.0) and initial silence (0 to 100 tokens) can be changed there, also for the voice in use; Escape discards the changes. The choice and these settings are kept in `~/.local/state/bnuuy-voice/selection.json`.

All voices start before the whole text is ready. For xAI the text is split at the ends of sentences, blank lines and list items. The first sentence is requested alone and plays as soon as it arrives, unless it is shorter than 40 characters. Longer pieces follow, two requests at a time. If one fails, what came before it is still played and the error is reported. The sound is not written to disk.

If the state of the local voices cannot be read, `gruve speak` refuses to start rather than risk two voices at once.

## Use the local voices directly

```sh
gruve-voices say "short text"
echo "longer text" | gruve-voices say
gruve-voices say --primary                   # the selected text
gruve-voices use af_nicole speed=0.88        # change the loaded voice
gruve-voices voices                          # with their defaults and language
gruve-voices status
gruve-voices stop                            # stop, but keep what is queued
gruve-voices clear                           # stop and forget it
```

`say --voice X` switches first if X is not loaded. `gruve-voices selection` prints the text that `toggle-primary` would read; `gruve speak` uses it too, so both agree on what is newest.

`scripts/kokoswap` is a smaller picker for the local voices only. It also makes the chosen voice the default in the configuration file.

Other programs can send text to `$XDG_RUNTIME_DIR/bnuuy-tts/sockets/active.sock`:

```sh
printf '%s' 'Text to speak' | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/bnuuy-tts/sockets/active.sock"
```

## How the local voices work

The text is split into lines the length of a sentence. Kokoro gets them through `koko stream`; Phonon gets one at a time through `gruve-phonon`. Both produce the same 24 kHz mono sound.

Exactly one voice is loaded. The service starts with `daemon.default_voice`, or with the first voice in the alphabet if that one is missing. All 28 English and three Spanish styles in the installed voice file can be used without configuring them; [kokoro-voices.md](kokoro-voices.md) lists them. Kokoro v1.0 has no German voice.

A `[voice.<name>]` section gives a style another name, speed or socket. `enabled` in it is ignored; it is left from when several voices were loaded.

Changing the voice stops playback, forgets queued speech, waits for the old process to end and starts the new one. If that fails, the previous voice comes back with its settings. Choosing the same voice with the same settings does nothing.

`phonon-31m` speaks only English, needs no section and takes no settings. It needs `audio_rate = 24000`, `audio_channels = 1` and `audio_format = "floatle"` under `[player]`.

`BNUUY_TTS_CONFIG` names another configuration file, and `BNUUY_TTS_BIN` tells `gruve speak` to use another program. The log is in `journalctl --user -u gruve-voices.service`.

## Models

No model files are kept in this repository. They come from their publishers:

| Files | Source | Licence |
|---|---|---|
| `voices-v1.0.bin`, `kokoro-v1.0.onnx` | [kokoro-onnx release `model-files-v1.0`](https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0), converted from [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) | Apache 2.0 for the Kokoro weights and voices; MIT for the kokoro-onnx project |
| `config.json`, `tokenizer.json`, `model.q8.gguf`, `default-voice.safetensors` | [Phonon 31M English, pinned revision](https://huggingface.co/gradium/phonon-31m-en/tree/92741c5b07d085ff840e26fea8ce43110b87852f) | Apache 2.0 |

Kokoro's authors also credit [CC BY training audio](https://huggingface.co/hexgrad/Kokoro-82M#training-details). The larger Phonon models are CC BY-NC, so check the licence before switching to one.

## Test

```sh
go test ./speak/... ./sound/... ./deliver/...
core/python/run_tests.py speak
```

The tests use stand-ins. They play nothing and need no network, models or running service.
