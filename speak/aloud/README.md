# Reading aloud

Reads the text of an assistant aloud, sentence by sentence, and tells how far it is.

The [conversation service](../../service/converse) uses it.

```rust
let voice = Box::new(LocalVoice::new(program, model));      // gruve-phonon and its model folder
let mut mouth = Mouth::new(sound, None, voice, |asked_by, event| println!("{event:?}"));
mouth.speak(asked_by, speech, "I found it. Shall I open it?", false, 1);
mouth.stop();                                               // fades out within 30 ms
mouth.speak(asked_by, speech, text, false, 2);              // goes on with the second sentence
```

**What it tells** follows what has left the mixer of [`sound`](../../sound), not what was synthesized:

| Event | When |
| --- | --- |
| `voice.first` | the first sound is heard |
| `voice.sentence` | a sentence begins, and again every second while it goes on |
| `voice.ended` | the last sample was heard |
| `voice.failed` | the voice gave up, or had no sound for a sentence, and everything that it had given was heard. Also if there is nothing to read, or if the speaker was lost or something else silenced the speech |

Every event comes with the number of the event that asked for the speech. After `stop`, or when another speech has begun, nothing more is told about the old one.

**After `voice.failed`,** whoever goes on with `with_local` begins with the sentence that was told last. That is the one in which the sound ended, or the next one if all of it was heard. If nothing was heard, none was told.

**Sentences** do not depend on the voice, so a second voice counts them the same way. Every line ends one. Signs of Markdown, the addresses of links and what is crossed out are not read, while code and sums stay as they are. Of a bare address, only the place is read, as in "example.org". A sentence of more than 300 characters is cut at a comma or between two words.

**The local voice** is [`gruve-phonon`](../phonon), a program that keeps its model in memory (about 200 MB). It reads English only. To interrupt it, the program is ended and started again right away. If it gives nothing for ten seconds, it counts as stuck.

A cloud voice has to implement `Voice`. Then it is the usual one, and the local one takes over when it fails.

## Try it

This reads into a file, and no speaker is opened:

```sh
cargo run --release --example read -- <gruve-phonon> <model folder> /tmp/read.wav "I found it. Shall I open it?"
```

The recogniser of [`hear/listener`](../../hear/listener) wrote down such a file word for word.

`cargo test` uses tones and a shell script in place of the voice.

## Measured

On the build machine (20 threads, busy): the first sound comes after 0.1 to 0.2 s, or up to 1 s if the program was only just started. A sentence of seven seconds is ready after 0.7 s.
