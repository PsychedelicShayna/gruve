//! The live conversation: the person talks with a voice that hears them all the time, and that voice hands the assistant
//! what there is to do. The sound goes between the viewport and that voice directly. Here arrive only the words.

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use super::instant::{self, Action};
use super::neopi::{Live, NeoPi};
use super::{Conversation, Mood, Pointed, at_once};

/// How many bare numbers of a live call are kept while the live voice has not handed them on.
const HANDED: usize = 8;

/// The way back to one viewport.
#[derive(Clone, Debug)]
pub struct Page {
    to: mpsc::Sender<Arc<str>>,
    behind: Arc<Notify>,
    /// The numbered lists it shows, as it told them.
    pub lists: Arc<crate::windows::Lists>,
}

impl Page {
    /// Also where what it is told arrives.
    pub fn new() -> (Self, mpsc::Receiver<Arc<str>>) {
        let (to, own) = mpsc::channel(100);
        (Self { to, behind: Arc::default(), lists: Arc::default() }, own)
    }

    pub fn tell(&self, message: &Value) {
        if self.to.try_send(message.to_string().into()).is_err() {
            // What it missed may have been that its microphone has to close, so it must not go on as if nothing was.
            self.behind.notify_one();
        }
    }

    /// Waits until it has missed something. Then its connection has to end, and it starts afresh.
    pub async fn behind(&self) {
        self.behind.notified().await;
    }

    pub fn is(&self, other: &Self) -> bool {
        self.to.same_channel(&other.to)
    }

    pub fn is_gone(&self) -> bool {
        self.to.is_closed()
    }
}

/// A viewport that called, and which of its calls this is. It can hang up and call again before it hears how the last one
/// went, and must not take that for news about the new one.
#[derive(Clone, Debug)]
pub struct Caller {
    pub page: Page,
    pub call: u64,
}

impl Caller {
    fn tell(&self, is: &str, more: Value) {
        let mut message = more;
        (message["type"], message["is"], message["call"]) = (json!("live"), json!(is), json!(self.call));
        self.page.tell(&message);
    }

    fn over(&self, problem: Option<&str>) {
        self.tell("over", json!({"problem": problem}));
    }
}

/// Tells a viewport why it cannot talk.
pub fn refuse(caller: &Caller, problem: &str) {
    caller.over(Some(problem));
}

/// There is one live conversation at most.
pub enum Phone {
    Free,
    Busy {
        caller: Caller,
        /// The assistant's number for it.
        call: u64,
        /// Its place among all calls, also those with an assistant before this one.
        nth: u64,
        pointed: Vec<Pointed>,
        /// What the person said last, by its turn, and what they had in view when they began to say it.
        turn: Option<u64>,
        view: Vec<String>,
        /// chats (tools): the chat pages as they were when `view` was noted.
        seen: super::chat_tools::Seen,
        /// Which opening of a document they began to say it to.
        said_to: u64,
        /// What the voice is just saying: the line and the words so far.
        saying: Option<(String, String)>,
    },
    /// Until the last one is over, the next has to wait.
    Ending {
        next: Option<(String, Vec<Pointed>, Caller)>,
    },
}

impl Phone {
    pub fn busy(&self) -> bool {
        matches!(self, Phone::Busy { .. })
    }

    /// What the voice is saying is not wanted any more.
    pub fn quiet(&self) {
        if let Phone::Busy { caller, .. } = self {
            caller.tell("quiet", json!({}));
        }
    }

    /// Something newer has taken the place of what the voice was saying, so that does not come back when the call ends.
    pub fn outdone(&mut self) {
        if let Phone::Busy { saying, .. } = self {
            *saying = None;
        }
    }

    pub fn point(&mut self, at: Vec<Pointed>, by: &Page) {
        if let Phone::Busy { caller, pointed, .. } | Phone::Ending { next: Some((_, pointed, caller)) } = self
            && caller.page.is(by)
        {
            *pointed = at;
        }
    }
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    /// A viewport asks whether it may open its microphone. Only one has it open at a time, from here until it says that it
    /// has hung up, or is gone. It says so as well when it hears that its call is over, because that can take it a while.
    pub(super) fn ring(&mut self, by: Caller) {
        if self.engaged.as_ref().is_some_and(|other| !other.page.is(&by.page)) {
            return refuse(&by, "You are already talking in another window.");
        }
        self.hub.talks(true);
        by.tell("go", json!({}));
        self.engaged = Some(by);
    }

    pub(super) async fn call_up(&mut self, offer: String, pointed: Vec<Pointed>, by: Caller) {
        if self.engaged.as_ref().is_none_or(|other| !other.page.is(&by.page)) {
            return refuse(&by, "You are already talking in another window.");
        }
        match &mut self.phone {
            Phone::Busy { .. } => {
                self.end_call();
                self.phone = Phone::Ending { next: Some((offer, pointed, by)) };
                return;
            }
            Phone::Ending { next } => {
                if let Some((.., other)) = next.replace((offer, pointed, by)) {
                    other.over(None);
                }
                return;
            }
            Phone::Free => {}
        }
        if !self.wake().await {
            return by.over(None);
        }
        // Two voices at once would talk over each other.
        self.hush();
        if let Some(line) = &mut self.line {
            line.interrupted = true;
        }
        let Some(neopi) = &mut self.neopi else { return };
        match neopi.call(&offer) {
            Ok(call) => {
                self.calls += 1;
                // The numbers of another call are not said in this one.
                self.handed.clear();
                self.phone = Phone::Busy {
                    caller: by,
                    call,
                    nth: self.calls,
                    pointed,
                    turn: None,
                    view: self.hub.view(),
                    seen: super::chat_tools::note(&self.hub, &self.hub.view(), &[], None),
                    said_to: self.hub.turn(),
                    saying: None,
                };
            }
            Err(error) => {
                by.over(None);
                self.check(Err(error));
            }
        }
    }

    /// The caller has closed its microphone already. Without a number, it is gone, and any call of it is meant.
    pub(super) fn hang_up(&mut self, by: &Page, call: Option<u64>) {
        let meant = |caller: &Caller| caller.page.is(by) && call.is_none_or(|call| call == caller.call);
        self.engaged.take_if(|caller| meant(caller));
        self.hub.talks(self.engaged.is_some());
        match &mut self.phone {
            Phone::Busy { caller, .. } if meant(caller) => self.end_call(),
            Phone::Ending { next } => drop(next.take_if(|(.., caller)| meant(caller))),
            _ => {}
        }
    }

    fn end_call(&mut self) {
        let ended = std::mem::replace(&mut self.phone, Phone::Ending { next: None });
        self.cut_short(ended);
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.hang_up();
            self.check(sent);
        }
    }

    /// What the voice was just saying does not go on, or every viewport would wait for the rest of it.
    fn cut_short(&self, ended: Phone) {
        if let Phone::Busy { saying: Some((line, text)), .. } = ended {
            self.hub.say(&line, &text, true, false, false);
        }
    }

    /// There is no assistant any more, and with it no live conversation.
    pub(super) fn cut_off(&mut self) {
        let ended = std::mem::replace(&mut self.phone, Phone::Free);
        if let Phone::Busy { caller, .. } | Phone::Ending { next: Some((.., caller)) } = &ended {
            caller.over(None);
        }
        self.cut_short(ended);
    }

    pub(super) async fn live(&mut self, event: Live) {
        if event == Live::Free {
            if let Phone::Ending { next } = std::mem::replace(&mut self.phone, Phone::Free)
                && let Some((offer, pointed, caller)) = next
            {
                self.call_up(offer, pointed, caller).await;
            }
            return;
        }
        // What still comes from a conversation that is over does not count.
        let Phone::Busy { caller, call: current, nth, turn: last, view, seen, said_to, saying, .. } = &mut self.phone
        else {
            return;
        };
        let (caller, nth) = (caller.clone(), *nth);
        match event {
            Live::Answer { call, .. } if call != *current => {}
            Live::Answer { sdp: Ok(sdp), .. } => caller.tell("answer", json!({"sdp": sdp})),
            Live::Answer { sdp: Err(problem), .. } => {
                caller.over(Some(&format!("The live voice could not be reached: {problem}")));
                self.end_call();
            }
            Live::Ends { problem } => {
                let problem = problem.map(|problem| format!("The live voice ended: {problem}"));
                caller.over(problem.as_deref());
                self.end_call();
            }
            Live::Transcript { person: true, turn, text, done } => {
                if last.replace(turn) != Some(turn) {
                    (*view, *said_to) = (self.hub.view(), self.hub.turn());
                    *seen = super::chat_tools::note(&self.hub, view, &[], None);
                    // Its words make way for those of the person.
                    *saying = None;
                }
                self.put_off();
                let text = text.trim();
                if !text.is_empty() {
                    // Every conversation counts its turns from the start.
                    self.hub.tell(json!({"type": "heard", "text": text, "live": format!("{nth}-{turn}")}));
                }
                // A bare number is for the window that owns this call, while that shows a list the number can mean.
                // Each one is kept with what became of it until the live voice hands it on, whatever else is said
                // before that: the same number said again without a list is for the assistant.
                if done && let Some(n) = crate::windows::bare_open(text) {
                    self.handed.push((n, crate::windows::hand(text, &caller.page)));
                    // The live voice does not hand on everything, and what it left out long ago is not meant.
                    let old = self.handed.len().saturating_sub(HANDED);
                    self.handed.drain(..old);
                }
                match instant::find(text).filter(|_| done) {
                    Some(Action::Stop) => self.stop(None),
                    // The viewport may have hung up itself and called again, and that call is not meant. "Mute" can mean
                    // the voice or the microphone, and this makes both silent.
                    Some(Action::HangUp | Action::Viewport("silent")) => {
                        caller.over(None);
                        self.end_call();
                    }
                    // The voice is on already, but this window may have muted what it hears, and only this one can
                    // be meant. How the other voice reads aloud stays as it is.
                    Some(Action::Viewport("aloud")) => caller.page.tell(&json!({"type": "do", "what": "hear"})),
                    // They are talking already.
                    Some(Action::Call) => {}
                    // Part cover (browser lane): page words said in the live conversation of this window.
                    None => drop(done && crate::browser::words::heard_live(&self.hub, text, Some(&caller.page))),
                    // The words of a live conversation belong to the window that owns the call.
                    Some(_) => drop(at_once(&self.hub, text, &[], Some(&caller.page))),
                }
            }
            Live::Transcript { person: false, turn, text, done } => {
                let line = format!("live-{nth}-{turn}");
                self.hub.say(&line, &text, done, false, false);
                *saying = (!done).then_some((line, text));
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
        // Live words are handed over later than they were said, and another canvas may have been opened in between. So
        // they count for the one that was open when the person began to say them, and what is painted from here on
        // answers them, as with typed words that the assistant reads while it is busy.
        self.bound = match &self.phone {
            Phone::Busy { said_to, .. } => *said_to,
            _ => self.hub.turn(),
        };
        if begins {
            self.open += 1;
        }
        self.spoken = true;
        self.put_off();
        // A bare number that the window of this call was handed is done, too. Each one said is handed on once, so
        // only the oldest of that number is meant, and the others stay for the words that follow. Numbers said
        // before it were left out by the live voice, which hands words on in the order they were said.
        // groups (store): its sentences count as done only where they act at once.
        // Part cover (browser lane): page words that were carried out are done as well.
        let done: Vec<bool> = text
            .split("\n\n")
            .map(|said| {
                let number = crate::windows::bare_open(said);
                let at = number.and_then(|n| self.handed.iter().position(|(said, _)| *said == n));
                at.is_some_and(|at| self.handed.drain(..=at).next_back().is_some_and(|(_, done)| done))
                    || instant::find(said).is_some_and(|action| super::acts(&self.hub, &action))
                    || crate::browser::words::acted(&self.hub, said)
            })
            .collect();
        if idle && done.iter().all(|done| *done) {
            // That has been done already, and there is nothing to say about it.
            self.stopped = self.open;
            if let Some(neopi) = &mut self.neopi {
                let sent = neopi.stop();
                self.check(sent);
            }
            return;
        }
        let (view, pointed, then) = match &mut self.phone {
            Phone::Busy { caller, pointed, view, seen, .. } => {
                if !pointed.is_empty() {
                    caller.tell("taken", json!({}));
                }
                (view.clone(), std::mem::take(pointed), Some(seen.clone()))
            }
            _ => (self.hub.view(), vec![], None),
        };
        // Words can follow others before the assistant has looked, and it still has to know what those were about.
        let mut all = self.untold.take().map(|(_, pointed)| pointed).unwrap_or_default();
        all.extend(pointed);
        // chats: a row that was pointed at on a canvas that was put away since is no row of a chat of this one, even
        // if this one has a chat of the same name.
        if self.bound != self.hub.turn() {
            let stage = self.hub.picture();
            let chat = |surface: &str| stage.surface(surface).is_some_and(|s| s.module == crate::modules::chat::NAME);
            all.retain(|pointed| !chat(&pointed.surface));
        }
        // chats (tools): a call about a chat acts on its pages as they were when the person began to speak, news or not,
        // and on none that changed while an earlier answer was open.
        let mut seen = super::chat_tools::note(&self.hub, &view, &all, None);
        if let Some(then) = &then {
            seen = seen.begun(then);
        }
        self.seen = if idle { seen } else { seen.since(&self.seen) };
        if !all.is_empty() || self.hub.has_news(&view) || self.hub.marks.waiting(&view) {
            self.untold = Some((view, all));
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
