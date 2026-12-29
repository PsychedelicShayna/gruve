//! The conversation: what a person says goes to the assistant, and what the assistant says and paints comes back.

mod chunks;
mod draft;
mod instant;
mod live;
pub mod models;
mod neopi;
mod session;

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::hub::{Hub, Written};
use crate::modules;
use crate::stage::Thing;
use crate::voice::{Ear, Sentences, Voice};
use draft::Draft;
use instant::Action;
use live::Phone;
pub use live::{Caller, Page, refuse};
use neopi::{Event, NeoPi, Tool};
pub use neopi::{Launch, Refusal};
pub use session::Session;

/// What a person says, and what they point at while saying it.
#[derive(Debug, Deserialize)]
pub struct Utterance {
    pub text: String,
    #[serde(default)]
    pub pointed: Vec<Pointed>,
    /// The surfaces they had in view. Only the viewport they used knows this for sure; without one it is what is in view
    /// when the words arrive.
    pub view: Option<Vec<String>>,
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
    /// What was said, the surfaces in view at that moment, and who is told when the voice has fallen silent for it.
    Say(Utterance, Vec<String>, Option<Arc<Ear>>),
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
    asks: mpsc::UnboundedSender<Ask>,
    chosen: Chosen,
}

/// The model and the thinking chosen in this run, for when the assistant has to start again within it.
type Chosen = Arc<Mutex<Option<(Option<String>, Option<String>)>>>;

impl Assistant {
    /// Starts the conversation. The assistant itself starts right away, so that the first words do not wait for it.
    /// With a voice, what it says can also be heard.
    pub fn start(hub: Arc<Hub>, voice: Option<Arc<Voice>>, launch: Launch) -> Self {
        let chosen = Chosen::default();
        let again = chosen.clone();
        let connect = move || {
            let mut launch = launch.clone();
            if let Some((model, thinking)) = again.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
                launch.model = model.or(launch.model);
                launch.thinking = thinking.unwrap_or(launch.thinking);
            }
            NeoPi::launch(&launch)
        };
        Self { chosen, ..Self::with(hub, voice, connect, QUIET) }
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

    fn with(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        connect: impl Fn() -> anyhow::Result<NeoPi> + Send + Sync + 'static,
        quiet: Duration,
    ) -> Self {
        let (asks, heard) = mpsc::unbounded_channel();
        tokio::spawn(Conversation::new(hub.clone(), voice, connect, quiet).run(heard));
        Self { hub, asks, chosen: Arc::default() }
    }

    pub fn say(&self, utterance: Utterance) {
        self.say_from(utterance, None);
    }

    /// `ear` is told when the voice has fallen silent for these words.
    pub fn say_from(&self, mut utterance: Utterance, ear: Option<Arc<Ear>>) {
        if utterance.text.trim().is_empty() {
            return;
        }
        // At once, because the conversation may still be waiting for the assistant to start.
        let taken = instant::find(&utterance.text) != Some(Action::Stop);
        self.hub.tell(json!({"type": "heard", "text": utterance.text.trim(), "taken": taken}));
        let view = utterance.view.take().unwrap_or_else(|| self.hub.view());
        // The receiver only goes away with the process.
        let _ = self.asks.send(Ask::Say(utterance, view, ear));
    }

    pub fn stop(&self, ear: Option<Arc<Ear>>) {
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
        let (answer, outcome) = oneshot::channel();
        let _ = self.asks.send(Ask::Command(payload, answer));
        async move { outcome.await.unwrap_or(Err(Refusal::Away)) }
    }
}

/// Carries out words that need no assistant, so they work without one and while it is busy or still starting. Returns
/// whether these were such words. Stopping is not among them, because only the conversation knows what to stop.
///
/// `pages` are the viewports that these words are for, if they are about talking live.
pub fn at_once(hub: &Hub, text: &str, pages: &[Page]) -> bool {
    let Some(action) = instant::find(text).filter(|action| *action != Action::Stop) else { return false };
    hub.tell(json!({"type": "heard", "text": text.trim()}));
    let moved = match action {
        Action::Undo => hub.step(true),
        Action::Redo => hub.step(false),
        Action::Viewport(what) => {
            // During a live conversation "mute" is meant for that one, whichever window has it, and none changes how it
            // reads aloud. Otherwise this comes before what follows, or a page that has just ended its call would take it
            // for that setting.
            let all = if what == "silent" && hub.talking() { "hang-up" } else { what };
            hub.tell(json!({"type": "do", "what": all}));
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

/// Gives words back to the viewport that nobody could take, so that they need not be said again.
pub fn give_back(hub: &Hub, Utterance { text, pointed, view }: &Utterance) {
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
    /// When it was begun, from `Hub::begin`.
    begun: u64,
    draft: Draft,
}

struct Conversation<C> {
    hub: Arc<Hub>,
    voice: Option<Arc<Voice>>,
    connect: C,
    neopi: Option<NeoPi>,
    mood: Mood,
    /// When the person said what the assistant is busy with, from `Hub::begin`. A call of which the beginning was not seen
    /// counts as begun then, so that it cannot turn the view away from what they turned to since.
    asked: u64,
    /// Prompts that have not been answered yet. The assistant is busy while there are any.
    open: usize,
    /// How many prompts there were.
    prompts: u64,
    /// The words of those that have not reached the assistant yet, in the order they were said.
    unheard: Vec<(u64, Utterance)>,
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
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    fn new(hub: Arc<Hub>, voice: Option<Arc<Voice>>, connect: C, quiet: Duration) -> Self {
        Self {
            hub,
            voice,
            connect,
            neopi: None,
            mood: Mood::Away,
            asked: 0,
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
        }
    }

    async fn run(mut self, mut asks: mpsc::UnboundedReceiver<Ask>) {
        self.wake().await;
        loop {
            tokio::select! {
                ask = asks.recv() => match ask {
                    Some(Ask::Say(utterance, view, ear)) => self.say(utterance, view, ear).await,
                    Some(Ask::Stop(ear)) => self.stop(ear),
                    Some(Ask::Ring(caller)) => self.ring(caller),
                    Some(Ask::Call(offer, pointed, caller)) => self.call_up(offer, pointed, caller).await,
                    Some(Ask::HangUp(page, call)) => self.hang_up(&page, call),
                    Some(Ask::Point(pointed, page)) => self.phone.point(pointed, &page),
                    Some(Ask::Command(payload, answer)) => self.command(payload, Waiter::Outside(answer)),
                    None => return,
                },
                event = next_event(&mut self.neopi) => match event {
                    Some(Event::Live(event)) => self.live(event).await,
                    Some(event) => self.hear(event),
                    None => self.lost("The assistant stopped. It starts again when you speak."),
                },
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
        let started = async {
            let mut neopi = (self.connect)()?;
            neopi.greet(&tools()).await?;
            anyhow::Ok(neopi)
        };
        match tokio::time::timeout(Duration::from_secs(60), started).await {
            Ok(Ok(neopi)) => {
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
        // Whoever waits for a command hears that it is gone.
        self.waiting.clear();
        self.models = None;
        self.hub.learn(|session| *session = Session::default());
        self.hub.models.away(true);
        (self.open, self.stopped, self.missed) = (0, 0, false);
        self.unaware = false;
        (self.spoken, self.untold) = (false, None);
        self.cut_off();
        self.settle();
        self.feel(Mood::Away);
        self.hub.tell(json!({"type": "problem", "text": problem}));
        for (_, words) in std::mem::take(&mut self.unheard) {
            give_back(&self.hub, &words);
        }
    }

    async fn say(&mut self, utterance: Utterance, view: Vec<String>, ear: Option<Arc<Ear>>) {
        let text = utterance.text.trim();
        if instant::find(text) == Some(Action::Stop) {
            return self.stop(ear);
        }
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
        if !awake {
            return give_back(&self.hub, &utterance);
        }
        let view = utterance.view.as_deref().unwrap_or_default();
        let message = format!("{}The person says: {}", self.context(view, &utterance.pointed), utterance.text.trim());
        if self.open == 0 {
            self.asked = self.hub.begin();
        }
        self.open += 1;
        self.prompts += 1;
        self.put_off();
        self.unheard.push((self.prompts, utterance));
        self.feel(Mood::Thinking);
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.prompt(self.prompts, message);
            self.check(sent);
        }
    }

    /// What happened on the canvas since the assistant last knew, and what the person has in view and points at.
    fn context(&self, view: &[String], pointed: &[Pointed]) -> String {
        let mut news = self.hub.news(view);
        let stage = self.hub.picture();
        news.extend(self.hub.sight.news(&stage, view));
        for Pointed { surface, id, part } in pointed {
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
        self.hush();
        self.phone.quiet();
        self.answer(ear);
        if self.open > 0
            && let Some(neopi) = &mut self.neopi
        {
            self.unheard.clear();
            // Words that were waiting are gone, and with them what they told about the canvas.
            self.hub.forget_known();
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
        let voice = self.voice.as_ref().filter(|_| !line.interrupted && !self.phone.busy());
        let heard = voice.is_some_and(|voice| voice.busy());
        self.hub.say(&line.block, &line.text, done, voice.is_some(), heard);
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
        match event {
            // Whatever the person stopped, this is not part of it.
            Event::Reply { id, command, result } => self.replied(id, &command, result),
            Event::Call { id, .. } if self.stopped > 0 => {
                if let Some(neopi) = &mut self.neopi {
                    let sent = neopi.answer(id, Err("The person said stop. Nothing was changed.".into()));
                    self.check(sent);
                }
            }
            Event::Answered { prompt, problem, dropped } => self.answered(prompt, problem, dropped),
            // The results of what was stopped can still come, also after the next answer has begun.
            Event::Stopped => self.stopped = 0,
            Event::Spoken { text, begins } => self.spoken(&text, begins),
            Event::Live(_) => {}                   // `run` deals with it.
            Event::Heard if self.stopped > 0 => {} // Words from before the stop are not the ones that are waited for.
            Event::Heard => {
                self.unheard.drain(..1.min(self.unheard.len()));
                self.unaware &= !self.unheard.is_empty();
            }
            _ if self.stopped > 0 => {}
            Event::Say { block, delta } => {
                self.feel(Mood::Speaking);
                let so_far = self.line.as_ref().filter(|line| line.block == block).map_or("", |line| &line.text);
                self.speak(block, format!("{so_far}{delta}"), false);
            }
            Event::Said { block, text } => {
                self.speak(block, text, true);
                self.feel(Mood::Thinking);
            }
            Event::CallBegins { block, call, tool } => {
                // Not every model tells the tool before the arguments.
                if tool == PAINT || tool.is_empty() {
                    self.feel(Mood::Painting);
                    // What is left of an earlier message was never called.
                    let message = |block: &str| block.rsplit_once(':').map(|(message, _)| message.to_owned());
                    let before = self.drafts.len();
                    self.drafts.retain(|writing| message(&writing.block) == message(&block) && writing.block != block);
                    if self.drafts.len() < before {
                        self.hub.draft(self.written());
                    }
                    self.drafts.push(Writing { block, call, begun: self.hub.begin(), draft: Draft::default() });
                }
            }
            Event::CallGrows { block, delta } => {
                let writing = self.drafts.iter_mut().find(|writing| writing.block == block);
                if writing.is_some_and(|writing| writing.draft.push(&delta)) {
                    self.hub.draft(self.written());
                }
            }
            Event::Call { id, call, tool, arguments } => {
                let i = self.beginning(&call, &tool, &arguments);
                let begun = i.map_or(self.asked, |i| self.drafts.remove(i).begun);
                let result = self.call(&tool, &arguments, begun);
                self.feel(Mood::Thinking);
                if let Some(neopi) = &mut self.neopi {
                    let sent = neopi.answer(id, result);
                    self.check(sent);
                }
            }
        }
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
        let blank = || self.drafts.iter().position(|w| w.call.is_empty() && w.draft.edits().is_empty());
        named.or_else(alike).or_else(blank)
    }

    /// An answer can hold several paint calls, and none is carried out before all are written. So they show together.
    fn written(&self) -> Vec<Written> {
        let written = |Writing { begun, draft, .. }: &Writing| {
            // Up to the first edit that has no surface yet.
            let mut edits: Vec<_> = addressed(draft.surface(), draft.edits()).map_while(Result::ok).collect();
            if self.untold.is_some() {
                // The rest is going to be refused.
                edits.truncate(self.new_ones(&edits));
            }
            Written { call: *begun, edits }
        };
        self.drafts.iter().map(written).collect()
    }

    fn answered(&mut self, prompt: Option<u64>, problem: Option<String>, dropped: bool) {
        self.open = self.open.saturating_sub(1);
        self.stopped = self.stopped.saturating_sub(1);
        // A stop clears what is unheard, so nobody wanted these words dropped.
        let unheard = self.unheard.iter().position(|(n, _)| Some(*n) == prompt).map(|i| self.unheard.remove(i).1);
        let problem =
            problem.or_else(|| (dropped && unheard.is_some()).then(|| "The assistant did not get to that.".into()));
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
            }
            self.settle();
            self.feel(Mood::Idle);
        }
        if let Some(problem) = problem {
            self.hub.tell(json!({"type": "problem", "text": problem}));
            // Words that were refused never reached it.
            if let Some(words) = unheard {
                give_back(&self.hub, &words);
            }
        }
    }

    /// `begun` is when the call was begun.
    fn call(&mut self, tool: &str, arguments: &Value, begun: u64) -> Result<String, String> {
        match tool {
            PAINT => {
                let edits = arguments["edits"].as_array().ok_or("`edits` must be a list of edits".to_owned());
                let edits = edits.and_then(|edits| addressed(arguments["surface"].as_str(), edits).collect());
                // What it showed so far is still in view.
                let edits: Vec<Value> = edits.inspect_err(|_| self.hub.draft(self.written()))?;
                if self.new_ones(&edits) < edits.len()
                    && let Some(context) = self.catch_up()
                {
                    self.hub.draft(self.written());
                    return Err(format!(
                        "{context}The person's words came without this, so nothing was changed yet. Paint again, knowing it."
                    ));
                }
                let report = self.hub.paint(&Written { call: begun, edits }, self.written())?;
                Ok(match self.catch_up() {
                    Some(context) => format!("{report}\n{context}"),
                    None => report,
                })
            }
            LOOK => {
                let named = arguments["surface"].as_str();
                // First, because what it is told along with the answer counts as told.
                if let Some(id) = named.filter(|id| self.hub.stage().surface(id).is_none()) {
                    return Err(format!("there is no surface `{id}`"));
                }
                if self.untold.is_some() {
                    // Then this says how everything in view is now, and not only what changed.
                    self.hub.forget_known();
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

const PAINT: &str = "canvas_paint";
const LOOK: &str = "canvas_look";

fn tools() -> [Tool; 2] {
    [
        Tool {
            name: PAINT,
            description: "Change the canvas. The person sees each edit as soon as you have written it.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "surface": {"type": "string", "description": "The surface these edits are for. Leave it out only if the first edit opens one"},
                    "edits": {"type": "array", "items": {"type": "object", "additionalProperties": true}, "description": "Edits, in order"},
                },
                "required": ["edits"],
            }),
        },
        Tool {
            name: LOOK,
            description: "Read the canvas: every thing in view with its number, content and position.",
            parameters: json!({
                "type": "object",
                "properties": {"surface": {"type": "string", "description": "A surface that is not in view"}},
            }),
        },
    ]
}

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
