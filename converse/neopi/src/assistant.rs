//! The assistant that directs a hands-free conversation: carries out what the conversation
//! machine asks of it, and reports what it does as events.

use std::collections::VecDeque;

use anyhow::Context;
use gruve_events::{CallId, Event, Problem, PromptId};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::listener::{Listener, WANTED_EVENTS, name_prompt};
use crate::{Conversation, NeoPi};

fn remember_session(conversation: &Conversation, state: &Value) -> anyhow::Result<()> {
    let file = state["sessionFile"]
        .as_str()
        .context("NeoPi keeps no session file")?;
    conversation.remember(file)
}

/// How a prompt reaches an assistant that is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// At the next opportunity. For orders.
    Interrupt,
    /// When the turn is over. For news.
    AfterTurn,
}

pub struct Assistant {
    neopi: NeoPi,
    conversation: Option<Conversation>,
    listener: Listener,
    /// Read, and not yet handed out.
    events: VecDeque<Event>,
    /// The session has changed, and its file is not noted yet.
    is_session_new: bool,
    /// Why it ended, once it has.
    ended: Option<String>,
}

impl Assistant {
    /// Greets NeoPi. The first event is `agent.up`. `conversation` is the one it was launched
    /// with.
    pub async fn start(
        mut neopi: NeoPi,
        conversation: Option<Conversation>,
    ) -> anyhow::Result<Self> {
        neopi.greet(gruve_orders::tools(), &WANTED_EVENTS).await?;

        if let Some(conversation) = &conversation {
            let state = neopi.request(json!({"type": "get_state"})).await?;
            remember_session(conversation, &state)?;
        }

        Ok(Self {
            neopi,
            conversation,
            listener: Listener::default(),
            events: VecDeque::from([Event::AgentUp]),
            is_session_new: false,
            ended: None,
        })
    }

    pub async fn prompt(
        &mut self,
        prompt: PromptId,
        message: &str,
        delivery: Delivery,
    ) -> anyhow::Result<()> {
        let delivery = match delivery {
            Delivery::Interrupt => "steer",
            Delivery::AfterTurn => "followUp",
        };
        self.listener.expect(prompt);
        self.neopi
            .send(&json!({
                "id": name_prompt(prompt), "type": "prompt",
                "message": message, "streamingBehavior": delivery,
            }))
            .await
    }

    /// Ends the turn, together with prompts that still wait. A plain `abort` would go on with
    /// those.
    pub async fn stop(&mut self) -> anyhow::Result<()> {
        self.neopi
            .send(&json!({"type": "abort_and_restore_queue"}))
            .await
    }

    /// Gives up on a request that NeoPi would repeat later.
    pub async fn abort_retry(&mut self) -> anyhow::Result<()> {
        self.neopi.send(&json!({"type": "abort_retry"})).await
    }

    /// Asks for a sign of life. The answer arrives as `agent.alive`.
    pub async fn probe(&mut self) -> anyhow::Result<()> {
        self.neopi
            .send(&json!({"id": "probe", "type": "get_state"}))
            .await
    }

    /// Forgets the conversation. The tools stay.
    pub async fn new_session(&mut self) -> anyhow::Result<()> {
        self.neopi
            .send(&json!({"id": "new_session", "type": "new_session"}))
            .await?;
        // NeoPi answers in order, so this names the new session.
        self.neopi
            .send(&json!({"id": "session", "type": "get_state"}))
            .await
    }

    /// Answers a tool call. If NeoPi no longer waits for it, nothing happens.
    pub async fn answer(&mut self, call: &CallId, text: &str, error: bool) -> anyhow::Result<()> {
        let Some(id) = self.listener.take_call(call) else {
            return Ok(());
        };
        let result = json!({"content": [{"type": "text", "text": text}]});
        self.neopi
            .send(&json!({
                "type": "host_tool_result", "id": id, "result": result, "isError": error,
            }))
            .await
    }

    /// The next event. The last one is `agent.down`; after it there is nothing. May be dropped
    /// halfway by `select!`.
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            if self.ended.is_some() {
                return None;
            }

            match self.neopi.next_frame().await {
                Ok(frame) => {
                    self.events
                        .extend(self.listener.read(&frame, Instant::now()));
                    self.read_new_session(&frame);
                }
                Err(why) => {
                    self.ended = Some(format!("{why:#}"));
                    self.events.push_back(Event::AgentDown {
                        problem: Problem::Agent,
                    });
                }
            }
        }
    }

    /// Why it ended, for the log.
    pub fn why_it_ended(&self) -> Option<&str> {
        self.ended.as_deref()
    }

    /// A new session is done when its file is noted. If GRUVE stopped before that, the next
    /// start would bring the old conversation back.
    fn read_new_session(&mut self, frame: &Value) {
        if frame["type"] != "response" {
            return;
        }

        match frame["id"].as_str() {
            Some("new_session") => {
                self.is_session_new =
                    frame["success"] == true && frame["data"]["cancelled"] != true;
                if !self.is_session_new {
                    self.events.push_back(Event::NewSessionDone { ok: false });
                }
            }
            Some("session") if self.is_session_new => {
                self.is_session_new = false;
                let is_noted = match &self.conversation {
                    Some(conversation) => remember_session(conversation, &frame["data"]).is_ok(),
                    None => true,
                };
                self.events.extend(self.listener.end_turn());
                self.events
                    .push_back(Event::NewSessionDone { ok: is_noted });
            }
            _ => {}
        }
    }
}
