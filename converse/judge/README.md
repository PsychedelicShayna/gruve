# Judge

Asks a decision model about what you said, while you may still be talking:

| Question | What it is for |
|---|---|
| `complete` | Have you finished, or are you only thinking? |
| `for_us` | Did you mean the assistant, or somebody else in the room? |
| `needs_speech` | Does it take spoken words to answer you, or is a sound enough? |
| `asked_for` | Did you ask for exactly this step on your desktop? |

Each answer is a probability from 0 to 1. The judge decides nothing itself.

- **An answer takes 1.5 s at most.** It is asked for once. If more was said in the meantime, whoever asked drops the question.
- **A model that only says yes or no is refused at start-up.** The judge asks it how a coin fell that nobody has looked at. A decision model says about 0.5. That is the only extra request.
- **Your words are in the request and nowhere else.** An error names the kind of problem, and never repeats what the service wrote.
- **The questions are in `questions/`.** A different wording or model changes the numbers, so [measure again](../../bench/converse/judge/) after a change. The results so far are there too.

It asks `typesafe/jev-1.16` through OpenRouter, with the key that is already stored for the dictation filters.

```sh
cargo test
cargo run --example ask
```

The second command asks the service about every line you type, for a tiny fraction of a cent each. Try `turn off the lamp in the`.
