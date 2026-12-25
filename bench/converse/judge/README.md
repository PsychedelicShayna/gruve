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
| `complete` | 0.90 | **11 of 174 cut short**, 259 of 264 finished ones ended. Too many |
| | 0.99 | none of 174 cut short, 206 of 264 ended. The other 58 have to end in another way |
| `for_us`, in a window | 0.50 | 1 of 123 answers would send words meant for others, none of ours is held back |
| `for_us`, after a wake phrase | 0.20 | nothing of ours held back, but 12 of 15 answers let a mistaken wake through |
| | 0.30 | 7 of 15 let one through, 2 of 261 hold ours back |
| | 0.50 | 1 of 15 lets one through, 10 of 261 hold ours back |
| `needs_speech` | 0.30 and 0.70 | none on the wrong side, 7 of 264 in between |
| Yes-or-no follow-ups | 0.50 and 0.70 | none of 54 held back, none said to require speech |

Half of the answers took 0.22 s or less, and 9 of 10 at most 0.26 s, with three questions at a time on one connection. The computer that asked had a load of 5 to 19 on 20 cores. **Now and then the service is slow:** in a bad moment, 4 of 81 answers took longer than the limit of 1.5 s. A plain script without the judge saw the same. What happens without an answer is therefore a case for every day.

**What `complete` gets wrong at 0.90** are four of 58 unfinished sentences. Two only announce something: "I want to dictate a letter." Two are thinking pauses that could pass for an order: "Show me the ones that are."

**One wording was changed.** The question `for_us` now says that anybody may be talking in a window, and that after a wake phrase the assistant was just named. The old wording was measured once on the final sentences, the new one four times. Two of them were replaced in between, which can only affect the second row:

| Answers | Old | New |
|---|---|---|
| Words meant for others sent, in a window at 0.50 | 23 of 123 | 1 or 2 |
| Words meant for us below 0.50 after a wake phrase, finished or not | 22 of 261 | 9 to 11 |
| Mistaken wakes let through at 0.20 | 9 of 15 | 10 to 13 |

Two other wordings of `for_us` and two of `complete` were tried, on the practice sentences only. Those of `complete` did no more than a higher threshold does.

**Be careful with these numbers.**

- One author invented all sentences, a sixth of the unfinished ones were chosen to be hard, and nobody spoke them.
- Two final sentences were replaced after the first measurements, because one could also read them as finished. With them, 16 to 18 of 174 were cut short at 0.90, and 1 or 2 at 0.99.
- The same measurement repeated gives slightly different counts. Only the last one is stored.
- Nobody else talks in a `continuation` here, so overheard speech right after an ending was not measured.
- The program always says that 1.2 seconds were silent. On the practice sentences, 0.5 and 3 seconds gave the same picture; those runs are not stored.

The log of real endings decides whether the judge may end what you say.

The [dictation comparison](results/2026-12-23-dictation.md) measures a separate set of questions about adjacent transcripts.

The [single Jev run](results/2026-12-23-dictation-holdout.md) records 60 additional pairs, including where the examples and scoring overlap with calibration.
