//! The door: the one socket on which pages are seen and used.
//!
//! A window is let in only with the code that the canvas printed behind its address, which the window presents as its
//! first message. Whatever comes without it gets one refusal and no picture. The canvas's other doors (`/edit`, `/say`,
//! `/live`) never carry a picture and never reveal one.
//!
//! What a window says, as JSON: `{"type":"enrol","code":C}` first, then `{"type":"reveal","page":NAME}`,
//! `{"type":"cover"}` or `{"type":"cover","page":NAME}`, and what the hands add (see `hands::heard`).
//! What it hears: `{"type":"enrolled","viewer":N}`, then `{"type":"pages","pages":[…]}` whenever something changed,
//! `{"type":"refused","what":TYPE,"page":NAME,"why":TEXT}`, and pictures as binary messages (see `Frame::packed`).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use super::{Browser, Change, Out, Refusal, Viewer, Who, cover, hands};
use crate::server::App;

/// How long a new connection has to present the code.
const ENROL: Duration = Duration::from_secs(5);

/// The route `/pages`.
pub async fn open(State(app): State<Arc<App>>, upgrade: WebSocketUpgrade) -> Response {
    let browser = app.hub.browser.clone();
    upgrade.on_upgrade(move |socket| serve(browser, socket))
}

/// The code in a first message, if that is what it is.
fn presented(message: Option<Result<Message, axum::Error>>) -> Option<String> {
    let Some(Ok(Message::Text(text))) = message else { return None };
    let message: Value = serde_json::from_str(&text).ok()?;
    (message["type"] == "enrol").then(|| message["code"].as_str().map(str::to_owned))?
}

async fn serve(browser: Arc<Browser>, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let first = tokio::time::timeout(ENROL, stream.next()).await.ok().flatten();
    let Some((viewer, mut own)) = presented(first).and_then(|code| browser.enrol(&code)) else {
        let _ = sink.send(text(&json!({"type": "refused", "what": "enrol"}))).await;
        return;
    };
    // Subscribed before the cover that enrolling brings, so that this window hears of it as its first state.
    let mut changes = browser.changes();
    viewer.tell(&json!({"type": "enrolled", "viewer": viewer.id()}));
    cover::enrolled(&browser, &viewer);
    // Whatever enrolling changed or did not change, the window knows how the pages are before anything else.
    viewer.send(Out::Text(browser.told()));
    let send = async {
        loop {
            // How the pages are goes first: a lease or a live picture is told after the state that allows it, and
            // must not arrive before it.
            let out = tokio::select! {
                biased;
                change = changes.recv() => match change {
                    Ok(Change::State(state)) => Out::Text(state),
                    Ok(Change::Frame(frame)) => Out::Frame(frame),
                    // It missed something, perhaps a cover. What is still waiting is older than the state as it is
                    // now, so it is dropped: an older state after a newer one would uncover what was covered since.
                    Err(RecvError::Lagged(_)) => {
                        changes = changes.resubscribe();
                        Out::Text(browser.told())
                    }
                    Err(RecvError::Closed) => return,
                },
                Some(out) = own.recv() => out,
            };
            let message = match out {
                Out::Text(text) => Message::Text(text.to_string().into()),
                Out::Frame(frame) => Message::Binary(frame.packed().into()),
            };
            if sink.send(message).await.is_err() {
                return;
            }
        }
    };
    let hear = async {
        while let Some(Ok(message)) = stream.next().await {
            if let Message::Text(said) = message {
                heard(&browser, &viewer, &said);
            }
        }
    };
    tokio::select! {
        () = send => {},
        () = hear => {},
    }
    browser.leave(&viewer);
}

fn text(message: &Value) -> Message {
    Message::Text(message.to_string().into())
}

/// One message of a window that is let in. Nothing here waits, so that a cover is never behind something slow.
fn heard(browser: &Arc<Browser>, viewer: &Viewer, said: &str) {
    let Ok(message) = serde_json::from_str::<Value>(said) else { return };
    let (what, page) = (message["type"].as_str().unwrap_or_default().to_owned(), message["page"].as_str());
    // `ask` is the window's own number for a request for the hands, said back with whatever is refused at once too.
    let ask = message["ask"].as_u64();
    let refuse = move |viewer: &Viewer, what: &str, page: Option<&str>, refusal: Refusal| {
        viewer.tell(&json!({"type": "refused", "what": what, "page": page, "why": refusal.to_string(), "ask": ask}));
    };
    let done = match what.as_str() {
        "reveal" => {
            let (browser, viewer, page) = (browser.clone(), viewer.clone(), page.unwrap_or_default().to_owned());
            // Noted here, in the order of the socket: a cover that is heard after this is not undone by it.
            let since = browser.see(&page, |p| p.cover.generation).ok();
            // Showing a page can take as long as starting a browser.
            tokio::spawn(async move {
                if let Err(refusal) = browser.reveal(Who::Viewer(&viewer), &page, since).await {
                    refuse(&viewer, "reveal", Some(&page), refusal);
                }
            });
            Ok(())
        }
        "cover" => browser.cover(Who::Viewer(viewer), page),
        _ => hands::heard(browser, viewer, &message),
    };
    if let Err(refusal) = done {
        refuse(viewer, &what, page, refusal);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{on, opens, window};
    use super::*;

    fn said(own: &mut tokio::sync::mpsc::Receiver<Out>) -> Vec<Value> {
        let mut all = Vec::new();
        while let Ok(Out::Text(text)) = own.try_recv() {
            all.push(serde_json::from_str(&text).unwrap());
        }
        all
    }

    #[test]
    fn only_a_first_message_that_enrols_presents_a_code() {
        let message = |value: Value| Some(Ok(Message::Text(value.to_string().into())));
        assert_eq!(presented(message(json!({"type": "enrol", "code": "abc"}))).as_deref(), Some("abc"));
        assert_eq!(presented(message(json!({"type": "reveal", "page": "docs", "code": "abc"}))), None);
        assert_eq!(presented(message(json!({"type": "enrol"}))), None);
        assert_eq!(presented(Some(Ok(Message::Binary(vec![1].into())))), None);
        assert_eq!(presented(None), None);
    }

    #[tokio::test]
    async fn a_window_reveals_and_covers_and_hears_why_something_was_refused() {
        let (browser, mut peer) = on();
        let (viewer, mut own) = window(&browser);
        let mut changes = browser.changes();
        heard(&browser, &viewer, &json!({"type": "reveal", "page": "docs"}).to_string());
        opens(&mut peer, "cGFnZQ==").await;
        // The reveal runs beside the door, so the still comes when it is ready.
        let still = async {
            loop {
                if let Ok(Change::Frame(frame)) = changes.recv().await {
                    return frame;
                }
            }
        };
        let still = tokio::time::timeout(Duration::from_secs(5), still).await.unwrap();
        assert_eq!((still.page.as_str(), still.generation), ("docs", 0));
        heard(&browser, &viewer, &json!({"type": "cover"}).to_string());
        assert_eq!(
            browser.see("docs", |p| (p.cover.covered, p.cover.generation, p.still.is_some())),
            Ok((true, 1, false))
        );
        heard(&browser, &viewer, &json!({"type": "cover", "page": "elsewhere"}).to_string());
        heard(&browser, &viewer, "not json");
        // What is refused at once says which request for the hands it answers, as what is refused later does.
        heard(&browser, &viewer, &json!({"type": "hands", "page": "elsewhere", "ask": 5}).to_string());
        let why = "There is no page called elsewhere.";
        let refused = said(&mut own);
        assert_eq!(
            refused,
            [
                json!({"type": "refused", "what": "cover", "page": "elsewhere", "why": why, "ask": null}),
                json!({"type": "refused", "what": "hands", "page": "elsewhere", "why": why, "ask": 5}),
            ]
        );
    }

    #[tokio::test]
    async fn what_was_asked_before_a_cover_or_by_a_window_that_left_shows_nothing() {
        let (browser, mut peer) = on();
        let (viewer, mut own) = window(&browser);
        // Both are heard before the reveal has begun, as two messages that came close together are.
        heard(&browser, &viewer, &json!({"type": "reveal", "page": "docs"}).to_string());
        heard(&browser, &viewer, &json!({"type": "hands", "page": "docs", "room": [1920, 1000]}).to_string());
        heard(&browser, &viewer, &json!({"type": "cover"}).to_string());
        let nothing = tokio::time::timeout(Duration::from_millis(60), peer.next()).await;
        assert!(nothing.is_err(), "the browser was asked {nothing:?}");
        assert_eq!(browser.see("docs", |p| p.cover.covered), Ok(true));
        assert_eq!(browser.hands.out(), None);
        let refused: Vec<_> = said(&mut own).into_iter().filter(|message| message["type"] == "refused").collect();
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(refused.iter().all(|message| message["why"] == "The page is covered."), "{refused:?}");
        // A window that has gone uncovers nothing either, whatever it asked before it went.
        browser.leave(&viewer);
        assert_eq!(browser.uncover(Who::Viewer(&viewer), "docs", None), Err(Refusal::NotEnrolled));
        assert_eq!(browser.see("docs", |p| p.cover.covered), Ok(true));
    }
}
