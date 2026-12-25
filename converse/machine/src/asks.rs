//! Questions about a desktop step that needs the person's word.

use std::collections::BTreeSet;

use gruve_events::{AskId, Cue, Effect, News, Problem, State, WorkerId};

use crate::Machine;
use crate::attempts::Origin;
use crate::notices::describe;

#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) ask: AskId,
    worker: Option<WorkerId>,
    pub(crate) what: String,
    pub(crate) serious: bool,
    /// The event with which it was asked.
    asked_seq: u64,
    origin: Origin,
}

/// The question that a "yes" would be about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NewestAsk {
    pub(crate) ask: AskId,
    /// The event since which no other question was newer. When a newer one has come and gone, it is
    /// not the same any more, because whoever spoke in between may have meant that one.
    since: u64,
    /// How far the microphone was then. That something was said is only known a moment later, so it
    /// can have begun before the question.
    pub(crate) sample: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Asks {
    pub(crate) open: Vec<Ask>,
    /// Allowed, and not carried out yet.
    allowed: Vec<Ask>,
    /// Every question that has ever come, so that a repeated one is not asked again.
    known: BTreeSet<AskId>,
    newest: Option<NewestAsk>,
}

impl Asks {
    pub(crate) fn is_a_worker_asking(&self) -> bool {
        self.open.iter().any(|ask| ask.worker.is_some())
    }
}

fn take(asks: &mut Vec<Ask>, ask: AskId) -> Option<Ask> {
    let place = asks.iter().position(|known| known.ask == ask)?;
    Some(asks.remove(place))
}

impl Machine {
    pub(crate) fn desk_asked(
        &mut self,
        ask: AskId,
        worker: Option<WorkerId>,
        what: &str,
        serious: bool,
    ) {
        if !self.asks.known.insert(ask) {
            return;
        }

        self.row("ask.open");
        if worker.is_none() {
            // It asks from a call of its own, and those only count during a turn.
            if !self.is_in_turn() {
                self.act(Effect::AnswerAsk { ask, allow: false });
                return;
            }
            self.note_work();
        }
        let running = self
            .workers
            .iter()
            .find(|running| Some(running.id) == worker && running.is_running());
        // The assistant itself can only ask for what it certainly has. The step may be about more.
        let (permission, origin) = match (worker, running) {
            (Some(_), Some(running)) => (running.find_origin(), running.find_origin()),
            (Some(_), None) => Default::default(),
            (None, _) => (
                self.attempts.keep_allowed(&self.turn.find_known_origin()),
                self.attempts.keep_allowed(&self.turn.find_origin()),
            ),
        };
        if !self.attempts.allows(&permission) {
            self.act(Effect::AnswerAsk { ask, allow: false });
            return;
        }

        self.note_activity();
        self.open_run();
        self.play(Cue::Say(State::NeedsInput));
        let what = what.to_owned();
        // Its own call waits for the answer, so it needs no news of that.
        if worker.is_some() {
            let news = News::Asked {
                ask,
                what: what.clone(),
            };
            self.tell(news, &origin);
        }
        self.asks.open.push(Ask {
            ask,
            worker,
            what,
            serious,
            asked_seq: self.seq,
            origin,
        });
    }

    /// After every event, so that no question comes and goes unnoticed.
    pub(crate) fn note_newest_ask(&mut self) {
        let newest = self.asks.open.last().map(|it| it.ask);
        if newest != self.asks.newest.map(|it| it.ask) {
            let (since, sample) = (self.seq, self.sample);
            self.asks.newest = newest.map(|ask| NewestAsk { ask, since, sample });
        }
    }

    pub(crate) fn find_newest_ask(&mut self) -> Option<NewestAsk> {
        self.note_newest_ask();
        self.asks.newest
    }

    fn tell_refused(&mut self, ask: Ask, why: &str) {
        if ask.worker.is_none() {
            return;
        }
        let news = News::Refused {
            what: ask.what,
            why: why.to_owned(),
        };
        self.tell(news, &ask.origin);
    }

    /// The question is settled, so the assistant need not hear that it is open.
    fn withdraw_news_of(&mut self, ask: AskId) {
        self.turn
            .withdraw_news(|item| matches!(item, News::Asked { ask: asked, .. } if *asked == ask));
    }

    fn refuse(&mut self, pointless: Vec<Ask>) {
        for Ask { ask, .. } in pointless {
            self.withdraw_news_of(ask);
            self.act(Effect::AnswerAsk { ask, allow: false });
        }
    }

    /// The worker behind them is gone or has finished, so nobody waits for the answer.
    pub(crate) fn refuse_asks_of(&mut self, worker: WorkerId) {
        let asks = std::mem::take(&mut self.asks.open);
        let (pointless, open) = asks.into_iter().partition(|ask| ask.worker == Some(worker));
        self.asks.open = open;
        self.refuse(pointless);
    }

    /// The worker was stopped. A step of it that fails now is no news either.
    pub(crate) fn forget_asks_of(&mut self, worker: WorkerId) {
        self.refuse_asks_of(worker);
        self.asks.allowed.retain(|ask| ask.worker != Some(worker));
    }

    /// The assistant's turn is over, and its own calls with it. Those of its workers go on.
    pub(crate) fn forget_asks_of_assistant(&mut self) {
        let asks = std::mem::take(&mut self.asks.open);
        let (pointless, open) = asks.into_iter().partition(|ask| ask.worker.is_none());
        self.asks.open = open;
        self.refuse(pointless);
        self.asks.allowed.retain(|ask| ask.worker.is_some());
    }

    /// Nobody waits for an answer to a question that is no longer allowed.
    pub(crate) fn refuse_what_is_not_allowed(&mut self) {
        let asks = std::mem::take(&mut self.asks.open);
        let (open, pointless) = asks
            .into_iter()
            .partition(|ask| self.attempts.allows(&ask.origin));
        self.asks.open = open;
        self.refuse(pointless);
    }

    /// Whoever asked does not wait any longer.
    pub(crate) fn desk_ask_gone(&mut self, ask: AskId) {
        if let Some(gone) = take(&mut self.asks.open, ask) {
            self.row("ask.gone");
            self.withdraw_news_of(ask);
            let why = "nobody answered in time";
            self.tell_refused(gone, why);
        }
    }

    /// Whether the assistant has asked something itself since the newest question about the desktop.
    /// Both sound the same, and the person answers what they heard last. It counts even if they have
    /// said something since: that can have been "explain", and then the "yes" is still for the
    /// assistant.
    pub(crate) fn has_assistant_asked_since(&self) -> bool {
        let newest = self.asks.open.last();
        newest.is_some_and(|ask| self.has_assistant_asked_after(ask.asked_seq))
    }

    /// A question that is being read counts from its first word, because many people answer before
    /// they have heard it to its end. That also holds while somebody talks over it.
    pub(crate) fn has_assistant_asked_after(&self, seq: u64) -> bool {
        self.is_question_read() || seq < self.held_seq
    }

    /// The newest question is the one the person has just heard.
    pub(crate) fn answer_newest_ask(&mut self, allow: bool) {
        let Some(ask) = self.asks.open.pop() else {
            return;
        };

        self.row("ask.answered");
        self.withdraw_news_of(ask.ask);
        self.act(Effect::AnswerAsk {
            ask: ask.ask,
            allow,
        });
        if allow {
            self.play(Cue::Sent);
            // Their word is a follow-up, so the order behind the step is as fresh as it. That
            // only holds for an order that the step certainly belongs to.
            if let Some(order) = self.attempts.find_newest_order(&ask.origin)
                && self.attempts.is_certainly_for(&ask.origin, order)
            {
                self.attempts.renew(&ask.origin, self.now_ms);
            }
            self.asks.allowed.push(ask);
        } else {
            self.play(Cue::Say(State::Cancelled));
            self.tell_refused(ask, "the person said no");
        }
    }

    pub(crate) fn refuse_all_asks(&mut self) {
        for ask in std::mem::take(&mut self.asks.open) {
            self.act(Effect::AnswerAsk {
                ask: ask.ask,
                allow: false,
            });
        }
        self.asks.allowed.clear();
    }

    pub(crate) fn desk_done(&mut self, ask: AskId, ok: bool, why: &str) {
        let Some(done) = take(&mut self.asks.allowed, ask).filter(|_| !ok) else {
            return;
        };

        self.row("ask.failed");
        let text = format!("{} {why}", describe(Problem::Action));
        self.complain(Cue::ErrorAction, Problem::Action, text, None);
        self.tell_refused(done, why);
    }
}
