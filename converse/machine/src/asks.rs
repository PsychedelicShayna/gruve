//! Questions about a desktop step that needs the person's word.

use gruve_events::{AskId, Cue, Effect, News, Problem, State, Window, WorkerId};

use crate::Machine;
use crate::notices::describe;

#[derive(Debug)]
pub(crate) struct Ask {
    pub(crate) ask: AskId,
    pub(crate) what: String,
    pub(crate) serious: bool,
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
        let is_wanted = match worker {
            Some(id) => self
                .workers
                .iter()
                .any(|worker| worker.id == id && worker.is_running()),
            None => self.turn.order.is_some(),
        };
        if !is_wanted {
            self.act(Effect::AnswerAsk { ask, allow: false });
            return;
        }

        self.asks.open.push(Ask {
            ask,
            what: what.to_owned(),
            serious,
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
            self.asks.allowed.push(ask);
            // Their word is a follow-up, so the order behind the step is as fresh as it.
            if let Some(order) = &mut self.turn.order {
                order.renewed_ms = self.now_ms;
            }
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
