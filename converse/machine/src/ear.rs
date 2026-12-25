//! Whether GRUVE listens, and to which utterance new speech belongs.
//!
//! So far only the talk key starts one. Nothing else that is said is transcribed or kept.

use gruve_events::{Began, Cue, EarState, Event, Problem, SegId, Stage, State, Timer, UttId};

use crate::Machine;
use crate::asks::NewestAsk;
use crate::capture::SAMPLES_PER_MS;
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
    /// Something other than GRUVE makes sound on this PC.
    pub(crate) is_pc_playing: bool,
    /// Up to this sample, the microphone can hear a sound of this PC that is over.
    sound_until: u64,
    /// Speech that is going on and belongs to no utterance.
    overheard: Option<NewSpeech>,
    /// The latest events, each with the sample at which it came.
    passed: Vec<Passed>,
}

#[derive(Debug)]
struct Passed {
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
    /// The event with which it was noticed.
    pub(crate) noticed_seq: u64,
    /// Its first sample.
    pub(crate) from: u64,
    /// The question that was the newest one when it began.
    pub(crate) asked: Option<NewestAsk>,
    /// This PC made sound meanwhile.
    pub(crate) is_over_sound: bool,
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
        self.turn_ear(Mode::Off);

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

    pub(crate) fn dictation_changed(&mut self, active: bool) {
        self.ear.is_dictating = active;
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
        self.note_sound_over_speech();
    }

    /// Speech is noticed a little later than it begins, so what came in between has to be known then.
    pub(crate) fn note_when_it_came(&mut self) {
        let (seq, sample) = (self.seq, self.sample);
        let kept = self.limits.speech_noticed.as_millis() as u64 * SAMPLES_PER_MS;
        let passed = &mut self.ear.passed;
        passed.retain(|it| (sample.saturating_sub(kept)..=sample).contains(&it.sample));
        passed.push(Passed { sample, seq });
    }

    pub(crate) fn find_event_before(&self, sample: u64) -> u64 {
        let passed = &self.ear.passed;
        let before = passed.iter().rfind(|it| it.sample <= sample);
        let before = before.map(|it| it.seq);
        // Everything older came before it too.
        before.unwrap_or_else(|| passed.first().map_or(self.seq, |it| it.seq) - 1)
    }

    /// This PC does not make a sound any more.
    pub(crate) fn note_silence(&mut self) {
        self.ear.sound_until = self.sample + self.count_lingering_samples();
    }

    /// For how long the microphone still hears a sound that is over.
    pub(crate) fn count_lingering_samples(&self) -> u64 {
        self.limits.sound_lingers.as_millis() as u64 * SAMPLES_PER_MS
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
            _ => self.begin_by_key(),
        }
    }

    /// Whoever presses the key a moment after the first word still means the whole sentence.
    fn begin_by_key(&mut self) {
        let overheard = self.ear.overheard.take();
        let utt = self.numbers.next_utterance();

        self.turn_ear(Mode::Capturing(utt));
        self.pause_voice();
        self.play(Cue::Listening);
        self.pause_media();
        self.begin_speech(utt, Began::Key, overheard);
    }

    pub(crate) fn speech_started(&mut self, seg: SegId, sample: u64) {
        let asked = self.find_newest_ask();
        let asked = asked.filter(|it| it.sample <= sample);
        let speech = NewSpeech {
            seg,
            seq: self.find_event_before(sample),
            noticed_seq: self.seq,
            from: sample,
            asked,
            is_over_sound: self.ear.is_pc_playing
                || self.is_voice_audible()
                || sample < self.ear.sound_until,
        };
        match self.ear.mode {
            Mode::Capturing(utt) => self.speech_goes_on(utt, speech),
            Mode::Tail(utt) if self.can_reopen(utt) => {
                self.row("E9");
                self.turn_ear(Mode::Capturing(utt));
                self.reopen(utt);
                self.speech_goes_on(utt, speech);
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
