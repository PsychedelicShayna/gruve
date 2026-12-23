//! Questions about a desktop step that needs the person's word.

use gruve_events::{AskId, Cue, Effect, News, Problem, State, UttId, Window, WorkerId};

use crate::Machine;
use crate::notices::describe;
use crate::workers::Worker;

#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) ask: AskId,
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
        if self.asks.open.iter().any(|known| known.ask == ask) {
            return;
        }

        self.row("ask.open");
        let current = self.turn.order.as_ref().map(|order| order.utt);
        let running = self
            .workers
            .iter()
            .find(|running| Some(running.id) == worker && running.is_running());
        let (is_wanted, order) = match worker {
            Some(_) => (running.is_some(), running.and_then(Worker::find_order)),
            None => (current.is_some(), current),
        };
        if !is_wanted {
            self.act(Effect::AnswerAsk { ask, allow: false });
            return;
        }

        self.asks.open.push(Ask {
            ask,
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

    /// Whoever asked does not wait any longer.
    pub(crate) fn desk_ask_gone(&mut self, ask: AskId) {
        if let Some(gone) = take(&mut self.asks.open, ask) {
            self.row("ask.gone");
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
