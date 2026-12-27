//! Whether GRUVE listens, and to which utterance new speech belongs.
//!
//! The talk key and a confirmed call both begin a listening turn.

use std::ops::Range;

use gruve_events::{Began, Cue, EarState, Event, Problem, SegId, Stage, State, Timer, UttId};

use crate::Machine;
use crate::asks::NewestAsk;
use crate::capture::{MissingEnd, SAMPLES_PER_MS};
use crate::notices::{TRY_AGAIN, describe};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    /// There is no microphone.
    #[default]
    Off,
    Asleep,
    Capturing(UttId),
    /// The utterance has just ended. Until it is sent, more words still belong to it.
    Tail(UttId),
}

#[derive(Debug, Default)]
pub(crate) struct Ear {
    mode: Mode,
    /// The dictation service listens. What is said now is meant for it.
    is_dictating: bool,
    /// The dictation listened last between these samples. Whatever began there continues no order.
    dictated: Range<u64>,
    /// Something other than GRUVE makes sound on this PC.
    pub(crate) is_pc_playing: bool,
    /// Up to this sample, the microphone can hear a sound of this PC that is over.
    sound_until: u64,
    /// Speech that is going on and belongs to no utterance.
    overheard: Option<NewSpeech>,
    /// The latest events, each with the time at which it came.
    passed: Vec<Passed>,
    /// Everything that began before this sample has been told.
    heard_until: u64,
    /// The utterances that the key has just ended, the oldest first. Their last words can still be
    /// unnoticed.
    ended: Vec<Ended>,
}

#[derive(Debug)]
struct Ended {
    utt: UttId,
    /// The event with which the key was pressed.
    seq: u64,
    /// The last sample at which that can have been.
    until: u64,
    /// The sample at which the key began the next one. Whatever begins later is a part of that.
    next_from: Option<u64>,
    /// Nobody waits for its last words any more. They still belong to no other utterance.
    is_given_up: bool,
}

impl Ended {
    /// Whatever begins at this sample or later is no part of it.
    fn find_end(&self) -> u64 {
        self.next_from.unwrap_or(self.until).min(self.until)
    }
}

#[derive(Debug)]
struct Passed {
    ms: u64,
    sample: u64,
    seq: u64,
}

/// Speech that has just begun, and how things stood then.
#[derive(Debug)]
pub(crate) struct NewSpeech {
    pub(crate) seg: SegId,
    /// The last event before it began. Whatever came after that is later than these words, also if
    /// they were only noticed behind it.
    pub(crate) seq: u64,
    /// The event with which GRUVE learned of it.
    pub(crate) told_seq: u64,
    /// The last event that they can be about. The person had no time yet to notice a later one.
    pub(crate) noticed_seq: u64,
    /// Its first sample.
    pub(crate) from: u64,
    /// The question that was the newest one when it began.
    pub(crate) asked: Option<NewestAsk>,
    /// This PC made sound meanwhile.
    pub(crate) is_over_sound: bool,
    /// Perhaps they are a part of an earlier utterance than the one that gets them.
    pub(crate) is_place_unclear: bool,
    /// Perhaps they are already meant for the dictation.
    pub(crate) may_be_dictated: bool,
}

impl Machine {
    pub(crate) fn ear_state(&self) -> EarState {
        match self.ear.mode {
            Mode::Off => EarState::Off,
            Mode::Asleep => EarState::Asleep,
            Mode::Capturing(_) => EarState::Capturing,
            Mode::Tail(_) => EarState::Tail,
        }
    }

    fn turn_ear(&mut self, mode: Mode) {
        self.clear_timer(Timer::Tail);
        let before = self.ear_state();
        self.ear.mode = mode;
        let state = self.ear_state();
        if state != before {
            self.emit(Event::Ear {
                state,
                until_ms: None,
            });
        }
    }

    /// The utterance that is being spoken.
    pub(crate) fn find_captured(&self) -> Option<UttId> {
        match self.ear.mode {
            Mode::Capturing(utt) => Some(utt),
            _ => None,
        }
    }

    /// Whether what is said now belongs to an order or a dictation.
    pub(crate) fn is_listening(&self) -> bool {
        match self.ear.mode {
            Mode::Capturing(_) => true,
            Mode::Tail(utt) => self.ear.is_dictating || self.can_reopen(utt),
            Mode::Off | Mode::Asleep => self.ear.is_dictating,
        }
    }

    pub(crate) fn microphone_is_up(&mut self) {
        if self.ear.mode == Mode::Off {
            self.row("E1");
            // Whatever begins from now on is no part of a recording that the old microphone made.
            for ended in &mut self.ear.ended {
                ended.until = ended.until.min(self.sample);
            }
            self.turn_ear(Mode::Asleep);
            self.play(Cue::Closed);
        }
    }

    pub(crate) fn microphone_is_down(&mut self, problem: Problem) {
        if self.ear.mode == Mode::Off {
            return;
        }

        self.row("E2");
        self.ear.overheard = None;
        let captured = self.find_captured();
        self.turn_ear(Mode::Off);
        self.give_up_last_words();
        // The last words of this one can be unnoticed too. It rests now, and that gives them up.
        if let Some(utt) = captured {
            self.wait_for_last_words(utt);
        }

        let what_happened = describe(problem);
        let (text, hint) = match self.lose_unfinished_speech() {
            true => (
                format!("{what_happened} What was said so far is kept."),
                Some(TRY_AGAIN),
            ),
            false => (what_happened.to_owned(), None),
        };
        self.complain(Cue::ErrorEngine, problem, text, hint);
    }

    /// Whoever begins to dictate does not speak to GRUVE any more. So that ends an utterance like the
    /// key does, and what is dictated does not open it again.
    pub(crate) fn dictation_changed(&mut self, active: bool) {
        if active == self.ear.is_dictating {
            return;
        }
        self.ear.is_dictating = active;
        if !active {
            self.ear.dictated.end = self.sample;
            return;
        }

        self.row("E23");
        self.ear.dictated = self.count_latest_sample()..u64::MAX;
        if let Some(utt) = self.find_captured() {
            self.end_by_key(utt);
        }
    }

    pub(crate) fn pc_audio_changed(&mut self, is_playing: bool) {
        if self.ear.is_pc_playing && !is_playing {
            self.note_silence();
        }
        self.ear.is_pc_playing = is_playing;
        if is_playing {
            self.note_sound();
        }
    }

    /// This PC can be heard now, be it GRUVE's voice or something else.
    pub(crate) fn note_sound(&mut self) {
        if let Some(overheard) = &mut self.ear.overheard {
            overheard.is_over_sound = true;
        }
        let still_recorded = self.list_still_recorded();
        self.note_sound_over_speech(&still_recorded);
    }

    /// Speech is noticed a little later than it begins, so what came in between has to be known then.
    pub(crate) fn note_when_it_came(&mut self) {
        let kept_ms = self.limits.speech_noticed.as_millis() as u64;
        let (ms, sample, seq) = (self.now_ms, self.sample, self.seq);
        // While the microphone is off, only the time goes on.
        let is_old = |it: &Passed| ms.saturating_sub(it.ms) > kept_ms || it.ms > ms;
        let passed = &mut self.ear.passed;
        // The last one of them tells what came before the first one that is not old. Whatever came at
        // the same moment stays too: in the journal, what the machine published then stands behind it.
        let old = passed.iter().take_while(|it| is_old(it));
        let last_ms = old.last().map(|it| it.ms);
        let gone = passed
            .iter()
            .take_while(|it| last_ms.is_some_and(|ms| it.ms < ms));
        let gone = gone.count();
        passed.drain(..gone);
        passed.push(Passed { ms, sample, seq });
    }

    /// The last event before this sample. Without one, it is so long ago that nobody knows it any more.
    fn find_event_before(&self, sample: u64) -> Option<u64> {
        let mut passed = self.ear.passed.iter();
        passed.rfind(|it| it.sample <= sample).map(|it| it.seq)
    }

    fn count_reaction_samples(&self) -> u64 {
        self.limits.reaction.as_millis() as u64 * SAMPLES_PER_MS
    }

    /// The last event before speech that began at this sample, and the last one that it can be about.
    pub(crate) fn find_place_of(&self, sample: u64) -> (u64, u64) {
        let oldest = self.ear.passed.first().map_or(self.seq, |it| it.seq);
        let before = self.find_event_before(sample);
        // Before the first sample there is nothing that it could be about.
        let noticed = sample.checked_sub(self.count_reaction_samples());
        let noticed = noticed.and_then(|it| self.find_event_before(it));
        (
            before.unwrap_or(oldest.saturating_sub(1)),
            noticed.unwrap_or_default(),
        )
    }

    /// Everything that began before this sample has been told.
    pub(crate) fn note_heard_until(&mut self, sample: u64) {
        self.ear.heard_until = self.ear.heard_until.max(sample);
    }

    /// What was said until then is known. After that, somebody may have begun to speak.
    pub(crate) fn heard_until(&self) -> u64 {
        self.ear.heard_until.min(self.sample)
    }

    /// Words that nobody has noticed yet still belong to the utterance.
    pub(crate) fn wait_for_last_words(&mut self, utt: UttId) {
        let lag = self.limits.sample_lag;
        let mut until = self.count_latest_sample();
        if self.ear.is_dictating {
            until = until.min(self.ear.dictated.start);
        }
        let timers = &self.timers;
        let ended = &mut self.ear.ended;
        ended.retain(|it| it.is_given_up || timers.is_running(Timer::Heard(it.utt)));
        ended.push(Ended {
            utt,
            seq: self.seq,
            until,
            next_from: None,
            is_given_up: false,
        });
        self.start_timer(Timer::Heard(utt), lag);
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.ended_latest = until;
        }
    }

    /// Everything that began before the end of this utterance has been told.
    pub(crate) fn last_words_are_known(&mut self, utt: UttId) {
        let ended = &mut self.ear.ended;
        if let Some(place) = ended.iter().position(|it| it.utt == utt) {
            ended.drain(..=place);
        }
        self.consider_settled(utt);
    }

    /// Returns what is missing if the last words of this utterance can still be unnoticed. Up to the
    /// one sample, everything is known. Whoever was asked for the whole recording since this event
    /// has the rest.
    pub(crate) fn stop_waiting_for_last_words(
        &mut self,
        utt: UttId,
        known_until: u64,
        since_seq: u64,
    ) -> Option<MissingEnd> {
        if !self.timers.is_running(Timer::Heard(utt)) {
            return None;
        }
        let ended = self.ear.ended.iter_mut().find(|it| it.utt == utt)?;
        ended.is_given_up = true;
        let last_seq = ended.seq;
        Some(MissingEnd {
            since_seq,
            last_seq,
            is_over_sound: self.is_over_sound() || known_until < self.ear.sound_until,
        })
    }

    /// Whoever is still speaking may mean the next one.
    pub(crate) fn forget_end_of(&mut self, utt: UttId) {
        self.ear.ended.retain(|it| it.utt != utt);
    }

    /// It was dropped by hand long after it ended, so its last words can be meant for the next one. But
    /// without a microphone nobody can go on speaking to that.
    pub(crate) fn forget_end_of_dropped(&mut self, utt: UttId) {
        if self.ear.mode != Mode::Off {
            self.forget_end_of(utt);
        }
    }

    /// If somebody can have spoken in this recording without being told of, the sample where it ends.
    /// Whoever is asked for all of it now hears everything up to there. Zero if everything was told,
    /// or if no piece can be added any more.
    pub(crate) fn find_untold_end(&self, utt: UttId) -> u64 {
        let mut ended = self.ear.ended.iter();
        let ended = ended.find(|it| it.utt == utt);
        ended.map_or(0, Ended::find_end)
    }

    /// The recordings that the key has ended a moment ago, while what is heard now can still be in them.
    fn list_still_recorded(&self) -> Vec<UttId> {
        if self.ear.mode == Mode::Off {
            return Vec::new();
        }
        let ended = self.ear.ended.iter();
        let ended = ended.filter(|it| self.sample < it.find_end());
        ended.map(|it| it.utt).collect()
    }

    /// The utterance that had just been ended when these words had already begun.
    fn find_just_ended(&self, sample: u64) -> Option<&Ended> {
        let is_waiting = |utt: UttId| self.timers.is_running(Timer::Heard(utt));
        let mut ended = self.ear.ended.iter();
        ended.find(|it| sample < it.find_end() && (it.is_given_up || is_waiting(it.utt)))
    }

    /// This piece is a part of a later utterance than these ones. But the key can have been pressed
    /// a moment later than its sample says, and then they began before the end of these ones.
    /// Returns whether there are any.
    fn doubt_ends_before(&mut self, seg: SegId, sample: u64, later: Option<UttId>) -> bool {
        let ended = self.ear.ended.iter();
        let ended = ended.take_while(|it| Some(it.utt) != later);
        let ended = ended.filter(|it| sample < it.until);
        let utterances: Vec<_> = ended.map(|it| it.utt).collect();
        for utt in &utterances {
            if let Some(spoken) = self.utterances.find_unsent_speech(*utt) {
                spoken.maybe_its_end.push(seg);
            }
        }
        !utterances.is_empty()
    }

    /// Whether this is so close before the dictation that it can already be a part of that.
    fn may_be_dictated(&self, sample: u64) -> bool {
        let lag = self.limits.sample_lag.as_millis() as u64 * SAMPLES_PER_MS;
        let start = self.ear.dictated.start;
        (start.saturating_sub(lag)..start).contains(&sample)
    }

    /// Where the microphone can be by now. The newest sample is on its way for so long.
    pub(crate) fn count_latest_sample(&self) -> u64 {
        self.sample + self.limits.sample_lag.as_millis() as u64 * SAMPLES_PER_MS
    }

    /// They began before the key ended this utterance, but nobody waited any longer to be told.
    fn late_words_began(&mut self, utt: UttId, speech: NewSpeech) {
        if self.can_reopen(utt) {
            self.settle_again(utt);
            return self.last_words_began(utt, speech);
        }
        // If somebody has recognised the whole recording since then, it has them.
        let is_kept = self.utterances.is_kept(utt);
        let spoken = self.utterances.find_unsent_speech(utt);
        if is_kept && spoken.is_some_and(|it| it.is_end_unheard()) {
            self.kept_words_began(utt, speech);
        }
    }

    /// Whether the microphone can hear this PC now.
    pub(crate) fn is_over_sound(&self) -> bool {
        self.ear.is_pc_playing || self.is_voice_audible() || self.sample < self.ear.sound_until
    }

    /// This PC does not make a sound any more.
    pub(crate) fn note_silence(&mut self) {
        self.ear.sound_until = self.sample + self.count_lingering_samples();
    }

    /// For how long the microphone still hears a sound that is over.
    pub(crate) fn count_lingering_samples(&self) -> u64 {
        let lingers = self.limits.sound_lingers + self.limits.sample_lag;
        lingers.as_millis() as u64 * SAMPLES_PER_MS
    }

    /// The talk key begins an utterance, and pressed again it ends it.
    pub(crate) fn talk_key_pressed(&mut self) {
        self.row("E25");
        match self.ear.mode {
            Mode::Capturing(utt) => self.end_by_key(utt),
            Mode::Off => {
                let mut text = "Nothing can be heard, because the microphone is off.".to_owned();
                if let Some(unheard) = self.end_speech_by_key() {
                    text += &format!(" The voice was stopped. These were its words: {unheard}");
                }
                self.complain(Cue::ErrorEngine, Problem::NoMicrophone, text, None);
            }
            _ if self.ear.is_dictating => {
                self.play(Cue::Say(State::No));
                self.notify("Dictation is listening. End it first.");
            }
            _ => self.begin_listening(Began::Key),
        }
    }

    pub(crate) fn wake(&mut self, phrase: gruve_events::Phrase, onset: u64) {
        if self.ear.mode == Mode::Asleep
            && !self.ear.is_dictating
            && !self.is_voice_audible()
            && onset >= self.ear.sound_until
        {
            self.begin_listening(Began::Wake(phrase));
        }
    }

    fn begin_listening(&mut self, began: Began) {
        let overheard = self.ear.overheard.take();
        let utt = self.numbers.next_utterance();
        for ended in &mut self.ear.ended {
            ended.next_from.get_or_insert(self.sample);
        }

        self.turn_ear(Mode::Capturing(utt));
        self.pause_voice();
        self.play(Cue::Listening);
        self.pause_media();
        self.begin_speech(utt, began, overheard);
    }

    pub(crate) fn speech_started(&mut self, seg: SegId, sample: u64) {
        let asked = self.find_newest_ask();
        let asked = asked.filter(|it| it.sample + self.count_reaction_samples() <= sample);
        let (seq, noticed_seq) = self.find_place_of(sample);
        let mut speech = NewSpeech {
            seg,
            seq,
            told_seq: self.seq,
            noticed_seq,
            from: sample,
            asked,
            is_over_sound: self.ear.is_pc_playing
                || self.is_voice_audible()
                || sample < self.ear.sound_until,
            is_place_unclear: false,
            may_be_dictated: self.may_be_dictated(sample),
        };
        let ended = self.find_just_ended(sample);
        let ended = ended.map(|it| (it.utt, it.is_given_up, it.seq));
        let later = ended.map(|(utt, ..)| utt);
        speech.is_place_unclear = self.doubt_ends_before(seg, sample, later);
        if let Some((utt, is_given_up, ended_seq)) = ended {
            // Then they probably began before the key was pressed, and are not about what came later.
            speech.noticed_seq = speech.noticed_seq.min(ended_seq);
            return match is_given_up {
                true => self.late_words_began(utt, speech),
                false => self.last_words_began(utt, speech),
            };
        }
        match self.ear.mode {
            Mode::Capturing(utt) => self.speech_goes_on(utt, speech),
            Mode::Tail(utt) if self.can_reopen(utt) && !self.ear.dictated.contains(&sample) => {
                self.row("E9");
                self.turn_ear(Mode::Capturing(utt));
                self.reopen(utt);
                self.speech_goes_on(utt, speech);
                // It began before the dictation, and what follows it does not belong to it.
                if self.ear.is_dictating {
                    self.end_by_key(utt);
                }
            }
            _ => self.ear.overheard = Some(speech),
        }
    }

    pub(crate) fn speech_ended(&mut self, seg: SegId, to: u64) {
        if self.ear.overheard.as_ref().is_some_and(|it| it.seg == seg) {
            self.ear.overheard = None;
        } else {
            self.segment_ended(seg, to);
        }
    }

    /// The utterance has ended.
    pub(crate) fn listen_for_more(&mut self, utt: UttId) {
        self.row("E11");
        self.turn_ear(Mode::Tail(utt));
        self.start_timer(Timer::Tail, self.limits.tail);
    }

    /// Nothing was said after all.
    pub(crate) fn stop_listening_to_nothing(&mut self, utt: UttId) {
        if matches!(self.ear.mode, Mode::Capturing(it) | Mode::Tail(it) if it == utt) {
            self.row("E14");
            self.turn_ear(Mode::Asleep);
            self.play(Cue::Closed);
        }
    }

    /// Stops listening once nothing more can belong to the utterance.
    pub(crate) fn fall_asleep_when_done(&mut self) {
        match self.ear.mode {
            // It was dropped while it was being spoken.
            Mode::Capturing(utt) if self.utterances.find_open(utt).is_none() => {
                self.turn_ear(Mode::Asleep);
            }
            Mode::Tail(utt) if !self.timers.is_running(Timer::Tail) => {
                let is_over = self
                    .utterances
                    .find_open(utt)
                    .is_none_or(|open| open.stage == Stage::Sent);
                if is_over {
                    self.row("E15");
                    self.turn_ear(Mode::Asleep);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
impl Machine {
    /// Of which utterances the last words can still come: which event ended them, until when that can
    /// be, where the next one began, and whether nobody waits.
    pub(crate) fn list_ended(&self) -> Vec<(UttId, u64, u64, Option<u64>, bool)> {
        let ended = self.ear.ended.iter();
        let ended = ended.map(|it| (it.utt, it.seq, it.until, it.next_from, it.is_given_up));
        ended.collect()
    }
}
