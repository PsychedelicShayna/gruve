# How well are the wake words heard?

Plays files to the [spotter](../../../hear/wake/) and counts two things: how many calls it notices, and how often it notices something that nobody said.

```sh
cargo run --release -- spot MODELS zh-en:0.02:1.5:32:0 recording.s16
```

Recordings are 16-bit, 16 kHz, one channel, without a header. The settings are the name of the model, how sure it must be, how eager it is, how many readings it follows, and how long a pause it wants.

## Results

Measured on 2026-12-23 and 24 with `sherpa-onnx` 2.0.4. [All figures](results/2026-12-23-spotter.md).

| | |
|---|---|
| Calls noticed, nothing around them | 99.4% |
| with echo of 0.4 s | 95.9% |
| with music or other speech 15 dB below | 97.6% |
| with noise 5 dB below, or a quiet voice | 75.6%, 71.4% |
| Median delay after the phrase | 0.26 s |
| Noticed although no transcript has it | 316 times in 8 hours of speech |
| Processor | 1.1 to 1.3% of one thread |

The spotter alone is far too eager. It is only the first of two steps: whatever it notices has to be recognised again before GRUVE wakes up.

**Be careful with these numbers.**

- **No person called.** All calls were spoken by public text-to-speech voices, and echo, noise and music were mixed in by a program. A real voice in a real room, or a wireless microphone, may do worse.
- One author invented all sentences.
- The recorded speech is read aloud, or comes from meetings, speeches and interviews. Films, games and children are missing.
- `prepare.py` once wrote meetings and speeches next to silent, and they counted as hours without a false wake. It now stops when a recording is that quiet. If a kind of speech has no hits at all, listen to it first.
- Whether a phrase was said is decided by the transcripts of the recordings. Where they are wrong, so is the count. A phrase that is not in them counts as "nobody said it", also where they are missing. `report_speech.py --show` lists those hits.
- Where people in a meeting talk at the same time, the recording has that moment once for each of them. The 6.5 hours of meetings are 5.3 different hours.

## The material

Everything exists twice. Settings were chosen on the part `choose`. The figures above come from the part `final`, which was used once, after the settings were fixed. **Do not choose settings on `final`**, or its figures mean nothing.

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
python background.py DATA                       # takes its speech from final-libri and choose-libri
mkdir -p DATA/sounds
cargo run --release --features cues -- cues DATA/sounds/cues.s16   # GRUVE's own sounds; needs the headers of ALSA
python sounds.py DATA
python mix.py DATA final
sh run.sh DATA target/release/gruve-wake-bench zh-en:0.02:1.5:32:0 DATA/sets/final-*.s16 DATA/calls/final/*.s16 DATA/sounds/*.s16
python report_calls.py DATA/calls/final DATA/hits/zh-en:0.02:1.5:32:0/final
python report_speech.py DATA/sets DATA/hits/zh-en:0.02:1.5:32:0/sets final
```

The scripts ran with Python 3.14, NumPy 2.5, SciPy 1.18, PyArrow 24 and soundfile 0.14.
