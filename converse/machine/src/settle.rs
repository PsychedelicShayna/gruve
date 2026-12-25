//! An utterance after its end: its final text, cleaning it up, and what happens when words are
//! missing.
//!
//! A gap is never papered over. The whole recording is recognised once more in one pass, and if
//! nothing knows the missing words, the order is kept instead of sent.

use std::time::Duration;

use gruve_events::{
    Command, Cue, Effect, Ending, Event, KeptWhy, Problem, Rest, Stage, Timer, UttId,
};

use crate::Machine;
use crate::capture::{Asked, Spoken, Whole};
use crate::notices::{TRY_AGAIN, describe};
use crate::phrases::{Meaning, list_words, needs_every_answer, understand, wants_words};
use crate::utterance::Utterance;

/// The person believes that an order went out, so its sound has to be noticed.
const LOUDER_DB: i8 = 6;

impl Machine {
    pub(crate) fn end_speech(&mut self, utt: UttId, ending: Ending) {
        self.emit(Event::UttEnded { utt, ending });
        self.settle(utt);
    }

    /// Nothing more is recorded. What is missing now is text.
    pub(crate) fn settle(&mut self, utt: UttId) {
        self.clear_capture_timers();
        self.enter_stage(utt, Stage::Settling);
        self.listen_for_more(utt);

        // The key can be pressed before the last word is over. The time runs anew from its end. If
        // nobody ever tells that end, this order must not hold up all later ones.
        let limit = match self.find_spoken(utt).is_some_and(|it| it.is_talking()) {
            true => self.limits.last_word,
            false => self.limits.settle,
        };
        self.start_timer(Timer::Settle(utt), limit);
        self.consider_settled(utt);
    }

    /// Goes on as soon as every word is known.
    pub(crate) fn consider_settled(&mut self, utt: UttId) {
        self.note_meaning(utt);
        let is_settling = self
            .utterances
            .find_open(utt)
            .is_some_and(|open| open.stage == Stage::Settling);
        let Some(spoken) = self.find_spoken(utt).filter(|_| is_settling) else {
            return;
        };
        if spoken.is_text_awaited() {
            return;
        }
        if spoken.is_stop_in_any_answer() {
            // It cannot wait for a better text.
            self.row("U7");
            return self.obey_spoken(utt, Command::Stop);
        }
        if self.timers.is_running(Timer::Heard(utt)) {
            return;
        }
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        if spoken.is_whole_awaited() && !spoken.is_piece_incomplete() {
            return self.wait_for_whole(utt);
        }
        if !spoken.has_words() && !spoken.is_piece_incomplete() {
            if spoken.is_wanted_but_unheard() {
                return self.recognition_failed(utt);
            }
            self.row("U17");
            return self.rest_empty(utt);
        }

        if let Some(text) = spoken.find_usable_whole() {
            let text = text.to_owned();
            return self.finish_text(utt, &text);
        }
        let is_whole_asked = matches!(spoken.whole, Whole::Asked(_));
        match spoken.is_text_missing() || spoken.is_piece_incomplete() {
            // A gap can wait for the whole text as long as anything can.
            true if is_whole_asked => {}
            true => self.recognition_failed(utt),
            false if is_whole_asked => self.wait_for_whole(utt),
            // The pieces are complete, but another answer can have a "don't" that they lack.
            false => match spoken.choose_text() {
                Some(text) => self.finish_text(utt, &text),
                None => self.recognition_failed(utt),
            },
        }
    }

    /// Nobody will tell of the last words any more, so only the recording has them. An answer about all
    /// of it counts if it was asked for at this event or later. Returns whether anybody waited for them.
    fn give_up_last_words_of(&mut self, utt: UttId) -> bool {
        let known_until = self.find_spoken(utt).map(|it| it.known_until());
        let missing_end =
            known_until.and_then(|it| self.stop_waiting_for_last_words(utt, it, self.seq));
        self.clear_timer(Timer::Heard(utt));
        if let Some(spoken) = self.find_spoken(utt)
            && missing_end.is_some()
        {
            spoken.missing_end = missing_end;
            spoken.whole = Whole::Missing;
        }
        missing_end.is_some()
    }

    /// The same for all of them.
    pub(crate) fn give_up_last_words(&mut self) {
        let open: Vec<_> = self.utterances.open.iter().map(|it| it.utt).collect();
        for utt in open {
            if self.give_up_last_words_of(utt) {
                self.consider_settled(utt);
            }
        }
    }

    /// A command has a time of its own. When that is over, nothing else is waited for.
    pub(crate) fn wait_for_whole(&mut self, utt: UttId) {
        let spoken = self.find_spoken(utt);
        if spoken.is_some_and(|it| it.is_waiting_command()) {
            if !self.wait_for_answers(utt) {
                self.whole_took_too_long(utt);
            }
        } else if !self.timers.is_running(Timer::Whole(utt)) {
            self.row("U15");
            self.start_timer(Timer::Whole(utt), self.limits.whole);
        }
    }

    /// A request to the recogniser at this moment.
    pub(crate) fn ask_now(&self) -> Asked {
        Asked {
            seq: self.seq,
            ms: self.now_ms,
            sample: self.sample,
        }
    }

    /// The command allows, takes back or sends something, so nothing that is still to come in time
    /// may say otherwise. Returns whether anything is.
    pub(crate) fn wait_for_answers(&mut self, utt: UttId) -> bool {
        let (now_ms, time) = (self.now_ms, self.limits.whole);
        let Some(spoken) = self.find_spoken(utt) else {
            return false;
        };
        let Some(until_ms) = spoken.find_last_moment(now_ms, time) else {
            return false;
        };
        // The answer that it waited for longest can have come, and the others have less time.
        let is_same = spoken.waits_until_ms.replace(until_ms) == Some(until_ms);
        let is_running = self.timers.is_running(Timer::Whole(utt));
        if !is_running {
            self.row("U15");
        }
        if !is_running || !is_same {
            self.start_timer(Timer::Whole(utt), Duration::from_millis(until_ms - now_ms));
        }
        true
    }

    /// An answer about a shorter utterance is not this one's text.
    fn find_awaited_whole(&mut self, utt: UttId) -> Option<&mut Spoken> {
        let cause = self.cause?;
        self.find_spoken(utt)
            .filter(|spoken| spoken.whole == Whole::Asked(cause))
    }

    /// Any answer is evidence, also one about a shorter recording.
    fn note_pass(&mut self, utt: UttId, text: Option<&str>) {
        let until = self.sample;
        if let Some(cause) = self.cause {
            let spoken = self.utterances.find_unsent_speech(utt);
            spoken
                .into_iter()
                .for_each(|it| it.note_pass(cause, text, until));
        }
    }

    /// An answer that is not the text itself can still speak against a "yes" that waits for it, or
    /// against a text that seemed to be final.
    pub(crate) fn weigh_earlier_answer(&mut self, utt: UttId) {
        if self.find_spoken(utt).is_some_and(|it| it.is_final) {
            self.check_final_text(utt);
            return;
        }
        // "Stop" cannot wait.
        let is_stop = |it: &mut Spoken| it.is_stop_in_any_answer();
        if self.timers.is_running(Timer::Whole(utt)) || self.find_spoken(utt).is_some_and(is_stop) {
            self.text_changed(utt);
        }
    }

    /// An order that has not gone out yet is not sent with a text that is known to be wrong. A kept
    /// one is looked at when it is sent again.
    pub(crate) fn check_final_text(&mut self, utt: UttId) {
        let is_out = self.is_on_its_way(utt);
        let checked = self.utterances.find_open(utt);
        let is_waiting =
            |it: &&mut Utterance| matches!(it.stage, Stage::Checking | Stage::Sending) && !is_out;
        let spoken = checked.filter(is_waiting).and_then(|it| it.spoken.as_ref());
        if spoken.is_some_and(|it| it.is_final && !it.does_text_hold()) {
            self.settle_again(utt);
            self.consider_settled(utt);
        }
    }

    /// If its text was final, it is not any more.
    pub(crate) fn settle_again(&mut self, utt: UttId) {
        if self.find_spoken(utt).is_some_and(|it| it.is_final) {
            self.forget_final_text(utt);
            self.enter_stage(utt, Stage::Settling);
        }
    }

    pub(crate) fn whole_recognised(&mut self, utt: UttId, text: &str) {
        self.note_pass(utt, Some(text));
        let cause = self.cause;
        let spoken = self.find_spoken(utt).filter(|it| it.takes_whole(cause));
        let Some((spoken, asked)) = spoken.zip(cause) else {
            return self.weigh_earlier_answer(utt);
        };
        spoken.whole = match list_words(text).is_empty() {
            true => Whole::Missing,
            false => Whole::Text(asked),
        };
        match spoken.is_final {
            true => self.check_final_text(utt),
            false => self.whole_changed(utt),
        }
    }

    pub(crate) fn whole_failed(&mut self, utt: UttId, problem: Problem) {
        self.note_pass(utt, None);
        if let Some(spoken) = self.find_awaited_whole(utt) {
            spoken.whole = Whole::Missing;
            spoken.problem = problem;
            self.whole_changed(utt);
        } else {
            self.weigh_earlier_answer(utt);
        }
    }

    pub(crate) fn whole_took_too_long(&mut self, utt: UttId) {
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.give_up_other_answers();
            self.whole_changed(utt);
        }
    }

    fn whole_changed(&mut self, utt: UttId) {
        let (now_ms, time) = (self.now_ms, self.limits.whole);
        let is_all_there = |it: &mut Spoken| it.find_last_moment(now_ms, time).is_none();
        if self.find_captured() == Some(utt) && self.find_spoken(utt).is_some_and(is_all_there) {
            self.clear_timer(Timer::Whole(utt));
        }
        self.text_changed(utt);
    }

    /// Asks for everything that is missing.
    pub(crate) fn recognise_again(&mut self, utt: UttId, is_last_try: bool) {
        let asked = self.ask_now();
        let until = self.find_untold_end(utt);
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        spoken.is_last_try = is_last_try;
        spoken.begin_wait_anew();
        spoken.await_whole(asked, until);

        let missing = spoken.await_missing_text(asked);

        let local = is_last_try;
        self.clear_timer(Timer::Whole(utt));
        for seg in missing {
            self.clear_timer(Timer::Segment(seg));
            self.act(Effect::TranscribeSegment { utt, seg, local });
        }
        self.act(Effect::TranscribeWhole { utt, local });

        let limit = match is_last_try {
            true => self.limits.settle_locally,
            false => self.limits.settle,
        };
        self.start_timer(Timer::Settle(utt), limit);
    }

    /// Whatever has no text by now gets none. What has come can still be enough. Only a command gets
    /// its time to hear a "no" or a "don't" after all.
    pub(crate) fn settling_took_too_long(&mut self, utt: UttId) {
        self.give_up_last_words_of(utt);
        let sample = self.sample;
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        spoken.give_up_awaited_text(sample);
        if !spoken.is_waiting_command() {
            spoken.give_up_other_answers();
        }
        self.consider_settled(utt);

        let open = self.utterances.find_open(utt);
        let is_settling = open.is_some_and(|open| open.stage == Stage::Settling);
        if is_settling && !self.timers.is_running(Timer::Settle(utt)) {
            // The words can still turn out to mean no command. Then this ends the waiting.
            self.start_timer(Timer::Settle(utt), self.limits.whole);
        }
    }

    /// Words are missing, and nobody works on them any more or it takes too long.
    pub(crate) fn recognition_failed(&mut self, utt: UttId) {
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        let problem = spoken.problem;
        let is_last_try = spoken.is_last_try;

        self.row("U18");
        if !is_last_try {
            return self.recognise_again(utt, true);
        }

        self.keep_unrecognised(utt, problem);
    }

    fn keep_unrecognised(&mut self, utt: UttId, problem: Problem) {
        self.keep(utt, KeptWhy::Transcribe(problem));
        let text = format!("{} The recording is kept.", describe(problem));
        self.complain(Cue::ErrorTranscribe, problem, text, Some(TRY_AGAIN));
    }

    /// Its text can come late, and meanwhile the person may have ordered something else. Only what
    /// was ordered before the command is meant by it. The key can also be pressed after the words
    /// have begun. Then everything before the key counts.
    pub(crate) fn obey_spoken(&mut self, utt: UttId, command: Command) {
        let Some(utterance) = self.take_to_rest(utt, Rest::Done) else {
            return;
        };
        let (first, last) = utterance.find_possible_beginnings_of(command);
        let is_denied = utterance.is_denied(command);
        match command {
            Command::NeverMind if is_denied => self.decline_never_mind(),
            Command::TryAgain if is_denied => self.decline_try_again(),
            Command::NeverMind => self.never_mind_between(first, last),
            Command::TryAgain => self.try_again_between(first, last),
            // In doubt it stops too much.
            Command::Stop | Command::Fresh => {
                let mut later = self.utterances.take_ordered_since(last);
                self.obey(command);
                // One that is on its way ends with everything else, and goes out again.
                for order in &mut later {
                    order.resend |= order.attempt.is_some();
                }
                self.utterances.open.extend(later);
            }
            _ => self.obey(command),
        }
    }

    fn finish_text(&mut self, utt: UttId, text: &str) {
        let meaning = understand(text);
        let command = match meaning {
            Meaning::Command { command, by_name } => self
                .is_spoken_command_now(utt, text, command, by_name)
                .then_some(command),
            _ => None,
        };
        if command.is_some_and(needs_every_answer) && self.wait_for_answers(utt) {
            return;
        }

        // As an answer to the assistant, a "yes" is worse than nothing if somebody heard a "no".
        let is_denied = |it: &mut Spoken| it.is_denied_elsewhere(text);
        if command.is_none() && self.find_spoken(utt).is_some_and(is_denied) {
            return self.recognition_failed(utt);
        }

        self.row("U16");
        self.clear_timer(Timer::Settle(utt));
        self.clear_timer(Timer::Whole(utt));

        if let Some(command) = command {
            return self.obey_spoken(utt, command);
        }
        self.explain_spoken_reply(utt, text);
        self.explain_unnamed_try_again(text);
        let (raw, opens_fresh) = match meaning {
            Meaning::FreshThen(first_order) => (first_order, true),
            _ => (text, false),
        };

        let seq = self.seq;
        let mut said_seq = None;
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.raw = raw.to_owned();
            said_seq = Some(utterance.find_order_since(Spoken::find_beginning_of_fresh));
        }
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.settle_on(text);
            spoken.opens_fresh = said_seq.filter(|_| opens_fresh);
            spoken.shaping = Some(seq);
        }

        self.enter_stage(utt, Stage::Checking);
        self.play(Cue::Transcribed);
        self.act(Effect::Shape {
            utt,
            raw: raw.to_owned(),
        });
        self.start_timer(Timer::Check(utt), self.limits.check);

        let tolerance = self.limits.same_words;
        let spoken = self.find_spoken(utt);
        if wants_words(raw) {
            self.require_words(utt);
        } else if spoken.is_some_and(|it| !it.is_judged(raw, tolerance)) {
            self.ask_about_final_text(utt, raw);
        }
    }

    pub(crate) fn shaped(&mut self, utt: UttId, text: &str) {
        if self.end_shaping(utt) {
            if let Some(utterance) = self.utterances.find_open(utt) {
                utterance.cleaned = Some(text.to_owned());
            }
            self.consider_ready(utt);
        }
    }

    pub(crate) fn shaping_failed(&mut self, utt: UttId, problem: Problem) {
        if self.end_shaping(utt) {
            self.row("U21");
            self.go_on_with_raw_text(problem);
            self.consider_ready(utt);
        }
    }

    /// Whether this is the answer that was waited for.
    fn end_shaping(&mut self, utt: UttId) -> bool {
        let cause = self.cause;
        let is_awaited = |spoken: &&mut Spoken| spoken.shaping.is_some() && spoken.shaping == cause;
        match self.find_spoken(utt).filter(is_awaited) {
            Some(spoken) => {
                spoken.shaping = None;
                true
            }
            None => false,
        }
    }

    pub(crate) fn go_on_with_raw_text(&mut self, problem: Problem) {
        let text = "The words could not be cleaned up. They go out as they were heard.";
        self.complain(Cue::Raw, problem, text.to_owned(), None);
    }

    /// Everything that was concluded from the text is void.
    fn forget_final_text(&mut self, utt: UttId) {
        self.cancel_question(utt);
        for timer in [Timer::Heard, Timer::Settle, Timer::Whole, Timer::Check].map(|it| it(utt)) {
            self.clear_timer(timer);
        }

        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.raw.clear();
            utterance.cleaned = None;
            utterance.is_ready = false;
        }
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.is_final = false;
            spoken.is_last_try = false;
            spoken.shaping = None;
            spoken.opens_fresh = None;
            spoken.begin_wait_anew();
        }
    }

    /// The utterance goes on after all.
    pub(crate) fn reopen(&mut self, utt: UttId) {
        self.forget_final_text(utt);
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.take_back_end();
        }
        self.emit(Event::UttReopened { utt });
        self.wait_for_awaited_text(utt);
        self.enter_stage(utt, Stage::Collecting);
        self.limit_length(utt);
    }

    /// The time that everything had together ends with the reopening. So each piece gets its own.
    fn wait_for_awaited_text(&mut self, utt: UttId) {
        let awaited = self.find_spoken(utt).map(|it| it.list_awaited());
        for seg in awaited.unwrap_or_default() {
            if !self.timers.is_running(Timer::Segment(seg)) {
                self.start_timer(Timer::Segment(seg), self.limits.segment);
            }
        }
    }

    /// Whether the assistant has not got it yet.
    pub(crate) fn can_correct(&self, utt: UttId) -> bool {
        let mut open = self.utterances.open.iter();
        open.any(|it| it.utt == utt && it.stage != Stage::Sent) && !self.is_on_its_way(utt)
    }

    pub(crate) fn can_reopen(&self, utt: UttId) -> bool {
        self.utterances
            .open
            .iter()
            .any(|open| open.utt == utt && matches!(open.stage, Stage::Settling | Stage::Checking))
    }

    pub(crate) fn rest_empty(&mut self, utt: UttId) {
        self.take_to_rest(utt, Rest::Empty);
        self.act(Effect::DropAudio { utt });
        self.stop_listening_to_nothing(utt);
    }

    /// What took more than ten minutes to say is not sent without a last word.
    pub(crate) fn keep_long_order(&mut self, utt: UttId) {
        self.row("U13");
        self.keep(utt, KeptWhy::TooLong);
        self.play_trimmed(Cue::Kept, LOUDER_DB);
        self.notify_with_hint("That was very long, so it is kept and not sent.", TRY_AGAIN);
    }
}
