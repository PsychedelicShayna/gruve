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

`rewrite` sends the text to xAI. It uses the key in `XAI_API_KEY`, or otherwise the sign-in that is described in [dictation.md](dictation.md). It needs the Python package `requests`. To try a style without the listener:

```sh
PYTHONPATH=core/python python3 -m gruve.shape.styles.rewrite --style narikiri --text 'I walk in and wave hello'
```

A route is a TOML file in `service/listen/routes/`. It names the Python module that receives the phrases, its arguments, and presets that change some of them. The module gets `--socket` and reads the phrases with `hear/phrases.py`.

Your own routes go in `~/.local/share/eva-ears/routes/<name>/route.toml`, with `entry = "main.py"` for a program beside it, or `module` for a Python module. One with the same `id` as a route of GRUVE replaces it.

## Settings

`~/.local/share/eva-ears/i3eva.toml` is written with the defaults on the first start; `gruve listen --print-default-config` shows them. The logs `i3eva.log` and `route.log` are in the same folder. These names are from before GRUVE and are temporary.

A short sound can play when listening starts and stops. None are included. Put `start_record.mp3` and `stop_record.mp3` in `sounds/` in that folder, or name any files that `mpv` can play under `[sounds]`. A missing file means no sound, and `enabled = false` turns both off.
