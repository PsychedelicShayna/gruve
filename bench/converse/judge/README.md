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

## Results

Measured on 2026-12-23 with `typesafe/jev-1.16`. When asked directly on that day, the service named the version `jev-1.16-20261216`. [The whole report](results/2026-12-23-jev-1.16.md).

Every sentence was asked three times, so 174 answers stand for 58 sentences.

| Question | Threshold | On the final sentences |
|---|---|---|
| `complete` | 0.90 | **11 of 174 cut short**, 260 of 263 finished ones ended. Too many |
| | 0.99 | none of 174 cut short, 206 of 263 ended. The rest wait for an end phrase or 10 seconds |
| `for_us`, in a window | 0.50 | 2 of 123 answers would send words meant for others, none of ours is held back |
| `for_us`, after a wake phrase | 0.20 | no order held back, but 13 of 15 answers let a mistaken wake through |
| | 0.30 | 5 of 15 let one through; 3 of 260 hold ours back, all from one unfinished sentence |
| `needs_speech` | 0.30 and 0.70 | none on the wrong side, 8 of 263 in between |
| Yes-or-no follow-ups | 0.50 and 0.70 | none of 54 held back, none said to require speech |

Half of the answers take 0.22 s or less, and 9 of 10 at most 0.28 s. **Now and then the service is slow:** 1 of 576 took longer than the limit of 1.5 s, and in a bad moment 4 of 81. A plain script without the judge saw the same. What happens without an answer is therefore a case for every day.

**What `complete` gets wrong** are sentences that sound finished and are not: "I want to dictate a letter." Real thinking pauses ("Give me a second to.") are rarely a problem. The length of the silence, which the judge is told, made no difference on the practice sentences.

**One wording was changed.** The question `for_us` now says that anybody may be talking in a window, and that after a wake phrase the assistant was just named. Measured on the same final sentences, the old wording let 23 of 123 answers send words meant for others at 0.50. The new one had 1 or 2 in three measurements. Two other wordings of `for_us` and two of `complete` were tried, on the practice sentences only. Those of `complete` did no more than a higher threshold does.

**Be careful with these numbers.**

- One author invented all sentences, a sixth of the unfinished ones were chosen to be hard, and nobody spoke them.
- Two final sentences were replaced after the first measurement, because one could also read them as finished. With them, 16 to 18 of 174 were cut short at 0.90, and 1 or 2 at 0.99.
- The same measurement repeated gives slightly different counts.

The log of real endings decides whether the judge may end what you say.
