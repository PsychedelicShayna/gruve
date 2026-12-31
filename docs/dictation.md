# Dictation

The background service in `service/` records, transcribes, shapes and delivers what you say. It needs Linux and Python 3.11 or newer, and itself uses only the standard library. Engines, filters and input methods are separate programs that it starts.

## Install

Keep this source tree in a stable place and link its command:

```sh
ln -s /path/to/gruve/service/bin/gruve ~/.local/bin/gruve
```

For the two built-in X11 clipboard methods build `cargo build --locked --release --manifest-path deliver/desk/Cargo.toml --bin gruve-paste` from the repository root. Keep the binary in that target folder or install it as `~/.local/bin/gruve-paste`. It requires XRes and `xdotool`.

Copy `service/config.example.toml` to `$XDG_CONFIG_HOME/gruve/config.toml` (default `~/.config`) if needed; do not overwrite existing configuration. The directory holding it is also the delivery configuration (see below). The engine selection is one atomic file under `$XDG_STATE_HOME/gruve/dictation/selection.json`; the last raw transcript is kept beside it in `last-transcript.txt` (mode 0600) so a failed delivery never loses dictation.

Run `gruve daemon` in a terminal or as a service. It starts **idle** and never records by itself. `service/integration/` has a systemd user service and key bindings for i3 and sway; none of them is installed for you. The service needs `DISPLAY` and `XAUTHORITY`, or `WAYLAND_DISPLAY`, and the audio session in its environment.

### Moving an existing installation

Run `gruve migrate` for a read-only preview. Close the editors and canvas, stop active listeners including Number One, and wait for pending recordings to finish. Use the same runtime directory as the service. A personal link to another settings folder remains readable until a manual move. Stop the dictation service, run `gruve migrate --apply`, and restart the service. If a refresh or a recording owns a lock, let it finish first. If a move stops partway through, run the same command again. A conflicting filename stops the move. Resolve the duplicate first, especially if there are two key folders. GRUVE never picks a winning credential.

| Contents | Location with the default XDG folders |
|---|---|
| Settings, API keys, input methods and pipelines | `~/.config/gruve/` |
| Models, xAI sign-in and refresh locks | `~/.local/share/gruve/` |
| Selection, history and recordings | `~/.local/state/gruve/dictation/` |

A real `bnuuy-stt` directory still selects the original location before migration. Each old directory becomes a link to its replacement. A rollback, an older status bar and an older script see changes made after migration. Keep the links while those clients are in use. The control socket keeps its old name. The separate Number One trial profile remains in `gruve/converse/`. The `[converse]` section of the main settings file configures regular Number One.

`gruve status` shows the current state once, `gruve subscribe` every change. In it, `connected` describes the engine's speech connection, not whether a status bar is attached. [`apps/bar/i3blocks.conf`](../apps/bar/i3blocks.conf) sets up the status bar and explains its clicks. The control socket also accepts `{"command":"engines"}` for the ordered list of engines and the current one, and `{"command":"engine-cycle","step":1}` or step `-1` to change it.

## Activation and selection

```
gruve engine xai
gruve start
gruve stop
gruve toggle
gruve status
gruve subscribe
gruve hold 3             # release queue item 3 to history without pasting
gruve history            # local results, most recent recording first
gruve history copy ID    # copy a result, add --raw to get the original words
gruve history clear      # clear the list, including both versions
gruve menu               # voice controls, queue, history and settings
gruve configure          # open Provider → Mode → Model
gruve filters            # select or edit a pipeline and its delivery method
gruve studio NAME        # browser editor, add --python for the Python gallery
gruve input [NAME]       # show or select the input method
gruve preset [NAME|none] # show or select the preset for future recordings
gruve preset NAME --current  # also switch the current recording when possible
gruve cancel             # listener engines only: end at once, deliver nothing
gruve shutdown
```

Recording begins on a start, toggle or authorized voice start. `engine parakeet` buffers phrases until a clean stop. `engine parakeet-classic` sends each phrase immediately. Both use the listener in `hear/listener/`. A `connected` status only confirms the speech socket. The listener drains speech after Stop. If it receives neither a line nor processor time for 15 seconds, or if ten minutes pass, it reports that the end may be missing. This listener keeps no recording. The `cancel` command ends it immediately. With history enabled, previously received text stays in `last-transcript.txt`. On failure, validated buffered text is saved for recovery.

### Voice controls

With a matching Number One listener, the optional `[hands_free]` table in the
voice profile can assign a separate phrase to ordinary dictation. The example
below assumes Segmented recognition and the built-in X11 clipboard method.

1. Focus your text box. Say **Command Home** on its own and wait for the recording cue.
2. Dictate as usual. Assistant names are paused during recording. The selected
   post-processor handles the text.
3. Say **over** for paste or **submit over** for paste followed by Enter. Pause for
   at least 1½ seconds. Say the ending on its own for the clearest signal. New
   speech reopens the recording and unfinished recognition holds the stop.
4. After **over**, read silently for up to five minutes. Say **submit** by
   itself as the next utterance, then allow 1½ seconds of quiet. This presses
   Enter once in the same window without pasting again. Empty speech activity
   can delay the decision. Other words, editing, clicks, a focus change, a
   clipboard change or another recording cancel it. Scrolling is fine. Look
   for the “Pasted” notice before saying **submit**. A detached copy in the
   clipboard cannot be submitted this way.
5. To keep a take without pasting, pause and say **Discard dictation. Confirm discard.**
   Check History or, with history disabled, the temporary unsent results.

Voice submission must be enabled in the listener. A sign-off is recognized only
in the original words. Ambiguous endings can be checked by Luna Decisions on
the OpenAI API when contextual replies are on. The editor and post-processor
cannot turn an ordinary paste into Enter. A missing delivery receipt, failed
cleanup or changed focus withholds Enter. X11 identifies the app and focused
window, but it cannot identify every logical field inside one window. Keep the
same editor focused. Enter can run a command or send a message.

Voice starts require the matching `gruve-segments` and `gruve-paste` binaries.
The normal start and toggle commands keep the original keyboard behavior.

Open **Voice controls** with `gruve menu`. Type to search, use the arrow keys and Enter to choose, and press Alt+Left to go back. Ctrl+K focuses search in the current Studio view or returns to the launcher search. In a Vim editor, Escape returns to normal mode. To move the window, drag its header or any other part that is not a control. No modifier key is needed. A tiled window stays where it is. The native menu uses PySide6. Use `--classic` after `menu`, `configure` or `filters` to open the older rofi interface directly, including on systems without Qt.

Provider, mode and exact model are separate choices. After stop processes a recording, Segmented is GRUVE's pause-based method, and Streaming sends continuous audio to a recognizer with its own boundaries. Unsupported modes are dimmed. The separate phrase listeners and custom engines can have their own controls. A custom launcher can ignore built-in settings.

Set capture limits, speech detection and sound gates where available. In Segmented mode you can also tune the cuts. Switching between providers keeps drafts while this page is open. Reset defaults loads the built-in values for the visible provider and mode. **Use for dictation** saves just that selection and its displayed settings. If another editor changed the settings, reopen the page to load them. Changes apply to future recordings.

**Post-processor** chooses how to process the transcript. **Edit** beside it and **Studio** both open the [native post-processor editor](../post/README.md) with the active selection and the files it uses. **Words on screen** controls the display during recognition. Use **Privacy** to hide the last dictation on the home page or stop saving future dictations. **History** lets you copy a result or its original words even after using the clipboard for something else.

**API keys** reports which providers have a key and lets you add or replace one without displaying the stored value. The menu also controls read-aloud voices, phone input, sounds and installed Number One assistants. Opening it never turns on an assistant.

**Number One** uses the `[converse]` settings table. Regular reads `config.toml` in the GRUVE settings folder. The Codex trial always reads `gruve/converse/codex.toml` under your configuration directory, even if Regular still uses the old folder. You can [check either profile](../service/converse/README.md#which-settings-does-number-one-use) without starting the assistant. Changing a dictation pipeline leaves both profiles alone.

### Queue and history

Press the same toggle again as soon as capture stops. The microphone closes and the WAV is finalized before the stop acknowledgment. After stop, Segmented and Streaming each allow another recording while earlier requests or filters run. The foreground indicator follows the newest recording. `gruve status` and `gruve subscribe` include a `queue` with times, engine names and progress, without the dictation text. Optional `[sounds]` start/stop commands mark capture transitions.

A mint ring in the i3 block means GRUVE is finishing earlier recordings and the microphone is available. Click to start the next take. This requires the updated block and service. The block only offers this during processing when the service explicitly sets `queue_start`.

Each recording starts with a snapshot of the selected pipeline and input method. Scrolling the bar or changing the links affects future recordings. To change this recording too, use `gruve preset NAME --current` (or `none` to turn processing off). The reply names this recording's pipeline and the next one. This command preserves the current recording's delivery method, even if you changed the default on the bar. Review the cloud or command behavior before adding `--allow-luna` or `--allow-action`.

While recognition runs, switching from one final cleanup to another changes this recording and the following ones. Once a step starts it cannot be replaced or run twice. A different pipeline can still take over the remaining steps if it starts with exactly the same steps. The live editing phase starts with a streaming or segmented recording. Delivery can change until the service commits to sending the text, except when live Luna is already using a previous excerpt tied to this pipeline and destination. Switching between an action and a paste, a late click for an earlier recording, or a change to a step that already started applies to the next recording only. The reply explains why.

The queue identifies each pipeline and its progress without including the words. History records the starting and final choices, each step's elapsed milliseconds and outcome, and whether failed cleanup caused the original text to be used. “Delivered” describes the final send. A cleanup step can fail even if the send succeeds. A completed cleanup is still available under **Result** if delivery fails.

To try a different cleanup, open **History** or **Review**. Select a dictation, optionally highlight a passage under **Original** or **Result**, then choose **Post-processor…**. Edit the copy if you like. Check the selected processor and its destination before clicking **Run**. **Changes** compares the input and output. **Copy output** always copies the clean text. The stored dictation and the active choice stay as they were.

History uses the currently saved scripts and prompts. A run can use a paid provider. Custom scripts run as you and can perform their own actions. GRUVE skips delivery, final commands and live preview. Luna Apply works on the supplied text alone. Cancel or Back stops remaining work, although a provider may already have received the text.

You can change engines between recordings. Recognition and text filters run independently. Pasting, typing and terminal actions run in recording order. A failed job releases its place. If an earlier job is slow, get its queue number from `gruve status` and use `gruve hold NUMBER`. A held job can finish in history while later pastes proceed. Only stopped dictations marked `can_hold` qualify. Terminal actions and pastes already in progress cannot be held. Up to eight recordings can be outstanding, including held ones and at most two on-device recognizers. The separate Parakeet listener needs an empty queue. In phrase mode an explicit switch applies from the next phrase. Already received phrases keep their original choices.

On X11 select the intended window before stopping. A natural end uses the window active at start. The continuous Parakeet listener follows the window active when each phrase arrives, before filters run. If a phrase arrives while the menu has focus, recover it from History. While the native menu has focus, GRUVE waits up to 20 seconds for you to return to the original window. Stopping within the menu keeps the window where that recording began. Starting and stopping entirely in the menu has no destination, so recover the text in History. A different or unavailable window at delivery withholds the result. Built-in typing addresses that window in short chunks. The two built-in clipboard methods wait up to four seconds for that application's process to request text. An unconfirmed paste holds subsequent built-in pastes to that window in the same queue for manual recovery. Check the destination before copying from history. A request cannot prove insertion or detect a different tab or field. Customized scripts own their handoff. Wayland uses the focused destination at delivery.

Use `gruve history off` between recordings to stop saving new transcripts to both `dictations.json` and `last-transcript.txt`. `gruve history status` reports the choice and `gruve history on` resumes saving. This is independent of the last result shown on the home page and the words shown while recording. It leaves previous text, audio archives, clipboard contents and anything saved by your own scripts alone. With saving off, you cannot hold a result for History. If delivery fails, the service keeps up to three unsent results in memory until you discard them or the service exits. This includes partial recognition followed by an error. A separate three slots hold insertions that Studio has yet to acknowledge. Deliberately cancelled phrases are excluded. Audio recording and archiving continue according to your audio settings.

Use `gruve history unsent` to list these results without their text, then `gruve history copy-unsent ID` to copy one, with `--raw` for its original words. `gruve history discard-unsent ID` forgets that result. Copying never removes it automatically.

In a Studio script or prompt, use **Insert dictation** or Ctrl+Shift+I to take a waiting result into the editor. Only the recording at the front of the queue can be claimed. It will no longer paste into the previous window. The continuous Parakeet listener has no queued recording to claim. With no waiting result, the editor can insert the latest saved result if history is enabled.

The 100 most recently saved results, displayed by recording start time, are stored as plain text in `dictations.json` with owner-only permissions alongside `selection.json`. Each includes the raw and filtered text, even if delivery failed. Terminal commands are excluded. `gruve history clear` clears this list. Existing WAV archives and the independent `last-transcript.txt` recovery file have their own lifetimes. In-flight recognition can create a new entry after clearing. Queue progress is in memory and a restart never replays pending actions.

New results from the file recorder include a rough waveform and duration when the saved WAV is available. Each preview has at most 120 peak heights. History keeps no audio or recording path. The waveform describes the archived audio and provides no word timing. The service omits previews and text from queue updates.

## Native local dictation

From this source root, install the CPU worker and prefetch verified weights before selecting a local engine:

```sh
cd transcribe/local/asr
cargo build --release --locked
install -Dm755 target/release/gruve-asr ~/.local/bin/gruve-asr
cd ../../..
PYTHONPATH=core/python python3 -m gruve.transcribe.local.worker --prefetch
gruve engine local/whisper-base
```

Run Cargo inside `transcribe/local/asr/` so it reads `.cargo/config.toml`. On Linux x86-64 this matches whisper.cpp's C++ ABI to Sherpa's static ONNX Runtime. If upgrading an existing mixed-ABI build, run `cargo clean -p whisper-rs-sys` there before rebuilding.

Weights live under `${XDG_DATA_HOME:-~/.local/share}/gruve/models`. The worker loads once per selected engine process, without a runtime download. `local/nemotron-streaming-en-0.6b` decodes English during capture but delivers only on stop. It accepts `en` or `auto`. `local/parakeet-tdt-0.6b-v3` is multilingual and ignores language overrides. `local/whisper-base`, `local/whisper-large-v3-turbo` and `local/whisper-small` use whisper.cpp with the chosen language. These four offline models use the same Silero setup as cloud batch engines, but always cut the silence at the end to 250 ms, and a pause ignores up to two sounds of 32 ms, such as a breath or a click. Use the raw preset to keep post-processing local too.

Parakeet and Whisper also work during recording. At each pause of a quarter second the worker transcribes what the recording would be if it ended there, and after stop it reuses that text if the audio is exactly the same. Whisper does so only up to 28 s of speech; Parakeet splits longer recordings at pauses. Nothing is delivered before stop. This uses processor time while you speak. Install `gruve-asr` again when updating the Python code: an older worker exits at the first pause, and a new one then has to load the model again after stop, so every dictation is slower than before. For that reason the old `bnuuy-asr` is not used in its place. The same happens if a worker that has started such work crashes before the text is there; a second crash is reported as an error. The engine option `--segments` reports each segment's text while recording, for callers that want to show it; the format is described in `transcribe/batch.py`.

## Recording modes

**After stop** sends the finished recording as a file. **[Segmented](../transcribe/dictation/README.md)** uses GRUVE's pause and length settings to send pieces to the same file model while you speak. **Streaming** opens an audio connection directly to the provider. A streaming recognizer can delay its words until stop. Delivery always waits for a confirmed final result.

Use `gruve engine streaming/PROVIDER/MODEL` for a cloud stream. For example, `gruve engine streaming/soniox/stt-rt-v6` picks the provider's streaming model. `gruve engine segments-soniox` picks the GRUVE cutter and Soniox's file model.

| Provider id | Streaming model ids | When words appear |
| --- | --- | --- |
| [soniox](https://soniox.com/docs/stt/models) | `stt-rt-v6`, `stt-rt-v5` | During recording |
| [assemblyai](https://www.assemblyai.com/docs/streaming/select-the-speech-model) | `assemblyai-stt-3-7-realtime`, `assemblyai-stt-3-7-realtime-agent`, `universal-3-6-pro`, `universal-3-5-pro`, `universal-streaming-english`, `universal-streaming-multilingual` | During recording |
| [xai](https://docs.grok.com/developers/rest-api-reference/inference/speech-to-text) | `grok-voice-transcribe-2.0` | During recording |
| [openai](https://developers.openai.com/api/docs/guides/realtime-transcription) | `gpt-live-transcribe` | During recording |
| openai | `gpt-transcribe`, `gpt-4o-mini-transcribe`, `gpt-4o-transcribe`, `whisper-1` | On committing the recording at stop |

Cloud Streaming requires Python `websockets` 15 or newer. The existing sign-ins and show-words setting apply. From start to stop the entire audio, including silence, goes to one provider connection. Providers may bill for that time and apply session limits. A connection failure leaves the archive available and suppresses delivery. GRUVE never resends the audio on a different plan automatically. Legacy options remain subject to provider access and retirement dates. An older request id can route to a replacement.

The on-device Nemotron stream retains its existing id `local/nemotron-streaming-en-0.6b`. It decodes during recording and returns text at stop.

## Audio controls

After stop and Segmented can trim quiet audio with **Silero**, **Earshot** or simple signal tests. Silero defaults to a 0.15 speech score. Earshot uses the same detector as the original pause finder. Build `cargo build --locked --release --manifest-path hear/segments/Cargo.toml` for Earshot and for Segmented. **Off** disables the speech model. Switch off both signal tests as well to keep everything. In After stop that includes uploading silence.

The optional volume gate compares each 32 ms frame's RMS level with a floor in dBFS. Moving the floor toward zero rejects more sound. The voice band gate tests what percentage of the frame's power is between 90 and 4100 Hz. These are inexpensive ways to screen quiet sound, rumble or high tones before model inference. They cannot tell the speaker from a video. Try quiet speech before raising either threshold. Rejected frames can still occur inside the padding around speech.

After stop preserves an uncut local WAV. Without a gate the local file models also lose their pause-based head start. In Segmented, the standard Silero gate keeps two seconds around detected speech and excludes longer quiet stretches from the archive. A custom gate keeps an **uncut recovery WAV** in the same private recording budget. It sends the filtered audio to the cutter and uses only that audio for whole-file recovery. If a detector fails, the recorder warns and passes remaining audio through unfiltered. The service warns when a custom gate rejects more than three quarters of the take.

The Segmented pause finder decides which audio gets submitted. A high level can omit quiet words. With a custom level, GRUVE warns if no audio qualified. It samples up to 128 short windows in gaps of at least 0.1 seconds and warns about sound within 12 dB of the floor. This can miss quiet words. Choose a level instead of Earshot for model-free cuts. Provider Streaming keeps its whole audio clock, so only the recording limit and timeout apply. Third-party engines may ignore these settings. The separate Parakeet listener has its own policy.

Settings are per provider and mode, shared across that mode's models. The service reads `after-stop/PROVIDER.json`, `segmented/PROVIDER.json` or `streaming/PROVIDER.json` next to its configuration on each start. Unset recording and recognition limits inherit the engine arguments. Zero recording seconds is unlimited. The recognition timeout bounds final recognition according to the selected engine's own retry policy.

## Batch speech recognition

Use `gruve engine NAME` to choose a file model. Each name starts its own engine and has its own optional configuration override. For example, an override for `assemblyai` only changes the default model's command. It does not change `assemblyai/universal-2`.

| Provider | Engine names | Published retirement plans |
| --- | --- | --- |
| AssemblyAI | `assemblyai` (STT-3.7), `assemblyai/universal-2`, `assemblyai/universal-3-pro`, `assemblyai/universal-3-5-pro` | [Universal 3 Pro and 3.5 Pro](https://www.assemblyai.com/docs/getting-started/model-versions-and-deprecations) may route to 3.7 from February 1 and March 1, 2027 respectively. |
| Soniox | `soniox` (stt-async-v6), `soniox/stt-async-v5` | [v5](https://soniox.com/docs/stt/models) routes to v6 after February 1, 2027. |
| OpenAI | `openai/gpt-transcribe`, `openai/gpt-4o-mini-transcribe`, `openai/gpt-4o-transcribe`, `openai/whisper-1`, `openai/gpt-4o-transcribe-diarize` | [The four older models](https://developers.openai.com/api/docs/deprecations#2026-08-26-transcription-models) are scheduled to retire on February 26, 2027. Dictation takes the plain text, without speaker turns. |
| Grok | `xai` (grok-stt) | |

GRUVE sends one model id. Providers can redirect retired requests. When AssemblyAI or Soniox returns a different model or omits the model field, GRUVE keeps the words and shows a completion warning. A provider repeating the requested id cannot prove which internal recognizer ran.

Run `gruve keys` to see which providers have readable local keys. This checks the files without a network request. To enter or replace a key, run `gruve keys set anthropic` or substitute a provider name from the list. Use the hidden terminal prompt or supply a single line on standard input. Leave the key out of the command arguments. Failed input leaves the previous key intact.

Each file under `$XDG_CONFIG_HOME/gruve/keys` must be owned by you with mode 0600, inside a directory with mode 0700. Double Base64 only obscures the contents. Your file permissions protect the keys. To import an existing NeoPi API key from the source root, run `PYTHONPATH=core/python python3 -m gruve.core.signin.keys PROVIDER` for `assemblyai`, `soniox`, `openai`, `openrouter` or `elevenlabs`. Direct entry needs no harness. xAI has separate OAuth. Custom scripts that use subscription credentials may still call their own sign-in helper.

Install NumPy and CPU ONNX Runtime for the engine's Python. Place [Silero v6.2](https://raw.githubusercontent.com/snakers4/silero-vad/v6.2/src/silero_vad/data/silero_vad.onnx) at `${XDG_DATA_HOME:-~/.local/share}/gruve/silero-v6.2.onnx` after verifying SHA256 `1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3`. These engines scan locally during capture and upload only after stop. Gaps of at least 1.2 seconds below 0.15 speech probability are cut, keeping 250 ms beside speech. Background voices can remain. Silence alone sends nothing. If silence can't be removed, for example because the model is missing, the uncut recording is sent and the status says why; a silent one is then sent too. The archive under `${XDG_STATE_HOME:-~/.local/state}/gruve/dictation/recordings` keeps the uncut WAV. If the engine or the controller dies while recording, the audio so far stays there as `inprogress-*/capture.pcm`; turn it into a WAV with `ffmpeg -f s16le -ar 16000 -ac 1 -i capture.pcm recovered.wav`. These files are not pruned.

All cloud engines receive lossless FLAC when `flac` or `ffmpeg` is installed (`flac` is about ten times faster), and WAV otherwise, also if compressing takes longer than a minute. OpenAI rejects files over 25 MB. AssemblyAI and Soniox jobs are deleted best-effort on terminal status; interrupted or uncertain requests can leave remote data. If a connection drops after a recording was sent, AssemblyAI, Soniox and OpenAI are not asked again, because they may have accepted it. xAI is: it can then transcribe, and charge for, the same recording twice, which is better than losing it. The text is still delivered once. `retry-pause` and `retry-resume` control retryable operations. Three "too many requests" answers in a row end the attempt with an error, because an exhausted quota looks the same. A provider's `Retry-After` is followed for at most two minutes. Each request to a provider is retried for up to 15 minutes, not counting pauses; after that the dictation ends with an error and the recording is kept. A job that AssemblyAI or Soniox accepted but does not finish is given up after the same time.

Language defaults to English. Override the engine's whole argv in `config.toml` (including `--model` for OpenAI); use `en`, `es`, `de` or `auto`:

```toml
[engines."openai/gpt-transcribe"]
protocol = "jsonl"
argv = ["python3", "-P", "-m", "gruve.transcribe.cloud.openai", "--model", "gpt-transcribe", "--language", "es", "--socket", "{socket}"]
```

## Managing filters

Open **Pipeline** or run `gruve filters`. Search and select an entry to see what it will do. The selection stays pending until **Apply**. To deliver the recognized words without processing, turn **Process my words** off and apply the change. You can choose the delivery method here when processing is off. Otherwise open **Deliver** at the end of the timeline. This method is shared by ordinary text pipelines. A final command takes the place of pasting and requires approval.

During a recording, check **This recording** and **Next recording**. **Apply now** changes the remaining steps while they can still be replaced. **Next recording only** leaves this take alone. If the recorder has already started the affected step when the request arrives, it keeps that step and tells you why the change applies to the next recording. The recorder decides at the instant it receives the request. See [Queue and history](#queue-and-history).

Use `gruve filters --classic` to open the rofi manager for Neovim, NeoPi and the older management commands. Both interfaces and the status bar use the same files.

In the classic manager, manual creation opens an executable Python stage in Neovim. The editor and NeoPi actions launch `alacritty` with `nvim` or `npi-nightly`. For prompt-based authoring, import a dedicated NeoProxy inference key from a terminal with `PYTHONPATH=core/python python3 -m gruve.core.signin.keys neoproxy` (hidden input, or pipe one token line). Never put a key in a prompt, script, or command argument. The client verifies `https://127.0.0.1:8800/v1/responses` with `$XDG_CONFIG_HOME/neoproxy/tls/root-ca.crt` (default `~/.config`). It requests GPT-6.3 Astra at medium reasoning and priority service. Prompt edits send selected filter source to the model; review the diff and treat generated executables as code running under your account.

### Post-processor Studio

In the native **Studio**, press Ctrl+N to name a post-processor and pick a starting function. Check the graph and function filenames, then choose **Create and edit**. Select a node to edit its source. Select a wire to see its Python assignment. Right-click to insert a function. Ctrl+Enter runs the draft on test text. Ctrl+S saves its files. **Apply** changes the selection for dictation. See the [walkthrough](../post/README.md) for a first script, examples and model calls.

### Existing recording steps

For an older selection that runs several steps, choose **Edit recording steps**. For a single existing script this command is in the document menu beside **Apply**. These controls describe that sequence.

The upper rows are settings. **Speech to text** selects capture, speech detection and recognition. **Words on screen** controls the shared display. **Luna** belongs to this pipeline. The numbered rows below run in order. **Deliver** shows what happens to the result. Where available the waveform uses the last saved levels. The blocks illustrate the current mode, without measuring latency or reconstructing exact pauses.

The Gallery sits beside the timeline on a wide screen. On a narrow screen, press Ctrl+K or click **Gallery**. Search for a file, a pipeline or a built-in text tool. **Open** shows its contents. **Add** puts it in the draft. You can also select a step and press A to add after it.

| What you see | What you edit |
| --- | --- |
| File in this pipeline | A file under `presets/<pipeline>/`. Two folders can each have a different `10-cleanup.py`. |
| Shared script | One executable in `presets/`. Saving it affects every pipeline that refers to that file. |
| Linked pipeline | Another pipeline's complete sequence. Press Enter to open its own timeline. Back returns to the parent draft. |
| Built-in text tool | A step stored in the order itself. Edit its fields and try an example locally. |

Select a step to see the exact file, its owner and any recognized provider, model or prompt. Alt+Up and Alt+Down move a step. Delete removes the step and leaves its file on disk. Ctrl+Z undoes and Ctrl+Shift+Z redoes a change. A final command always goes last. Ctrl+S saves the order. Saving a pipeline already in use affects future recordings. **Apply** selects a different saved pipeline.

If a file changed elsewhere, **Compare** shows the differences. **Keep my steps** keeps your draft with the newer files. Check them before trying to save again. **Use disk version** or **Reload** discards the draft after confirmation. Browsing and rearranging steps do not execute them. **Web editor** opens the browser version.

#### Luna edits during dictation

The status bar wheel skips Luna pipelines. It can still scroll away from one. Select a Luna pipeline explicitly from the menu instead. If an older bar, a rename or a manually changed selection leaves one active without approval, GRUVE asks you to select it again before recording. The private `.luna-choice` file records the selected link, pipeline name and Luna settings. It contains no transcript or API key.

Open the pipeline's timeline and select **Luna**, just above the numbered steps. **Try with text** lets you change both the starting phrase and the spoken instruction. Only **Test with OpenAI** sends this example. It runs separately without a microphone, earlier context, History or paste.

Choose **Preview** to see proposed edits while the original words go to the next step, or **Use edits** to pass on the edited text. The example shows what the first step will receive. Spelling checks and 60-second context both start off. Choose **Save** and review any request to send words to OpenAI. Use **Apply** if the pipeline is not selected. To disable editing, select **Off** in the Luna row and save again.

Luna is optional. It needs the OpenAI API key configured for GRUVE and Python's `httpx`. It sends transcript text directly to OpenAI, even with an on-device recognizer. Decisions scores the speech and GPT-6 Luna proposes an edit. The provider that transcribes audio is a separate choice. Ordinary cleanup scripts can run after Luna. A familiar folder name is only a name. Studio reads supported OpenAI and Anthropic cleanup calls without executing the script and shows the provider and model with the owning file. Treat a custom program’s destination as unknown until you inspect it. The OpenAI API may bill both judging and editing requests. The native and classic pickers ask before enabling a Luna pipeline. For scripts, `gruve preset NAME --allow-luna` makes that choice explicit. Ordinary pipelines need no flag.

Say “I opened the red folder. Luna, change red to blue. Thank you.” Green letters are new speech, yellow marks a change and a red strike shows a removal. You can say “Luna, undo that” or “Luna, confirm.” Confirmation is optional. Request and Complete are separate model scores and can change as you speak. They do not measure the probability that a correction is right. You can also say “My friend Luna will be there tomorrow” without asking for an edit.

The Studio timing label follows the recognizer’s actual ability to supply words. Segmented and compatible streaming models can work on words as they arrive. Models that only return text at the end and After stop run Luna on the final transcript. The older Parakeet phrase listeners skip Luna with a warning. Only the final recording enters the delivery queue as text. You can copy the original in History even after a correction. Timeouts preserve the original and an unavailable check can leave individual requests in the text.

Luna can also run before a Python post-processor. The graph then receives the edited words. Its folder holds a `.chain.json` with exactly two steps, Luna and the graph file. Any other list beside a graph is refused, because its other steps belong in the graph. The voice assistants set this with `gruve_profile live_editing`.

#### Changes described by voice

A voice assistant can also write a post-processor from a description, with the same backend as Studio Chat. A new one is saved in a folder of its own and is not active. A change to existing files waits as a private draft in `~/.local/state/gruve/dictation/post-processor-drafts/` until the assistant saves it, and a draft is refused once any file its writer saw has changed. The newest 20 are kept. The request and the files of that post-processor go to OpenAI, or to Anthropic when Haiku writes. GRUVE checks the form of the code and never runs it before you use it. See [voice control](voice-control/README.md) for the commands.

A text pipeline can include one direct first step such as `{"type":"luna","mode":"preview","repairs":false,"context":false}`. A linked pipeline cannot introduce it and an action cannot follow it. Preview passes the original words including requests to any later filters. A previous selection with Words on screen hidden still sends nothing for Preview. After you approve a separate Preview window, it can display proposals even with Words on screen off. Its edits are temporary. Use edits (Apply) works with or without that display and passes the verified result to later filters. Those filters can still change the text or send it elsewhere. A missing display disables implicit replies to highlights. A screen cover hides the panel for the rest of that recording.

With repairs enabled, Luna can also check ordinary speech for likely spelling errors. With context enabled the next recording may use up to 3,000 characters from the previous successful result within 60 seconds. It must use the same pipeline, delivery method and known X11 window. Tabs in one window share that identity. Downstream changes and held results are excluded. The service keeps this excerpt in memory separately from History.

An explicit address works without timing evidence. For an implicit reply like “undo that” the panel must have drawn the mark before a new segment started. A delayed upload does not make earlier speech eligible. The timing check is conservative when pauses were removed or segments overlap. Streaming only supplies a rolling transcript, so name Luna for feedback in that mode.

Preview lets the original words continue immediately and finishes rendering separately. A new recording dismisses the older view. Apply waits for a final check and keeps any evidence of a previously displayed edit if a new take starts. Window checks happen at recording start and explicit stop. Switching away and back between checks is invisible. Selecting another window at stop cancels speculation that used an earlier excerpt. An already sent request cannot be withdrawn.

#### Python filters in the native menu

Select the step and choose **Edit script**, or **Edit prompt** beside the prompt name. Ctrl+K finds a file. To create a script, choose **Python script** in the Gallery. Choose whether to keep the script in this pipeline's folder or share it with all pipelines. New filters use the function below. The saved file includes an adapter for standard input and output. Older executables open with their own input and output handling intact.

```python
def transform(text: str) -> str:
    return text.strip()
```

**Try offline** (F5 or Ctrl+Enter) runs the draft on the typed sample under bubblewrap with no network, home folder or credentials. A provider step can be skipped offline. For a recognized OpenAI or Anthropic script, **Test with** shows the destination, model, sample and prompt before sending. The review is for one paid request. **Not now** returns to the editor without sending. A saved script runs with your ordinary permissions during dictation. Read its code before applying it.

**Save** (Ctrl+S or `:w`) writes the edited files for their owner. If a recording still uses them, the page shows that it is waiting and offers **Stop waiting**. **Save only** creates a script without adding it. **Save and add** also puts the script in the timeline draft. Save the timeline separately to publish the order. **Save a copy** lets you keep the original. Undoing an order change cannot undo a saved file edit.

**Vim keys** uses a real Neovim in an isolated process when available. Try `cw`, `3cw`, `f` followed by a character, `/pattern`, `n`, Ctrl+D, Ctrl+U, Ctrl+E and Ctrl+Y. As in Vim, `D` deletes to the end of the line and `dd` deletes the whole line. With Vim keys off, Ctrl+F searches. Python coloring uses Tree-sitter where available. Pyright offers completion with Ctrl+Space and diagnostics with F8 and Shift+F8. The isolated workspace can report project imports as missing. See the [editor requirements and limits](../apps/editor/README.md).

#### Browser editor

Run `gruve studio NAME`, or in the classic manager choose a filter → **Open in web UI** or **Create new filter → Build a chain in web UI**. The editor opens in your default browser using `xdg-open`. Its loopback server is scoped to that filter, uses a private session URL and expires after an hour without contact. Don't share the URL. Opening the editor doesn't activate the filter or run its scripts.

Add a local executable, another preset, or a built-in text operation. For example, collapse spaces, replace a spoken term, then pass the result to a shared Python script. Reorder the stages and review the chain before saving. A terminal action must be last and replaces the normal input method. Removing a stage leaves the original script on disk. Referenced presets are live, not copies: editing one affects every chain that uses it. Remove those references before renaming or deleting it.

Saving writes `presets/<name>/.chain.json` (or `presets/.<name>.chain.json` for a standalone executable). This explicit order replaces filename ordering. Only listed stages run; an empty chain passes text through. To resume filename ordering, remove the manifest after checking which executables that will enable. Prompt edits can still modify existing scripts; use the studio to add or reorder stages. Restart an older daemon while idle before using visual chains, since it won't recognize the manifest.

### Vim editing

Studio’s Vim keys edit the open file. They work without a provider, a voice command or a post-processor. Old command launchers targeting a separate Neovim window are no longer shipped. If you installed a custom terminal action, it still runs only when selected.

## Delivery: the filesystem is the configuration

Everything lives in the directory holding `config.toml` (default `~/.config/gruve/`), created by the service or the picker on first use:

```
presets/<name>/          main.graph.py if present (.chain.json may only put Luna before it), else .chain.json order, else lexicographic executable order
input-methods/<name>     executables that put the final text on screen
active-preset         -> presets/<name>   (or any single executable; absent = raw)
active-input-method   -> input-methods/<name>
```

Each transcript goes to the first stage in the active preset. Executables read stdin and write stdout; the result feeds the next stage, then the active input method. Without a visual chain, name stages `1.py`, `2.sh`, … or `10-clean`, `20-format`; `sorted()` order is the run order. Hidden and non-executable files are skipped, so prompts and notes can sit beside scripts. Executables run with their own directory as the working directory, without a shell, and need a shebang. Stage and input-method choices are re-read for every dictation, so saving a chain or repointing a symlink applies to the next one; no restart or reload is needed.

In a text pipeline, a stage that exits nonzero, times out (90 s) or prints nothing makes the controller deliver the **raw transcript** and show the failure on the bar. An input-method failure is a delivery error.

For commands rather than text, name the last executable `*.action`. Its stdin is the processed transcript, but the action owns delivery. Its stdout is never pasted. On failure, including an earlier empty or failed stage, the controller reports an error without pasting raw text. The same happens if the recording ended by itself, for example because the microphone disconnected: a correction may have been cut off. An action must be executable and last. Restart an older controller while idle before installing action presets: older versions treated every stage as a text filter.

Built-in input methods `type`, `ctrl-v` and `ctrl-shift-v` are embedded in the package and rewritten whenever missing, so deleting one is harmless; copy one under a new name to customize it. They drop trailing newlines and append one space. X11 uses xdotool (+ xclip for paste); with `WAYLAND_DISPLAY` set they use wtype (+ wl-copy). Clipboard modes replace the clipboard. A missing `active-input-method` link is recreated pointing at `ctrl-shift-v`.

### Cleanup after recording

GRUVE creates examples once, when the pipeline library is missing. Each cleanup folder contains its own executable and a non-executable `system-prompt.md`. Change that file to give just that pipeline different instructions. Each executable is a short Python file with `async def process(said: str) -> str`. It writes out its conversation and sends it with an endpoint from `gruve.post`, see [the post-processor API](../post/README.md). The key or token is read on each run, so rotation takes effect on the next recording.

| Pipeline | Where the transcript goes | Sign-in |
| --- | --- | --- |
| `cleanup-luna` | OpenAI Responses, `gpt-6-luna`, priority tier, low reasoning, storage disabled | `gruve keys set openai` |
| `cleanup-haiku` | Anthropic Messages, `claude-haiku-5-5`, thinking disabled by default | `gruve keys set anthropic` |
| `cleanup-codex` | ChatGPT Codex subscription endpoint | External OAuth via `npi token openai-codex` |
| `cleanup-xai` | xAI chat completions | External OAuth via `npi token xai-oauth` |

An API run uses the provider account associated with its key. Final cleanup sends the whole transcript when speech recognition finishes. It can run independently of the optional Luna edits made during recording. An interrupted reply or a refusal is an error before the cleaner writes anything, and an empty result writes nothing. The normal pipeline failure rules above apply.

On an existing installation, copy the desired example folder from `shape/filters/examples/presets/` to a new name under `~/.config/gruve/presets/`. Check the prompt before selecting it. The scripts use the Python path set by the GRUVE service. The isolated Python sample runner has no network, prompt or private keys. It can test local transformations. A provider cleanup requires a real run. A stage may report token usage to the bar with `gruve usage '{"input_tokens":12}'`.

## Engine and control boundary

For an enabled editing pipeline, a start command can include `draft:true`. A supporting engine can send `{label:"draft", id:<start id>, segment:<update>}` over the authenticated speech socket. Each segment ID replaces its previous contribution. These packets never increment the completion count or enter status subscriptions. The final speech record remains authoritative. The controller sends replaceable snapshots to `gruve-overlay edit - --receipts` on a separate private pipe. Only page numbers of drawn marks return and EOF disables feedback for the take.

Runtime directory is private mode 0700, sockets 0600; one controller lock prevents duplicate owners. `--runtime`, `--config`, and `--state` allow fully isolated instances. Speech socket accepts only the launched process PID via Linux SO_PEERCRED. Engine argv substitutes `{socket}`. Protocol `jsonl` receives stdin `{command:"start"|"stop"|"shutdown",id:"..."}` and responds on stdout with the same id plus state `recording`/`transcribing`/`stopped` respectively, or `error`. A `transcribing` reply carries `ended:true` if the recording had already ended by itself; an action runs only after a stop reply without it, and never when `shutdown` is what ended the recording. The listener sends no such reply. A phrase is cut off only when its microphone is lost, and its recorder has then already exited, so a command is refused if the recorder was gone before the stop. If no recorder process is visible, a Parakeet phrases command waits one second for the connection to close instead. An action is also refused for speech outside a recording, or beyond the announced count. Initial `idle` is unsolicited. The stop acknowledgement is sent only after capture has closed, before transcription HTTP work begins. Speech uses a separate Unix stream: newline-delimited `{text,start_ms,end_ms,label:"speech"}` with recording-relative nonnegative timestamps. `process` protocol is for the listener, which starts recording when it starts and stops on a signal.

After the stop acknowledgement, the engine sends exactly one unsolicited `{type:"completion",state:"idle",emitted_segments:N}` or `{type:"completion",state:"error",error:"...",emitted_segments:N}`. The count is cumulative speech records successfully written by that engine process, not per recording. Each pending recording has its own engine connection and command reader. After the first start, an idle cloud worker that advertised `standby:true` can be prepared for the next hotkey. It opens no microphone until start. A completion may carry `warning`, shown beside a normal delivery. An engine that finished a recording but does not answer a waiting stop within `command_timeout` is closed; the text is still delivered. The controller waits in the background for the count to arrive on the separate speech socket and for destination commands to finish before publishing final `idle`; a nonzero destination exit publishes `error`. Stop's successful response only acknowledges closed capture, never delivery success.

Natural recorder completion uses the same path without a hotkey: once capture has closed, the engine emits `{type:"status",state:"transcribing"}` followed by the same completion object. The controller clears capture-active state, publishes progress and delivers the final audio normally. An explicit stop racing that natural closure returns on the closure event; a queued stop later receives idempotent `{id,state:"idle",emitted_segments:N}`. Only that engine waits for both completion and any queued stop acknowledgement before reuse or retirement. New recordings can proceed on another engine.

Control socket accepts one JSONL request, replies `{ok,result}` or `{ok:false,error}`. Commands match CLI; engine takes name, usage takes usage. Input method and pipeline defaults are symlinks. The `apply-pipeline` request can also change the remaining steps of the named foreground recording and returns which recording was affected. `subscribe` streams complete state snapshots immediately and on change. `{"command":"hold","id":3}` releases a stopped dictation to history. Menus can include the original `started` value to reject stale selections. Shutdown drains transcription and destination work within an explicit server-side budget: `gruve shutdown --timeout 180` (default 180 seconds), or `{command:"shutdown",timeout:180}` over the socket. Slow presets may need a larger budget. Successful shutdown has drained work; delivery failures are reported before termination. Only after the drain budget expires does shutdown report that unfinished work was cancelled and terminate it. The packaged service uses the same bounded-drain command when stopped; raw external signals remain emergency termination and cancel remaining work.

Control clients allow ten seconds to connect, then wait for the controller's response without a separate hidden deadline. Engine operation and pipeline stage timeouts remain authoritative, including when preset stages plus the input method legitimately take longer than either individually. Ctrl+C interrupts the waiting client with a nonzero exit; it does not claim the requested shutdown completed or cancel the controller's in-progress operation.

Sign in to xAI with `PYTHONPATH=core/python python3 -m gruve.core.signin login` (also `status` and `logout`). GRUVE has no client registered at xAI, so set `client_id` under `[xai]` in `config.toml` first. Alternatively, point `BNUUY_VOICE_ACCESS_TOKEN_FILE` at a JSON file with an `access_token`. If it is the sign-in file of another program, `client_id` has to be the one of that program. `client_id` is always read from the default `config.toml`, also when `--config` names another one. Audio capture requires pw-record or arecord. Consult `PYTHONPATH=core/python python3 -m gruve.transcribe.cloud.xai --help` for capture options.
