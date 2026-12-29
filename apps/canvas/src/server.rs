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

use crate::assistant::early::{self, Early};
use crate::assistant::export::{Meant, To};
use crate::assistant::{self, Assistant, Caller, Page, Pointed, Utterance, chat_tools, models};
use crate::hub::{Hand, Hub};
use crate::modules::{self, Gesture};
use crate::permissions::{self, Authority};
use crate::settings::{Settings, Values};
use crate::viewport::Report;
use crate::voice::{Ear, Sentence, Sound, Voice};

pub struct App {
    pub hub: Arc<Hub>,
    /// Without one, the canvas can still be used by hand.
    pub assistant: Option<Assistant>,
    pub voice: Option<Arc<Voice>>,
    pub authority: Arc<Authority>,
    /// Serves the viewport's files from here instead of from the binary, to work on them without rebuilding.
    pub web: Option<PathBuf>,
    pub settings: Arc<Settings>,
    pub pages: Pages,
    /// The switch for preparing early, and its tally.
    pub early: Arc<Early>,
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

    /// A window that only connected was not used yet: a tab in the background connects again by itself. It comes
    /// before those that were used, until it says that it is in front of the person.
    fn joins(&self, page: &Page) {
        self.all().insert(0, page.clone());
    }

    /// Who does what these words from elsewhere say about talking live. Only one microphone may open, that of the viewport
    /// that was used last, and whichever is open closes.
    fn meant(&self, text: &str) -> Vec<Page> {
        let pages = self.all();
        let first = if assistant::is_call(text) { pages.len().saturating_sub(1) } else { 0 };
        pages[first..].to_vec()
    }

    /// The viewport that was used last. Words from elsewhere that act on a window act on this one.
    fn last(&self) -> Option<Page> {
        self.all().last().cloned()
    }
}

pub fn router(app: Arc<App>) -> Router {
    // Browser lane: the one socket on which pages are seen and used. It lets in only who has the code, and it is a path
    // only of a canvas that was started with pages: on any other, `/pages` is as unknown as a path nobody ever wrote.
    let pages = match app.hub.browser.on() {
        true => Router::new().route("/pages", get(crate::browser::door::open)),
        false => Router::new(),
    };
    Router::new()
        .route("/live", get(live))
        .route("/edit", post(edit))
        .route("/look", get(look))
        .route("/session", get(async |State(app): State<Arc<App>>| Json(app.hub.session())))
        .route("/session/now", get(crate::assistant::session_context::now))
        .route("/say", post(say))
        .route("/early", get(tally))
        .route("/guide", get(guide))
        .merge(pages)
        .merge(crate::library::routes())
        .merge(crate::navigation::routes())
        .merge(crate::groups::routes()) // groups (store)
        .merge(crate::assets::routes())
        .merge(assistant::eyes::routes())
        .fallback(get(file))
        .layer(middleware::from_fn(only_local))
        .with_state(app)
}

/// chats (tools): the guide says nothing about chats unless a feed was started.
async fn guide(State(app): State<Arc<App>>) -> String {
    modules::guide() + &chat_tools::guide(&app.hub.feeds())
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
    "canvas-rows.js" "text/javascript; charset=utf-8"
    "asking.js" "text/javascript; charset=utf-8"
    "controls.css" "text/css; charset=utf-8"
    "controls.js" "text/javascript; charset=utf-8"
    "session-context.js" "text/javascript; charset=utf-8"
    "connect-tool.js" "text/javascript; charset=utf-8"
    "context-menu.js" "text/javascript; charset=utf-8"
    "embed.js" "text/javascript; charset=utf-8"
    "handle-tool.js" "text/javascript; charset=utf-8"
    "export.js" "text/javascript; charset=utf-8"
    "frame.css" "text/css; charset=utf-8"
    "frame.js" "text/javascript; charset=utf-8"
    "eyes.js" "text/javascript; charset=utf-8"
    "images.js" "text/javascript; charset=utf-8"
    "home.css" "text/css; charset=utf-8"
    "home.js" "text/javascript; charset=utf-8"
    "groups.js" "text/javascript; charset=utf-8"
    "laser.js" "text/javascript; charset=utf-8"
    "navigation.css" "text/css; charset=utf-8"
    "navigation.js" "text/javascript; charset=utf-8"
    "live.js" "text/javascript; charset=utf-8"
    "live-model.js" "text/javascript; charset=utf-8"
    "mentions.js" "text/javascript; charset=utf-8"
    "models.js" "text/javascript; charset=utf-8"
    "move-tool.js" "text/javascript; charset=utf-8"
    "mute.js" "text/javascript; charset=utf-8"
    "numbers.js" "text/javascript; charset=utf-8"
    "page-cover.js" "text/javascript; charset=utf-8"
    "page-hands.js" "text/javascript; charset=utf-8"
    "page-tile.js" "text/javascript; charset=utf-8"
    "painter.js" "text/javascript; charset=utf-8"
    "palette.js" "text/javascript; charset=utf-8"
    "permissions.css" "text/css; charset=utf-8"
    "permissions.js" "text/javascript; charset=utf-8"
    "preview.js" "text/javascript; charset=utf-8"
    "early.js" "text/javascript; charset=utf-8"
    "returned.js" "text/javascript; charset=utf-8"
    "runtime.js" "text/javascript; charset=utf-8"
    "selection-export.js" "text/javascript; charset=utf-8"
    "space.js" "text/javascript; charset=utf-8"
    "surface-title.js" "text/javascript; charset=utf-8"
    "svg.js" "text/javascript; charset=utf-8"
    "talk.js" "text/javascript; charset=utf-8"
    "tools.js" "text/javascript; charset=utf-8"
    "viewport.js" "text/javascript; charset=utf-8"
    "voice-controls.js" "text/javascript; charset=utf-8"
    "voice.js" "text/javascript; charset=utf-8"
    "windows.js" "text/javascript; charset=utf-8"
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
    let stage = app.hub.stage();
    stage.describe() + &app.hub.sight.look(&stage, &stage.shown) + &app.hub.marks.look(&stage, &stage.shown)
}

/// Words from somewhere else than a viewport, such as a dictation program.
async fn say(State(app): State<Arc<App>>, Json(utterance): Json<Utterance>) -> Response {
    let (pages, window) = (app.pages.meant(&utterance.text), app.pages.last());
    match &app.assistant {
        // Part cover (browser lane): page words from elsewhere. They can only hide.
        _ if crate::browser::words::heard(&app.hub, &utterance.text, None) => StatusCode::ACCEPTED.into_response(),
        // A bare number means a row of the list that this window shows, so the window gets it and nobody else.
        _ if window.as_ref().is_some_and(|window| crate::windows::hand(&utterance.text, window)) => {
            app.hub.tell(json!({"type": "heard", "text": utterance.text.trim()}));
            StatusCode::ACCEPTED.into_response()
        }
        _ if assistant::at_once(&app.hub, &utterance.text, &pages, window.as_ref()) => {
            StatusCode::ACCEPTED.into_response()
        }
        Some(assistant) => {
            assistant.say(utterance);
            StatusCode::ACCEPTED.into_response()
        }
        None => (StatusCode::SERVICE_UNAVAILABLE, NO_ASSISTANT).into_response(),
    }
}

/// The tally of preparing early. There is none while that is off.
async fn tally(State(app): State<Arc<App>>) -> Result<String, StatusCode> {
    app.early.report().ok_or(StatusCode::NOT_FOUND)
}

const NO_ASSISTANT: &str = "There is no assistant. Install NeoPi and start the canvas again.";

/// What a viewport sends.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum FromViewport {
    Say(Utterance),
    Stop,
    /// It is in front of the person: it can be seen, or it got the focus. That is using it, and nothing else.
    Seen,
    /// A thing was dragged. `live` while the pointer is still down.
    Move {
        surface: String,
        id: String,
        to: [f32; 2],
        live: bool,
        /// The other things it pointed at, which go along.
        #[serde(default)]
        with: Vec<String>,
    },
    /// A thing was pulled at its corner to this width and height.
    Size {
        surface: String,
        id: String,
        size: [f32; 2],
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
    /// A stroke of the laser pointer, or all of them taken back.
    Laser(crate::laser::Sent),
    /// What it reports about words before it sends them. Only a viewport that was told to does.
    Early(early::Report),
    /// An answer to the question that is shown, or a change of what the assistant may do.
    Permit(permissions::Request),
    /// It wants a picture of these things, by id or call number, and is told what belongs in it.
    Export {
        surface: String,
        things: Vec<String>,
        to: To,
        /// Its frame view asks once more because the canvas changed under it.
        #[serde(default)]
        again: bool,
    },
    /// What came of a picture it was asked for, and which telling of the canvas it painted.
    Exported {
        id: u64,
        rev: u64,
        ok: bool,
        text: String,
    },
    /// It changes settings. With an `id` it is told what came of it, in a message of its own that names the `id`.
    /// With the `revision` of the settings that a typed text began from, the change is refused if the setting got
    /// another value since, and the answer brings the settings as they are now.
    Configure {
        id: Option<u64>,
        patch: Values,
        revision: Option<u64>,
    },
    /// It wishes for another model, another serving of it or another level of thinking: whatever of these it names.
    Model {
        id: Option<u64>,
        entry: Option<String>,
        serving: Option<String>,
        effort: Option<String>,
    },
}

async fn live(State(app): State<Arc<App>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| serve_viewport(app, socket))
}

async fn serve_viewport(app: Arc<App>, socket: WebSocket) {
    let (mut held, ear) = (None, Arc::new(Ear::default()));
    let (back, own) = Page::new();
    app.pages.joins(&back);
    // A window that was only opened can already paint what the assistant orders.
    app.hub.exports.uses(&back);
    talk(&app, socket, &mut held, &ear, back.clone(), own).await;
    if let Some(assistant) = &app.assistant {
        assistant.hang_up(back, None);
    }
    if let Some(voice) = &app.voice {
        voice.leave(&ear);
    }
    if let Some((_, _, hand, _)) = held {
        app.hub.let_go(&hand);
    }
}

/// What a viewport drags: the surface, the thing, the hand, and the opening of the document it is on.
type Held = Option<(String, String, Hand, u64)>;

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
        next.push(app.settings.message().to_string().into());
        next.push(models::message(&app.hub, &app.settings).to_string().into());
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
        // Preparing early: a viewport reports only if it hears this.
        next.extend(app.early.hello());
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
                        // The settings may have been among what was skipped.
                        next.push(app.settings.message().to_string().into());
                        next.push(models::message(&app.hub, &app.settings).to_string().into());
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
    let message: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if message["type"] == "viewport" {
        // Where its camera has come to rest. That happens by itself, too, so it is not the person using this viewport.
        let doc = message["doc"].as_str().map(str::to_owned);
        let report: Report = serde_json::from_value(message).map_err(|e| e.to_string())?;
        app.hub.sees(back, doc.as_deref(), report);
        return Ok(());
    }
    if message["type"] == "rendered" {
        // A picture that the assistant asked this page for. The page drew it by itself, so nobody used the page.
        let reply = serde_json::from_value(message).map_err(|e| e.to_string())?;
        assistant::eyes::rendered(&app.hub, back, reply);
        return Ok(());
    }
    if message["type"] == "listed" {
        // A numbered list came or went on its screen. Home comes by itself too, so nobody used the page by that.
        return crate::windows::listed(back, message);
    }
    let message = serde_json::from_value(message).map_err(|e| e.to_string())?;
    // Preparing early: a report is not the person turning to this viewport either.
    if let FromViewport::Early(report) = message {
        app.early.hear(report, app.assistant.as_ref(), back, ear);
        return Ok(());
    }
    // A page says which document it shows. What it sends about one that was put away since must not land on another.
    let meant = serde_json::from_str::<Value>(text).ok().and_then(|all| all["doc"].as_str().map(str::to_owned));
    if let FromViewport::Exported { id, rev, ok, text } = message {
        // A window answers an order by itself, so that is not the person using it. It is checked against the order,
        // not against what is open now: the order says which canvas the picture is of.
        app.hub.exports.done(back, id, meant.as_deref(), rev, if ok { Ok(text) } else { Err(text) });
        return Ok(());
    }
    if let FromViewport::Export { surface, things, to, again: true } = &message {
        // An open frame view asks again by itself whenever the canvas changes: that is not the person using this
        // window either, so the voice and the assistant's pictures stay with the one they do use.
        let meant = Meant { doc: meant.as_deref(), turn: None };
        drop(app.hub.exports.order(&app.hub, Some(surface), things, *to, Some(back), meant)?);
        return Ok(());
    }
    if matches!(message, FromViewport::Say(_) | FromViewport::Call { .. }) {
        // Their words are about what this viewport shows.
        app.hub.sight.speaks(back);
    }
    app.pages.uses(back);
    app.hub.exports.uses(back);
    if let Some(voice) = &app.voice {
        // The voice follows the person to the viewport they use. If they only look at another one, it finishes first.
        voice.listen(ear, matches!(message, FromViewport::Say(_) | FromViewport::Stop));
    }
    // The viewport has gone quiet for whatever was asked. This was nothing that ends what is being said.
    let goes_on = || app.voice.iter().for_each(|voice| voice.answer(ear, true));
    let acts = matches!(
        message,
        FromViewport::Say(_)
            | FromViewport::Move { .. }
            | FromViewport::Size { .. }
            | FromViewport::Undo
            | FromViewport::Redo
            | FromViewport::Show { .. }
            | FromViewport::Point { .. }
            | FromViewport::Export { .. }
            | FromViewport::Laser(_)
    );
    // The opening is read with the check, in one step, and goes along with the words and the hand.
    let said_to = app.hub.said_to(meant.as_deref());
    let turn = said_to.unwrap_or_else(|| app.hub.turn());
    // Browser lane: hiding the pages is never too late.
    let hides = matches!(&message, FromViewport::Say(said) if crate::browser::words::hides(&app.hub, &said.text));
    if acts && !hides && said_to.is_none() {
        if let FromViewport::Say(utterance) = &message {
            goes_on();
            assistant::give_back(&app.hub, utterance);
        }
        return Err("Another canvas was opened in the meantime, so that was not done.".into());
    }
    match message {
        // Part cover (browser lane): page words said in this window.
        FromViewport::Say(utterance) if crate::browser::words::heard(&app.hub, &utterance.text, Some(back)) => {
            goes_on()
        }
        FromViewport::Say(utterance)
            if assistant::at_once(&app.hub, &utterance.text, slice::from_ref(back), Some(back)) =>
        {
            goes_on()
        }
        FromViewport::Say(utterance) => match assistant() {
            Ok(_) if utterance.text.trim().is_empty() => goes_on(),
            Ok(assistant) => assistant.say_at(utterance, Some(ear.clone()), turn),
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
        FromViewport::Move { surface, id, to, live, with } => {
            let hand = take(held, turn, &surface, &id, live);
            app.hub.gesture_with(&hand, &surface, &id, &with, Gesture::Move(to), live)?;
        }
        FromViewport::Size { surface, id, size, live } => {
            let hand = take(held, turn, &surface, &id, live);
            app.hub.gesture(&hand, &surface, &id, Gesture::Resize(size), live)?;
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
        FromViewport::Laser(sent) => crate::laser::hear(&app.hub, sent)?,
        FromViewport::Early(_) => {} // Answered above.
        FromViewport::Seen => {}     // Using the window is all it says, and that is noted above.
        FromViewport::Permit(request) => app.authority.request(request),
        // The person asked with their own hand, so nothing is asked of them. The window that asked paints.
        FromViewport::Export { surface, things, to, .. } => {
            let meant = Meant { doc: meant.as_deref(), turn: None };
            drop(app.hub.exports.order(&app.hub, Some(&surface), &things, to, Some(back), meant)?);
        }
        FromViewport::Exported { .. } => {}
        FromViewport::Configure { id, patch, revision } => {
            match (app.settings.configure_since(&patch, revision), id) {
                (Ok(mut settings), Some(id)) => {
                    settings["reply"] = json!(id);
                    back.tell(&settings);
                }
                (Ok(_), None) => {}
                (Err(refused), Some(id)) => {
                    // A save that came too late for what it changes brings the settings as they are now.
                    let stale = refused.now.is_some();
                    let mut told = refused.now.unwrap_or_else(|| json!({"type": "settings"}));
                    told["reply"] = json!(id);
                    told["error"] = json!({"key": refused.key, "text": refused.text, "stale": stale});
                    back.tell(&told);
                }
                (Err(refused), None) => return Err(refused.text),
            }
        }
        FromViewport::Model { id, entry, serving, effort } => {
            match (models::Wish::read(entry.as_deref(), serving.as_deref(), effort.as_deref()), id) {
                (Ok(wish), id) => app.hub.models.ask(wish, id.map(|id| (back.clone(), id))),
                // Whoever waits for this wish hears why it is none.
                (Err(problem), Some(id)) => back.tell(&json!({"type": "models", "reply": id, "error": problem})),
                (Err(problem), None) => return Err(problem),
            }
        }
    }
    Ok(())
}

/// The hand that goes on with a thing, or a new one. While `live` it keeps the thing, also if this step is refused.
/// A thing of the same name on another document is another thing, and takes a new hand: `turn` is `Hub::turn`.
fn take(held: &mut Held, turn: u64, surface: &str, id: &str, live: bool) -> Hand {
    let same = held.take_if(|(on, what, _, at)| on == surface && what == id && *at == turn);
    let hand = same.map(|(_, _, hand, _)| hand).unwrap_or_default();
    *held = live.then(|| (surface.to_owned(), id.to_owned(), hand.clone(), turn));
    hand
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
        let settings = Arc::new(Settings::open(hub.clone(), None, &Values::new()));
        let (pages, early) = (Pages::default(), Arc::default());
        App { hub, assistant: None, voice: None, authority, web: None, settings, pages, early }
    }

    /// What a canvas answers to a request for `path`: the status line, and the body of a request that asked for no
    /// socket. With `socket` the request is the opening of a socket, as a window sends it.
    async fn answer(app: App, path: &str, socket: bool) -> (String, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let served = tokio::spawn(async move { axum::serve(listener, router(Arc::new(app))).await });
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let upgrade = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                       Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let how = if socket { upgrade } else { "Connection: close\r\n" };
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n{how}\r\n").as_bytes()).await.unwrap();
        let mut heard = Vec::new();
        if socket {
            // An opened socket stays open, so only what comes first is read.
            let mut first = [0; 512];
            let n = stream.read(&mut first).await.unwrap();
            heard.extend_from_slice(&first[..n]);
        } else {
            stream.read_to_end(&mut heard).await.unwrap();
        }
        served.abort();
        let heard = String::from_utf8_lossy(&heard).into_owned();
        let (head, body) = heard.split_once("\r\n\r\n").unwrap_or((&heard, ""));
        (head.lines().next().unwrap_or_default().to_owned(), if socket { String::new() } else { body.to_owned() })
    }

    // Browser lane: the socket of the pages is a path only of a canvas that was started with them.
    #[tokio::test]
    async fn without_pages_their_socket_is_an_unknown_path_like_any_other() {
        let unknown = answer(app(), "/no-such-path", false).await;
        assert_eq!(unknown, ("HTTP/1.1 404 Not Found".to_owned(), String::new()));
        assert_eq!(answer(app(), "/pages", false).await, unknown);
        assert_eq!(answer(app(), "/pages", true).await, answer(app(), "/no-such-path", true).await);
        assert_eq!(answer(app(), "/pages", true).await.0, "HTTP/1.1 404 Not Found");
        // With them it is a socket, which whoever asks for one gets, and has to present the code on.
        let on = app();
        let docs = crate::browser::site("docs=https://docs.example/start").unwrap();
        on.hub.browser.start(crate::browser::Setup { program: "unused".into(), sites: vec![docs] }).unwrap();
        assert_eq!(answer(on, "/pages", true).await.0, "HTTP/1.1 101 Switching Protocols");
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
            let expected = match operation.kind() {
                // Whoever keeps a standing instruction asks about each one, whatever is granted.
                _ if operation == Operation::Instruct => Decision::Ask,
                kind => kind.map_or(Decision::Allow, Kind::unset),
            };
            assert_eq!(app.authority.authorize(operation, "x"), expected, "{operation:?}");
        }
    }

    #[tokio::test]
    async fn a_page_that_asks_for_a_picture_is_told_what_belongs_in_it_and_only_its_answer_counts() {
        let (app, (page, mut own), (other, mut other_own)) = (app(), Page::new(), Page::new());
        app.hub
            .edit(&[
                json!({"op": "open", "surface": "k", "module": "kanban", "title": "Budget"}),
                json!({"kind": "column", "id": "todo", "title": "To do"}),
                json!({"kind": "task", "id": "count", "title": "Count", "column": "todo"}),
            ])
            .unwrap();
        let (doc, rev) = app.hub.doc();
        let send = |from: &Page, message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), from);
        let told = |own: &mut mpsc::Receiver<Arc<str>>| {
            own.try_recv().ok().map(|text| serde_json::from_str::<Value>(&text).unwrap())
        };

        // The page that asked paints, and the column brings its task.
        send(&page, json!({"type": "export", "surface": "k", "things": ["#1"], "to": "file", "doc": doc})).unwrap();
        assert_eq!(
            told(&mut own).unwrap(),
            json!({"type": "export", "id": 1, "doc": doc, "rev": rev, "surface": "k",
                "things": ["todo"], "keys": ["todo", "count"], "to": "file"})
        );
        assert_eq!(told(&mut other_own), None);
        // What it says came of it is taken, whatever it was, and is nothing a page is told about.
        send(&page, json!({"type": "exported", "id": 1, "rev": rev, "ok": true, "text": "Saved.", "doc": doc}))
            .unwrap();
        send(&other, json!({"type": "exported", "id": 9, "rev": rev, "ok": false, "text": "No.", "doc": doc})).unwrap();

        // What is not there, a place that is none, and a page that shows another canvas: nothing is ordered.
        send(&page, json!({"type": "export", "surface": "k", "things": ["#9"], "to": "file", "doc": doc})).unwrap_err();
        send(&page, json!({"type": "export", "surface": "x", "things": ["#1"], "to": "file", "doc": doc})).unwrap_err();
        send(&page, json!({"type": "export", "surface": "k", "things": ["#1"], "to": "printer", "doc": doc}))
            .unwrap_err();
        send(&page, json!({"type": "export", "surface": "k", "things": ["#1"], "to": "file", "doc": "another"}))
            .unwrap_err();
        assert_eq!((told(&mut own), told(&mut other_own)), (None, None));

        // What the assistant orders goes to the window that was used last, and only that window can answer it.
        let answered =
            app.hub.exports.order(&app.hub, None, &["#2".into()], To::Clipboard, None, Meant::default()).unwrap();
        let order = told(&mut own).unwrap();
        assert_eq!((&order["id"], &order["keys"], told(&mut other_own)), (&json!(2), &json!(["count"]), None));
        send(&other, json!({"type": "exported", "id": 2, "rev": rev, "ok": true, "text": "Not mine.", "doc": doc}))
            .unwrap();
        send(&page, json!({"type": "exported", "id": 2, "rev": rev, "ok": true, "text": "Copied.", "doc": doc}))
            .unwrap();
        assert_eq!(answered.await, Ok(Ok("Copied.".into())));
        // A window answers by itself, so its answer does not make it the one that was used last.
        send(&other, json!({"type": "exported", "id": 9, "rev": rev, "ok": true, "text": "Late.", "doc": doc}))
            .unwrap();
        drop(app.hub.exports.order(&app.hub, None, &["#2".into()], To::Clipboard, None, Meant::default()).unwrap());
        assert_eq!((told(&mut own).map(|order| order["id"].clone()), told(&mut other_own)), (Some(json!(3)), None));
        // Neither does a frame view that asks again because the canvas changed under it: it is told, and the next
        // picture of the assistant still goes to the window that the person uses.
        send(
            &other,
            json!({"type": "export", "surface": "k", "things": ["todo"], "to": "frame", "again": true, "doc": doc}),
        )
        .unwrap();
        assert_eq!(told(&mut other_own).map(|order| order["to"].clone()), Some(json!("frame")));
        drop(app.hub.exports.order(&app.hub, None, &["#2".into()], To::Clipboard, None, Meant::default()).unwrap());
        assert_eq!((told(&mut own).map(|order| order["id"].clone()), told(&mut other_own)), (Some(json!(5)), None));
        // Asked by the person's hand, it is the window in use.
        send(&other, json!({"type": "export", "surface": "k", "things": ["todo"], "to": "frame", "doc": doc})).unwrap();
        drop(app.hub.exports.order(&app.hub, None, &["#2".into()], To::Clipboard, None, Meant::default()).unwrap());
        assert_eq!(told(&mut own), None);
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
    fn a_window_that_only_connected_is_not_the_one_used_last_until_it_is_seen() {
        let app = app();
        let ((one, _own), (other, _others)) = (Page::new(), Page::new());
        let last = |page: &Page| app.pages.last().is_some_and(|last| last.is(page));
        app.pages.joins(&one);
        assert!(last(&one));
        handle(&app, r#"{"type": "undo"}"#, &mut None, &Arc::default(), &one).unwrap_err();
        // A tab in the background connects, as all do after the canvas was started again. Words from elsewhere
        // that act on a window still act where the person is.
        app.pages.joins(&other);
        assert!(last(&one));
        // Until that one comes to the front.
        handle(&app, r#"{"type": "seen"}"#, &mut None, &Arc::default(), &other).unwrap();
        assert!(last(&other));
    }

    #[test]
    fn a_report_about_unsent_words_is_not_the_person_turning_to_a_window() {
        let app = app();
        let ((one, _own), (other, _others)) = (Page::new(), Page::new());
        for page in [&one, &other] {
            app.pages.uses(page);
        }
        let armed = json!({"type": "early", "is": "armed", "request": 1, "revision": 1, "text": "Draw", "view": []});
        handle(&app, &armed.to_string(), &mut None, &Arc::default(), &one).unwrap();
        assert!(matches!(&app.pages.meant("talk to me")[..], [only] if only.is(&other)));
        // Words that say which report they were are still words.
        let say = json!({"type": "say", "text": "Draw", "early": {"request": 1, "revision": 1}});
        handle(&app, &say.to_string(), &mut None, &Arc::default(), &one).unwrap_err();
        assert!(matches!(&app.pages.meant("talk to me")[..], [only] if only.is(&one)));
    }

    #[test]
    fn a_page_that_changes_settings_hears_what_came_of_it() {
        let hub = Arc::new(Hub::open(None).unwrap());
        let settings = Arc::new(Settings::open(hub.clone(), None, &Values::new()));
        let app = App { settings, ..app() };
        let (page, mut own) = Page::new();
        let mut answer = |message: Value| {
            let result = handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
            (result, own.try_recv().ok().map(|told| serde_json::from_str::<Value>(&told).unwrap()))
        };
        // Nothing is saved here, and where the canvas is kept is never a page's to say.
        let (result, told) = answer(json!({"type": "configure", "id": 7, "patch": {"file": "elsewhere.json"}}));
        let told = told.unwrap();
        assert!(result.is_ok());
        assert_eq!(
            (&told["type"], &told["reply"], &told["error"]["key"]),
            (&json!("settings"), &json!(7), &json!("file"))
        );
        // Without a number there is nobody to answer, so the page is told as about any other problem.
        let (result, told) = answer(json!({"type": "configure", "patch": {"port": 9000}}));
        assert!(result.unwrap_err().contains("Nothing is saved") && told.is_none());
        let (result, told) = answer(json!({"type": "configure", "id": 8, "patch": {}}));
        let told = told.unwrap();
        assert!(result.is_ok());
        assert_eq!((&told["reply"], &told["values"]["port"], told.get("error")), (&json!(8), &json!(8790), None));
        // A save that began from an older picture of the setting is not made, and brings the newer one.
        let seen = told["revision"].clone();
        app.settings.configure(json!({"instructions": "Align to a grid."}).as_object().unwrap()).unwrap();
        let stale = json!({"type": "configure", "id": 9, "revision": seen, "patch": {"instructions": "Use blue."}});
        let told = answer(stale).1.unwrap();
        assert_eq!(
            (&told["reply"], &told["error"]["stale"], &told["error"]["key"]),
            (&json!(9), &json!(true), &json!("instructions"))
        );
        assert_eq!(told["values"]["instructions"], "Align to a grid.");
        let merged = json!({"instructions": "Align to a grid.\nUse blue."});
        let again = json!({"type": "configure", "id": 10, "revision": told["revision"], "patch": merged});
        let told = answer(again).1.unwrap();
        assert_eq!((told.get("error"), &told["values"]["instructions"]), (None, &json!("Align to a grid.\nUse blue.")));
    }

    #[test]
    fn a_page_that_says_where_it_looks_is_not_used_by_that() {
        let hub = Arc::new(Hub::open(None).unwrap());
        let settings = Arc::new(Settings::open(hub.clone(), None, &Values::new()));
        let app = App { settings, ..app() };
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        app.hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        let ((one, _own), (other, _others)) = (Page::new(), Page::new());
        for page in [&one, &other] {
            app.pages.uses(page);
        }
        let report = json!({
            "type": "viewport", "surface": "s", "zoom": 1, "size": {"w": 800, "h": 600},
            "frame": {"x": 2000, "y": 0, "w": 800, "h": 600},
        });
        handle(&app, &report.to_string(), &mut None, &Arc::default(), &one).unwrap();
        // The other one was used last, and still is.
        assert!(matches!(&app.pages.meant("talk to me")[..], [only] if only.is(&other)));
        // What it said is kept for whoever looks.
        let seen = app.hub.look();
        assert!(
            seen.ends_with("\nOn `s` the person sees none of its things, only an empty part of it. Out of view: #1."),
            "{seen}"
        );
    }

    #[test]
    fn a_page_that_still_shows_the_canvas_that_was_left_says_nothing_about_the_one_that_came() {
        let app = app();
        let board = json!({"op": "open", "surface": "s", "module": "board"});
        app.hub.edit(&[board.clone(), json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        let (page, _own) = Page::new();
        let send = |message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
        // Far from the card, so that there is something to tell.
        let report = |doc: &str| {
            json!({"type": "viewport", "doc": doc, "surface": "s", "zoom": 1, "size": {"w": 800, "h": 600},
            "frame": {"x": 2000, "y": 0, "w": 800, "h": 600}})
        };
        send(report("main")).unwrap();
        assert!(app.hub.sight.report("s").is_some());
        // Another canvas with a surface of the same name. The report of the old one is gone with it.
        let stage = crate::stage::tests::stage(json!([board, {"kind": "card", "id": "b", "title": "Confirm"}]));
        let other = crate::library::Opened { id: "other".into(), stage, file: None, lock: None, tag: None };
        app.hub.switch(other).unwrap();
        assert!(app.hub.sight.report("s").is_none());
        // The window has not drawn the new canvas yet and reports what it still shows: that is not kept against it.
        send(report("main")).unwrap();
        assert!(app.hub.sight.report("s").is_none() && !app.hub.look().contains("Out of view"));
        send(report("other")).unwrap();
        assert!(app.hub.sight.report("s").is_some() && app.hub.look().contains("Out of view"));
    }

    #[tokio::test]
    async fn a_page_that_sends_a_picture_is_not_used_by_that() {
        use crate::measure::Region;
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        app.hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        let ((one, mut own), (other, _others)) = (Page::new(), Page::new());
        let send = |page: &Page, message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), page);
        let shows = json!({"type": "viewport", "surface": "s", "zoom": 1, "size": {"w": 800, "h": 600}, "fitted": true,
            "frame": {"x": 0, "y": 0, "w": 800, "h": 600}});
        // The other one was used last and reported last, but the person spoke at the first.
        send(&one, shows.clone()).unwrap();
        send(&other, shows).unwrap();
        // Without an assistant the words go nowhere, but they were said at this page.
        send(&one, json!({"type": "say", "text": "how does it look"})).unwrap_err();
        app.pages.uses(&other);
        let answered = assistant::eyes::picture(&app.hub, app.hub.stage_at(), "s", &Region::All, 512);
        let asked: Value = serde_json::from_str(&own.try_recv().unwrap()).unwrap();
        assert_eq!(asked["type"], "render");
        let picture = json!({"type": "rendered", "id": asked["id"], "mime": "image/png",
            "data": assistant::eyes::png_of(512, 256), "width": 512, "height": 256, "theme": "light"});
        send(&one, picture).unwrap();
        assert_eq!(answered.await.unwrap().unwrap().theme, "light");
        assert!(matches!(&app.pages.meant("talk to me")[..], [only] if only.is(&other)));
        // What is no answer at all is a problem of the page that sent it, and of nobody else.
        send(&one, json!({"type": "rendered", "id": "seven"})).unwrap_err();
    }

    #[test]
    fn a_stroke_of_the_laser_pointer_is_shown_to_every_page_and_changes_nothing() {
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        app.hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        let ((one, _own), (other, _others)) = (Page::new(), Page::new());
        for page in [&one, &other] {
            app.pages.uses(page);
        }
        let (before, mut all) = (app.hub.stage().describe(), app.hub.watch().1);
        let stroke =
            json!({"type": "laser", "id": "k1", "surface": "s", "color": "rose", "zoom": 2, "points": [[1, 2]]});
        handle(&app, &stroke.to_string(), &mut None, &Arc::default(), &one).unwrap();
        let shown: Value = serde_json::from_str(&all.try_recv().unwrap()).unwrap();
        assert_eq!(
            (&shown["type"], &shown["stroke"]["id"], &shown["reads"]),
            (&json!("laser"), &json!("k1"), &json!("Pink: at #1"))
        );
        // Drawing is using that window, and it is no change to the canvas: nothing to save and nothing to undo.
        assert!(matches!(&app.pages.meant("talk to me")[..], [only] if only.is(&one)));
        assert_eq!(app.hub.stage().describe(), before);
        // Whoever looks reads what waits for the assistant, and taking it back leaves nothing.
        assert!(app.hub.marks.look(&app.hub.stage(), &["s".to_owned()]).contains("1. pink: a point at #1 `a`."));
        handle(&app, &json!({"type": "laser", "wipe": true}).to_string(), &mut None, &Arc::default(), &one).unwrap();
        let gone: Value = serde_json::from_str(&all.try_recv().unwrap()).unwrap();
        assert_eq!((&gone["gone"], &gone["wiped"]), (&json!(["k1"]), &json!(true)));
        assert!(app.hub.marks.look(&app.hub.stage(), &["s".to_owned()]).is_empty());
        let wrong =
            json!({"type": "laser", "id": "k2", "surface": "s", "color": "black", "zoom": 1, "points": [[1, 2]]});
        assert!(handle(&app, &wrong.to_string(), &mut None, &Arc::default(), &one).is_err());
        // The last thing that can be undone is still the card.
        assert!(app.hub.step(true) && !app.hub.stage().describe().contains("Form"));
    }

    #[test]
    fn strokes_of_the_laser_pointer_stay_with_the_canvas_they_were_drawn_on_and_ask_nothing() {
        use crate::permissions::{Decision, Operation};
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        app.hub.edit(&[json!({"kind": "card", "id": "a", "title": "Form", "at": [0, 0]})]).unwrap();
        let (page, _own) = Page::new();
        let send = |message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
        // Also when the assistant may not paint: a stroke is the person's, and telling of it is no call of a tool.
        send(json!({"type": "permit", "do": "grant", "kind": "paint", "level": "deny"})).unwrap();
        assert_eq!(app.authority.authorize(Operation::Paint, "s"), Decision::Deny);
        let mut all = app.hub.watch().1;
        let stroke = |doc: &str, id: &str| json!({"type": "laser", "doc": doc, "id": id, "surface": "s", "color": "rose", "zoom": 2, "points": [[1, 2]]});
        let view = ["s".to_owned()];
        send(stroke("main", "k1")).unwrap();
        assert!(app.hub.marks.waiting(&view));
        // Another canvas, with a surface of the same name.
        let stage = crate::stage::tests::stage(json!([{"op": "open", "surface": "s", "module": "board"}]));
        let other = crate::library::Opened { id: "other".into(), stage, file: None, lock: None, tag: None };
        app.hub.switch(other).unwrap();
        assert!(!app.hub.marks.waiting(&view));
        assert!(app.hub.marks.look(&app.hub.stage(), &view).is_empty());
        assert!(app.hub.marks.last(&app.hub.stage()).is_none());
        // Every page hears that they are gone, before it hears of the other canvas, and nobody is asked anything.
        let told: Vec<Value> =
            std::iter::from_fn(|| all.try_recv().ok()).map(|told| serde_json::from_str(&told).unwrap()).collect();
        let wiped = told.iter().position(|told| told["wiped"] == json!(true)).unwrap();
        let opened = told.iter().position(|told| told["type"] == "stage" && told["doc"] == "other").unwrap();
        assert_eq!(told[wiped]["gone"], json!(["k1"]));
        assert!(wiped < opened && told.iter().all(|told| told["type"] != "ask"), "{told:?}");
        // A window that still shows the canvas that was put away draws on nothing.
        send(stroke("main", "k2")).unwrap_err();
        assert!(!app.hub.marks.waiting(&view));
        send(stroke("other", "k3")).unwrap();
        assert!(app.hub.marks.waiting(&view));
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
                assert!(assistant::at_once(&hub, words, &pages.meant(words), pages.last().as_ref()));
            }
            // "Mute" is also about reading aloud, and that only in the window that was used last.
            let last = if matches!(end, "mute" | "voice off") {
                vec!["call", "silent", "hang-up"]
            } else {
                vec!["call", "hang-up"]
            };
            let told = (told(&mut own), told(&mut others));
            assert_eq!(told, (vec![json!("hang-up")], last.into_iter().map(Value::from).collect()), "{end}");
        }
    }

    #[tokio::test]
    async fn words_from_elsewhere_act_in_the_window_that_was_used_last() {
        let app = Arc::new(app());
        let ((one, mut own), (other, mut others)) = (Page::new(), Page::new());
        for page in [&one, &other] {
            app.pages.uses(page);
        }
        let told = |page: &mut mpsc::Receiver<Arc<str>>| -> Vec<Value> {
            std::iter::from_fn(|| page.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect()
        };
        let post = |text: &str| say(State(app.clone()), Json(serde_json::from_value(json!({"text": text})).unwrap()));
        assert_eq!(post("settings").await.status(), StatusCode::ACCEPTED);
        assert!(told(&mut own).is_empty());
        assert_eq!(told(&mut others)[0]["what"], "settings");
        // A window says by itself which list it shows, and that does not make it the one that was used last.
        let send = |from: &Page, message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), from);
        send(&one, json!({"type": "listed", "list": "home", "canvases": [[1, "main"]]})).unwrap();
        // Without a list in that window a bare number is for the assistant, and there is none here.
        assert_eq!(post("open one").await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(told(&mut own).is_empty() && told(&mut others).is_empty());
        send(&other, json!({"type": "listed", "list": "switcher"})).unwrap();
        assert_eq!(post("Open one.").await.status(), StatusCode::ACCEPTED);
        assert_eq!(told(&mut others), [json!({"type": "do", "what": "said", "text": "Open one."})]);
        assert!(told(&mut own).is_empty());
        // What a page types is its own, whoever was used last.
        send(&one, json!({"type": "say", "text": "laser"})).unwrap();
        assert_eq!(told(&mut own)[0]["what"], "laser");
        assert!(told(&mut others).is_empty());
    }

    #[test]
    fn what_a_page_sends_for_a_canvas_that_was_put_away_does_not_land() {
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "board"})]).unwrap();
        app.hub.edit(&[json!({"kind": "note", "id": "a", "text": "a", "at": [0, 0]})]).unwrap();
        let (page, _own) = Page::new();
        let mut later = app.hub.watch().1;
        let send = |message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
        let at = || app.hub.stage().current().unwrap().things[0].pos;
        let drag =
            |doc: &str| json!({"type": "move", "doc": doc, "surface": "s", "id": "a", "to": [90, 0], "live": false});
        send(drag("gone")).unwrap_err();
        assert_eq!(at(), Some([0.0, 0.0]));
        // Words are kept for the person, who may want to say them to this canvas.
        send(json!({"type": "say", "doc": "gone", "text": "make it red"})).unwrap_err();
        let back: Value = serde_json::from_str(&later.try_recv().unwrap()).unwrap();
        assert_eq!((&back["type"], &back["text"]), (&json!("unsaid"), &json!("make it red")));
        send(drag("main")).unwrap();
        assert_eq!(at(), Some([90.0, 0.0]));
        // A page that says nothing about it means the canvas that is open, as before there was more than one.
        send(json!({"type": "undo"})).unwrap();
        assert_eq!(at(), Some([0.0, 0.0]));
    }

    #[test]
    fn a_pull_at_a_corner_for_a_canvas_that_was_put_away_does_not_land() {
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "sketch"})]).unwrap();
        app.hub.edit(&[json!({"kind": "box", "id": "a", "text": "Form", "size": [200, 100], "at": [0, 0]})]).unwrap();
        let (page, _own) = Page::new();
        let send = |message: Value| handle(&app, &message.to_string(), &mut None, &Arc::default(), &page);
        let size = || app.hub.stage().current().unwrap().things[0].props["size"].clone();
        let pull = |doc: &str| json!({"type": "size", "doc": doc, "surface": "s", "id": "a", "size": [300, 150], "live": false});
        send(pull("gone")).unwrap_err();
        assert_eq!(size(), json!([200, 100]));
        send(pull("main")).unwrap();
        assert_eq!(size(), json!([300.0, 150.0]));
    }

    #[test]
    fn a_hand_on_the_canvas_is_asked_nothing_and_what_it_moves_together_is_one_step() {
        use crate::permissions::{Decision, Operation};
        let app = app();
        app.hub.edit(&[json!({"op": "open", "surface": "s", "module": "sketch"})]).unwrap();
        app.hub
            .edit(&[
                json!({"kind": "box", "id": "a", "text": "Form", "at": [0, 0]}),
                json!({"kind": "box", "id": "b", "text": "Confirm", "at": [300, 0]}),
            ])
            .unwrap();
        let ((page, _own), mut held) = (Page::new(), None);
        let mut send = |message: Value| handle(&app, &message.to_string(), &mut held, &Arc::default(), &page);
        // Also when the assistant may not paint, the person may.
        send(json!({"type": "permit", "do": "grant", "kind": "paint", "level": "deny"})).unwrap();
        assert_eq!(app.authority.authorize(Operation::Paint, "s"), Decision::Deny);
        let mut told = app.hub.watch().1;
        let at =
            || app.hub.stage().current().unwrap().things.iter().map(|thing| thing.pos.unwrap()).collect::<Vec<_>>();
        for (to, live) in [([40, 0], true), ([90, 20], true), ([90, 20], false)] {
            send(json!({"type": "move", "surface": "s", "id": "a", "to": to, "live": live, "with": ["b"]})).unwrap();
        }
        assert_eq!(at(), [[90.0, 20.0], [390.0, 20.0]]);
        while let Ok(message) = told.try_recv() {
            assert!(!message.contains(r#""type":"ask""#), "{message}");
        }
        send(json!({"type": "undo"})).unwrap();
        assert_eq!(at(), [[0.0, 0.0], [300.0, 0.0]]);
        send(json!({"type": "undo"})).unwrap();
        assert!(app.hub.stage().current().is_none_or(|surface| surface.things.is_empty()));
    }

    #[test]
    fn the_page_asks_only_for_files_that_are_served() {
        let page =
            [include_str!("../web/index.html"), include_str!("../web/style.css"), include_str!("../web/controls.css")]
                .concat();
        for name in page.split('"').filter(|part| part.starts_with('/') && part.contains('.')) {
            assert!(FILES.iter().any(|(served, ..)| *served == &name[1..]), "{name} is not served");
        }
    }

    #[test]
    fn the_scripts_import_only_scripts_that_are_served() {
        for (script, _, bytes) in FILES.iter().filter(|(name, ..)| name.ends_with(".js")) {
            let text = std::str::from_utf8(bytes).unwrap();
            for name in text.split("from './").skip(1).filter_map(|rest| rest.split('\'').next()) {
                assert!(
                    FILES.iter().any(|(served, ..)| *served == name),
                    "{script} imports {name}, which is not served"
                );
            }
        }
    }

    #[test]
    fn a_move_names_what_goes_along_only_if_something_does_and_a_resize_is_understood() {
        let read = |text: &str| serde_json::from_str::<FromViewport>(text).unwrap();
        let alone = read(r#"{"type":"move","surface":"s","id":"a","to":[1,2],"live":true}"#);
        assert!(matches!(alone, FromViewport::Move { with, .. } if with.is_empty()));
        let more = read(r#"{"type":"move","surface":"s","id":"a","to":[1,2],"live":false,"with":["b","c"]}"#);
        assert!(matches!(more, FromViewport::Move { with, live: false, .. } if with == ["b", "c"]));
        let size = read(r#"{"type":"size","surface":"s","id":"a","size":[300,200],"live":true}"#);
        assert!(matches!(size, FromViewport::Size { size: [300.0, 200.0], live: true, .. }));
    }

    /// groups (store): a canvas with a file of its own and that experiment switched as asked, behind the real routes on
    /// a port of its own. Gives where it listens and the folder to take away again.
    async fn grouped(name: &str, on: bool) -> (Arc<App>, String, PathBuf) {
        use crate::library::Library;
        let folder = std::env::temp_dir().join(format!("gruve-canvas-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let library = Arc::new(Library::beside(Some(folder.join("canvas.json"))).unwrap().grouped(on));
        let opened = library.resume().unwrap();
        let hub = Arc::new(Hub::with(library, opened));
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Sign-up"})]).unwrap();
        let authority = Authority::open(None, hub.clone());
        let settings = Arc::new(Settings::open(hub.clone(), None, &Values::new()));
        let (pages, early) = (Pages::default(), Arc::default());
        let app = Arc::new(App { hub, assistant: None, voice: None, authority, web: None, settings, pages, early });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let routes = router(app.clone());
        tokio::spawn(async move { axum::serve(listener, routes).await });
        (app, host, folder)
    }

    /// One request as a browser makes it, and the status and the body of the answer.
    async fn ask(host: &str, method: &str, path: &str, origin: Option<&str>, body: &str) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let origin = origin.map(|origin| format!("Origin: {origin}\r\n")).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{origin}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
        let status = head.split(' ').nth(1).and_then(|status| status.parse().ok()).unwrap_or(0);
        (status, body.to_owned())
    }

    #[tokio::test]
    async fn the_groups_of_canvases_are_read_and_changed_by_the_page_and_by_nobody_else() {
        let (app, host, folder) = grouped("groups", true).await;
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_else(|_| panic!("no JSON: {text}"));
        let (status, body) = ask(&host, "GET", "/groups", None, "").await;
        assert_eq!((status, read(&body)), (200, json!({"save": true, "problem": null, "groups": []})));

        let (_, mut pages) = app.hub.watch();
        let create = json!({"do": "create", "name": "Budget", "canvas": "main"}).to_string();
        let (status, body) = ask(&host, "POST", "/groups", Some(&format!("http://{host}")), &create).await;
        let told = read(&body);
        let id = told["groups"][0]["id"].as_str().unwrap().to_owned();
        let budget = json!({"id": id, "name": "Budget", "canvases": ["main"]});
        assert_eq!((status, &told), (200, &json!({"save": true, "problem": null, "groups": [budget]})));
        // Every window hears that there is something new to fetch.
        let heard: Value = serde_json::from_str(&pages.try_recv().unwrap()).unwrap();
        assert_eq!(heard, json!({"type": "groups", "changed": true, "made": id}));
        let (status, body) = ask(&host, "GET", "/groups", None, "").await;
        assert_eq!((status, read(&body)), (200, told.clone()));

        // Each refusal has its own status and says in words what is wrong.
        for (change, status) in [
            (json!({"do": "create", "name": "budget"}), 409),
            (json!({"do": "create", "name": "  "}), 422),
            (json!({"do": "rename", "group": "Travel", "name": "Plans"}), 404),
            (json!({"do": "add", "group": "Budget", "canvas": "m8x2k1"}), 404),
            (json!({"do": "burn", "group": "Budget"}), 422),
            (json!({"name": "Travel"}), 422),
            (json!([{"do": "delete", "group": "Budget"}]), 422),
        ] {
            let (answered, body) = ask(&host, "POST", "/groups", None, &change.to_string()).await;
            assert_eq!(answered, status, "{change}: {body}");
            assert!(!body.is_empty() && serde_json::from_str::<Value>(&body).is_err(), "{change}: {body}");
        }
        let (status, _) = ask(&host, "POST", "/groups", None, "delete Budget").await;
        assert_eq!(status, 422);
        // Another website cannot make this browser read or change them.
        let delete = json!({"do": "delete", "group": "Budget"}).to_string();
        for origin in ["https://example.com", "null"] {
            assert_eq!(ask(&host, "POST", "/groups", Some(origin), &delete).await.0, 403, "{origin}");
            assert_eq!(ask(&host, "GET", "/groups", Some(origin), "").await.0, 403, "{origin}");
        }
        let (_, body) = ask(&host, "GET", "/groups", None, "").await;
        assert_eq!(read(&body), told);

        let (status, body) = ask(&host, "POST", "/groups", None, &delete).await;
        assert_eq!((status, read(&body)["groups"].clone()), (200, json!([])));
        // The page's part of it is among the files.
        assert_eq!(ask(&host, "GET", "/groups.js", None, "").await.0, 200);

        // Said in a sentence, it is done without the assistant.
        assert!(assistant::at_once(&app.hub, "New canvas group Travel.", &[], None));
        assert!(assistant::at_once(&app.hub, "Add this canvas to group Travel, please.", &[], None));
        let (_, body) = ask(&host, "GET", "/groups", None, "").await;
        let told = read(&body);
        assert_eq!((&told["groups"][0]["name"], &told["groups"][0]["canvases"]), (&json!("Travel"), &json!(["main"])));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn without_the_experiment_there_are_no_groups_and_their_sentences_are_for_the_assistant() {
        let (app, host, folder) = grouped("no-groups", false).await;
        assert_eq!(ask(&host, "GET", "/groups", None, "").await.0, 404);
        let create = json!({"do": "create", "name": "Budget"}).to_string();
        // What any path without a route answers to a POST, so that nothing tells the experiment from its absence.
        assert_eq!(ask(&host, "POST", "/groups", None, &create).await.0, 405);
        assert_eq!(ask(&host, "POST", "/nothing", None, &create).await.0, 405);
        for words in ["New canvas group Budget.", "Add this canvas to group Budget."] {
            assert!(!assistant::at_once(&app.hub, words, &[], None), "{words}");
        }
        // Nothing was made for them, and the library answers as it always did.
        assert!(!folder.join("canvases").join(crate::groups::FILE).exists());
        assert_eq!(ask(&host, "GET", "/canvases", None, "").await.0, 200);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
