# Phone link

Turns an Android phone into a microphone and control surface for a Linux
workstation over ZeroTier or Tailscale. The app on the phone is
[Voice Portal](../apps/phone); this folder is the receiver on the workstation.
The Go program in `go/` is the one in use, and a Rust one
[is being written](PORTING.md). Audio is AES-256-GCM over UDP; clipboard,
doctor, key provisioning and input use mandatory pinned TLS. The daemon feeds
decrypted PCM into a local PipeWire source named **Voice Portal (phone mic)**.

The Go program, its service and its settings folder are still called
`voiceportald`, a name from before GRUVE. That is temporary: installed phones
and computers use it until the Rust one replaces it.

```
phone mic → AudioRecord → AES-GCM UDP → receiver → local FIFO → PipeWire → apps
```

## Workstation

Requirements: Go ≥ 1.26 to build; at runtime PipeWire with `pipewire-pulse`,
`pactl` and `pw-dump`, plus a user systemd session. Linux only.

```sh
cd link/go
./build.sh      # static binary out/voiceportald, CGO_ENABLED=0
./install.sh    # build, install, and enable/start the user service
```

Then link the `gruve` command from this source tree, and keep the tree where it
is. It needs Python 3.11 or newer.

```sh
ln -s "$(git rev-parse --show-toplevel)/service/bin/gruve" ~/.local/bin/gruve
```

`make` (or `make build`) builds the same binary; `make install` builds and
installs it.

`install.sh` provisions a private TLS identity and prints its **public server
pin**, never its private key or the generated authentication token. The token
is in the owner-only `~/.config/voiceportald/config`; provision it privately.
Enter the locally verified public pin in **Setup** on the phone.
There is no network trust-on-first-use or plaintext fallback. Existing
pre-0.5 installations require the coordinated upgrade described below;
the installer rejects a legacy config before replacing its binary. Check with:

```sh
systemctl --user status voiceportald
pactl list sources short | grep voiceportal
pw-record --target voiceportal speech.wav   # or: parecord -d voiceportal speech.wav
```

### Pair a phone

With the base service installed and running, run this in a private terminal.

```sh
gruve pair
```

`gruve pair` starts the installed receiver, which is still called
`voiceportald`, with `-pair`. `gruve link` passes any other option to it.
For example, `gruve link -check-config` prints the server pin.

Scan the QR in Voice Portal within 90 seconds. If your terminal is too small,
open the temporary PNG at the printed path. **Keep both images private.**
The first successful scan grants microphone access and clipboard access when
enabled. The phone also receives input settings if the chosen address serves
input and the phone passes `input_allow`. Check the result on the phone if
the desktop reports an unconfirmed delivery.

The command uses the base service's existing configuration and TLS identity.
It opens a separate TCP port on up to eight matching local addresses and
leaves the running service alone. It prioritizes addresses configured for
input. Use `--config` for a nonstandard configuration file. To choose specific
interfaces or a port that your firewall permits, replace the documentation
addresses and port in this example.

```sh
gruve pair --host 192.0.2.10,2001:db8::10 --port 49000
```

The command binds every selected address before showing the QR. If a
discovered address disappears or the port is occupied on one interface,
retry with a stable address using `--host` or choose another port.

The PNG is owner-only and removed on exit, including Ctrl+C. The command
stops after one redemption, five incorrect attempts or 90 seconds. Run it
again for a fresh invitation. If an older phone has no scanner, manual
setup remains available. See [the pairing protocol](go/PAIRING.md) for the
exchange and receipt rules.

### Give each phone its own access

With no `phones_file`, pairing still hands out the existing shared credentials.
Anyone who already knows them can keep using them until you retire them.
To remove individual phones, upgrade **all** source services and the pairing
command together. Leave the current tokens in the configuration for migration.

1. As the service user, initialize a registry once. The command creates the
   private directory if needed and refuses to overwrite an existing file.

   ```sh
   gruve link -init-phones "$HOME/.config/voiceportald/phones.json"
   ```

2. Set `phones_file` to that same **absolute path** in the base and every
   source config. Expand `$HOME` yourself. Only share a registry among
   services intended to accept the same phones. Validate each configuration
   with `-config PATH -check-config`, then restart the upgraded services once
   when you can interrupt audio. A source running the old code still accepts
   shared credentials and cannot honor removal.
3. Pair each phone again. The optional name is local to the computer. Match
   the ID printed after pairing to the JSON list. Use the real ID in place
   of the example below. To change a name or revoke a phone, run the
   corresponding command.

   ```sh
   gruve pair --name "Desk phone"
   gruve link -list-phones
   gruve link -name-phone 0123456789abcdef "Travel phone"
   gruve link -remove-phone 0123456789abcdef
   ```

4. After checking audio and input on the phones you want to keep, run
   `gruve link -retire-shared`. This disables **all** shared
   credentials on services using the registry, including active sessions.
   At least one registered phone is required. There is no undo command.
   You can still pair new phones from the computer.

Each scan creates a new entry, even if the same device scans again.
Remove stale entries, including any unconfirmed delivery. The list shows
whether the computer issued an input credential. The usual input address
and allow-list checks still apply.

The registry holds names and credential verifiers. Keep it private, owned by
the service user and mode 0600. Keep its directory writable only by that user.
Use the commands to edit it. Services watch for replacements and also recheck
every 250 ms. Removal drops audio grants and shuts down active input, including
held-button cleanup. To avoid leaving a key pressed, a running typing command
finishes its current group of up to four characters for input or 32 for clipboard
typing. No further group starts after cancellation. A key chord or named
action already started can finish within its two-second timeout. An active
clipboard copy can finish within ten seconds. Events already delivered to
the desktop cannot be undone.

If a configured file becomes unreadable, services drop access until it is
restored. Restoring stale files can restore revoked access. Removing the
configuration key or rolling back to an old binary can enable shared access
again.

### Configuration

`~/.config/voiceportald/config`, `key=value`. Networking requires `token`,
`tls_cert` and `tls_key`; the other keys have defaults:

| key            | default                     | meaning                                             |
|----------------|-----------------------------|-----------------------------------------------------|
| `listen`       | `:47225`                    | encrypted UDP audio and TLS control bind; restrict interfaces/firewall as appropriate |
| `phones_file`  | *(unset)*                   | absolute path to the shared private phone registry |
| `token`        | *(required)*                | audio-key/health/clipboard token, 1–32 UTF-8 bytes, transmitted only inside TLS |
| `tls_cert`     | *(required)*                | PEM server certificate, shared by all five source instances |
| `tls_key`      | *(required)*                | PEM private key, regular owner-only file; generated as mode 0600 |
| `source_name`  | `voiceportal`               | PipeWire node name                                  |
| `description`  | `Voice Portal (phone mic)`  | name shown in mixers                                |
| `rate`         | `48000`                     | sample rate; the app is fixed at 48000              |
| `channels`     | `1`                         | channel count; the app is fixed at 1                |
| `max_buffer`   | `150ms`                     | consumed-source FIFO latency cap; overflow counts as dropped |
| `fifo`         | `$XDG_RUNTIME_DIR/voiceportald.fifo` | FIFO the module reads                      |
| `clipboard`    | `on`                        | accept clipboard frames inside TLS `listen`; does not disable audio-key/health control |
| `paste_method` | `ctrl+v`                    | `ctrl+v`, `ctrl+shift+v`, `ctrl+insert`, `p`, `type`, `none` |
| `session_display` | *(detected)*             | X11 `DISPLAY` for the clipboard tools               |
| `session_wayland_display` | *(detected)*     | `WAYLAND_DISPLAY` for the clipboard tools           |
| `session_xauthority` | *(detected)*          | `XAUTHORITY` for the X11 tools                      |
| `health`       | `on`                        | authenticated TCP health even when clipboard is off |
| `input`        | `off`                       | enable separate X11 mouse/control-key channel |
| `input_listen` | *(empty)*                   | comma-separated explicit local IP:port endpoints; wildcard/nonliteral addresses rejected |
| `input_allow`  | *(empty)*                   | comma-separated exact approved phone IPs or DNS hostnames; no subnets or wildcards |
| `input_token`  | *(empty)*                   | 32 random hex characters, distinct from the audio token |

Old binaries reject the new TLS config keys; new binaries reject old plaintext
clients. Preserve the actually installed binary, APK and all five configs.
Extra instances retain `clipboard=off`, but their TLS audio-key and health
listeners stay available. Only the base daemon should enable input.

Input authentication requires the distinct input token inside pinned TLS;
`input_allow` is an additional source filter, never a replacement for authentication.
This example uses documentation addresses for LAN, Tailscale and ZeroTier.
Replace them with your workstation addresses and approved phone peers.

```ini
input=on
input_listen=192.0.2.10:47230,198.51.100.10:47230,203.0.113.10:47230
input_allow=192.0.2.20,203.0.113.20,phone.example
```

All listeners share one authenticated input session owner. Hostnames resolve
A and AAAA records on each new connection through the system resolver.
Resolution failures retain the last successfully resolved address set. Exact-IP
entries remain supported.

An exact LAN address can change with DHCP. A reservation for the phone's stable
per-network Wi-Fi MAC prevents that address change. Device-key authentication
can avoid IP coupling only if the address filter does not veto the device first;
adding authentication behind the same hard IP gate does not solve DHCP changes.

For Tailscale, set the phone's Setup host to `desktop` or
`desktop.example` (or `198.51.100.10`); for ZeroTier use
`203.0.113.10`. Set the input port to `47230`; the server pin and input token
stay unchanged when switching overlays. Pin verification depends on the pinned
certificate, not the entered hostname.

Provision a new identity only when needed; do not regenerate it on every update:

```sh
./out/voiceportald -init-tls /private/path/to/tls
./out/voiceportald -config /path/to/staged/config -check-config
```

Provisioning exclusively creates `server-key.pem` and `server-cert.pem`, never
overwrites an identity, and prints the SHA-256 fingerprint of the DER
SubjectPublicKeyInfo. The certificate is self-signed P-256 ECDSA, valid five
years; the explicit pin replaces CA/DNS trust, while certificate validity is
still checked. A changed key requires deliberate out-of-band pin provisioning.
Back up the private key privately; never put it, tokens or session keys in logs
or version control. `-check-config` validates without opening listeners,
creating audio sources or injecting input, and prints only the public pin.

The daemon logs to the journal: `journalctl --user -u voiceportald -f`.
`dropped` in the stats line grows while the phone streams and nothing is
recording: PipeWire suspends the idle source, the FIFO stops draining, and
the latency cap discards frames instead of buffering stale audio.

### NixOS

Nothing here is Arch-specific. The binary is static; the unit is a plain user
unit; `pactl` comes from the `pulseaudio` package (only the CLI is needed when
PipeWire provides the server). A Nix module is not included.

## Phone

The Kotlin app in [`apps/phone`](../apps/phone) uses ZXing Core 3.5.4 to read QR codes on the phone.
It needs no Google Play services. With JDK 17 and Android SDK 34, build
the debug APK and install it on a test device.

```sh
cd apps/phone
export ANDROID_HOME=~/Android/Sdk JAVA_HOME=/usr/lib/jvm/java-17-openjdk
./gradlew --max-workers=6 assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Run `gruve pair` on the PC and tap **Scan PC code** on the phone.
Camera access is requested only when you choose to scan. Pairing saves
the verified connection with the microphone off. To enter settings by hand,
open **Setup** and supply the PC address, audio port, token and verified
server pin. Remote input has its own address, port and token.

Capture runs in a foreground service with a Wi-Fi performance lock and
continues with the screen off. If the PC denies microphone access on an
individual profile, capture stops. An unreadable phone registry on the PC
can also cause a denial. After restoring access, tap **Retry mic**. If the
registration was removed, pair again instead.

### Phone controls

The microphone bar below the trackpad starts and stops audio in one tap.
Tap its status to choose a source or inspect the PC connection. The bar
leaves room for keyboard shortcuts while the keyboard is open.

**Sending audio** describes the phone. **PC receiving** means the daemon
matched this phone's packets. **No app listening** means the PC has no
active consumer. **PC audio flowing** requires fresh packet evidence for
every stream and new output writes for at least one source. It does not
confirm recording by any particular application.

The app has four main screens.

- **AUDIO** — the *Start/Stop streaming* control, PC health status and
  details, the capture-source selector with a per-source line showing
  `source → port → PC node` plus peak level and reception, and the
  visualizer: a scrolling spectrogram (time right, log frequency up, colour =
  level, 50 Hz–20 kHz, −100…−20 dBFS) with on/off, watched-source and
  time-scale controls.
- **CLIPBOARD** — live preview of what would be sent, the PC's clipboard
  flag from health, paste method, and *Send clipboard to PC*.
- **INPUT** — connection state, automatic reconnect while foregrounded, arrows,
  tmux controls, one-shot modifiers and the relative trackpad. **Keyboard** opens
  the system IME above a pageable, configurable shortcut panel; committed text is
  sent directly, while Ctrl/Alt/Shift/Super and shortcut keys remain one tap away.
  **Edit keys** creates, moves, resizes, removes and binds arbitrary delineated
  trackpad buttons. Bindings may be chords, key sequences, literal text, a
  host-configured named program, the keyboard or Android system STT.
  Input is live whenever its pinned-TLS session is connected: there is no Arm
  button or expiring grant. A finger that starts on the trackpad owns the gesture:
  dragging never scrolls the page or activates a button entered later.
- **SETUP** — audio and clipboard endpoint, server pin and separate input settings.

Presets are **MIC**, **VOICE_COMMUNICATION**, **CAMCORDER**,
**VOICE_RECOGNITION** and **UNPROCESSED**. They request Android capture policies;
they are not guarantees of independent physical microphones, positions or
absence of vendor DSP.

The top spectrogram shows each source's **phone-side capture**, not proof of
PC receipt. It defaults on; **Viz off** makes its region black, detaches PCM
analysis, stops the worker/drawing and discards history. Background/screen-off
does the same while audio continues. **Scale** selects 5/10/30/60 seconds
(10 default). Analysis uses a Hann-windowed 960-sample frame zero-padded to a
1024-point FFT, at most 20 displayed columns/s; history is bounded and uses
monotonic time. Gaps are not reused/fabricated samples.

### All sources

The first spinner entry, *All sources*, is the default. It opens every source
above at once, one `AudioRecord`, independent TLS-provisioned audio key and
encrypted UDP stream each. Source *i* goes to the base port plus *i*, so the
workstation needs one daemon instance per port with the same token and identity:

| port  | source               | node                              | unit                |
|-------|----------------------|-----------------------------------|---------------------|
| 47225 | MIC                  | `voiceportal`                     | `voiceportald`      |
| 47226 | VOICE_COMMUNICATION  | `voiceportal-voice-communication` | `voiceportald-src1` |
| 47227 | CAMCORDER            | `voiceportal-camcorder`           | `voiceportald-src2` |
| 47228 | VOICE_RECOGNITION    | `voiceportal-voice-recognition`   | `voiceportald-src3` |
| 47229 | UNPROCESSED          | `voiceportal-unprocessed`         | `voiceportald-src4` |

`./install-multisource.sh` writes `~/.config/voiceportald/src<i>.conf` (token,
TLS identity and optional registry path copied from the main config)
and the four extra user units, and starts them.
It never touches `voiceportald.service`. Picking a single source streams only
that source to the base port, as before. A source that fails to open (Android
may refuse some concurrent captures) is skipped; the app and its notification
list which one failed.

### Clipboard bridge

The inline clipboard preview is a frozen snapshot. **Clip** sends exactly
that snapshot in one tap; if the focused clipboard changed, it refreshes the
preview and sends nothing. Tap the preview to inspect full text. **Setup**
selects paste method; *PC default* uses the daemon's `paste_method`.
The send goes to the base port inside pinned TLS and never stops audio.

Android only lets a focused app read the clipboard. The streaming notification
therefore shows the **last previewed snapshot**, not a fresh background read.
Its **Send preview** action sends that exact snapshot without opening an
activity. Changed/expired notification snapshot IDs are rejected. Long previews
are explicitly truncated; clipboard contents are not logged or persisted,
and lock-screen notification content is private.

There is no extra confirmation sheet. After a transmission timeout/closed
connection, the result is **outcome unknown**: inspect the PC before tapping
again. There is never an automatic resend.

The daemon tools it uses, by session type (all optional; a missing one is
logged by name and that step is skipped, audio is never affected):

| step           | X11                       | Wayland              |
|----------------|---------------------------|----------------------|
| set clipboard  | `xclip`, else `xsel`      | `wl-copy`            |
| read clipboard | `xclip`, else `xsel`      | `wl-paste`           |
| key presses    | `xdotool key`             | `wtype`              |
| type the text  | `xdotool type --file -`   | `wtype -`            |

Paste methods: `ctrl+v`, `ctrl+shift+v`, `ctrl+insert`, `p` (a plain `p`
keypress, for vim-style normal mode), `type` (types the text key by key from
stdin, up to 4096 bytes, so it works where no paste shortcut does), and
`none` (set the clipboard only). Note that Ctrl+Insert is *copy* in most
editors; it is offered because a few terminals and remote tools bind paste to
it. The key methods press the chord and the focused program decides what it
means.

The daemon runs from `systemd --user`, whose environment may not have the
graphical session's variables. On every request it takes `XDG_SESSION_TYPE`,
`DISPLAY`, `WAYLAND_DISPLAY`, `XAUTHORITY` from its own environment, then from
`systemctl --user show-environment`, then looks for `/tmp/.X11-unix/X*` and
`$XDG_RUNTIME_DIR/wayland-*` sockets and `~/.Xauthority`. A Wayland session
uses the Wayland tools, an X11 session the X11 tools; with only one of the two
reachable it uses that one (so a Wayland session with only XWayland falls back
to `xclip`/`xdotool`). `session_display`, `session_wayland_display` and
`session_xauthority` in the config override detection. `voiceportald paste
[method]` runs one paste method against the current clipboard from a shell, for
a hotkey.

Pasting network text into a window is keystroke injection. Authentication stays
inside pinned TLS, before payload reading; an empty network token or missing
TLS identity now prevents daemon startup rather than enabling insecure audio.

## Protocol

### Encrypted audio (0.5, VPRT v2)

All reliable channels require TLS 1.2+ with AEAD cipher suites. The phone
verifies the provisioned server SPKI pin before sending any token or application
bytes. No insecure retry, unauthenticated TOFU, cleartext listener or VPRT v1
decoder remains. TLS authentication is server pin + client token inside TLS;
the phone does not need a client certificate.

Before capture, each Streamer requests operation 2 on its source's TLS port.
The authenticated response contains a fresh random session ID (16 bytes),
AES-256 key (32 bytes), nonce prefix (8 bytes), ten-minute lifetime, format and
1920-byte maximum PCM payload. Binary material is hex encoded inside TLS only.
The grant is bound to the TLS peer's exact IP. Each daemon holds at most eight
sessions, with at most one active and one pending key per credential and IP.
Phones using the legacy shared token share one credential.

One UDP datagram carries each 20 ms frame. Its 32-byte authenticated header:

| Offset | Bytes | Field |
|---:|---:|---|
| 0 | 4 | `VPRT` |
| 4 | 1 | version `2` |
| 5 | 1 | channels |
| 6 | 2 | zero |
| 8 | 4 | sample rate, big-endian u32 |
| 12 | 4 | sequence, big-endian u32 |
| 16 | 16 | random session ID |
| 32 | n + 16 | AES-GCM ciphertext of s16le PCM, then 128-bit tag |

The GCM nonce is the random eight-byte prefix followed by the sequence u32;
the entire header is AAD. A key's sequence starts at zero and never wraps or
resumes. The phone renews on a separate worker at about eight minutes and
switches at a frame boundary. Only the first valid packet of the new key
retires the old active key. If a renewal request loses its connection
while the UDP route and phone IP stay usable, the phone continues sending
with the active key. It retries renewal after 1, 2, 4, 8 and then 10 seconds
between attempts. If the key expires during backoff, capture stops without
another attempt. Identity errors, rejected requests and invalid grants also
stop capture. The phone never extends a key or falls back to plaintext.
The server enforces expiry. The phone subtracts five seconds from the
advertised lifetime on receipt as a local allowance for delivery time.

Authentication precedes replay-window updates. Duplicate packets and packets
outside a 64-sequence window are rejected; accepted but reordered audio is
discarded rather than replayed into the FIFO. Tampering, wrong peer, expired
or superseded keys cannot advance the replay window. Expired key references
are reclaimed lazily and by a one-minute maintenance tick. Sessions do not
survive daemon/app restart.

One phone owns each source until two seconds of silence. The existing
`max_buffer` latency cap still drops stale queued audio; no retransmission or
head-of-line blocking is introduced. Standard-library Go AES-GCM decrypts in
place; the app reuses its Cipher, packet and nonce buffers. JCA still requires
per-nonce parameter/provider objects. Shared fixtures: `testdata/audio-vectors.txt`.

Source demand follows the PipeWire node's activity through one persistent
`pw-dump` monitor, so native consumers such as `pw-record` count too. While the
node is idle or suspended, authenticated audio is received but not queued:
`output=no_consumer` and `no_consumer_frames` describe unused frames, not a fault.
With an active consumer, FIFO backlog overflow or a full nonblocking write counts
as `dropped` / `backpressured`; sequence lateness and authentication/key rejection
remain separate counters. Unknown node state or a failed monitor is an error,
not evidence of no demand.

Statistics include `output` and `no_consumer_frames`; dropped-only, late-only and
no-consumer-only windows remain visible. The interval is checked when a datagram
arrives, so a completely quiet UDP stream does not emit periodic empty windows.

### Clipboard control channel

The inner clipboard protocol is carried **only inside pinned TLS** on the
audio source's TCP port (base port on the phone). One request per connection;
all integers are big-endian:

| offset | size | field                                                      |
|--------|------|------------------------------------------------------------|
| 0      | 4    | magic `VPCL`                                               |
| 4      | 1    | version `1`                                                |
| 5      | 1    | op `1` = set clipboard text                                |
| 6      | 1    | paste method: `0` daemon default, `1` ctrl+v, `2` ctrl+shift+v, `3` ctrl+insert, `4` p, `5` type, `6` none |
| 7      | 1    | reserved, `0`                                              |
| 8      | 4    | payload length *n*, at most 1 MiB                          |
| 12     | 32   | token, zero-padded (constant-time compare)                 |
| 44     | *n*  | UTF-8 text, no NUL bytes                                   |

The daemon replies with one status byte: `0` ok, `1` malformed, `2` token
rejected, `3` clipboard off, `4` too large, `5` clipboard set failed,
`6` clipboard set but paste failed, `7` busy. Authentication precedes payload
reading. `testdata/clipboard-vectors.txt` is shared with the Kotlin tests.
The common control listener admits at most eight simultaneous connections;
an excess connection is closed without guessing which protocol it speaks.

The inner VPCL/VPCT frames remain recognizable, but this is an intentional
encrypted network cutover, not wire compatibility with 0.3/0.4. A TLS control
bind failure stops startup because audio cannot obtain session keys without it.

### Health and input control (inside TLS)

**Health** probes each selected source's TCP port, even if its clipboard is
disabled. It distinguishes connection failure, a reachable but incompatible
port, rejected token, unhealthy audio/output, and recent accepted audio from
this phone. A connection timeout cannot uniquely identify a VPN failure.
The visible status refreshes every five seconds while the activity is visible
and streaming; old evidence becomes stale. Health never starts a microphone.

Two snapshots 500 ms apart use the same sent sequence. Green receipt requires
the TCP peer IP, the phone UDP socket port and recently accepted sequence to
match, plus counter growth. This is direct LAN/ZeroTier attribution, not
cryptographic identity or NAT traversal. Random initial sequence numbers
reduce restart ambiguity; audio framing is unchanged. The two-second receipt
ring holds 256 records (normal 20 ms audio needs 100).

Received, written-to-FIFO, late, rejected and dropped counts are distinct.
An idle PipeWire source can stop draining while UDP still arrives. Neither
receipt nor FIFO write proves that another application consumed the audio.
Receiver peak/RMS work is leased for three seconds by health probes; it is
not an always-running visualization. Fatal audio initialization/receive/FIFO
errors remain available from an already-bound health listener until restart;
no repair loop silently changes the desktop.

VPCT requests use this big-endian envelope:

| Offset | Bytes | Value |
|---|---:|---|
| 0 | 4 | `VPCT` |
| 4 | 1 | version 1 |
| 5 | 1 | operation below |
| 6 | 2 | zero |
| 8 | 4 | exact operation payload length |
| 12 | 32 | zero-padded token |
| 44 | n | operation payload |

VPCR response: magic `VPCR` (4), version 1 (1), echoed op (1), status (1),
reserved zero (1), JSON byte length (u32), UTF-8 JSON object (≤16384 bytes).
Statuses: 0 success, 1 malformed, 2 auth, 3 disabled, 4 too large, 5 backend
failure, 6 unsupported, 7 busy, 8 not open. Failed requests return a
bounded `message`. No payload is read before token verification.

| Op | Payload | Meaning |
|---:|---|---|
| 1 | UDP port u16, flags u8, zero u8, sent sequence u32 | health: flag 1 means sequence valid, flag 2 requests receiver levels |
| 2 | empty | provision encrypted audio session on this source's TLS listener |
| 16 | empty | open input session |
| 17 | dx i16, dy i16 | move, each axis -2048…2048 |
| 18 | button u8, action u8 | buttons 1/2/3; actions 0 up, 1 down, 2 click |
| 19 | key u16, modifiers u8, action u8 | key action: 0 tap, 1 press/hold, 2 release |
| 20 | empty | input heartbeat |
| 21 | empty | close input and release owned buttons |
| 22 | UTF-8 text, no NUL | type committed literal text |
| 23 | ASCII action name | execute the matching host-configured named action |

Health uses the audio token, one pinned TLS connection/request, and returns daemon
version/uptime, `audio`, `clipboard`, and `input` objects. Audio includes
`udp`, `receive_loop`, `output`, `source_name`, format, `window_ms`,
`peer_matches`, `sequence_seen`, `token_accepted` (control authentication),
`accepted_recent`, `last_packet_age_ms`, `last_sequence`, decimal-string
`received_total`, `written_total`, `dropped_total`, `no_consumer_frames`,
`late_total`, `rejected_total`, nullable `levels`, and nullable `last_error`.
Levels contain `peak_dbfs`, `rms_dbfs`, `age_ms`; exact silence floors at
-96 dBFS. Errors contain `component`, bounded `message`, `age_ms`.
Recency uses monotonic server time; absent samples are null.

Input uses a distinct token on separate pinned TLS listeners; input requests on
the health/clipboard listener are rejected. One persistent TLS connection owns the
shared session across all input listeners, with a three-second idle timeout and
no absolute expiry or Arm action. The app heartbeats every second and
automatically reconnects after a network drop. Each new connection must match
the overlay source filter and authenticate with the input token over pinned TLS.
No uncertain input actions are replayed. Held keys and their modifiers are
owned by the session: a release uses the modifiers recorded at press time,
shared modifiers are reference-counted, and disconnect, timeout, protocol,
text or action failures release everything still owned. If the injector itself
dies, the ended session runs one release-only `xdotool` command for those owned
keys; it never replays a press, text or motion. X11 failures are surfaced rather
than falling back to Wayland.

Key IDs are append-only and shared by `inputkeys.go` and `KeyCatalog.kt`:
1–70 keep their original meanings, and 71–184 add the remaining printable ASCII
punctuation (brackets, braces, parentheses, quotes and the rest), F13–F24,
left/right physical modifiers, AltGr, Compose, locks, Print/SysRq/Pause/Break,
numpad and common media/browser keys. Modifier bits: Ctrl 1, Alt 2, Shift 4,
Super 8. The daemon reads the session keymap once per input session with
`xmodmap -pke` and injects numeric keycodes, so a right-side modifier never
also presses its left twin. Keys absent from the keymap can only be tapped while
nothing is held; holding them fails before injection. Literal text is refused
while a non-modifier key is held (release it first); held modifiers are kept.
SysRq is sent as Alt+Print and Break as Ctrl+Pause, as their keys require. Keypad
entries press the physical keypad key, so Num Lock decides digit or navigation.
Unknown IDs/bits/actions, lengths, malformed UTF-8 and unknown action names are
rejected. Shared fixtures: `testdata/portal-vectors.txt`.

### X11 input and safety

The lower area is a relative trackpad: one-finger tap clicks, two-finger tap
right-clicks, two-finger drag scrolls both axes, and tap-then-drag or hold enables
click-drag. The portrait scroll strip behaves like a mouse wheel: dragging up
scrolls toward history, so tmux with `mouse on` enters copy-mode exactly as with
a physical wheel. Deliberate taps beginning inside a delineated button send its
assigned binding; pointer movement and drags never activate buttons. Buttons win
touches where they overlap the strip. Selection belongs to the focused X11
application and can become PRIMARY; it is not synced to the phone.

Every binding is an ordered list of actions edited as numbered tiles: tiles fill
a column and new columns continue to the right, with any number of steps. A step
is an actual key (with modifiers and tap, press or release), a saved preset, text,
a named host action, a pointer button, sticky modifiers, the keyboard toggle or
system speech-to-text. Saving with a preset name stores the definition in the
phone's library and binds a live reference, so other bindings can use it as a
step and later edits apply everywhere. `tmux.prefix`, `tmux.nextPane` and
`tmux.previousPane` are built-in presets that follow the configured prefix.
Missing presets and cycles are rejected before anything is sent.

Ctrl/Alt/Shift/Super are one-shot sticky phone-side modifiers, cleared after the
next key or focus loss. Chords invoke existing desktop bindings, not hard-coded
dictation behavior: Ctrl+C in a terminal can interrupt its process. The system IME
keeps composing text on the phone and sends only committed text.

X11 injection reuses one persistent `xdotool` process for the input session (plus
one `xmodmap` keymap read at session start) and existing session discovery.
Literal text travels as validated UTF-8 through an
owned mode-0600 file, never shell interpolation. Named actions are configured only
on the host as `input_action.NAME=[\"/absolute/program\",\"literal argument\"]`;
the phone sends the bounded name, not a command or argv. Root and uinput are not
accepted. Click commands explicitly use `xdotool click --delay 0`.

Input is **off by default** on the daemon. To enable it, explicitly choose the
PC's local address/port and configure a distinct 32-hex token generated from 16
random bytes. Configure that endpoint, the verified server pin and token on the
phone; input connects automatically while foregrounded. Blank/wildcard binds and
missing/reused tokens are rejected. Restrict network access through your VPN or
firewall; a local bind address does not itself prove VPN membership.
The existing `session_display`/`session_xauthority` overrides also apply.

TLS now prevents token/keystroke disclosure and tampering on the network, but
does not protect a compromised endpoint or a deliberately misprovisioned pin.
Only authenticated OPEN requests from the configured source allow-list may acquire
the single input session. Ownership and the idle timeout remain bounded, but there
is no foreground Arm step or five-minute expiry.

### Verification and upgrades

From the top of the repository, run `(cd link/go && go test -race ./... && ./build.sh)`,
`apps/phone/protocol-test/run.sh`, and the offline Gradle APK build in `apps/phone`. Apply the workstation's requested systemd
CPU scope to the entire verification command, including child processes.
X11 integration uses a private Xvfb, not the live display. Runtime smoke
checks use unique source/FIFO names, temporary configs/identities and separate
loopback ports. Kotlin checks exercise pin mismatch/no disclosure, cleartext
rejection, cross-language AEAD vectors and provider allocation/CPU cost.
Go covers replay, tampering, expiry/rotation, peer binding and allocation-free
in-place encrypted receive. Never point tests at live configs.

For a pre-0.5 installation, coordinate **all five daemon instances, their TLS
configuration, and the phone APK** in one approved interruption window. Save
the actually installed daemon/APK/configs first and verify APK signer continuity.
Stage one shared identity, validate all staged configs with `-check-config`,
and provision the public pin by a trusted local channel. Stop old streaming,
replace all five configs and the shared binary, install/provision the APK, then
resume and verify each source. Old APK acceptance is not an upgrade checkpoint:
new daemons intentionally reject plaintext clients.

Rollback restores the matched old binary, all old configs and old APK together;
there is no downgrade-to-plaintext switch in 0.5. Keep the old rollback assets
separate from new artifacts and keys. Input remains off until the actual VPN
peer and listener are verified. Do not run installation scripts as a test:
they write live config and start units.

## Design choices

- `module-pipe-source` over a null sink's monitor: apps hide monitors, and
  the module creates a real `Audio/Source`. Loaded via `pactl` because the
  module must live inside `pipewire-pulse`.
- UDP over TCP: a lost 20 ms frame is better than head-of-line blocking that
  turns into growing latency.
- Static port `47225`, chosen at random from the unassigned range.
