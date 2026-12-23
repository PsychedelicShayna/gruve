# eva-ears routes

Routes are the user-facing behavior layer above the `eva-ears` daemon.

Each route is a directory:

```text
routes/<route>/
  main.py
  route.toml
```

`main.py` is the socket receiver that handles transcript segments. `route.toml`
declares the route metadata, default arguments, and optional presets.

The active route is selected by symlink:

```text
routes/active.toml -> <route>/route.toml
routes/active-preset
```

Use:

```sh
evaroute
evaroute --list
evaroute --set dictation:paste
evaroute --set composer-please:default
evaroute --set acp-dictation:bash-raw
evaroute --set acp-dictation:bash-prompted
evaroute --set grok-tts:chat-submit
evaroute --set grok-tts:intent-submit
```

The i3 keybinding should call:

```sh
~/.local/share/eva-ears/i3eva.py
```

That wrapper starts the active route first, then starts `eva-ears` with a Unix
socket output. If the daemon is already running, it sends SIGUSR1 to toggle
muted/unmuted. Muted audio is discarded before VAD/AED/ASR work.

Useful route presets:

- `composer-please:default`: voice UI for a Composer ACP pager. Say `Composer please appear`, speak prompt segments into the visible queue, then say `Composer execute`.
- `dictation:paste`: paste text; trailing `enter`/`submit`/`send` keeps preceding text and presses Return.
- `dictation:paste-submit-only`: trailing submit words become only Return; the whole segment text is dropped.
- `dictation:paste-no-submit`: paste text literally.
- `api-desktop:clean-paste`: Composer cleanup, then paste.
- `acp-dictation:bash-raw`: raw transcript segments to Composer Dictation with bash only.
- `acp-dictation:read-raw`: raw transcript segments to Composer Dictation with read-only file context.
- `acp-dictation:write-raw`: raw transcript segments to Composer Dictation with read/write file tools.
- `acp-dictation:bash-prompted`, `read-prompted`, `write-prompted`: same agents with a light per-segment transcript frame.
- `acp-dictation:terminal`, `rp`, `tts-feedback`: extra focused dictation modes.
- `grok-tts:chat-submit`: buffer speech until `enter`/`submit`/`send`, ask Grok 4.3 responses, speak the answer through bnuuy clipboard TTS.
- `grok-tts:intent-submit`: same, but rewrite intended text before asking Grok.

`composer-please` owns its own `config.toml`. While its pager is hidden, ordinary
speech is forwarded to its configured fallback route, default `dictation:paste`.
While visible, ordinary speech is queued in the pager instead. Voice commands:
`Composer execute`, `Composer interrupt`, `Composer clear your context`, and
`Composer please disappear`.
