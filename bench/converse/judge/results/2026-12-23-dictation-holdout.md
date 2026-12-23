# A single check on 60 dictation pairs

Jev made 10 exact corrections in 30 opportunities. It left 19 errors alone and made one wrong edit. **All 30 controls stayed unchanged.** The later text survived intact in all 60 cases.

I froze the code at `dde989ccb5439f99c38f9b723a420dc46ad85148` and committed the [60 invented pairs and expected answers](../sentences/dictation-holdout.tsv) in `0278337` before scoring. The same author who worked on [calibration](2026-12-23-dictation.md) wrote these examples. They cover similar categories, and some readings are ambiguous. This small English sample cannot predict performance on real dictations.

| Intended change | Exact | Missed | Wrong |
| --- | ---: | ---: | ---: |
| Name | 1 | 4 | 0 |
| Place | 1 | 3 | 1 |
| Similar sound | 8 | 2 | 0 |
| Technical term | 0 | 5 | 0 |
| Spoken correction | 0 | 5 | 0 |

The local proposal for pair 9 changed “hungry” to “hungary” and Jev accepted it. The expected spelling was “Hungary”. Eleven misses had no proposal, including all five explicit spoken corrections. Eight proposals fell below the acceptance thresholds. The judge remains optional.

## Reading the record

The input fields are category, earlier text, later text, old phrase and new phrase. Two dashes mark a control. For each pair I created a fresh draft, added two consecutive non-overlapping segments of 118400 samples each, then called `Decisions.review(2)` once. The provider client was shared across pairs. I waited for each answer without a live Stop cutoff. Live dictation may discard late answers. This checks text decisions only, with no recognition, overlap or audio timing.

The [record](2026-12-23-dictation-holdout.tsv) uses one-based pair numbers. A dash for proposal and scores means no request. Otherwise the three scores from `typesafe/jev-1.16` measure preference for a join, contextual clarification including spelling and preference for the proposed word. These pairs have no join candidate. Meaning must reach 0.90 and word preference 0.95 to apply the proposal. The earlier output must equal the earlier input with the specified phrase replaced exactly, including case and punctuation. Any other alteration counts as wrong.

There were [35 timed requests](2026-12-23-dictation-holdout-times.tsv) for pairs, including 16 controls. All returned scores. The first took 682 ms including startup, and the median of the remaining 34 was 204 ms, measured at the client. I made one pass without retries or tuning. Rechecking totals from the saved rows requires no provider calls.

## Limits of the comparison

I counted pairs 26–30 as intended edits to measure whether a spoken change of mind survives as just the new wording. In calibration, changes of mind were controls. The [frozen questions](../../../../converse/judge/questions/dictation.json) explicitly reject that kind of rewrite. With the calibration definition, the same run gives **10 exact recognition fixes, 14 misses and one wrong edit out of 25**, with 35 of 35 controls unchanged. The original 10/30 therefore cannot be compared directly with the calibration score of 33/60.

My initial duplicate check covered the earlier text only. Pair 7 repeats the later sentence and expected city from calibration pair 16, with a different earlier phrase. That was the sole successful place correction. Excluding it leaves 9 exact corrections in 29 opportunities under the original labels. Pair 3 reverses the Philip/Phillip distinction in calibration pair 102 and was missed. I retained both rows and their original scores.

## Client and measurement

The portable `gruve-joins` binary had SHA-256 `6f21a5545d977be7f4ec82583b1e91b6264ff174e0abac37512ae9f2b4e6a8d7`. The judge sources and compiled-in questions matched the frozen tree, last changed in `0deace2c449f13d173fa6c7dd45d131076643cf0`. The binary does not attest to a particular Git commit.

I replaced each draft's request transport with a line-by-line relay to one signed-in client process. It sent each proposal in order and returned the three scores to the waiting draft. The timer ran from receiving a proposal at the relay to reading the client's reply, excluding the link to the draft. The first request includes launching the process. The timing file maps the recorded durations in order to rows with proposals. The later text was checked by assertion during the run and is absent from the output record.
