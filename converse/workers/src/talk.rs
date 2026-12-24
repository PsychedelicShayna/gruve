//! One job, from the prompt to the report.

use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use gruve_events::Outcome;
use gruve_neopi::NeoPi;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::rules::{TOOLS, decide};

/// Every sign of life counts as progress, also one more word of a long thought.
const WITHOUT_PROGRESS: Duration = Duration::from_secs(15 * 60);
/// A scout that finds nothing could go on for ever, and somebody pays for it.
const MOST_CALLS: usize = 100;
const ENOUGH: &str = "You have looked at enough. Write your report now, with what you have.";

/// What one worker is asked to do.
#[derive(Clone, Debug, Default)]
pub struct Job {
    pub task: String,
    /// JPEG files, which come with the task.
    pub pictures: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// What it does right now, in one line.
    Progress(String),
    /// Comes once for every job, in their order.
    Ended { outcome: Outcome, report: String },
}

/// Why there is no report.
pub struct Failure {
    pub outcome: Outcome,
    pub why: String,
}

impl From<anyhow::Error> for Failure {
    fn from(why: anyhow::Error) -> Self {
        Failure {
            outcome: Outcome::Failed,
            why: format!("The scout broke down: {why:#}"),
        }
    }
}

/// To be done once, before the first job. Fails if the scout could do more than it should.
pub async fn greet(neopi: &mut NeoPi) -> anyhow::Result<()> {
    neopi.begin().await?;
    // Without it, NeoPi would show its questions to somebody who is not there.
    neopi
        .request(json!({"type": "set_approval_handler", "handler": "host"}))
        .await?;
    neopi.check_tools(TOOLS.into()).await?;
    neopi
        .choose_events(&["message_update", "message_end"])
        .await
}

/// Returns the report. After a failure, NeoPi can still be busy with the job.
pub async fn work(neopi: &mut NeoPi, job: &Job, tell: &impl Fn(News)) -> Result<String, Failure> {
    let pictures = job.pictures.iter().map(|jpeg| {
        json!({"type": "image", "mimeType": "image/jpeg", "data": BASE64_STANDARD.encode(jpeg)})
    });
    let prompt = json!({
        "id": "job", "type": "prompt",
        "message": job.task, "images": pictures.collect::<Vec<_>>(),
    });
    neopi.send(&prompt).await?;

    let mut calls = 0;
    let mut report = String::new();
    loop {
        let Ok(frame) = timeout(WITHOUT_PROGRESS, neopi.next_frame()).await else {
            return Err(Failure {
                outcome: Outcome::TimedOut,
                why: "The scout made no progress for 15 minutes.".to_owned(),
            });
        };
        let frame = frame?;
        let is_ours = frame["id"] == "job";

        match frame["type"].as_str().unwrap_or_default() {
            "tool_approval_request" => {
                calls += 1;
                let tool = frame["toolName"].as_str().unwrap_or_default();
                let decided = match calls > MOST_CALLS {
                    true => Err(ENOUGH),
                    false => decide(tool, &frame["args"]),
                };
                let mut answer = json!({"type": "tool_approval_response", "id": frame["id"]});
                match decided {
                    Ok(line) => {
                        answer["decision"] = json!("allow_once");
                        tell(News::Progress(line));
                    }
                    Err(why) => {
                        answer["decision"] = json!("deny");
                        answer["reason"] = json!(why);
                    }
                }
                neopi.send(&answer).await?;
            }
            "message_end" if frame["message"]["role"] == "assistant" => {
                report = read_text(&frame["message"]);
            }
            "response" if is_ours && frame["success"] != true => {
                return Err(name_failure(&frame["error"]));
            }
            "prompt_result" if is_ours => {
                return match frame["status"] == "completed" {
                    true if !report.trim().is_empty() => Ok(report),
                    true => Err(name_failure(&json!("it ended without a word"))),
                    false => Err(name_failure(&frame["error"]["message"])),
                };
            }
            _ => {}
        }
    }
}

fn read_text(message: &Value) -> String {
    let blocks = message["content"].as_array().into_iter().flatten();
    let texts = blocks.filter(|it| it["type"] == "text");
    texts.filter_map(|it| it["text"].as_str()).collect()
}

fn name_failure(why: &Value) -> Failure {
    let why = why.as_str().unwrap_or("nobody said why");
    Failure {
        outcome: Outcome::Failed,
        why: format!("The scout did not finish: {why}"),
    }
}

#[cfg(test)]
mod tests;
