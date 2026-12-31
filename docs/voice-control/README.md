# Voice control of GRUVE

Number One and Epsilon can change everything that the menu and Studio can change. Both use the same tools. Epsilon's backend has one more, `mute`.

| Tool | What it does | Where it is defined |
| --- | --- | --- |
| `gruve` | Reads the state, lists every setting with its allowed values, changes several at once | `converse/neopi/src/number-one.js` |
| `gruve_profile` | Lists, shows, switches, creates, copies and changes post-processors, and sets Luna live editing | the same file |
| `gruve_conversations` | Lists the voice conversations, begins a new one, goes back to an older one, renames one | the same file |
| `mute` | Silences what Epsilon says while it keeps listening | `service/converse/src/live/rpc.rs` |

A tool call runs `gruve control` with one JSON object on standard input. That reaches the recorder and the voice service over their Unix sockets, which only the owner can use. The same file gives both assistants a short explanation of the system (`VOICE_SYSTEM`).

## Conversations

A conversation is what the two assistants remember together: one NeoPi session of Number One and one of Epsilon's backend. A profile can have many. One is open, and a restart goes on with it.

| You want | Say, or run |
| --- | --- |
| A new one | “Fresh conversation”, `number-one-codex fresh`, or **New conversation** on the Number One page |
| The list, with both session IDs | `number-one-codex conversations`, add `--json` for a script |
| An older one back | “Go back to the conversation about the tax form”, or `number-one-codex conversations open tax form`, or its number |
| A title of your own | `number-one-codex conversations rename 3 Tax form` |
| A session in a terminal | The line that begins with `npi-nightly --resume` under that session in the list |

- **Nothing is left in the middle of something.** The menu and the command line refuse while an order is heard or carried out, Number One speaks, Epsilon works or a Live call is open. An assistant that is asked by voice is itself inside the conversation that is left. So its request waits until its turn and its speech have ended, and Epsilon's until the call has ended. It tells you first. “Stop” gives up a change that still waits.
- **Epsilon follows Number One.** If its backend is busy when the conversation changes, it changes its own session as soon as it is free.
- **A session that another NeoPi has open is not taken.** The voice service refuses to open a conversation whose session a terminal NeoPi holds. The other way round, a terminal NeoPi that is given a session the voice service holds does not write to it. It asks whether to fork it, to read it without saving, or to cancel.
- **Titles.** Until you name a conversation, its title is the first thing you said in it.
- **Where it is kept.** `conversations.json` beside the two session folders, in `~/.local/state/gruve/converse/profiles/codex/starts/<start>/`. The session files stay where NeoPi wrote them. Sessions from before this index appear in the list by themselves. Nothing is deleted.

The socket of the voice service takes `{"conversations":true}` and `{"conversation":{"action":"open","which":"tax form"}}`. The other actions are `new`, `rename` (with `which` and `title`) and `stay`. `after_turn` on `open` and `new` makes the request wait instead of being refused.

## Post-processors from a description

`draft` sends the request and the files of the post-processor to a model, and the model writes new files. It is the backend of Studio Chat. Luna writes unless `writer` is `haiku`.

| Request | What happens |
| --- | --- |
| `{"action":"profile_draft","new_name":"Bullets","request":"…"}` | Saved as a new folder. Not active. |
| `{"action":"profile_draft","new_name":"Fast","based_on":"current","request":"…"}` | A changed copy, saved as a new folder. Not active. The original stays as it is. |
| `{"action":"profile_draft","name":"Book","request":"…"}` | Nothing in the library changes. The reply has the diff and a draft id. Without `name` it means the active one. |
| `{"action":"profile_save","draft":"0badcafe"}` | Writes that draft. Refused if any file that the model saw has changed since. |

- **Making one active is always a separate call**, `use`. If the active post-processor uses the files of a saved draft, the change counts from the next recording, and the reply says so.
- **The code is checked, not run.** The checks show that the graph is well formed. They cannot show that it is harmless. It is Python and runs with your permissions once you use it.
- The replies name the files written (`written`), the files sent and to whom (`sent`), the companies it contacts (`providers`, with `unknown` for code of its own that may contact others), and every post-processor that a change reaches (`affects`).
- Drafts are private files in `post-processor-drafts` beside the recorder's `selection.json`, normally `~/.local/state/gruve/dictation/`. The newest 20 are kept.

## Installing

The Python code and `gruve-converse` belong together. With only one of them updated, the new tools report errors. This revision also changes how graphs are stored: a graph is a folder with `main.graph.py`. **An existing library has to be converted while the recorder is stopped, before the new recorder starts.** The new code does not run the old files as graphs, and the old code does not understand the new ones.

Do this while nothing records and no call is open. Run the blocks in one `bash` shell at the top of the checkout, because later blocks use the variables of earlier ones. Steps 1 to 4 stop nothing and leave the running release alone.

1. **Test the revision.** `service/test_authoring.py` must pass without skipped tests. It runs the path of a voice draft through the real authoring backend with a made-up model reply.

   ```sh
   python core/python/run_tests.py post shape service apps/controls core hear
   ```

   Do not install while `apps/controls/test_graph_studio.py` fails. Studio's graph pages then still expect the old file names and cannot be used with a converted library.

2. **Build the voice service and its panel** from the same revision. An older build does not have the tools, because they are compiled in. Cargo downloads crates that are not in `~/.cargo` yet, `reqwest` among them.

   ```sh
   systemd-run --user --scope -p CPUQuota=400% nice cargo build --release --locked --manifest-path service/converse/Cargo.toml
   systemd-run --user --scope -p CPUQuota=400% nice cargo build --release --locked --manifest-path apps/overlay/Cargo.toml
   ```

   The programs are then in `service/converse/target/release/` and `apps/overlay/target/release/`. An older `target/release/gruve-converse` at the top of the checkout lacks some of these tools.

3. **Prepare the Python release** beside the present one. It takes the compiled programs and the two desktop files that are not in the repository from the present release.

   ```sh
   umask 077
   LIB=~/.local/lib/gruve
   OLD=$(readlink -f "$LIB/current")
   NEW=$LIB/$(git rev-parse --short=12 HEAD)-voice/payload
   mkdir -p "$NEW"
   git archive HEAD | tar -x -C "$NEW"
   (cd "$OLD" && tar -c apps/hub.py apps/number_one.py apps/overlay/target/release/gruve-overlay bin/gruve-* \
       deliver/desk/target/release/gruve-paste hear/segments/target/release/gruve-segments service/bin/bnuuy-stt) | tar -x -C "$NEW"
   git rev-parse HEAD > "$NEW/../version"
   (cd "$NEW" && find . -type f -print0 | sort -z | xargs -0 sha256sum) > "$NEW/../checksums"
   ```

4. **Look at the conversion.** This only reads. Resolve every line that says “cannot convert” first, because one of them blocks the whole conversion.

   ```sh
   "$NEW/service/bin/gruve" migrate-graphs
   ```

5. **End the voice operator** on the Number One page of the menu.
6. **Stop the recorder, keep a copy, switch and convert.** The first line waits for unfinished recordings. The output lists each move, then each file whose code is rewritten or left as it is, with the reason. It should end with “Rewritten.” and the folder that keeps the earlier files, or with “No file uses the earlier names.”

   ```sh
   systemctl --user stop gruve.service
   BACKUP=~/.local/state/gruve/before-graph-folders
   mkdir "$BACKUP"
   for name in presets active-preset .last-pipeline .luna-choice; do
       if [ -e ~/.config/gruve/$name ] || [ -L ~/.config/gruve/$name ]; then cp -a ~/.config/gruve/$name "$BACKUP/"; fi
   done
   if [ -d ~/.local/state/gruve/dictation/studio-layouts ]; then cp -a ~/.local/state/gruve/dictation/studio-layouts "$BACKUP/"; fi
   cp -a "$LIB/current" "$BACKUP/release"
   ln -s "$NEW" "$LIB/.next" && mv -T "$LIB/.next" "$LIB/current"
   gruve migrate-graphs --apply
   ```

   If the conversion is refused, nothing in the library has changed. Do not start the new recorder. Undo as described below.

7. **Start the recorder** and see what is selected.

   ```sh
   systemctl --user start gruve.service
   gruve status
   gruve preset
   ```

   A selected graph that was a loose file with Luna live editing has to be approved for Luna again. Select it once more in the menu. Close and reopen a menu window that was open before.

8. **Install the voice service.** This starts and stops nothing.

   ```sh
   VOICE=~/.local/lib/number-one-codex
   cp -a "$VOICE/current" "$BACKUP/voice"
   PROGRAMS=$(mktemp -d)
   cp service/converse/target/release/gruve-converse apps/overlay/target/release/gruve-overlay "$VOICE/current/gruve-listen" "$PROGRAMS/"
   service/converse/tools/install-trial "$PROGRAMS"
   ```

9. **Update Epsilon's own prompt.** `~/.config/gruve/converse/codex/live-backend.md` replaces the built-in `service/converse/live-backend.md`. The tools work without this step. Keep a copy with `cp -a ~/.config/gruve/converse/codex/live-backend.md "$BACKUP/"`. Then compare the two files and copy over the `gruve` and `gruve_profile` lines and the section “Silencing the frontend”.
10. **Start the voice operator** on the Number One page of the menu.

### Undo the Python side

The earlier release cannot use a converted library, so the copy goes back with it. Everything that was changed after the conversion stays in `presets-converted`.

```sh
LIB=~/.local/lib/gruve
BACKUP=~/.local/state/gruve/before-graph-folders
systemctl --user stop gruve.service
cp -a "$BACKUP/release" "$LIB/.next" && mv -T "$LIB/.next" "$LIB/current"
mv -T ~/.config/gruve/presets "$BACKUP/presets-converted"
rm -f ~/.config/gruve/active-preset
for name in presets active-preset .last-pipeline .luna-choice; do
    if [ -e "$BACKUP/$name" ] || [ -L "$BACKUP/$name" ]; then cp -a "$BACKUP/$name" ~/.config/gruve/; fi
done
if [ -d "$BACKUP/studio-layouts" ]; then cp -a "$BACKUP/studio-layouts" ~/.local/state/gruve/dictation/; fi
systemctl --user start gruve.service
```

If Luna was on, select the post-processor again to approve it. Undo the voice side too, or its new tools report errors. Rename the backup folder before another attempt.

### Undo the voice side

End the voice operator in the menu, then put the earlier build back and start it again.

```sh
VOICE=~/.local/lib/number-one-codex
BACKUP=~/.local/state/gruve/before-graph-folders
cp -a "$BACKUP/voice" "$VOICE/.next" && mv -T "$VOICE/.next" "$VOICE/current"
if [ -f "$BACKUP/live-backend.md" ]; then cp -a "$BACKUP/live-backend.md" ~/.config/gruve/converse/codex/; fi
```

### Check it without speaking

These only read:

```sh
echo '{"action":"status"}' | gruve control
echo '{"action":"settings"}' | gruve control
echo '{"action":"profile_list"}' | gruve control
```

## Try it by voice

None of these has been tried with a real assistant yet. Every one has passed its test with stand-ins.

- [ ] “Switch providers from AssemblyAI to Soniox, and switch from segmented to streaming.” → one `gruve set`. Dictate a sentence.
- [ ] “Could you switch to this post-processing graph as the active one?” → `gruve_profile use`.
- [ ] “Turn on Luna live editing for the graph I’m currently using.” → `live_editing` with `apply`. It should say that words go to OpenAI.
- [ ] “Turn on Luna editing and disable the post-processor”, or “switch to a profile where it pastes directly.” → `live_editing` with the name `none`, then `use` of “Luna direct”.
- [ ] “Duplicate the current profile and make it use Haiku instead.” → `draft` with `based_on` current. The active profile stays the same until you ask to use the copy.
- [ ] “Make a new post-processor like that one, except that it writes bullet points.” → the same. Look at the graph in Studio with “show it to me”.
- [ ] “Make it so the first one that replies is the one that gets pasted.” → `draft` on the current profile. It should tell you what would change before it saves.
- [ ] Ask for a change to the active profile, then edit one of its files in Studio before you say “save it”. → It should refuse and offer a new draft.
- [ ] To Epsilon: “Be quiet for now”, then a task, then “you can talk again.” → `mute`. The task should still get done.
