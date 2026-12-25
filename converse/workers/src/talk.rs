//! One job, from the prompt to the report.

use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use gruve_events::Outcome;
use gruve_neopi::NeoPi;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::rules::{TOOLS, decide};

/// Every sign of life counts as progress, also one more word of a long thought.
const WITHOUT_PROGRESS: Duration = Duration::from_secs(15 * 60);
/// A scout that finds nothing could go on for ever, and somebody pays for it.
const MOST_CALLS: usize = 100;
/// So long it can write its report after that.
const TO_REPORT: Duration = Duration::from_secs(5 * 60);
/// NeoPi reads at once, unless it hangs.
const TO_SEND: Duration = Duration::from_secs(60);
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
    /// Comes once for every job, in their order. When the scout is dropped, it does not come any
    /// more for the jobs that are left.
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

fn give_up(why: &str) -> Failure {
    Failure {
        outcome: Outcome::TimedOut,
        why: why.to_owned(),
    }
}

async fn send(neopi: &mut NeoPi, command: &Value, until: Instant) -> Result<(), Failure> {
    match timeout_at(until, neopi.send(command)).await {
        Ok(sent) => Ok(sent?),
        Err(_) => Err(give_up("The scout does not listen any more.")),
    }
}

/// Returns the report. After a failure, NeoPi can still be busy with the job. Each job of a NeoPi
/// needs a number of its own, so that nothing late is taken for its end.
pub async fn work(
    neopi: &mut NeoPi,
    number: usize,
    job: &Job,
    tell: &impl Fn(News),
) -> Result<String, Failure> {
    let id = format!("job-{number}");
    let pictures = job.pictures.iter().map(|jpeg| {
        json!({"type": "image", "mimeType": "image/jpeg", "data": BASE64_STANDARD.encode(jpeg)})
    });
    let prompt = json!({
        "id": id, "type": "prompt",
        "message": job.task, "images": pictures.collect::<Vec<_>>(),
    });
    send(neopi, &prompt, Instant::now() + TO_SEND).await?;

    let mut calls = 0;
    let mut last_moment = None;
    let mut report = String::new();
    loop {
        let silent = Instant::now() + WITHOUT_PROGRESS;
        let until = last_moment.map_or(silent, |it| silent.min(it));
        // A frame that is there already would come before the end of the time.
        let next = match Instant::now() < until {
            true => timeout_at(until, neopi.next_frame()).await.ok(),
            false => None,
        };
        let Some(frame) = next else {
            return Err(give_up(match last_moment {
                None => "The scout made no progress for 15 minutes.",
                Some(_) => "The scout looked at a hundred things and wrote no report.",
            }));
        };
        let frame = frame?;
        let is_ours = frame["id"] == id;

        match frame["type"].as_str().unwrap_or_default() {
            "tool_approval_request" => {
                calls += 1;
                if calls == MOST_CALLS {
                    last_moment = Some(Instant::now() + TO_REPORT);
                }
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
                let in_time = Instant::now() + TO_SEND;
                let until = last_moment.map_or(in_time, |it| in_time.min(it));
                send(neopi, &answer, until).await?;
            }
            "message_end" if frame["message"]["role"] == "assistant" => {
                report = read_text(&frame["message"]);
            }
            "response" if is_ours && frame["success"] != true => {
                return Err(name_failure(&frame["error"]));
            }
            // Whatever was said before that belongs to an earlier job.
            "response" if is_ours && frame["data"]["agentInvoked"] != false => report.clear(),
            // Then no result follows.
            "response" if is_ours => {
                return Err(name_failure(&json!("it did not begin")));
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
