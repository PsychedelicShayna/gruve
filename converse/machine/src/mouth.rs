//! Speech: one text at a time, with a second voice in reserve. Nobody is talked over.

use std::collections::VecDeque;

use gruve_events::{
    CallId, Cue, Effect, Event, News, Problem, Purpose, Report, Speaking, SpeechId, State, Timer,
    UttId, WorkerId,
};

use crate::Machine;
use crate::attempts::Origin;
use crate::moments::Reading;
use crate::notices::describe;
use crate::utterance::Utterance;
use crate::workers::worker_name;

/// How many characters the voice speaks in a second, for a rough estimate.
const CHARACTERS_PER_SECOND: usize = 15;
const REPLY: &str = "Their reply, if any, arrives as your next message.";

/// Something to read aloud.
#[derive(Clone, Debug)]
struct Passage {
    text: String,
    purpose: Purpose,
    /// A local status check has no assistant turn to notify on failure.
    local: bool,
    /// What it is about, for the news of its end.
    origin: Origin,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Preparing,
    Playing,
    /// Somebody talks, to GRUVE if this has a number.
    Paused {
        by: Option<UttId>,
    },
}

/// What is read now.
#[derive(Debug)]
struct Speech {
    speech: SpeechId,
    words: Passage,
    /// The first voice has failed, so this is the one of the computer.
    is_fallback: bool,
    phase: Phase,
    asked_seq: u64,
    /// The event with which the first word was heard.
    heard_seq: Option<u64>,
    /// The event with which it was paused.
    paused_seq: Option<u64>,
    /// The sentence that is being read, counted from 1.
    sentence: u16,
    /// Not known before the voice has said its first sentence.
    of: u16,
}

#[derive(Debug, Default)]
pub(crate) struct Mouth {
    current: Option<Speech>,
    waiting: VecDeque<Passage>,
    /// What was published last about whether it can be heard.
    is_audible: bool,
    /// An order interrupted a speech at this sentence of so many. The assistant learns it with that
    /// order.
    pub(crate) stopped: Option<(u16, u16)>,
    /// The notes about other orders that were done while something was read.
    pub(crate) done_meanwhile: Vec<String>,
}

impl Machine {
    /// Whether there is something that is still to be heard.
    pub(crate) fn is_speaking(&self) -> bool {
        self.mouth.current.is_some() || !self.mouth.waiting.is_empty()
    }

    /// Whether GRUVE's own voice can be heard now, by the microphone too. The report of its first word
    /// comes late or never, so that is from when it was asked to speak.
    pub(crate) fn is_voice_audible(&self) -> bool {
        let mut current = self.mouth.current.iter();
        current.any(|it| matches!(it.phase, Phase::Preparing | Phase::Playing))
    }

    /// After every event. The journal would not know it otherwise.
    pub(crate) fn publish_voice(&mut self) {
        let audible = self.is_voice_audible();
        if std::mem::replace(&mut self.mouth.is_audible, audible) != audible {
            self.emit(Event::VoiceAudible { audible });
        }
    }

    /// If the assistant is asking something aloud, the event until which that could be heard. Nobody
    /// hears it during a pause, so something else can be asked last then.
    pub(crate) fn find_question_heard(&self) -> Option<u64> {
        let current = self.mouth.current.as_ref();
        let asking = current.filter(|it| it.words.purpose == Purpose::Question)?;
        Some(asking.paused_seq.unwrap_or(u64::MAX))
    }

    pub(crate) fn describe_speech(&self) -> Option<Speaking> {
        self.mouth.current.as_ref().map(|current| Speaking {
            speech: current.speech,
            sentence: current.sentence,
            of: current.of,
        })
    }

    // Beginning

    /// The assistant's own words, or the text that a worker left for reading aloud.
    fn find_words(&self, text: &str, worker: Option<WorkerId>) -> Result<String, String> {
        let words = match worker {
            None => text,
            Some(id) => {
                let mut workers = self.workers.iter();
                let left = workers.find(|it| it.id == id);
                let left = left.and_then(|it| it.aloud.as_deref());
                let name = worker_name(id);
                left.ok_or_else(|| {
                    format!(
                        "Worker {name} left no text for reading aloud. Ask {name} for one, or give \
                         `text`."
                    )
                })?
            }
        };
        match words.trim() {
            "" => Err("There were no words to speak.".to_owned()),
            words => Ok(words.to_owned()),
        }
    }

    pub(crate) fn speak(
        &mut self,
        call: &CallId,
        text: &str,
        worker: Option<WorkerId>,
        purpose: Purpose,
        quiet: bool,
    ) {
        if self.refuses_unacknowledged(call) {
            return;
        }
        self.row("T12");
        let text = match self.find_words(text, worker) {
            Ok(text) => text,
            Err(reason) => return self.answer(call, reason, true),
        };

        if quiet {
            self.note_work();
            return self.hold_words(call, text);
        }
        let seconds = text.chars().count().div_ceil(CHARACTERS_PER_SECOND);
        let unit = if seconds == 1 { "second" } else { "seconds" };
        let begin = self.describe_beginning();
        let afterwards = match purpose {
            Purpose::Reading => "You will be told when it has ended.",
            Purpose::Answer | Purpose::Question => REPLY,
        };
        self.note_work();
        self.say(text, purpose);
        self.answer(
            call,
            format!("{begin}, about {seconds} {unit}. End your turn. {afterwards}"),
            false,
        );
    }

    pub(crate) fn hold_words(&mut self, call: &CallId, text: String) {
        // No speech, media pause, voice timeout or automatic retry. The words
        // are still available when the person next asks to hear the result.
        self.note_answered();
        self.hold(Some(Report {
            state: State::Holding,
            note: text,
        }));
        self.answer(
            call,
            "Held for later. End your turn. Wait until they ask for the result.",
            false,
        );
    }

    fn describe_beginning(&mut self) -> &'static str {
        if self.is_person_talking() {
            self.row("M2");
            "They are talking. It is read to them when they are done"
        } else {
            "Speaking"
        }
    }

    /// Reads the note of a report, and tells the assistant no more than that.
    pub(crate) fn speak_note(&mut self, call: &CallId, note: &str, purpose: Purpose) {
        let begin = self.describe_beginning();
        self.say(note.to_owned(), purpose);
        self.answer(call, format!("{begin}. End your turn. {REPLY}"), false);
    }

    /// Reads it now, or as soon as it can be heard.
    pub(crate) fn say(&mut self, text: String, purpose: Purpose) {
        if let Some(order) = &mut self.turn.order {
            order.is_spoken = true;
        }
        self.note_answered();
        self.open_run();
        self.mouth.waiting.push_back(Passage {
            text,
            purpose,
            local: false,
            origin: self.turn.find_origin(),
        });
    }

    pub(crate) fn say_local_status(&mut self, text: &str) {
        self.open_run();
        self.mouth.waiting.push_back(Passage {
            text: text.to_owned(),
            purpose: Purpose::Answer,
            local: true,
            origin: Origin::default(),
        });
    }

    fn start_voice(&mut self, words: Passage, is_fallback: bool, from: u16) {
        let speech = self.numbers.next_speech();
        self.pause_media();
        self.act(Effect::Speak {
            speech,
            text: words.text.clone(),
            fallback: is_fallback,
            from,
        });
        self.start_timer(Timer::FirstAudio(speech), self.limits.first_audio);
        self.mouth.current = Some(Speech {
            speech,
            words,
            is_fallback,
            phase: Phase::Preparing,
            asked_seq: self.seq,
            heard_seq: None,
            paused_seq: None,
            sentence: from,
            of: 0,
        });
        self.note_sound();
    }

    /// It goes on with the sentence that nobody has heard to its end. For them it is the same speech,
    /// so it is as old as before, also if no report says that they have heard any of it.
    fn start_voice_again(&mut self, before: Speech, is_fallback: bool) {
        let is_fallback = is_fallback || before.is_fallback;
        self.start_voice(before.words, is_fallback, before.sentence);
        let Some(current) = &mut self.mouth.current else {
            return;
        };
        current.of = before.of;
        (current.asked_seq, current.heard_seq) = (before.asked_seq, before.heard_seq);
    }

    /// Whether the microphone is open, or an order that was spoken is not understood yet. GRUVE's own
    /// voice would become a part of it.
    fn is_person_talking(&self) -> bool {
        let mut open = self.utterances.open.iter();
        self.is_listening() || open.any(|it| it.spoken.is_some() && !it.is_ready)
    }

    /// Nobody may talk into an open microphone.
    pub(crate) fn pause_voice(&mut self) {
        let (by, seq) = (self.find_captured(), self.seq);
        let Some(current) = &mut self.mouth.current else {
            return;
        };
        if matches!(current.phase, Phase::Paused { .. }) {
            return;
        }
        current.phase = Phase::Paused { by };
        current.paused_seq = Some(seq);
        let speech = current.speech;

        self.row("M6");
        self.clear_voice_timers(speech);
        self.act(Effect::PauseSpeech { speech });
        self.note_silence();
    }

    /// Whoever interrupts a speech with an order has heard enough of it. One that was not heard yet is
    /// read later, because nobody can have interrupted it.
    pub(crate) fn end_interrupted_speech(&mut self) {
        let Some(current) = &self.mouth.current else {
            return;
        };
        let (Phase::Paused { by: Some(by) }, Some(_)) = (current.phase, current.heard_seq) else {
            return;
        };
        let interrupts = |it: &Utterance| it.spoken.is_some() && it.utt >= by;
        let mut open = self.utterances.open.iter();
        let mut kept = self.utterances.kept.iter();
        if open.any(|it| interrupts(it) && it.is_ready) || kept.any(|it| interrupts(&it.utterance))
        {
            self.row("M8");
            self.end_this_text();
        }
    }

    /// Without a microphone, the key can still silence the voice. Returns the text if nobody knows
    /// whether they have heard any of it, because the reports of the voice can be late or lost.
    pub(crate) fn end_speech_by_key(&mut self) -> Option<String> {
        let current = self.mouth.current.as_ref()?;
        let is_heard = current.heard_seq.is_some();
        let text = current.words.text.clone();
        self.row("M8");
        self.end_this_text();
        (!is_heard).then_some(text)
    }

    /// Nobody wants to hear more of it. Other texts still wait, because nobody has heard them.
    fn end_this_text(&mut self) {
        self.note_where_it_stopped();
        self.stop_voice();
    }

    /// The assistant learns it with the next order.
    fn note_where_it_stopped(&mut self) {
        let current = self.mouth.current.as_ref();
        let place = current.map(|it| (it.sentence, it.of));
        self.mouth.stopped = place.filter(|(_, of)| *of > 0);
    }

    /// What is read now, also if nothing of it was heard yet.
    pub(crate) fn find_reading(&self) -> Option<Reading> {
        let current = self.mouth.current.as_ref()?;
        Some(Reading {
            asked_seq: current.asked_seq,
            heard_seq: current.heard_seq,
            paused_seq: current.paused_seq,
        })
    }

    /// Somebody takes this speech back. Returns whether it was still being read.
    pub(crate) fn stop_speech_heard_at(&mut self, heard_seq: u64) -> bool {
        let reading = self.find_reading();
        if reading.and_then(|it| it.heard_seq) != Some(heard_seq) {
            return false;
        }
        self.end_this_text();
        self.play(Cue::Say(State::Cancelled));
        true
    }

    /// After every event: whoever talks is not talked over, and what waits is read once it can
    /// be heard.
    pub(crate) fn let_voice_follow(&mut self) {
        if self.is_person_talking() {
            return self.pause_voice();
        }
        let Some(current) = &self.mouth.current else {
            if let Some(words) = self.mouth.waiting.pop_front() {
                self.row("M1");
                self.start_voice(words, false, 1);
            }
            return;
        };
        if matches!(current.phase, Phase::Paused { .. })
            && let Some(paused) = self.mouth.current.take()
        {
            self.row("M7");
            self.start_voice_again(paused, false);
        }
    }

    // While it is read

    fn find_speech(&mut self, speech: SpeechId) -> Option<&mut Speech> {
        let current = self.mouth.current.as_mut();
        current.filter(|it| it.speech == speech)
    }

    fn clear_voice_timers(&mut self, speech: SpeechId) {
        self.clear_timer(Timer::FirstAudio(speech));
        self.clear_timer(Timer::VoiceStall(speech));
    }

    pub(crate) fn voice_began(&mut self, speech: SpeechId) {
        let seq = self.seq;
        let current = self.find_speech(speech);
        let Some(current) = current.filter(|it| it.phase == Phase::Preparing) else {
            return;
        };
        current.phase = Phase::Playing;
        current.heard_seq.get_or_insert(seq);

        self.row("M3");
        self.clear_timer(Timer::FirstAudio(speech));
        self.start_timer(Timer::VoiceStall(speech), self.limits.voice_stall);
    }

    /// These reports can be late or missing, also the one of the first word.
    pub(crate) fn voice_goes_on(&mut self, speech: SpeechId, sentence: u16, of: u16) {
        self.voice_began(speech);
        let seq = self.seq;
        let Some(current) = self.find_speech(speech) else {
            return;
        };
        if sentence < current.sentence {
            // It says nothing about how the voice does now.
            return;
        }
        if current.sentence < sentence {
            // They have heard the ones before. During a pause, that was before the pause.
            let latest = current.paused_seq.unwrap_or(seq);
            current.heard_seq.get_or_insert(latest);
        }
        (current.sentence, current.of) = (sentence, of);
        if current.phase == Phase::Playing {
            self.note_activity();
            self.start_timer(Timer::VoiceStall(speech), self.limits.voice_stall);
        }
    }

    // The end

    fn take_speech(&mut self, speech: SpeechId) -> Option<Speech> {
        self.find_speech(speech)?;
        self.clear_voice_timers(speech);
        if self.is_voice_audible() {
            self.note_silence();
        }
        if let Some(heard) = self.find_question_heard() {
            self.held_seq = self.held_seq.max(heard.min(self.seq));
        }
        self.mouth.current.take()
    }

    /// It can have ended just when somebody began to speak.
    pub(crate) fn voice_ended(&mut self, speech: SpeechId) {
        let Some(ended) = self.take_speech(speech) else {
            return;
        };

        self.row("M5");
        self.run.played_ms = self.now_ms;
        match ended.words.purpose {
            Purpose::Reading => self.tell(News::SpeechFinished, &ended.words.origin),
            Purpose::Question => self.hold(Some(Report {
                state: State::NeedsInput,
                note: ended.words.text,
            })),
            Purpose::Answer => {}
        }
    }

    /// The voice of the computer goes on where the first one stopped. If that fails too, the words
    /// are shown instead.
    pub(crate) fn voice_failed(&mut self, speech: SpeechId, problem: Problem) {
        // While somebody speaks, nobody needs it. It begins again afterwards.
        let current = self.find_speech(speech);
        if current.is_none_or(|it| matches!(it.phase, Phase::Paused { .. })) {
            return;
        }
        let Some(failed) = self.take_speech(speech) else {
            return;
        };

        self.row("M4");
        self.act(Effect::StopSpeech { speech });
        if !failed.is_fallback {
            return self.start_voice_again(failed, true);
        }

        // They are asked on the screen instead.
        let mut waiting = self.mouth.waiting.iter();
        if waiting.any(|it| it.purpose == Purpose::Question) {
            self.held_seq = self.seq;
        }
        let mut inform_agent = !failed.words.local;
        let mut origin = failed.words.origin;
        let mut unheard = vec![failed.words.text];
        for words in std::mem::take(&mut self.mouth.waiting) {
            inform_agent |= !words.local;
            origin.join(&words.origin);
            unheard.push(words.text);
        }
        // Whether it gave up or took too long, for the person it is the voice.
        let problem = match problem {
            Problem::Timeout => Problem::Voice,
            other => other,
        };
        let text = format!(
            "{} These were the words: {}",
            describe(Problem::Voice),
            unheard.join("\n")
        );
        self.complain(Cue::ErrorAction, problem, text, None);
        if inform_agent {
            self.tell(News::SpeechFailed, &origin);
        }
    }

    /// The whole matter is over, and the assistant need not know where the speech was.
    pub(crate) fn forget_speech(&mut self) {
        if self.is_speaking() {
            self.row("M9");
        }
        self.mouth.waiting.clear();
        self.mouth.done_meanwhile.clear();
        self.stop_voice();
        self.mouth.stopped = None;
    }

    fn stop_voice(&mut self) {
        let speech = self.mouth.current.as_ref().map(|current| current.speech);
        if let Some(speech) = speech {
            self.take_speech(speech);
            self.act(Effect::StopSpeech { speech });
        }
    }
}
