//! The conversation: what a person says goes to the assistant, and what the assistant says and paints comes back.

mod draft;
mod instant;
mod neopi;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::hub::Hub;
use crate::modules;
use crate::voice::{Sentences, Voice};
use draft::Draft;
pub use neopi::Launch;
use neopi::{Event, NeoPi, Tool};

/// What a person says, and what they point at while saying it.
#[derive(Debug, Deserialize)]
pub struct Utterance {
    pub text: String,
    #[serde(default)]
    pub pointed: Vec<Pointed>,
}

#[derive(Debug, Deserialize)]
pub struct Pointed {
    pub surface: String,
    pub id: String,
    /// The part of the thing, as its node calls it.
    pub part: Option<String>,
}

#[derive(Debug)]
enum Ask {
    Say(Utterance),
    Stop,
}

/// The way into the conversation. It runs until this is dropped.
pub struct Assistant {
    asks: mpsc::UnboundedSender<Ask>,
}

impl Assistant {
    /// Starts the conversation. The assistant itself starts right away, so that the first words do not wait for it.
    /// With a voice, what it says can also be heard.
    pub fn start(hub: Arc<Hub>, voice: Option<Arc<Voice>>, launch: Launch) -> Self {
        Self::with(hub, voice, move || NeoPi::launch(&launch))
    }

    fn with(
        hub: Arc<Hub>,
        voice: Option<Arc<Voice>>,
        connect: impl Fn() -> anyhow::Result<NeoPi> + Send + Sync + 'static,
    ) -> Self {
        let (asks, heard) = mpsc::unbounded_channel();
        tokio::spawn(Conversation::new(hub, voice, connect).run(heard));
        Self { asks }
    }

    pub fn say(&self, utterance: Utterance) {
        // The receiver only goes away with the process.
        let _ = self.asks.send(Ask::Say(utterance));
    }

    pub fn stop(&self) {
        let _ = self.asks.send(Ask::Stop);
    }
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
    text: String,
    sentences: Sentences,
    /// The person has spoken since it began, so it is only shown and no longer said.
    interrupted: bool,
}

struct Conversation<C> {
    hub: Arc<Hub>,
    voice: Option<Arc<Voice>>,
    connect: C,
    neopi: Option<NeoPi>,
    mood: Mood,
    /// Prompts that have not been answered yet. The assistant is busy while there are any.
    open: usize,
    /// Paint calls that are still being written, by the assistant's own name for the block.
    drafts: HashMap<String, Draft>,
    /// The text of each block that is being said.
    lines: HashMap<String, Line>,
    /// The person said stop. Whatever still arrives of the answer is dropped.
    stopped: bool,
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    fn new(hub: Arc<Hub>, voice: Option<Arc<Voice>>, connect: C) -> Self {
        let (drafts, lines) = Default::default();
        Self { hub, voice, connect, neopi: None, mood: Mood::Away, open: 0, drafts, lines, stopped: false }
    }

    async fn run(mut self, mut asks: mpsc::UnboundedReceiver<Ask>) {
        self.wake().await;
        loop {
            tokio::select! {
                ask = asks.recv() => match ask {
                    Some(Ask::Say(utterance)) => self.say(utterance).await,
                    Some(Ask::Stop) => self.stop().await,
                    None => return,
                },
                event = next_event(&mut self.neopi) => match event {
                    Some(event) => self.hear(event).await,
                    None => self.lost("The assistant stopped. It starts again when you speak."),
                },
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
                self.neopi = Some(neopi);
                self.hub.forget_known();
                self.feel(Mood::Idle);
                true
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

    fn lost(&mut self, problem: &str) {
        self.neopi = None;
        self.open = 0;
        self.stopped = false;
        self.settle();
        self.feel(Mood::Away);
        self.hub.tell(json!({"type": "problem", "text": problem}));
    }

    async fn say(&mut self, utterance: Utterance) {
        let text = utterance.text.trim();
        if text.is_empty() {
            return;
        }
        self.hub.tell(json!({"type": "heard", "text": text}));
        if let Some(action) = instant::find(text) {
            return self.act(action).await;
        }
        self.hush();
        self.lines.values_mut().for_each(|line| line.interrupted = true);
        self.stopped = false;
        if !self.wake().await {
            return;
        }
        let message = format!("{}The person says: {text}", self.context(&utterance.pointed));
        self.open += 1;
        self.feel(Mood::Thinking);
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.prompt(message).await;
            self.check(sent);
        }
    }

    /// What happened on the canvas since the assistant last knew, and what the person points at.
    fn context(&self, pointed: &[Pointed]) -> String {
        let mut news = self.hub.news();
        let stage = self.hub.stage();
        for Pointed { surface, id, part } in pointed {
            if let Some(surface) = stage.surface(surface)
                && let Some(thing) = surface.thing(id)
            {
                let known = |part: &&String| thing.props.get("values").is_some_and(|v| v.get(part.as_str()).is_some());
                let part = part.as_ref().filter(known).map(|part| format!("\"{part}\" in ")).unwrap_or_default();
                news.push(format!("The person points at {part}#{} `{id}` on `{}`.", thing.n, surface.id));
            }
        }
        if news.is_empty() { String::new() } else { format!("[canvas]\n{}\n[/canvas]\n", news.join("\n")) }
    }

    async fn act(&mut self, action: instant::Action) {
        use instant::Action;
        let moved = match action {
            Action::Stop => return self.stop().await,
            Action::Undo => self.hub.step(true),
            Action::Redo => self.hub.step(false),
            Action::Viewport(what) => return self.hub.tell(json!({"type": "do", "what": what})),
        };
        if !moved {
            self.hub.tell(json!({"type": "problem", "text": "There is nothing further that way."}));
        }
    }

    async fn stop(&mut self) {
        if self.open > 0
            && let Some(neopi) = &mut self.neopi
        {
            let sent = neopi.abort().await;
            self.check(sent);
        }
        self.stopped = self.open > 0;
        self.hush();
        self.settle();
    }

    fn hush(&self) {
        if let Some(voice) = &self.voice {
            voice.hush();
        }
    }

    /// Shows a line as far as it is written, and says the sentences that are complete.
    fn speak(&mut self, block: String, delta: &str, done: bool) {
        let line = self.lines.entry(block.clone()).or_default();
        line.text.push_str(delta);
        self.hub.tell(json!({"type": "say", "line": block, "text": line.text, "done": done}));
        if let Some(voice) = &self.voice
            && !line.interrupted
        {
            line.sentences.next(&block, &line.text, done).into_iter().for_each(|sentence| voice.say(sentence));
        }
        if done {
            self.lines.remove(&block);
        }
    }

    /// Drops whatever was only half painted or half said.
    fn settle(&mut self) {
        self.drafts.clear();
        self.lines.clear();
        self.hub.draft(None);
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

    async fn hear(&mut self, event: Event) {
        match event {
            Event::Say { .. } | Event::Said { .. } if self.stopped => {}
            Event::Say { block, delta } => {
                self.feel(Mood::Speaking);
                self.speak(block, &delta, false);
            }
            Event::Said { block } => {
                self.speak(block, "", true);
                self.feel(Mood::Thinking);
            }
            Event::CallBegins { block, tool } => {
                if tool == PAINT {
                    self.feel(Mood::Painting);
                    self.drafts.insert(block, Draft::default());
                }
            }
            Event::CallGrows { block, delta } => {
                if let Some(draft) = self.drafts.get_mut(&block)
                    && draft.push(&delta)
                {
                    self.hub.draft(Some(draft.edits()));
                }
            }
            Event::Call { id, tool, arguments } => {
                self.drafts.clear();
                let result = self.call(&tool, &arguments);
                if let Some(neopi) = &mut self.neopi {
                    let sent = neopi.answer(id, result).await;
                    self.check(sent);
                }
                self.feel(Mood::Thinking);
            }
            Event::Answered { problem } => {
                self.open = self.open.saturating_sub(1);
                if self.open == 0 {
                    self.stopped = false;
                    self.settle();
                    self.feel(Mood::Idle);
                }
                if let Some(problem) = problem {
                    self.hub.tell(json!({"type": "problem", "text": problem}));
                }
            }
        }
    }

    fn call(&self, tool: &str, arguments: &Value) -> Result<String, String> {
        match tool {
            PAINT => {
                let edits = arguments["edits"].as_array().ok_or("`edits` must be a list of edits")?;
                self.hub.paint(edits)
            }
            LOOK => {
                let stage = self.hub.stage();
                match arguments["surface"].as_str() {
                    Some(id) => {
                        stage.surface(id).map(|s| s.describe()).ok_or_else(|| format!("there is no surface `{id}`"))
                    }
                    None => Ok(stage.describe()),
                }
            }
            _ => Err(format!("there is no tool `{tool}`")),
        }
    }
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
                "properties": {"edits": {"type": "array", "items": {"type": "object"}, "description": "Edits, in order"}},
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

# How to paint
- Say a few words about what you are doing, then paint. Never announce it twice, and do not close with "done".
- Paint whenever a picture helps, without being asked. For small talk, only talk.
- Choose the module that fits the thought. Change what is there before you add; open a new surface for a new subject.
- Write edits in the order they should appear, and each link right after the things it joins. Keep text on the canvas brief.
- Use colour to mean something, such as one colour for each kind of thing.
- Everything there belongs to the person. Remove or rewrite their things only when asked. They can undo any step.

A message may begin with a [canvas] block. The canvas wrote it, not the person: it says what they changed, what is in view and what they point at. "This" and "here" mean what they point at.
"##;

#[cfg(test)]
mod tests;
