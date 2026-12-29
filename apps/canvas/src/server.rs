//! The local web server: the viewport's files, its live connection, and a door for scripts.

use std::path::PathBuf;
use std::slice;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Json, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, http::Uri};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;

use crate::assistant::{self, Assistant, Caller, Page, Pointed, Utterance};
use crate::hub::{Hand, Hub};
use crate::modules::{self, Gesture};
use crate::permissions::{self, Authority};
use crate::voice::{Ear, Sentence, Sound, Voice};

pub struct App {
    pub hub: Arc<Hub>,
    /// Without one, the canvas can still be used by hand.
    pub assistant: Option<Assistant>,
    pub voice: Option<Arc<Voice>>,
    pub authority: Arc<Authority>,
    /// Serves the viewport's files from here instead of from the binary, to work on them without rebuilding.
    pub web: Option<PathBuf>,
    pub pages: Pages,
}

/// The open viewports, the one that was used last at the end.
#[derive(Default)]
pub struct Pages(Mutex<Vec<Page>>);

impl Pages {
    fn all(&self) -> MutexGuard<'_, Vec<Page>> {
        let mut pages = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pages.retain(|page| !page.is_gone());
        pages
    }

    fn uses(&self, page: &Page) {
        let mut pages = self.all();
        pages.retain(|other| !other.is(page));
        pages.push(page.clone());
    }

    /// Who does what these words from elsewhere say about talking live. Only one microphone may open, that of the viewport
    /// that was used last, and whichever is open closes.
    fn meant(&self, text: &str) -> Vec<Page> {
        let pages = self.all();
        let first = if assistant::is_call(text) { pages.len().saturating_sub(1) } else { 0 };
        pages[first..].to_vec()
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/live", get(live))
        .route("/edit", post(edit))
        .route("/look", get(look))
        .route("/say", post(say))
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
    "asking.js" "text/javascript; charset=utf-8"
    "live.js" "text/javascript; charset=utf-8"
    "mentions.js" "text/javascript; charset=utf-8"
    "painter.js" "text/javascript; charset=utf-8"
    "palette.js" "text/javascript; charset=utf-8"
    "returned.js" "text/javascript; charset=utf-8"
    "space.js" "text/javascript; charset=utf-8"
    "talk.js" "text/javascript; charset=utf-8"
    "voice.js" "text/javascript; charset=utf-8"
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

/// Words from somewhere else than a viewport, such as a dictation program.
async fn say(State(app): State<Arc<App>>, Json(utterance): Json<Utterance>) -> Response {
    let pages = app.pages.meant(&utterance.text);
    match &app.assistant {
        _ if assistant::at_once(&app.hub, &utterance.text, &pages) => StatusCode::ACCEPTED.into_response(),
        Some(assistant) => {
            assistant.say(utterance);
            StatusCode::ACCEPTED.into_response()
        }
        None => (StatusCode::SERVICE_UNAVAILABLE, NO_ASSISTANT).into_response(),
    }
}

const NO_ASSISTANT: &str = "There is no assistant. Install NeoPi and start the canvas again.";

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
    /// It asks for a live conversation, before it opens the microphone. `call` is its own number for that.
    Ring {
        call: u64,
    },
    /// It offers a connection for that conversation.
    Call {
        call: u64,
        offer: String,
        pointed: Vec<Pointed>,
    },
    /// It has closed its microphone, by itself or because it heard that the call is over.
    HangUp {
        call: u64,
    },
    /// What the person points at while they talk live.
    Point {
        pointed: Vec<Pointed>,
    },
    /// An answer to the question that is shown, or a change of what the assistant may do.
    Permit(permissions::Request),
}

async fn live(State(app): State<Arc<App>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_viewport(app, socket))
}

async fn serve_viewport(app: Arc<App>, socket: WebSocket) {
    let (mut held, ear) = (None, Arc::new(Ear::default()));
    let (back, own) = Page::new();
    app.pages.uses(&back);
    talk(&app, socket, &mut held, &ear, back.clone(), own).await;
    if let Some(assistant) = &app.assistant {
        assistant.hang_up(back, None);
    }
    if let Some(voice) = &app.voice {
        voice.leave(&ear);
    }
    if let Some((_, _, hand)) = held {
        app.hub.let_go(&hand);
    }
}

/// What the pointer of a viewport still drags: the surface, the thing, and the hand that has it.
type Held = Option<(String, String, Hand)>;

/// Runs until the viewport goes away. Listening never waits for sending, so that it can be heard while it is behind.
/// `back` leads to this viewport alone, and out at `own`.
async fn talk(
    app: &App,
    socket: WebSocket,
    held: &mut Held,
    ear: &Arc<Ear>,
    back: Page,
    mut own: mpsc::Receiver<Arc<str>>,
) {
    let (mut sink, mut stream) = socket.split();
    let send = async {
        let (mut next, mut changes) = app.hub.watch();
        next.extend(app.authority.greeting());
        if let Some(voice) = &app.voice {
            voice.stand_by(ear);
            next.push(json!({"type": "voice", "is": "there"}).to_string().into());
            // Otherwise the rest of what is being said would come without its words.
            if voice.busy() {
                next.extend(app.hub.said());
            }
        }
        if app.assistant.is_some() {
            next.push(json!({"type": "live", "is": "there"}).to_string().into());
        }
        loop {
            for message in next.drain(..) {
                if sink.send(Message::Text(message.to_string().into())).await.is_err() {
                    return;
                }
            }
            tokio::select! {
                // Falling silent comes before the words of the next answer. The sound is never far ahead, so everything
                // else has its turn.
                biased;
                sound = ear.next() => {
                    if sink.send(sound_message(sound)).await.is_err() {
                        return;
                    }
                },
                change = changes.recv() => match change {
                    Ok(message) => next.push(message),
                    // Every picture is a whole one, so a slow viewport can skip to the present.
                    // A question is not a picture: it is told again as it is now, so that none is missed or left over.
                    Err(RecvError::Lagged(_)) => {
                        (next, changes) = app.hub.watch();
                        next.extend(app.authority.greeting());
                    }
                    Err(RecvError::Closed) => return,
                },
                Some(message) = own.recv() => next.push(message),
            }
        }
    };
    let hear = async {
        while let Some(Ok(message)) = stream.next().await {
            if let Message::Text(text) = message
                && let Err(problem) = handle(app, &text, held, ear, &back)
            {
                back.tell(&json!({"type": "problem", "text": problem}));
            }
        }
    };
    tokio::select! {
        () = send => {},
        () = hear => {},
        // It takes nothing any more. If there still is a page, it connects again and starts afresh.
        () = ear.overrun() => {},
        () = back.behind() => {},
    }
}

/// Samples travel as they are, everything else as JSON.
fn sound_message(sound: Sound) -> Message {
    let voice = match sound {
        Sound::Samples(samples) => return Message::Binary(samples),
        Sound::Begins(Sentence { line, from, to, .. }) => {
            json!({"type": "voice", "is": "begins", "line": line, "from": from, "to": to})
        }
        Sound::Comes => json!({"type": "voice", "is": "comes"}),
        Sound::Ends => json!({"type": "voice", "is": "ends"}),
        Sound::Silent => json!({"type": "voice", "is": "silent"}),
        Sound::Hush => json!({"type": "voice", "is": "hush"}),
        Sound::Answer { goes_on } => json!({"type": "voice", "is": "answer", "goes": goes_on}),
    };
    Message::Text(voice.to_string().into())
}

fn handle(app: &App, text: &str, held: &mut Held, ear: &Arc<Ear>, back: &Page) -> Result<(), String> {
    let assistant = || app.assistant.as_ref().ok_or(NO_ASSISTANT);
    let message = serde_json::from_str(text).map_err(|e| e.to_string())?;
    app.pages.uses(back);
    if let Some(voice) = &app.voice {
        // The voice follows the person to the viewport they use. If they only look at another one, it finishes first.
        voice.listen(ear, matches!(message, FromViewport::Say(_) | FromViewport::Stop));
    }
    // The viewport has gone quiet for whatever was asked. This was nothing that ends what is being said.
    let goes_on = || app.voice.iter().for_each(|voice| voice.answer(ear, true));
    match message {
        FromViewport::Say(utterance) if assistant::at_once(&app.hub, &utterance.text, slice::from_ref(back)) => {
            goes_on()
        }
        FromViewport::Say(utterance) => match assistant() {
            Ok(_) if utterance.text.trim().is_empty() => goes_on(),
            Ok(assistant) => assistant.say_from(utterance, Some(ear.clone())),
            Err(problem) => {
                goes_on();
                assistant::give_back(&app.hub, &utterance);
                return Err(problem.into());
            }
        },
        FromViewport::Stop => match assistant() {
            Ok(assistant) => assistant.stop(Some(ear.clone())),
            Err(problem) => {
                goes_on();
                return Err(problem.into());
            }
        },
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
        FromViewport::Ring { call } => {
            let caller = Caller { page: back.clone(), call };
            match assistant() {
                Ok(assistant) => assistant.ring(caller),
                // It has to hear that this call is over.
                Err(problem) => assistant::refuse(&caller, problem),
            }
        }
        FromViewport::Call { call, offer, pointed } => {
            assistant()?.call(offer, pointed, Caller { page: back.clone(), call });
        }
        FromViewport::HangUp { call } => assistant()?.hang_up(back.clone(), Some(call)),
        FromViewport::Point { pointed } => assistant()?.point(pointed, back.clone()),
        FromViewport::Permit(request) => app.authority.request(request),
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

    fn app() -> App {
        let hub = Arc::new(Hub::open(None).unwrap());
        let authority = Authority::open(None, hub.clone());
        App { hub, assistant: None, voice: None, authority, web: None, pages: Pages::default() }
    }

    #[tokio::test]
    async fn a_page_answers_the_question_and_changes_the_policy_only_in_the_words_the_server_knows() {
        use crate::permissions::{Decision, Kind, Operation, Verdict};
        let (app, (page, _own)) = (app(), Page::new());
        let send = |message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
        let read = || app.authority.authorize(Operation::ReadCanvas, "budget");
        assert_eq!(read(), Decision::Deny);
        send(json!({"type": "permit", "do": "grant", "kind": "canvases", "level": "ask"})).unwrap();
        assert_eq!(read(), Decision::Ask);

        // Whatever a page sends as its answer, only `once` and `always` are a yes.
        for (id, answer, allowed) in [(1, "yes", false), (2, "ALWAYS", false), (3, "once", true)] {
            let answered = app.authority.ask(Operation::ReadCanvas, "budget");
            send(json!({"type": "permit", "do": "answer", "id": id, "answer": answer})).unwrap();
            let verdict = if allowed { Verdict::Yes } else { Verdict::No };
            assert_eq!(answered.await, Ok(verdict), "{answer}");
            assert_eq!(read(), Decision::Ask, "{answer}");
        }
        let answered = app.authority.ask(Operation::ReadCanvas, "budget");
        send(json!({"type": "permit", "do": "answer", "id": 4, "answer": "always"})).unwrap();
        assert_eq!((answered.await, read()), (Ok(Verdict::Yes), Decision::Allow));
        send(json!({"type": "permit", "do": "forget", "operation": "open_canvas", "resource": "budget"})).unwrap();
        assert_eq!(read(), Decision::Allow);
        send(json!({"type": "permit", "do": "forget", "operation": "read_canvas", "resource": "budget"})).unwrap();
        assert_eq!(read(), Decision::Ask);
        send(json!({"type": "permit", "do": "forget", "operation": "everything", "resource": "budget"})).unwrap_err();
        send(json!({"type": "permit", "do": "grant", "kind": "shell", "level": "allow"})).unwrap();
        send(json!({"type": "permit", "do": "reset"})).unwrap();
        assert_eq!(app.authority.authorize(Operation::Run, "ls"), Decision::Deny);
        send(json!({"type": "permit", "do": "grant", "kind": "canvases", "level": "ask"})).unwrap();

        // A level that is not known is a no, and a kind that is not known changes nothing.
        send(json!({"type": "permit", "do": "grant", "kind": "canvases", "level": "everything"})).unwrap();
        assert_eq!(read(), Decision::Deny);
        send(json!({"type": "permit", "do": "grant", "kind": "everything", "level": "allow"})).unwrap_err();
        send(json!({"type": "permit", "do": "open", "kind": "shell"})).unwrap_err();
        for operation in Operation::ALL {
            let expected =
                if operation.kind().is_some_and(|kind| kind != Kind::Paint) { Decision::Deny } else { Decision::Allow };
            assert_eq!(app.authority.authorize(operation, "x"), expected, "{operation:?}");
        }
    }

    #[test]
    fn a_page_whose_call_is_refused_hears_that_it_is_over() {
        let app = app();
        let ((one, mut own), (other, _own)) = (Page::new(), Page::new());
        let call = json!({"type": "ring", "call": 3}).to_string();
        handle(&app, &call, &mut None, &Arc::default(), &one).unwrap();
        let over: Value = serde_json::from_str(&own.try_recv().unwrap()).unwrap();
        assert_eq!((&over["is"], &over["call"], &over["problem"]), (&json!("over"), &json!(3), &json!(NO_ASSISTANT)));
        // Words from elsewhere open the microphone of the window that was used last, as long as there is one.
        let last_used = |page: &Page| matches!(&app.pages.meant("talk to me")[..], [only] if only.is(page));
        app.pages.uses(&other);
        assert!(last_used(&other));
        handle(&app, &json!({"type": "hangup", "call": 3}).to_string(), &mut None, &Arc::default(), &one).unwrap_err();
        assert!(last_used(&one));
        drop(own);
        assert!(last_used(&other));
    }

    #[test]
    fn whoever_says_to_hang_up_last_is_not_listened_to() {
        let (hub, pages) = (Hub::open(None).unwrap(), Pages::default());
        let ((one, mut own), (other, mut others)) = (Page::new(), Page::new());
        for page in [&one, &other] {
            pages.uses(page);
        }
        // They come the same way, so a page that is behind does them in this order, too.
        let told = |page: &mut mpsc::Receiver<Arc<str>>| -> Vec<Value> {
            let messages = std::iter::from_fn(|| page.try_recv().ok());
            messages.map(|message| serde_json::from_str::<Value>(&message).unwrap()["what"].take()).collect()
        };
        for end in ["hang up", "stop listening", "mute", "voice off"] {
            for words in ["talk to me", end] {
                assert!(assistant::at_once(&hub, words, &pages.meant(words)));
            }
            let told = (told(&mut own), told(&mut others));
            assert_eq!(told, (vec![json!("hang-up")], vec![json!("call"), json!("hang-up")]), "{end}");
        }
    }

    #[test]
    fn the_page_asks_only_for_files_that_are_served() {
        let page = include_str!("../web/index.html").to_owned() + include_str!("../web/style.css");
        for name in page.split('"').filter(|part| part.starts_with('/') && part.contains('.')) {
            assert!(FILES.iter().any(|(served, ..)| *served == &name[1..]), "{name} is not served");
        }
    }
}
