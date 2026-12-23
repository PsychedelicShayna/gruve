//! What is sent to the assistant, and what becomes of it when it does not arrive.
//!
//! Nothing that was sent is lost: an order that fails is kept, and news leads the next prompt.

use gruve_events::{
    Began, Cue, Effect, KeptWhy, News, OrderFacts, Problem, PromptId, Prompting, Timer, UttId,
};

use crate::Machine;
use crate::notices::{TRY_AGAIN, describe};
use crate::restart::Fresh;
use crate::turn::{AgentState, CurrentOrder};

/// A prompt whose turn is not over yet.
#[derive(Debug)]
pub(crate) struct Prompted {
    pub(crate) prompt: PromptId,
    pub(crate) order: Option<UttId>,
    /// Kept until the assistant has it for certain.
    pub(crate) news: Vec<News>,
    /// Earlier orders that this prompt mentions as missing.
    pub(crate) missing: Vec<UttId>,
    pub(crate) accepted: bool,
    /// The assistant was slow to accept it, and got more time.
    pub(crate) is_late: bool,
    /// Nobody waits for it any more, but a late acceptance still counts.
    pub(crate) is_given_up: bool,
    /// The turn began with it. An order that arrives in the middle of a turn may be read by it or
    /// left for the next one, and only the assistant's program knows which.
    pub(crate) is_taken_in: bool,
    /// It was accepted when the turn began, and waits for its own.
    pub(crate) is_waiting: bool,
    /// `say.received` has been played for it.
    pub(crate) is_receipt_played: bool,
    /// The person has learned where things stand since.
    pub(crate) is_answered: bool,
    /// The last failure that was heard while the assistant had it.
    pub(crate) heard_failure: Option<Problem>,
    pub(crate) is_done: bool,
    /// It was done when the running turn began.
    pub(crate) was_done_before: bool,
    /// The assistant did more than report while it had this.
    pub(crate) has_worked: bool,
}

impl Prompted {
    pub(crate) fn is_reminder(&self) -> bool {
        self.order.is_none() && self.news.contains(&News::Unreported)
    }

    /// News can be over before its turn. Then nobody waits for that, and nothing is left that
    /// could be sent again.
    pub(crate) fn is_still_needed(&self) -> bool {
        self.order.is_some() || !self.news.is_empty()
    }

    /// Nobody has told the person where things stand with it.
    pub(crate) fn needs_a_report(&self) -> bool {
        !self.is_answered && self.heard_failure.is_none() && self.is_still_needed()
    }

    pub(crate) fn is_awaited(&self) -> bool {
        !self.is_given_up && !self.is_done && self.is_still_needed()
    }
}

impl Machine {
    /// Says why it did not go on. Whether any of it was carried out is often unknown, so only
    /// what is certain is said.
    pub(crate) fn complain_not_sent(&mut self, problem: Problem, is_kept: bool) {
        let what_happened = describe(problem);
        let (text, hint) = match is_kept {
            true => (format!("{what_happened} It is kept."), Some(TRY_AGAIN)),
            false => (what_happened.to_owned(), None),
        };
        self.complain(Cue::ErrorSend, problem, text, hint);
    }

    pub(crate) fn tell(&mut self, news: News) {
        self.turn.unsent_news.push(news);
        self.turn.news_is_due = true;
    }

    pub(crate) fn send_news_again(&mut self) {
        self.row("T22");
        self.turn.news_is_due = true;
    }

    fn gather_facts(&mut self, utt: UttId, news: Vec<News>) -> Option<OrderFacts> {
        let missing = self
            .utterances
            .kept
            .iter()
            .filter(|kept| kept.did_not_arrive() && !kept.is_mentioned)
            .map(|kept| kept.utterance.utt)
            .collect();
        let held = self.held.clone();
        let utterance = self.utterances.find_open(utt)?;

        Some(OrderFacts {
            utt,
            began: Began::Typed,
            words: utterance.words,
            cleaned: None,
            raw: utterance.raw.clone(),
            held,
            workers: Vec::new(),
            closed_unanswered: false,
            speech_stopped: None,
            missing,
            resend: utterance.resend,
            news,
        })
    }

    /// News that travelled with a prompt nobody confirmed. It is told again rather than lost.
    fn take_unconfirmed_news(&mut self) -> Vec<News> {
        self.turn
            .prompts
            .iter_mut()
            .filter(|prompted| prompted.is_given_up)
            .flat_map(|prompted| std::mem::take(&mut prompted.news))
            .collect()
    }

    fn send_prompt(&mut self, order: Option<UttId>) {
        // News waits for the end of a turn, and is not dragged into it by an order.
        let mut news = Vec::new();
        if !self.turn.is_open() {
            news = self.take_unconfirmed_news();
            news.append(&mut self.turn.unsent_news);
            self.turn.news_is_due = false;
        }

        let mut missing = Vec::new();
        if let Some(utt) = order {
            self.forget_prompt_of(utt);
        }
        let facts = order.and_then(|utt| self.gather_facts(utt, news.clone()));
        let body = match facts {
            Some(facts) => {
                missing = facts.missing.clone();
                Prompting::Order(facts)
            }
            None => Prompting::News(news.clone()),
        };

        let prompt = self.numbers.next_prompt();
        if let Some(utterance) = order.and_then(|utt| self.utterances.find_open(utt)) {
            utterance.attempt = Some(prompt);
        }
        self.turn.prompts.push(Prompted {
            prompt,
            order,
            news,
            missing,
            accepted: false,
            is_late: false,
            is_given_up: false,
            is_taken_in: false,
            is_waiting: false,
            is_receipt_played: false,
            is_answered: false,
            heard_failure: None,
            is_done: false,
            was_done_before: false,
            has_worked: false,
        });
        self.act(Effect::Prompt { prompt, body });
        self.start_timer(Timer::Accept(prompt), self.limits.accept);
    }

    /// Sends the next order, or news if there is no order, once the assistant can take it. An
    /// order may join a running turn. News waits for the end, so that a report in between is not
    /// mistaken for an answer to it.
    pub(crate) fn deliver(&mut self) {
        let order = self
            .utterances
            .find_sending()
            .map(|sending| sending.utt)
            .filter(|utt| {
                !self
                    .turn
                    .prompts
                    .iter()
                    .any(|prompted| prompted.order == Some(*utt) && !prompted.is_given_up)
            });
        if order.is_none() && !self.turn.news_is_due {
            return;
        }

        match self.turn.agent {
            AgentState::Down => self.wake_agent(),
            AgentState::Starting => {}
            AgentState::Idle if self.turn.fresh == Fresh::Wanted => self.open_fresh_conversation(),
            _ if self.turn.fresh != Fresh::NotWanted => {}
            AgentState::Asked | AgentState::Running if order.is_none() => {}
            _ => self.send_prompt(order),
        }
    }

    pub(crate) fn find_prompt(&mut self, prompt: PromptId) -> Option<&mut Prompted> {
        self.turn
            .prompts
            .iter_mut()
            .find(|prompted| prompted.prompt == prompt)
    }

    pub(crate) fn take_prompt(&mut self, prompt: PromptId) -> Option<Prompted> {
        let place = self
            .turn
            .prompts
            .iter()
            .position(|prompted| prompted.prompt == prompt)?;
        Some(self.turn.prompts.remove(place))
    }

    /// It goes with the next prompt, or alone when the person says "try again".
    fn keep_news(&mut self, news: Vec<News>) {
        if !news.is_empty() {
            self.turn.unsent_news.splice(0..0, news);
            self.turn.news_failed_seq = self.seq;
        }
    }

    /// From now on, answers to the prompt that carried the order are stale. News that it carried
    /// may not have arrived.
    pub(crate) fn forget_prompt_of(&mut self, utt: UttId) {
        let prompts = std::mem::take(&mut self.turn.prompts);
        let (forgotten, others): (Vec<_>, _) = prompts
            .into_iter()
            .partition(|prompted| prompted.order == Some(utt));
        self.turn.prompts = others;

        for prompted in forgotten.into_iter().filter(|prompted| !prompted.accepted) {
            self.clear_timer(Timer::Accept(prompted.prompt));
            self.keep_news(prompted.news);
        }
    }

    /// Makes sure that the assistant never works on the order. One that is on its way can only be
    /// taken back by stopping the assistant, so that is only done while nobody waits for
    /// anything else from it.
    pub(crate) fn take_back(&mut self, utt: UttId) -> bool {
        let is_its_own = |prompted: &Prompted| prompted.order == Some(utt);
        if !self.turn.prompts.iter().any(is_its_own) {
            return true;
        }
        let is_in_the_way = |prompted: &Prompted| !is_its_own(prompted) && prompted.is_awaited();
        if self.turn.is_open() || self.turn.prompts.iter().any(is_in_the_way) {
            return false;
        }

        // Stopping also ends other attempts that nobody has confirmed. What they answer now would
        // be about the stop. News that did not arrive with them goes alone.
        self.act(Effect::StopAgent);
        for prompted in std::mem::take(&mut self.turn.prompts) {
            self.clear_timer(Timer::Accept(prompted.prompt));
            if !prompted.accepted && !prompted.news.is_empty() {
                self.turn.unsent_news.splice(0..0, prompted.news);
                self.turn.news_is_due = true;
            }
        }
        true
    }

    pub(crate) fn prompt_accepted(&mut self, prompt: PromptId) {
        let Some(prompted) = self.find_prompt(prompt) else {
            return;
        };
        if prompted.accepted {
            return;
        }
        prompted.accepted = true;
        let was_given_up = std::mem::take(&mut prompted.is_given_up);
        let order = prompted.order;
        let missing = std::mem::take(&mut prompted.missing);

        // The assistant takes them in the order in which it accepted them.
        if let Some(accepted) = self.take_prompt(prompt) {
            self.turn.prompts.push(accepted);
        }

        self.clear_timer(Timer::Accept(prompt));
        self.note_activity();
        match order {
            Some(utt) => {
                self.order_accepted(utt, was_given_up);
                // An earlier attempt can be accepted late. That does not make it the newest.
                let newest = self.turn.order.as_ref().map(|order| order.prompt);
                self.turn.order = Some(CurrentOrder {
                    prompt: newest.map_or(prompt, |newest| newest.max(prompt)),
                    heard: Vec::new(),
                });
            }
            None => self.open_run(),
        }
        for kept in &mut self.utterances.kept {
            kept.is_mentioned |= missing.contains(&kept.utterance.utt);
        }

        let is_awaited = |prompted: &&Prompted| prompted.accepted && prompted.is_awaited();
        let awaited = self.turn.prompts.iter().filter(is_awaited).count();
        match self.turn.agent {
            AgentState::Idle => {
                self.row("T4");
                self.await_turn_of(prompt);
            }
            // Nobody waited for the turn before it, so it does not have to share that time.
            AgentState::Asked if awaited == 1 => self.await_turn_of(prompt),
            _ => {}
        }
    }

    pub(crate) fn await_turn_of(&mut self, prompt: PromptId) {
        self.stop_awaiting_a_turn();
        self.turn.agent = AgentState::Asked;
        self.start_timer(Timer::First(prompt), self.limits.first);
    }

    pub(crate) fn prompt_refused(&mut self, prompt: PromptId, problem: Problem) {
        let is_waiting = |prompted: &&mut Prompted| !prompted.accepted && !prompted.is_given_up;
        if self.find_prompt(prompt).filter(is_waiting).is_none() {
            return;
        }

        self.clear_timer(Timer::Accept(prompt));
        if let Some(mut refused) = self.take_prompt(prompt).filter(Prompted::is_still_needed) {
            // It never arrived, so whatever was done was not for it.
            refused.has_worked = false;
            self.put_back(refused, "U23", problem);
            self.complain_not_sent(problem, true);
        }
    }

    pub(crate) fn prompt_was_not_accepted_in_time(&mut self, prompt: PromptId) {
        let Some(prompted) = self.find_prompt(prompt) else {
            return;
        };

        if !prompted.is_late {
            prompted.is_late = true;
            self.row("U24");
            self.play(Cue::Working);
            self.act(Effect::ProbeAgent);
            self.start_timer(Timer::Accept(prompt), self.limits.accept_again);
            return;
        }

        match prompted.order {
            // The prompt stays, because the assistant may still accept it.
            Some(utt) => {
                prompted.is_given_up = true;
                self.row("U24a");
                self.keep(utt, KeptWhy::MaybeSent);
            }
            None => {
                let late = self.take_prompt(prompt).filter(Prompted::is_still_needed);
                let Some(late) = late else {
                    return;
                };
                self.put_back(late, "T22", Problem::Timeout);
            }
        }
        self.complain_not_sent(Problem::Timeout, true);
    }

    /// Puts what a failed prompt carried back to where it can be sent again.
    pub(crate) fn put_back(&mut self, failed: Prompted, order_row: &'static str, problem: Problem) {
        self.clear_timer(Timer::Accept(failed.prompt));
        self.clear_timer(Timer::First(failed.prompt));

        match failed.order {
            Some(utt) => {
                self.keep_news(failed.news);
                // The person may have heard how it ended, and only the closing words were lost.
                let why = match failed.has_worked || failed.is_answered {
                    true => KeptWhy::MayHaveRun(problem),
                    false => KeptWhy::NotSent(problem),
                };
                // One that was given up is kept already, or waits to go out again.
                if !failed.is_given_up {
                    self.keep_failed(utt, order_row, why);
                }
            }
            None => {
                self.row("T22");
                self.keep_news(failed.news);
            }
        }
    }

    /// The assistant was stopped before it confirmed this, and may have read it all the same.
    pub(crate) fn leave_unconfirmed(&mut self, prompted: Prompted) {
        let Some(utt) = prompted.order else {
            return self.put_back(prompted, "T22", Problem::Timeout);
        };

        self.clear_timer(Timer::Accept(prompted.prompt));
        self.keep_news(prompted.news);
        if !prompted.is_given_up {
            self.keep_failed(utt, "U26", KeptWhy::MaybeSent);
        }
    }

    /// Whether anything is kept because of it. What is already done cannot fail any more, and what
    /// was given up is kept already.
    pub(crate) fn fail_prompts(&mut self, mut failed: Vec<Prompted>, problem: Problem) -> bool {
        failed.retain(|prompted| !prompted.is_done);
        failed.retain(Prompted::is_still_needed);
        let is_anything_kept = failed.iter().any(|prompted| !prompted.is_given_up);
        for prompted in failed {
            self.put_back(prompted, "U26", problem);
        }
        is_anything_kept
    }
}
