# Wake words

Hears "computer" and "number one" in samples that you pass in. It opens no microphone, writes no file, and never repeats what it heard, not even in an error.

[Number One](../../service/converse) can check a call spoken on its own against the local transcript and the spotter. Measurements so far are on files, not a room microphone.

```rust
let mut spotter = Spotter::load(folder, &Model::default())?;
for spotted in spotter.hear(position, samples) {
    // spotted.phrase, spotted.noticed_at
}
```

- Samples are 16-bit, 16 kHz, one channel. `position` counts them. If it jumps, listening starts afresh.
- `noticed_at` lies shortly after the phrase, also when you pass in a long recording at once.
- It hears the words, not whether you meant them: "my computer is slow" counts. It is also tuned to notice too much rather than too little. So a hit is a reason to check, not a wake.

## Checking a hit

The spotter alone notices something about once in 90 seconds of talk. `listen_again` asks a better recogniser, which you pass in, whether the phrase is among the words:

```rust
match listen_again(spotted.phrase, sentence, waited, |samples| recogniser.recognise(samples)) {
    Ok(around) => {}                 // the words before and after the phrase
    Err(Dropped::NotSaid) => {}      // ask once more 0.3 s later, with what was heard since
    Err(_) => {}                     // too late, or the recogniser is broken
}
```

- `sentence` is what was heard from 0.3 s before the sentence began until the hit. Only its last 1.5 s are asked about, so an earlier call in the same sentence cannot confirm a hit that is further away.
- **After a call that counts, let `sentence` begin behind the sound that confirmed it:** at the hit, or 0.3 s after it if the second question confirmed it. The spotter sometimes notices one call twice, half a second apart. Both hear the same words, so both would be confirmed. In the measurement that happened to 6 calls of 3816. This rule drops the second hit of all six, but six are too few to rely on it.
- `waited` is the time since the hit: nothing for the first question. After 1.5 s in all, an answer is too late.
- The words around the phrase are only those within the 1.5 s. What else belongs to the order is up to the caller, who knows when the hit was.
- Asking twice left 3 wakes in 23.6 hours of recorded speech that its transcripts do not explain. That is about the goal of 1 in 8 hours, but too few to be sure. Whoever talks about a computer still wakes it: the words are there, and only you can decide what counts as a call.

## Did the PC say it?

A video can say "computer" too. `judge_wake` compares words, not sound waves, so the delay of a wireless microphone does not matter. It needs what the PC played, as text; `listen_to_playback` gets that from the monitor of the output.

- **It takes time.** It was measured with what the PC played from 1.5 s before the hit until 0.8 s after it. So the answer comes 0.8 s after the hit at the earliest, plus the time of the recogniser, about 0.2 s. The delays of the second listen do not contain that. Less sound after the hit may do as well, see the [results](../../bench/converse/wake/results/2026-12-24-checks.md). A microphone with a delay needs more sound *before* the hit.
- If the PC said the phrase, the answer is `Echo`. If it was silent or said something else, `Clear`. If nobody knows, also because nothing was recorded, `Unknown`.
- When a person and a video say the phrase together, that is an `Echo` too if the recogniser finds the phrase in what was played, and the person is not heard. If it misses the phrase there, the answer is `Clear`.
- `judge_segment` and `remove_playback` do the same for a whole sentence. **Do not take what `remove_playback` leaves for an order.** It leaves out every word that the PC said in the same sequence, however far apart, so "do not delete the file" can lose its "not".

## The model

[`sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20`](https://github.com/k2-fsa/sherpa-onnx/releases/tag/kws-models), Apache 2.0, runs on one thread of the processor. It is not in this repository:

```sh
archive=sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2
curl -LO https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/$archive
echo "68447f4fbc67e70eee3a93961f36e81e98f47aef73ce7e7ca00885c6cd3616a6  $archive" | sha256sum -c
mkdir model && tar -xjf $archive -C model --strip-components=1
```

It knows the words by their sounds. The pronunciations are in [`src/spotter.rs`](src/spotter.rs), several for each phrase, because people in London, Edinburgh and Chicago say "computer" differently.

[How well it hears, and which other models were tried](../../bench/converse/wake/README.md).

## Building

`sherpa-onnx` brings its own ONNX Runtime. Its build script downloads both as finished libraries, 25 MB, from the project's release page **and does not check them**. To build only from a file you have checked:

```sh
archive=sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2
curl -LO https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/$archive
echo "26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed  $archive" | sha256sum -c
SHERPA_ONNX_ARCHIVE_DIR=$PWD cargo test --locked
```

One test needs the model: `GRUVE_WAKE_MODEL=$PWD/model cargo test --locked -- --ignored`.

If the same program also uses the `ort` crate, both run on the ONNX Runtime from this archive. The measuring program does that with Parakeet.
