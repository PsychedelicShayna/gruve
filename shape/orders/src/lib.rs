//! Repairs what the speech recogniser got wrong in a spoken order, before the assistant gets it.
//!
//! A model does that, and models like to answer, shorten and guess. So its text only counts if
//! [`says_the_same`] finds nothing lost, moved or invented. Otherwise the order goes out as it was
//! heard.

mod check;
mod sound;
mod words;

use std::time::Duration;

use gruve_events::{Event, Problem, UttId};
use gruve_openrouter::{Connection, Key};
use serde_json::{Value, json};

pub use check::says_the_same;

const INSTRUCTIONS: &str = include_str!("../instructions.md");

/// The conversation machine waits four seconds and then goes on without the repair.
const LIMIT: Duration = Duration::from_millis(3_500);

/// Where the words go.
#[derive(Clone)]
pub struct Service {
    pub url: String,
    pub model: String,
    pub key: Key,
}

impl Service {
    /// `model` is a name that OpenRouter knows. It should be one that answers without thinking
    /// first, because the person waits.
    pub fn new(model: String, key: Key) -> Self {
        Self {
            url: "https://openrouter.ai/api/v1/chat/completions".to_owned(),
            model,
            key,
        }
    }
}

/// The text of an answer that is complete and that nobody refused.
fn find_text(reply: &Value) -> Option<&str> {
    let choice = reply.get("choices")?.get(0)?;
    let message = choice.get("message")?;
    let is_empty = |it: Option<&Value>| it.is_none_or(|it| it.is_null() || it == "");
    let is_complete = choice.get("finish_reason")? == "stop"
        && is_empty(reply.get("error"))
        && is_empty(choice.get("error"))
        && is_empty(message.get("refusal"));
    let text = message.get("content")?.as_str()?.trim();
    (is_complete && !text.is_empty()).then_some(text)
}

pub struct Shaper {
    model: String,
    connection: Connection,
}

impl Shaper {
    /// Asks nothing yet.
    pub fn new(service: Service) -> Result<Self, Problem> {
        let Service { url, model, key } = service;
        let connection = Connection::open(url, key, LIMIT)?;
        Ok(Self { model, connection })
    }

    async fn repair(&self, raw: &str) -> Result<String, Problem> {
        let request = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": INSTRUCTIONS},
                {"role": "user", "content": raw},
            ],
            "temperature": 0,
            // Much more than the order itself would be something else.
            "max_tokens": raw.len() + 100,
            // Nobody who keeps the words to train on them.
            "provider": {"data_collection": "deny"},
        });
        let reply = self.connection.ask(&request).await?;
        let repaired = find_text(&reply).ok_or(Problem::Unknown)?;
        match says_the_same(raw, repaired) {
            true => Ok(repaired.to_owned()),
            false => Err(Problem::Unknown),
        }
    }

    /// Returns `shaped` or `shape.failed`. To withdraw the order, for example because more was
    /// said, drop the future.
    pub async fn shape(&self, utt: UttId, raw: &str) -> Event {
        match self.repair(raw).await {
            Ok(text) => Event::Shaped { utt, text },
            Err(problem) => Event::ShapeFailed { utt, problem },
        }
    }
}
