# Voice control of GRUVE

Number One and Epsilon can change everything that the menu and Studio can change. Both use the same tools. Epsilon's backend has one more, `mute`.

| Tool | What it does | Where it is defined |
| --- | --- | --- |
| `gruve` | Reads the state, lists every setting with its allowed values, changes several at once | `converse/neopi/src/number-one.js` |
| `gruve_profile` | Lists, shows, switches, creates, copies and changes post-processors, and sets Luna live editing | the same file |
| `mute` | Silences what Epsilon says while it keeps listening | `service/converse/src/live/rpc.rs` |

A tool call runs `gruve control` with one JSON object on standard input. That reaches the recorder and the voice service over their Unix sockets, which only the owner can use. The same file gives both assistants a short explanation of the system (`VOICE_SYSTEM`).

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

Do this while nothing records and no call is open. The Python code and `gruve-converse` belong together. With only one of them updated, the new tools report errors.

1. **Merge the folder format and the authoring backend first.** `draft` needs the `post/author.py` with `collect(root, targets, opened)`. Before that merge every draft fails without writing anything.

   ```sh
   cd <the merged checkout>
   python core/python/run_tests.py post shape service apps/controls
   ```

   `service/test_authoring.py` must no longer report skipped tests. They run the whole path through the real backend with a made-up model reply.
2. **Build the voice service** from the same revision. An older build does not have the tools, because they are compiled in.

   ```sh
   systemd-run --user --scope -p CPUQuota=400% nice cargo build --release --locked --manifest-path service/converse/Cargo.toml
   ```

   The program is then in `service/converse/target/release/`. An older `target/release/gruve-converse` at the top of the checkout lacks some of these tools. Cargo downloads crates that are not in `~/.cargo` yet, `reqwest` among them.

3. **Install the Python code** as a new release under `~/.local/lib/gruve/`, in the way the present one was made, and point `current` at it. Keep the present release for undoing. `~/.local/bin/gruve` follows `current`, so `gruve control` is new from the next call. The recorder keeps its old code until it restarts: `systemctl --user restart gruve.service`.
4. **Convert the library** if that has not been done. Look at the plan first.

   ```sh
   gruve migrate-graphs
   gruve migrate-graphs --apply
   ```

5. **Install the voice service.** Put the new `gruve-converse` in an empty folder with `gruve-listen` and `gruve-overlay` from `~/.local/lib/number-one-codex/current/`, or newer builds of those two. This starts and stops nothing.

   ```sh
   service/converse/tools/install-trial /path/to/that/folder
   ```

6. **Update Epsilon's own prompt.** `~/.config/gruve/converse/codex/live-backend.md` replaces the built-in `service/converse/live-backend.md`. The tools work without this step. Compare the two and copy over the `gruve` and `gruve_profile` lines and the section “Silencing the frontend”.
7. **Restart the voice operator** from the Number One page of the menu: end it, then start it. Close and reopen a menu window that was open before.

To undo, point both `current` links back to the earlier releases and restart the same two services. A converted library needs the newer Python code.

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
