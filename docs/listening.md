# Listening

`gruve listen` starts the [listener](../hear/listener/README.md) together with a *route*, the program that receives each phrase and does something with it. The default route pastes what you say into the focused window.

```sh
gruve listen             # start it, or mute and unmute it if it is running
gruve listen --status
gruve listen --restart
gruve listen --stop
```

A key binding for i3:

```
bindsym $mod+Shift+Home exec --no-startup-id ~/.local/bin/gruve listen
```

`--stop` and `--restart` wait while the listener transcribes what it has recorded. It is ended after 15 seconds in which it used no processor time, or after 10 minutes. Then the route may finish what it has received, for up to 200 seconds.

A second `--stop` during that wait ends both at once: nothing more is delivered, and the end may be missing. Presses less than a second apart count as one. `--status` says when the listener is finishing.

## Routes

```sh
gruve listen route                          # choose from a list
gruve listen route --list
gruve listen route --set dictation:paste    # a route and one of its presets
```

| Route | What it does with a phrase |
|---|---|
| `dictation` | Pastes or types it. A phrase that ends with "enter", "submit" or "send" also presses Return. |
| `rewrite` | Has a model at xAI clean it up or rewrite it in a [style](../shape/styles/styles.toml), then pastes it. |
| `chat` | Sends it to Grok and speaks the answer with the local voice. |
| `agent` | Sends it to a coding agent, in one session that stays open. The answers go to `route.log`. |
| `agent-pager` | Shows an agent at work in a window that you direct by voice. While the window is hidden, speech is pasted. |

`rewrite`, `chat` and `agent:terminal` send the text to xAI. They use the key in `XAI_API_KEY`, or otherwise the sign-in that is described in [dictation.md](dictation.md). xAI keeps a chat so that it can go on; the other two ask it to keep nothing. All three need the Python package `requests`. To try a style without the listener:

```sh
PYTHONPATH=core/python python3 -m gruve.shape.styles.rewrite --style narikiri --text 'I walk in and wave hello'
```

## Agents

**An agent acts on what it hears, and it can mishear.** GRUVE therefore comes with no agent and starts none until you name one in `~/.local/share/gruve/listener/agent.toml`. Be careful with one that runs commands without asking. One that asks first cannot get an answer yet: GRUVE refuses every such request, and says so in `route.log` or in the pager's window.

```toml
argv = ["opencode", "acp"]   # any program that speaks the Agent Client Protocol
cwd = "~"
```

If your agent needs more than eight seconds to start, raise `startup_timeout` in `listen.toml` (see [Settings](#settings)).

`agent:terminal-plain` writes spoken symbols without understanding them, so "cat slash tmp" becomes `cat/tmp`. `agent:terminal` has a model work out what was meant.

`agent-pager` also needs its own program: `go build -o ~/.local/bin/gruve-pager ./converse/pager`. It opens an Alacritty window and understands:

- "Composer please appear" and "Composer please disappear"
- "Composer execute" sends what you have said since the last time
- "Composer interrupt" and "Composer clear context"

## Your own routes

A route is a TOML file in `service/listen/routes/`. It names the Python module that receives the phrases, its arguments, and presets that change some of them. The module gets `--socket` and reads the phrases with `hear/phrases.py`.

Yours go in `~/.local/share/gruve/listener/routes/<name>/route.toml`, with `entry = "main.py"` for a program beside it, or `module` for a Python module. One with the same `id` as a route of GRUVE replaces it.

When the listener stops, a route is ended together with every process it started, as soon as it has read everything. To paste, use `copy_clipboard` in `deliver/desktop.py`: it lets the program that holds the text stay, so that a slow application still gets it.

## Settings

`~/.local/share/gruve/listener/listen.toml` is written with the defaults on the first start; `gruve listen --print-default-config` shows them. The logs `listen.log` and `route.log` are in the same folder. While that folder has no `models`, GRUVE uses the one from before GRUVE instead, if there is one.

A short sound can play when listening starts and stops. None are included. Put `start_record.mp3` and `stop_record.mp3` in `sounds/` in that folder, or name any files that `mpv` can play under `[sounds]`. A missing file means no sound, and `enabled = false` turns both off.
