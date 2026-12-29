# A page on the canvas is shown by a browser the canvas owns

GRUVE Canvas can show a web page as a tile on a board, as an experiment behind a switch. The canvas starts a private browser itself, speaks to it over a closed pipe, and draws what the page shows outside of the scene. The code is `apps/canvas/src/browser/`; how to switch it on is in the [README](../../apps/canvas/README.md).

## Why

- **A debugging port is the account.** A browser that listens on a port for commands can be driven by whatever finds the port. `--remote-debugging-pipe` puts the protocol on two descriptors that only the canvas holds, so there is nothing to find. The price is that the canvas speaks the few commands it needs itself.
- **Every act goes through one door in our own code.** Revealing a page, taking the hands, sending it back or reloading it, and covering it are one function each on `Browser`, and `Browser::may` decides who may. Covering only takes away, so anyone may. Everything else takes a window that presented the code the canvas printed for this run: a request from this machine is no login, because any local program can make one.
- **What a page shows must not get into the canvas.** The scene holds a frame and a name. Pictures of the page travel on their own socket to the windows that were let in and are drawn in an element above the canvas. So exports, previews, pictures the assistant orders and the saved file are without them by structure, not by a filter that could be forgotten.
- **Covered is the rule, and a cover cannot be overtaken.** Every cover begins a new generation, every picture carries the generation it was taken under, and both the server and the window drop a picture of an older one. A window clears its own pixels before it tells the server.

## What was not chosen

- **Attaching the assistant's own browser tool to a debugging address.** Least code, but the address is the door described above, the tool can run arbitrary script in the page, and the canvas would not be the place that decides.
- **A private screen streamed as pixels.** Any browser, no protocol and no marks of automation, but nothing of the page is known: no title, no way to keep it on its listed origins, and no later path to reading it.

## Limits that are known

- The browser gets a new empty folder for every run and it is removed at the end, also when the canvas is killed. So nothing is kept and no sign-in survives. A kept profile is a later decision.
- A page is kept on its way, not confined: only the top of the page is held to the listed origins, and what a page embeds is free.
- A site can tell that the browser is led by a program (`navigator.webdriver`, a headless user agent).
- The acts are not behind the canvas's authority for the assistant, because the assistant cannot ask for any of them. They are one function each so that they can move there.
