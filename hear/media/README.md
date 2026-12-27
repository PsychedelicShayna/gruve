# Media

Keeps your music out of the way while you talk to GRUVE. When a conversation begins, whatever is playing pauses. Afterwards it goes on.

**Pausing and going on**

- Every player that is playing is paused, and only those go on later. What was paused or stopped before stays that way.
- If you start, stop or pause a player yourself in between, it is yours again, and GRUVE leaves it alone.
- All players are told at the same time. One that hangs, quits or refuses holds up nobody. One that does not say within a second that it plays is not paused. One that hangs only after it was told to pause goes on as soon as it answers again. One that accepts the order but takes more than a second to pause is left alone from then on, so it stays paused. One that takes more than a second to go on may do so during your next conversation.
- It works with every player that speaks MPRIS on D-Bus, as browsers and most music players do. Others play on.
- A browser is one player, however many tabs and windows it has. If two of them play at once, only one pauses, and only that one goes on later.
- It asks players for one thing: whether they play. It never reads or logs what they play. While GRUVE keeps a player paused, that player's announcements reach this program, and some contain a title; it steps over everything but the state.

**Is this computer playing sound?**

`pc.audio` tells whether another program plays something, as PipeWire sees it. GRUVE's own sounds and voice do not count: `sound/` plays them through a stream with the node name `gruve-sound`. A second stream of GRUVE's own needs the same name.

- Sound counts at once, silence only after half a second, so that a change of songs says nothing.
- By default, a paused stream does not count but a running stream playing pure silence does. Chromium can keep one running for ten seconds after a pause.
- An equalizer or a loopback does not count itself. What plays into it does.
- If PipeWire restarts, it is found again within about a second. As long as there never was one, it says nothing, because something else may play the sound.

Hands-free listening uses `Media::for_wake`. This mode treats a lost connection as possible playback. While the desktop is active and dictation is idle, it attaches passive PipeWire meters to other programs’ running mono and stereo output streams. Each must have direct links to all its channels and carry sound before continuous digital zeros can count as a pause. An empty packet carries no new reading. After 120 ms without fresh samples the guard blocks again. Missing links or invalid data also block immediately. Silence in one program cannot hide sound from another. A stream already silent when the meter connects may keep blocking until it stops.

Each meter checks playback samples locally, then immediately returns the buffer. It saves no audio and sends only the ordinary playback state. The command-line option `--check-silence` enables these meters for the lifetime of the media test program.

## Try it

It needs PipeWire and `libdbus`, and `clang` to build. It pauses and resumes your real players:

```sh
cargo run
```

It prints a line whenever sound begins or ends. Type `pause` or `resume`, and end with Ctrl+D.

The tests start a D-Bus and a PipeWire of their own and never touch yours. They need `dbus-daemon`, `pipewire`, `wireplumber`, `pw-cat`, `pw-cli` and `pw-loopback`.

```sh
cargo test
```
