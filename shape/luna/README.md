# Try a Luna edit on invented text

From the repository root, with the usual GRUVE OpenAI API key and Python httpx available, pass a JSON array of **cumulative** snapshots. Each string replaces the previous recognition. The explicit `--openai` option sends the supplied words to OpenAI and incurs API charges. The replay prints the text to your terminal. It has no microphone, paste target, history entry or action runner.

```sh
printf '%s\n' '["The kite was red. Luna, change red to", "The kite was red. Luna, change red to blue. Thank you. We can fly it tomorrow."]' |
  PYTHONPATH=core/python python3 -BP -m gruve.shape.luna --openai
```

A successful edit returns “The kite was blue. We can fly it tomorrow.” Try reporting the same sentence as a quote, adding “Luna, undo that,” or replacing the first snapshot with a recognition error which disappears in the second. Add `--repairs` to let the editor propose small corrections to names even without a direct request.

## How to read a replay

- `draft` is the editable text at this instant. The final line contains `result` and an optional warning.
- `score` for a request is the address predicate. `complete` is a separate assessment of whether enough words have arrived. A word check reports the name-error score instead. Values are raw Decisions output from 0 to 1. They do not promise a particular success rate. An independent reaction or clarification can justify another look even at a low completeness score.
- A replacement must have an exact, unique source. A separate check sees the page with the proposed command missing, so it can catch a gap where an example belongs. A short “delete yellow” can stay on the page pending more speech. No fixed closing phrase is required.
- Only a normal, complete response can produce an edit. If a proposal fails or the recording reaches 32 edits, earlier verified edits can stand. A later contradiction rolls back the affected revision and anything built on it. Exceeding 48,000 characters, failing final verification due to an outage or exceeding the six-second finish budget restores the original transcript. A missing key or dependency leaves the words as spoken. A warning appears for these fallbacks. The editor can still miss a request, leave the words of a command in the result or misunderstand speech. Inspect the returned text.

The direct OpenAI client uses Luna Decisions for scores and Luna Responses for edits. It requests the fast tier, low reasoning, streaming, and disabled Responses storage. Only the stable rubric is marked as an explicit cache prefix. Earlier terms, if supplied by a caller, are bounded read-only text. A cache hit does not confer conversation memory. No OpenRouter fallback is used.

With spelling checks enabled, Luna checks prose for literal wording before proposing a name correction. It compares the old and new wording in both orders. For an undo it sees the edited passage on each side of the change, so “undo the folder color” has a subject. The check for deleting an underlined word still sees just that word.

The optional 60-second memory can help identify one term in a new request. For example, dictate “We chose violet for the index cards.” After delivery, stay in the same window and pipeline and say “The folder is white. Luna, replace white with the color we picked for the index cards in my last dictation.” Only the current draft can change. A model can still miss a reference or get it wrong. Tabs in the same window share its identity. Leave memory off if that distinction matters.

If the latest live check failed during a provider outage or was skipped in the following second, the editor retries that snapshot once when recording stops. It shares the six-second finish budget with final verification. A rejected proposal does not trigger a retry. With automatic spelling enabled, a check can start while the editor decides whether a new segment is a reply. A clear reply cancels the unused spelling check.

Run `core/python/run_tests.py shape/luna` for isolated tests with a simulated model and no API calls.
