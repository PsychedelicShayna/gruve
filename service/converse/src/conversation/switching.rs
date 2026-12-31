//! Leaving one conversation for another while the service runs.
//!
//! The machine only knows "fresh": it ends what goes on, and asks NeoPi for a new session before
//! the next order. Opening an older conversation is the same to it. The difference is a wish on
//! disk, which makes NeoPi open the older session file instead of an empty one.

use gruve_events::{Command, EarState, Event};
use gruve_neopi::Conversation as Session;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Conversation;
use crate::complain::complain;
use crate::conversations::{Conversations, Listed, Wanted, Who};
use crate::live::Changed;

/// What a person or an assistant asks for over the socket.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// By number, or by a title that only one conversation has.
    Open {
        which: String,
        /// Wait until nothing is under way. An assistant asks from inside the conversation
        /// that is left, so its own turn has to end first.
        #[serde(default)]
        after_turn: bool,
    },
    New {
        #[serde(default)]
        after_turn: bool,
    },
    Rename {
        which: String,
        title: String,
    },
    /// Give up a change that still waits.
    Stay,
}

impl Conversation {
    /// Opt in before running the service. `sessions` is Number One's session folder.
    pub fn keep_conversations(&mut self, conversations: Conversations, sessions: Session) {
        self.conversations = Some(conversations);
        self.sessions = Some(sessions);
    }

    pub(super) fn list_conversations(&mut self) -> Vec<Listed> {
        self.conversations
            .as_mut()
            .map(|all| all.list(true))
            .unwrap_or_default()
    }

    /// The number and title of the open conversation, without reading any session file.
    pub(super) fn name_open_conversation(&self) -> Option<(u32, String)> {
        let all = self.conversations.as_ref()?;
        let id = all.open()?;
        Some((id, all.title(id)))
    }

    /// Why the conversation cannot be left right now. A change would cut it off.
    fn find_what_is_under_way(&self) -> Option<&'static str> {
        if let Some(live) = &self.live {
            if live.status.phase.active() {
                return Some("A Live call is under way. End it first.");
            }
            if live.status.backend_busy {
                return Some("Epsilon is still working. Wait until it is done.");
            }
        }
        let now = self.machine.snapshot();
        if !matches!(now.ear, EarState::Off | EarState::Asleep) {
            return Some("An order is still being heard. Finish it first.");
        }
        if now.speaking.is_some() {
            return Some("Number One is still speaking. Wait, or say stop first.");
        }
        // An order does not rest until it is carried out.
        let working = !now.utterances.is_empty() || now.run_open || !now.workers.is_empty();
        if working || self.is_waiting() {
            return Some("Number One is still working. Wait until it is done, or say stop first.");
        }
        None
    }

    pub(super) fn change_conversation(&mut self, change: Change) -> Result<Value, String> {
        let Some(all) = &mut self.conversations else {
            return Err("This assistant keeps no conversations.".to_owned());
        };
        match change {
            Change::Stay => {
                let text = match self.scheduled.take() {
                    Some(_) => "This conversation stays open.",
                    None => "No change was waiting.",
                };
                Ok(json!({"text": text}))
            }
            Change::Rename { which, title } => {
                let id = all.find(&which)?;
                let title = all.rename(id, &title)?;
                let text = format!("Conversation {id} is called “{title}” now.");
                Ok(json!({"id": id, "title": title, "text": text}))
            }
            Change::Open { which, after_turn } => {
                let id = all.find(&which)?;
                if all.open() == Some(id) {
                    return Err("That conversation is already open.".to_owned());
                }
                if let Some(pid) = all.find_holder(id) {
                    return Err(format!(
                        "NeoPi process {pid} has that conversation open. Close it there first."
                    ));
                }
                let name = format!("“{}”", all.title(id));
                self.begin_change(Some(id), after_turn, &name)
            }
            Change::New { after_turn } => self.begin_change(None, after_turn, "A new conversation"),
        }
    }

    fn begin_change(
        &mut self,
        target: Option<u32>,
        after_turn: bool,
        name: &str,
    ) -> Result<Value, String> {
        match self.find_what_is_under_way() {
            Some(why) if !after_turn => Err(why.to_owned()),
            Some(_) => {
                self.scheduled = Some(target);
                let text = format!(
                    "{name} opens as soon as nothing is under way: after this turn and what it says, or after the Live call. Until then this conversation goes on."
                );
                Ok(json!({"waits": true, "text": text}))
            }
            None => {
                self.scheduled = None;
                self.switch_to(target);
                Ok(json!({"waits": false, "text": format!("{name} is open.")}))
            }
        }
    }

    /// Leaves the conversation now. Without a target, a new one begins.
    fn switch_to(&mut self, target: Option<u32>) {
        self.opening = Some(target);
        let command = Command::Fresh;
        self.take(Event::User { command }, None);
        self.opening = None;
    }

    /// Opens what an assistant asked for during its own turn, once that turn is over.
    pub(super) fn open_what_waits(&mut self) {
        if self.scheduled.is_none() || self.find_what_is_under_way().is_some() {
            return;
        }
        let Some(target) = self.scheduled.take() else {
            return;
        };
        // A terminal may have taken it meanwhile.
        let holder = target.and_then(|id| self.conversations.as_ref()?.find_holder(id));
        if let Some(pid) = holder {
            let text = format!(
                "NeoPi process {pid} has that conversation open now. This conversation stays open."
            );
            let notice = Event::Notice {
                text,
                hint: None,
                problem: None,
            };
            self.publish(notice, None, self.now());
            return;
        }
        self.switch_to(target);
    }

    /// Follows every event that is published, whoever asked for the change: a spoken "fresh
    /// conversation" has to end up in the list like one from the menu.
    pub(super) fn follow_conversations(&mut self, event: &Event) {
        let Some(all) = &mut self.conversations else {
            return;
        };
        match event {
            Event::NewSessionWanted => {
                let older = all.begin(self.opening.take().flatten());
                if let Some(sessions) = &self.sessions
                    && let Err(why) = sessions.open_next(older.as_deref())
                {
                    complain("noting the conversation to open", format!("{why:#}"));
                }
            }
            // Its NeoPi has noted the session file by now.
            Event::NewSessionDone { ok: true } => {
                all.arrived(Who::NumberOne);
            }
            Event::AgentUp => all.started(Who::NumberOne),
            // "Stop" also stops what was going to happen.
            Event::User {
                command: Command::Stop,
            } => self.scheduled = None,
            _ => return,
        }
        if matches!(event, Event::NewSessionWanted) {
            self.epsilon_stuck = false;
        }
        self.follow_with_epsilon();
    }

    /// Epsilon has a NeoPi of its own, which the machine knows nothing about. It follows into
    /// the open conversation as soon as it is free: at once if it idles, and otherwise after
    /// its call or its turn.
    pub(super) fn follow_with_epsilon(&mut self) {
        let (Some(all), Some(live)) = (&mut self.conversations, &self.live) else {
            return;
        };
        if self.epsilon_changing || self.epsilon_stuck || !live.is_free() {
            return;
        }
        // It notes its session before it is ready, and after every change.
        all.arrived(Who::Epsilon);
        let target = match all.wanted() {
            Wanted::Nothing => return,
            Wanted::Open(file) => Some(file),
            Wanted::New => None,
        };
        self.epsilon_changing = live.change_session(target);
    }

    pub(super) fn epsilon_changed(&mut self, changed: Changed) {
        self.epsilon_changing = false;
        match changed {
            Changed::Done => {}
            // Its call or its turn ends with another change, which asks again.
            Changed::Later => return,
            Changed::Failed(why) => {
                self.epsilon_stuck = true;
                let text = format!("Epsilon stays in the conversation from before. {why}");
                let notice = Event::Notice {
                    text,
                    hint: None,
                    problem: None,
                };
                self.publish(notice, None, self.now());
                return;
            }
        }
        self.follow_with_epsilon();
    }
}
