//! The assistant: whether its program runs, and how its turn begins and ends.
//!
//! A turn is only over for GRUVE when the person learned where things stand. If the assistant
//! forgets that, it is reminded once.

use std::collections::BTreeSet;

use gruve_events::{
    CallId, Cue, Effect, Event, KeptWhy, News, Problem, PromptId, Report, Rest, State, Timer,
    UttId, Words,
};

use crate::Machine;
use crate::attempts::{Attempts, Bond, Origin};
use crate::notices::{TRY_AGAIN, describe};
use crate::prompts::Prompted;
use crate::restart::Fresh;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum AgentState {
    #[default]
    Down,
    Starting,
    Idle,
    /// It has a prompt, and its turn has not begun.
    Asked,
    Running,
}

/// What is known about a turn that shows no sign of life. A stalled provider leaves the program
/// able to answer, so an answer alone does not mean that the turn goes on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Silence {
    #[default]
    NotNoticed,
    Asked,
    Answered,
}

/// Something that the assistant has to learn, and what it is about.
#[derive(Clone, Debug)]
pub(crate) struct Untold {
    pub(crate) news: News,
    pub(crate) origin: Origin,
    /// Otherwise it only travels with the next prompt.
    pub(crate) wakes: bool,
    /// The order that it was sent with, and that did not arrive.
    pub(crate) carried_by: Option<UttId>,
}

impl Untold {
    pub(crate) fn is_result(&self) -> bool {
        matches!(self.news, News::Worker { .. })
    }
}

/// Something that is done although the person never heard how it went.
#[derive(Clone, Debug)]
pub(crate) struct Unreported {
    pub(crate) prompt: PromptId,
    origin: Origin,
}

/// The newest order that the assistant has. Its sounds are measured against it.
#[derive(Debug)]
pub(crate) struct CurrentOrder {
    /// The attempt that was accepted. An order that is sent again keeps its number, so only the
    /// prompts tell which of two came later.
    pub(crate) prompt: PromptId,
    /// Any report has come since.
    pub(crate) is_acknowledged: bool,
    /// The person wants to hear words, not only a sound.
    pub(crate) wants_words: bool,
    pub(crate) is_spoken: bool,
    /// The assistant has been told once that it should speak.
    pub(crate) is_reminded: bool,
    /// Reports that were already heard for it in this turn.
    pub(crate) heard: Vec<State>,
}

#[derive(Debug, Default)]
pub(crate) struct Turn {
    pub(crate) agent: AgentState,
    pub(crate) background: bool,
    pub(crate) fresh: Fresh,
    /// Opening a fresh conversation has failed once.
    pub(crate) fresh_failed: bool,
    /// The event for which it was last asked to open.
    pub(crate) fresh_seq: Option<u64>,
    /// Only the answer to this request can release queued orders.
    pub(crate) compact_seq: Option<u64>,
    pub(crate) prompts: Vec<Prompted>,
    pub(crate) order: Option<CurrentOrder>,

    /// News that waits for the next prompt.
    pub(crate) unsent_news: Vec<Untold>,
    /// Whether the journal knows that the assistant has something to learn about workers.
    pub(crate) owes_results: bool,
    /// There is something in it that has not been tried yet.
    pub(crate) news_is_due: bool,
    pub(crate) news_failed_seq: u64,

    /// Attempts that failed in the running turn. They ask for nothing more, but what the turn
    /// still says can be about them.
    pub(crate) failed: Origin,
    /// Attempts that somebody stopped in the running turn. What the turn still does is most likely
    /// for them, so it must not pass for the work of an older order.
    stopped: Origin,
    /// Prompts that nobody waits for any more, because a later one replaced them or nothing is
    /// left to say. The assistant may still have them.
    pub(crate) unawaited: Vec<Prompted>,

    /// Nobody had confirmed anything when the running turn began, so it can be that of any of
    /// these.
    may_have_begun: BTreeSet<PromptId>,
    /// The assistant said that the turn began. Otherwise a late call of an earlier one can have
    /// looked like that.
    is_announced: bool,
    /// The prompt that the running turn is taken for may be over already. Then the turn is that of
    /// the one behind it, which can also arrive in the middle.
    pub(crate) is_doubtful: bool,
    /// Calls of this turn that have been handled.
    calls: Vec<CallId>,
    /// They still count in the next turn, because that can be the one they came from.
    keeps_calls: bool,
    /// The `report` call whose receipt was played before the call itself arrived.
    pub(crate) receipt_call: Option<CallId>,
    /// The soft sound for a waiting provider was played in this turn.
    is_retry_heard: bool,
    silence: Silence,
    /// A responsive agent can be waiting for a quiet command. A missing end
    /// frame must not disable the stalled-turn watchdog indefinitely.
    shells: std::collections::HashMap<CallId, u64>,
    /// A failure has been heard in this turn.
    is_failure_heard: bool,
    /// What is done although the person never heard how it went. The reminder is about all of it,
    /// so nobody needs one when this is empty.
    pub(crate) unreported: Vec<Unreported>,
    /// What ended without a report but needs no reminder, because a worker goes on, a failure was
    /// heard or a reminder did not help. The next reminder can be taken to be about that too.
    quietly_done: Origin,
    /// The orders among these whose answer the person wants to hear. The result of a worker brings
    /// it, also if they have ordered something else since.
    pub(crate) owes_words: Origin,
    /// What the assistant wrote at the end of its last turn.
    last_words: String,
    /// The event for which the assistant's program was last asked whether it lives, because of a
    /// long silence.
    silence_probe: Option<u64>,
}

impl Turn {
    pub(crate) fn is_awaiting_a_prompt(&self) -> bool {
        self.prompts.iter().any(Prompted::is_awaited)
    }

    pub(crate) fn is_open(&self) -> bool {
        matches!(self.agent, AgentState::Asked | AgentState::Running)
    }

    /// Whether the person has learned nothing yet about something that the assistant has now.
    pub(crate) fn is_unanswered(&self) -> bool {
        let mut prompts = self.prompts.iter();
        prompts.any(|it| it.accepted && !it.is_answered && it.is_still_needed())
    }

    pub(crate) fn has_waking_news(&self) -> bool {
        self.unsent_news.iter().any(|item| item.wakes)
    }

    fn is_reminder_unsent(&self) -> bool {
        let mut unsent = self.unsent_news.iter();
        unsent.any(|item| item.news == News::Unreported)
    }

    fn is_unreported(&self, prompt: PromptId) -> bool {
        self.unreported
            .iter()
            .any(|missing| missing.prompt == prompt)
    }

    /// What a reminder is about. The assistant may also have read an order that it never
    /// confirmed, and think of that.
    fn find_unreported_origin(&self) -> Origin {
        let mut origin = Origin::default();
        let sent = self.prompts.iter().chain(&self.unawaited);
        for prompted in sent.filter(|it| it.is_given_up && !it.accepted) {
            origin.join(&prompted.find_origin());
        }
        for missing in &self.unreported {
            origin.join(&missing.origin);
        }
        origin.join_weakly(&self.quietly_done);
        origin
    }

    /// When sending news failed last, if that news is still unsent.
    pub(crate) fn find_failed_news(&self) -> Option<u64> {
        let has_failed = self.has_waking_news() && !self.news_is_due;
        has_failed.then_some(self.news_failed_seq)
    }

    pub(crate) fn has_an_order(&self) -> bool {
        self.prompts.iter().any(|prompted| prompted.order.is_some())
    }

    /// What a step of this moment may be about: everything that the assistant may have read
    /// since the turn began, even if nobody has confirmed it or it has failed since.
    pub(crate) fn find_origin(&self) -> Origin {
        let mut origin = self.failed.clone();
        let sent = self.prompts.iter().chain(&self.unawaited);
        for prompted in sent.filter(|it| !it.was_done_before) {
            origin.join(&prompted.find_origin());
        }
        origin
    }

    /// The part of it that can ask for a step. An order that is not confirmed cannot, unless
    /// nothing else can have begun the turn.
    pub(crate) fn find_known_origin(&self) -> Origin {
        let is_beginning_known = self.prompts.iter().any(|prompted| prompted.is_taken_in);
        let mut origin = self.stopped.clone();
        let sent = self.prompts.iter().chain(&self.unawaited);
        for prompted in sent.filter(|it| !it.was_done_before) {
            if prompted.accepted || !is_beginning_known {
                origin.join(&prompted.find_origin());
            }
        }
        origin
    }

    /// Whether the running turn has read an attempt that is over already. Nobody else waits for it,
    /// but the assistant can still act on it.
    pub(crate) fn has_read(&self, utt: UttId, attempts: &Attempts) -> bool {
        self.agent == AgentState::Running && attempts.may_be_for(&self.failed, utt)
    }

    /// The person knows where everything stands.
    pub(crate) fn note_all_reported(&mut self) {
        self.unreported.clear();
        self.quietly_done = Origin::default();
    }

    /// Nobody is reminded of it any more. The assistant still knows that it owes a report.
    fn stop_reminding(&mut self) {
        self.quietly_done = self.find_unreported_origin();
        self.unreported.clear();
    }

    /// The turn is over, and with it what only this turn still had in mind.
    fn forget_what_was_read(&mut self) {
        self.failed = Origin::default();
        self.stopped = Origin::default();
        self.unawaited.retain(|it| !it.is_done);
    }

    /// Takes back news that is over, unless the assistant has it already.
    pub(crate) fn withdraw_news(&mut self, is_over: impl Fn(&News) -> bool) {
        for prompted in self
            .prompts
            .iter_mut()
            .filter(|prompted| !prompted.accepted)
        {
            prompted.news.retain(|item| !is_over(&item.news));
        }
        self.unsent_news.retain(|item| !is_over(&item.news));
        self.news_is_due &= self.has_waking_news();
    }
}

impl Machine {
    /// What workers brought back counts as told once the turn that was about it is over. A turn
    /// that fails, or dies with GRUVE, may have come to nothing.
    pub(crate) fn owes_results(&self) -> bool {
        let is_result =
            |item: &Untold| matches!(item.news, News::Worker { .. } | News::LostInRestart { .. });
        let unfinished = self.turn.prompts.iter().filter(|it| !it.is_done);
        let mut news = unfinished
            .flat_map(|prompted| &prompted.news)
            .chain(&self.turn.unsent_news);
        news.any(is_result)
    }

    /// After every event. The journal would not know it otherwise.
    pub(crate) fn publish_that_results_are_told(&mut self) {
        let owes_results = self.owes_results();
        if std::mem::replace(&mut self.turn.owes_results, owes_results) && !owes_results {
            self.emit(Event::ResultsTold);
        }
    }

    pub(crate) fn answer(&mut self, call: &CallId, text: impl Into<String>, error: bool) {
        self.act(Effect::AnswerTool {
            call: call.clone(),
            text: text.into(),
            error,
        });
    }

    /// The person knows where things stand, so nobody has to remind the assistant. A reminder
    /// that is on its way has nothing left to say, so nobody waits for it either.
    pub(crate) fn note_answered(&mut self) {
        let is_beginning_known = self.turn.prompts.iter().any(|it| it.is_taken_in);
        for prompted in &mut self.turn.prompts {
            prompted.is_answered |= prompted.accepted || !is_beginning_known;
        }
        let mut answered = self.turn.find_origin();
        answered.retain(|prompt| !self.is_result_to_come(prompt));
        self.turn.owes_words.remove(&answered);
        self.turn.note_all_reported();
        self.withdraw_reminder();
    }

    /// Somebody stopped it, and its turn was over by then. Whoever did that needs no reminder of
    /// it, but may need one of another order.
    fn note_stopped(&mut self, prompt: PromptId) {
        let unreported = &mut self.turn.unreported;
        if let Some(place) = unreported.iter().position(|it| it.prompt == prompt) {
            // The assistant still knows that it owes a report.
            let stopped = unreported.remove(place);
            self.turn.quietly_done.join(&stopped.origin);
            if self.turn.unreported.is_empty() {
                self.withdraw_reminder();
            }
        }
    }

    /// An order does not have to share its time with a reminder that is over.
    fn await_next_turn(&mut self) {
        let mut prompts = self.turn.prompts.iter();
        let next = prompts.find(|prompted| prompted.accepted && prompted.is_awaited());
        if let Some(prompt) = next.map(|prompted| prompted.prompt) {
            self.await_turn_of(prompt);
        }
    }

    fn withdraw_reminder(&mut self) {
        // The assistant may have it already. Then its turn still comes, but nobody waits for that.
        let mut is_over = false;
        for prompted in &mut self.turn.prompts {
            let was_awaited = prompted.accepted && prompted.is_awaited();
            prompted.news.retain(|item| item.news != News::Unreported);
            is_over |= was_awaited && !prompted.is_awaited();
        }
        if is_over && self.turn.agent == AgentState::Asked {
            self.await_next_turn();
        }
        self.turn.withdraw_news(|news| *news == News::Unreported);
        let is_pointless = |prompted: &Prompted| !prompted.accepted && !prompted.is_still_needed();
        let prompts = std::mem::take(&mut self.turn.prompts);
        let (pointless, others): (Vec<_>, _) = prompts.into_iter().partition(is_pointless);
        self.turn.prompts = others;
        for prompted in pointless {
            self.clear_timer(Timer::Accept(prompted.prompt));
            self.turn.unawaited.push(prompted);
        }
    }

    // Starting the assistant

    pub(crate) fn wake_agent(&mut self) {
        self.row("T1");
        self.turn.agent = AgentState::Starting;
        self.act(Effect::StartAgent);
        self.start_timer(Timer::Start, self.limits.start);
        self.run.active_ms = self.now_ms;
        self.start_ticking();
        self.notify("Waking the assistant up.");
    }

    pub(crate) fn agent_is_up(&mut self) {
        if !matches!(self.turn.agent, AgentState::Down | AgentState::Starting) {
            return;
        }

        self.row("T2");
        self.clear_timer(Timer::Start);
        let is_awaited = self.turn.agent == AgentState::Starting;
        self.turn.agent = AgentState::Idle;
        self.note_activity();
        // Otherwise it is opened before the next order goes out.
        if is_awaited && self.turn.fresh == Fresh::Wanted {
            self.open_fresh_conversation();
        } else if is_awaited && let Some(request) = self.turn.compact_seq {
            self.act(Effect::Compact { request });
        }
    }

    /// Nothing that waits for the assistant can go. It is kept, not retried by itself.
    pub(crate) fn give_up_waiting(&mut self, problem: Problem, what_happened: &str) {
        let mut is_anything_kept = self.keep_waiting_orders(problem);
        if self.turn.news_is_due {
            self.turn.news_is_due = false;
            self.turn.news_failed_seq = self.seq;
            is_anything_kept = true;
        }

        // "Try again" would send something older when nothing has failed now.
        let (what_follows, hint) = match is_anything_kept {
            true => ("Nothing was sent.", Some(TRY_AGAIN)),
            false => ("The next order tries again.", None),
        };
        let text = format!("{what_happened} {what_follows}");
        self.complain(Cue::ErrorEngine, problem, text, hint);
    }

    pub(crate) fn agent_did_not_start(&mut self, problem: Problem) {
        self.forget_compaction();
        self.row("T3");
        self.clear_timer(Timer::Start);
        self.turn.agent = AgentState::Down;
        self.give_up_waiting(problem, describe(problem));
    }

    // The turn

    /// The assistant did more than report. From now on nobody can say that nothing came of what
    /// it may have read, also of an order that has failed since.
    pub(crate) fn note_work(&mut self) {
        // Otherwise the turn may be that of any of these.
        let is_turn_known = |it: &Prompted| it.is_taken_in && !it.may_be_over;
        let may_be_theirs = !self.turn.prompts.iter().any(is_turn_known);
        for prompted in &mut self.turn.prompts {
            prompted.has_worked = true;
            // One that is not confirmed may have been read already.
            prompted.has_worked_early |= may_be_theirs || !prompted.accepted;
        }

        // What failed in this turn, and what the news of the turn is about.
        let mut earlier = self.turn.failed.clone();
        for prompted in &self.turn.prompts {
            earlier.join(&prompted.news_origin);
        }
        let attempts = &self.attempts;
        for open in &mut self.utterances.open {
            open.resend |= attempts.may_be_for(&earlier, open.utt);
        }
        let mut changed = Vec::new();
        for kept in &mut self.utterances.kept {
            let utt = kept.utterance.utt;
            if let KeptWhy::NotSent(problem) = kept.why
                && attempts.may_be_for(&earlier, utt)
            {
                kept.why = KeptWhy::MayHaveRun(problem);
                changed.push((utt, Rest::Kept(kept.why)));
            }
        }
        for (utt, rest) in changed {
            self.emit(Event::UttRest { utt, rest });
        }
    }

    pub(crate) fn stop_awaiting_a_turn(&mut self) {
        let prompts: Vec<_> = self.turn.prompts.iter().map(|it| it.prompt).collect();
        for prompt in prompts {
            self.clear_timer(Timer::First(prompt));
        }
    }

    /// What was done between the confirmation of an order and its own turn was for something else.
    /// Only a worker that is still busy may have been sent for it.
    fn begin_with_waiting_prompts(&mut self, is_announced: bool) {
        // Whoever reads a reminder now also thinks of what has ended since it was sent.
        let unreported = self.turn.find_unreported_origin();
        let is_reminder = |item: &Untold| item.news == News::Unreported;
        for prompted in &mut self.turn.prompts {
            if prompted.news.iter().any(is_reminder) {
                prompted.news_origin.join(&unreported);
            }
        }

        let mut is_begun = false;
        for prompted in &mut self.turn.prompts {
            prompted.was_done_before = prompted.is_done;
            // Whether the turn also reads the ones behind it is only known from their own results.
            prompted.is_taken_in = prompted.accepted && !prompted.is_done && !is_begun;
            is_begun |= prompted.is_taken_in;
            prompted.is_waiting = prompted.accepted && !prompted.is_done && !prompted.is_taken_in;
            prompted.is_answered &= prompted.is_done;
            prompted.heard_failure.take_if(|_| !prompted.is_done);
            // A late call of the turn before can look like the beginning of this one.
            prompted.has_worked &= !prompted.is_taken_in
                || !is_announced
                || prompted.has_worked_early
                || self
                    .workers
                    .iter()
                    .any(|worker| worker.find_origin().has(prompted.prompt));
        }

        for prompted in &mut self.turn.prompts {
            prompted.may_be_running = !is_begun && !prompted.accepted;
        }
        let mut begun = self.turn.prompts.iter().filter(|it| it.is_taken_in);
        self.turn.is_doubtful = begun.any(|it| it.may_be_over);
        let next = self.turn.prompts.iter_mut().find(|it| it.is_waiting);
        if let Some(next) = next.filter(|_| self.turn.is_doubtful) {
            next.may_be_running = true;
        }

        let sent = self.turn.prompts.iter().filter(|it| !it.is_done);
        let sent = sent.chain(&self.turn.unawaited).filter(|_| !is_begun);
        self.turn.may_have_begun = sent.map(|prompted| prompted.prompt).collect();

        // A report about the order before may have closed the run in the meantime.
        let Some(first) = self.turn.prompts.iter().find(|it| it.is_taken_in) else {
            return;
        };
        let has_an_order = first.order.is_some();
        if first.is_still_needed() {
            self.open_run();
        }
        if let Some(order) = self.turn.order.as_mut().filter(|_| has_an_order) {
            order.is_acknowledged = false;
        }
    }

    fn begin_turn(&mut self, is_announced: bool) {
        self.row("T5");
        self.turn.agent = AgentState::Running;
        self.turn.shells.clear();
        if !std::mem::take(&mut self.turn.keeps_calls) {
            self.turn.calls.clear();
        }
        self.turn.is_announced = is_announced;
        self.turn.receipt_call = None;
        self.turn.is_retry_heard = false;
        self.turn.silence = Silence::NotNoticed;
        if let Some(order) = &mut self.turn.order {
            order.heard.clear();
        }

        self.turn.is_failure_heard = false;
        self.stop_awaiting_a_turn();
        self.begin_with_waiting_prompts(is_announced);

        self.start_timer(Timer::Silent, self.limits.silent);
        self.run.active_ms = self.now_ms;
        self.start_ticking();
    }

    fn begin_turn_if_asked(&mut self, is_announced: bool) {
        let can_begin = matches!(self.turn.agent, AgentState::Idle | AgentState::Asked);
        if can_begin && !self.turn.prompts.is_empty() {
            self.begin_turn(is_announced);
        }
    }

    pub(crate) fn turn_started(&mut self) {
        if self.turn.background
            && self.turn.agent == AgentState::Idle
            && self.turn.prompts.is_empty()
        {
            // An order that was answered meanwhile can have closed the run.
            self.open_run();
            self.begin_turn(true);
        } else {
            self.begin_turn_if_asked(true);
        }
    }

    /// Whether something that the assistant does now belongs to a turn that still counts.
    pub(crate) fn is_in_turn(&mut self) -> bool {
        self.begin_turn_if_asked(false);
        self.turn.agent == AgentState::Running
    }

    /// Each call is handled once.
    pub(crate) fn admit_call(&mut self, call: &CallId) -> bool {
        if self.turn.keeps_calls && self.turn.calls.contains(call) {
            // It comes twice, so it says nothing about a new turn.
            return false;
        }
        if !self.is_in_turn() {
            self.answer(call, "This turn was stopped. End your turn.", true);
            return false;
        }
        if self.turn.calls.contains(call) {
            return false;
        }

        self.turn.calls.push(call.clone());
        self.note_activity();
        true
    }

    pub(crate) fn shell_started(&mut self, call: &CallId) {
        if self.is_in_turn() {
            // Even an interrupted command may already have changed the desktop.
            self.note_work();
            self.turn.shells.entry(call.clone()).or_insert(self.now_ms);
            self.agent_is_alive();
        }
    }

    pub(crate) fn shell_ended(&mut self, call: &CallId) {
        if self.turn.shells.remove(call).is_some() {
            self.agent_is_alive();
        }
    }

    pub(crate) fn agent_is_alive(&mut self) {
        if self.turn.agent != AgentState::Running {
            return;
        }

        // A question that was asked later, for another reason, shows the same.
        let answers_a_probe = self.cause.is_some();
        if answers_a_probe && self.cause < self.turn.silence_probe {
            return;
        }

        if !answers_a_probe {
            self.row("T7");
            self.turn.silence = Silence::NotNoticed;
            self.note_activity();
            self.start_timer(Timer::Silent, self.limits.silent);
        } else if self.turn.silence == Silence::Asked {
            self.turn.silence = Silence::Answered;
            self.start_timer(Timer::Silent, self.limits.silent);
        }
    }

    /// `report` was seen in the stream. Its receipt is played at once, because the call itself
    /// can take a moment longer.
    pub(crate) fn report_seen(&mut self, call: &CallId, report: &Report) {
        self.begin_turn_if_asked(false);
        let is_new = self.turn.agent == AgentState::Running && !self.turn.calls.contains(call);
        if report.state != State::Received || !is_new {
            return;
        }

        self.row("T8");
        self.note_activity();
        self.play_receipt();
        self.turn.receipt_call = Some(call.clone());
    }

    /// Once per order, however often the assistant repeats it.
    pub(crate) fn play_receipt(&mut self) {
        if let Some(order) = &mut self.turn.order {
            order.is_acknowledged = true;
        }

        // It is for the order that began the turn, and after that for one that joined it. A turn
        // that began with news needs no receipt of its own, so there it is for the order behind.
        let began_with_an_order = |it: &Prompted| it.is_taken_in && it.order.is_some();
        let can_be_waiting = !self.turn.prompts.iter().any(began_with_an_order);
        // Nothing was confirmed when the turn began, so it can only be about one of these.
        let is_beginning_known = self.turn.prompts.iter().any(|it| it.is_taken_in);
        let mut prompts = self.turn.prompts.iter_mut();
        let next = prompts.find(|it| {
            let has_come = can_be_waiting || !it.is_waiting;
            let is_there = it.accepted || !is_beginning_known;
            let is_in_turn = is_there && has_come && !it.was_done_before;
            it.order.is_some() && is_in_turn && !it.is_receipt_played
        });
        if let Some(received) = next {
            received.is_receipt_played = true;
            self.play(Cue::Say(State::Received));
        }
    }

    pub(crate) fn agent_retries(&mut self, delay_ms: u64, out_of_usage: bool) {
        if self.turn.agent != AgentState::Running {
            return;
        }

        if out_of_usage || u128::from(delay_ms) > self.limits.long_retry.as_millis() {
            self.row("T14");
            self.act(Effect::AbortRetry);
        } else if !self.turn.is_retry_heard {
            self.row("T15");
            self.turn.is_retry_heard = true;
            self.play(Cue::Working);
        }
    }

    pub(crate) fn turn_did_not_start(&mut self) {
        self.row("T6");
        let is_missed = |prompted: &Prompted| prompted.accepted && prompted.is_awaited();
        if self.turn.prompts.iter().any(is_missed) {
            return self.give_up_turn();
        }

        // Nobody waited for this turn, but it can still come. An order that is on its way gets its
        // own.
        let prompts = std::mem::take(&mut self.turn.prompts);
        if prompts.iter().any(Prompted::is_awaited) {
            let is_late = |it: &Prompted| it.accepted && !it.is_done;
            let (late, others): (Vec<_>, _) = prompts.into_iter().partition(is_late);
            self.turn.prompts = others;
            self.turn.unawaited.extend(late);
        } else {
            self.stop_agent();
            let (accepted, unconfirmed): (Vec<_>, _) =
                prompts.into_iter().partition(|prompted| prompted.accepted);
            self.turn.prompts = accepted;
            for prompted in unconfirmed.into_iter().filter(Prompted::is_still_needed) {
                self.leave_unconfirmed(prompted);
            }
        }
        self.conclude();
    }

    pub(crate) fn turn_went_silent(&mut self) {
        self.row("T20");
        const MAX_QUIET_SHELL_MS: u64 = 30 * 60 * 1000;
        let waiting_for_shell = self
            .turn
            .shells
            .values()
            .any(|started| self.now_ms.saturating_sub(*started) < MAX_QUIET_SHELL_MS);
        match self.turn.silence {
            Silence::Asked => self.agent_is_down(Problem::Agent),
            Silence::Answered if !waiting_for_shell => self.give_up_turn(),
            Silence::NotNoticed | Silence::Answered => {
                self.turn.silence = Silence::Asked;
                self.turn.silence_probe = Some(self.seq);
                self.act(Effect::ProbeAgent);
                self.start_timer(Timer::Silent, self.limits.probe);
            }
        }
    }

    /// The person was told, so what the turn already has done needs no report. An earlier turn has
    /// nothing to do with it.
    fn note_failure_heard(&mut self, problem: Problem) {
        let is_running = self.turn.agent == AgentState::Running;
        let was_over = |it: &Prompted| match is_running {
            true => it.was_done_before,
            false => it.is_done,
        };
        for prompted in &mut self.turn.prompts {
            if prompted.accepted && !was_over(prompted) {
                prompted.heard_failure = Some(problem);
                if self
                    .turn
                    .unreported
                    .iter()
                    .any(|it| it.prompt == prompted.prompt)
                {
                    self.turn.quietly_done.join(&prompted.find_origin());
                }
                let is_other = |missing: &Unreported| missing.prompt != prompted.prompt;
                self.turn.unreported.retain(is_other);
            }
        }
    }

    /// Nobody can be reminded now. The reminder goes with the next prompt.
    fn keep_reminder(&mut self) -> bool {
        let is_needed = !self.turn.unreported.is_empty() && !self.turn.is_reminder_unsent();
        if is_needed {
            let reminder = Untold {
                news: News::Unreported,
                origin: self.turn.find_unreported_origin(),
                wakes: true,
                carried_by: None,
            };
            self.keep_news(vec![reminder], None);
        }
        is_needed
    }

    /// Stopping the assistant also ends what is on its way to it. Nobody knows whether that
    /// arrived, and an answer to it that still comes would be about the stop.
    fn give_up_turn(&mut self) {
        let is_missed = self.turn.prompts.is_empty()
            || self.turn.is_awaiting_a_prompt()
            || !self.turn.unreported.is_empty();
        if is_missed {
            self.note_failure_heard(Problem::Timeout);
        }

        let prompts = self.leave_turn(|_| true);
        self.stop_agent();
        let (accepted, unconfirmed): (Vec<_>, _) =
            prompts.into_iter().partition(|prompted| prompted.accepted);
        let mut is_kept = self.fail_prompts(accepted, Problem::Timeout);
        for prompted in unconfirmed.into_iter().filter(Prompted::is_still_needed) {
            is_kept |= !prompted.is_given_up;
            self.leave_unconfirmed(prompted);
        }
        is_kept |= self.keep_reminder();
        if is_missed {
            self.complain_not_sent(Problem::Timeout, is_kept);
        }
    }

    /// Nothing that was sent goes on, so whatever is still answered is about the end of it.
    pub(crate) fn expect_nothing_more(&mut self) {
        self.turn.unawaited.clear();
        self.attempts.expect_no_results();
    }

    /// This also empties the queue of the assistant's program, so nothing is on its way any more.
    pub(crate) fn stop_agent(&mut self) {
        self.expect_nothing_more();
        self.act(Effect::StopAgent);
    }

    /// Ends the turn at once, and returns the prompts that end with it.
    pub(crate) fn leave_turn(&mut self, ends: impl Fn(&Prompted) -> bool) -> Vec<Prompted> {
        self.clear_timer(Timer::Silent);
        self.stop_awaiting_a_turn();
        self.turn.agent = AgentState::Idle;
        self.turn.forget_what_was_read();
        self.forget_asks_of_assistant();

        let prompts = std::mem::take(&mut self.turn.prompts);
        let (ended, later) = prompts.into_iter().partition(|item| ends(item));
        self.turn.prompts = later;
        ended
    }

    /// One failure often reaches several prompts and the turn itself. It is heard once, unless
    /// it is another problem or reaches a prompt that was accepted since.
    fn fail_in_turn(&mut self, failed: Vec<Prompted>, problem: Problem) {
        let is_new = failed.iter().any(|it| it.heard_failure != Some(problem));
        let is_kept = self.fail_prompts(failed, problem);
        if is_new || !self.turn.is_failure_heard {
            self.turn.is_failure_heard = true;
            self.note_failure_heard(problem);
            self.complain_not_sent(problem, is_kept);
        }
    }

    /// Whether the person knows where things stand, or will learn it without another reminder. One
    /// that failed is only sent again by itself when something new is missing.
    fn is_settled(&self, over: &[Prompted]) -> bool {
        let unreported = &self.turn.unreported;
        let is_new = |it: &Prompted| self.turn.is_unreported(it.prompt);
        unreported.is_empty()
            || self.turn.news_is_due
            || (self.turn.is_reminder_unsent() && !over.iter().any(is_new))
    }

    /// Whether something else will bring the assistant back to it: a worker's result, or the
    /// person's word for a worker. The report is due then.
    fn is_work_going_on(&self) -> bool {
        let mut unsent = self.turn.unsent_news.iter();
        self.turn.background
            || self.is_a_worker_running()
            || self.asks.is_a_worker_asking()
            || self.turn.news_is_due
                && unsent.any(|item| item.wakes && item.news != News::Unreported)
    }

    /// Whether a worker is busy with this, or the assistant has not read yet what came of it.
    fn is_result_to_come(&self, prompt: PromptId) -> bool {
        let mut is_wanted = Origin::default();
        is_wanted.add(prompt, Bond::Plain);
        let sent = self.turn.prompts.iter();
        let unread = sent.filter(|it| !it.is_taken_in && !it.is_done);
        let mut news = self
            .turn
            .unsent_news
            .iter()
            .chain(unread.flat_map(|it| &it.news));
        self.list_running_origins()
            .any(|it| it.is_about(&is_wanted))
            || news.any(|it| it.is_result() && it.origin.is_about(&is_wanted))
    }

    /// One reminder is about everything, so there is never a second beside it.
    fn tell_unreported(&mut self) {
        let origin = self.turn.find_unreported_origin();
        let is_on_its_way = |it: &&mut Prompted| !it.accepted && !it.is_given_up;
        for prompted in self.turn.prompts.iter_mut().filter(is_on_its_way) {
            let mut news = prompted.news.iter_mut();
            if let Some(reminder) = news.find(|item| item.news == News::Unreported) {
                reminder.origin.join(&origin);
                prompted.news_origin.join(&origin);
                return;
            }
        }

        self.turn.withdraw_news(|news| *news == News::Unreported);
        self.tell(News::Unreported, &origin);
    }

    fn conclude(&mut self) {
        let over = self.leave_turn(|prompted| prompted.accepted);
        let was_reminded = over.last().is_some_and(Prompted::is_reminder);

        if self.is_settled(&over) {
            self.row("T16");
        } else if !was_reminded {
            self.row("T17");
            self.tell_unreported();
        } else {
            self.row("T18");
            self.turn.stop_reminding();
            self.hold(Some(Report {
                state: State::NeedsInput,
                note: self.turn.last_words.clone(),
            }));
            self.play(Cue::Attention);
            self.notify("The assistant stopped without saying where things stand.");
        }
    }

    /// An order that arrived in the middle of a turn was either read by it, and is reported as
    /// done in a moment, or it begins a turn of its own. Until then nothing is concluded.
    fn look_for_another_turn(&mut self) {
        let next = self
            .turn
            .prompts
            .iter()
            .find(|prompted| prompted.accepted && !prompted.is_done)
            .map(|prompted| prompted.prompt);
        match next {
            Some(prompt) => self.await_turn_of(prompt),
            None => self.conclude(),
        }
    }

    fn finish_prompt(&mut self, prompt: PromptId) {
        let Some(prompted) = self.find_prompt(prompt) else {
            return;
        };
        prompted.is_done = true;
        // A reminder is about earlier ones, and those are still on the list.
        let can_be_reported = prompted.is_still_needed() && !prompted.is_reminder();
        let is_unreported = can_be_reported && !prompted.is_answered;
        let needs_a_report = is_unreported && prompted.heard_failure.is_none();
        let order = prompted.order;
        let origin = prompted.find_origin();
        let was_reminded = prompted.is_reminder();
        let is_work_going_on = self.is_work_going_on();
        if is_work_going_on && was_reminded {
            self.turn.unreported.clear();
        }
        // Then something like "I am looking into it" was all that they have heard.
        let mut is_answer_to_come = self.is_result_to_come(prompt);
        if needs_a_report && !is_work_going_on {
            self.turn.unreported.push(Unreported { prompt, origin });
        } else if is_unreported {
            self.turn.quietly_done.join(&origin);
            is_answer_to_come = true;
        }
        let ordered = order.and_then(|utt| self.utterances.find_open(utt));
        if is_answer_to_come && ordered.is_some_and(|it| it.words == Words::Required) {
            self.turn.owes_words.add(prompt, Bond::Plain);
        }
        if let Some(utt) = order {
            self.row("U25");
            self.finish(utt);
        }
    }

    /// The turn that read it may still go on with it.
    fn finish_unawaited(&mut self, prompt: PromptId, aborted: bool) {
        let goes_on = self.turn.agent == AgentState::Running && !aborted;
        for it in &mut self.turn.unawaited {
            it.is_done |= it.prompt == prompt;
        }
        self.turn
            .unawaited
            .retain(|it| it.prompt != prompt || (goes_on && it.accepted));
    }

    pub(crate) fn prompt_done(&mut self, prompt: PromptId, error: Option<Problem>, aborted: bool) {
        // Whoever stopped it needs no reminder, and wants nothing more done.
        if aborted {
            self.note_stopped(prompt);
        }
        if let Some(utt) = self.attempts.take_result(prompt).filter(|_| aborted) {
            self.take_permission_from(utt);
        }
        let Some(prompted) = self.find_prompt(prompt) else {
            self.finish_unawaited(prompt, aborted);
            return;
        };
        if !prompted.accepted || prompted.is_done {
            return;
        }
        let order = prompted.order;

        if let Some(problem) = error.filter(|_| !aborted) {
            // Between two turns nobody has it in mind any more.
            let is_read = self.turn.agent == AgentState::Running;
            let failed: Vec<_> = self.take_prompt(prompt).into_iter().collect();
            for prompted in failed.iter().filter(|_| is_read) {
                self.turn.failed.join(&prompted.find_origin());
            }
            self.fail_in_turn(failed, problem);
        } else if aborted {
            let stopped = self.take_prompt(prompt).filter(|it| it.order.is_some());
            if let Some(stopped) = stopped.filter(|_| self.turn.agent == AgentState::Running) {
                self.turn.stopped.join_weakly(&stopped.find_origin());
            }
            if let Some(utt) = order {
                self.row("U27");
                self.finish(utt);
                self.take_permission_from(utt);
            }
        } else {
            self.finish_prompt(prompt);
        }

        self.clear_timer(Timer::First(prompt));
        if self.turn.agent == AgentState::Asked {
            self.look_for_another_turn();
        }
    }

    /// The prompt arrived. If the running turn can only have been its own, there is no doubt left
    /// about whose it is.
    pub(crate) fn settle_whose_turn_it_is(&mut self, accepted: PromptId) {
        let is_its_own = self.turn.agent == AgentState::Running
            && self.turn.is_announced
            && self.turn.may_have_begun.iter().eq([&accepted]);
        if is_its_own && let Some(prompted) = self.find_prompt(accepted) {
            prompted.is_taken_in = true;
            prompted.may_be_running = false;
        }
    }

    /// The prompt never arrived. If the running turn can only have been its own, there is no such
    /// turn, and the next sign of the assistant is about something else.
    pub(crate) fn begin_nothing_with(&mut self, refused: PromptId) {
        let mut sent = self.turn.prompts.iter().chain(&self.turn.unawaited);
        if sent.any(|it| it.prompt == refused) {
            // It did arrive, whatever is said about it now.
            return;
        }
        let was_possible = self.turn.may_have_begun.remove(&refused);
        let is_nobodys = was_possible && self.turn.may_have_begun.is_empty();
        if is_nobodys && self.turn.agent == AgentState::Running {
            self.clear_timer(Timer::Silent);
            self.turn.keeps_calls = true;
            self.turn.forget_what_was_read();
            self.forget_asks_of_assistant();
            self.look_for_another_turn();
        }
    }

    /// What the turn had from its beginning is over with it, even if nobody says so.
    fn finish_orders_of_turn(&mut self) {
        let prompts = self.turn.prompts.iter();
        let finished = prompts.filter(|it| it.is_taken_in && !it.is_done);
        let finished: Vec<_> = finished.map(|prompted| prompted.prompt).collect();
        for prompt in finished {
            self.attempts.expect_result(prompt);
            self.finish_prompt(prompt);
        }
    }

    pub(crate) fn turn_ended(&mut self, text: &str, error: Option<Problem>) {
        if self.turn.agent != AgentState::Running {
            return;
        }
        self.clear_timer(Timer::Silent);
        self.turn.last_words = text.trim().to_owned();
        for prompted in &mut self.turn.prompts {
            prompted.may_be_over |= std::mem::take(&mut prompted.may_be_running);
        }

        if let Some(problem) = error {
            let prompts = std::mem::take(&mut self.turn.prompts);
            let (mut failed, later): (Vec<_>, _) =
                prompts.into_iter().partition(|item| item.is_taken_in);
            self.turn.prompts = later;
            // The turn may have been that of something older, which nobody waited for any more. Then
            // the assistant still has these.
            let may_be_older = self.turn.unawaited.iter().any(|it| it.accepted);
            if may_be_older {
                for prompted in &mut failed {
                    prompted.has_worked = true;
                }
                let sent = failed.iter().filter(|it| !it.is_done);
                self.turn.unawaited.extend(sent.cloned());
            }
            // An earlier turn may have read it already. Then this failure was not its own, and its
            // result can still say that somebody stopped it.
            let is_unclear = |it: &&Prompted| !it.is_done && it.has_worked_early;
            for prompted in failed.iter().filter(is_unclear) {
                self.attempts.expect_result(prompted.prompt);
            }
            self.fail_in_turn(failed, problem);
        }
        self.turn.forget_what_was_read();
        self.forget_asks_of_assistant();
        self.finish_orders_of_turn();
        self.look_for_another_turn();
    }

    pub(crate) fn agent_is_down(&mut self, problem: Problem) {
        self.turn.background = false;
        self.forget_compaction();
        match self.turn.agent {
            AgentState::Down => return,
            AgentState::Starting => return self.agent_did_not_start(problem),
            _ if self.turn.fresh == Fresh::Opening => return self.fresh_conversation_failed(),
            _ => {}
        }

        self.row("T21");
        self.expect_nothing_more();
        // The next program can number its calls the same way.
        self.turn.calls.clear();
        self.turn.keeps_calls = false;
        self.note_failure_heard(problem);
        let lost = self.leave_turn(|_| true);
        self.turn.agent = AgentState::Down;
        let is_kept = self.fail_prompts(lost, problem);
        let (what_follows, hint) = match self.keep_reminder() || is_kept {
            true => ("It is kept.", Some(TRY_AGAIN)),
            false => ("It starts again with the next order.", None),
        };
        let text = format!("{} {what_follows}", describe(problem));
        self.complain(Cue::ErrorEngine, problem, text, hint);
    }
}
