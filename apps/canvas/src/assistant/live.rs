//! The live conversation: the person talks with a voice that hears them all the time, and that voice hands the assistant
//! what there is to do. The sound goes between the viewport and that voice directly. Here arrive only the words.

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::instant::{self, Action};
use super::neopi::{Live, NeoPi};
use super::{Conversation, Mood, Pointed, at_once};

/// The way back to the viewport that called.
pub type Caller = mpsc::Sender<Arc<str>>;

fn tell(caller: &Caller, message: Value) {
    // One that is so far behind is about to be cut off anyway.
    let _ = caller.try_send(message.to_string().into());
}

fn over(caller: &Caller, problem: Option<&str>) {
    tell(caller, json!({"type": "live", "is": "over", "problem": problem}));
}

/// There is one live conversation at most.
pub enum Phone {
    Free,
    Busy {
        caller: Caller,
        call: u64,
        pointed: Vec<Pointed>,
        /// What the person said last, by its turn, and what they had in view when they began to say it.
        turn: Option<u64>,
        view: Vec<String>,
    },
    /// Until the last one is over, the next has to wait.
    Ending {
        next: Option<(String, Caller)>,
    },
}

impl Phone {
    pub fn busy(&self) -> bool {
        matches!(self, Phone::Busy { .. })
    }

    pub fn tell(&self, message: Value) {
        if let Phone::Busy { caller, .. } = self {
            tell(caller, message);
        }
    }

    pub fn point(&mut self, at: Vec<Pointed>, by: &Caller) {
        if let Phone::Busy { caller, pointed, .. } = self
            && caller.same_channel(by)
        {
            *pointed = at;
        }
    }
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    pub(super) async fn call_up(&mut self, offer: String, by: Caller) {
        match &mut self.phone {
            Phone::Busy { caller, .. } if !caller.same_channel(&by) => {
                return over(&by, Some("You are already talking in another window."));
            }
            Phone::Busy { .. } => {
                self.end_call();
                self.phone = Phone::Ending { next: Some((offer, by)) };
                return;
            }
            Phone::Ending { next } => {
                if let Some((_, other)) = next.replace((offer, by)).filter(|(_, other)| !other.is_closed()) {
                    over(&other, None);
                }
                return;
            }
            Phone::Free => {}
        }
        if !self.wake().await {
            return over(&by, None);
        }
        // Two voices at once would talk over each other.
        self.hush();
        if let Some(line) = &mut self.line {
            line.interrupted = true;
        }
        let Some(neopi) = &mut self.neopi else { return };
        match neopi.call(&offer) {
            Ok(call) => {
                self.phone = Phone::Busy { caller: by, call, pointed: vec![], turn: None, view: self.hub.view() };
            }
            Err(error) => {
                over(&by, None);
                self.check(Err(error));
            }
        }
    }

    /// The caller has ended it on its side already, or is gone.
    pub(super) fn hang_up(&mut self, by: &Caller) {
        match &mut self.phone {
            Phone::Busy { caller, .. } if caller.same_channel(by) => self.end_call(),
            Phone::Ending { next } => drop(next.take_if(|(_, caller)| caller.same_channel(by))),
            _ => {}
        }
    }

    fn end_call(&mut self) {
        self.phone = Phone::Ending { next: None };
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.hang_up();
            self.check(sent);
        }
    }

    /// There is no assistant any more, and with it no live conversation.
    pub(super) fn cut_off(&mut self) {
        match std::mem::replace(&mut self.phone, Phone::Free) {
            Phone::Busy { caller, .. } | Phone::Ending { next: Some((_, caller)) } => over(&caller, None),
            _ => {}
        }
    }

    pub(super) async fn live(&mut self, event: Live) {
        if event == Live::Free {
            if let Phone::Ending { next } = std::mem::replace(&mut self.phone, Phone::Free)
                && let Some((offer, caller)) = next
            {
                self.call_up(offer, caller).await;
            }
            return;
        }
        // What still comes from a conversation that is over does not count.
        let Phone::Busy { caller, call: current, turn: last, view, .. } = &mut self.phone else { return };
        match event {
            Live::Answer { call, .. } if call != *current => {}
            Live::Answer { sdp: Ok(sdp), .. } => tell(caller, json!({"type": "live", "is": "answer", "sdp": sdp})),
            Live::Answer { sdp: Err(problem), .. } => {
                over(caller, Some(&format!("The live voice could not be reached: {problem}")));
                self.end_call();
            }
            Live::Ends { problem } => {
                let problem = problem.map(|problem| format!("The live voice ended: {problem}"));
                over(caller, problem.as_deref());
                self.end_call();
            }
            Live::Transcript { person: true, turn, text, done } => {
                if last.replace(turn) != Some(turn) {
                    *view = self.hub.view();
                }
                let text = text.trim();
                if !text.is_empty() {
                    self.hub.tell(json!({"type": "heard", "text": text, "live": turn}));
                }
                if done && instant::find(text) == Some(Action::Stop) {
                    self.stop(None);
                } else if done {
                    at_once(&self.hub, text);
                }
            }
            Live::Transcript { person: false, turn, text, done } => {
                let line = format!("live-{current}-{turn}");
                self.hub.say(json!({"type": "say", "line": line, "text": text, "done": done, "aloud": false}));
            }
            Live::Free => unreachable!("dealt with above"),
        }
    }

    /// Whether the live voice tells the person what the assistant is saying. Then it is not shown as well.
    pub(super) fn told_live(&self) -> bool {
        self.spoken && self.phone.busy()
    }

    /// Words from the live conversation have reached the assistant.
    pub(super) fn spoken(&mut self, text: &str, begins: bool) {
        let idle = self.open == 0;
        if idle {
            self.asked = self.hub.begin();
        }
        if begins {
            self.open += 1;
        }
        self.spoken = true;
        let mut words = text.split("\n\n").peekable();
        if idle && words.peek().is_some() && words.all(|said| instant::find(said).is_some()) {
            // That has been done already, and there is nothing to say about it.
            self.stopped = self.open;
            if let Some(neopi) = &mut self.neopi {
                let sent = neopi.stop();
                self.check(sent);
            }
            return;
        }
        let (view, pointed) = match &mut self.phone {
            Phone::Busy { caller, pointed, view, .. } => {
                if !pointed.is_empty() {
                    tell(caller, json!({"type": "live", "is": "taken"}));
                }
                (view.clone(), std::mem::take(pointed))
            }
            _ => (self.hub.view(), vec![]),
        };
        if !pointed.is_empty() || self.hub.has_news(&view) {
            self.untold = Some((view, pointed));
        }
        self.feel(Mood::Thinking);
    }

    /// What the assistant should have been told along with words from the live conversation.
    pub(super) fn catch_up(&mut self) -> Option<String> {
        let (view, pointed) = self.untold.take()?;
        Some(self.context(&view, &pointed))
    }

    /// How many of these edits, from the first, only fill surfaces that they open. Nothing that the assistant does not know
    /// can make them wrong.
    pub(super) fn new_ones(&self, edits: &[Value]) -> usize {
        let stage = self.hub.stage();
        let mut opened = Vec::new();
        let fills = |edit: &&Value| match (edit["op"].as_str(), edit["surface"].as_str()) {
            (Some("show" | "close"), _) | (_, None) => false,
            (Some("open"), Some(id)) => {
                opened.push(id.to_owned());
                stage.surface(id).is_none()
            }
            (_, Some(id)) => opened.iter().any(|open| open == id),
        };
        edits.iter().take_while(fills).count()
    }
}
