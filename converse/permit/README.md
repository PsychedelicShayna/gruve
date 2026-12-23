# Permission

Decides what the assistant may do on your desktop, step by step. The answer comes from the step and the window. What the assistant or a web page says about the step plays no part.

| Class | Steps | Allowed when |
|---|---|---|
| **Free** | arrows, `space`, page keys, `Home`, `End`, scrolling, waiting, a picture of the window | you gave an order |
| **Named** | arrows and `space` in a known text field, single characters, typing, clicks, shortcuts that only look around, `Return` in a browser's address bar | the judge is at least 90% sure that you asked for exactly this |
| **Confirm** | `Return` elsewhere, middle clicks, shortcuts that may send, close or delete, and every step nobody listed; anything in a terminal, or in a window without a name | you confirm this step |
| **Never** | anything in a password field, password manager, login prompt or lock screen | not at all |

- `classify` gives the class of a step.
- `settle` applies the judge's answer: Named becomes Free or Confirm. Without an answer it is Confirm.

**Ask before every step.** An answer holds for one step in the window as it was right before. The first `Return` in an address bar loads a page, and the second would land on it.

**It only knows what it is told about the window.** Programs are recognised by name, and by whether a shell runs inside. Whoever calls `classify` says where the keyboard focus is. If that is `Unknown`:

- A password field on a web page looks like any other field. Typing into it is Named, not Never.
- A `sudo` prompt in a terminal is Confirm, not Never.
- `space` is Free, although it presses a button that has the focus.

**It cannot see what a click hits.** A click on "Send" is Named like any other. The question to the judge must therefore describe a click by what GRUVE knows, never by what the assistant calls it.

```sh
cargo test
```
