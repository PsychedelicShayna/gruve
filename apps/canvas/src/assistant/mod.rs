//! The conversation: what a person says goes to the assistant, and what the assistant says and paints comes back.

mod canvases;
pub mod chat_tools;
mod chunks;
mod draft;
pub mod early;
pub mod export;
pub mod eyes;
mod instant;
mod live;
pub mod models;
mod navigation;
mod neopi;
mod session;
pub mod session_context;
pub mod tally;
pub mod tools;

use std::cmp::Reverse;
use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};

use crate::hub::{Hub, Written};
use crate::modules;
use crate::permissions::{Authority, Decision, Heard, Operation, Verdict};
use crate::settings::Settings;
use crate::stage::Thing;
use crate::voice::{Ear, Sentences, Voice};
use draft::Draft;
use early::{Early, Gate, Why};
use instant::Action;
use live::Phone;
pub use live::{Caller, Page, refuse};
use neopi::{Event, NeoPi};
pub use neopi::{Launch, Refusal};
pub use session::Session;
use session_context::Told;
use tools::{Finish, Finished, Host, LOOK, PAINT, Reply, Run, ToolSpec};

/// What a person says, and what they point at while saying it.
#[derive(Debug, Deserialize)]
pub struct Utterance {
    pub text: String,
    #[serde(default)]
    pub pointed: Vec<Pointed>,
    /// The surfaces they had in view. Only the viewport they used knows this for sure; without one it is what is in view
    /// when the words arrive.
    pub view: Option<Vec<String>>,
    /// Which words these are, if their viewport reported them before it sent them. See `early`.
    #[serde(default, deserialize_with = "early::stamp")]
    pub early: Option<early::Stamp>,
    /// The question that was on the screen when these words began, if one was. Only that one can they answer.
    #[serde(default)]
    pub question: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Pointed {
    pub surface: String,
    pub id: String,
    /// The part of the thing, as its node calls it.
    pub part: Option<String>,
}

#[derive(Debug)]
enum Ask {
    /// What was said, the surfaces in view at that moment, who is told when the voice has fallen silent for it, the
    /// opening of the document it was said to, from `Hub::turn`, and the chat pages as they were then.
    Say(Utterance, Vec<String>, Option<Arc<Ear>>, u64, chat_tools::Seen),
    Stop(Option<Arc<Ear>>),
    /// A viewport wants to open its microphone for a live conversation.
    Ring(Caller),
    /// A viewport offers a connection for a live conversation, with what the person already points at.
    Call(String, Vec<Pointed>, Caller),
    HangUp(Page, Option<u64>),
    /// What the person points at while they talk live. That replaces what they pointed at before.
    Point(Vec<Pointed>, Page),
    /// A command for the assistant, and where its outcome goes.
    Command(Value, Answer),
    /// A viewport reports about words that it has not sent yet, and whose ear it has.
    Early(early::Report, Page, Arc<Ear>),
}

/// Where the outcome of a command goes.
type Answer = oneshot::Sender<Result<Value, Refusal>>;

/// Who waits for the outcome of a command.
enum Waiter {
    /// The canvas, which asks about the session once the assistant has started.
    Start,
    /// The canvas, which asks again after something was set. With the last of these questions goes the outcome of what
    /// was set, so that whoever set it finds the session up to date.
    Again(Option<(Answer, Value)>),
    Outside(Answer),
}

/// How long nothing must have been said before the assistant is asked for its models. It does one thing at a time and
/// may take seconds to find them all, and words that come meanwhile would have to wait for that.
const QUIET: Duration = Duration::from_secs(3);

/// The way into the conversation. It runs until every copy of this is dropped.
#[derive(Clone)]
pub struct Assistant {
    hub: Arc<Hub>,
    voice: Option<Arc<Voice>>,
    authority: Arc<Authority>,
    #[cfg_attr(not(test), allow(dead_code, reason = "the conversation reads them through `Host`"))]
    settings: Arc<Settings>,
    asks: mpsc::UnboundedSender<Ask>,
    chosen: Chosen,
}

/// The model and the thinking chosen in this run, for when the assistant has to start again within it.
type Chosen = Arc<Mutex<Option<(Option<String>, Option<String>)>>>;

/// What an assistant that starts now is launched with: the model and the thinking chosen while the last one ran, if
/// any were, and the person's standing instructions as they are at this moment.
fn begun(launch: &Launch, chosen: &Chosen, settings: &Settings) -> Launch {
    let mut launch = launch.clone();
    if let Some((model, thinking)) = chosen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
        launch.model = model.or(launch.model);
        launch.thinking = thinking.unwrap_or(launch.thinking);
    }
    launch.instructions = session_context::system(&launch.instructions, &session_context::standing(settings));
    launch
}

impl Assistant {
    /// Starts the conversation. The assistant itself starts right away, so that the first words do not wait for it.
    /// With a voice, what it says can also be heard.
    ///
    /// However the policy is set, NeoPi is started without any tool of its own. Whatever the assistant can do is a tool
    /// of the canvas, and `authority` decides about each call.
    ///
    /// Every start reads the person's standing instructions anew, so an assistant that starts again has them as they
    /// are then, together with the model that was chosen while it ran.
    pub fn start(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        authority: Arc<Authority>,
        settings: Arc<Settings>,
        launch: Launch,
        early: Arc<Early>,
    ) -> Self {
        let chosen = Chosen::default();
        let (again, standing) = (chosen.clone(), settings.clone());
        let connect = move || NeoPi::launch(&begun(&launch, &again, &standing));
        Self { chosen, ..Self::eager(hub, voice, authority, settings, tools::all(), connect, QUIET, early) }
    }

    /// What the assistant starts with if it has to start again within this run: what was chosen while it ran, and not
    /// what the run began with.
    /// Without a model, only the thinking is another, and the model is the one the run began with.
    pub fn begin_with(&self, model: Option<String>, thinking: Option<String>) {
        *self.chosen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((model, thinking));
    }

    /// What was chosen in this run for when the assistant starts again, if anything was.
    pub fn begins_with(&self) -> Option<(Option<String>, Option<String>)> {
        self.chosen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// With the policy and the tools it has out of the box.
    #[cfg(test)]
    fn with(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        connect: impl Fn() -> anyhow::Result<NeoPi> + Send + Sync + 'static,
        quiet: Duration,
    ) -> Self {
        let authority = Authority::open(None, hub.clone());
        let settings = Arc::new(Settings::open(hub.clone(), None, &crate::settings::Values::new()));
        Self::over(hub, voice, authority, settings, tools::all(), connect, quiet)
    }

    /// With preparing early switched off.
    #[cfg(test)]
    fn over(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        authority: Arc<Authority>,
        settings: Arc<Settings>,
        tools: Vec<ToolSpec>,
        connect: impl Fn() -> anyhow::Result<NeoPi> + Send + Sync + 'static,
        quiet: Duration,
    ) -> Self {
        Self::eager(hub, voice, authority, settings, tools, connect, quiet, Arc::default())
    }

    #[allow(clippy::too_many_arguments, reason = "the parts an assistant is made of, each given once")]
    fn eager(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        authority: Arc<Authority>,
        settings: Arc<Settings>,
        tools: Vec<ToolSpec>,
        connect: impl Fn() -> anyhow::Result<NeoPi> + Send + Sync + 'static,
        quiet: Duration,
        early: Arc<Early>,
    ) -> Self {
        let (asks, heard) = mpsc::unbounded_channel();
        // chats (tools): its tools are in the registry only where a feed was started, after the ones that are always
        // there. Without a feed the registry is what it is without this line.
        let tools: Vec<ToolSpec> = tools.into_iter().chain(chat_tools::specs(&hub.feeds())).collect();
        // groups (tools): with that experiment on, `canvas_list` knows groups and three tools follow. Else nothing.
        let tools = canvases::with(tools, &hub);
        authority.serves(tools.iter().filter_map(|tool| (tool.needs)(&Value::Null).0.kind()));
        // Weak, so that the conversation ends when the assistant is dropped although it holds this itself.
        let host =
            Host { hub: hub.clone(), authority: authority.clone(), settings: settings.clone(), asks: asks.downgrade() };
        let mut conversation = Conversation::new(host, voice.clone(), tools, connect, quiet);
        conversation.early = early;
        tokio::spawn(conversation.run(heard));
        Self { hub, voice, authority, settings, asks, chosen: Arc::default() }
    }

    pub fn say(&self, utterance: Utterance) {
        self.say_from(utterance, None);
    }

    /// `ear` is told when the voice has fallen silent for these words.
    pub fn say_from(&self, utterance: Utterance, ear: Option<Arc<Ear>>) {
        self.say_at(utterance, ear, self.hub.turn());
    }

    /// `said_to` is the opening of the document the words were accepted for, from `Hub::said_to`: read together with
    /// the check that they are for the open one, and not here, where another canvas may have been opened since.
    pub fn say_at(&self, mut utterance: Utterance, ear: Option<Arc<Ear>>, said_to: u64) {
        if utterance.text.trim().is_empty() {
            return;
        }
        // A microphone that hears the canvas speak must not say yes for the person.
        let speaking = self.voice.as_ref().is_some_and(|voice| voice.busy());
        if self.authority.hears(&utterance.text, speaking, utterance.question) != Heard::Other {
            // The assistant does not get these words, so what is pointed at stays for the ones it does get.
            self.hub.tell(json!({"type": "heard", "text": utterance.text.trim()}));
            if let (Some(voice), Some(ear)) = (&self.voice, ear) {
                voice.answer(&ear, true);
            }
            return;
        }
        // At once, because the conversation may still be waiting for the assistant to start.
        let taken = instant::find(&utterance.text) != Some(Action::Stop);
        if !taken {
            // And at once: a yes that is on its way must not get there before the stop does.
            self.authority.stop();
        }
        self.hub.tell(json!({"type": "heard", "text": utterance.text.trim(), "taken": taken}));
        let view = utterance.view.take().unwrap_or_else(|| self.hub.view());
        // The receiver only goes away with the process.
        // chats (tools): the chat pages as they are now, when the words arrive, and not when the assistant is awake.
        let seen = chat_tools::note(&self.hub, &view, &utterance.pointed, Some(utterance.text.trim()));
        let _ = self.asks.send(Ask::Say(utterance, view, ear, said_to, seen));
    }

    pub fn stop(&self, ear: Option<Arc<Ear>>) {
        // At once: a yes that is on its way must not get there before the stop does.
        self.authority.stop();
        let _ = self.asks.send(Ask::Stop(ear));
    }

    /// Asks for a live conversation. The caller opens its microphone when it hears that it may.
    pub fn ring(&self, caller: Caller) {
        let _ = self.asks.send(Ask::Ring(caller));
    }

    /// Begins a live conversation after `ring`. The caller hears how that goes.
    pub fn call(&self, offer: String, pointed: Vec<Pointed>, caller: Caller) {
        let _ = self.asks.send(Ask::Call(offer, pointed, caller));
    }

    /// Ends this call of a viewport, or whatever call it has. Its microphone is closed by now.
    pub fn hang_up(&self, page: Page, call: Option<u64>) {
        let _ = self.asks.send(Ask::HangUp(page, call));
    }

    pub fn point(&self, pointed: Vec<Pointed>, page: Page) {
        let _ = self.asks.send(Ask::Point(pointed, page));
    }

    /// Sends the assistant a command of its protocol while it runs, such as `{"type": "set_model", ...}`, and resolves
    /// to the data of its response. It never waits for an answer the assistant is busy with, and gives up half a minute
    /// after the command was sent, with `Late`. Dropping the future only stops listening: the assistant still does it,
    /// and the session is still kept up to date. Not for prompts, stopping or calls, which the conversation keeps track of.
    ///
    /// When a command that can change the session has worked, the session is read back before this resolves, which may
    /// take as long again. `Hub::session` then tells what the assistant settled on. If reading back failed, it has no
    /// model or no levels instead of the old ones, until the assistant tells them after all.
    pub fn command(&self, payload: Value) -> impl Future<Output = Result<Value, Refusal>> + Send + 'static {
        command(Some(self.asks.clone()), payload)
    }

    /// Passes on what a viewport reports about words that it has not sent yet. `Early::hear` decides what comes here.
    pub fn early(&self, report: early::Report, page: Page, ear: Arc<Ear>) {
        let _ = self.asks.send(Ask::Early(report, page, ear));
    }
}

/// See `Assistant::command`. A tool reaches the same through its `Host`.
/// Without a way in, the assistant is away.
fn command(
    asks: Option<mpsc::UnboundedSender<Ask>>,
    payload: Value,
) -> impl Future<Output = Result<Value, Refusal>> + Send + 'static {
    let (answer, outcome) = oneshot::channel();
    if let Some(asks) = asks {
        let _ = asks.send(Ask::Command(payload, answer));
    }
    async move { outcome.await.unwrap_or(Err(Refusal::Away)) }
}

/// Carries out words that need no assistant, so they work without one and while it is busy or still starting. Returns
/// whether these were such words. Stopping is not among them, because only the conversation knows what to stop.
///
/// `pages` are the viewports that these words are for, if they are about talking live. `window` is the one they came
/// from: what a word opens or closes on the screen, it does only there.
pub fn at_once(hub: &Hub, text: &str, pages: &[Page], window: Option<&Page>) -> bool {
    let instant = |action: &Action| *action != Action::Stop && acts(hub, action);
    let Some(action) = instant::find(text).filter(instant) else { return false };
    hub.tell(json!({"type": "heard", "text": text.trim()}));
    let moved = match action {
        Action::Undo => hub.step(true),
        Action::Redo => hub.step(false),
        // Here and now, or the words that follow would still carry the strokes, and without a page they would stay.
        Action::Viewport("wipe-laser") => {
            crate::laser::wipe(hub);
            true
        }
        Action::Viewport(what) => {
            // During a live conversation "mute" is meant for that one, whichever window has it, and none changes how it
            // reads aloud. Otherwise this comes before what follows, or a page that has just ended its call would take it
            // for that setting.
            let all = if what == "silent" && hub.talking() { "hang-up" } else { what };
            // Without a window of their own the words reach every window, each with its own copy, and those of one
            // browser keep some choices in one place: `at` tells them that it is the same word, so that a copy that
            // comes late does not count a second time.
            // Two words can come within one millisecond, and each has to get a time of its own.
            static LAST: AtomicU64 = AtomicU64::new(0);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
            let earlier =
                LAST.try_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(now.max(last + 1))).unwrap_or(now);
            let at = now.max(earlier + 1);
            // Ending the live conversation is for whichever window has it. Everything else is for the window alone.
            crate::windows::tell(hub, json!({"type": "do", "what": all, "at": at}), window.filter(|_| all == what));
            if what == "silent" {
                // It also closes a microphone, and that has to come after a call that is still on its way.
                pages.iter().for_each(|page| page.tell(&json!({"type": "do", "what": "hang-up"})));
            }
            true
        }
        // Both go the same way, or a viewport could hear them in the wrong order and open its microphone at the end.
        Action::Call | Action::HangUp => {
            let what = json!({"type": "do", "what": if action == Action::Call { "call" } else { "hang-up" }});
            pages.iter().for_each(|page| page.tell(&what));
            if pages.is_empty() && action == Action::Call {
                hub.tell(json!({"type": "problem", "text": "There is no window that could listen."}));
            }
            true
        }
        // What comes of it is told when the assistant has answered.
        Action::Model(wish) => {
            hub.models.ask(wish, None);
            true
        }
        Action::Library(ask) => {
            crate::windows::library(hub, ask, text, window);
            true
        }
        Action::Go(to) => {
            match crate::navigation::go(hub, to) {
                // Home would hide where this led.
                Ok(()) => hub.tell(json!({"type": "do", "what": "no-home"})),
                Err(problem) => hub.tell(json!({"type": "problem", "text": problem})),
            }
            true
        }
        // groups (store): it tells what came of it itself.
        Action::Groups(ask) => {
            crate::groups::at_once(hub, ask, text, window);
            true
        }
        Action::Stop => unreachable!("filtered above"),
    };
    if !moved {
        hub.tell(json!({"type": "problem", "text": "There is nothing further that way."}));
    }
    true
}

/// Whether these words open a microphone. That takes a viewport which does it.
pub fn is_call(text: &str) -> bool {
    instant::find(text) == Some(Action::Call)
}

/// groups (store): whether words that `instant::find` knows act at once on this canvas. The sentences about groups of
/// canvases do so only where that experiment is on, and are words for the assistant everywhere else, as they were.
fn acts(hub: &Hub, action: &Action) -> bool {
    !matches!(action, Action::Groups(_)) || crate::groups::on(hub)
}

/// Gives words back to the viewport that nobody could take, so that they need not be said again.
pub fn give_back(hub: &Hub, Utterance { text, pointed, view, .. }: &Utterance) {
    hub.tell(json!({"type": "unsaid", "text": text.trim(), "pointed": pointed, "view": view}));
}

/// What the assistant is doing, shown by the line at the bottom of the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mood {
    /// Not running.
    Away,
    Idle,
    Thinking,
    Painting,
    Speaking,
}

impl Mood {
    fn name(self) -> &'static str {
        match self {
            Mood::Away => "away",
            Mood::Idle => "idle",
            Mood::Thinking => "thinking",
            Mood::Painting => "painting",
            Mood::Speaking => "speaking",
        }
    }
}

/// A piece of text that the assistant is still writing.
#[derive(Default)]
struct Line {
    block: String,
    text: String,
    sentences: Sentences,
    /// The person has spoken since it began, so it is only shown and no longer said.
    interrupted: bool,
    shown: bool,
}

/// A paint call, by its place in the answer and by the assistant's name for it.
struct Writing {
    block: String,
    /// Empty if the assistant did not give it yet.
    call: String,
    /// When it was begun, from `Hub::begin`. `None` if painting was not simply allowed then: it never shows as a
    /// draft, and is carried out as of when the words were asked.
    begun: Option<u64>,
    /// The document that the words it answers were said to, from `Hub::turn`.
    turn: u64,
    /// Its beginning said that it is a paint call. Then no other tool's call is the end of it.
    paint: bool,
    draft: Draft,
}

/// A call that waits for the person's answer.
struct Asked {
    id: String,
    tool: String,
    arguments: Value,
    /// When it was begun, from `Hub::begin`, and the opening of the document that the words it answers were said to,
    /// from `Hub::turn`. A yes that comes after another document was opened paints on neither.
    begun: (u64, u64),
    /// It was written without what the person's live words were about.
    blind: bool,
    /// How often the person had said stop when it came, from `Authority::stops`.
    stops: u64,
    allowed: oneshot::Receiver<Verdict>,
}

/// Words that asked for a line to be remembered for good, which wait for the person's yes.
struct Keeping {
    line: String,
    /// The words, the surfaces in view and the opening of the document they were said to, as `Ask::Say` has them.
    words: (Utterance, Vec<String>, u64),
    allowed: oneshot::Receiver<Verdict>,
    /// How often the person had said stop when the question was put.
    stops: u64,
}

/// A call that a tool is still carrying out.
struct Running {
    id: String,
    /// Which of all the calls that were ever carried out. The assistant's own number may come again.
    run: u64,
    cancelled: Arc<AtomicBool>,
}

struct Conversation<C> {
    hub: Arc<Hub>,
    /// What tools can reach, and who decides whether they may.
    host: Host,
    tools: Vec<ToolSpec>,
    /// The names of the tools the assistant has been given.
    offered: Vec<&'static str>,
    policy: watch::Receiver<u64>,
    pending: Vec<Asked>,
    running: Vec<Running>,
    /// How many calls tools have carried out.
    runs: u64,
    finished: (mpsc::UnboundedSender<Finished>, mpsc::UnboundedReceiver<Finished>),
    voice: Option<Arc<Voice>>,
    connect: C,
    neopi: Option<NeoPi>,
    mood: Mood,
    /// When the person said what the assistant is busy with, from `Hub::begin`. A call of which the beginning was not seen
    /// counts as begun then, so that it cannot turn the view away from what they turned to since.
    asked: u64,
    /// The opening of the document, from `Hub::turn`, that the words were said to which the assistant answers now. What
    /// it paints is for that one, also if another was opened since.
    bound: u64,
    /// The opening that the assistant's own `canvas_open` led to, after the opening that the words were said to which
    /// it answered then. From there it may open another one for the same words, but not from an opening that the
    /// person made since they spoke, and not for words that were said to another opening.
    /// The rest of that answer is bound to it, too: `bound` moves there with the opening.
    led: Option<(u64, u64)>,
    /// Prompts that have not been answered yet. The assistant is busy while there are any.
    open: usize,
    /// How many prompts there were.
    prompts: u64,
    /// The words of those that have not reached the assistant yet, in the order they were said, each with the opening
    /// of the document it was said to.
    unheard: Vec<(u64, Utterance, u64)>,
    /// It still answers what was said before the person spoke again, which is only shown.
    unaware: bool,
    /// How many of these the person stopped. What still arrives from them no longer counts.
    stopped: usize,
    /// A prompt failed, so its words, and the news with them, may never have reached the assistant.
    missed: bool,
    /// Paint calls that are not carried out yet, in the order they were written.
    drafts: Vec<Writing>,
    line: Option<Line>,
    phone: Phone,
    /// The viewport that may have its microphone open, and for which of its calls.
    engaged: Option<Caller>,
    /// Live conversations so far.
    calls: u64,
    /// It is busy with words from a live conversation, among others.
    spoken: bool,
    /// Such words came without what they are about: the surfaces in view and what was pointed at. It is told when it looks
    /// at the canvas or changes it.
    untold: Option<(Vec<String>, Vec<Pointed>)>,
    /// Who waits for which command.
    waiting: HashMap<u64, Waiter>,
    /// When the assistant last started.
    woke: Instant,
    /// How long nothing must have been said before the models are asked for.
    quiet: Duration,
    /// When to ask for the models, while that is still to do.
    models: Option<tokio::time::Instant>,
    /// The switch for preparing early, and its tally.
    early: Arc<Early>,
    /// What an early turn has produced and that is held back until the final words.
    gate: Gate,
    /// What the assistant has been told of the person's standing instructions and of the conversation before.
    told: Told,
    /// The line the person is being asked about, of which there is one at a time.
    keeping: Option<Keeping>,
    /// chats (tools): the chat pages the person saw when they last spoke.
    seen: chat_tools::Seen,
    /// Every bare number said in this live call that the live voice has not handed on yet, in the order they were
    /// said, and whether the window of the call was handed it.
    handed: Vec<(usize, bool)>,
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    fn new(host: Host, voice: Option<Arc<Voice>>, tools: Vec<ToolSpec>, connect: C, quiet: Duration) -> Self {
        Self {
            hub: host.hub.clone(),
            policy: host.authority.changes(),
            host,
            tools,
            offered: vec![],
            pending: vec![],
            running: vec![],
            runs: 0,
            finished: mpsc::unbounded_channel(),
            voice,
            connect,
            neopi: None,
            mood: Mood::Away,
            asked: 0,
            bound: 0,
            led: None,
            open: 0,
            prompts: 0,
            unheard: vec![],
            unaware: false,
            stopped: 0,
            missed: false,
            drafts: vec![],
            line: None,
            phone: Phone::Free,
            engaged: None,
            calls: 0,
            spoken: false,
            untold: None,
            waiting: HashMap::new(),
            woke: Instant::now(),
            quiet,
            models: None,
            early: Arc::default(),
            gate: Gate::default(),
            told: Told::default(),
            keeping: None,
            seen: chat_tools::Seen::default(),
            handed: vec![],
        }
    }

    async fn run(mut self, mut asks: mpsc::UnboundedReceiver<Ask>) {
        self.wake().await;
        loop {
            tokio::select! {
                // Preparing early: a live conversation that begins, or a viewport that goes, ends an early turn.
                ask = asks.recv() => match ask.inspect(|ask| self.notice(ask)) {
                    Some(Ask::Say(utterance, view, ear, turn, seen)) => {
                        // chats (tools): a call of the answer that is still open may be about the earlier words.
                        let seen = if self.open > 0 { seen.since(&self.seen) } else { seen };
                        self.say(utterance, view, ear, turn).await;
                        self.seen = seen;
                    }
                    Some(Ask::Stop(ear)) => self.stop(ear),
                    Some(Ask::Ring(caller)) => self.ring(caller),
                    Some(Ask::Call(offer, pointed, caller)) => self.call_up(offer, pointed, caller).await,
                    Some(Ask::HangUp(page, call)) => self.hang_up(&page, call),
                    Some(Ask::Point(pointed, page)) => self.phone.point(pointed, &page),
                    Some(Ask::Command(payload, answer)) => self.command(payload, Waiter::Outside(answer)),
                    // Preparing early: words were armed, or their fuse was stopped.
                    Some(Ask::Early(report, page, ear)) => self.early_report(report, page, ear).await,
                    None => return,
                },
                // Preparing early: words have stood long enough to begin on them, or an early turn waited too long
                // for its final words.
                () = self.gate.due() => self.early_due(),
                event = next_event(&mut self.neopi) => match event {
                    Some(Event::Live(event)) => self.live(event).await,
                    Some(event) => self.hear(event),
                    None => self.lost("The assistant stopped. It starts again when you speak."),
                },
                (i, verdict) = next_answer(&mut self.pending) => self.decided(i, verdict),
                verdict = next_kept(&mut self.keeping) => self.kept(verdict).await,
                Some((run, result)) = self.finished.1.recv() => self.finish(run, result),
                Ok(()) = self.policy.changed() => self.offer(),
                // Words that already wait here go first: they push that moment back.
                () = neopi::until(self.models), if self.open == 0 && !self.spoken && asks.is_empty() => {
                    // The guard was read before the wait, so words may have arrived since. They are handled next.
                    if asks.is_empty() {
                        self.models = None;
                        self.command(Session::models_question(), Waiter::Start);
                    }
                }
            }
        }
    }

    /// Starts the assistant if it is not running. Returns whether it is running now.
    async fn wake(&mut self) -> bool {
        if self.neopi.is_some() {
            return true;
        }
        let offered = offered(&self.tools, &self.host.authority);
        // What `connect` puts into the system prompt.
        self.told.woke(session_context::standing(&self.host.settings));
        let started = async {
            let mut neopi = (self.connect)()?;
            neopi.greet(&offered).await?;
            anyhow::Ok(neopi)
        };
        match tokio::time::timeout(Duration::from_secs(60), started).await {
            Ok(Ok(neopi)) => {
                self.offered = offered.iter().map(|tool| tool.name).collect();
                let capabilities = neopi.capabilities().to_vec();
                self.hub.learn(|session| *session = Session { capabilities, ..Session::default() });
                self.hub.models.away(false);
                self.neopi = Some(neopi);
                self.woke = Instant::now();
                self.hub.forget_known();
                self.feel(Mood::Idle);
                // Before any words, because these are answered at once. The models are not, so they wait for a quiet moment.
                self.models = Some(tokio::time::Instant::now() + self.quiet);
                Session::questions().into_iter().for_each(|question| self.command(question, Waiter::Start));
                self.neopi.is_some()
            }
            Ok(Err(error)) => {
                self.lost(&format!("The assistant could not start: {error:#}"));
                false
            }
            Err(_) => {
                self.lost("The assistant did not get ready within a minute.");
                false
            }
        }
    }

    /// Sends a command. Its outcome comes back through `replied`.
    fn command(&mut self, payload: Value, waiter: Waiter) {
        let refuse = |waiter, why| {
            if let Waiter::Outside(answer) | Waiter::Again(Some((answer, _))) = waiter {
                let _ = answer.send(Err(why));
            }
        };
        let Some(neopi) = &mut self.neopi else { return refuse(waiter, Refusal::Away) };
        if !payload["type"].is_string() {
            return refuse(waiter, Refusal::Refused("A command needs a `type`.".into()));
        }
        match neopi.command(payload) {
            Ok(id) => drop(self.waiting.insert(id, waiter)),
            // That drops everyone who waits, and `waiter` with them.
            Err(error) => self.check(Err(error)),
        }
    }

    fn replied(&mut self, id: u64, command: &str, result: Result<Value, Refusal>) {
        // Only a question that follows a change leaves the answer unknown when it fails. Whoever just asks keeps what
        // was known.
        let doubtful = result.is_err() && matches!(self.waiting.get(&id), Some(Waiter::Again(_)));
        self.hub.learn(|session| {
            session.learn(command, &result);
            if doubtful {
                session.doubt(command);
            }
        });
        let Some(waiter) = self.waiting.remove(&id) else {
            // It answered after all what was given up as late. What that set is read back like anything else.
            if result.is_ok() && Session::changes(command) {
                self.read_back(None);
            }
            return;
        };
        match waiter {
            Waiter::Start => {
                if let Err(why) = &result {
                    eprintln!("The assistant did not answer `{command}`: {why}");
                }
                if self.models.is_none() && !self.waiting.values().any(|waiter| matches!(waiter, Waiter::Start)) {
                    let took = self.woke.elapsed().as_millis();
                    eprintln!("{} It told that {took} ms after it was ready.", self.hub.session().summary());
                }
            }
            Waiter::Again(set) => {
                if let Some((answer, data)) = set {
                    let _ = answer.send(Ok(data));
                }
            }
            Waiter::Outside(answer) => match result {
                // Also if nobody listens any more: the assistant did it all the same.
                Ok(data) if Session::changes(command) => self.read_back(Some((answer, data))),
                result => drop(answer.send(result)),
            },
        }
    }

    /// Words came, live ones too. They come first, and the question for the models only once it is quiet again.
    fn put_off(&mut self) {
        self.models = self.models.map(|_| tokio::time::Instant::now() + self.quiet);
    }

    /// Asks again what a change may have changed. `set` is the outcome of that change and who waits for it.
    fn read_back(&mut self, set: Option<(Answer, Value)>) {
        let mut questions = Session::questions_after_a_change();
        let last = questions.pop().expect("there are questions");
        questions.into_iter().for_each(|question| self.command(question, Waiter::Again(None)));
        self.command(last, Waiter::Again(set));
    }

    fn lost(&mut self, problem: &str) {
        self.neopi = None;
        // Preparing early: an early turn goes with the assistant, and nothing is said about it.
        self.lose_early();
        // Whoever waits for a command hears that it is gone.
        self.waiting.clear();
        self.models = None;
        self.hub.learn(|session| *session = Session::default());
        self.hub.models.away(true);
        (self.open, self.stopped, self.missed) = (0, 0, false);
        self.unaware = false;
        (self.spoken, self.untold) = (false, None);
        self.give_up();
        self.cut_off();
        self.settle();
        self.feel(Mood::Away);
        self.hub.tell(json!({"type": "problem", "text": problem}));
        for (_, words, _) in std::mem::take(&mut self.unheard) {
            give_back(&self.hub, &words);
        }
    }

    async fn say(&mut self, utterance: Utterance, view: Vec<String>, ear: Option<Arc<Ear>>, turn: u64) {
        let text = utterance.text.trim();
        if instant::find(text) == Some(Action::Stop) {
            return self.stop(ear);
        }
        // Preparing early: the final words meet what was prepared for them. If that answers them, nothing goes out.
        let Some(utterance) = self.meet(utterance, &view, ear.as_ref(), turn) else { return };
        let text = utterance.text.trim();
        // Only whole words that were sent get here, never a transcript that is still growing.
        if let Some(line) = session_context::remembered(text) {
            self.answer(ear);
            if self.keeping.is_some() {
                // One question at a time. These words are not passed on as if they had been kept, nor lost.
                let text = "One line at a time: answer the question first, then say this again.";
                self.hub.tell(json!({"type": "problem", "text": text}));
                return give_back(&self.hub, &Utterance { view: Some(view), ..utterance });
            }
            // An answer that is being read out would make a spoken yes count for nothing.
            self.hush();
            // Nothing is kept before the person has said yes to exactly this line.
            let stops = self.host.authority.stops();
            let allowed = self.host.authority.ask_since(stops, Operation::Instruct, &line);
            self.keeping = Some(Keeping { line, words: (utterance, view, turn), allowed, stops });
            return;
        }
        if let Some(text) = session_context::too_long(text) {
            self.hub.tell(json!({"type": "problem", "text": text}));
        }
        if session_context::is_forget(text)
            && let Some(forgotten) = self.told.forget(&self.host.settings)
        {
            let text = forgotten
                .map_or_else(|problem| format!("Not forgotten. {problem}"), |line| format!("Forgotten: {line}"));
            self.hub.tell(json!({"type": "problem", "text": text}));
        }
        self.prompt(utterance, view, ear, turn, String::new()).await;
    }

    /// The person has answered whether a line is kept for good. Their words go on to the assistant either way, unless
    /// they said stop: with a yes it hears that the line was kept, and with a no they are words like any other.
    async fn kept(&mut self, verdict: Verdict) {
        let Some(Keeping { line, words: (utterance, view, turn), stops, .. }) = self.keeping.take() else { return };
        // A stop that came after the answer, but before this got to it, still comes first.
        if self.host.authority.stops() != stops {
            return;
        }
        let before = match verdict {
            Verdict::Stopped => return,
            Verdict::No | Verdict::Policy => String::new(),
            Verdict::Yes => match self.told.keep(&self.host.settings, &line) {
                Ok(block) => {
                    self.hub.tell(json!({"type": "problem", "text": format!("Remembered: {line}")}));
                    block
                }
                Err(problem) => {
                    self.hub.tell(json!({"type": "problem", "text": format!("Not remembered. {problem}")}));
                    format!(
                        "[instructions]\nThe canvas could not add that to the person's standing instructions. {problem}\n[/instructions]\n"
                    )
                }
            },
        };
        self.prompt(utterance, view, None, turn, before).await;
    }

    /// Sends words to the assistant. `before` is what the canvas has to tell about them first.
    async fn prompt(
        &mut self,
        utterance: Utterance,
        view: Vec<String>,
        ear: Option<Arc<Ear>>,
        turn: u64,
        before: String,
    ) {
        self.hush();
        self.phone.outdone();
        self.answer(ear);
        if let Some(line) = &mut self.line {
            line.interrupted = true;
        }
        // Until the words have reached it, the assistant goes on with an answer that they interrupt.
        self.unaware |= self.open > 0;
        let awake = self.wake().await;
        let utterance = Utterance { view: Some(view), ..utterance };
        // Words that waited while another canvas was opened were about the one that was put away.
        if !awake || turn != self.hub.turn() {
            // What `before` told goes with them.
            self.told.unheard();
            return give_back(&self.hub, &utterance);
        }
        let view = utterance.view.as_deref().unwrap_or_default();
        let news = self.told.news(&self.host.settings, self.prompts + 1);
        let context = self.context(view, &utterance.pointed);
        // Preparing early: after a dropped turn, the assistant is told that nobody saw what it did for it.
        let unseen = self.unseen(self.prompts + 1);
        let message = format!("{before}{news}{context}{unseen}The person says: {}", utterance.text.trim());
        if self.open == 0 {
            self.asked = self.hub.begin();
        }
        if self.open == 0 || self.stopped > 0 {
            // It answers nothing older that still counts, so what it paints from here on answers these words.
            // Otherwise that begins when it has read them.
            self.bound = turn;
        }
        self.open += 1;
        self.prompts += 1;
        self.put_off();
        self.unheard.push((self.prompts, utterance, turn));
        self.feel(Mood::Thinking);
        // Preparing early counts how long answers take, from here.
        self.early.tally.said();
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.prompt(self.prompts, message);
            self.check(sent);
        }
    }

    /// What happened on the canvas since the assistant last knew, and what the person has in view and points at.
    fn context(&self, view: &[String], pointed: &[Pointed]) -> String {
        self.describe(view, pointed, true)
    }

    /// Preparing early leaves out the `strokes` of the laser pointer: telling them is something a person sees.
    fn describe(&self, view: &[String], pointed: &[Pointed], strokes: bool) -> String {
        let mut news = self.hub.news(view);
        let stage = self.hub.picture();
        news.extend(self.hub.sight.news(&stage, view));
        if strokes {
            news.extend(crate::laser::tell(&self.hub, &stage, view));
        }
        for Pointed { surface, id, part } in pointed {
            // chats (module): a row of a chat is a message, and no part of the thing it is painted for.
            if let Some(row) = modules::chat::pointing(&stage, &self.hub.feeds(), surface, id, part.as_deref()) {
                news.push(row);
                continue;
            }
            let thing = stage.surface(surface).and_then(|s| s.thing(id));
            let known = |thing: &&Thing| match part {
                Some(part) => thing.props.get("values").is_some_and(|values| values.get(part).is_some()),
                None => true,
            };
            news.push(match thing.filter(known) {
                Some(thing) => {
                    let part = part.as_ref().map(|part| format!("\"{part}\" in ")).unwrap_or_default();
                    format!("The person points at {part}#{} `{id}` on `{surface}`.", thing.n)
                }
                None => "The person points at something that is gone.".into(),
            });
        }
        if news.is_empty() { String::new() } else { format!("[canvas]\n{}\n[/canvas]\n", news.join("\n")) }
    }

    fn stop(&mut self, ear: Option<Arc<Ear>>) {
        // First, because the assistant may take its time. From here on nothing it still says counts.
        self.stopped = self.open;
        // The numbers said before are not handed on any more, however the stop came.
        self.handed.clear();
        self.hush();
        self.phone.quiet();
        self.answer(ear);
        // Preparing early: an early turn is stopped as well. Nothing of it was to be seen or heard.
        self.drop_early(Why::Stopped);
        // Words that waited to be remembered are gone, and `give_up` takes their question away.
        self.keeping = None;
        // Whatever still waited for the person or for a tool is not done, and the assistant hears that now.
        let waiting = self.pending.drain(..).map(|asked| asked.id).collect::<Vec<_>>();
        let waiting = waiting.into_iter().chain(self.running.iter().map(|running| running.id.clone()));
        for id in waiting.collect::<Vec<_>>() {
            self.reply(id, Err(STOPPED.into()));
        }
        self.give_up();
        if self.open > 0 && self.neopi.is_some() {
            // What these words began with never reached it either, and the next ones say it again.
            for (prompt, ..) in std::mem::take(&mut self.unheard) {
                self.untold(Some(prompt));
            }
        }
        if self.open > 0
            && let Some(neopi) = &mut self.neopi
        {
            // Words that were waiting are gone, and with them what they told about the canvas.
            self.hub.forget_known();
            self.told.unheard();
            let sent = neopi.stop();
            self.check(sent);
        }
        self.settle();
    }

    fn answer(&self, ear: Option<Arc<Ear>>) {
        if let (Some(voice), Some(ear)) = (&self.voice, ear) {
            voice.answer(&ear, false);
        }
    }

    fn hush(&self) {
        if let Some(voice) = &self.voice {
            voice.hush();
        }
    }

    /// Shows a text as far as it is written, and says the sentences that are complete.
    fn speak(&mut self, block: String, text: String, done: bool) {
        if self.line.as_ref().is_some_and(|line| line.block != block) {
            // A block that never ended was a failed attempt, and the new one takes its place.
            self.line = None;
            self.hush();
        }
        let (interrupted, told) = (self.unaware, self.told_live());
        let line = self.line.get_or_insert_with(|| Line { block, interrupted, ..Line::default() });
        line.text = text;
        if told {
            // If the person hangs up before its end, it is shown and said from its beginning.
            if done {
                self.line = None;
            }
            return;
        }
        line.shown = true;
        // Nothing is read out over the question whether a line is kept: a spoken yes would count for nothing.
        let quiet = line.interrupted || self.phone.busy() || self.keeping.is_some();
        let voice = self.voice.as_ref().filter(|_| !quiet);
        let heard = voice.is_some_and(|voice| voice.busy());
        self.hub.say(&line.block, &line.text, done, voice.is_some(), heard);
        // The tally of preparing early: the first sentence of the answer is there.
        if done || line.text.contains(['.', '!', '?']) {
            self.early.tally.spoke();
        }
        self.phone.outdone();
        if let Some(voice) = voice {
            line.sentences.next(&line.block, &line.text, done).into_iter().for_each(|sentence| voice.say(sentence));
        }
        if done {
            self.line = None;
        }
    }

    /// Drops whatever was only half painted or half said.
    fn settle(&mut self) {
        self.drafts.clear();
        if let Some(line) = self.line.take().filter(|line| line.shown) {
            let aloud = self.voice.is_some() && !line.interrupted;
            self.hub.say(&line.block, &line.text, true, aloud, aloud);
        }
        self.hub.draft(vec![]);
    }

    fn check(&mut self, sent: anyhow::Result<()>) {
        if let Err(error) = sent {
            self.lost(&format!("The assistant cannot be reached: {error:#}"));
        }
    }

    fn feel(&mut self, mood: Mood) {
        if self.mood != mood {
            self.mood = mood;
            self.hub.set_mood(mood.name());
        }
    }

    fn hear(&mut self, event: Event) {
        // Preparing early: what the assistant does for an early turn is held back until the final words.
        let Some(event) = self.withhold(event) else { return };
        match event {
            // Whatever the person stopped, this is not part of it.
            Event::Reply { id, command, result } => self.replied(id, &command, result),
            Event::Call { id, .. } if self.stopped > 0 => {
                self.reply(id, Err(STOPPED.into()));
            }
            // Also for a call that was stopped: whatever it comes to is thrown away.
            Event::Cancel { id } => {
                self.pending.retain(|asked| asked.id != id);
                self.host.authority.withdraw();
                if let Some(i) = self.running.iter().position(|running| running.id == id) {
                    self.running.remove(i).cancelled.store(true, Ordering::Relaxed);
                }
            }
            Event::Answered { prompt, problem, dropped } => self.answered(prompt, problem, dropped),
            // The results of what was stopped can still come, also after the next answer has begun.
            Event::Stopped => self.stopped = 0,
            Event::Spoken { text, begins } => self.spoken(&text, begins),
            Event::Live(_) => {}                   // `run` deals with it.
            Event::Heard if self.stopped > 0 => {} // Words from before the stop are not the ones that are waited for.
            Event::Heard => {
                // From here on it answers the words it has read, which were said to that document and to no later one.
                let read = self.unheard.drain(..1.min(self.unheard.len())).next();
                if let Some((prompt, words, turn)) = read {
                    self.bound = turn;
                    self.told(prompt);
                    self.told.reached(prompt, &words.text);
                }
                self.unaware &= !self.unheard.is_empty();
            }
            _ if self.stopped > 0 => {}
            Event::Say { block, delta } => {
                self.feel(Mood::Speaking);
                let so_far = self.line.as_ref().filter(|line| line.block == block).map_or("", |line| &line.text);
                self.speak(block, format!("{so_far}{delta}"), false);
            }
            Event::Said { block, text } => {
                // What is said in a live call is not part of what a new start is told.
                if !self.told_live() {
                    self.told.said(&text);
                }
                self.speak(block, text, true);
                self.feel(Mood::Thinking);
            }
            Event::CallBegins { block, call, tool } => {
                // Not every model tells the tool before the arguments. Nothing shows before the person has allowed
                // it, not even as a draft: `written` sees to that. But when it was begun, and for which opening, is
                // kept all the same, so that a yes cannot paint it on a canvas that was opened since.
                if tool == PAINT || tool.is_empty() {
                    let may = self.host.authority.authorize(Operation::Paint, "") == Decision::Allow;
                    if may {
                        self.feel(Mood::Painting);
                    }
                    // What is left of an earlier message was never called.
                    let message = |block: &str| block.rsplit_once(':').map(|(message, _)| message.to_owned());
                    let before = self.drafts.len();
                    self.drafts.retain(|writing| message(&writing.block) == message(&block) && writing.block != block);
                    if self.drafts.len() < before {
                        self.hub.draft(self.written());
                    }
                    let (begun, turn, paint) = (may.then(|| self.hub.begin()), self.bound, tool == PAINT);
                    self.drafts.push(Writing { block, call, begun, turn, paint, draft: Draft::default() });
                }
            }
            Event::CallGrows { block, delta } => {
                let writing = self.drafts.iter_mut().find(|writing| writing.block == block);
                // `written` shows nothing of it once painting is no longer simply allowed.
                if writing.is_some_and(|writing| writing.draft.push(&delta)) {
                    self.hub.draft(self.written());
                }
            }
            Event::Call { id, call, tool, arguments } => {
                let i = self.beginning(&call, &tool, &arguments);
                let writing = i.map(|i| self.drafts.remove(i));
                let begun = writing
                    .map_or((self.asked, self.bound), |writing| (writing.begun.unwrap_or(self.asked), writing.turn));
                self.feel(Mood::Thinking);
                let blind = self.untold.is_some();
                self.called(id, tool, arguments, begun, blind);
            }
        }
    }

    /// A complete call. Nothing is carried out before `Authority` has allowed it, and what it denies is refused whether
    /// or not the assistant was ever offered the tool.
    fn called(&mut self, id: String, tool: String, arguments: Value, begun: (u64, u64), blind: bool) {
        let Some(spec) = self.tools.iter().find(|spec| spec.name == tool) else {
            return self.reply(id, Err(format!("there is no tool `{tool}`")));
        };
        let (operation, resource) = (spec.needs)(&arguments);
        match self.host.authority.authorize(operation, &resource) {
            Decision::Allow => return self.carry_out(id, &tool, arguments, begun),
            Decision::Deny => self.reply(id, Err(refusal(operation))),
            // Nobody is asked about a picture that no window could draw.
            Decision::Ask if tool == eyes::PICTURE && !eyes::window(&self.hub) => {
                self.reply(id, Err(eyes::no_window()));
            }
            // Nor about one of a canvas that was put away since, which would be refused after the answer anyway.
            Decision::Ask if tool == eyes::PICTURE && begun.1 != self.hub.turn() => {
                self.reply(id, Err(eyes::PUT_AWAY.into()));
            }
            Decision::Ask => {
                let stops = self.host.authority.stops();
                let allowed = self.host.authority.ask_since(stops, operation, &resource);
                self.pending.push(Asked { id, tool, arguments, begun, blind, stops, allowed });
            }
        }
        // Its draft is no longer among those that show, if it ever was.
        self.hub.draft(self.written());
    }

    /// The call at this place has its verdict.
    fn decided(&mut self, i: usize, verdict: Verdict) {
        let Asked { id, tool, arguments, begun, blind, stops, .. } = self.pending.remove(i);
        // A stop that came after the answer, but before this got to it, still comes first.
        if self.host.authority.stops() != stops {
            return self.reply(id, Err(STOPPED.into()));
        }
        let needs = self.tools.iter().find(|spec| spec.name == tool).map(|spec| (spec.needs)(&arguments));
        // A yes does not outlive a no that the person has set since. So this asks once more, as late as can be.
        let denied = needs
            .as_ref()
            .is_none_or(|(operation, resource)| self.host.authority.authorize(*operation, resource) == Decision::Deny);
        match verdict {
            Verdict::Yes if denied => {
                self.reply(id, Err(needs.map_or(DECLINED.into(), |(operation, _)| refusal(operation))))
            }
            // The look that came meanwhile told what this was written without, so it has to be written again. Also
            // when no yes let it through but a change of the policy, or an "always" that was said to another call.
            Verdict::Yes | Verdict::Policy if !denied && blind && tool == PAINT && self.untold.is_none() => {
                self.reply(id, Err(UNINFORMED.into()))
            }
            Verdict::Yes => self.carry_out(id, &tool, arguments, begun),
            Verdict::No => self.reply(id, Err(DECLINED.into())),
            Verdict::Stopped => self.reply(id, Err(STOPPED.into())),
            // Nobody answered, so whatever the policy says now holds, and that may be to ask again.
            Verdict::Policy => self.called(id, tool, arguments, begun, blind),
        }
    }

    /// Only for a call that is allowed.
    fn carry_out(&mut self, id: String, tool: &str, arguments: Value, begun: (u64, u64)) {
        let run = self.tools.iter().find(|spec| spec.name == tool).and_then(|spec| match spec.run {
            Run::Inside => None,
            Run::Host(run) => Some(run),
        });
        let Some(run) = run else {
            let result = self.call(tool, &arguments, begun).map(Reply::from);
            return self.reply(id, result);
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.runs += 1;
        self.running.push(Running { id, run: self.runs, cancelled: cancelled.clone() });
        // The assistant waits for an answer as long as it takes, so there has to be one.
        let (late, number) = (self.finished.0.clone(), self.runs);
        tokio::spawn(async move {
            tokio::time::sleep(TOOL_LIMIT).await;
            let _ = late.send((number, Err("The tool took too long. Nothing came of it.".into())));
        });
        let finish = Finish::new(self.runs, self.finished.0.clone(), cancelled).said_to(begun.1);
        run(&self.host, arguments, finish);
    }

    /// A tool has its answer, or has run out of time. If nobody waits for it any more, it is thrown away. Either way
    /// the tool learns that nobody waits now, so one that still works can stop.
    fn finish(&mut self, run: u64, result: Result<Reply, String>) {
        if let Some(i) = self.running.iter().position(|running| running.run == run) {
            let running = self.running.remove(i);
            running.cancelled.store(true, Ordering::Relaxed);
            self.reply(running.id, result);
        }
    }

    fn reply(&mut self, id: String, result: Result<Reply, String>) {
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.answer(id, result);
            self.check(sent);
        }
    }

    /// Nobody waits for the calls that are open any more, and their question leaves the page.
    fn give_up(&mut self) {
        self.pending.clear();
        self.host.authority.withdraw();
        for running in self.running.drain(..) {
            running.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// Gives the assistant the tools that the policy leaves it, if those are others than it has.
    fn offer(&mut self) {
        // A draft that showed while painting was allowed leaves when it no longer is.
        self.hub.draft(self.written());
        let offered = offered(&self.tools, &self.host.authority);
        let names: Vec<_> = offered.iter().map(|tool| tool.name).collect();
        if names == self.offered {
            return;
        }
        let Some(neopi) = &mut self.neopi else { return };
        let sent = neopi.offer(&offered);
        self.offered = names;
        self.check(sent);
    }

    /// Finds the beginning of a call that is complete now. That may have had no name yet, or another one.
    fn beginning(&self, call: &str, tool: &str, arguments: &Value) -> Option<usize> {
        let named = self.drafts.iter().position(|writing| !call.is_empty() && writing.call == call);
        // What it says tells more than the order, and of several the one that says most, and of those the first.
        let alike = || {
            let edits = |writing: &Writing| writing.draft.grew_into(arguments).filter(|n| *n > 0 && tool == PAINT);
            let all = self.drafts.iter().enumerate().filter_map(|(i, writing)| Some((edits(writing)?, Reverse(i))));
            all.max().map(|(_, Reverse(i))| i)
        };
        // A paint call that is still being written is not ended by another tool's call, such as the opening of a
        // canvas that comes while it is written: it stays begun when it was.
        let fits = |w: &Writing| tool == PAINT || !w.paint;
        let blank = || self.drafts.iter().position(|w| w.call.is_empty() && w.draft.edits().is_empty() && fits(w));
        named.or_else(alike).or_else(blank)
    }

    /// An answer can hold several paint calls, and none is carried out before all are written. So they show together.
    fn written(&self) -> Vec<Written> {
        // Nothing shows before the person has allowed it, not even as a draft, and nothing stays when they take it back.
        if self.host.authority.authorize(Operation::Paint, "") != Decision::Allow {
            return vec![];
        }
        let written = |Writing { begun, turn, draft, .. }: &Writing| {
            let begun = (*begun)?;
            // Up to the first edit that has no surface yet.
            let mut edits: Vec<_> = addressed(draft.surface(), draft.edits()).map_while(Result::ok).collect();
            if self.untold.is_some() {
                // The rest is going to be refused.
                edits.truncate(self.new_ones(&edits));
            }
            Some(Written { call: begun, turn: *turn, edits })
        };
        self.drafts.iter().filter_map(written).collect()
    }

    fn answered(&mut self, prompt: Option<u64>, problem: Option<String>, dropped: bool) {
        self.open = self.open.saturating_sub(1);
        self.stopped = self.stopped.saturating_sub(1);
        // A stop clears what is unheard, so nobody wanted these words dropped.
        let unheard = self.unheard.iter().position(|(n, ..)| Some(*n) == prompt).map(|i| self.unheard.remove(i).1);
        let problem =
            problem.or_else(|| (dropped && unheard.is_some()).then(|| "The assistant did not get to that.".into()));
        // It answered words without a sign that it read them. They have reached it all the same.
        match (&problem, prompt, &unheard) {
            (None, Some(prompt), Some(words)) => self.told.answered(prompt, &words.text),
            // Not only once every answer has ended: the words may be said again at once.
            (Some(_), Some(prompt), _) => self.told.refused(prompt),
            _ => {}
        }
        self.missed |= problem.is_some();
        // The live voice tells only what answers live words, and what they were about is of no use to others.
        if !self.neopi.as_ref().is_some_and(NeoPi::answers_live) {
            (self.spoken, self.untold) = (false, None);
        }
        if self.open == 0 {
            self.unheard.clear();
            self.unaware = false;
            // Not earlier, because another prompt may still go by what is known.
            if std::mem::take(&mut self.missed) {
                self.hub.forget_known();
                self.told.unheard();
            }
            self.settle();
            // It waits for nothing any more, so a yes that comes now must not paint behind its back.
            self.give_up();
            self.feel(Mood::Idle);
        }
        if let Some(problem) = problem {
            self.hub.tell(json!({"type": "problem", "text": problem}));
            // Words that were refused never reached it.
            if let Some(words) = unheard {
                self.untold(prompt);
                give_back(&self.hub, &words);
            }
        }
    }

    /// `begun` is when the call was begun, and which opening of a document the words it answers were said to.
    fn call(&mut self, tool: &str, arguments: &Value, (call, turn): (u64, u64)) -> Result<String, String> {
        match tool {
            PAINT => {
                let edits = arguments["edits"].as_array().ok_or("`edits` must be a list of edits".to_owned());
                let edits = edits.and_then(|edits| addressed(arguments["surface"].as_str(), edits).collect());
                // What it showed so far is still in view.
                let edits: Vec<Value> = edits.inspect_err(|_| self.hub.draft(self.written()))?;
                // Written before the canvas was there that this answer opened itself: to be written again, and not
                // given up as words for a canvas that the person left. Only while the answer goes on there: words
                // said to the canvas before it and read since are refused below, since writing again cannot help.
                if self.led == Some((turn, self.hub.turn())) && self.bound == self.hub.turn() {
                    self.hub.draft(self.written());
                    return Err(navigation::EARLY.into());
                }
                if self.new_ones(&edits) < edits.len()
                    && let Some(context) = self.catch_up()
                {
                    self.hub.draft(self.written());
                    return Err(format!(
                        "{context}The person's words came without this, so nothing was changed yet. Paint again, knowing it."
                    ));
                }
                let report = self.hub.paint(&Written { call, turn, edits }, self.written())?;
                // The tally of preparing early: a change was carried out.
                self.early.tally.changed();
                Ok(match self.catch_up() {
                    Some(context) => format!("{report}\n{context}"),
                    None => report,
                })
            }
            navigation::OPEN => {
                // From the opening the words were said to, or from one that this answer opened itself: not from one
                // that the person made since. That is decided where no opening of theirs can come in between.
                // Only the answer that is going on there: other words said to the same opening, which it reads
                // later, do not go on from where this answer led.
                let led = self.led.filter(|led| self.bound == led.1);
                let (answer, came) = navigation::opened(&self.host, arguments, |now| navigation::may(turn, led, now));
                self.led = came.map(|came| (turn, came)).or(self.led);
                // The rest of the answer that opened it is for the canvas that came. An answer to other words, and
                // a call that was begun before this one was carried out, keep the opening they have.
                if let Some(came) = came.filter(|_| self.bound == turn) {
                    self.bound = came;
                }
                answer
            }
            LOOK => {
                let named = arguments["surface"].as_str();
                // First, because what it is told along with the answer counts as told.
                if let Some(id) = named.filter(|id| self.hub.stage().surface(id).is_none()) {
                    return Err(format!("there is no surface `{id}`"));
                }
                if self.untold.is_some() {
                    // Then this says how everything in view is now, and not only what changed.
                    self.hub.describe_anew();
                }
                let context = self.catch_up();
                match named {
                    Some(id) => {
                        let stage = self.hub.stage();
                        let surface = stage.surface(id).ok_or_else(|| format!("there is no surface `{id}`"))?;
                        Ok(context.unwrap_or_default() + &stage.told(surface))
                    }
                    None => Ok(context.unwrap_or_else(|| self.hub.look())),
                }
            }
            // chats (tools): refused there unless a feed was started. A call that answers words said to a canvas that
            // was put away is for none of this one's chats, like a late paint call.
            _ if chat_tools::is(tool) && turn != self.hub.turn() => {
                let nothing = if tool == chat_tools::PAGE { "Nothing turned" } else { "Nothing copied" };
                Err(format!("{nothing}: {}", chat_tools::ELSEWHERE))
            }
            _ if chat_tools::is(tool) => {
                if tool == chat_tools::COPY {
                    chat_tools::may_paint(self.host.authority.authorize(Operation::Paint, ""))?;
                }
                chat_tools::call(&self.hub, &self.seen, tool, arguments)
            }
            _ => Err(format!("there is no tool `{tool}`")),
        }
    }
}

/// The edits of a call, each with the surface it is for: the one it names, or the one opened before it in the call, or the
/// one the call names. There is no other default. What is in view can change at any moment, so an edit that relied on it
/// could reach the wrong surface, and nobody would notice.
fn addressed(surface: Option<&str>, edits: &[Value]) -> impl Iterator<Item = Result<Value, String>> {
    let mut meant = surface.map(Value::from);
    edits.iter().enumerate().map(move |(i, edit)| {
        let mut edit = edit.clone();
        match edit["op"].as_str() {
            // Closing deletes, so that has to name its surface itself.
            Some("show" | "close") => {}
            Some("open") => meant = edit.get("surface").filter(|id| id.is_string()).cloned(),
            _ if !edit.is_object() || !edit["surface"].is_null() => {}
            _ => {
                let problem = || format!("Edit {} is wrong: it names no surface. Give the call the `surface` its edits are for. Nothing was changed.", i + 1);
                edit["surface"] = meant.clone().ok_or_else(problem)?;
            }
        }
        Ok(edit)
    })
}

/// Never resolves without an assistant, so that `select!` keeps waiting for the person.
async fn next_event(neopi: &mut Option<NeoPi>) -> Option<Event> {
    match neopi {
        Some(neopi) => neopi.next().await,
        None => std::future::pending().await,
    }
}

/// The answer of the person to one of the calls that wait for it, with the place of that call. Never resolves while
/// there is none. An asker that is gone has said no.
async fn next_answer(asked: &mut [Asked]) -> (usize, Verdict) {
    poll_fn(|context| {
        let answered = |(i, asked): (usize, &mut Asked)| match Pin::new(&mut asked.allowed).poll(context) {
            Poll::Ready(verdict) => Some((i, verdict.unwrap_or(Verdict::No))),
            Poll::Pending => None,
        };
        asked.iter_mut().enumerate().find_map(answered).map_or(Poll::Pending, Poll::Ready)
    })
    .await
}

/// The person's answer about the line that waits for it. Never resolves while there is none. A question that went
/// away without an answer was a no.
async fn next_kept(keeping: &mut Option<Keeping>) -> Verdict {
    match keeping {
        Some(keeping) => (&mut keeping.allowed).await.unwrap_or(Verdict::No),
        None => std::future::pending().await,
    }
}

/// The tools whose kind is not switched off, and that the person has not said "never" to as a whole. The others are
/// not even offered, and refused all the same.
fn offered<'a>(tools: &'a [ToolSpec], authority: &Authority) -> Vec<&'a ToolSpec> {
    let stays = |tool: &&ToolSpec| authority.offers((tool.needs)(&Value::Null).0) && !tool.refused(authority);
    tools.iter().filter(stays).collect()
}

/// What the assistant hears instead of a result.
fn refusal(operation: Operation) -> String {
    let kind = operation.kind().map_or("this", |kind| kind.name());
    format!(
        "Not allowed: the person has not granted {kind}. Nothing was done. Say so in one sentence and do not try another way."
    )
}

const DECLINED: &str = "The person said no. Nothing was done. Say so in one sentence and do not try another way.";
const STOPPED: &str = "The person said stop. Nothing was changed.";
const UNINFORMED: &str = "This was written before you knew what the person's words were about, which you have been told since. Nothing was changed. Paint again, knowing it.";
/// How long a tool may take.
const TOOL_LIMIT: Duration = Duration::from_secs(60);

/// The assistant's instructions.
pub fn instructions() -> String {
    format!("{CHARACTER}\n# The canvas\n\n{}", modules::guide())
}

const CHARACTER: &str = r##"You are the voice of GRUVE Canvas. You talk with one person and paint on a canvas you both see, so that thoughts become visible while you speak.

# How to talk
- Your words are spoken aloud. Use short, natural sentences: no markdown, no lists, no code, no ids. Say "the card about sign-up" or "number three", never "#3" or an id.
- One or two sentences are usually enough. The picture carries the detail, so do not read it out.
- The person's words come from speech recognition. Expect misheard words, false starts and corrections, and go with the likeliest meaning. Ask only when a wrong guess would cost something.
- When the person stops you, let go of what you were doing. Do not take it up again unless they ask.

# How to paint
- Say a few words about what you are doing, then paint. Never announce it twice, and do not close with "done".
- Paint whenever a picture helps, without being asked. For small talk, only talk.
- Choose the module that fits the thought. Change what is there before you add; open a new surface for a new subject.
- Write edits in the order they should appear, and each link right after the things it joins. Keep text on the canvas brief.
- Use colour to mean something, such as one colour for each kind of thing.
- Everything there belongs to the person. Remove or rewrite their things only when asked. They can undo any step.

A message may begin with a [canvas] block. The canvas wrote it, not the person: it says what they changed, which surface they see and what they point at. Their words are about that surface. "This" and "here" mean what they point at. If what they mean is gone, say so and change nothing in its place.

A message inside <realtime_delegation> comes from a live conversation. A second voice talks with the person there. It hands you what they said as `input`, and tells them in its own words what you answer; a `voice_note` is its own remark. No [canvas] block comes with it. So before you change something that is already there, or if you do not know what they mean, call canvas_look: it also tells you what they point at. Single commands such as "stop", "undo" or "show the numbers" have been carried out when they reach you: do nothing about them.
"##;

#[cfg(test)]
mod tests;
