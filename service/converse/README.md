# Number One

## Voice controls

The Codex trial uses the configured NeoPi harness for desktop work. It can execute commands as you
and use your configured tools, extensions and MCP connections. Use it only in a trusted room.
The wake names do not identify a speaker. The regular assistant keeps its original tool selection.
For the original trial tool selection, run `number-one-codex basic` after ending the trial.

Open **Number One → Number One model and reasoning**, or **GRUVE · Number One Model** in the application
launcher. The window shows the running session separately from the choice you are editing.
Pick a model and effort and choose **Apply**. Leave **Remember for the next start** checked to
save those two values to the trial profile. Let the current foreground turn finish first.
Independent native jobs keep their own model.
**Refresh** rereads the session and its agents. Select a live agent to steer it or cancel it.
**Restart session** starts a fresh conversation and leaves the voice service running.
Finish background work first. A fresh session can end existing jobs.
**Roles and tools…** shows the active role assignments and tool names declared in the
last model request. Before the first request it identifies the registration list instead.
Only names, model and session identity enter that diagnostic file. You can also run
`number-one-model --roles` and `number-one-model --tools`.

For a named operator, a directory beside its TOML file can hold a private NeoPi project.
For example, `~/.config/gruve/converse/codex/.omp/config.yml` supplies role and effort
settings for `codex.toml`. The project uses the existing provider sign-ins. Its `.omp/agents/`
directory can override individual definitions. An optional `task-tool.md` beside `.omp/` is
appended to the voice instructions. With a heading `## Task tool usage`, a standalone
`[GRUVE_TASK_GUIDE]` line in a task's shared context expands to that section. It does not
grant permission to delegate. In this configuration the dedicated web scout uses
`@scout` with Auto unless the TOML file specifies its own scout model.

NeoPi keeps its transcript in the voice session folder. For new operator sessions with a
private project, the Chronicler data lives in a sibling `chronicler/<session stem>/`
directory. A link at the normal session artifact path preserves NeoPi's lookup. The host
leaves existing stores intact. Move those only with the owner stopped.

**Connect T3** uses the local T3 Code MCP URL and NeoPi’s authorization flow. Approve only the
permissions you intend to grant in the browser. Refresh to check whether T3 tools appeared.
Credentials stay with NeoPi. The voice workspace stores the local URL.
The operator requests direct tool declarations with `tools.commands = false` in its
private NeoPi settings. The connected T3 server defines the available operations.
Its Full access grant can include starting, messaging, changing and interrupting threads.
Check the running operator after granting access. If it had already finished discovery,
restart the operator when idle. Reopening audio alone reuses the same operator.

Use `voice_threads` for a brief account of a thread's status and possible blockers.
Waiting for a background task need not require an answer. `t3_code` also exposes the
installed CLI. The `voice_window` tool moves or toggles fullscreen on a specific i3
window. For text it uses the desktop GRUVE paste helper, which verifies focus and
ownership and sends Ctrl+V once. The `paste-and-submit` action needs an explicit request
and a confirmed transfer. Use `task` for native helpers and `irc` for named conversations.
Only the basic assistant has the original `delegate` tool. An operator can use
`ctl` to switch its own model for the session and verify the result.

You can also run `number-one-model --status`, `number-one-model --list` or
`number-one-model --agents`. Use `number-one-model --set PROVIDER/MODEL --effort low`
to switch models from a terminal. Add `--live-only` to keep the saved profile unchanged.

### GPT Live calls

Enable this optional section in the operator profile alongside `[converse]`
and `[hands_free]`. It requires wake words and a NeoPi build with native Live RPC.
Start the operator again while idle after changing settings or prompts.

```toml
[live_voice]
enabled = true
wake = "Epsilon Zero"
voice = "miko"
model = "gpt-live-1.2-codex"
backend = "openai-codex/gpt-6.3-astra-fast"
thinking = "low"
```

Say **Epsilon Zero** on its own, or choose **Number One → GPT Live → Start call**.
Wait for the listening cue. You can interrupt the presenter, ask it to resume,
request the full answer or change languages. Say goodbye naturally to hang up.
**End call** and **Super+End** close the audio directly, including during connection.
The shortcut requires `hush_key` and an available key binding. You can also run
`number-one-codex live start`, `live mute`, `live unmute` and `live stop`.
The live indicator remains on screen for the call. A muted call stays connected.

The local listener checks the wake phrase. After connection, call audio goes
to the realtime provider using the default input. Anyone in range may give
the backend commands. Number One and dictation wakes resume after hang-up.
Locking the screen or starting a keyboard dictation disconnects the call.
The model setting requests a version. The remote service may omit its identity.

The frontend speaks and has one handoff tool, `delegate`. The backend uses
the operator's native tools (including `task`) plus `end_live_call` and `mute`. A sign-off
is a contextual decision. A short quotation has to match the latest human
turn. A new call starts with a new presenter and the same backend session.
Background jobs continue. The Live session lives in `live/session` next to
the ordinary session under the profile's conversation start directory.
Number One model controls and fresh conversations apply to Number One only.

`mute` silences what the frontend says. It keeps listening and handing over what
it hears. **Mute mic** and `live mute` do the opposite. The same switch is
`{"live_control":{"action":"speech","muted":true}}` on the profile control socket and
`{"action":"speech","muted":true}` for `gruve control`. The answer comes once the
sound server has confirmed it. `live.speech_muted` in the status shows it.
Every call starts audible.

GRUVE needs `pactl` for this. It mutes the playback stream of the Live NeoPi
process alone. WirePlumber remembers a mute for all NeoPi processes together, so
GRUVE unmutes the stream right before a call closes. Two gaps remain. Another
NeoPi voice that starts while the frontend is muted starts muted too. If the
voice service is killed during a muted call, the mute stays until the next Live
call begins, or until you unmute “omp” in the sound mixer. While the silent
frontend talks, NeoPi can still take quiet speech for an echo and ignore it.

To customize either side, put `live-frontend.md` or `live-backend.md` alongside
`task-tool.md` in the voice profile. The defaults are [the presenter](live-frontend.md)
and [the backend](live-backend.md). GRUVE supplies a standalone Live persona in
its own runtime project and leaves the user's NeoPi persona alone.

The two roles are Epsilon frontend and Epsilon backend. “Epsilon” alone means
the backend. An optional `live-identity.md` alongside the two prompts adds personal
context to both. The operator also preserves NeoPi's project or global
`APPEND_SYSTEM.md` when adding its own guide. Personal appendices stay local.
The frontend has separate presentation instructions and receives the optional identity.

### Reading and debugging a Live call

**Live preview** shows raw speaker turns and the backend's visible answer text
while they arrive. The floating display follows the latest words. The menu
keeps up to 512 recent turns, 64 KiB per turn and 256 KiB in total. A monitor
change lasts for the current call. The preview toggle lasts until changed or
the operator is restarted. Both the preview and the transcript used to decide
when to hang up are independent of regular dictation storage.

For exact handoffs choose **Inspect handoffs → Start capture** before speaking.
The next accepted handoffs can contain earlier speech still in the pending
buffer. GRUVE takes the exact UTF-8 string from NeoPi’s RPC `message_start`
for the `live-delegation` custom message. It contains the canonical input and,
when present, the transcript delta and the presenter’s note. A separate check
compares the SHA-256 digest of the user block seen at `before_provider_request`.
A match verifies the block at that hook. It does not establish remote receipt.
No model has to reproduce the envelope. The viewer displays the captured text
as inert data. Export writes the original bytes to an owner-only file.

Debug capture starts disabled. It keeps up to 12 records within 4 MiB in memory.
An oversize record is skipped in full. Stop capture or end the call to keep the
last records for inspection. Starting another capture, a new call, locking the
desktop or choosing Clear discards the old records. Capture has no effect on
NeoPi’s own session storage. A file you explicitly export remains on disk.

Ordinary status and event clients receive no Live text. The launcher opts
into the display feed. The menu uses `{"live_preview":"buffer"}` for a snapshot
and turn updates and `{"live_control":{"action":"debug_read"}}` to request
captured debug data. These are separate from Number One's journal.

On the profile control socket, send `{"watch_live":true}` to follow the call
state without a transcript. The `live` object includes the wake phrase, voice,
requested model, backend, effort, phase and backend activity. A command such as
`{"live":"stop"}` returns an acceptance receipt. Wait for the state change to
confirm completion. Closing the entire voice service also stops both operators.

### Separate assistant and dictation phrases

An example for `~/.config/gruve/converse/codex.toml` follows. Enable
`wake_words = true` in the existing `[converse]` section. The new table goes
at the top level. Start the listener again while idle after editing the file.

```toml
[hands_free]
assistant = ["Hey Groove", "Hey Groovy"]
dictate = "Command Home"
submit = true
contextual_replies = true
hush_key = true
phone_during_playback = true
```

The names in `assistant` replace the two generic names. Say a name followed by
an order or say the name and wait for the listening cue. When an order is
already running, the first word after the name can choose how the message arrives.

| Spoken order | Delivery |
|---|---|
| “Hey Groove, queue the next summary” | Follow up after the turn. Q and cue also work. |
| “Hey Groovy, steer, use the second window” | Correct the current turn at the next opportunity. |
| “Hey Groove, interrupt, read the error” | Abort the foreground turn and send the new order. |
| “Hey Groove, interrupt” | Cut off the foreground and listen for the replacement. You can pause first. |
| “Hey Groove, fresh conversation” | Reset the session and nearby conversational context. The previous journal remains. |
| “Command Home” | Start a Segmented recording in the focused window. Wait for the recording cue before dictating. |

Use **Hush**, `number-one-codex hush` or **Super+End** to quiet the voice while
letting the work continue. The shortcut is active only if registered. Check
`number-one-codex status --json` for `hush_key` and the live wake phrases.

While the outlined listening window is open, answer naturally. Speech onset
keeps the window open through recognition. “Wait, I have more for you” buys
time. A question gets a longer reply window. With `contextual_replies`, the
matching recorder uses Luna Decisions on the OpenAI API to check the reply
against up to six recent excerpts in memory, up to 480 characters each, for
at most an hour. It can hold an unfinished response and reconsider it with new
words. A rejected fragment never becomes history for a later instruction.
If asked to confirm a held reply, say the wake name and “that was for you”.

Playback normally suspends wake recognition. `phone_during_playback` allows
explicit wakes only while the listener is directly connected to Voice Portal
in PipeWire. Start each new request with its phrase. A changed connection
invalidates the earlier recording route. This check cannot tell who spoke or
keep sound from a speaker out of a phone mic. A locked screen still suspends
listening.

For dictation, finish with “over” to paste or “submit over” to paste and press
Enter when `submit` is enabled. Leave at least 1½ seconds of silence. To
cancel, pause and say “Discard dictation. Confirm discard.” Keep spoken
commands on their own for the most reliable recognition. See the matching
[recorder controls](../../docs/dictation.md#voice-controls). To listen for
dictation alone, end the assistant and run `number-one-codex dictate` in a
terminal. Ctrl+C ends that listener. It has no NeoPi session.

If playback or recognition interrupts an acknowledged request, listen for the held or
failure cue. Only previously confirmed words can be held, locally in memory for two minutes.
When playback stops, say your wake name and **resume draft**, repeat the lost portion and say
**end sequence**. Silence never submits a resumed draft. An addressed **discard draft**,
a replacement request, locking the session or starting dictation clears it. A status
question after a missed request can be answered locally, even without a model.

Without contextual replies, an ordinary result allows short follow-ups such as “explain” for ten seconds. Use the wake name
for a different order. When Number One asks a specific question, the next answer can be free-form.
The overlay distinguishes these states. Stop or pause other playback if wake detection is paused.


Speak or type an order. GRUVE’s [decision logic](../../converse/machine) chooses when to send the order to NeoPi and which sounds to play as it runs.

## Which settings does Number One use?

The menu calls the assistant **Number One**. Both launchers read a table named `[converse]`. Keep that spelling in TOML. The selected profile determines which file the launcher reads.

| Number One profile | Default settings file | Check its status |
|---|---|---|
| Regular | `~/.config/gruve/config.toml` | `gruve-converse status` |
| [Codex trial](#separate-desktop-trial) | `~/.config/gruve/converse/codex.toml` | `number-one-codex status` |

The first trial installation copies any configured voice model, scout model and address, and media pause preference from Regular. The two files stay independent after that. Upgrading the trial leaves existing settings alone.

The scout runs on this computer and helps Number One look things up. `scout_model_at` is the address of the server hosting its model. The dictation pipeline and its cleanup provider have their own settings in [Studio](../../docs/dictation.md#filter-studio).

## Try it

Building Number One requires PipeWire, `clang` and `libdbus`. The service uses NeoPi as `npi-nightly`. Regular stays off until you enable it and choose a model in `~/.config/gruve/config.toml`.

```toml
[converse] # Number One · Regular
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

It is silent while the microphone is open, and then goes on with the sentence where it stopped. An order that you speak meanwhile ends it, and so does `stop`. Without a voice, or if it fails, the words are shown and you hear a buzz.

[Music and videos pause](../../hear/media) while you talk or something is read to you, and then go on, also if you switch GRUVE off meanwhile. If it crashes, they stay paused. To leave them alone:

```toml
pause_media = false    # under [converse]
```

For spoken orders you also need [`gruve-listen`](../../hear/listener) and its models. It takes the program that lies beside `gruve-converse`, or the one in `PATH`. Without it, typed orders still work.

It stays in that terminal. In another one:

| Command `gruve-converse …` | What it does |
|---|---|
| `say "what can you do?"` | gives an order and follows it to its end: each sound with its meaning, and the notes of the assistant |
| `talk` | starts a manual turn. Press it again when done, or wait for the end of the turn |
| `stop` | stops everything that is going on |
| `status` | shows where things stand |
| `kept` | lists orders that were not carried out. `kept send 3` sends one again, `kept drop 3` gives it up |
| `events` | prints everything that happens as JSON, one object per line |
| `off` | ends it, as Ctrl+C does in the first terminal |

## Default hands-free settings

These examples use the original names and local continuation rules. The optional
[personal phrases](#separate-assistant-and-dictation-phrases) above replace those names.

Set **`wake_words = true`** under `[converse]` to keep the microphone open. This is off by default. After `status` says the service is listening locally, say “Number One, full-screen the current window” or say “Computer,” wait for the cue and give the order within ten seconds. A short local preview can light up the panel before the sentence ends. Only the complete recognition can start an order.

A short lead-in such as “Alright, yes, Number One” also works. During a follow-up, you can put the name after a brief question like “Why is that, Computer?” Say “Stop, Number One” to interrupt. Mentioning a computer later in an ordinary sentence cannot start a new task.

Ordinary sentences need about a second of silence. An incomplete phrase gets more time. After the result, you have ten seconds for a short follow-up such as “Please elaborate.” If the assistant asks a question or holds a result for you, the next answer can be free-form for thirty seconds. After that, use a name again. A connector like “now” by itself cannot turn an unrelated sentence into a follow-up. A longer command needs a name unless you are answering a question or giving instructions about a held result. Use `stop` at any time to cancel. The service pauses wake detection during dictation and computer playback. If the dictation connection breaks during a recording, wake words stay paused until that service reports it is idle again. During its own speech, it listens for named controls such as “Number One, stop” and “Computer, steer, use the next window.” If speech overlaps or the microphone misses you, use the stop command.

Some browsers keep streaming silence after you press pause. With wake words enabled, including during `check`, GRUVE checks other programs’ playback samples locally for zeros. It keeps no samples. After it detects sound followed by about a second of silence, you can speak even if the stream stays open. If it cannot verify the pause, wait until the player releases the stream. A locked session or active dictation turns off these meters.

When you start speaking, the service looks up the focused window locally. On i3, a complete direct request such as “Full-screen this window,” “Restore this window,” or “Move the current window to workspace 3” can run through Bash as the NeoPi turn starts. It checks the original window and owner, uses explicit i3 targets and verifies the result. A move leaves you on the current workspace. Say “Computer, switch to that workspace” to follow it.

While a result is on hold, a yes or no answer keeps the thirty-second reply window open. For example, ask “Do you have the thread?” and then “Please read the first reply aloud.” You only need to use the name again if you wait too long.

If a result arrives in the middle of unrelated speech, Number One holds even a spoken answer, waits for a pause and plays one quiet note. After twenty seconds it plays the note even if the conversation continues. It waits for “Number One” or “Computer” before accepting a reply, so the next sentence of that conversation stays private.

For a sequence, say the direction first, then pause between steps.

- “Number One, listen to all the instructions first.” Pause after each part. The panel shows the unsent draft. Say “Drop the last part” or “Scratch that” on its own to remove the last part, as often as needed. Say “End sequence” or “That’s all” on its own to send the remaining instructions in one order with the window from the beginning. Current event subscribers can see drafts. GRUVE keeps them out of the journal and event replay.
- “Computer, execute as I speak.” A complete request like “Focus the editor” can begin at the next pause. Incomplete steps wait. A compound request such as “Focus the terminal and run the deployment” stays together until you end the sequence. For other work, including changes to files, the panel asks you to finish the sequence before sending the rest. Say “End sequence” when done.
- If playback or a recognition failure interrupts a draft, the confirmed steps stay on the panel. Repeat the missing part and explicitly finish the sequence.
- “Cancel” discards anything pending. Thirty seconds of silence discards unsent steps. This cannot undo steps that have run.

While in “execute as I speak” mode, try “Look at the top left corner of my screen and tell me what you see.” During a long step, a local recognition pass can prepare the requested quarter of the monitor containing the original window. It includes other applications visible there. Use top or bottom, left or right. If focus, ownership or position changes before capture, the preview is skipped. Shorter steps can finish before a preview is ready.

**A confirmed visual request can send the image to your model and keep it in NeoPi history.** A speculative image stays in memory until the complete transcript requests the same corner of the screen and contains only a recognised observation. Adding a restriction such as “locally only” withholds the preview. Cancellation, an uncertain recording, or a correction that changes the target discards it. The ordinary assistant can still use Bash to carry out a completed request. Keep sensitive content out of view.

In hands-free mode, the service checks the local logind session. When logind reports a lock or a switch to another session, the service closes its microphone, clears pending speech and cancels the active order. It also suspends Talk. After unlocking, address it by name again. If the desktop session ends and you sign in again at this computer, the service follows the new session, takes Super+End back and, in the trial, starts the panel again. If logind itself restarts, restart the trial. A locker that does not notify logind may go undetected. This cannot undo a command already run.

**Anyone the microphone picks up can give orders.** Wake names are fallible and there is no speaker identification. Use this only in a trusted room. Idle audio is decoded on this computer. Its words stay out of the journal, overlay and assistant. Accepted text is stored in conversation history and sent to the chosen model. Hands-free audio is not kept as an order recording.

### Separate desktop trial

To try this alongside an existing installation, build `gruve-converse`, `gruve-listen` and `gruve-overlay` from the same revision. Put the three executables in one directory and run `service/converse/tools/install-trial /path/to/binaries`. It installs a terminal command and an application entry without starting any service. It uses a signed-in `npi-nightly`, the local listener models and an X11 desktop.

- Run `number-one-codex check` to test the selected microphone first. It counts speech segments, wake names, blocked names and recognition failures for one minute. Use `check 15` for fifteen seconds, or Ctrl+C to end early. It runs the local listener without NeoPi, desktop actions or a conversation history. It neither prints nor saves words or audio. A session lock ends the check.
- Both `check` and `try` temporarily pause the idle assistant started by the regular menu. Ctrl+C ends either and restores it through the systemd user session. `number-one-codex off` also ends an active conversation. The installer records the regular executable's checksum locally. If that build changes or another assistant is running, switch manually using its own menu. `on` only works if the conversation service lock is free.
- In the application launcher choose **Number One (Codex trial)** to start. Choose it again to end.
- `number-one-codex status` checks readiness. `stop` interrupts work without ending the trial. `say`, `talk`, `events` and `kept` work as in the table above.
- The trial enables hands-free mode and selects Astra on low reasoning in `~/.config/gruve/converse/codex.toml`. Upgrading preserves this file. The other profile's settings and history stay separate. The regular menu controls the regular profile.

For another name, pass `--profile NAME` before the command. Profiles use `$XDG_CONFIG_HOME/gruve/converse/NAME.toml`, `$XDG_STATE_HOME/gruve/converse/profiles/NAME/` and `$XDG_RUNTIME_DIR/gruve/profiles/NAME/` with the usual XDG defaults. They share the single service lock and the dictation connection.

### Summarise the current conversation

Say “Number One, compact yourself” between turns. The service asks that same NeoPi session for a summary through RPC. It reports if there is nothing to summarise or the request fails. Orders that arrive during compaction wait for the result. Stop cancels a pending request. If compaction was already running, the next order starts a new process in the same conversation. A summary already saved cannot be undone. This can use your model provider. It preserves the service’s history. “Fresh conversation” starts a different session.

## Computer control

Both modes use NeoPi’s Bash and read tools. **Commands run with your account’s access to files, programs and the desktop, without per-command approval.** Only enable this on a computer where you want to grant that access. The prompt asks it to clarify an ambiguous destructive instruction. This is guidance to a model and cannot guarantee how it will act.

For precise timing it can also request a series of keys, text, clicks, scrolls, waits and pictures. These go to the window that was in front when the order began, while it stays in front. The series stops if you take over the keyboard or mouse, change windows, or say or run `stop`. This applies to the timed runner. Arbitrary shell commands may have lasting effects.

Pictures go to the scout when a task accompanies the steps. The local files are deleted after the steps.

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
- The basic assistant uses its specialist workers. General native agents require the operator.
- How well a real model does the scout's work has not been tried.
- Hands-free mode uses local word and pause rules for both spoken orders and manual Talk. It cannot judge intonation. With hands-free mode off, Talk waits for the key, an end phrase or ten seconds without words.
- During manual Talk, while your PC plays something, it cannot tell your voice from that. To be safe, "yes" then counts only together with GRUVE's name, and an order is kept instead of sent when the recogniser finds more words in the whole recording than in its pieces. In silence neither is needed. A browser counts as silent only ten seconds after a pause.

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

The listener stays running. By default it opens the microphone only for manual Talk. Manual orders have a local audio recording for recognition and retry. With hands-free mode enabled the same listener also decodes idle speech in memory.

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
