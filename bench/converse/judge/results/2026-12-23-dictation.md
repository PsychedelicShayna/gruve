# Correcting an earlier word from later speech

The [120 invented pairs](../sentences/dictation.tsv) have five tab-separated fields. They give the category, earlier text, later text, misheard phrase and expected replacement. Two dashes in the last two fields mean the entire text should stay unchanged. Each pair has exactly one earlier reading and one later reading. The later text must always survive intact.

I used the first 100 pairs to tune proposal ranking and question wording. Of the 50 intended corrections, the original candidate generator found 31. Jev applied nine exact corrections and GPT-6 Luna Decisions applied eleven. Luna also lost a capital. Neither changed a control. I added 20 fresh pairs after review. On that first extra check Jev made four exact corrections and wrote a place name in lowercase. Luna made two exact corrections. Both left the ten controls unchanged. The lowercase error informed the final destination rule, so **all 120 pairs are now calibration data**.

## Final replay

The [scores](2026-12-23-dictation.tsv) use one-based pair numbers. I fed each pair as two consecutive non-overlapping segments into the dictation draft and recorded the proposal from `Decisions.review`. Both models received identical pairs and [questions](../../../../converse/judge/questions/dictation.json) through OpenRouter Decisions. A dash means no proposal and no request. An error keeps the initial reading. These are text-only checks, with no audio recognition or live timing cutoff. Live dictation can also drop late decisions.

I required context at least 0.90 and correction at least 0.95 in the same reply. The proposed earlier sentence must exactly match the expected result, including case and punctuation. Every wrong edit counts as an error, even on a pair that needed a different correction.

| Model | Exact corrections out of 60 | Wrong edits | Unchanged controls out of 60 | Median warm reply | Reported cost |
| --- | --- | --- | --- | --- | --- |
| typesafe/jev-1.16 | 33 | 0 | 60 | 224 ms | $0.001291 |
| openai/gpt-6-luna-decisions | 18 | 0 | 60 | 307 ms | $0.007019 |

The draft proposed 53 of the 60 expected edits. Both services received 89 candidate requests and a startup question. One Jev call returned no decision, counted as a miss. Timings exclude the first reply, which took 1.70 s for Jev and 0.68 s for Luna including startup. Costs sum the usage reported for this replay. Repeated calls can score differently, especially near a threshold. Keep Jev for now. The results do not predict an error rate on new speakers or languages.

The candidate generator preserves the conventional initial capitals in Git, Docker and Python. These examples informed that choice. It skips a spelling that reaches a clip boundary without a closing word or final punctuation, since another letter may follow.
