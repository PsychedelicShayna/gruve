# Python Node in Filter Studio

Open **Python Node** in a filter or run `gruve-node-codex` to open a draft for the active filter. Choose an existing script in the top bar to edit it, or use **Clone** to work on a copy. A script reads the transcript from stdin and writes the transformed text to stdout. Keep the shebang and avoid extra newlines.

1. Give the script a name. Describe the transformation in the chat, write Python yourself, or do both. Enter sends a message and Shift+Enter inserts a line break.
2. Check the draft. The agent can read GRUVE source, existing nodes and prompts. **References** lets you attach text or select prompts. These and the current draft can be sent to the selected model. Keep private material out of the request.
3. The agent can try samples in a temporary Linux environment with no home or network. **Try sample** runs the visible script locally with your account's access. Review the code first. Both sample modes stop after 10 seconds or 1 MiB of combined output. Agent samples also have a 512 MiB address space limit per process.
4. **Save node** writes the executable script. Replacing a shared node changes every chain using it, including active chains. A new node only joins the selected chain after **Add to chain** and **Review and save**.

The chat uses the lowercase `codegen` role when configured. Otherwise it uses `openai-codex/gpt-6.3-astra` on low. Pick a different model or role in the field above the chat. Changing it ends the current conversation. If you edit while the agent writes, compare the two versions and choose which to keep. **Stop** leaves the last complete draft in the editor. Closing the tab ends the draft session.

## Separate trial

From the repository root, run `apps/filter_studio/tools/install-trial`. The installer packages the committed editor, adds a desktop entry and a launcher under `~/.local`, and leaves the ordinary menu and dictation installation in place. Use `--prefix` to change the installation directory. The editor requires Python 3, a browser and `xdg-open`. Agent features use `npi-nightly` and the isolated sample tool uses `bwrap`.

```sh
gruve-node-codex
gruve-node-codex --preset my-filter
gruve-node-codex --config /path/to/config.toml --preset my-filter
```

The URL opens a local editor for one preset. Its fragment grants editing access. Keep it private. The server exits after one hour without browser contact. New scripts use standard input and output so they can run on older GRUVE installations without the optional Python prelude.
