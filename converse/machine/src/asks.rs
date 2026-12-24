//! Questions about a desktop step that needs the person's word.

use std::collections::BTreeSet;

use gruve_events::{AskId, Cue, Effect, News, Problem, State, UttId, Window, WorkerId};

use crate::Machine;
use crate::notices::describe;

#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) ask: AskId,
    worker: Option<WorkerId>,
    pub(crate) what: String,
    pub(crate) serious: bool,
    /// The order behind the step, if it is certain.
    order: Option<UttId>,
}

#[derive(Debug, Default)]
pub(crate) struct Asks {
    pub(crate) open: Vec<Ask>,
    /// Allowed, and not carried out yet.
    allowed: Vec<Ask>,
    /// Every question that has ever come, so that a repeated one is not asked again.
    known: BTreeSet<AskId>,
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
        let running = self
            .workers
            .iter()
            .find(|running| Some(running.id) == worker && running.is_running());
        let (is_wanted, order) = match (worker, running) {
            (Some(_), Some(running)) => (
                !running.may_work_for_a_stopped_order(),
                running.find_order(),
            ),
            (Some(_), None) => (false, None),
            (None, _) => (self.turn.order.is_some(), self.turn.find_certain_order()),
        };
        if !is_wanted {
            self.act(Effect::AnswerAsk { ask, allow: false });
            return;
        }

        self.asks.open.push(Ask {
            ask,
            worker,
            what: what.to_owned(),
            serious,
            order,
        });
        self.note_activity();
        self.open_run();
        self.open_window(Window::Long, Some(Cue::Say(State::NeedsInput)));
        self.tell(News::Asked {
            ask,
            what: what.to_owned(),
        });
    }

    /// The question is settled, so the assistant need not hear that it is open.
    fn withdraw_news_of(&mut self, ask: AskId) {
        self.turn
            .withdraw_news(|item| matches!(item, News::Asked { ask: asked, .. } if *asked == ask));
    }

    /// The worker behind them is gone or has finished, so nobody waits for the answer.
    pub(crate) fn refuse_asks_of(&mut self, worker: WorkerId) {
        self.refuse_asks(|ask| ask.worker == Some(worker));
    }

    /// The worker was stopped. A step of it that fails now is no news either.
    pub(crate) fn forget_asks_of(&mut self, worker: WorkerId) {
        self.refuse_asks_of(worker);
        self.asks.allowed.retain(|ask| ask.worker != Some(worker));
    }

    /// The order was stopped or dropped, so nothing may be done in its name any more. To renew an
    /// order, a step has to be surely its own. To take the permission away, it is enough that it
    /// may be. So if the order may have been worked on, everything unknown counts as its own.
    pub(crate) fn take_permission_from(&mut self, order: UttId, may_have_worked: bool) {
        self.turn.order.take_if(|current| current.utt == order);
        for worker in &mut self.workers {
            worker.note_stopped(order, may_have_worked);
        }
        self.refuse_asks(|ask| match ask.order {
            Some(known) => known == order,
            None => may_have_worked,
        });
    }

    fn refuse_asks(&mut self, is_pointless: impl Fn(&Ask) -> bool) {
        let asks = std::mem::take(&mut self.asks.open);
        let (pointless, open): (Vec<_>, _) = asks.into_iter().partition(is_pointless);
        self.asks.open = open;

        for Ask { ask, .. } in pointless {
            self.withdraw_news_of(ask);
            self.act(Effect::AnswerAsk { ask, allow: false });
        }
    }

    /// Whoever asked does not wait any longer.
    pub(crate) fn desk_ask_gone(&mut self, ask: AskId) {
        if let Some(gone) = take(&mut self.asks.open, ask) {
            self.row("ask.gone");
            self.withdraw_news_of(ask);
            self.tell(News::Refused {
                what: gone.what,
                why: "nobody answered in time".to_owned(),
            });
        }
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
            // Their word is a follow-up, so the order behind the step is as fresh as it.
            if let Some(order) = &mut self.turn.order
                && Some(order.utt) == ask.order
            {
                order.renewed_ms = self.now_ms;
            }
            self.asks.allowed.push(ask);
        } else {
            self.play(Cue::Say(State::Cancelled));
            self.tell(News::Refused {
                what: ask.what,
                why: "the person said no".to_owned(),
            });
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
        self.tell(News::Refused {
            what: done.what,
            why: why.to_owned(),
        });
    }
}
