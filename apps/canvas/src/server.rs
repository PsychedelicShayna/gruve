//! The local web server: the viewport's files, its live connection, and a door for scripts.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Json, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, http::Uri};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::assistant::{self, Assistant, Utterance};
use crate::hub::{Hand, Hub};
use crate::modules::{self, Gesture};

pub struct App {
    pub hub: Arc<Hub>,
    /// Without one, the canvas can still be used by hand.
    pub assistant: Option<Assistant>,
    /// Serves the viewport's files from here instead of from the binary, to work on them without rebuilding.
    pub web: Option<PathBuf>,
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/live", get(live))
        .route("/edit", post(edit))
        .route("/look", get(look))
        .route("/guide", get(async || modules::guide()))
        .fallback(get(file))
        .layer(middleware::from_fn(only_local))
        .with_state(app)
}

/// Refuses requests that another website made this browser send, and names that only pretend to be this machine.
async fn only_local(request: Request, next: Next) -> Response {
    if is_local(request.headers()) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "The canvas only answers its own page on this machine.").into_response()
    }
}

fn is_local(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(host) = text(header::HOST) else { return false };
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let own_page = headers.get(header::ORIGIN).is_none() || text(header::ORIGIN) == Some(&format!("http://{host}"));
    matches!(name, "127.0.0.1" | "localhost" | "[::1]") && own_page
}

async fn file(State(app): State<Arc<App>>, uri: Uri) -> Response {
    let name = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        name => name,
    };
    // Only names in this list are served, so a path can never leave the folder.
    let Some((_, kind, bundled)) = FILES.iter().find(|(n, ..)| *n == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let headers = [(header::CONTENT_TYPE, *kind), (header::CACHE_CONTROL, "no-cache")];
    match &app.web {
        None => (headers, *bundled).into_response(),
        Some(folder) => match tokio::fs::read(folder.join(name)).await {
            Ok(bytes) => (headers, bytes).into_response(),
            Err(error) => (StatusCode::NOT_FOUND, error.to_string()).into_response(),
        },
    }
}

macro_rules! files {
    ($($name:literal $kind:literal)*) => { &[$(($name, $kind, include_bytes!(concat!("../web/", $name)))),*] };
}

const FILES: &[(&str, &str, &[u8])] = files! {
    "index.html" "text/html; charset=utf-8"
    "style.css" "text/css; charset=utf-8"
    "app.js" "text/javascript; charset=utf-8"
    "painter.js" "text/javascript; charset=utf-8"
    "palette.js" "text/javascript; charset=utf-8"
    "talk.js" "text/javascript; charset=utf-8"
    "fonts/Figtree.ttf" "font/ttf"
    "fonts/Newsreader.ttf" "font/ttf"
    "fonts/PatrickHand.ttf" "font/ttf"
};

/// Applies edits sent as JSON: one edit or a list of them.
async fn edit(State(app): State<Arc<App>>, Json(body): Json<Value>) -> Response {
    let edits = match body {
        Value::Array(edits) => edits,
        edit => vec![edit],
    };
    match app.hub.edit(&edits) {
        Ok(report) => report.into_response(),
        Err(error) => (StatusCode::UNPROCESSABLE_ENTITY, error).into_response(),
    }
}

/// The canvas in the words the assistant gets.
async fn look(State(app): State<Arc<App>>) -> String {
    app.hub.stage().describe()
}

/// What a viewport sends.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum FromViewport {
    Say(Utterance),
    Stop,
    /// A thing was dragged. `live` while the pointer is still down.
    Move {
        surface: String,
        id: String,
        to: [f32; 2],
        live: bool,
    },
    Undo,
    Redo,
    Show {
        surfaces: Vec<String>,
    },
}

async fn live(State(app): State<Arc<App>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_viewport(app, socket))
}

async fn serve_viewport(app: Arc<App>, socket: WebSocket) {
    let mut held = None;
    talk(&app, socket, &mut held).await;
    if let Some((_, _, hand)) = held {
        app.hub.let_go(&hand);
    }
}

/// What the pointer of a viewport still drags: the surface, the thing, and the hand that has it.
type Held = Option<(String, String, Hand)>;

/// Runs until the viewport goes away.
async fn talk(app: &App, mut socket: WebSocket, held: &mut Held) {
    let (mut next, mut changes) = app.hub.watch();
    loop {
        for message in next.drain(..) {
            if socket.send(Message::Text(message.to_string().into())).await.is_err() {
                return;
            }
        }
        tokio::select! {
            change = changes.recv() => match change {
                Ok(message) => next.push(message),
                // Every picture is a whole one, so a slow viewport can skip to the present.
                Err(RecvError::Lagged(_)) => (next, changes) = app.hub.watch(),
                Err(RecvError::Closed) => return,
            },
            heard = socket.recv() => match heard {
                Some(Ok(Message::Text(text))) => {
                    if let Err(problem) = handle(app, &text, held) {
                        next.push(json!({"type": "problem", "text": problem}).to_string().into());
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            },
        }
    }
}

fn handle(app: &App, text: &str, held: &mut Held) -> Result<(), String> {
    let assistant = || app.assistant.as_ref().ok_or("There is no assistant. Install NeoPi and start the canvas again.");
    match serde_json::from_str(text).map_err(|e| e.to_string())? {
        FromViewport::Say(utterance) if assistant::at_once(&app.hub, &utterance.text) => {}
        FromViewport::Say(utterance) => match assistant() {
            Ok(assistant) => assistant.say(utterance),
            Err(problem) => {
                assistant::give_back(&app.hub, &utterance);
                return Err(problem.into());
            }
        },
        FromViewport::Stop => assistant()?.stop(),
        FromViewport::Move { surface, id, to, live } => {
            let same = held.take_if(|(on, what, _)| *on == surface && *what == id);
            let hand = same.map(|(.., hand)| hand).unwrap_or_default();
            // Also if this step is refused, the hand may still have something in it.
            *held = live.then(|| (surface.clone(), id.clone(), hand.clone()));
            app.hub.gesture(&hand, &surface, &id, Gesture::Move(to), live)?;
        }
        FromViewport::Undo => app.hub.step(true).then_some(()).ok_or("Nothing to undo.")?,
        FromViewport::Redo => app.hub.step(false).then_some(()).ok_or("Nothing to redo.")?,
        FromViewport::Show { surfaces } => app.hub.show(&surfaces)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(host: &str, origin: Option<&str>) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        is_local(&headers)
    }

    #[test]
    fn only_its_own_page_may_talk_to_the_canvas() {
        assert!(local("127.0.0.1:8790", None));
        assert!(local("localhost:8790", Some("http://localhost:8790")));
        assert!(local("[::1]:8790", None));
        assert!(!local("127.0.0.1:8790", Some("https://example.com")));
        assert!(!local("127.0.0.1:8790", Some("http://127.0.0.1:3000")));
        assert!(!local("127.0.0.1:8790", Some("null")));
        assert!(!local("rebound.example.com:8790", None));
    }

    #[test]
    fn the_page_asks_only_for_files_that_are_served() {
        let page = include_str!("../web/index.html").to_owned() + include_str!("../web/style.css");
        for name in page.split('"').filter(|part| part.starts_with('/') && part.contains('.')) {
            assert!(FILES.iter().any(|(served, ..)| *served == &name[1..]), "{name} is not served");
        }
    }
}
