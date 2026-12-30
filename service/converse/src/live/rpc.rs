use super::{LiveCommand, Notify, Phase, Update};
use anyhow::{Context, ensure};
use gruve_neopi::{Launch, NeoPi};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};

type Requests = mpsc::UnboundedReceiver<(u64, LiveCommand)>;

fn hang_up_tool() -> Value {
    json!({
        "name":"end_live_call", "label":"End this voice call",
        "description":"Use when the latest human speech expresses intent to end this call. Close only the voice connection. Keep the backend and jobs running. Quote a short, distinctive, verbatim excerpt of that latest speech.",
        "parameters":{"type":"object","properties":{"quote":{"type":"string","minLength":1,"maxLength":512}},"required":["quote"],"additionalProperties":false}
    })
}

async fn connect(pi: &mut NeoPi, launch: &Launch) -> anyhow::Result<()> {
    let state = pi
        .greet(
            vec![hang_up_tool()],
            &[
                "agent_start",
                "agent_end",
                "agent_pause",
                "message_start",
                "message_update",
                "message_end",
            ],
        )
        .await?;
    let model = &state["model"];
    let selector = format!(
        "{}/{}",
        model["provider"].as_str().unwrap_or_default(),
        model["id"].as_str().unwrap_or_default()
    );
    ensure!(
        launch.model.as_ref() == Some(&selector) && state["thinkingLevel"] == launch.thinking,
        "Unexpected backend selection"
    );
    let file = state["sessionFile"].as_str().context("No Live session")?;
    launch
        .conversation
        .as_ref()
        .context("No Live store")?
        .remember(file)?;
    Ok(())
}

pub(super) async fn run(launch: Launch, voice: String, commands: Requests, notify: Notify) {
    let Ok(mut pi) = NeoPi::launch_live(&launch) else {
        notify.tell(Update::Offline("Cannot start NeoPi for Live."));
        return;
    };
    let ready = timeout(Duration::from_secs(45), connect(&mut pi, &launch)).await;
    if !matches!(ready, Ok(Ok(()))) {
        // Raw errors may include a path, transcript or the provider response.
        let _ = pi.end().await;
        notify.tell(Update::Offline(
            "NeoPi could not confirm the Live model, session and tools.",
        ));
        return;
    }
    notify.tell(Update::Phase(0, Phase::Ready, None));
    let result = drive(&mut pi, &voice, commands, &notify).await;
    let _ = pi.end().await;
    if result.is_err() {
        notify.tell(Update::Offline(
            "Live disconnected. Restart the voice service to reconnect.",
        ));
    }
}

/// Only the active call's most recent utterance can authorize its own end.
/// Intent is decided by the backend. The host has no list of goodbye words.
fn normalized(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

struct Call<'a> {
    notify: &'a Notify,
    epoch: u64,
    phase: Phase,
    latest: String,
    transcripts: super::captions::Transcripts,
    mute_request: Option<bool>,
    mute_serial: u64,
    deadline: Option<Instant>,
    failure: Option<&'static str>,
}

impl<'a> Call<'a> {
    fn new(notify: &'a Notify) -> Self {
        Self {
            notify,
            epoch: 0,
            phase: Phase::Ready,
            latest: String::new(),
            transcripts: Default::default(),
            deadline: None,
            failure: None,
            mute_request: None,
            mute_serial: 0,
        }
    }

    fn set(&mut self, phase: Phase) {
        if self.phase != phase {
            self.phase = phase;
            self.notify
                .tell(Update::Phase(self.epoch, phase, self.failure));
        }
    }

    fn connected(&self) -> bool {
        matches!(
            self.phase,
            Phase::Listening | Phase::Speaking | Phase::Working | Phase::Muted
        )
    }

    fn id(&self, kind: &str) -> String {
        format!("call-{}-{kind}", self.epoch)
    }

    async fn stop(&mut self, pi: &mut NeoPi, problem: Option<&'static str>) -> anyhow::Result<()> {
        if !self.phase.active() || self.phase == Phase::Ending {
            return Ok(());
        }
        self.latest.clear();
        self.transcripts = Default::default();
        self.mute_request = None;
        self.failure = problem;
        self.deadline = Some(Instant::now() + Duration::from_secs(6));
        self.set(Phase::Ending);
        pi.send(&json!({"type":"live_stop","id":self.id("stop")}))
            .await
    }

    async fn control(
        &mut self,
        pi: &mut NeoPi,
        voice: &str,
        epoch: u64,
        command: LiveCommand,
    ) -> anyhow::Result<()> {
        match command {
            LiveCommand::Start if !self.phase.active() && epoch > self.epoch => {
                self.epoch = epoch;
                self.latest.clear();
                self.failure = None;
                self.deadline = Some(Instant::now() + Duration::from_secs(30));
                self.set(Phase::Connecting);
                pi.send(&json!({"type":"live_start","id":self.id("start"),"voice":voice}))
                    .await
            }
            LiveCommand::Stop if epoch == self.epoch => self.stop(pi, None).await,
            LiveCommand::Mute | LiveCommand::Unmute if epoch == self.epoch && self.connected() => {
                let muted = command == LiveCommand::Mute;
                self.mute_serial += 1;
                self.mute_request = Some(muted);
                self.deadline = Some(Instant::now() + Duration::from_secs(4));
                pi.send(&json!({"type":"live_mute","id":self.id(&format!("mute-{}",self.mute_serial)),"muted": muted})).await
            }
            _ => Ok(()),
        }
    }

    async fn tool(&mut self, pi: &mut NeoPi, frame: &Value) -> anyhow::Result<()> {
        let quote = frame["arguments"]["quote"]
            .as_str()
            .filter(|s| s.chars().count() <= 512)
            .map(normalized)
            .unwrap_or_default();
        let allowed = frame["toolName"] == "end_live_call"
            && self.connected()
            && !quote.is_empty()
            && format!(" {} ", self.latest).contains(&format!(" {quote} "));
        let text = if allowed {
            self.stop(pi, None).await?;
            "Closing voice only. Keep the session and all jobs. No further speech."
        } else {
            "No matching current user utterance. Do not retry a stale hang-up."
        };
        pi.send(
            &json!({"type":"host_tool_result","id":frame["id"],"isError":!allowed,
            "result":{"content":[{"type":"text","text":text}]}}),
        )
        .await
    }

    async fn frame(&mut self, pi: &mut NeoPi, voice: &str, frame: Value) -> anyhow::Result<()> {
        let kind = frame["type"].as_str().unwrap_or_default();
        if self.phase.active() && self.phase != Phase::Ending {
            if kind == "message_start"
                && self.notify.debug.load(std::sync::atomic::Ordering::Acquire)
                && frame["message"]["role"] == "custom"
                && frame["message"]["customType"] == "live-delegation"
                && let Some(raw) = frame["message"]["content"].as_str()
            {
                self.notify
                    .tell(Update::Handoff(self.epoch, raw.to_owned()));
            }
            let caption = match kind {
                "live_transcript" => self.transcripts.speech(&frame),
                "message_start" | "message_update" | "message_end" | "agent_end"
                | "agent_pause" => self.transcripts.backend(&frame),
                _ => None,
            };
            if let Some(caption) = caption {
                if caption.source == gruve_events::LiveSource::User {
                    self.latest.clear();
                    if caption.settled {
                        self.latest = normalized(frame["text"].as_str().unwrap_or_default());
                    }
                }
                self.notify.tell(Update::Caption(self.epoch, caption));
            }
        }
        match kind {
            "agent_start" => self.notify.tell(Update::Busy(true)),
            "agent_end" | "agent_pause" => self.notify.tell(Update::Busy(false)),
            "host_tool_call" => self.tool(pi, &frame).await?,
            "live_end" if self.phase.active() => {
                // The terminal event precedes release of the controller. Wait
                // for the stop receipt before admitting another wake.
                let problem = frame
                    .get("error")
                    .map(|_| "Call disconnected. Say the wake phrase to reconnect.");
                self.stop(pi, problem).await?;
            }
            // Older RPC peers may omit the turn counter. They can still
            // confirm a hang-up, but cannot drive an unambiguous preview.
            "live_transcript"
                if self.connected() && frame["turn"].is_null() && frame["role"] == "user" =>
            {
                self.latest.clear();
                if frame["final"] == true {
                    self.latest = normalized(frame["text"].as_str().unwrap_or_default());
                }
            }
            "live_phase" if self.connected() && self.mute_request.is_none() => {
                match frame["phase"].as_str() {
                    Some("listening") => self.set(Phase::Listening),
                    Some("working") => self.set(Phase::Working),
                    Some("speaking") => self.set(Phase::Speaking),
                    Some("muted") => self.set(Phase::Muted),
                    Some("error") => self.stop(pi, Some("Call interrupted. Try again.")).await?,
                    _ => {}
                }
            }
            "response" if frame["id"] == self.id("start") && self.phase == Phase::Connecting => {
                if frame["success"] != true || frame["data"]["voice"] != voice {
                    self.stop(
                        pi,
                        Some("Could not open Live. Check sign-in, audio and voice."),
                    )
                    .await?;
                } else {
                    self.deadline = None;
                    self.set(Phase::Listening);
                }
            }
            "response" if frame["id"] == self.id("stop") && self.phase == Phase::Ending => {
                ensure!(frame["success"] == true, "Live did not stop");
                self.deadline = None;
                self.set(if self.failure.is_some() {
                    Phase::Failed
                } else {
                    Phase::Ready
                });
            }
            "response"
                if self.mute_request.is_some()
                    && frame["id"] == self.id(&format!("mute-{}", self.mute_serial))
                    && self.connected() =>
            {
                self.deadline = None;
                let wanted = self.mute_request.take();
                if frame["success"] != true || frame["data"]["muted"].as_bool() != wanted {
                    self.stop(pi, Some("Could not confirm microphone state. Call closed."))
                        .await?;
                } else if wanted == Some(true) {
                    self.set(Phase::Muted);
                } else if self.phase == Phase::Muted {
                    self.set(Phase::Listening);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

async fn drive(
    pi: &mut NeoPi,
    voice: &str,
    mut commands: Requests,
    notify: &Notify,
) -> anyhow::Result<()> {
    let mut call = Call::new(notify);
    loop {
        let until = call.deadline;
        // Only frame reads are cancellation-safe. Bound the writes too. On
        // a stalled pipe, dropping this RPC process closes its audio device.
        let limit = Duration::from_secs(3);
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some((epoch,command))=>timeout(limit,call.control(pi,voice,epoch,command)).await??,
                None=>{
                    if call.phase.active() {
                        timeout(limit,call.stop(pi,None)).await??;
                        while call.phase.active() {
                            let frame=pi.next_frame().await?;
                            call.frame(pi,voice,frame).await?;
                        }
                    }
                    return Ok(());
                }
            },
            () = async { if let Some(until)=until { sleep_until(until).await } }, if until.is_some() => {
                ensure!(call.phase!=Phase::Ending,"No stop receipt");
                let message = if call.mute_request.is_some() { "Microphone change timed out. Call closed." } else { "Live connection timed out." };
                timeout(limit,call.stop(pi,Some(message))).await??;
            }
            frame=pi.next_frame()=>timeout(limit,call.frame(pi,voice,frame?)).await??,
        }
    }
}

#[cfg(test)]
#[path = "rpc_tests.rs"]
mod tests;
