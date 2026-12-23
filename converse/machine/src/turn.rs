//! The assistant: whether its program runs, and how its turn begins and ends.
//!
//! A turn is only over for GRUVE when the person learned where things stand. If the assistant
//! forgets that, it is reminded once.

use gruve_events::{
    CallId, Cue, Effect, News, Problem, PromptId, Report, State, Timer, UttId, Window, Words,
};

use crate::Machine;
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

/// The newest order that the assistant has. Steps, sounds and spoken words are measured
/// against it, also in later turns about its workers.
#[derive(Debug)]
pub(crate) struct CurrentOrder {
    pub(crate) utt: UttId,
    pub(crate) words: Words,
    /// When the person last asked for it, or allowed a step of it.
    pub(crate) renewed_ms: u64,
    /// Any report has come since.
    pub(crate) is_acknowledged: bool,
    /// `say.received` has been played for it.
    pub(crate) is_receipt_played: bool,
    pub(crate) is_spoken: bool,
    /// The assistant was told once that a sound is not enough.
    pub(crate) is_reminded_to_speak: bool,
    /// Reports that were already heard for it in this turn.
    pub(crate) heard: Vec<State>,
}

#[derive(Debug, Default)]
pub(crate) struct Turn {
    pub(crate) agent: AgentState,
    pub(crate) fresh: Fresh,
    /// Opening a fresh conversation has failed once.
    pub(crate) fresh_failed: bool,
    /// The event for which it was last asked to open.
    pub(crate) fresh_seq: Option<u64>,
    pub(crate) prompts: Vec<Prompted>,
    pub(crate) order: Option<CurrentOrder>,

    /// News the assistant is woken for.
    pub(crate) unsent_news: Vec<News>,
    /// There is something in it that has not been tried yet.
    pub(crate) news_is_due: bool,
    pub(crate) news_failed_seq: u64,
    /// News that travels with the next order and wakes nobody.
    pub(crate) quiet_news: Vec<News>,

    /// Calls of this turn that have been handled.
    calls: Vec<CallId>,
    /// The `report` call whose receipt was played before the call itself arrived.
    pub(crate) receipt_call: Option<CallId>,
    /// The soft sound for a waiting provider was played in this turn.
    is_retry_heard: bool,
    silence: Silence,
    /// The failure of this turn has been heard.
    pub(crate) is_failure_heard: bool,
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

    /// When sending news failed last, if that news is still unsent.
    pub(crate) fn find_failed_news(&self) -> Option<u64> {
        let has_failed = !self.unsent_news.is_empty() && !self.news_is_due;
        has_failed.then_some(self.news_failed_seq)
    }

    /// Whether the newest order came with a prompt that this turn works on.
    pub(crate) fn began_with_current_order(&self) -> bool {
        self.order.as_ref().is_some_and(|order| {
            self.prompts
                .iter()
                .any(|prompted| prompted.order == Some(order.utt))
        })
    }

    /// The order that work and questions of this moment surely belong to: the turn began with it
    /// alone, and knows no other. News that it began with can be about an earlier order.
    pub(crate) fn find_certain_order(&self) -> Option<UttId> {
        let mut known = self
            .prompts
            .iter()
            .filter(|prompted| prompted.is_known())
            .filter(|prompted| prompted.order.is_some() || prompted.is_taken_in);
        match (known.next(), known.next()) {
            (Some(only), None) if only.is_taken_in && only.news.is_empty() => only.order,
            _ => None,
        }
    }

    /// Whether the turn may be about an order. One that is not accepted has not reached a turn
    /// that began with something else.
    pub(crate) fn has_an_order(&self) -> bool {
        let is_beginning_known = self.prompts.iter().any(|prompted| prompted.is_taken_in);
        self.prompts
            .iter()
            .filter(|prompted| prompted.is_known() || !is_beginning_known)
            .any(|prompted| prompted.order.is_some())
    }

    /// Takes back news that is over, unless the assistant has it already.
    pub(crate) fn withdraw_news(&mut self, is_over: impl Fn(&News) -> bool) {
        for prompted in self
            .prompts
            .iter_mut()
            .filter(|prompted| !prompted.accepted)
        {
            prompted.news.retain(|news| !is_over(news));
        }
        self.quiet_news.retain(|news| !is_over(news));
        self.unsent_news.retain(|news| !is_over(news));
        self.news_is_due &= !self.unsent_news.is_empty();
    }

    /// The person knows where things stand, so nobody has to remind the assistant.
    pub(crate) fn note_answered(&mut self) {
        self.withdraw_news(|news| *news == News::Unreported);
        for prompted in self.prompts.iter_mut().filter(|prompted| prompted.accepted) {
            prompted.is_answered = true;
        }
    }
}

impl Machine {
    pub(crate) fn answer(&mut self, call: &CallId, text: impl Into<String>, error: bool) {
        self.act(Effect::AnswerTool {
            call: call.clone(),
            text: text.into(),
            error,
        });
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
        self.turn.agent = AgentState::Idle;
        self.note_activity();
        if self.turn.fresh == Fresh::Wanted {
            self.open_fresh_conversation();
        }
    }

    /// Nothing that waits for the assistant can go. It is kept, not retried by itself.
    pub(crate) fn give_up_waiting(&mut self, problem: Problem) {
        self.keep_waiting_orders(problem);
        if self.turn.news_is_due {
            self.turn.news_is_due = false;
            self.turn.news_failed_seq = self.seq;
            self.open_window(Window::Short, None);
        }

        let text = format!("{} Nothing was sent.", describe(problem));
        self.complain(Cue::ErrorEngine, problem, text, Some(TRY_AGAIN));
    }

    pub(crate) fn agent_did_not_start(&mut self, problem: Problem) {
        self.row("T3");
        self.clear_timer(Timer::Start);
        self.turn.agent = AgentState::Down;
        self.give_up_waiting(problem);
    }

    // The turn

    pub(crate) fn turn_started(&mut self) {
        let can_begin = matches!(self.turn.agent, AgentState::Idle | AgentState::Asked);
        if can_begin && !self.turn.prompts.is_empty() {
            self.begin_turn();
        }
    }

    fn stop_awaiting_a_turn(&mut self) {
        let prompts: Vec<_> = self.turn.prompts.iter().map(|it| it.prompt).collect();
        for prompt in prompts {
            self.clear_timer(Timer::First(prompt));
        }
    }

    /// What was done and reported between the acceptance of an order and its own turn was about
    /// the order before it, and may even have closed the run. Only a worker that is still busy may
    /// have been sent for it, if its acceptance came late.
    fn begin_with_waiting_order(&mut self) {
        let is_new = |prompted: &&Prompted| prompted.accepted && !prompted.is_done;
        let new: Vec<_> = self.turn.prompts.iter().filter(is_new).collect();
        if new.is_empty() {
            return;
        }
        let orders: Vec<_> = new.iter().filter_map(|prompted| prompted.order).collect();

        self.open_run();
        for utt in orders {
            let is_busy = self.workers.iter().any(|worker| worker.may_work_for(utt));
            if let Some(utterance) = self.utterances.find_open(utt) {
                utterance.has_worked &= is_busy;
            }
        }
        if self.turn.began_with_current_order()
            && let Some(order) = &mut self.turn.order
        {
            order.is_acknowledged = false;
            order.is_spoken = false;
            order.is_reminded_to_speak = false;
        }
    }

    fn begin_turn(&mut self) {
        self.row("T5");
        self.turn.agent = AgentState::Running;
        self.turn.calls.clear();
        self.turn.receipt_call = None;
        self.turn.is_retry_heard = false;
        self.turn.silence = Silence::NotNoticed;
        if let Some(order) = &mut self.turn.order {
            order.heard.clear();
        }

        self.turn.is_failure_heard = false;
        self.stop_awaiting_a_turn();
        for prompted in &mut self.turn.prompts {
            prompted.is_taken_in = prompted.accepted && !prompted.is_done;
            prompted.is_answered &= prompted.is_done;
        }
        self.begin_with_waiting_order();

        self.start_timer(Timer::Silent, self.limits.silent);
        self.run.active_ms = self.now_ms;
        self.start_ticking();
    }

    /// Whether a tool call belongs to a turn that still counts. Each is handled once.
    pub(crate) fn admit_call(&mut self, call: &CallId) -> bool {
        self.turn_started();
        if self.turn.agent != AgentState::Running {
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
        self.turn_started();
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
        let Some(order) = &mut self.turn.order else {
            return;
        };

        order.is_acknowledged = true;
        if !order.is_receipt_played {
            order.is_receipt_played = true;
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
        self.give_up_turn();
    }

    pub(crate) fn turn_went_silent(&mut self) {
        self.row("T20");
        match self.turn.silence {
            Silence::NotNoticed => {
                self.turn.silence = Silence::Asked;
                self.turn.silence_probe = Some(self.seq);
                self.act(Effect::ProbeAgent);
                self.start_timer(Timer::Silent, self.limits.probe);
            }
            Silence::Asked => self.agent_is_down(Problem::Agent),
            Silence::Answered => self.give_up_turn(),
        }
    }

    fn give_up_turn(&mut self) {
        let accepted = self.leave_turn(|prompted| prompted.accepted);
        self.act(Effect::StopAgent);
        let is_kept = self.fail_prompts(accepted, Problem::Timeout);
        self.complain_not_sent(Problem::Timeout, is_kept);
    }

    /// Ends the turn at once, and returns the prompts that end with it.
    pub(crate) fn leave_turn(&mut self, ends: impl Fn(&Prompted) -> bool) -> Vec<Prompted> {
        self.clear_timer(Timer::Silent);
        self.stop_awaiting_a_turn();
        self.turn.agent = AgentState::Idle;

        let prompts = std::mem::take(&mut self.turn.prompts);
        let (ended, later) = prompts.into_iter().partition(|item| ends(item));
        self.turn.prompts = later;
        ended
    }

    /// One failure often reaches several prompts and the turn itself. It is heard once.
    fn fail_in_turn(&mut self, failed: Vec<Prompted>, problem: Problem) {
        let is_kept = self.fail_prompts(failed, problem);
        if !self.turn.is_failure_heard {
            self.turn.is_failure_heard = true;
            self.complain_not_sent(problem, is_kept);
        }
    }

    pub(crate) fn prompt_done(&mut self, prompt: PromptId, error: Option<Problem>, aborted: bool) {
        let Some(prompted) = self.find_prompt(prompt) else {
            return;
        };
        if !prompted.accepted || prompted.is_done {
            return;
        }
        let order = prompted.order;

        if let Some(problem) = error.filter(|_| !aborted) {
            let failed = self.take_prompt(prompt).into_iter().collect();
            self.fail_in_turn(failed, problem);
        } else if aborted {
            self.take_prompt(prompt);
            if let Some(utt) = order {
                self.row("U27");
                self.finish(utt);
                self.take_permission_from(utt, true);
            }
        } else {
            prompted.is_done = true;
            if let Some(utt) = order {
                self.row("U25");
                self.finish(utt);
            }
        }

        self.clear_timer(Timer::First(prompt));
        if self.turn.agent == AgentState::Asked {
            self.look_for_another_turn();
        }
    }

    pub(crate) fn turn_ended(&mut self, text: &str, error: Option<Problem>) {
        if self.turn.agent != AgentState::Running {
            return;
        }
        self.clear_timer(Timer::Silent);
        self.turn.last_words = text.trim().to_owned();

        if let Some(problem) = error {
            let prompts = std::mem::take(&mut self.turn.prompts);
            let (failed, later) = prompts.into_iter().partition(|item| item.is_taken_in);
            self.turn.prompts = later;
            self.fail_in_turn(failed, problem);
        }
        self.finish_orders_of_turn();
        self.look_for_another_turn();
    }

    /// What the turn had from its beginning is over with it, even if nobody says so.
    fn finish_orders_of_turn(&mut self) {
        let mut finished = Vec::new();
        for prompted in &mut self.turn.prompts {
            if prompted.is_taken_in && !prompted.is_done {
                prompted.is_done = true;
                finished.extend(prompted.order);
            }
        }
        for utt in finished {
            self.row("U25");
            self.finish(utt);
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

    /// Whether the person knows where things stand, or will learn it without a reminder. News
    /// that is about to be told begins another turn, which is as good as a running worker.
    fn is_settled(&self, over: &[Prompted]) -> bool {
        over.last().is_none_or(|newest| newest.is_answered)
            || self.turn.is_failure_heard
            || self.turn.news_is_due
            || self.is_speaking()
            || self.is_a_worker_running()
            || !self.asks.open.is_empty()
    }

    fn conclude(&mut self) {
        let over = self.leave_turn(|prompted| prompted.accepted);
        let was_reminded = over.last().is_some_and(Prompted::is_reminder);

        if self.is_settled(&over) {
            self.row("T16");
            self.resume_media();
        } else if !was_reminded {
            self.row("T17");
            self.tell(News::Unreported);
        } else {
            self.row("T18");
            self.hold(Some(Report {
                state: State::NeedsInput,
                note: self.turn.last_words.clone(),
            }));
            self.play(Cue::Attention);
            self.resume_media();
            self.notify("The assistant stopped without saying where things stand.");
        }
    }

    pub(crate) fn agent_is_down(&mut self, problem: Problem) {
        match self.turn.agent {
            AgentState::Down => return,
            AgentState::Starting => return self.agent_did_not_start(problem),
            _ if self.turn.fresh == Fresh::Opening => return self.fresh_conversation_failed(),
            _ => {}
        }

        self.row("T21");
        let lost = self.leave_turn(|_| true);
        self.turn.agent = AgentState::Down;
        self.fail_prompts(lost, problem);
        self.resume_media();

        let text = format!("{} It starts again with the next order.", describe(problem));
        self.complain(Cue::ErrorEngine, problem, text, None);
    }
}
