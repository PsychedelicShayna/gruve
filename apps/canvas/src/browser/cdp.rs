//! The browser's own protocol, spoken over a closed pipe: commands go in, replies and events come out, each as JSON that
//! ends with a zero byte. There is no port, so nothing on this machine can find the browser and join in.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

/// How long a command may take unless its caller says otherwise.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// Events a listener may be behind before it loses the oldest ones. A picture is one event.
const BEHIND: usize = 256;

/// Why a command has no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// The pipe has ended: the browser is gone.
    Closed,
    /// No answer in time. The command may still be carried out.
    Late(String),
    /// The browser's own words for why it did not do it.
    Refused(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Closed => write!(f, "the browser is gone"),
            Problem::Late(method) => write!(f, "the browser did not answer {method} in time"),
            Problem::Refused(why) => write!(f, "the browser refused: {why}"),
        }
    }
}

/// Something the browser tells without being asked.
#[derive(Debug)]
pub struct Event {
    /// The tab it is about, as [`Tab::id`] names it, or `None` for the browser as a whole.
    pub tab: Option<String>,
    pub method: String,
    pub params: Value,
}

type Answer = oneshot::Sender<Result<Value, Problem>>;

struct Inner {
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, Answer>>,
    /// `None` ends the writing, which is how the browser hears that it is over.
    out: mpsc::UnboundedSender<Option<Vec<u8>>>,
    events: broadcast::Sender<Arc<Event>>,
    closed: watch::Sender<bool>,
}

impl Inner {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u64, Answer>> {
        self.waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Nothing comes any more, so nobody waits any longer.
    fn end(&self) {
        self.closed.send_replace(true);
        for (_, answer) in self.waiting().drain() {
            let _ = answer.send(Err(Problem::Closed));
        }
    }
}

/// The conversation with one browser. Cloning it gives another handle to the same one.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl Session {
    /// Speaks over these two ends: what the browser writes, and what it reads.
    pub fn over<R, W>(from: R, to: W) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut written) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
        let inner = Arc::new(Inner {
            next: AtomicU64::new(1),
            waiting: Mutex::default(),
            out,
            events: broadcast::channel(BEHIND).0,
            closed: watch::channel(false).0,
        });
        let mut to = to;
        tokio::spawn(async move {
            while let Some(Some(bytes)) = written.recv().await {
                if to.write_all(&bytes).await.is_err() || to.flush().await.is_err() {
                    break;
                }
            }
            let _ = to.shutdown().await;
        });
        let reading = inner.clone();
        tokio::spawn(async move {
            let (mut from, mut bytes) = (BufReader::new(from), Vec::new());
            loop {
                bytes.clear();
                match from.read_until(0, &mut bytes).await {
                    Ok(n) if n > 0 && bytes.last() == Some(&0) => {}
                    _ => break,
                }
                bytes.pop();
                // Something that is no JSON is not worth ending the conversation for.
                let Ok(mut message) = serde_json::from_slice::<Value>(&bytes) else { continue };
                match message["id"].as_u64() {
                    Some(id) => {
                        let Some(answer) = reading.waiting().remove(&id) else { continue };
                        let result = match message.get("error") {
                            Some(error) => Err(Problem::Refused(error["message"].as_str().unwrap_or("").to_owned())),
                            None => Ok(message["result"].take()),
                        };
                        let _ = answer.send(result);
                    }
                    None => {
                        let event = Event {
                            tab: message["sessionId"].as_str().map(str::to_owned),
                            method: message["method"].as_str().unwrap_or_default().to_owned(),
                            params: message["params"].take(),
                        };
                        let _ = reading.events.send(Arc::new(event));
                    }
                }
            }
            reading.end();
        });
        Self { inner }
    }

    /// Asks the browser itself for something.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Problem> {
        self.ask(None, method, params, PATIENCE).await
    }

    /// The same with another limit than [`PATIENCE`].
    pub async fn call_within(&self, method: &str, params: Value, patience: Duration) -> Result<Value, Problem> {
        self.ask(None, method, params, patience).await
    }

    async fn ask(&self, tab: Option<&str>, method: &str, params: Value, patience: Duration) -> Result<Value, Problem> {
        if self.is_closed() {
            return Err(Problem::Closed);
        }
        let id = self.inner.next.fetch_add(1, Relaxed);
        let mut command = json!({"id": id, "method": method, "params": params});
        if let Some(tab) = tab {
            command["sessionId"] = json!(tab);
        }
        let mut bytes = command.to_string().into_bytes();
        bytes.push(0);
        let (answer, answered) = oneshot::channel();
        self.inner.waiting().insert(id, answer);
        if self.inner.out.send(Some(bytes)).is_err() {
            self.inner.waiting().remove(&id);
            return Err(Problem::Closed);
        }
        match tokio::time::timeout(patience, answered).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(Problem::Closed),
            Err(_) => {
                self.inner.waiting().remove(&id);
                Err(Problem::Late(method.to_owned()))
            }
        }
    }

    /// Everything the browser tells from now on. Subscribe before the command that makes it tell.
    pub fn events(&self) -> broadcast::Receiver<Arc<Event>> {
        self.inner.events.subscribe()
    }

    /// One tab of this browser, by the id that attaching to it gave.
    pub fn tab(&self, id: &str) -> Tab {
        Tab { session: self.clone(), id: id.to_owned() }
    }

    /// Stops writing, which a browser on a pipe takes as its end. What is still asked gets [`Problem::Closed`].
    pub fn close(&self) {
        let _ = self.inner.out.send(None);
        self.inner.end();
    }

    pub fn is_closed(&self) -> bool {
        *self.inner.closed.borrow()
    }

    /// Waits until the pipe has ended, by [`Session::close`] or because the browser went away.
    pub async fn closed(&self) {
        let mut closed = self.inner.closed.subscribe();
        let _ = closed.wait_for(|closed| *closed).await;
    }
}

/// One tab, to which commands go and from which events come.
#[derive(Clone)]
pub struct Tab {
    session: Session,
    id: String,
}

impl Tab {
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Problem> {
        self.session.ask(Some(&self.id), method, params, PATIENCE).await
    }

    pub async fn call_within(&self, method: &str, params: Value, patience: Duration) -> Result<Value, Problem> {
        self.session.ask(Some(&self.id), method, params, patience).await
    }

    #[cfg(test)]
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Whether the event is about this tab.
    pub fn has(&self, event: &Event) -> bool {
        event.tab.as_deref() == Some(&self.id)
    }
}

/// Waits for the first event that is `wanted`. A listener that fell behind goes on with what is still there.
pub async fn until(
    events: &mut broadcast::Receiver<Arc<Event>>,
    patience: Duration,
    wanted: impl Fn(&Event) -> bool,
) -> Result<Arc<Event>, Problem> {
    let found = async {
        loop {
            match events.recv().await {
                Ok(event) if wanted(&event) => return Ok(event),
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return Err(Problem::Closed),
            }
        }
    };
    tokio::time::timeout(patience, found).await.unwrap_or_else(|_| Err(Problem::Late("an event".into())))
}

/// A browser that a test plays: it reads what the session sends and answers as the test says.
#[cfg(test)]
pub mod play {
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf};

    use super::*;

    pub struct Peer {
        from: BufReader<ReadHalf<DuplexStream>>,
        to: WriteHalf<DuplexStream>,
    }

    /// A session and the browser at its other end.
    pub fn played() -> (Session, Peer) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let ((read, write), (from, to)) = (tokio::io::split(ours), tokio::io::split(theirs));
        (Session::over(read, write), Peer { from: BufReader::new(from), to })
    }

    impl Peer {
        /// The next command, or `None` when the session has stopped writing.
        pub async fn next(&mut self) -> Option<Value> {
            let mut bytes = Vec::new();
            self.from.read_until(0, &mut bytes).await.ok().filter(|n| *n > 0)?;
            bytes.pop();
            serde_json::from_slice(&bytes).ok()
        }

        /// The next command, which has to be this one. Returns its id and what it asked.
        pub async fn expect(&mut self, method: &str) -> (u64, Value) {
            let command = self.next().await.expect("the session went away");
            assert_eq!(command["method"], method, "{command}");
            (command["id"].as_u64().unwrap(), command["params"].clone())
        }

        pub async fn send(&mut self, message: Value) {
            let mut bytes = message.to_string().into_bytes();
            bytes.push(0);
            self.to.write_all(&bytes).await.unwrap();
        }

        pub async fn reply(&mut self, id: u64, result: Value) {
            self.send(json!({"id": id, "result": result})).await;
        }

        pub async fn event(&mut self, tab: Option<&str>, method: &str, params: Value) {
            let mut event = json!({"method": method, "params": params});
            if let Some(tab) = tab {
                event["sessionId"] = json!(tab);
            }
            self.send(event).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::play::played;
    use super::*;

    #[tokio::test]
    async fn answers_find_their_questions_in_any_order() {
        let (session, mut peer) = played();
        let tab = session.tab("T");
        let asks = async { tokio::join!(session.call("One", json!({})), tab.call("Two", json!({"n": 2}))) };
        let answers = async {
            let (first, _) = peer.expect("One").await;
            let command = peer.next().await.unwrap();
            assert_eq!((&command["method"], &command["sessionId"]), (&json!("Two"), &json!("T")));
            assert_eq!(command["params"]["n"], 2);
            peer.reply(command["id"].as_u64().unwrap(), json!({"is": "two"})).await;
            peer.send(json!({"id": first, "error": {"code": -32000, "message": "Not allowed"}})).await;
        };
        let ((one, two), ()) = tokio::join!(asks, answers);
        assert_eq!(one, Err(Problem::Refused("Not allowed".into())));
        assert_eq!(two, Ok(json!({"is": "two"})));
    }

    #[tokio::test]
    async fn a_picture_of_two_megabytes_arrives_whole() {
        let (session, mut peer) = played();
        let large = "A".repeat(2 * 1024 * 1024);
        let answers = async {
            let (id, _) = peer.expect("Page.captureScreenshot").await;
            peer.reply(id, json!({"data": large})).await;
        };
        let (answer, ()) = tokio::join!(session.call("Page.captureScreenshot", json!({})), answers);
        assert_eq!(answer.unwrap()["data"].as_str().map(str::len), Some(large.len()));
    }

    #[tokio::test]
    async fn events_name_their_tab_and_reach_whoever_listened_before() {
        let (session, mut peer) = played();
        let (tab, mut events) = (session.tab("T"), session.events());
        peer.event(None, "Target.targetCreated", json!({})).await;
        peer.event(Some("other"), "Page.loadEventFired", json!({})).await;
        peer.event(Some("T"), "Page.loadEventFired", json!({"timestamp": 1})).await;
        let loaded = |event: &Event| tab.has(event) && event.method == "Page.loadEventFired";
        let event = until(&mut events, PATIENCE, loaded).await.unwrap();
        assert_eq!(event.params["timestamp"], 1);
        let nothing_more = until(&mut events, Duration::from_millis(20), loaded).await;
        assert_eq!(nothing_more.err(), Some(Problem::Late("an event".into())));
    }

    #[tokio::test]
    async fn a_closed_pipe_ends_every_wait() {
        let (session, mut peer) = played();
        let asks = session.call("Browser.getVersion", json!({}));
        let leaves = async move {
            peer.expect("Browser.getVersion").await;
            drop(peer);
        };
        let (answer, ()) = tokio::join!(asks, leaves);
        assert_eq!(answer, Err(Problem::Closed));
        session.closed().await;
        assert!(session.is_closed());
        assert_eq!(session.call("Browser.getVersion", json!({})).await, Err(Problem::Closed));
    }

    #[tokio::test]
    async fn an_answer_that_does_not_come_is_given_up() {
        let (session, mut peer) = played();
        let late = session.call_within("Page.navigate", json!({}), Duration::from_millis(20)).await;
        assert_eq!(late, Err(Problem::Late("Page.navigate".into())));
        // The late answer is for nobody, and the next question still gets its own.
        let (id, _) = peer.expect("Page.navigate").await;
        peer.reply(id, json!({})).await;
        let answers = async {
            let (id, _) = peer.expect("Page.reload").await;
            peer.reply(id, json!({"ok": true})).await;
        };
        let (answer, ()) = tokio::join!(session.call("Page.reload", json!({})), answers);
        assert_eq!(answer, Ok(json!({"ok": true})));
    }

    #[tokio::test]
    async fn closing_tells_the_browser_by_ending_what_it_reads() {
        let (session, mut peer) = played();
        session.close();
        assert_eq!(peer.next().await, None);
        assert!(session.is_closed());
    }
}
