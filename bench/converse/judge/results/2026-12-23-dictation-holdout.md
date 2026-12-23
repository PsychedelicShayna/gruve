# A single check on fresh dictation pairs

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

The [record](2026-12-23-dictation-holdout.tsv) uses one-based pair numbers. A dash for proposal and scores means no request. Otherwise the three scores from `typesafe/jev-1.16` measure preference for a join, a change in meaning and preference for the proposed word. These pairs have no join candidate. Meaning must reach 0.90 and word preference 0.95 to apply the proposal. The earlier output must equal the earlier input with the specified phrase replaced exactly, including case and punctuation. Any other alteration counts as wrong.

There were 35 requests for pairs, including 16 controls. All returned scores. The first took 682 ms including startup, and the median of the remaining 34 was 204 ms, measured at the client. I made one pass without retries or tuning. Rechecking totals from the saved rows requires no provider calls.
