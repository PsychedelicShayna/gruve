# eva-ears Support Recipes

The user-facing behavior layer is now `../routes/`. These scripts remain as
reusable support modules and standalone examples, so routes can import them
instead of copying socket/API/ACP plumbing.

These recipes receive `eva-ears` JSONL segments over a Unix socket. The installed
default socket is:

```sh
~/.local/share/eva-ears/eva-ears.sock
```

Start the receiver first, then start `eva-ears` with no output flags or with
`--output unix:/path.sock` for a custom socket.

The i3 wrapper now starts whichever route is selected by `evaroute`:

```sh
~/.local/share/eva-ears/i3eva.py
```

## Desktop Output

```sh
~/.local/share/eva-ears/recipes/socket_desktop.py --action ctrl-shift-v --recognize-trailing-key
```

Then:

```sh
eva-ears --source mic
```

Available actions:

- `shift-v`: copy text to clipboard, then press `Shift+V`.
- `ctrl-shift-v`: copy text to clipboard, then press `Ctrl+Shift+V`.
- `type`: type the text with `xdotool type`.
- `print`: print text to stdout.

Trailing key phrases can be recognized and turned into keypresses:

- `enter`, `return`, `carriage return`, `submit`, `send` -> `Return`
- `escape`, `esc` -> `Escape`
- `tab`, `backspace`, `delete`

## xAI Rewrite

The generic configurable receiver is:

```sh
~/.local/share/eva-ears/recipes/socket_model.py --mode api --profile composer --prompt clean-prose
```

Its config is separate from the STT daemon config:

```sh
~/.local/share/eva-ears/recipes/eva-models.toml
```

It contains:

- `[profiles.*]` for ACP-over-stdio agents.
- `[api_profiles.*]` for xAI API/proxy calls.
- `[prompts]` for dictation cleanup/style prompts.

The recipe can recreate its own config template:

```sh
~/.local/share/eva-ears/recipes/socket_model.py --print-default-config > ~/.local/share/eva-ears/recipes/eva-models.toml
~/.local/share/eva-ears/recipes/socket_model.py --write-default-config ~/.local/share/eva-ears/recipes/eva-models.toml --force
```

List configured entries:

```sh
~/.local/share/eva-ears/recipes/socket_model.py --list
```

List the hardcoded Grok catalogue copied from the `delegate` tool:

```sh
~/.local/share/eva-ears/recipes/socket_model.py --list-models
```

`grok-composer-2.5-fast` is completions-only, so the default `composer` profile
uses `api = "completions"`. The generated catalogue profiles provide both
responses and completions variants for the rest.

Direct xAI API:

```sh
XAI_API_KEY=... ~/.local/share/eva-ears/recipes/socket_xai_rewrite.py --api responses --model grok-4.3 --style rp
```

Grok CLI proxy using `~/.grok/auth.json`:

```sh
~/.local/share/eva-ears/recipes/socket_xai_rewrite.py --proxy --api responses --model grok-4.3 --style hajidere
```

`--proxy` follows the same OAuth-backed `cli-chat-proxy.grok.com` request shape
as the `delegate` tool: SSE responses, Grok client headers, model
override, and a prompt-cache/conversation id. If the local token is stale, refresh
it with the normal Grok CLI login flow.

Use completions instead:

```sh
~/.local/share/eva-ears/recipes/socket_xai_rewrite.py --proxy --api completions --style rp
```

One-shot smoke:

```sh
~/.local/share/eva-ears/recipes/socket_xai_rewrite.py --proxy --api responses --model grok-4.3 --style rp --text 'I walk into the room and wave hello'
```

## xAI Rewrite To Desktop

```sh
~/.local/share/eva-ears/recipes/socket_xai_to_desktop.py --proxy --api responses --model grok-4.3 --style hajidere --action ctrl-shift-v
```

The route equivalent is:

```sh
evaroute --set api-desktop:hajidere
```

## Clipboard TTS Helper

`tts_clipboard.py` is the same mechanical path as Control+Menu and the
tts-clipboard skill:

```text
systemctl --user is-active bnuuy-tts.service
~/.grok/bin/xclip-all.sh <text>
~/.local/bin/bnuuy-tts toggle-primary
```

Routes such as `grok-tts:chat-submit` use it to speak Grok responses without
calling `bnuuy-tts say`.

## Grok ACP

Config-driven ACP:

```sh
~/.local/share/eva-ears/recipes/socket_model.py --mode acp --profile g --prompt clean-prose
```

This starts a persistent Grok ACP session using the same default argv as
`bnuuy-please`:

```sh
~/.local/share/eva-ears/recipes/socket_grok_acp.py --cwd "$HOME"
```

Then start `eva-ears` against that socket:

```sh
eva-ears --source mic
```

Custom ACP command:

```sh
~/.local/share/eva-ears/recipes/socket_grok_acp.py --argv 'grok agent --no-leader --always-approve --model grok-composer-2.5-fast stdio'
```

## Composer Dictation ACP

Agent profiles live in `~/.grok/agents/`:

- `composer-dictation.md`: bash only for `xdotool`, clipboard, and bnuuy clipboard TTS.
- `composer-dictation-read.md`: bash plus read-only file context.
- `composer-dictation-write.md`: bash plus read/write file tools.

Route presets:

```sh
evaroute --set acp-dictation:bash-raw
evaroute --set acp-dictation:read-raw
evaroute --set acp-dictation:write-raw
evaroute --set acp-dictation:bash-prompted
evaroute --set acp-dictation:terminal
evaroute --set acp-dictation:rp
evaroute --set acp-dictation:tts-feedback
```
