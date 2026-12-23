# bnuuy-voice

Personal workstation voice kit: independent bnuuy-stt controller, optimized bnuuy-tts Kokoro daemon, and bnuuy-voice local/xAI speech picker and playback owner. This is a real native-runtime ZIP, not a universal Linux executable or a source-only substitute. No services, recording, playback, desktop typing, or compositor changes happen during fresh installation.

## Contents and limits

- Linux native `bnuuy-tts` and existing `koko`, built/installed on the machine recorded in MANIFEST.json. Compatible glibc, libmpv and koko's dynamically linked libraries are required; the manifest records `ldd` output. GPU is not required by the included CPU Kokoro runtime.
- Public Kokoro v1.0 ONNX weights (~310.5 MB) and voice data (~26.9 MB), with checksums and upstream provenance. These dominate archive size.
- bnuuy-stt Python source/launcher (Python 3.11+, standard library), bnuuy-tts Go source and Kokoros Rust source with pinned manifests/lockfiles.
- No auth credentials, session stores, capture recordings, user configs, private Parakeet model cache, build caches, legacy daemon trees, or automatic dependency downloads.
- Python `bnuuy-voice` dispatcher, source-backed 28-voice xAI roster with TTL-aware discovery, Rofi picker and one cancellable playback owner. xAI TTS playback requires `mpv`; picking voices requires `rofi`.

The xAI STT engine requires independent enrollment, network access and `pw-record` or `arecord`; run `PYTHONPATH=~/.local/share/bnuuy-voice/source/bnuuy-stt python3 -m bnuuy_stt.auth --help`. The optional Parakeet engine requires the user's separately installed Rust eva-ears binary and correctly configured model files. They are deliberately not represented as bundled/offline-ready. Choose xAI after enrollment for the shipped STT path. Read the included bnuuy-stt README for its command contract.

Kokoros' upstream README states Apache licensing; Kokoro weights are Apache-2.0. License evidence and attribution are under licenses/. This archive preserves an existing personal native installation, not a newly audited third-party binary distribution. Native dependencies carry their own terms (including eSpeak); do not infer that the whole binary is Apache-only or publicly redistribute without a complete dependency/source-license audit.

## Tests

The tests are in the source checkout, not in the ZIP. They use fakes, so they play nothing and need no network, voice models or running services.

```
python3 -m unittest discover -s tests -t .
```

## Pick and speak

`bnuuy-voice select` opens Rofi with individual local entries such as
**Local Kokoro · af_nicole · English (US)** and **Local Kokoro · ef_dora · Spanish**.
The installed Kokoro data ZIP supplies all 28 English and three Spanish voices
through `bnuuy-tts voices`; there are no German voices in Kokoro v1.0.
The persisted/default local voice comes first, then English styles alphabetically,
then Spanish, then Altair, Kepler and the remaining xAI voices in stable provider
order. Rofi sorting is disabled. Normal opening checks TTL-aware xAI discovery
in a separate process with a three-second UI bound; unavailable discovery leaves
local/cached/documented choices visible with a concise notice.
`bnuuy-voice --refresh voices` explicitly refreshes discovery; `voices` is offline.

When `bnuuy-tts voices` lists `phonon-31m`, choose **Local Phonon 31M · English**
in Rofi or run `bnuuy-voice choose local:phonon-31m`. This switches directly
without a Kokoro settings card. The TTS installation must provide the sibling
`bnuuy-phonon` helper and local English model files. Ctrl+Menu uses the same
resident voice and cancellation controls as for Kokoro.

Selecting a Kokoro entry opens a wide voice card **without switching yet**, even
for the resident voice. Its title shows the style, language and every adjustable
startup parameter, marking tweaks versus config/default values. `Select` is the
preselected first row. Choose `Speed` or `Initial silence (tokens)` to enter a
preset or a custom value; invalid input produces a notification and returns to
the card. Speed is a finite coefficient from 0.5 to 2.0, initial silence an
integer from 0 to 100 tokens. Tweaked parameters have a `Reset` row. Esc discards
pending edits and leaves the previous voice, engine and persisted state unchanged.
`Select` accepts the pending values, clears old speech, switches the engine, then
persists the choice and per-style tweaks in
`$XDG_STATE_HOME/bnuuy-voice/selection.json` (default `~/.local/state/...`).
No tweaks are written to the TTS config; its speed remains the default.

The card exposes only effective `koko stream` startup controls: speed and initial
silence. The CLI also accepts model/data paths, language, style mixing, mono,
timestamps and instances; paths/language/style are determined by the selected
voice, while mono/timestamps/instances do not control this streaming path and
are not exposed. Local parameters are applied before loading via
`bnuuy-tts use <style> [key=value ...]`; different values restart the same voice.
Only one local synthesis process and voice socket are resident at a time.
Legacy config `enabled` flags are ignored; sections still override speed/socket
by style, and short aliases such as `nicole` remain accepted by the TTS CLI.

`bnuuy-voice toggle` stops active speech, or speaks the newest X11 PRIMARY/CLIPBOARD
through the persisted choice. Local ids are `local:<style>`; the legacy `local`
choice resolves to the daemon's configured default and migrates on the next
state write. Local toggle first ensures that style and its stored tweaks are
resident, then delegates to Go's `toggle-primary`. xAI selections still select
directly and use Go's `selection` command with the **same persisted clipboard
tracker**, streamed synthesis and mpv playback. A second toggle cancels
synthesis/playback; choosing another voice stops the old worker and clears local
queued speech. `stop` stops both; `status` reports the local style, tweaks,
worker state and synthesis errors. If local status is unavailable it refuses
potentially overlapping playback. `BNUUY_TTS_BIN` overrides the CLI executable;
`BNUUY_TTS_CONFIG` overrides its config (use both for isolated runtimes).

Remote synthesis allows 15 minutes for HTTP I/O, matching xAI's documented
[`POST /v1/tts` request timeout](https://docs.x.ai/developers/model-capabilities/audio/text-to-speech#limits).
Text is split at sentence ends, blank lines and list items, and at other line
breaks only when none of those comes for long. The first sentence is requested
on its own and plays as soon as it arrives, while later, longer pieces are
fetched alongside, two requests at a time. An opening under 40 characters is
joined with what follows, because it would end before the next piece arrives.
If a later piece fails, what arrived before it is still played and the error is
reported. Audio is not written to disk. Cancellation still stops the worker
during synthesis. Voice discovery retains its separate
10-second transport timeout.

The read-only socket command `indicator` returns `choice`, `xai_phase`
(`synthesizing`, `playing`, or null), and `error` without spawning the local
CLI. `status` retains its existing fields and adds `xai_phase`. Remote phase
becomes `playing` when the first audio reaches the player; Kokoro and Phonon
stream audio during synthesis.
The companion `gruve-block --tts` shows provider/activity collapsed; right-click
reveals the selected voice/status for six seconds. Other clicks do nothing.
It queries local `/status` directly and, for a dispatcher already running older
code, infers the active job only from the socket owner's direct worker child.
No speech-service restart is needed or performed.

The default xAI credential store is the independent app-owned STT auth store. An explicitly selected temporary `BNUUY_VOICE_ACCESS_TOKEN_FILE=/path/to/auth.json` lets the shared accessor read an existing access token **without refreshing, rewriting, or copying its token chain**. Missing/expired tokens fail rather than silently falling back. Configure that environment only when intended, including in the user service environment; credentials and that choice are never bundled. Do not turn the temporary override into a dependency on another app's refresh lifecycle.

Source-checkout installation: the launcher takes the xAI sign-in code from `engines/stt` in this repository, or from a `bnuuy-stt` checkout beside a standalone copy. `python3 install-source.py --hotkeys` installs the relocatable dispatcher launcher/unit and updates the existing i3 config with backups. It does not activate services or reload i3. The TTS migration installer calls this too, and needs `--voice-source` with the path of this directory unless it is called `bnuuy-voice` and sits beside the TTS checkout; therefore the source checkout—not just the ZIP—is operational. Omit `--hotkeys` to leave bindings unchanged.

## Build this ZIP

Use reviewed TTS/STT source: the strict allowlisted export includes current working source files, including renamed/untracked source. MANIFEST.json records commit IDs, dirty-worktree flags and exact file hashes. The TTS binary is built from that exact exported source snapshot. No network package fetch occurs; Go dependencies must already be in an audited local cache.

```
python3 build.py --tts /path/to/bnuuy-tts --stt /path/to/bnuuy-stt \
  --kokoros /path/to/Kokoros --koko /path/to/koko \
  --output /path/to/bnuuy-voice-linux-x86_64.zip
```

## Install on a compatible Linux host

Unpack with an ordinary ZIP extractor or `python3 -m zipfile -e bnuuy-voice-linux-x86_64.zip /chosen/directory`, then:

```
python3 /chosen/directory/bnuuy-voice/install.py
```

Installation verifies file hashes, architecture, ELF library availability and CLI startup before copying. It refuses existing project/launcher/config/service destinations instead of overwriting user data. It copies into `$XDG_DATA_HOME/bnuuy-voice` (default `~/.local/share/bnuuy-voice`), creates `~/.local/bin` launchers and fresh configs, and installs but does not activate user service units. Add `~/.local/bin` to PATH. Existing bnuuy-dictation users must use its dedicated migration installer instead of this fresh-install path.

Different ABI/architecture: `python3 rebuild.py` builds the two native binaries from bundled source using **offline local caches only**. Requires Go version from go.mod, C/C++ toolchain, pkg-config/libmpv development files, Rust/Cargo, and Kokoros native/build dependencies (including sonic/pcaudio, OpenSSL, opus and ONNX Runtime build artifacts). Missing caches fail explicitly. Acquire/audit dependencies through the target's managed distro/vendor process; the kit never downloads or installs them. A source fallback is not a promise that a bare host can build offline.

## Isolated HOME and no-playback checks

```
mkdir -p /tmp/voice-home
python3 install.py --home /tmp/voice-home
HOME=/tmp/voice-home XDG_CONFIG_HOME=/tmp/voice-home/.config /tmp/voice-home/.local/bin/bnuuy-tts help
HOME=/tmp/voice-home XDG_CONFIG_HOME=/tmp/voice-home/.config /tmp/voice-home/.local/bin/bnuuy-tts voices
HOME=/tmp/voice-home XDG_CONFIG_HOME=/tmp/voice-home/.config /tmp/voice-home/.local/bin/bnuuy-tts sockets
/tmp/voice-home/.local/bin/bnuuy-stt --help
```

For socket proof start the TTS daemon under a supervisor with isolated HOME/XDG_RUNTIME_DIR, call `status`, `stop`, `clear`, then terminate it. Do not send text for a no-playback check. STT daemon starts idle; run with isolated `--runtime`, `--config`, `--state`, inspect status, then shutdown; never start/toggle recording during this check. Presence/hash checks alone are not proof of audio: actual microphone capture, synthesis/playback and hotkey behavior require explicit operator acceptance.

For explicitly authorized **file-only synthesis**, use the paths rewritten by installation (this never plays audio):

```python
import pathlib, subprocess, tomllib
home = pathlib.Path("/tmp/voice-home")
k = tomllib.loads((home / ".config/bnuuy-tts/config.toml").read_text())["kokoro"]
subprocess.run([k["binary"], "--lan", k["language"], "--model", k["model"],
                "--data", k["data"], "--style", "af_nicole", "--instances", "1",
                "text", "Portable voice installation is ready.",
                "--output", str(home / "proof.wav")], cwd=k["root"], check=True)
```

Inspect `proof.wav` for positive duration and nonzero PCM samples with a WAV-aware tool. Kokoros produces WAVE_FORMAT_EXTENSIBLE IEEE-float32 audio, which Python's standard `wave` reader does not support; do not mistake that reader limitation for a broken synthesis file.

## Optional desktop/service adapters

STT supplies `source/bnuuy-stt/integration/{i3,sway,i3blocks}.conf`. Copy only desired binding lines after review. No bar is required. X11 typing requires xdotool and clipboard paste xclip; Wayland needs supported wtype/wl-copy.

Voice i3 bindings are in `integration/i3.conf`: `bindsym $mod+Menu exec --no-startup-id bnuuy-voice select` and `bindsym Control+Menu exec --no-startup-id bnuuy-voice toggle`. Keep `kokoswap` for selecting the local Kokoro voice. X11 clipboard tracking requires xclip or xsel. The separate optional `bnuuy-tts-wayland` adapter remains local-only; it speaks current wl-paste text and does not claim the dispatcher's X11 selection semantics.

When ready, `systemctl --user daemon-reload` followed by explicit `systemctl --user enable --now bnuuy-tts.service bnuuy-voice.service bnuuy-stt.service`. Import the compositor/audio environment into the user manager as appropriate. Installation never runs these commands. Follow `source/bnuuy-stt/integration/CUTOVER.md` to retire the old capture hotkeys and Eva bar actions coherently.
