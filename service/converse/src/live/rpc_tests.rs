//! Scripted peers exercise the real frame reader without any provider or microphone.
use super::*;
use crate::{
    clock::Clock,
    handle::{Arrived, Input},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;

struct Fixture {
    tx: mpsc::UnboundedSender<(u64, LiveCommand)>,
    status: mpsc::UnboundedReceiver<Arrived>,
    io: BufReader<DuplexStream>,
    runner: JoinHandle<anyhow::Result<()>>,
}

impl Fixture {
    fn new() -> Self {
        let (local, remote) = tokio::io::duplex(8192);
        let (read, write) = tokio::io::split(local);
        let mut pi = NeoPi::over(BufReader::new(read), write);
        let (tx, commands) = mpsc::unbounded_channel();
        let (sender, status) = mpsc::unbounded_channel();
        let runner = tokio::spawn(async move {
            let notify = Notify {
                tx: sender.downgrade(),
                clock: Clock::start(),
                debug: Default::default(),
            };
            drive(&mut pi, "miko", commands, &notify).await
        });
        Self {
            tx,
            status,
            io: BufReader::new(remote),
            runner,
        }
    }
    fn command(&self, epoch: u64, command: LiveCommand) {
        self.tx.send((epoch, command)).unwrap();
    }
    async fn receive(&mut self, kind: &str) -> Value {
        let mut line = String::new();
        self.io.read_line(&mut line).await.unwrap();
        let frame: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(frame["type"], kind);
        frame
    }
    async fn send(&mut self, frame: Value) {
        self.io
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
    }
    async fn answer(&mut self, request: &Value, data: Value) {
        self.send(json!({"type":"response","success":true,"id":request["id"],"data":data}))
            .await;
    }
    async fn phase(&mut self, expected: Phase) {
        let event = self.status.recv().await.unwrap();
        let Input::LiveChanged(Update::Phase(_, actual, _)) = event.input else {
            panic!("unexpected state")
        };
        assert_eq!(actual, expected);
    }
    async fn start(&mut self, epoch: u64) {
        self.command(epoch, LiveCommand::Start);
        let start = self.receive("live_start").await;
        assert_eq!(start["voice"], "miko");
        self.phase(Phase::Connecting).await;
        self.answer(&start, json!({"voice":"miko"})).await;
        self.phase(Phase::Listening).await;
    }
    async fn stopped(&mut self, final_phase: Phase) {
        let stop = self.receive("live_stop").await;
        self.phase(Phase::Ending).await;
        self.send(json!({"type":"live_end"})).await;
        self.answer(&stop, Value::Null).await;
        self.phase(final_phase).await;
    }
    async fn done(self) {
        drop(self.tx);
        self.runner.await.unwrap().unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn only_this_calls_latest_final_user_speech_can_end_it_and_the_backend_stays_up() {
    let mut f = Fixture::new();
    f.start(1).await;
    let hang = json!({"type":"host_tool_call","id":"ended","toolName":"end_live_call","arguments":{"quote":"fin de la transmission"}});
    for (role, last, text) in [
        ("assistant", true, "Fin de la transmission."),
        ("user", false, "Fin de la transmission."),
        ("user", true, "Fin de la transmissionnelle"),
        ("user", true, "Still here."),
    ] {
        f.send(json!({"type":"live_transcript","role":role,"final":last,"text":text}))
            .await;
        f.send(hang.clone()).await;
        assert_eq!(f.receive("host_tool_result").await["isError"], true);
    }
    f.send(json!({"type":"live_transcript","role":"user","final":true,"text":"Oui, fin de la transmission !"})).await;
    f.send(hang.clone()).await;
    let stop = f.receive("live_stop").await;
    f.phase(Phase::Ending).await;
    let ack = f.receive("host_tool_result").await;
    assert_eq!(ack["id"], "ended");
    assert_eq!(ack["isError"], false);
    f.answer(&stop, Value::Null).await;
    f.phase(Phase::Ready).await;
    f.start(2).await;
    // A duplicate from the previous turn or a late stop receipt cannot hang up the new call.
    f.answer(&stop, Value::Null).await;
    f.command(1, LiveCommand::Stop);
    f.send(hang).await;
    assert_eq!(f.receive("host_tool_result").await["isError"], true);
    f.command(2, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
}

#[tokio::test(start_paused = true)]
async fn end_while_connecting_wins_over_late_success_and_a_new_call_needs_its_own_receipt() {
    let mut f = Fixture::new();
    f.command(1, LiveCommand::Start);
    let start = f.receive("live_start").await;
    f.phase(Phase::Connecting).await;
    f.command(1, LiveCommand::Stop);
    let stop = f.receive("live_stop").await;
    f.phase(Phase::Ending).await;
    f.answer(&start, json!({"voice":"miko"})).await;
    f.answer(&stop, Value::Null).await;
    f.phase(Phase::Ready).await;
    f.command(2, LiveCommand::Start);
    let other = f.receive("live_start").await;
    f.phase(Phase::Connecting).await;
    f.answer(&start, json!({"voice":"miko"})).await;
    f.answer(&other, json!({"voice":"some-other-voice"})).await;
    f.stopped(Phase::Failed).await;
    f.done().await;
}

#[tokio::test(start_paused = true)]
async fn late_or_missing_mute_confirmation_must_not_advertise_a_closed_mic() {
    let mut f = Fixture::new();
    f.start(1).await;
    f.command(1, LiveCommand::Mute);
    let mute = f.receive("live_mute").await;
    f.command(1, LiveCommand::Unmute);
    let unmute = f.receive("live_mute").await;
    f.answer(&mute, json!({"muted":true})).await;
    f.answer(&unmute, json!({"muted":false})).await;
    f.send(json!({"type":"live_phase","phase":"working"})).await;
    f.phase(Phase::Working).await;
    f.command(1, LiveCommand::Mute);
    let _ = f.receive("live_mute").await;
    f.send(json!({"type":"live_phase","phase":"muted"})).await;
    tokio::time::advance(Duration::from_secs(5)).await;
    f.stopped(Phase::Failed).await;
    f.done().await;
}

#[tokio::test(start_paused = true)]
async fn connection_timeout_requests_stop_then_abandons_an_unresponsive_peer() {
    let mut f = Fixture::new();
    f.command(1, LiveCommand::Start);
    f.receive("live_start").await;
    f.phase(Phase::Connecting).await;
    tokio::time::advance(Duration::from_secs(31)).await;
    f.receive("live_stop").await;
    f.phase(Phase::Ending).await;
    tokio::time::advance(Duration::from_secs(7)).await;
    assert!(f.runner.await.unwrap().is_err());
}

#[tokio::test(start_paused = true)]
async fn a_remote_disconnect_drains_the_controller_before_the_next_wake() {
    let mut f = Fixture::new();
    f.start(1).await;
    f.send(json!({"type":"live_end","error":"connection lost"}))
        .await;
    f.stopped(Phase::Failed).await;
    f.start(2).await;
    f.command(2, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
}
