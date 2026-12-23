# How well does the judge decide?

Asks the [judge](../../../converse/judge/) about 384 invented sentences whose answers are known, and counts what each threshold would have done.

```sh
cargo run -- sentences/practice.txt
```

It uses the stored OpenRouter key, takes about 45 seconds and costs about a cent.

## The sentences

Two files with the same groups and different situations:

| File | For |
|---|---|
| `sentences/practice.txt` | trying out the wording of the questions |
| `sentences/final.txt` | the figures. Do not adjust the wording to it, or its figures mean nothing |

Under a heading stands the situation, and below it the sentences with three labels: complete, for us, needs speech.

```text
[short answer]
started by: window
waits for: needs_input: Shall I delete the old copy as well?
order: Move the slides to the archive folder.

yes yes no  | Go ahead.
```

- `started by` is `wake`, `window`, `continuation` or `key`. `waits for`, `order` and `report` may be missing. `#` begins a remark.
- **A sentence cut at a natural place is complete.** "Turn off the lamp" can be carried out, whatever else was going to follow. Nobody could tell from the words.
- **Full stops and capitals mean nothing.** The recogniser also puts them at a thinking pause: "I want you to look for the." is not complete.
- **Announcing something is not complete:** "I have a question about the tax form."
- To add sentences, add them to both files, in groups of the same size. Invent them. Never use what somebody really said.
