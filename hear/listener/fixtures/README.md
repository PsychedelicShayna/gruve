# Clips used by `verify.sh`

No private recordings are kept here. `verify.sh` gets its clips from three places.

**Included**

| Clip | Expected |
|---|---|
| `known/jfk.wav` | the words in `known/jfk.txt` |

This is an 11-second excerpt from John F. Kennedy's inaugural address of 20 January 1961. It is a work of the United States government and in the public domain ([recording](https://commons.wikimedia.org/wiki/File:JFK_inaugural_address.ogg), from the Kennedy Library). The file is the sample distributed with [whisper.cpp](https://github.com/ggml-org/whisper.cpp/tree/master/samples).

**Generated for each run**

| Clip | Expected |
|---|---|
| `known/fox.wav`, `known/library.wav` | the sentence that was synthesised |
| `negative/silence.wav`, `negative/noise.wav`, `negative/melody.wav` | no transcribed speech |
| `hard/trailing-off.wav` | the last four words survive although the voice fades |
| `hard/over-noise.wav` | the last four words survive over hiss |
| `hard/start-stop.wav` | at least two segments, from two sentences with a pause between them |

The speech needs `espeak-ng`. Without it those clips are reported as skipped. Synthetic speech is easier than a real voice in a real room, so it does not replace the next group.

**Your own recordings**

Set `GRUVE_LISTENER_RECORDINGS` to a folder outside the repository with the same layout: `known/*.wav` and `hard/*.wav` with a matching `.txt`, and `negative/*.wav` for sounds that must not be transcribed. `hard/start-stop.wav` needs no `.txt`; only its segments are counted. Without the folder, this group is reported as skipped. A `known` clip may repeat its sentence.

## Matching

Case, punctuation and spacing are ignored.

- **`known`:** the word error rate must be at most 0.30.
- **`hard`:** the last four expected words must be in the transcript. The rest is not compared, because these clips test whether the end of a sentence is lost.
