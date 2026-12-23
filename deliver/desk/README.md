# Desk

Presses keys and takes pictures in the window in front of you, with exact timing, and lets go as soon as you want your computer back. "Press left three times, wait a quarter of a second, take a picture":

```json
[{"do": "key", "key": "Left", "times": 3, "gap_ms": 250}, {"do": "wait", "ms": 250}, {"do": "picture"}]
```

It is the only part of the assistant that touches the desktop, and it works on X11. It does not decide what is allowed; that is [`converse/permit`](../../converse/permit).

**It stops at once when**

- another window comes to the front, or a menu, a lock screen or a game takes the keyboard or the mouse for itself. The aimed window is never brought back by force.
- you press a key or a button, or move the mouse by more than 10 pixels. Other programs that press keys, such as `xdotool`, count as you.
- somebody sets the stop flag.

It checks every 5 ms while it waits, and again right before each press. No other window can come in between. If you press a key in that very instant, one last press can still follow it. A key goes down and up in that one moment, so nothing is ever left held. Programs that only look at the keyboard now and then, as some games do, can miss such a short press.

**Steps**

- `gap_ms` counts from press to press, and `wait` from the last press or picture.
- `text` types what the current keyboard layout can type, and refuses the whole series otherwise.
- `scroll` counts turns of the wheel; positive is down. `click` counts window pixels from the top left corner. Both leave the pointer where they used it.
- A series has at most 50 key presses and clicks, and at most 60 s of planned time. Text and wheel have limits of their own: 2000 characters and 50 turns in one step. Whatever can be refused is refused before the first press, except for clicks and the wheel: only at their turn does it show whether the place is outside the window, covered, or out of reach for the mouse pointer.

**Pictures** show the aimed window and nothing else. The PNG goes to disk, readable by you only. The JPEG for the model has at most 700 kB; `jpeg_shrunk` tells by how much its sides were divided.

| | With a compositor | Without |
|---|---|---|
| Another window lies on top | complete | the covered part is grey |
| Part of it is off the screen | complete | that part is grey |
| The window has a hole | the hole is grey | the hole is grey |

`complete` is false if anything is grey. Everything else on the screen stands still while the pixels are copied, about 15 ms for a 4K window on a busy machine. A menu is a window of its own, so an open menu is not in the picture. Some compositors step aside for fullscreen programs; then the right column applies.

**What it knows about a window:** its process as the X server reports it, its class and title, whether a terminal runs inside, and whether that terminal waits for a password. It finds terminals by what they do, so an editor with a built-in shell counts too, and so does a program that has started a terminal, or one that it may not look into. It misses a password prompt inside `tmux`, on another machine, or in a sandbox that has terminals of its own, such as a Flatpak program. It does not know which field of a web page or program has the focus.

## Try it

Never try it on the display you work on. On a private one with a window in front:

```sh
cargo run --example series -- :97 /tmp/pictures '[{"do":"key","key":"Left"},{"do":"picture"}]'
```

The tests start their own invisible displays. They need `Xvfb`, `i3`, `xterm`, `xinput` and `setxkbmap`.

```sh
cargo test
```
