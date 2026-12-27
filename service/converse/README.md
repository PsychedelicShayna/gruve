# The conversation service

You speak or type an order, and an assistant answers with short sounds. This service joins GRUVE's parts for that: it takes what happened, asks the [machine](../../converse/machine) what to do about it, and does that.

## Try it

It needs PipeWire, `clang` and `libdbus` to build, and NeoPi as `npi-nightly`. It is off until you set it up, and you choose the model. In `~/.config/bnuuy-stt/config.toml`:

```toml
[converse]
enabled = true
model = "…"       # which model directs, as `npi-nightly models` lists it: provider/model
thinking = "…"    # off, minimal, low, medium, high, xhigh or max
```

```sh
cd service/converse
cargo build --release --locked
install -Dm755 target/release/gruve-converse ~/.local/bin/gruve-converse
gruve-converse on
```

If the recogniser often mishears you, a model at OpenRouter can [repair your spoken orders](../../shape/orders) before the assistant gets them. How well that works has not been measured yet. It is off unless you name a model, because your words then go to OpenRouter and to whoever runs that model:

```toml
repair_model = "…"    # under [converse], as OpenRouter names it. Take one that answers without thinking first
```

It uses the key with which GRUVE signs in to OpenRouter. The assistant also gets what was heard. If the repair changes more than misheard words, fails, or takes too long, only that goes out, with a sound that tells you.

The assistant can also [read aloud](../../speak/aloud), for example when you say "explain". The voice runs on this PC and needs about 200 MB of memory. It takes [`gruve-phonon`](../../speak/README.md) and its model, which `speak/scripts/fetch-models phonon` downloads:

```toml
voice_model = "~/.local/share/bnuuy-tts/phonon-31m-en"    # under [converse]
```

It is silent while you give an order, and then goes on with the sentence where it stopped. An order that you speak meanwhile ends it, and so does `stop`. Without a voice, or if it fails, the words are shown and you hear a buzz.

[Music and videos pause](../../hear/media) while you talk or something is read to you, and then go on, also if you switch GRUVE off meanwhile. If it crashes, they stay paused. To leave them alone:

```toml
pause_media = false    # under [converse]
```

To speak, it also needs [`gruve-listen`](../../hear/listener) and its models. It takes the program that lies beside `gruve-converse`, or the one in `PATH`. Without it, typed orders still work.

Switching Number One on does not start an order. Press Talk, or enable a [wake word](../../hear/wake) and download the model described there. Say the phrase on its own, wait for the listening sound, then speak the order. Talk still works either way. Restart Number One after changing these settings.

```toml
# under [converse]
wake_enabled = true    # off by default
wake_word = "number_one"    # default; or "computer"
wake_model = "~/models/wake"    # unpacked folder; alternatively set GRUVE_WAKE_MODEL
end_phrase_ms = 1200
no_words_ms = 4000
```

Both pauses count from the end of speech, not from when the text arrives. The defaults leave 1.2 seconds after an ending like “thank you” (the listener needs 750 ms of silence to cut a segment, plus time to recognise it) and four seconds otherwise, leaving room for a mid-sentence pause. The latter also limits the wait for a first word. A new onset takes up to about 200 ms to notice, so the turn may end a little later.

It stays in that terminal. In another one:

| Command `gruve-converse …` | What it does |
|---|---|
| `say "what can you do?"` | gives an order and follows it to its end: each sound with its meaning, and the notes of the assistant |
| `talk` | the talk key. The first time it starts an order, and you speak. The second time you are done; the configured silence does the same. Bind it to a key in your window manager |
| `stop` | stops everything that is going on |
| `status` | shows where things stand |
| `kept` | lists orders that were not carried out. `kept send 3` sends one again, `kept drop 3` gives it up |
| `events` | prints everything that happens as JSON, one object per line |
| `off` | ends it, as Ctrl+C does in the first terminal |

## Exact keys

"Press left three times" works: the assistant writes down the exact steps, and GRUVE [does them](../../converse/steps), with exact pauses and without a model between them. For now it only presses keys that look around, such as the arrows, scrolls, waits and takes pictures. Everything else is declined as a whole.

- The keys go to the window that was in front when the order began, and only while it is in front. Use the talk key for such orders. If you type one with `say`, the window in front is your terminal, and there nothing is pressed.
- They end as soon as you use the keyboard or the mouse yourself, or say or run `stop`.
- It takes the X11 desktop named by `DISPLAY` in the terminal in which the service was started. Without one, the assistant is told so.
- Pictures go to the scout if the assistant gives it a task with the steps. Otherwise nobody sees them. Either way their files are deleted as soon as the steps are done.

## The scout

"Press left three times, take a picture and find that thread" needs somebody who looks. That is the [scout](../../converse/workers), a second NeoPi that looks things up on the Internet while the assistant stays free to listen. It gets the task and the pictures, and its report goes back to the assistant.

It can search the web and read pages, and nothing else: no files, no commands, and nothing on this PC or in your network. **The pictures go to the scout's model**, so everything in the window that is in front can reach its provider.

It uses the assistant's model, or another one that can see pictures:

```toml
scout_model = "…"       # under [converse], as `npi-nightly models` lists it
scout_model_at = "…"    # only for a model that runs on this PC or at home, like "127.0.0.1:8080"
```

Without the second line, a scout cannot reach a model at home.

It has a network of its own with one guarded way out. A system that allows no unprivileged user namespaces cannot start it, and the assistant is told so. YouTube is closed to it, and posts on X are read with your own account if NeoPi is signed in there.

## What is missing

- The voice speaks English only, and there is no cloud voice yet.
- The scout is the only worker. Nobody can click, write or build anything yet, and such jobs are refused.
- How well a real model does the scout's work has not been tried.
- Nobody judges yet whether a sentence is complete, so an order ends with the key, an end phrase such as "thank you", or the configured silence.
- While your PC plays something, it cannot tell your voice from that. To be safe, "yes" then counts only together with GRUVE's name, and an order is kept instead of sent when the recogniser finds more words in the whole recording than in its pieces. In silence neither is needed. A browser counts as silent only ten seconds after a pause.

Every part that does not exist answers at once and says so, so that nothing waits for it.

## After a restart

The conversation goes on where it was, whether you switched GRUVE off, it crashed, or the PC was started anew. The assistant still knows what was said, and the numbers of orders go on.

- An order that was not finished is in `kept`, also one that you were just speaking, up to its last second. **Nothing is sent again by itself**, because the assistant can have done a part of it. `kept send` or "try again" does that, and the assistant is told that it may know the order already.
- If you were cut off in the second sentence or later while your PC played something, sending the order keeps it again: GRUVE cannot tell whether you or your PC said the last words. Say it anew.
- Workers and steps end with GRUVE. The assistant learns which ones with your next order.
- A question that the assistant had asked you is still open. A question about a step on the desktop is not, and what was being read aloud ends.

GRUVE's own sounds are not cut out of a recording from before the restart any more.

## Where things are

| Place | What |
|---|---|
| `~/.local/state/gruve/converse/starts/` | one folder with the orders, a log, and the assistant's conversation. Older folders beside it are from the time when every start had its own |
| `$XDG_RUNTIME_DIR/gruve/` | the socket, a lock so that only one service runs, what could not be saved yet, an empty folder in which the assistant works, and pictures for a moment |

## How it works

```text
an event ─► number ─► journal ─► everyone who follows ─► machine ─► effects ─► more events
```

| File | What it does |
|---|---|
| `conversation.rs` | the loop, and what each effect leads to |
| `main.rs`, `client.rs`, `story.rs` | the command, its side of the socket, and the words that `say` prints |
| `service.rs`, `settings.rs`, `folders.rs` | start and end, the settings, and where the files are |
| `earlier_life.rs` | what the journal knows of the conversation from before a restart |
| `earlier.rs` | orders in older folders, which can only be listed |
| `agent.rs` | the assistant's program: starts it, stops it, and keeps what belongs to a stopped turn away from the machine |
| `listener.rs`, `listener_program.rs` | the listener's program: starts it, starts it again when it ends, opens its microphone, and gives it recordings to recognise |
| `hearing.rs` | makes the listener's events ready for the machine, and knows what has to be recognised |
| `own_sounds.rs` | tells GRUVE's own sounds from speech, by the time at which they were heard |
| `players.rs` | music and videos: lets them pause and go on, and hears whether they play |
| `pc_sound.rs` | whether this PC was silent while something was said. Then a person said it |
| `recordings.rs` | what was heard for each order, so that it can be recognised as a whole and again |
| `repairs.rs` | spoken orders whose mistakes are being repaired |
| `work.rs` | the jobs that the assistant gives away: exact steps, then the scout's task, and their ends in the right order |
| `speaker.rs` | plays the sounds, and says when each has been heard |
| `dictation.rs` | learns from the dictation service when it is at work |
| `timers.rs`, `clock.rs` | timers on the wall clock, and on the microphone's clock, which stands still while nobody listens |
| `stream.rs`, `handle.rs` | the numbered events, and how to follow them |
| `socket.rs` | the same for other programs |

## The microphone

With wake off, the microphone opens only for spoken orders. With wake on it stays open while Number One waits. The listener transcribes speech locally; the keyword model checks the audio of a matching call. Idle sentences are not published or saved as orders. A recording or a loudspeaker saying the phrase can wake it too. The order after the listening sound goes into the order's folder on this computer.

While the dictation service listens or delivers a text, the talk key says so and opens nothing. A dictation that begins during an order ends that order like the key does, so dictated words do not go to the assistant. That also holds for whoever dictates right behind their last word, without a pause. While somebody dictates, GRUVE records silence in place of their words. Whoever presses the talk key and goes on speaking right behind a dictation gives an order that begins there. Without the key, the rest of their sentence still belongs to the dictation. GRUVE only follows what the dictation service publishes, and changes nothing about it.

GRUVE's own sounds reach the microphone too. Speech that lies between 0.15 s before such a sound and 0.3 s after it is dropped, and the recogniser gets silence in its place. Whoever keeps speaking after the sound is heard from their first word on. A short word that ends with the sound is lost, so while somebody speaks an order, GRUVE does not play the sounds for "I recognise that" and "I have that". Its other sounds can still come then, about an earlier order for example.

If the listener ends, it is started again after 1, 5, 20 and then every 60 seconds. An order that was being spoken is kept, and `kept send` recognises its recording again.

## The socket

One JSON object per line in both directions.

| Write | Receive |
|---|---|
| `{"subscribe":true,"after":null}` | a snapshot, and then every event |
| `{"event":{"type":"typed","text":"What time is it?"}}` | `{"v":1,"seq":41}`, the number that this event got |
| `{"status":true}` | `{"v":1,"status":{…}}`, for the commands `status` and `kept` |
| `{"end":true}` | nothing. The connection closes when the conversation has ended |

- With `"after":41`, the snapshot is followed by the events since number 41. It already contains what they changed. If one of them is no longer among the last 256, only the snapshot comes.
- After `subscribe`, a connection only receives. Send orders over another one.
- Whoever falls more than 256 events behind receives a new snapshot in place of what is missing.
- A client can send what a person does: `typed`, `user`, `kept.chosen`, and `key.talk` with `"down":true` for the talk key. An order that is not kept any more cannot be chosen, and the answer is `{"v":1,"error":"order 7 is not kept"}`. The event `user` with the command `off` is what the person says to close the ear; the service goes on. The command line's `off` sends `end` instead.

If the disk is full, orders go on and a notice says that they are not saved.

What the machine does by itself after a restart has no event that asked for it, so it goes into the journal without a `cause`. A `worker.done` without a `cause` means that the worker was lost in the restart.

## Tests

They need the headers of PipeWire and D-Bus and `clang` to build, but nothing is played aloud: sounds are recorded in memory. `tests/commands.rs` runs the real command in a home of its own, without NeoPi and without PipeWire. `tests/typed_orders.rs` and `tests/spoken_orders.rs` run whole orders against a scripted NeoPi and a scripted listener that speak the real protocols, `tests/aloud.rs` lets a tone speak in place of the voice, `tests/exact_steps.rs` does so with a desktop and a scout that are only played, and `tests/music.rs` with music that is only played. No test opens a microphone.

```sh
cargo test
```

To test a wake without any device, set `GRUVE_WAKE_MODEL` to the unpacked model and `GRUVE_WAKE_CLIP` to a raw signed 16-bit little-endian mono 16 kHz recording of “computer” on its own and `GRUVE_NUMBER_ONE_CLIP` to one of “number one”. Run `cargo test --locked --test listening -- --include-ignored`. The acoustic detector is real; the listener's transcript is supplied by the test.

### The real listener

This plays a recorded speech to the real `gruve-listen` in place of a microphone, and takes half a minute. The program has to be in `PATH`:

```sh
GRUVE_LISTENER_MODELS=~/.local/share/gruve/listener/models cargo test --test real_listener -- --ignored
```

### The real voice

This reads an answer with the real voice, into memory:

```sh
GRUVE_VOICE_PROGRAM=~/.local/bin/gruve-phonon GRUVE_VOICE_MODEL=~/.local/share/bnuuy-tts/phonon-31m-en cargo test --test aloud -- --ignored
```

### A real window

This speaks an order to the scripted parts, and the keys go to a real window. Give it a private display with a window manager and one window, and never your own desktop: whatever is in front there gets the keys.

```sh
GRUVE_TEST_DISPLAY=:97 cargo test --test exact_steps -- --ignored
```

### The real NeoPi without a real model

`tools/scripted-model.py` stands in for the provider of the model. NeoPi itself is the real one, and no order costs anything. It listens on localhost only and needs nothing but Python. A word in the order chooses the answer:

| Word | What the model does |
|---|---|
| `library` | reports "yes" with a note |
| `aloud` | reports that it understood, and speaks |
| `detail` | reports that it understood, and writes for half a minute, so that you can stop it |
| `quota` | refuses, because the usage is spent |
| `vanish` | closes the connection without an answer |

Everything else gets a short report, also what GRUVE tells it by itself.

Give NeoPi a home folder made for this, so that it finds nobody's sign-in or settings. Copy `tools/scripted-model.yml` to `.omp/agent/models.yml` in it, and put a small script named `npi-nightly` first in `PATH`, which sets `HOME` to that folder and starts the real one. In GRUVE's settings the model is then `standin/scripted`. `unshare -rn sh -c "ip link set lo up; exec sh"` opens a shell without any network but localhost, in which you can be sure that nothing reaches a real provider.

NeoPi tries again by itself after some failures. With `quota` it takes about 16 seconds until the order is given back. With `vanish` it takes about 100 seconds, although GRUVE lets NeoPi begin again only twice.
