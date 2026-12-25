//! The assistant: whether its program runs, and how its turn begins and ends.
//!
//! A turn is only over for GRUVE when the person learned where things stand. If the assistant
//! forgets that, it is reminded once.

use gruve_events::{CallId, Cue, Effect, News, Problem, PromptId, Report, State, Timer};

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

/// The newest order that the assistant has. Its sounds are measured against it.
#[derive(Debug)]
pub(crate) struct CurrentOrder {
    /// The attempt that was accepted. An order that is sent again keeps its number, so only the
    /// prompts tell which of two came later.
    pub(crate) prompt: PromptId,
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

    /// Calls of this turn that have been handled.
    calls: Vec<CallId>,
    /// The `report` call whose receipt was played before the call itself arrived.
    pub(crate) receipt_call: Option<CallId>,
    /// The soft sound for a waiting provider was played in this turn.
    is_retry_heard: bool,
    silence: Silence,
    /// A failure has been heard in this turn.
    is_failure_heard: bool,
    /// What is done although the person never heard how it went. The reminder is about all of it,
    /// so nobody needs one when this is empty.
    pub(crate) unreported: Vec<PromptId>,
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

    /// Takes back news that is over, unless the assistant has it already.
    pub(crate) fn withdraw_news(&mut self, is_over: impl Fn(&News) -> bool) {
        for prompted in self
            .prompts
            .iter_mut()
            .filter(|prompted| !prompted.accepted)
        {
            prompted.news.retain(|news| !is_over(news));
        }
        self.unsent_news.retain(|news| !is_over(news));
        self.news_is_due &= !self.unsent_news.is_empty();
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

    /// The person knows where things stand, so nobody has to remind the assistant. A reminder
    /// that is on its way has nothing left to say, so nobody waits for it either.
    pub(crate) fn note_answered(&mut self) {
        for prompted in &mut self.turn.prompts {
            prompted.is_answered |= prompted.accepted;
        }
        self.turn.unreported.clear();
        self.withdraw_reminder();
    }

    /// Somebody stopped it, and its turn was over by then. Whoever did that needs no reminder of
    /// it, but may need one of another order.
    fn note_stopped(&mut self, prompt: PromptId) {
        if self.turn.unreported.contains(&prompt) {
            self.turn.unreported.retain(|it| *it != prompt);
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
            prompted.news.retain(|news| *news != News::Unreported);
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
        self.row("T3");
        self.clear_timer(Timer::Start);
        self.turn.agent = AgentState::Down;
        self.give_up_waiting(problem, describe(problem));
    }

    // The turn

    pub(crate) fn stop_awaiting_a_turn(&mut self) {
        let prompts: Vec<_> = self.turn.prompts.iter().map(|it| it.prompt).collect();
        for prompt in prompts {
            self.clear_timer(Timer::First(prompt));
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
        let mut is_begun = false;
        for prompted in &mut self.turn.prompts {
            prompted.was_done_before = prompted.is_done;
            // Whether the turn also reads the ones behind it is only known from their own results.
            prompted.is_taken_in = prompted.accepted && !prompted.is_done && !is_begun;
            is_begun |= prompted.is_taken_in;
            prompted.is_waiting = prompted.accepted && !prompted.is_done && !prompted.is_taken_in;
            prompted.is_answered &= prompted.is_done;
            prompted.heard_failure.take_if(|_| !prompted.is_done);
            // What was shown before was about something else.
            prompted.has_worked &= prompted.is_done;
        }

        // A report about the order before may have closed the run in the meantime.
        let mut prompts = self.turn.prompts.iter();
        if prompts.any(|it| it.is_taken_in && it.is_still_needed()) {
            self.open_run();
        }

        self.start_timer(Timer::Silent, self.limits.silent);
        self.run.active_ms = self.now_ms;
        self.start_ticking();
    }

    pub(crate) fn turn_started(&mut self) {
        let can_begin = matches!(self.turn.agent, AgentState::Idle | AgentState::Asked);
        if can_begin && !self.turn.prompts.is_empty() {
            self.begin_turn();
        }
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
        // It is for the order that began the turn, and after that for one that joined it.
        let mut prompts = self.turn.prompts.iter_mut();
        let next = prompts.find(|it| {
            let is_in_turn = it.accepted && !it.is_waiting && !it.was_done_before;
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

        // Nobody waited for this turn. An order that is on its way still gets its own.
        if !self.turn.is_awaiting_a_prompt() {
            self.act(Effect::StopAgent);
        }
        self.conclude();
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
                self.turn.unreported.retain(|it| *it != prompted.prompt);
            }
        }
    }

    /// Nobody can be reminded now. The reminder goes with the next prompt.
    fn keep_reminder(&mut self) -> bool {
        let is_needed =
            !self.turn.unreported.is_empty() && !self.turn.unsent_news.contains(&News::Unreported);
        if is_needed {
            self.keep_news(vec![News::Unreported]);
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
        self.act(Effect::StopAgent);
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
        let is_kept = self.turn.unsent_news.contains(&News::Unreported);
        let is_new = over.iter().any(|it| unreported.contains(&it.prompt));
        unreported.is_empty() || self.turn.news_is_due || (is_kept && !is_new)
    }

    /// One reminder is about everything, so there is never a second beside it.
    fn tell_unreported(&mut self) {
        let is_on_its_way = |prompted: &Prompted| {
            !prompted.accepted && !prompted.is_given_up && prompted.news.contains(&News::Unreported)
        };
        if !self.turn.prompts.iter().any(is_on_its_way) {
            self.turn.withdraw_news(|news| *news == News::Unreported);
            self.tell(News::Unreported);
        }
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
            self.turn.unreported.clear();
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
        let is_known = prompted.is_answered || prompted.heard_failure.is_some();
        if let Some(utt) = prompted.order {
            if !is_known {
                self.turn.unreported.push(prompt);
            }
            self.row("U25");
            self.finish(utt);
        }
    }

    pub(crate) fn prompt_done(&mut self, prompt: PromptId, error: Option<Problem>, aborted: bool) {
        if aborted {
            self.note_stopped(prompt);
        }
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
            }
        } else {
            self.finish_prompt(prompt);
        }

        self.clear_timer(Timer::First(prompt));
        if self.turn.agent == AgentState::Asked {
            self.look_for_another_turn();
        }
    }

    /// What the turn had from its beginning is over with it, even if nobody says so.
    fn finish_orders_of_turn(&mut self) {
        let prompts = self.turn.prompts.iter();
        let finished = prompts.filter(|it| it.is_taken_in && !it.is_done);
        let finished: Vec<_> = finished.map(|prompted| prompted.prompt).collect();
        for prompt in finished {
            self.finish_prompt(prompt);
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

    pub(crate) fn agent_is_down(&mut self, problem: Problem) {
        match self.turn.agent {
            AgentState::Down => return,
            AgentState::Starting => return self.agent_did_not_start(problem),
            _ if self.turn.fresh == Fresh::Opening => return self.fresh_conversation_failed(),
            _ => {}
        }

        self.row("T21");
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
