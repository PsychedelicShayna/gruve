# How well are the wake words heard?

Plays files to the [wake words](../../../hear/wake/) and counts two things: how many calls are noticed, and how often something is noticed that nobody said. First for the spotter alone, then after each check that follows it.

```sh
cargo run --release -- spot MODELS zh-en:0.02:1.5:32:0 recording.s16
```

Recordings are 16-bit, 16 kHz, one channel, without a header. The settings are the name of the model, how sure it must be, how eager it is, how many readings it follows, and how long a pause it wants.

## Results

Measured on 23 and 24 December 2026 with `sherpa-onnx` 2.0.4. All figures: [the spotter](results/2026-12-23-spotter.md), [the checks after it](results/2026-12-24-checks.md).

| | Spotter alone | After the second listen |
|---|---|---|
| Calls noticed, nothing around them | 99.4% | **96.1%** |
| with echo of 0.4 s | 95.9% | 92.9% |
| with music 15 dB below | 97.6% | 94.7% |
| with other speech 15 dB below | 97.6% | 87.3% |
| with noise 5 dB below | 75.6% | 72.2% |
| Median delay after the phrase | 0.26 s | 0.43 s |
| Although no transcript has it, in 8 hours of speech | 316 | **1.0** |

The goals are 95% of the calls and at most 1 false wake in 8 hours. The first is reached only without noise, music or echo. **Whether the second is reached is open**: it is 3 in 23.6 hours, two of which may be gaps in the transcripts, and that is too few to be sure. These are only the false ones: whoever talks about computers wakes GRUVE by saying the word. The spotter needs between 1.1 and 1.7% of one thread, most in meetings; the recogniser only runs when it has noticed something, in meetings about 100 times an hour.

**Be careful with these numbers.**

- **No person called.** All calls were spoken by public text-to-speech voices, and echo, noise and music were mixed in by a program. A real voice in a real room, or a wireless microphone, may do worse.
- One author invented all sentences.
- The recorded speech is read aloud, or comes from meetings, speeches and interviews. Films, games and children are missing.
- `prepare.py` once wrote meetings and speeches next to silent, and they counted as hours without a false wake. It now stops when a recording is that quiet. If a kind of speech has no hits at all, listen to it first.
- Whether a phrase was said is decided by the transcripts of the recordings. Where they are wrong, so is the count. A phrase that is not in them counts as "nobody said it", also where they are missing. `report_speech.py --show` lists those hits.
- Where people in a meeting talk at the same time, the recording has that moment once for each of them. The 6.5 hours of meetings are 5.3 different hours.

## The material

Everything exists twice. Settings were chosen on the part `choose`. The figures above come from the part `final`, after the settings were fixed. For the spotter it was used once. For the checks it was used three times, because rules turned out to be wrong. **Do not choose settings on `final`**, or its figures mean nothing.

| | What | Where from |
|---|---|---|
| Calls | "computer" and "number one", alone and in sentences, by 106 speakers with British, American and foreign accents at four speeds | `calls.py` writes them, `say` speaks them, `mix.py` adds what is around them |
| Speech | read books, meetings, interviews, speeches in parliament | `sources.tsv` names each file with its hash and licence. `fetch.sh` downloads them, `prepare.py` joins them |
| Other sounds | silence, hum, a hummed melody, music, GRUVE's own sounds | `sounds.py` |

To measure everything again, with about 15 GB of space:

```sh
sh fetch.sh DATA                                # then unpack the models and voices into DATA/models and DATA/voices
python prepare.py DATA/speech DATA/sets choose-libri final-libri final-ami final-people final-voxpopuli
python calls.py DATA/calls                      # needs espeak-ng
cargo run --release -- say piper DATA/voices/vctk DATA/calls/final/vctk.list DATA/spoken/final   # and the other lists
python commands.py DATA/calls                   # "stop" and "over", and sentences of GRUVE itself
cargo run --release -- say kokoro DATA/voices/kokoro DATA/calls/own-speech/kokoro.list DATA/spoken/own-speech   # and DATA/calls/commands/*.list
python background.py DATA                       # takes its speech from final-libri and choose-libri, and needs own-speech
mkdir -p DATA/sounds
cargo run --release --features cues -- cues DATA/sounds/cues.s16   # GRUVE's own sounds; needs PipeWire and clang
python sounds.py DATA
python mix.py DATA final clean echo-0.4s noise-15dB noise-5dB speech-15dB music-15dB   # own-speech-* only fits the part commands
sh run.sh DATA target/release/gruve-wake-bench zh-en:0.02:1.5:32:0 DATA/sets/final-*.s16 DATA/calls/final/*.s16 DATA/sounds/*.s16
python report_calls.py DATA/calls/final DATA/hits/zh-en:0.02:1.5:32:0/final
python report_speech.py DATA/sets DATA/hits/zh-en:0.02:1.5:32:0/sets final
```

The checks need two more models, a speech detector and the recogniser. For each recording:

```sh
gruve-wake-bench segments silero_vad_v5.onnx RECORDING.s16 > SEGMENTS.tsv
gruve-wake-bench confirm PARAKEET 300 300 RECORDING.s16 SEGMENTS.tsv HITS.tsv > CHECKED.tsv
```

`report_confirmed.py` counts the calls that remain. For the false wakes, `report_speech.py` takes the lines of `CHECKED.tsv` with `found` in the fourth column instead of the hits. `scenes.py` and `commands.py` make the scenes with a video and the calls of "stop" and "over".

The scripts ran with Python 3.14, NumPy 2.5, SciPy 1.18, PyArrow 24 and soundfile 0.14.
