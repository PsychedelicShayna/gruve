# The conversation machine

Decides everything that happens in a hands-free conversation: which sound is played, when an order is sent, what happens after a failure. It does none of it itself. One event goes in, and a list of things to do comes out.

```rust
let mut machine = Machine::new(Limits::default());
for effect in machine.step(&envelope) {
    // The service carries it out. What comes of it returns as another event.
}
```

An answer carries the number of the event whose step asked for it as its `cause`. `worker.done`, `new_session.done`, `text.whole`, `shaped` and their failures count only with it, because a late answer to an earlier request looks the same otherwise.

It has no clock, microphone, network or speaker. The same events always give the same effects, so every situation can be tested, ten minutes of silence included.

## What works so far

Orders that begin with the talk key: pressed once, GRUVE listens. The order ends when the judge finds it complete, with an end phrase such as "thank you", after ten seconds without words, or when the key is pressed again. Whoever goes on talking right away opens it again. Beginning to dictate ends the order as well, and what is dictated does not open it again. A "yes" that began less than 0.1 seconds before that may already be dictated, so it allows nothing. The words are recognised piece by piece and once more as a whole, and cleaned up before they go out. Half an order is never sent: if the microphone goes away or nobody knows the words, the recording is kept for "try again".

GRUVE remembers every answer of the recogniser. If one of them had words that the text lacks, the text is not complete, and the order is not sent like that. The same goes for a "don't" or "no" that the text lacks, also if the text is a plain "yes" to something that the assistant asked. When something has to be recognised again, the answers to both requests count, whichever comes first. This also holds for an answer that comes when the text seemed to be final, until the order goes out. If the recording as a whole has more words than its pieces and this PC may have said them, the recording is kept too. If the newest answer says that only this PC spoke, but another one had words of the person, the recording is not thrown away before the time for the missing answer about all of it is over. When every answer that was asked for is there, that decides it. A correction that nobody announced then comes too late.

A spoken command can be understood late. It means what was ordered before its first word, also if that word was only noticed later, so an order that was typed meanwhile stays, also after "stop" and between "never" and "mind". A recording that is sent again makes nothing newer that was said in it. For as long as it is kept, GRUVE remembers what "never mind" and "try again" meant while it was spoken. If the assistant is already busy with a later order when an old "stop" is found, that work ends too, and an order that was just on its way goes out again with a note. "Try again" means the last thing that had failed by then. If the order that was meant has gone out, was dropped or was sent again by hand since then, no other one takes its place. If a command was perhaps said twice, the later time counts only if nobody ever heard any other word. Otherwise the earliest place counts where any answer has it. If it is not clear which of two orders "never mind" means, GRUVE takes back neither and says so. If it is not clear which of two failed things "try again" means, it sends neither. "Stop" and "fresh conversation" then end both. A "don't" that any answer has, wherever it stands, rules out both commands: the final text can have lost it, and then the person meant the opposite. So both wait up to two seconds for answers that are still missing, as a "yes" does. The two seconds begin when the words become that command, and anew if they meant something else in between. So it gets them also if half of it was known before, if a corrected answer makes it one, or if the time for everything else is over. A noise in the meantime does not make them wait longer for an answer that was already late. "Stop" counts as soon as any answer about everything that was said has it, whatever the others say. A spoken "yes" allows a step only if every answer of the recogniser agrees, also the earlier ones. It waits up to two seconds for those that are still missing. All of it must be said while the same question was the newest one, GRUVE's name too, and no other may have come and gone in between. Without the name, the person must also surely have said it and not this PC. It counts when the speech began: before a question, or less than 0.2 seconds after it, it is no answer to it, and up to 0.3 seconds after a sound of this PC it may still be that sound. Both times count from the newest sample that GRUVE knew then. That one can be up to 0.1 seconds old, so measured by a clock they can be that much shorter.

That somebody speaks is only noticed a moment later. So silence counts only up to the moment before which everything has been told, and a "no" that began in time is heard before the "yes" allows anything. When the key ends an order, GRUVE waits 0.1 seconds of sound for a word that began before it. Such a word belongs to the first order that was still open then, also if the key was pressed again since. If GRUVE can wait no longer, because the assistant died, the microphone is gone or the listener has fallen silent, the end counts as missing: the order goes out and a "yes" counts only with an answer about the whole recording that was asked for after that. The same goes if the microphone is gone while the key is still on. An answer cannot be about what was said after it came. So whoever recognises the whole recording has to wait until its last sound is there, or the end is missing in the answer too. If it has only the beginning of what somebody was saying, it counts as an answer without that piece. If nobody ever tells the end of a piece, only an answer that was asked for after GRUVE stopped waiting for it has all of it. If GRUVE is told of such a word later after all, it still belongs to that recording, also if that was put aside meanwhile, and never to the next one, so nothing is sent twice. A new microphone ends that: what it hears is no part of an older recording. Whatever began after the key was pressed again is a part of the next one, however late GRUVE is told.

Whoever is speaking when the key is pressed means the whole sentence, so the recording begins with its first word (`from` of `utt.began`). GRUVE may be told only later that the sentence was over before the key was pressed. Then it is no part of the order. If the whole recording was already asked for, it is asked for again, and unless the assistant has got the order already, it waits for that answer. The listener may also tell the end of the last words so late that the order already has its text. Then all of it is recognised once more.

The time of a key press is only known from the newest sample of the microphone, and that can be 0.1 seconds old. So nobody can tell on which side of the key a word was that began or ended in that time. Such words are never thrown away. But a "yes" allows nothing if one of its own words may have been over before the key, or if any later recording has a word that may have begun before this one ended: that word can be a "no". That also goes for words of a later recording that began that soon if no piece has them, because nobody knows where they were. As long as the recogniser still owes an answer about all of such a recording, it may have some. What was heard there still counts if that recording is dropped. Once everybody has heard that there was only a noise, it does not count any more. A word whose end nobody told may have been over as soon as it had begun. The same goes for what was ordered between such a word and the key: "never mind" and "try again" do nothing if it is not clear whether they mean that.

What this asks of whoever records. Positions count samples, and an end is the first sample that does not belong to it any more:

- `from` of `utt.began` is what is known at that moment. If `speech.start` tells of a word later that began before the key, the recording has to have it from its first sample. So keep the last seconds of sound from before a recording.
- `transcribe_segment` tells to which utterance a piece of speech belongs. It can go on after the key has ended that utterance, or after the next one has begun. The recording needs all of it, so two recordings can have the same sound.
- Each recording has two bounds. It **begins** at `audio` of the event that caused `utt.began`. It is **over** at `audio` of the event that caused `utt.ended` and 1,600 samples (0.1 seconds) more, or where the next one begins if that is earlier. `audio` never goes back, also not if GRUVE or the listener starts anew: whoever tells the machine counts on from there. The clock does not matter: two key presses can have the same `audio`, and then there is nothing between them. Whatever begins where it is over, or later, is no part of it. A `utt.reopened` takes the end back.
- `transcribe_whole` means the recording from the first sample of its first piece to the end of its last one. Leave out pieces that ended where it begins or before, and those that belong to another utterance.
- Sometimes `transcribe_whole` is asked for although not everything has been told: the microphone was lost, the assistant died, or the listener fell silent. Only the sound knows then whether there were more words.
  - If nobody told of any piece, it means the sound from where the recording begins.
  - If somebody can have spoken before it was over without being told of, it goes on at least until there.
  - If nobody told the end of the last piece, that piece goes on until the next recording begins, or for as long as the listener lets one piece be.
  - If there is no such end, or no sound that late, it goes on until the last sample.
- The machine takes this at its word. An answer to `transcribe_whole` is about every piece that began before the end that the recording had when it was asked for, also if somebody only tells of that piece later.
- So keep all of this sound until the utterance rests as `done`, `empty` or `dropped`.
- A newer `transcribe_whole` for the same utterance replaces the older one. An answer to the older one may still come. The machine knows by its cause what it is worth.

If the whole recording has words and no piece of it does, nobody knows when they were said. GRUVE's name alone in a piece tells nothing about the other words. Then a "yes" allows nothing. Neither does it if the pieces are no "yes" by themselves, and this PC made a sound while GRUVE recorded, or a piece has a word that the whole recording lacks. GRUVE's name changes nothing about that. "Stop" ends everything that was ordered until the key ended the recording, and "never mind" and "try again" do something only if they meant the same all that time. If this PC made any sound while GRUVE recorded, also between two pieces without words, the words can be from it, and the recording is kept. If an order goes on after its end, whatever this PC played in between is in it too. If the beginning of speech is told more than five seconds late, GRUVE may not know any more what came before it. Then "never mind" and "try again" do nothing where that matters, and "stop" and "fresh conversation" end what was ordered up to then.

Typed orders: they reach the assistant one after the other, and its reports become sounds. Lost, late and repeated answers, a program that dies or falls silent, a provider out of usage, "stop", "never mind", "try again" and "fresh conversation" are covered. "Explain" goes to the assistant.

Workers: the assistant sends helpers, gives them more to do and stops them. Their results wake it, or travel with the next order.

Questions about the desktop: a step that needs the person's word is heard, and "yes" or "no" answers the newest one. If the assistant has asked something itself since then, a plain "yes" or "no" goes to the assistant and the step still waits, also after an "explain" in between. A question that is read aloud counts from its first word, because many people answer before its end. With GRUVE's name it is for the step. In the same way, "try again" and "send it" go to the assistant if it had asked something since the last failure when the person began to speak, and with GRUVE's name they send again what failed. A serious step needs GRUVE's name with it, so a key or a command from outside cannot allow it. The assistant can ask for itself too. Then the question ends with its turn.

Reading aloud: the assistant's answers, its questions and texts that a worker left are read one after the other. Players pause for it. While somebody talks to GRUVE or dictates, the voice is silent. Afterwards it goes on from the beginning of the sentence, or ends if they gave an order, and the assistant learns where it stopped. What nobody has heard yet is read later instead. "Never mind" means the speech, unless something was ordered since it began; the first table below has every case. That stays so if the voice is paused in between and goes on, or fails and the other one goes on, because for the person that is the same speech. If a report comes during a pause that some of it was heard, that was before the pause. Both end only the text that is being read. Others behind it were not heard yet, so they are read next, and only "stop" and "fresh conversation" end them too. Without a microphone, the talk key ends the text as well. If the voice had not reported anything by then, the words are shown, because perhaps nobody has heard them. GRUVE's voice counts as a sound of this PC from when it was asked to speak until 0.3 seconds after its end, because the report of its first word can be late or lost. The machine publishes both moments, so that they are known after a restart. If something else is done while a text is being read, the closing sound comes when the voice is silent. If they asked for words about it, those are read next. If anything is still open then, a question for example, the note about it is shown instead. If the voice fails, the one of the computer goes on with the same sentence, and if that fails too, the words are shown. Whoever asked for words does not get only a sound: the assistant is told once, and then its note is read; the second table below tells how long they wait for words. If the note offers something, a "yes" after it is for the assistant.

What "never mind" means while something is read. The report of the first word can be late, so an order from before that report can be newer than what somebody heard, or older:

| The newest order was given | nobody has confirmed it yet | the assistant or a worker is busy with it |
|---|---|---|
| before the voice was asked to speak | the speech | the speech |
| the same, and no first word is reported yet | unclear | the order |
| after that, before the first word was reported | unclear | unclear |
| after the first word was reported | the order | the order |
| while the voice was paused, and it still is | the order | the order |

"Unclear" takes nothing back, and GRUVE says so. An order that somebody is busy with is not taken back either: GRUVE says that only "stop" helps. If nothing was ordered, it means the speech, or nothing as long as no first word is reported.

Whether somebody who asked for words still waits for them:

| What happened since | They wait |
|---|---|
| only "received" or "progress" was reported, or the turn ended because a worker goes on | yes |
| they ordered something else | yes, until they know where things stand with the first one |
| a worker that was sent for it is done, also behind another order that was answered | yes, for its result |
| something was read to them, and no worker is busy with it | no |
| something was read to them, and a worker goes on with it or its result is not told yet | yes, for its result, because that may have been "I am looking into it" |
| the assistant reported how that goes, and a worker goes on with it or its result is not told yet | yes, for its result |
| the assistant was told once and has only a sound again | no, its note is read instead, and without a note there is the sound |

Restarts: if GRUVE dies, the journal has everything that is needed to go on. Nothing is sent by itself. Whatever was under way is kept, and "try again" sends it.

Still to come, each in its own part: waking up by voice, listening for an answer without the key, being talked over. GRUVE cannot explain its own failures aloud yet; the notice on the screen says why.

## Where things are

| File | What it decides |
|---|---|
| `capture.rs` | an order while it is being spoken, and when it is over |
| `places.rs` | where a word of one text stands in another |
| `repeated.rs` | when a command was said for the last time, if it was said more than once |
| `settle.rs` | its final text, and what happens when words are missing |
| `utterance.rs` | an order, from checking it to a resting place |
| `turn.rs` | the assistant: starting it, and the beginning and end of its turn |
| `prompts.rs` | what it is sent, and what becomes of what does not arrive |
| `workers.rs` | who may be sent, and what becomes of a result |
| `asks.rs` | questions about a desktop step, and who may still ask |
| `attempts.rs` | for which order something is done, and whether that is still allowed |
| `restart.rs` | "stop" and "fresh conversation" |
| `restore.rs` | what is left after GRUVE itself was restarted |
| `reports.rs` | what each report sounds like and leads to |
| `mouth.rs` | what is read aloud, when it is silent, and what happens when a voice fails |
| `run.rs` | when a matter is over, and the soft sign that work goes on |
| `phrases.rs`, `limits.rs` | what GRUVE understands by itself, and how long it waits for what |

The rules are tables with numbered rows. `self.row("U22")` stands where row U22 is carried out, and `Machine::rows()` tells which rows a step used.

## After a restart

```rust
let (mut machine, effects) = Machine::restore(&journal, &orders, Limits::default());
```

The journal is every event that went in, and every one that the machine published, in one order and each with its cause. `orders` are those whose recording or text is still on the disk. The effects are to be carried out before the first step.

- What was decided is taken from what the machine had published. What was said is taken from the answers of the recogniser, with the functions that the running machine uses. So an order that had its final text goes out with exactly that, and without being recognised again.
- One thing is not in the journal: a request to the recogniser that nobody answered. If GRUVE gave up waiting for one and took the text from the pieces, and an older answer about everything had other words but as many of them, the kept order shows that answer after a restart. This is rare, once in 250,000 random conversations, and nothing goes out before the person sends it.
- Whoever was still speaking may have said more. Then "try again" recognises the whole recording. The same holds if the key ended the order just before, because nobody may have noticed the last words yet.
- If they were cut off in a later sentence, that answer has more words than the pieces. They only count if this PC is known to have been silent while the sentences were said. Otherwise the order is kept again, each time, and only saying or typing it anew helps.
- What "never mind" or "try again" would have meant before the restart is gone. If such a recording is sent again, GRUVE only says no.
- An order that may have reached the assistant is sent again with a note that says so.
- Every worker died too. The assistant learns which ones with the next order.
- What workers brought back is told again unless the assistant had surely finished a turn about it. Now and then it hears something twice, but nothing is lost.
- A question that the assistant asked at the end of its turn is still open. Questions about the desktop, and what waited to be read aloud, are gone with the turn that they belonged to.

The numbers of orders and workers go on where they were. Those of prompts, speeches and questions go on behind the highest one that the journal has, so one that nobody had answered can come again. Whatever still answers to a request from before the restart must therefore not be given to the new machine. It also has to take at least 0.3 seconds until the microphone is open again, or a sound from before the restart can count for what is said behind it. If GRUVE had paused a player, the service has to let it go on, because the journal does not know about it.

## Traces

A trace in [`bench/converse/traces`](../../bench/converse/traces) is a conversation written down: every event, the rows it went through, and every effect. The tests play all of them on a virtual clock, and fail if one goes differently or a row has none.

To add one, write only what happens, with the time in milliseconds:

```json
{"about":"A typed question gets its answer as a single sound."}
{"at":0,"event":{"type":"typed","text":"Is the library open on Sundays?"}}
{"until":30000}
```

`{"at":5000,"restarts":true}` kills GRUVE at that moment and goes on with what the journal has. It counts as an event for the causes behind it.

With `"chunk_ms":100` in the first line, the microphone brings its sound only every 0.1 seconds.

Then let the machine fill in the rest, and read whether it is what should happen:

```sh
RECORD_TRACES=1 cargo test
git diff ../../bench/converse/traces
cargo test
```

## For whom something is done

The assistant never says for which order it sends a worker. So each job remembers every order that the assistant may have had in mind, and GRUVE says and allows only what is true for all of them:

- A step is refused if any of those orders was taken back.
- "A worker is still busy with it" is only said when the job can be for no other order. Otherwise GRUVE says "may".
- An order can be over before GRUVE learns it, if its turn began before it was confirmed. Work that may be for it is not followed up once somebody has stopped the other order that it may be for.
- "Yes" makes an order as fresh as if it had just been given, but only if the step surely belongs to it.

In doubt GRUVE asks once more or refuses a step. So as long as confirmations arrive, nothing goes on that somebody has stopped.

## Random conversations

`tests/random.rs` plays thousands of conversations in which answers are lost, doubled or late. `tests/truth` keeps its own record of what really happened, and the test fails when GRUVE says or does something that does not fit. A failure prints the whole conversation, so it can become a trace.

```sh
CONVERSATIONS=100000 cargo test --release --test random
CONVERSATION=4711 cargo test --release --test random
```

Both tests with random conversations also have two voices that fail, stall or tell something late (`tests/voice`). Every text has to be heard, shown, or not wanted any more, in the right order and from the right sentence.

The machine relies on two things that the assistant's program has to keep, and the test keeps them too:

- An order that is read in the middle of a turn is reported as done before the next turn begins.
- "Aborted" means that somebody stopped the order. It is not said about a turn that failed by itself.

It relies on one more thing that GRUVE's service has to keep: a timer that counts sound fires only when the listener has told everything that began before that moment.

`tests/restart.rs` kills GRUVE after every single entry of every trace. The random conversations, spoken ones too, also come in a kind where it dies now and then.

There are two such tests without restarts. In one, every order is confirmed or refused within a moment, as it usually is, while results are still doubled or late. No rule may be broken there, and in 2.5 million conversations none is.

In the other, confirmations also get lost or come late. Then nobody can always tell whose turn is running, and 45 of a million conversations still break a rule. Work is given for something that was stopped (23), work is refused for a valid order (11), a worker is called busy although it is not (4), an order is called missing or new although work for it has begun (3), an order is called cancelled too early (2), a question stays open although its order was stopped (1), or a question is refused for no reason (1).

`tests/spoken.rs` does the same with a microphone. The recogniser fails, is late, misses words and makes some up, the listener can notice speech seconds late, sound comes in pieces of up to 0.1 seconds, and the assistant's program sometimes does not start. In a third kind of conversation the person also presses the key several times within a moment and types in between, and the listener now and then tells the end of speech more than a minute late. In a fourth kind they are just as quick, but always understood in good time. `tests/hearing` keeps a record of what was really said and by whom, and of what GRUVE got to hear. The test fails when:

- a word that GRUVE heard gets lost, or one that began before the key ended the order, an order goes out without it, or an order goes out with words that nobody heard,
- words that are known to be from the PC reach the assistant, or words that no piece has although the PC made sound while the recording went on,
- a "yes" allows a step that it was not said for, or although any answer said something else or was still missing,
- a "yes" allows nothing although it was clear in every way,
- somebody says "stop", and GRUVE waits once it knows that,
- a command ends an order that was given after it, or "never mind" takes back another one than the last,
- an order goes on that was stopped, or one is sent again that nobody meant,
- an order waits for an answer without a time limit,
- somebody is interrupted while speaking, or talked over by GRUVE's own voice.

`tests/arrival.rs` plays a few conversations in every order in which the answers about a recording can arrive, and with the last answer just before and just after the time that commands wait for it. It also lets the recogniser change its mind twice, between three commands, other words and the voice of this PC, and compares to the millisecond when something is allowed, dropped or sent again. Random conversations hit such moments too rarely.

In half a million conversations where everything is recognised in time, and in as many where it is not, no rule is broken. Words can still be wrong: if the recogniser hears "stop" and nobody said it, GRUVE stops. If two answers have different words but the same number of them, GRUVE cannot tell that one is incomplete, and the later or whole one counts, except for a "yes". But no order goes out without a "don't" or "no" that another answer had. The test's recogniser drops a word from every twelfth answer and mistakes some "yes", "no" and single words for others, and then this leaves out a word in 23 of 1000 conversations. The recogniser, the listener and the judge are only played, so this says nothing about how well they hear.
