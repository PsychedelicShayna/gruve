//! Scripted peers exercise the real frame reader without any provider or microphone.
use super::*;
use crate::{
    clock::Clock,
    handle::{Arrived, Input},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;

struct Fixture {
    tx: mpsc::UnboundedSender<(u64, Order)>,
    status: mpsc::UnboundedReceiver<Arrived>,
    io: BufReader<DuplexStream>,
    runner: JoinHandle<anyhow::Result<()>>,
}

impl Fixture {
    fn new() -> Self {
        Self::speaking(Speech::of(None))
    }
    fn speaking(speech: Speech) -> Self {
        Self::launched(speech, None)
    }
    /// With a launch, the backend's session is noted in its folder.
    fn launched(mut speech: Speech, launch: Option<gruve_neopi::Launch>) -> Self {
        let (local, remote) = tokio::io::duplex(8192);
        let (read, write) = tokio::io::split(local);
        let mut pi = NeoPi::over(BufReader::new(read), write);
        let (tx, commands) = mpsc::unbounded_channel();
        let (sender, status) = mpsc::unbounded_channel();
        let runner = tokio::spawn(async move {
            let notify = Notify {
                tx: sender.downgrade(),
                clock: Clock::start(),
                // Handoffs are only reported while somebody inspects them.
                debug: std::sync::Arc::new(true.into()),
            };
            drive(
                &mut pi,
                "miko",
                commands,
                &notify,
                &mut speech,
                launch.as_ref(),
            )
            .await
        });
        Self {
            tx,
            status,
            io: BufReader::new(remote),
            runner,
        }
    }
    fn command(&self, epoch: u64, command: LiveCommand) {
        self.tx.send((epoch, Order::Call(command))).unwrap();
    }
    async fn ask_speech(&self, epoch: u64, muted: bool) -> Result<Value, &'static str> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.tx
            .send((epoch, Order::Speech { muted, reply }))
            .unwrap();
        answer.await.unwrap()
    }
    /// The `mute` tool. Returns whether it failed, and what the backend reads.
    async fn mute(&mut self, arguments: Value) -> (bool, String) {
        self.send(
            json!({"type":"host_tool_call","id":"m","toolName":"mute","arguments":arguments}),
        )
        .await;
        let answer = self.receive("host_tool_result").await;
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        (answer["isError"] == true, text.to_owned())
    }
    async fn speech(&mut self, expected: bool) {
        let event = self.status.recv().await.unwrap();
        let Input::LiveChanged(Update::Speech(_, muted)) = event.input else {
            panic!("unexpected state")
        };
        assert_eq!(muted, expected);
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

/// Acts like pactl on a folder: `streams` has one stream per line, `log` every change. With a
/// file `deaf`, changes are accepted without any effect.
const PACTL: &str = r#"
cd "$0" || exit 1
case "$1" in
-f) echo '['; paste -sd, streams; echo ']' ;;
set-sink-input-mute)
    echo "$2 $3" >> log
    [ -e deaf ] && exit 0
    [ "$3" = 1 ] && now=true || now=false
    sed -i "/\"index\":$2,/s/\"mute\":[a-z]*/\"mute\":$now/" streams ;;
*) exit 1 ;;
esac
"#;

const EPSILON: u32 = 4242;

struct Sound(tempfile::TempDir);

impl Sound {
    /// Epsilon's stream among others that resemble it.
    fn new() -> Self {
        let sound = Self(tempfile::tempdir().unwrap());
        sound.play(&[
            (1, 4243, "voice", false),
            (2, EPSILON, "Notification", false),
            (3, EPSILON, "voice", false),
            (4, 42, "voice", true),
        ]);
        sound
    }
    fn play(&self, streams: &[(u64, u32, &str, bool)]) {
        let lines: String = streams
            .iter()
            .map(|(index, process, name, mute)| {
                format!(
                    r#"{{"index":{index},"mute":{mute},"properties":{{"application.name":"omp","application.process.id":"{process}","media.name":"{name}"}}}}"#
                ) + "\n"
            })
            .collect();
        // In one step, because the service may be reading it.
        std::fs::write(self.0.path().join("new"), lines).unwrap();
        std::fs::rename(self.0.path().join("new"), self.0.path().join("streams")).unwrap();
    }
    fn speech(&self) -> Speech {
        let words = ["sh", "-c", PACTL].map(Into::into);
        let folder = self.0.path().as_os_str().to_owned();
        Speech::through(words.into_iter().chain([folder]).collect(), Some(EPSILON))
    }
    fn changes(&self) -> String {
        std::fs::read_to_string(self.0.path().join("log")).unwrap_or_default()
    }
    /// The stand-in is a real process, so these tests run in real time.
    async fn wait_for(&self, changes: &str) {
        for _ in 0..200 {
            if self.changes() == changes {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("expected {changes:?}, but got {:?}", self.changes());
    }
}

#[tokio::test]
async fn muting_speech_leaves_the_call_the_microphone_and_other_programs_alone() {
    let sound = Sound::new();
    let mut f = Fixture::speaking(sound.speech());
    f.start(1).await;
    assert!(!f.mute(json!({"muted":true})).await.0);
    f.speech(true).await;
    assert_eq!(sound.changes(), "3 1\n");

    // Neither `live_mute` nor a phase was sent. The next words still reach the backend.
    f.send(json!({"type":"message_start","message":{"role":"custom","customType":"live-delegation","content":"<realtime_delegation>"}})).await;
    let event = f.status.recv().await.unwrap();
    assert!(matches!(
        event.input,
        Input::LiveChanged(Update::Handoff(1, _))
    ));
    f.send(json!({"type":"live_phase","phase":"speaking"}))
        .await;
    f.phase(Phase::Speaking).await;

    assert!(f.mute(json!({"muted":"yes"})).await.0);
    assert!(!f.mute(json!({"muted":false})).await.0);
    f.speech(false).await;
    assert_eq!(sound.changes(), "3 1\n3 0\n");
    f.command(1, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
    assert_eq!(sound.changes(), "3 1\n3 0\n");
}

#[tokio::test]
async fn a_new_stream_is_muted_too_and_the_next_call_is_audible() {
    let sound = Sound::new();
    let mut f = Fixture::speaking(sound.speech());
    f.start(1).await;
    assert_eq!(
        f.ask_speech(1, true).await,
        Ok(json!({"speech_muted":true}))
    );
    f.speech(true).await;
    sound.play(&[(9, EPSILON, "voice", false)]);
    sound.wait_for("3 1\n9 1\n").await;

    // The sound server would remember the mute for every other NeoPi.
    f.command(1, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    assert_eq!(sound.changes(), "3 1\n9 1\n9 0\n");
    assert!(f.ask_speech(1, true).await.is_err());

    // An earlier service that was killed can have left it behind all the same.
    sound.play(&[(12, EPSILON, "voice", true)]);
    f.start(2).await;
    sound.wait_for("3 1\n9 1\n9 0\n12 0\n").await;
    assert_eq!(f.ask_speech(1, true).await, Err("That call has ended."));
    f.command(2, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
}

#[tokio::test]
async fn a_mute_without_effect_is_an_error() {
    let sound = Sound::new();
    let mut f = Fixture::speaking(sound.speech());
    f.start(1).await;
    std::fs::write(sound.0.path().join("deaf"), "").unwrap();
    let (failed, why) = f.mute(json!({"muted":true})).await;
    assert!(failed && why.contains("did not confirm"), "{why}");
    sound.play(&[(1, 4243, "voice", false)]);
    let (failed, why) = f.mute(json!({"muted":true})).await;
    assert!(failed && why.contains("no playback stream"), "{why}");
    assert_eq!(sound.changes(), "3 1\n");
    f.command(1, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
}

#[tokio::test]
async fn the_status_says_that_speech_is_muted_until_the_call_is_over() {
    use super::super::{Control, Live, LiveStatus};
    let request = json!({"action":"speech","muted":true});
    assert!(matches!(
        serde_json::from_value(request).unwrap(),
        Control::Speech { muted: true }
    ));
    let status: LiveStatus = serde_json::from_value(json!({
        "wake":"Epsilon Zero", "voice":"miko", "model":"m", "backend":"b", "thinking":"low",
        "phase":"listening", "backend_busy":false,
    }))
    .unwrap();
    let (commands, mut orders) = mpsc::unbounded_channel();
    let mut live = Live {
        updates: tokio::sync::watch::channel(status.clone()).0,
        status,
        epoch: 3,
        captions: Default::default(),
        debug: Default::default(),
        capture: Default::default(),
        commands,
        worker: tokio::spawn(async {}),
    };
    let (reply, answer) = tokio::sync::oneshot::channel();
    live.speech(true, reply);
    let order = orders.recv().await.unwrap();
    assert!(matches!(order, (3, Order::Speech { muted: true, .. })));

    live.update(Update::Speech(2, true));
    assert!(!live.status.speech_muted);
    live.update(Update::Speech(3, true));
    assert!(live.follow().borrow().speech_muted);
    assert!(live.status.describe().ends_with("Listening · Speech muted"));
    live.update(Update::Phase(3, Phase::Ready, None));
    assert!(!live.status.speech_muted);

    drop((order, orders));
    assert!(answer.await.is_err());
    let (reply, answer) = tokio::sync::oneshot::channel();
    live.speech(true, reply);
    assert_eq!(answer.await.unwrap(), Err("The Live backend stopped."));
}

impl Fixture {
    async fn session(&mut self) -> Changed {
        let event = self.status.recv().await.unwrap();
        let Input::LiveChanged(Update::Session(changed)) = event.input else {
            panic!("unexpected state")
        };
        changed
    }
}

#[tokio::test(start_paused = true)]
async fn the_backend_follows_into_another_conversation_between_calls_only() {
    let folder = tempfile::tempdir().unwrap();
    let store = gruve_neopi::Conversation::in_folder(folder.path()).unwrap();
    let launch = gruve_neopi::Launch {
        program: "none".into(),
        model: Some("openai-codex/gpt-test".to_owned()),
        thinking: "low".to_owned(),
        instructions: String::new(),
        working_folder: folder.path().to_owned(),
        conversation: Some(store.clone()),
    };
    let mut f = Fixture::launched(Speech::of(None), Some(launch));
    let older = folder.path().join("older.jsonl");

    // An older session keeps the backend's model, and is noted once NeoPi names it.
    f.tx.send((0, Order::Session(Some(older.clone())))).unwrap();
    let change = f.receive("switch_session").await;
    assert_eq!(change["sessionPath"], json!(older));
    assert_eq!(
        (&change["provider"], &change["modelId"]),
        (&json!("openai-codex"), &json!("gpt-test"))
    );
    let state = f.receive("get_state").await;
    f.answer(&change, json!({"cancelled":false})).await;
    f.answer(&state, json!({"sessionFile":older})).await;
    assert_eq!(f.session().await, Changed::Done);
    assert_eq!(store.find_noted(), Some(older.clone()));

    // One that another NeoPi holds leaves the note alone.
    f.tx.send((0, Order::Session(None))).unwrap();
    let change = f.receive("new_session").await;
    let state = f.receive("get_state").await;
    f.send(json!({"type":"response","success":false,"id":change["id"],"code":"session_in_use"}))
        .await;
    f.answer(&state, json!({"sessionFile":"/nowhere/other.jsonl"}))
        .await;
    assert_eq!(
        f.session().await,
        Changed::Failed("Another NeoPi has its session open.")
    );
    assert_eq!(store.find_noted(), Some(older));

    // During a call nothing is sent. The end of the call asks again.
    f.start(1).await;
    f.tx.send((1, Order::Session(None))).unwrap();
    assert_eq!(f.session().await, Changed::Later);
    f.command(1, LiveCommand::Stop);
    f.stopped(Phase::Ready).await;
    f.done().await;
}
