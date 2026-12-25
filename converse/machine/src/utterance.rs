//! What the person asked for, from the first moment to a resting place.
//!
//! Every utterance reaches exactly one resting place: done, kept, parked, dropped or empty. What
//! is typed begins complete and only waits for the judge and the assistant. What is spoken comes
//! here from `capture.rs` and `settle.rs`.

use std::cmp::Reverse;
use std::time::Duration;

use gruve_events::{
    AskId, Began, Command, Cue, Effect, Ending, Event, KeptWhy, Problem, PromptId, Rest, SegId,
    Stage, State, Timer, UttId, Words,
};

use crate::Machine;
use crate::capture::Spoken;
use crate::moments::{Failed, Meant, Newest, Unclear, Unconfirmed};
use crate::notices::{SURE_TRY_AGAIN, SURE_YES, TRY_AGAIN};
use crate::phrases::{Meaning, understand, wants_words};
use crate::workers::IsCertain;

#[derive(Debug)]
pub(crate) struct Utterance {
    pub(crate) utt: UttId,
    pub(crate) began: Began,
    /// The event with which it was ordered, or ordered again.
    pub(crate) ordered_seq: u64,
    /// The first of them. What was said is no newer if the same recording is sent again.
    pub(crate) began_seq: u64,
    /// The one with which it was kept for the first time. Nothing in it was said later.
    pub(crate) kept_seq: Option<u64>,
    pub(crate) stage: Stage,
    pub(crate) raw: String,
    pub(crate) cleaned: Option<String>,
    pub(crate) words: Words,
    /// The question to the judge that is still open.
    pub(crate) question: Option<AskId>,
    /// Checked, and only waiting for its turn to be sent.
    pub(crate) is_ready: bool,
    /// The last attempt to send it, while "never mind" can still mean it.
    pub(crate) attempt: Option<PromptId>,
    /// An earlier attempt may have run.
    pub(crate) resend: bool,
    /// It interrupted a speech at this sentence of so many.
    pub(crate) speech_stopped: Option<(u16, u16)>,
    /// How it was heard, unless it was typed.
    pub(crate) spoken: Option<Spoken>,
}

impl Utterance {
    pub(crate) fn new(utt: UttId, began: Began, ordered_seq: u64) -> Utterance {
        Utterance {
            utt,
            began,
            ordered_seq,
            began_seq: ordered_seq,
            kept_seq: None,
            stage: Stage::Checking,
            raw: String::new(),
            cleaned: None,
            words: Words::Undecided,
            question: None,
            is_ready: false,
            attempt: None,
            resend: false,
            speech_stopped: None,
            spoken: None,
        }
    }

    /// Whether the recording still goes on. The key can end an order before the last word is over.
    pub(crate) fn is_being_spoken(&self) -> bool {
        let is_talking = self.spoken.as_ref().is_some_and(Spoken::is_talking);
        self.stage == Stage::Collecting || is_talking
    }

    /// The event from which on orders are later than a command in this one. The key can also be
    /// pressed after the words have begun. Then everything before the key counts.
    pub(crate) fn find_order_since(&self, find_beginning: impl Fn(&Spoken) -> Option<u64>) -> u64 {
        let began_seq = self.spoken.as_ref().and_then(find_beginning);
        self.began_seq.max(began_seq.unwrap_or_default())
    }

    /// The same for a command, from the first to the last place where it can have begun.
    pub(crate) fn find_possible_beginnings_of(&self, command: Command) -> (u64, u64) {
        let spoken = self.spoken.as_ref();
        let beginnings = spoken.and_then(|it| it.find_beginning_of(command));
        let (first, last) = beginnings.unwrap_or_default();
        // Then the key has not necessarily come between its words and what was ordered before.
        let is_unclear = spoken.is_some_and(Spoken::has_pieces_of_another);
        let first = match is_unclear {
            true => first,
            false => self.began_seq.max(first),
        };
        (first, self.began_seq.max(last))
    }

    pub(crate) fn is_denied(&self, command: Command) -> bool {
        let mut spoken = self.spoken.iter();
        spoken.any(|it| it.is_denied(command))
    }

    /// All words are known. For this event they also go to be cleaned up.
    pub(crate) fn settle_on(&mut self, text: &str, seq: u64) {
        let (raw, opens_fresh) = match understand(text) {
            Meaning::FreshThen(first_order) => (first_order, true),
            _ => (text, false),
        };
        self.raw = raw.to_owned();
        let said_seq = self.find_order_since(Spoken::find_beginning_of_fresh);
        if let Some(spoken) = &mut self.spoken {
            spoken.settle_on(text);
            spoken.opens_fresh = opens_fresh.then_some(said_seq);
            spoken.shaping = Some(seq);
        }
    }

    /// Everything that was concluded from the words is void.
    pub(crate) fn forget_text(&mut self) {
        let Some(spoken) = &mut self.spoken else {
            return;
        };
        spoken.is_final = false;
        spoken.is_last_try = false;
        spoken.shaping = None;
        spoken.opens_fresh = None;
        spoken.begin_wait_anew();
        self.raw.clear();
        self.cleaned = None;
        self.is_ready = false;
    }

    /// The final text, or as much of it as is known.
    pub(crate) fn text(&self) -> String {
        match &self.spoken {
            Some(spoken) if !spoken.is_final => {
                let best = spoken.choose_text();
                best.unwrap_or_else(|| spoken.join_text())
            }
            _ => self.raw.clone(),
        }
    }
}

/// An order that was not carried out. It waits for "try again".
#[derive(Debug)]
pub(crate) struct Kept {
    pub(crate) utterance: Utterance,
    pub(crate) why: KeptWhy,
    /// The event with which it failed.
    pub(crate) since_seq: u64,
    /// The assistant knows that it did not arrive, or must not hear of it.
    pub(crate) is_mentioned: bool,
}

impl Kept {
    pub(crate) fn new(utterance: Utterance, why: KeptWhy, since_seq: u64) -> Kept {
        Kept {
            utterance,
            why,
            since_seq,
            is_mentioned: false,
        }
    }

    /// Whether the assistant may have carried it out. One that never went out has not run, whatever
    /// it is kept for.
    pub(crate) fn may_have_run(&self) -> bool {
        let may_have_run = matches!(self.why, KeptWhy::MaybeSent | KeptWhy::MayHaveRun(_));
        self.utterance.resend || may_have_run
    }

    /// Whether nothing can have come of it, in any attempt.
    pub(crate) fn did_not_arrive(&self) -> bool {
        matches!(self.why, KeptWhy::NotSent(_))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Utterances {
    /// Those that do not rest yet, in the order in which they are sent.
    pub(crate) open: Vec<Utterance>,
    pub(crate) kept: Vec<Kept>,
}

impl Utterances {
    pub(crate) fn any_open(&self) -> bool {
        !self.open.is_empty()
    }

    pub(crate) fn any_unsent(&self) -> bool {
        self.open.iter().any(|open| open.stage != Stage::Sent)
    }

    pub(crate) fn find_open(&mut self, utt: UttId) -> Option<&mut Utterance> {
        self.open.iter_mut().find(|open| open.utt == utt)
    }

    /// How it was heard, also if it is kept.
    pub(crate) fn find_unsent_speech(&mut self, utt: UttId) -> Option<&mut Spoken> {
        let kept = self.kept.iter_mut().map(|kept| &mut kept.utterance);
        let mut unsent = self.open.iter_mut().chain(kept);
        unsent.find(|it| it.utt == utt)?.spoken.as_mut()
    }

    /// The pieces in which nobody has heard any words. A recording that came to rest has told its own
    /// already.
    pub(crate) fn list_noises(&self) -> Vec<SegId> {
        let spoken = self.open.iter().filter_map(|it| it.spoken.as_ref());
        spoken.flat_map(Spoken::list_noises).collect()
    }

    /// Whether a later recording has words that nobody can place, and that can have been said before the
    /// key ended this one.
    pub(crate) fn may_later_ones_have_end_of(&self, utt: UttId) -> bool {
        let mut open = self.open.iter();
        let Some(spoken) = open
            .find(|it| it.utt == utt)
            .and_then(|it| it.spoken.as_ref())
        else {
            return false;
        };
        let kept = self.kept.iter().map(|kept| &kept.utterance);
        let later = self.open.iter().chain(kept).filter(|it| it.utt > utt);
        let mut later = later.filter_map(|it| it.spoken.as_ref());
        spoken.has_lost_end || later.any(|it| spoken.may_have_end_in(it))
    }

    /// This recording is gone now, but some of its words can still be the end of an earlier one.
    fn note_lost_ends(&mut self, gone: &Utterance) {
        let kept = self.kept.iter_mut().map(|kept| &mut kept.utterance);
        let earlier = self.open.iter_mut().chain(kept);
        let earlier = earlier.filter(|it| it.utt < gone.utt);
        for spoken in earlier.filter_map(|it| it.spoken.as_mut()) {
            let later = gone.spoken.as_ref();
            spoken.has_lost_end |= later.is_some_and(|it| spoken.may_have_end_in(it));
        }
    }

    /// This recording has words that nobody was told of. They can have been the end of an earlier one.
    pub(crate) fn note_lost_words(&mut self, gone: UttId) {
        let Some(at) = self.open.iter().position(|it| it.utt == gone) else {
            return;
        };
        let lost = self.open.remove(at);
        if let Some(later) = &lost.spoken {
            let earlier = self.open.iter_mut().filter(|it| it.utt < gone);
            for spoken in earlier.filter_map(|it| it.spoken.as_mut()) {
                spoken.has_lost_end |= spoken.may_have_untold_words_in(later);
            }
        }
        self.open.insert(at, lost);
    }

    /// These pieces have no words that could belong to any recording.
    pub(crate) fn forget_noises(&mut self, noises: &[SegId]) {
        let kept = self.kept.iter_mut().map(|kept| &mut kept.utterance);
        let spoken = self.open.iter_mut().chain(kept);
        for spoken in spoken.filter_map(|it| it.spoken.as_mut()) {
            spoken.maybe_its_end.retain(|it| !noises.contains(it));
        }
    }

    /// Whether it is still being recorded. Afterwards somebody has already said how it ended.
    pub(crate) fn is_collecting(&self, utt: UttId) -> bool {
        self.open
            .iter()
            .any(|open| open.utt == utt && open.stage == Stage::Collecting)
    }

    pub(crate) fn take_open(&mut self, utt: UttId) -> Option<Utterance> {
        let place = self.open.iter().position(|open| open.utt == utt)?;
        Some(self.open.remove(place))
    }

    /// Takes out what was ordered since then and has not been accepted.
    pub(crate) fn take_ordered_since(&mut self, seq: u64) -> Vec<Utterance> {
        let is_later = |open: &mut Utterance| open.ordered_seq > seq && open.stage != Stage::Sent;
        self.open.extract_if(.., is_later).collect()
    }

    pub(crate) fn is_kept(&self, utt: UttId) -> bool {
        self.kept.iter().any(|kept| kept.utterance.utt == utt)
    }

    fn has_failed(&self, utt: UttId, since_seq: u64) -> bool {
        let mut kept = self.kept.iter();
        kept.any(|kept| kept.utterance.utt == utt && kept.since_seq == since_seq)
    }

    /// Whether the assistant does not have the order, and nobody has dropped it or sent it again.
    fn is_waiting(&self, order: Unconfirmed) -> bool {
        let unsent = self.open.iter().filter(|open| open.stage != Stage::Sent);
        let mut all = unsent.chain(self.kept.iter().map(|kept| &kept.utterance));
        all.any(|it| it.utt == order.utt && it.ordered_seq == order.ordered_seq)
    }

    pub(crate) fn take_kept(&mut self, utt: UttId) -> Option<Kept> {
        let mut kept = self.kept.iter();
        let place = kept.position(|kept| kept.utterance.utt == utt)?;
        Some(self.kept.remove(place))
    }

    /// The kept order whose acceptance is still possible.
    fn take_maybe_sent(&mut self, utt: UttId) -> Option<Utterance> {
        let place = self
            .kept
            .iter()
            .position(|kept| kept.utterance.utt == utt && kept.why == KeptWhy::MaybeSent)?;
        Some(self.kept.remove(place).utterance)
    }

    /// The order that is being sent. There is at most one.
    pub(crate) fn find_sending(&self) -> Option<&Utterance> {
        self.open.iter().find(|open| open.stage == Stage::Sending)
    }
}

/// Whether nobody needs the recording any more when it comes to rest like that in this stage.
pub(crate) fn is_gone(rest: Rest, stage: Stage) -> bool {
    match rest {
        Rest::Done => stage != Stage::Sent,
        Rest::Empty | Rest::Dropped => true,
        Rest::Kept(_) | Rest::Parked => false,
    }
}

impl Machine {
    pub(crate) fn enter_stage(&mut self, utt: UttId, stage: Stage) {
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.stage = stage;
            self.emit(Event::UttStage { utt, stage });
        }
    }

    pub(crate) fn cancel_question(&mut self, utt: UttId) {
        let question = self
            .utterances
            .find_open(utt)
            .and_then(|utterance| utterance.question.take());
        if let Some(ask) = question {
            self.act(Effect::CancelJudge { ask });
        }
    }

    pub(crate) fn take_to_rest(&mut self, utt: UttId, rest: Rest) -> Option<Utterance> {
        self.cancel_question(utt);
        let mut utterance = self.utterances.take_open(utt)?;
        self.clear_timer(Timer::Check(utt));
        if let Some(spoken) = &mut utterance.spoken {
            self.utterances.forget_noises(&spoken.list_noises());
            // If it is sent after all, it goes out as it is.
            spoken.shaping = None;
            // Of a recording that nobody needs any more, nothing is missing.
            if is_gone(rest, utterance.stage) {
                self.forget_end_of(utt);
            } else {
                // Whatever was asked for until now does not have it.
                let known_until = spoken.known_until();
                let missing_end = self.stop_waiting_for_last_words(utt, known_until, self.seq + 1);
                spoken.missing_end = missing_end.or(spoken.missing_end);
            }
            self.forget_timers_of(utt, utterance.stage, spoken);
        }
        if rest == Rest::Empty || rest == Rest::Done && utterance.stage != Stage::Sent {
            self.moments.remove(utt);
        }
        self.utterances.note_lost_ends(&utterance);
        self.emit(Event::UttRest { utt, rest });
        Some(utterance)
    }

    pub(crate) fn finish(&mut self, utt: UttId) {
        self.take_to_rest(utt, Rest::Done);
    }

    pub(crate) fn keep(&mut self, utt: UttId, mut why: KeptWhy) {
        // An earlier attempt may have been carried out, even if this one never left.
        if let KeptWhy::NotSent(problem) = why
            && self.utterances.find_open(utt).is_some_and(|it| it.resend)
        {
            why = KeptWhy::MayHaveRun(problem);
        }
        if let Some(mut utterance) = self.take_to_rest(utt, Rest::Kept(why)) {
            utterance.kept_seq.get_or_insert(self.seq);
            let kept = Kept::new(utterance, why, self.seq);
            self.utterances.kept.push(kept);
        }
    }

    /// The person stopped everything. What the assistant has is over, the rest never begins.
    pub(crate) fn abandon_orders(&mut self) {
        for kept in &mut self.utterances.kept {
            kept.utterance.attempt = None;
        }

        let open: Vec<_> = self
            .utterances
            .open
            .iter()
            .map(|open| (open.utt, open.stage))
            .collect();
        for (utt, stage) in open {
            let rest = match stage {
                Stage::Sent => Rest::Done,
                _ => Rest::Dropped,
            };
            self.take_to_rest(utt, rest);
            if rest == Rest::Dropped {
                self.take_permission_from(utt);
            }
        }
    }

    /// A new question replaces the one before it, because the text has changed since.
    pub(crate) fn ask_judge(&mut self, utt: UttId, text: &str, silence: Duration) {
        self.cancel_question(utt);
        let ask = self.numbers.next_ask();
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.question = Some(ask);
            utterance.words = Words::Undecided;
        }
        self.act(Effect::AskJudge {
            ask,
            utt,
            text: text.to_owned(),
            silence_ms: silence.as_millis() as u32,
        });
    }

    /// Typed text needs no cleaning, and it is always meant for the assistant. Only whether it
    /// asks for spoken words is open. An order to explain certainly does.
    fn check_typed(&mut self, utt: UttId, text: &str) {
        let asks_for_words = wants_words(text);
        self.utterances.open.push(Utterance {
            raw: text.to_owned(),
            ..Utterance::new(utt, Began::Typed, self.seq)
        });

        // Nobody types by accident, so it has to survive from the first moment.
        self.act(Effect::KeepAudio { utt });
        self.enter_stage(utt, Stage::Checking);
        if asks_for_words {
            self.require_words(utt);
        } else {
            self.ask_judge(utt, text, Duration::ZERO);
            self.start_timer(Timer::Check(utt), self.limits.check);
        }
    }

    /// Nobody has to judge it. A sound alone would explain nothing.
    pub(crate) fn require_words(&mut self, utt: UttId) {
        self.cancel_question(utt);
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.words = Words::Required;
        }
        self.consider_ready(utt);
    }

    /// The orders that the assistant has not confirmed, the newest first. One that was given up counts
    /// too, because it can still be accepted, but not if a later order has replaced it.
    fn list_unconfirmed_orders(&self) -> Vec<Unconfirmed> {
        let current = self.turn.order.as_ref().map(|order| order.prompt);
        let open = self.utterances.open.iter().rev();
        let waiting = open.filter(|open| open.stage != Stage::Sent);
        let mut given_up: Vec<_> = self
            .utterances
            .kept
            .iter()
            .filter(|kept| kept.why == KeptWhy::MaybeSent && kept.utterance.attempt > current)
            .collect();
        given_up.sort_by_key(|kept| Reverse(kept.utterance.attempt));
        let given_up = given_up.into_iter().map(|kept| &kept.utterance);
        let orders = waiting.chain(given_up).map(|it| Unconfirmed {
            utt: it.utt,
            ordered_seq: it.ordered_seq,
        });
        orders.collect()
    }

    /// When the newest order was given that the assistant or a worker is busy with.
    fn find_newest_sent(&self) -> Option<u64> {
        let sent = self.utterances.open.iter();
        let sent = sent.filter(|it| it.stage == Stage::Sent);
        let sent = sent.map(|it| it.ordered_seq);
        let origins = self.list_running_origins();
        let delegated = origins.filter_map(|it| self.attempts.find_newest_seq(&it));
        sent.chain(delegated).max()
    }

    fn find_what_is_meant(&self) -> Meant {
        Meant {
            unconfirmed: self.list_unconfirmed_orders(),
            sent_seq: self.find_newest_sent(),
            speech: self.find_reading(),
            failed: self.find_failed(),
            is_answer: self.has_assistant_asked_since_failure(),
        }
    }

    /// Somebody can begin to say a command at any moment, and it is only understood later.
    pub(crate) fn note_what_commands_mean(&mut self) {
        self.moments.note(self.seq, self.find_what_is_meant());
        // Words before the talk key count from the key on.
        let mut open = self.utterances.open.iter();
        if open.all(|it| it.spoken.is_none()) {
            let kept = self.utterances.kept.iter().map(|it| &it.utterance);
            let kept = kept.filter(|it| it.spoken.is_some());
            let said = kept.filter_map(|it| Some((it.began_seq, it.kept_seq?)));
            self.moments.forget_earlier(&said.collect::<Vec<_>>());
        }
    }

    /// It was said with one of these events or in between. An order that may not be meant stays.
    pub(crate) fn never_mind_between(&mut self, first: u64, last: u64) {
        match self.moments.find_between(first, last, Meant::find_newest) {
            Ok(meant) => self.take_back_what_was_meant(meant),
            Err(Unclear) => self.decline_never_mind(),
        }
    }

    pub(crate) fn decline_never_mind(&mut self) {
        self.play(Cue::Say(State::No));
        self.notify_with_hint("It is not clear which order you mean.", "stop");
    }

    /// It is said now, by hand.
    pub(crate) fn never_mind(&mut self) {
        let meant = self.find_what_is_meant().find_newest();
        self.take_back_what_was_meant(meant);
    }

    /// If what was meant is over by now, nothing else takes its place.
    fn take_back_what_was_meant(&mut self, meant: Option<Newest>) {
        match meant {
            Some(Newest::Order(order)) if self.utterances.is_waiting(order) => {
                self.cancel_order(order.utt);
                return;
            }
            Some(Newest::Speech { heard_seq }) if self.stop_speech_heard_at(heard_seq) => return,
            Some(Newest::SpeechOrOrder) => {
                self.play(Cue::Say(State::No));
                let text = "It is not clear whether you mean the order or what is being read.";
                return self.notify_with_hint(text, "stop");
            }
            _ => {}
        }
        self.play(Cue::Say(State::No));
        let mut open = self.utterances.open.iter();
        let has_it = match meant {
            Some(Newest::Sent) => true,
            Some(Newest::Speech { .. }) => false,
            _ => open.any(|open| open.stage == Stage::Sent),
        };
        if has_it {
            self.notify_with_hint("The assistant already has it.", "stop");
        }
    }

    /// "Cancelled" is a promise, so it is only said when the assistant can no longer begin with
    /// the order. Returns whether that is so.
    fn cancel_order(&mut self, utt: UttId) -> bool {
        self.row("U30");
        if let Some(IsCertain(is_certain)) = self.find_work_for(utt) {
            self.play(Cue::Say(State::No));
            let text = match is_certain {
                true => "A worker is still busy with it.",
                false => "A worker may still be busy with it.",
            };
            self.notify_with_hint(text, "stop");
            return false;
        }
        if !self.take_back(utt) {
            self.play(Cue::Say(State::No));
            self.notify_with_hint("It is already on its way to the assistant.", "stop");
            return false;
        }

        if self.take_to_rest(utt, Rest::Dropped).is_none() {
            if let Some(kept) = self.utterances.take_kept(utt) {
                self.utterances.note_lost_ends(&kept.utterance);
                self.forget_end_of_dropped(utt);
            }
            self.emit(Event::UttRest {
                utt,
                rest: Rest::Dropped,
            });
        }
        self.take_permission_from(utt);
        self.tell_news_alone(utt);
        if !self.utterances.any_unsent() && !self.turn.news_is_due {
            self.stop_waiting_for_start();
        }
        self.play(Cue::Say(State::Cancelled));
        true
    }

    /// "Yes" and "no" are commands only while a question about the desktop is open. What cannot
    /// be undone also needs GRUVE's name, so that no stray word allows it. A command from a key or
    /// the command line has no name, and cannot say which question it means. So far only the
    /// assistant explains anything.
    pub(crate) fn is_command_now(&self, command: Command, by_name: bool) -> bool {
        match (command, self.is_newest_serious()) {
            (Command::Approve | Command::Refuse, None) | (Command::Explain, _) => false,
            (Command::Approve | Command::Refuse, _) if self.has_assistant_asked_since() => by_name,
            (Command::Approve, Some(true)) => by_name,
            // "Send it" is also what somebody answers who was asked whether to send something.
            (Command::TryAgain, _) => by_name || !self.has_assistant_asked_since_failure(),
            _ => true,
        }
    }

    fn has_assistant_asked_since_failure(&self) -> bool {
        let failed_seq = self.find_failed().map_or(0, |it| it.since_seq());
        self.has_assistant_asked_after(failed_seq)
    }

    /// Whether the assistant had asked last when somebody began to say this. A question that comes a
    /// moment later is not answered by it.
    pub(crate) fn is_spoken_answer(&self, utt: UttId, command: Command) -> bool {
        let mut open = self.utterances.open.iter();
        let said = open.find(|it| it.utt == utt);
        said.is_some_and(|said| {
            let (first, last) = said.find_possible_beginnings_of(command);
            matches!(
                self.moments.find_between(first, last, |it| it.is_answer),
                Ok(true)
            )
        })
    }

    /// Says how to send again what failed, if "try again" went to the assistant as an answer.
    pub(crate) fn explain_unnamed_try_again(&mut self, text: &str) {
        let is_meant = understand(text).is_command(Command::TryAgain);
        if is_meant && self.find_failed().is_some() {
            let text = "The assistant has asked something since, so it gets that as an answer.";
            self.notify_with_hint(text, SURE_TRY_AGAIN);
        }
    }

    /// Whether the step cannot be undone that the newest question is about. None if no question is open.
    pub(crate) fn is_newest_serious(&self) -> Option<bool> {
        self.asks.open.last().map(|newest| newest.serious)
    }

    /// Says why a "yes" or "no" without GRUVE's name did not count. The question stays open.
    pub(crate) fn explain_missing_name(&mut self) {
        if self.has_assistant_asked_since() {
            let text =
                "The assistant has asked something since. The step on the desktop still waits.";
            self.notify_with_hint(text, SURE_YES);
        } else if self.is_newest_serious() == Some(true) {
            self.notify_with_hint("This cannot be undone.", SURE_YES);
        }
    }

    pub(crate) fn explain_doubtful_yes(&mut self) {
        self.notify_with_hint("It is not certain enough that you said that.", SURE_YES);
    }

    pub(crate) fn typed(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }

        self.row("U31");
        let utt = self.numbers.next_utterance();
        self.emit(Event::UttBegan {
            utt,
            began: Began::Typed,
            from: self.sample,
        });

        match understand(text) {
            Meaning::Command { command, by_name } if self.is_command_now(command, by_name) => {
                let ending = Ending::Command(command);
                self.emit(Event::UttEnded { utt, ending });
                self.emit(Event::UttRest {
                    utt,
                    rest: Rest::Done,
                });
                self.obey(command);
            }
            Meaning::FreshThen(first_order) => {
                self.start_fresh_conversation();
                self.check_typed(utt, first_order);
            }
            meaning => {
                if meaning.is_unnamed_reply() {
                    self.explain_missing_name();
                }
                self.explain_unnamed_try_again(text);
                self.check_typed(utt, text.trim());
            }
        }
    }

    /// Without an answer, both are absent.
    pub(crate) fn judge_answered(
        &mut self,
        ask: AskId,
        complete: Option<f32>,
        needs_speech: Option<f32>,
    ) {
        let words = match needs_speech {
            Some(sure) if sure >= self.limits.words_required => Words::Required,
            Some(sure) if sure <= self.limits.words_not_needed => Words::NotNeeded,
            _ => Words::Undecided,
        };

        let asked_about = self
            .utterances
            .open
            .iter_mut()
            .find(|open| open.question == Some(ask));
        if let Some(utterance) = asked_about {
            utterance.words = words;
            utterance.question = None;
            let utt = utterance.utt;
            self.note_completeness(utt, complete);
            self.consider_ready(utt);
        }
    }

    /// Nothing is left to wait for once the text is final, cleaned up and judged.
    pub(crate) fn consider_ready(&mut self, utt: UttId) {
        let Some(utterance) = self.utterances.find_open(utt) else {
            return;
        };
        let is_shaping = |spoken: &Spoken| spoken.shaping.is_some();
        if utterance.stage == Stage::Checking
            && utterance.question.is_none()
            && !utterance.spoken.as_ref().is_some_and(is_shaping)
        {
            utterance.is_ready = true;
            self.clear_timer(Timer::Check(utt));
        }
    }

    /// No answer is an answer too: the order goes on, and the assistant decides. Typed text was
    /// never going to be cleaned, so there is no sound for missing clean-up.
    pub(crate) fn checking_took_too_long(&mut self, utt: UttId) {
        self.row("U21");
        self.cancel_question(utt);
        let shaping = self.find_spoken(utt).and_then(|it| it.shaping.take());
        if shaping.is_some() {
            self.go_on_with_raw_text(Problem::Timeout);
        }
        self.consider_ready(utt);
    }

    /// A fresh conversation begins with this order. Those that came after `said_seq` go there too.
    fn open_fresh_conversation_for(&mut self, utt: UttId, said_seq: u64) {
        let first = self.utterances.take_open(utt);
        let later = self.utterances.take_ordered_since(said_seq);
        self.start_fresh_conversation();
        self.utterances.open.extend(first.into_iter().chain(later));
    }

    /// Takes the last step before the assistant. Whether the order goes there.
    fn begin_sending(&mut self, utt: UttId) -> bool {
        if let Some(spoken) = self.find_spoken(utt) {
            if spoken.is_too_long {
                self.keep_long_order(utt);
                return false;
            }
            if let Some(said_seq) = spoken.opens_fresh.take() {
                self.open_fresh_conversation_for(utt, said_seq);
            }
        }

        self.row("U20");
        let stopped = self.mouth.stopped.take();
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.speech_stopped = stopped.or(utterance.speech_stopped);
        }
        self.enter_stage(utt, Stage::Sending);
        true
    }

    /// Lets the next order go once the one before it is sent or rests, and then sends
    /// whatever waits for the assistant.
    pub(crate) fn send_what_is_ready(&mut self) {
        loop {
            let next = self
                .utterances
                .open
                .iter()
                .find(|open| open.stage != Stage::Sent)
                .filter(|next| next.stage == Stage::Checking && next.is_ready)
                .map(|next| next.utt);
            if next.is_none_or(|utt| self.begin_sending(utt)) {
                break;
            }
        }

        self.deliver();
    }

    /// An order that was given up is adopted, also when it already waits to go out again.
    pub(crate) fn order_accepted(&mut self, utt: UttId, was_given_up: bool) {
        self.row(match was_given_up {
            true => "U24b",
            false => "U22",
        });
        if let Some(utterance) = self.utterances.take_maybe_sent(utt) {
            // It is already with the assistant, so it comes before everything that still waits.
            self.utterances.open.insert(0, utterance);
        }

        self.enter_stage(utt, Stage::Sent);
        self.play(Cue::Sent);
        self.last_bad = None;
        self.held_is_answered = true;
        self.open_run();
    }

    /// Its prompt failed. `why` tells whether anything can have come of it.
    pub(crate) fn keep_failed(&mut self, utt: UttId, row: &'static str, why: KeptWhy) {
        if self.utterances.find_open(utt).is_some() {
            self.row(row);
            self.keep(utt, why);
        }
    }

    /// The assistant cannot be reached, so nothing that waits for it can go. An order that is
    /// still being checked waits for it too, or it would start the assistant again by itself. Only
    /// who is still speaking is not interrupted. Returns whether there was any.
    pub(crate) fn keep_waiting_orders(&mut self, problem: Problem) -> bool {
        let waiting: Vec<_> = self
            .utterances
            .open
            .iter()
            .filter(|open| open.stage != Stage::Sent && !open.is_being_spoken())
            .map(|open| open.utt)
            .collect();
        for utt in &waiting {
            self.keep(*utt, KeptWhy::NotSent(problem));
        }
        !waiting.is_empty()
    }

    fn send_again(&mut self, utt: UttId) {
        let Some(kept) = self.utterances.take_kept(utt) else {
            return;
        };
        self.row("U28");

        let resend = kept.may_have_run();
        let mut utterance = Utterance {
            stage: Stage::Checking,
            ordered_seq: self.seq,
            resend,
            ..kept.utterance
        };
        let mut is_unfinished = false;
        if let Some(spoken) = &mut utterance.spoken {
            spoken.is_too_long = false;
            spoken.is_sent_again = true;
            // An answer that came meanwhile can show that words are missing.
            is_unfinished = !spoken.is_final || !spoken.does_text_hold();
            spoken.is_final = !is_unfinished;
        }
        if is_unfinished {
            utterance.cleaned = None;
        }
        utterance.is_ready = !is_unfinished;
        self.utterances.open.push(utterance);

        // It may have to wait for another one, and everybody should see that it is not kept any more.
        if is_unfinished {
            self.enter_stage(utt, Stage::Settling);
            self.recognise_again(utt, false);
        } else {
            self.enter_stage(utt, Stage::Checking);
        }
    }

    /// The person picked one kept order from the list.
    pub(crate) fn choose_kept(&mut self, utt: UttId, send: bool) {
        if !self.utterances.is_kept(utt) {
            self.notify("That order is no longer kept.");
            return;
        }

        if send {
            self.send_again(utt);
        } else if self.cancel_order(utt) {
            self.act(Effect::DropAudio { utt });
        }
    }

    /// The newest thing that did not get through.
    fn find_failed(&self) -> Option<Failed> {
        let kept = self.utterances.kept.iter();
        let newest = kept.max_by_key(|kept| kept.since_seq);
        let newest = newest.map(|kept| (kept.since_seq, kept.utterance.utt));
        match (newest, self.turn.find_failed_news()) {
            (Some((since_seq, utt)), news_seq) if news_seq.is_none_or(|seq| seq <= since_seq) => {
                Some(Failed::Order { utt, since_seq })
            }
            (_, news_seq) => news_seq.map(|since_seq| Failed::News { since_seq }),
        }
    }

    /// It was said with one of these events or in between.
    pub(crate) fn try_again_between(&mut self, first: u64, last: u64) {
        match self.moments.find_between(first, last, |it| it.failed) {
            Ok(meant) => self.send_failed(meant),
            Err(Unclear) => self.decline_try_again(),
        }
    }

    /// Said once more, it means what has failed by then.
    pub(crate) fn decline_try_again(&mut self) {
        self.play(Cue::Say(State::No));
        self.notify_with_hint("It is not clear what to try again.", TRY_AGAIN);
    }

    /// It is said now, by hand.
    pub(crate) fn try_again(&mut self) {
        self.send_failed(self.find_failed());
    }

    /// If what was meant is gone by now, nothing else goes out in its place.
    fn send_failed(&mut self, meant: Option<Failed>) {
        let failed_news = self.turn.find_failed_news();
        match meant {
            Some(Failed::Order { utt, since_seq })
                if self.utterances.has_failed(utt, since_seq) =>
            {
                self.send_again(utt);
            }
            Some(Failed::News { since_seq }) if failed_news == Some(since_seq) => {
                self.send_news_again()
            }
            _ => self.play(Cue::Say(State::No)),
        }
    }
}
