//! The assistant that directs a hands-free conversation: carries out what the conversation
//! machine asks of it, and reports what it does as events.

use std::collections::VecDeque;

use anyhow::{Context, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use gruve_events::{CallId, Compaction, Event, Problem, PromptId};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::listener::{Heard, Listener, WANTED_EVENTS, find_command, name_command, name_prompt};
use crate::{Conversation, Launch, NeoPi};

/// The command that withdraws prompts which still wait. A plain `abort` would go on with those.
const STOP: &str = "abort_and_restore_queue";

fn remember_session(conversation: &Conversation, state: &Value) -> anyhow::Result<()> {
    let file = state["sessionFile"]
        .as_str()
        .context("NeoPi keeps no session file")?;
    conversation.remember(file)
}

/// How a prompt reaches an assistant that is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Steer at the next opportunity without losing the running turn.
    Interrupt,
    /// When the turn is over. For news.
    AfterTurn,
    /// Explicitly stop the foreground turn and submit a replacement.
    AbortAndPrompt,
}

pub struct Assistant {
    neopi: NeoPi,
    conversation: Option<Conversation>,
    listener: Listener,
    /// Read, and not yet handed out.
    events: VecDeque<Heard>,
    /// The session has changed, and its file is not noted yet.
    is_session_new: bool,
    /// The change of session that is under way opens an older session.
    is_opening: bool,
    /// The provider and the model that it runs with. An older session would bring back its own.
    model: Option<(String, String)>,
    /// Why it ended, once it has.
    ended: Option<String>,
}

impl Assistant {
    /// Starts NeoPi. The first event is `agent.up`. Here and below, `cause` is the number of the
    /// event that led to the command, and the answer comes back with it.
    ///
    /// The methods that send something must not be dropped halfway, or NeoPi would receive half
    /// a command.
    pub async fn launch(launch: &Launch, cause: u64) -> anyhow::Result<Self> {
        Self::start(NeoPi::launch(launch)?, launch.conversation.clone(), cause).await
    }

    /// Greets a NeoPi that runs already. `conversation` is the one it was launched with.
    pub async fn start(
        mut neopi: NeoPi,
        conversation: Option<Conversation>,
        cause: u64,
    ) -> anyhow::Result<Self> {
        let state = neopi.greet(gruve_orders::tools(), &WANTED_EVENTS).await?;
        ensure!(neopi.can(STOP), "this NeoPi is too old: it has no {STOP}");

        if let Some(conversation) = &conversation {
            remember_session(conversation, &state)?;
        }
        let model = &state["model"];
        let model = model["provider"]
            .as_str()
            .zip(model["id"].as_str())
            .map(|(provider, id)| (provider.to_owned(), id.to_owned()));

        Ok(Self {
            neopi,
            conversation,
            listener: Listener::default(),
            events: VecDeque::from([Heard {
                event: Event::AgentUp,
                cause: Some(cause),
            }]),
            is_session_new: false,
            is_opening: false,
            model,
            ended: None,
        })
    }

    pub async fn prompt(
        &mut self,
        prompt: PromptId,
        message: &str,
        delivery: Delivery,
        cause: u64,
    ) -> anyhow::Result<()> {
        self.prompt_with_image(prompt, message, delivery, cause, None)
            .await
    }

    /// Include the requested screen region in the same turn. No second
    /// prompt, temporary filename or unconfirmed preview is needed.
    pub async fn prompt_with_image(
        &mut self,
        prompt: PromptId,
        message: &str,
        delivery: Delivery,
        cause: u64,
        jpeg: Option<&[u8]>,
    ) -> anyhow::Result<()> {
        self.listener.expect(prompt);
        let mut command = json!({
            "id": name_prompt(prompt, cause), "type": "prompt",
            "message": message,
        });
        match delivery {
            Delivery::Interrupt => command["streamingBehavior"] = json!("steer"),
            Delivery::AfterTurn => command["streamingBehavior"] = json!("followUp"),
            Delivery::AbortAndPrompt => command["type"] = json!("abort_and_prompt"),
        }
        if let Some(image) = jpeg {
            command["images"] = json!([{
                "type": "image", "mimeType": "image/jpeg", "data": BASE64_STANDARD.encode(image)
            }]);
        }
        self.neopi.send(&command).await
    }

    /// Ends the turn, together with prompts that still wait.
    pub async fn stop(&mut self) -> anyhow::Result<()> {
        self.neopi.send(&json!({"type": STOP})).await
    }

    /// Gives up on a request that NeoPi would repeat later.
    pub async fn abort_retry(&mut self) -> anyhow::Result<()> {
        self.neopi.send(&json!({"type": "abort_retry"})).await
    }

    /// Asks for a sign of life. The answer arrives as `agent.alive`, whatever else is going on.
    pub async fn probe(&mut self, cause: u64) -> anyhow::Result<()> {
        self.neopi
            .send(&json!({"id": name_command("probe", cause), "type": "get_state"}))
            .await
    }

    /// Summarise the current session through the very same RPC connection.
    pub async fn compact(&mut self, cause: u64) -> anyhow::Result<()> {
        self.neopi
            .send(&json!({"id": name_command("compact", cause), "type": "compact"}))
            .await
    }

    /// Leaves the conversation for an empty one, or for the older one that was asked for with
    /// [`Conversation::open_next`]. The tools stay.
    pub async fn new_session(&mut self, cause: u64) -> anyhow::Result<()> {
        let older = self.conversation.as_ref().and_then(Conversation::find_next);
        self.is_opening = older.is_some();
        let mut command = json!({"id": name_command("new_session", cause), "type": "new_session"});
        if let Some(file) = older {
            command["type"] = json!("switch_session");
            command["sessionPath"] = json!(file);
            if let Some((provider, id)) = &self.model {
                command["provider"] = json!(provider);
                command["modelId"] = json!(id);
            }
        }
        self.neopi.send(&command).await?;
        // NeoPi answers in order, so this names the new session.
        self.neopi
            .send(&json!({"id": name_command("session", cause), "type": "get_state"}))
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
    pub async fn next(&mut self) -> Option<Heard> {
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
                    self.read_session_response(&frame);
                }
                Err(why) => {
                    self.ended = Some(format!("{why:#}"));
                    self.events.push_back(Heard {
                        event: Event::AgentDown {
                            problem: Problem::Agent,
                        },
                        cause: None,
                    });
                }
            }
        }
    }

    /// Ends NeoPi. Afterwards another one can go on with the conversation at once.
    pub async fn end(self) -> anyhow::Result<()> {
        self.neopi.end().await
    }

    /// Why it ended, for the log.
    pub fn why_it_ended(&self) -> Option<&str> {
        self.ended.as_deref()
    }

    /// A new session is done when its file is noted. If GRUVE stopped before that, the next
    /// start would bring the old conversation back.
    fn read_session_response(&mut self, frame: &Value) {
        if frame["type"] != "response" {
            return;
        }
        let Some((kind, cause)) = find_command(frame) else {
            return;
        };

        let events = match kind {
            "compact" => {
                let error = frame["error"].as_str().unwrap_or("").to_ascii_lowercase();
                let result = if frame["success"] == true {
                    Compaction::Summarised
                } else if error.contains("nothing to compact")
                    || error.contains("already compacted")
                {
                    Compaction::Unneeded
                } else {
                    Compaction::Failed
                };
                vec![Event::CompactDone { result }]
            }
            "new_session" => {
                // The wish is used up, whatever came of it.
                let was_opening = std::mem::take(&mut self.is_opening);
                if was_opening && let Some(conversation) = &self.conversation {
                    let _ = conversation.open_next(None);
                }
                self.is_session_new =
                    frame["success"] == true && frame["data"]["cancelled"] != true;
                if self.is_session_new {
                    return;
                }
                if was_opening {
                    // NeoPi keeps the session it had. Staying there is better than an empty one
                    // that nobody asked for, so the change counts as done.
                    let text = if frame["code"] == "session_in_use" {
                        "That conversation is open in another NeoPi. Close it there and open it again. You are still in the conversation from before."
                    } else {
                        "That conversation could not be opened. You are still in the conversation from before."
                    };
                    let notice = Event::Notice {
                        text: text.to_owned(),
                        hint: None,
                        problem: None,
                    };
                    vec![notice, Event::NewSessionDone { ok: true }]
                } else {
                    vec![Event::NewSessionDone { ok: false }]
                }
            }
            "session" if self.is_session_new => {
                self.is_session_new = false;
                let ok = match &self.conversation {
                    Some(conversation) => remember_session(conversation, &frame["data"]).is_ok(),
                    None => true,
                };
                let ended = self.listener.end_turn();
                ended
                    .into_iter()
                    .chain([Event::NewSessionDone { ok }])
                    .collect()
            }
            _ => return,
        };

        let cause = Some(cause);
        self.events
            .extend(events.into_iter().map(|event| Heard { event, cause }));
    }
}
