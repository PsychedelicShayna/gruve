//! What the assistant may do besides looking at this canvas, as the person has set it. Everything is decided here, on the
//! server: a page only shows the question and carries the answer back.
//!
//! Out of the box the assistant paints on this canvas and nothing else.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::fs::{File, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use crate::hub::Hub;

/// What a grant is for. The person sets one level for each.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Changing this canvas.
    Paint,
    /// Reading and opening other canvases.
    Canvases,
    /// Data from outside and the web.
    External,
    /// Commands and files. Nothing confines a command once it runs, so this amounts to everything.
    Shell,
    /// Messages to other agent sessions, and what others wrote in a chat that is shown beside the canvas.
    Messages,
    /// Pictures of this canvas for the assistant. A picture shows whatever is on the canvas, photographs included, to
    /// the service behind the assistant, which the words about the canvas do not.
    Pictures,
    /// Pictures of this canvas for the person: a file in their downloads, or their clipboard.
    Export,
}

impl Kind {
    pub const ALL: [Kind; 7] =
        [Kind::Paint, Kind::Canvases, Kind::External, Kind::Shell, Kind::Messages, Kind::Pictures, Kind::Export];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Paint => "paint",
            Kind::Canvases => "canvases",
            Kind::External => "external",
            Kind::Shell => "shell",
            Kind::Messages => "messages",
            Kind::Pictures => "pictures",
            Kind::Export => "export",
        }
    }

    /// The level out of the box. Only painting is allowed without a word, and only pictures are asked about: one for
    /// the person changes nothing on the canvas, and nothing reaches their clipboard or downloads without a yes; one
    /// for the assistant shows more than the words about the canvas do.
    pub fn unset(self) -> Decision {
        match self {
            Kind::Paint => Decision::Allow,
            Kind::Pictures | Kind::Export => Decision::Ask,
            _ => Decision::Deny,
        }
    }

    /// What it is for, as the menu names it.
    fn title(self) -> &'static str {
        match self {
            Kind::Paint => "Paint on this canvas",
            Kind::Canvases => "Read and open other canvases",
            Kind::External => "Fetch from outside and the web",
            Kind::Shell => "Run commands and use files",
            Kind::Messages => "Message other sessions",
            Kind::Pictures => "Take pictures of this canvas for itself",
            Kind::Export => "Save or copy pictures of this canvas",
        }
    }

    /// The levels the menu offers for it, when it is at `now`. Nothing confines a command, so all of `shell` is not
    /// allowed with one touch in a menu: `--grant` can do that, and then the menu shows what holds.
    fn choices(self, now: Decision) -> Vec<Decision> {
        let offered = |level: &Decision| self != Kind::Shell || *level != Decision::Allow || now == Decision::Allow;
        [Decision::Ask, Decision::Allow, Decision::Deny].into_iter().filter(offered).collect()
    }
}

/// Something the assistant wants to do. A tool says which one a call is.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code, reason = "the tools for most of these come later, each with the lane that owns it")]
pub enum Operation {
    /// Reading this canvas: its words and its geometry. That is in every prompt anyway, so no switch could keep it
    /// away.
    Look,
    Paint,
    ReadCanvas,
    OpenCanvas,
    /// groups (tools): changing a canvas that is not open, by putting things on it or taking them from it.
    WriteCanvas,
    /// groups (tools): making, renaming and deleting groups of canvases, and saying which canvas is in which.
    OrganizeCanvases,
    Fetch,
    Run,
    ReadFile,
    WriteFile,
    Message,
    /// Keeping a line in the person's standing instructions, which every later conversation begins with. No level
    /// allows it: the person is asked about every line, and the resource is that line.
    Instruct,
    /// A picture of this canvas, rendered for the assistant.
    Picture,
    /// chats: making rows of a chat page into things of this canvas, where the assistant reads them from then on.
    CopyMessages,
    /// Putting a picture of this canvas into the person's downloads or onto their clipboard.
    Export,
}

impl Operation {
    #[allow(dead_code, reason = "for whoever lists them, such as the menu")]
    pub const ALL: [Operation; 15] = [
        Operation::Look,
        Operation::Paint,
        Operation::ReadCanvas,
        Operation::OpenCanvas,
        Operation::WriteCanvas,
        Operation::OrganizeCanvases,
        Operation::Fetch,
        Operation::Run,
        Operation::ReadFile,
        Operation::WriteFile,
        Operation::Message,
        Operation::Instruct,
        Operation::Picture,
        Operation::CopyMessages,
        Operation::Export,
    ];

    /// The grant it takes. With `None` no grant decides: looking is always allowed, and an instruction always asks.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            Operation::Look | Operation::Instruct => return None,
            Operation::Paint => Kind::Paint,
            Operation::ReadCanvas | Operation::OpenCanvas => Kind::Canvases,
            Operation::WriteCanvas | Operation::OrganizeCanvases => Kind::Canvases, // groups (tools)
            Operation::Fetch => Kind::External,
            Operation::Run | Operation::ReadFile | Operation::WriteFile => Kind::Shell,
            Operation::Message | Operation::CopyMessages => Kind::Messages,
            Operation::Picture => Kind::Pictures,
            Operation::Export => Kind::Export,
        })
    }

    /// The question for the person. Only these words and the resource are in it, never anything the assistant wrote
    /// about why.
    fn question(self, resource: &str) -> String {
        format!("May the assistant {}?", self.phrase(resource))
    }

    /// What it does to `resource`, in the words that follow "the assistant may".
    fn phrase(self, resource: &str) -> String {
        let (all, one) = match self {
            Operation::Look => ("look at the canvas", "look at"),
            Operation::Paint => ("paint on the canvas", "paint on"),
            Operation::ReadCanvas => ("read another canvas", "read the canvas"),
            Operation::OpenCanvas => ("open another canvas", "open the canvas"),
            // groups (tools): a transfer names the canvas it changes. The groups are asked about as a whole.
            Operation::WriteCanvas => ("change another canvas", "change the canvas"),
            Operation::OrganizeCanvases => ("change the groups of canvases", "change the canvas group"),
            Operation::Fetch => ("fetch something from outside", "fetch"),
            Operation::Run => ("run a command", "run"),
            Operation::ReadFile => ("read a file", "read the file"),
            Operation::WriteFile => ("write a file", "write the file"),
            Operation::Message => ("send a message to another session", "send a message to"),
            Operation::Instruct => ("keep a standing instruction", "always keep in mind"),
            Operation::Picture => ("take a picture of the canvas", "take a picture of"),
            Operation::CopyMessages => ("copy messages of a chat to the canvas", "copy messages of the chat"),
            Operation::Export => ("export a picture of the canvas", "put a picture of the canvas into"),
        };
        let resource = shown(resource);
        if resource.is_empty() { all.to_owned() } else { format!("{one} \u{201c}{resource}\u{201d}") }
    }
}

/// What opening this canvas is called in a question: by its title, which is what a person knows it by, and with the
/// name of its file only if another canvas has the same title. `None` for a name that is no canvas, which is asked
/// about as it was given.
fn opening(hub: &Hub, id: &str) -> Option<String> {
    let list = hub.library().read(hub);
    let canvases: Vec<&Value> =
        list["canvases"].as_array()?.iter().filter(|canvas| canvas["problem"].is_null()).collect();
    let title = canvases.iter().find(|canvas| canvas["id"] == id)?["title"].as_str()?;
    let twice = canvases.iter().filter(|canvas| canvas["title"] == title).count() > 1;
    let file = hub.library().file_name(id).filter(|_| twice).map(|file| format!(" ({})", shown(&file)));
    Some(format!("open the canvas \u{201c}{}\u{201d}{}", shown(title), file.unwrap_or_default()))
}

/// A resource as a person reads it: all of it, with a mark for every character that would not show. A yes is for what
/// the question says, so nothing may be left out of it.
fn shown(resource: &str) -> String {
    let visible = |c: char| match c {
        '\n' => '\u{23ce}',
        // Any other blank than a plain space, which a page would show as one or as none.
        c if c.is_whitespace() && c != ' ' => '\u{2423}',
        c if c.is_control() || is_unseen(c) => '\u{fffd}',
        c => c,
    };
    resource.chars().map(visible).collect()
}

/// Characters that take no room where they are shown: soft hyphen, joiners, marks of direction and the like.
fn is_unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}')
        || matches!(c, '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A resource longer than this cannot be read in a question, so it is never asked about: `Ask` is a no for it.
const LONGEST: usize = 240;

/// A level of the policy, and what `authorize` says. A word that is not known reads as `Deny`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// Only from a word. What serde would also take for a variant, such as `{"allow": null}`, is no level.
impl<'de> Deserialize<'de> for Decision {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(from)?.as_str() {
            "allow" => Decision::Allow,
            "ask" => Decision::Ask,
            _ => Decision::Deny,
        })
    }
}

/// An answer that the person wanted kept, for exactly this operation on exactly this resource. An operation that is
/// not known makes the whole file one that cannot be read.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Remembered {
    operation: Operation,
    resource: String,
    allow: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Policy {
    version: u32,
    /// By the name of the kind. One that is missing is at its level out of the box, as in a file written before the
    /// kind existed, except that nothing is allowed without a word by not being there: that is a no. One that is not
    /// known means nothing.
    #[serde(deserialize_with = "once_each")]
    grants: BTreeMap<String, Decision>,
    #[serde(default)]
    remembered: Vec<Remembered>,
}

/// A kind that is there twice has no level anyone could name, so such a file is not read at all.
fn once_each<'de, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<String, Decision>, D::Error> {
    struct Grants;
    impl<'de> Visitor<'de> for Grants {
        type Value = BTreeMap<String, Decision>;

        fn expecting(&self, to: &mut fmt::Formatter) -> fmt::Result {
            to.write_str("a level for each kind")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut grants = BTreeMap::new();
            while let Some((kind, level)) = map.next_entry::<String, Decision>()? {
                if grants.insert(kind.clone(), level).is_some() {
                    return Err(A::Error::custom(format!("`{kind}` is there twice")));
                }
            }
            Ok(grants)
        }
    }
    from.deserialize_map(Grants)
}

impl Default for Policy {
    fn default() -> Self {
        let grants = Kind::ALL.into_iter().map(|kind| (kind.name().to_owned(), kind.unset())).collect();
        Self { version: 1, grants, remembered: vec![] }
    }
}

impl Policy {
    /// A kind that the file does not name is never allowed. One that asks out of the box still asks: a file from before
    /// that kind existed must not switch it off, and the person is the one who answers.
    fn level(&self, kind: Kind) -> Decision {
        let missing = || match kind.unset() {
            Decision::Allow => Decision::Deny,
            unset => unset,
        };
        self.grants.get(kind.name()).copied().unwrap_or_else(missing)
    }

    /// If there is a yes and a no for the same thing, it is a no, in whichever order they are.
    fn remembered(&self, operation: Operation, resource: &str) -> Option<bool> {
        let mut answers = self.remembered.iter().filter(|r| r.operation == operation && r.resource == resource);
        let first = answers.next()?.allow;
        Some(first && answers.all(|r| r.allow))
    }

    /// Denying always wins: over what was remembered when the kind is off, and over the level when this very resource
    /// was refused for good.
    fn authorize(&self, operation: Operation, resource: &str) -> Decision {
        if operation == Operation::Instruct {
            // A yes that was kept is for that line as it was added then, and not for adding it again unasked.
            let refused = self.remembered(operation, resource) == Some(false);
            return if refused || resource.chars().count() > LONGEST { Decision::Deny } else { Decision::Ask };
        }
        let Some(kind) = operation.kind() else { return Decision::Allow };
        match (self.level(kind), self.remembered(operation, resource)) {
            (Decision::Deny, _) | (_, Some(false)) => Decision::Deny,
            (Decision::Allow, _) | (_, Some(true)) => Decision::Allow,
            // What cannot be shown whole cannot be asked about.
            (Decision::Ask, None) if resource.chars().count() > LONGEST => Decision::Deny,
            (Decision::Ask, None) => Decision::Ask,
        }
    }

    fn forget(&mut self, operation: Operation, resource: &str) -> bool {
        let before = self.remembered.len();
        self.remembered.retain(|r| r.operation != operation || r.resource != resource);
        self.remembered.len() < before
    }
}

/// How a question was answered.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Once,
    Always,
    No,
    Never,
}

impl Answer {
    /// What a page sends. Anything else is a no.
    fn sent(word: &str) -> Self {
        match word {
            "once" => Answer::Once,
            "always" => Answer::Always,
            "never" => Answer::Never,
            _ => Answer::No,
        }
    }

    /// What a person says or types, if it is all they say.
    fn said(text: &str) -> Option<Self> {
        let words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
            .map(str::to_lowercase)
            .collect();
        Some(match words.join(" ").as_str() {
            "yes" | "allow" | "allow it" | "okay" | "ok" | "sure" | "go ahead" | "do it" => Answer::Once,
            "always" | "yes always" | "always allow" | "always allow it" => Answer::Always,
            "no" | "deny" | "don t" | "no thanks" | "no thank you" => Answer::No,
            "never" | "never allow" | "never allow it" => Answer::Never,
            _ => return None,
        })
    }

    fn allows(self) -> bool {
        matches!(self, Answer::Once | Answer::Always)
    }

    fn is_kept(self) -> bool {
        matches!(self, Answer::Always | Answer::Never)
    }
}

/// What a page asks for.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Request {
    /// `answer` is `once`, `always`, `no` or `never`.
    Answer {
        id: u64,
        answer: String,
    },
    Grant {
        kind: Kind,
        level: Decision,
    },
    Forget {
        operation: Operation,
        resource: String,
    },
    /// Starts afresh with what is allowed out of the box. The way out when the file could not be read.
    Reset,
}

/// What became of a question.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// The person said yes to exactly this call.
    Yes,
    No,
    /// Nobody answered: the policy has changed, or never asked for an answer. `authorize` says what holds now.
    Policy,
    /// The person said stop.
    Stopped,
}

/// One call that waits for the person. A yes is for this one and no other, however alike they are.
struct Question {
    id: u64,
    operation: Operation,
    resource: String,
    /// Since when a person can see it. Only the first one is shown.
    since: Option<Instant>,
    waiting: oneshot::Sender<Verdict>,
    /// What the question calls the resource, if a person knows it by another name: a canvas by its title. The yes is
    /// still for the resource.
    called: Option<String>,
}

impl Question {
    fn message(&self) -> Value {
        let text = match &self.called {
            Some(called) => format!("May the assistant {called}?"),
            None => self.operation.question(&self.resource),
        };
        json!({"type": "ask", "id": self.id, "kind": self.operation.kind(), "text": text})
    }
}

/// What words came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Heard {
    /// They answered the question, or reset the permissions. They are not for the assistant.
    Taken,
    /// They would have been a yes, but the canvas was speaking, and its own voice must not answer for the person.
    /// They are not for the assistant either, and the person has been told to say them again.
    Unsure,
    /// They are for the assistant.
    Other,
}

struct State {
    policy: Policy,
    questions: VecDeque<Question>,
    asked: u64,
    /// How often the person said stop.
    stops: u64,
    /// Why the file could not be used. Every page that comes is told.
    problem: Option<String>,
    /// Why the file could not be read, if it could not. It is somebody's, so nothing is written over it until the
    /// person resets.
    damaged: Option<String>,
    /// The kinds that a tool of the assistant needs. Only those are worth a line in the menu.
    serves: BTreeSet<Kind>,
}

impl State {
    /// Everything a page shows: the level of every kind, a line for each kind that a tool needs with the levels it can
    /// be set to, the answers that are kept with the words for them, and what is wrong with the file. A page keeps no
    /// list of its own.
    fn message(&self) -> Arc<str> {
        let level = |kind| self.policy.level(kind);
        let grants: BTreeMap<_, _> = Kind::ALL.into_iter().map(|kind| (kind.name(), level(kind))).collect();
        let line = |kind: &Kind| {
            let (now, title) = (level(*kind), kind.title());
            json!({"kind": kind, "title": title, "level": now, "levels": kind.choices(now)})
        };
        let kinds: Vec<Value> = self.serves.iter().map(line).collect();
        let kept = |r: &Remembered| {
            let text = r.operation.phrase(&r.resource);
            json!({"operation": r.operation, "resource": r.resource, "allow": r.allow, "text": text})
        };
        let remembered: Vec<Value> = self.policy.remembered.iter().map(kept).collect();
        let message = json!({
            "type": "permissions",
            "grants": grants,
            "kinds": kinds,
            "remembered": remembered,
            "damaged": self.damaged,
        });
        message.to_string().into()
    }
}

/// The policy, and the questions that are open because of it.
pub struct Authority {
    hub: Arc<Hub>,
    file: Option<PathBuf>,
    state: Mutex<State>,
    changes: watch::Sender<u64>,
    /// How long a question waits for its answer.
    patience: Duration,
    /// Words count as an answer only this long after the question appeared. Dictated words arrive late and may be older
    /// than the question.
    settled: Duration,
    /// For timers, which outlive a call.
    own: Weak<Authority>,
}

const SETTLED: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(60);

impl Authority {
    /// Without a file nothing is kept. A file that cannot be understood grants nothing more than the default, and stays
    /// as it is until the person resets the permissions.
    pub fn open(file: Option<PathBuf>, hub: Arc<Hub>) -> Arc<Self> {
        Self::patient(file, hub, PATIENCE, SETTLED)
    }

    /// One that takes words as an answer at once, for tests that cannot wait.
    #[cfg(test)]
    pub fn quick(hub: Arc<Hub>) -> Arc<Self> {
        Self::patient(None, hub, PATIENCE, Duration::ZERO)
    }

    fn patient(file: Option<PathBuf>, hub: Arc<Hub>, patience: Duration, settled: Duration) -> Arc<Self> {
        let (policy, damaged) = match file.as_deref().map(read) {
            None | Some(Ok(None)) => (Policy::default(), None),
            Some(Ok(Some(policy))) => (policy, None),
            Some(Err(error)) => (Policy::default(), Some(format!("{error:#}"))),
        };
        let problem = damaged.as_ref().map(|error| {
            format!(
                "The permissions could not be read, so only painting is allowed and nothing is saved. Say \u{201c}reset permissions\u{201d} to start afresh. ({error})"
            )
        });
        let (questions, serves) = (VecDeque::new(), BTreeSet::new());
        let state = Mutex::new(State { policy, questions, asked: 0, stops: 0, problem, damaged, serves });
        let changes = watch::channel(0).0;
        Arc::new_cyclic(|own| Self { hub, file, state, changes, patience, settled, own: own.clone() })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Says which kinds the assistant has a tool for. Without a tool a grant would be for nothing that exists, so the
    /// menu has no line for it.
    pub fn serves(&self, kinds: impl IntoIterator<Item = Kind>) {
        let mut state = self.state();
        state.serves = kinds.into_iter().collect();
        self.hub.tell(serde_json::from_str(&state.message()).expect("it was written as JSON"));
    }

    /// The one decision. `resource` is what the operation is done to, exactly as a remembered answer names it.
    pub fn authorize(&self, operation: Operation, resource: &str) -> Decision {
        self.state().policy.authorize(operation, resource)
    }

    /// Whether a tool for this may be offered at all: its kind is not switched off.
    pub fn offers(&self, operation: Operation) -> bool {
        operation.kind().is_none_or(|kind| self.state().policy.level(kind) != Decision::Deny)
    }

    /// Puts the question to the person, for this one call. Without a question to put, the verdict is `Policy` at once.
    /// No answer in time is a no.
    #[cfg(test)]
    pub fn ask(&self, operation: Operation, resource: &str) -> oneshot::Receiver<Verdict> {
        self.ask_since(self.stops(), operation, resource)
    }

    /// The same, for a call that came when the person had said stop `stops` times. A stop since then is found here,
    /// together with putting the question, so none can fall between the two: the call is stopped and nothing is shown.
    pub fn ask_since(&self, stops: u64, operation: Operation, resource: &str) -> oneshot::Receiver<Verdict> {
        let (waiting, answered) = oneshot::channel();
        // Read before the lock is taken: it looks at the files of the library.
        let called = (operation == Operation::OpenCanvas).then(|| opening(&self.hub, resource)).flatten();
        let mut state = self.state();
        if state.stops != stops {
            let _ = waiting.send(Verdict::Stopped);
            return answered;
        }
        if state.policy.authorize(operation, resource) != Decision::Ask {
            let _ = waiting.send(Verdict::Policy);
            return answered;
        }
        state.asked += 1;
        let (id, resource) = (state.asked, resource.to_owned());
        state.questions.push_back(Question { id, operation, resource, since: None, waiting, called });
        self.advance(&mut state);
        answered
    }

    /// Shows the first question that still is one. Those before it that nobody waits for, or that the policy has
    /// decided meanwhile, leave.
    fn advance(&self, state: &mut State) {
        while let Some(first) = state.questions.front_mut() {
            let open = state.policy.authorize(first.operation, &first.resource) == Decision::Ask;
            if !open || first.waiting.is_closed() {
                let question = state.questions.pop_front().expect("it is there");
                self.resolve(question, Verdict::Policy);
                continue;
            }
            if first.since.is_none() {
                first.since = Some(Instant::now());
                self.hub.tell(first.message());
                let (id, patience, own) = (first.id, self.patience, self.own.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(patience).await;
                    if let Some(authority) = own.upgrade() {
                        authority.answer(id, Answer::No);
                    }
                });
            }
            return;
        }
    }

    fn resolve(&self, question: Question, verdict: Verdict) {
        if question.since.is_some() {
            self.hub.tell(json!({"type": "ask", "id": question.id, "done": true}));
        }
        let _ = question.waiting.send(verdict);
    }

    /// Answers the question that is shown, if it is this one and somebody still waits for the answer. Returns whether
    /// it did. An answer that comes after the asker has let go is not remembered either.
    fn answer(&self, id: u64, answer: Answer) -> bool {
        self.answer_at(id, answer, Instant::now())
    }

    /// Whatever comes when the question has been shown for as long as it may wait is a no, also when the timer that
    /// ends the question has not come round to it yet.
    fn answer_at(&self, id: u64, answer: Answer, now: Instant) -> bool {
        let mut state = self.state();
        let Some(since) = state.questions.front().filter(|first| first.id == id).and_then(|first| first.since) else {
            return false;
        };
        let answer = if now.duration_since(since) >= self.patience { Answer::No } else { answer };
        let question = state.questions.pop_front().expect("it is there");
        let waited_for = !question.waiting.is_closed();
        // A yes to a standing instruction is for that one time, and the line is not written down here as well.
        let once = question.operation == Operation::Instruct && answer.allows();
        if waited_for && answer.is_kept() && !once {
            state.policy.forget(question.operation, &question.resource);
            let kept = Remembered {
                operation: question.operation,
                resource: question.resource.clone(),
                allow: answer.allows(),
            };
            state.policy.remembered.push(kept);
            self.changed(&mut state);
        }
        self.resolve(question, if answer.allows() { Verdict::Yes } else { Verdict::No });
        self.advance(&mut state);
        waited_for
    }

    /// What these words came to. `speaking` is whether the canvas is saying something, which a microphone may hear.
    /// `question` is the question that was shown when the words began, as whoever sends them says. Words answer that
    /// one and no other: those that began before the question appeared, or under an earlier one, are about something
    /// else, however late they arrive.
    pub fn hears(&self, text: &str, speaking: bool, question: Option<u64>) -> Heard {
        self.hears_at(text, speaking, question, Instant::now())
    }

    fn hears_at(&self, text: &str, speaking: bool, question: Option<u64>, now: Instant) -> Heard {
        if self.state().damaged.is_some() && is_reset(text) {
            if speaking {
                // It writes over a file, so the canvas's own voice must not be what says it.
                return self.unsure();
            }
            self.reset();
            return Heard::Taken;
        }
        let Some(answer) = Answer::said(text) else { return Heard::Other };
        let shown =
            |first: &Question| first.since.filter(|since| now.duration_since(*since) >= self.settled).map(|_| first.id);
        let Some(id) = self.state().questions.front().and_then(shown) else { return Heard::Other };
        if question != Some(id) {
            return Heard::Other;
        }
        if speaking && answer.allows() {
            return self.unsure();
        }
        // A no is safe from whoever it comes, but what the canvas said itself is not kept as the person's wish.
        let answer = if speaking { Answer::No } else { answer };
        if self.answer(id, answer) { Heard::Taken } else { Heard::Other }
    }

    fn unsure(&self) -> Heard {
        let text = "That was not counted while the canvas was speaking. Say it again, or press a key.";
        self.hub.tell(json!({"type": "problem", "text": text}));
        Heard::Unsure
    }

    /// Takes back the questions that nobody waits for any more: whoever asked has dropped what `ask` gave it, because
    /// the assistant gave up or is gone. Nothing is remembered.
    pub fn withdraw(&self) {
        let mut state = self.state();
        let (open, gone): (VecDeque<_>, VecDeque<_>) =
            std::mem::take(&mut state.questions).into_iter().partition(|question| !question.waiting.is_closed());
        state.questions = open;
        gone.into_iter().for_each(|question| self.resolve(question, Verdict::Policy));
        self.advance(&mut state);
    }

    /// The person said stop. Every question is over at once, before an answer that is on its way can count.
    pub fn stop(&self) {
        let mut state = self.state();
        state.stops += 1;
        let questions = std::mem::take(&mut state.questions);
        questions.into_iter().for_each(|question| self.resolve(question, Verdict::Stopped));
    }

    /// How often the person said stop. A yes that was given before the last of them is for nothing, also when it
    /// had already left its question: whoever carries a call out compares this with what it was when the call came.
    pub fn stops(&self) -> u64 {
        self.state().stops
    }

    /// Back to what is allowed out of the box, and that is written over whatever the file held.
    pub fn reset(&self) {
        let mut state = self.state();
        (state.policy, state.damaged, state.problem) = (Policy::default(), None, None);
        self.changed(&mut state);
        self.advance(&mut state);
    }

    /// Sets the level of a kind, as the person does.
    pub fn set(&self, kind: Kind, level: Decision) {
        let mut state = self.state();
        if state.policy.level(kind) != level {
            state.policy.grants.insert(kind.name().into(), level);
            self.changed(&mut state);
            self.advance(&mut state);
        }
    }

    /// Takes back an answer that was kept.
    pub fn forget(&self, operation: Operation, resource: &str) {
        let mut state = self.state();
        if state.policy.forget(operation, resource) {
            self.changed(&mut state);
        }
    }

    /// What a page asks for. A page shows only what the server tells it, and decides nothing.
    pub fn request(&self, request: Request) {
        match request {
            Request::Answer { id, answer } => {
                self.answer(id, Answer::sent(&answer));
            }
            Request::Grant { kind, level } => self.set(kind, level),
            Request::Forget { operation, resource } => self.forget(operation, &resource),
            Request::Reset => self.reset(),
        }
    }

    /// For a page that has just come, or that has fallen behind: the policy, the question that is shown and no other,
    /// and what is wrong with the file.
    pub fn greeting(&self) -> Vec<Arc<str>> {
        let state = self.state();
        let mut messages = vec![state.message(), json!({"type": "ask", "done": true}).to_string().into()];
        let shown = state.questions.front().filter(|first| first.since.is_some());
        messages.extend(shown.map(|first| first.message().to_string().into()));
        messages.extend(state.problem.iter().map(|text| json!({"type": "problem", "text": text}).to_string().into()));
        messages
    }

    /// Counts up whenever the policy changes.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Tells everyone, and saves. Not over a file that could not be read. What goes wrong is also kept for the pages
    /// that come later, because at the start there is none yet.
    fn changed(&self, state: &mut State) {
        self.hub.tell(serde_json::from_str(&state.message()).expect("it was written as JSON"));
        if let Some(file) = self.file.as_ref().filter(|_| state.damaged.is_none()) {
            state.problem = save(file, &state.policy).err().map(|error| {
                format!("The permissions could not be saved, so they last only until the canvas ends: {error:#}")
            });
            if let Some(text) = &state.problem {
                self.hub.tell(json!({"type": "problem", "text": text}));
            }
        }
        self.changes.send_modify(|count| *count += 1);
    }
}

/// The only words that reset, and only as all that is said.
fn is_reset(text: &str) -> bool {
    let words: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    words == ["reset", "permissions"]
}

/// Where the policy is kept for a canvas that is kept at `canvas`: with the person's settings, never beside a drawing.
/// Nowhere if the canvas saves nothing. `config` is where programs keep settings for this person.
pub fn place(canvas: Option<&Path>, config: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {
    let (Some(canvas), Some(config)) = (canvas, config) else { return Ok(None) };
    let file = config.join("gruve/canvas-permissions.json");
    let whole = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let with_partial = |path: &Path| {
        let mut partial = whole(path).into_os_string();
        partial.push(".partial");
        [whole(path), partial.into()]
    };
    if with_partial(canvas).iter().any(|path| with_partial(&file).contains(path)) {
        bail!("{} is where the permissions are kept, so the canvas cannot be kept there", canvas.display());
    }
    Ok(Some(file))
}

/// `KIND=LEVEL`, as `--grant` takes it. Here a wrong word is a mistake to point out, not something to read as a no.
pub fn grant(text: &str) -> anyhow::Result<(Kind, Decision)> {
    let (kind, level) = text.split_once('=').context("--grant needs KIND=LEVEL, such as canvases=ask")?;
    let kinds = Kind::ALL.map(Kind::name).join(", ");
    let kind = Kind::ALL.into_iter().find(|k| k.name() == kind).with_context(|| format!("the kinds are {kinds}"))?;
    let level = match level {
        "allow" => Decision::Allow,
        "ask" => Decision::Ask,
        "deny" => Decision::Deny,
        _ => bail!("a level is allow, ask or deny"),
    };
    Ok((kind, level))
}

/// `None` if there is no file yet.
fn read(path: &Path) -> anyhow::Result<Option<Policy>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let policy: Policy = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    if policy.version != 1 {
        bail!("{} is of version {}, which this canvas does not know", path.display(), policy.version);
    }
    Ok(Some(policy))
}

/// Written beside and then renamed, so that there is never half a policy. Beside under a name of this process, because
/// another canvas may be saving the same file: the later one wins, and neither writes into what the other renames.
fn save(path: &Path, policy: &Policy) -> anyhow::Result<()> {
    let write = || {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut partial = path.as_os_str().to_owned();
        partial.push(format!(".{}.partial", std::process::id()));
        let mut file = File::options().create(true).truncate(true).write(true).mode(0o600).open(&partial)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        file.write_all(serde_json::to_string(policy)?.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&partial, path)
    };
    write().with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use tokio::sync::broadcast::Receiver;
    use tokio::sync::oneshot::error::TryRecvError;

    use super::*;

    fn fresh() -> (Arc<Authority>, Receiver<Arc<str>>) {
        authority_with(None, PATIENCE)
    }

    fn authority_with(file: Option<PathBuf>, patience: Duration) -> (Arc<Authority>, Receiver<Arc<str>>) {
        let hub = Arc::new(Hub::open(None).unwrap());
        let viewport = hub.watch().1;
        (Authority::patient(file, hub, patience, SETTLED), viewport)
    }

    fn told(viewport: &mut Receiver<Arc<str>>) -> Vec<Value> {
        std::iter::from_fn(|| viewport.try_recv().ok()).map(|message| serde_json::from_str(&message).unwrap()).collect()
    }

    /// A place for a file that no other test uses.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-permissions-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("canvas-permissions.json")
    }

    /// The question that is open, which is what a page names with words that began under it.
    fn open(authority: &Authority) -> Option<u64> {
        authority.state().questions.front().map(|first| first.id)
    }

    fn yes(text: &str, authority: &Authority, now: Instant) -> bool {
        authority.hears_at(text, false, open(authority), now) == Heard::Taken
    }

    /// As if the question had been there for a while.
    fn later() -> Instant {
        Instant::now() + SETTLED
    }

    #[test]
    fn out_of_the_box_the_assistant_looks_and_paints_and_nothing_else() {
        let policy = Policy::default();
        for operation in Operation::ALL {
            let expected = match operation {
                Operation::Look | Operation::Paint => Decision::Allow,
                // Never allowed and never switched off: the person is asked about every line.
                Operation::Instruct => Decision::Ask,
                // A picture shows more than the words do, so the person is asked.
                Operation::Picture => Decision::Ask,
                // A picture for the person is asked about, and never made without a yes.
                Operation::Export => Decision::Ask,
                _ => Decision::Deny,
            };
            for resource in ["", "budget", "https://example.com/", "rm -rf /"] {
                assert_eq!(policy.authorize(operation, resource), expected, "{operation:?} {resource}");
            }
        }
    }

    #[test]
    fn denying_wins_over_everything_that_was_remembered() {
        let mut policy = Policy::default();
        let read = |policy: &Policy, resource| policy.authorize(Operation::ReadCanvas, resource);
        let kept =
            |resource: &str, allow| Remembered { operation: Operation::ReadCanvas, resource: resource.into(), allow };
        policy.remembered.extend([kept("budget", true), kept("diary", false)]);
        // The kind is off: a yes from before does not count.
        assert_eq!(read(&policy, "budget"), Decision::Deny);
        policy.grants.insert("canvases".into(), Decision::Ask);
        assert_eq!(read(&policy, "budget"), Decision::Allow);
        assert_eq!(read(&policy, "diary"), Decision::Deny);
        // Only exactly what was answered: nothing that merely looks alike.
        for other in ["Budget", "budget ", "budget/2", ""] {
            assert_eq!(read(&policy, other), Decision::Ask, "{other}");
        }
        // And only for its own kind, and for the very operation: reading is not opening.
        policy.grants.insert("external".into(), Decision::Ask);
        assert_eq!(policy.authorize(Operation::Fetch, "budget"), Decision::Ask);
        assert_eq!(policy.authorize(Operation::OpenCanvas, "budget"), Decision::Ask);
        assert_eq!(policy.authorize(Operation::OpenCanvas, "diary"), Decision::Ask);
        // A yes and a no for the same thing are a no, in either order.
        for answers in [[true, false], [false, true]] {
            let mut twice = Policy::default();
            twice.grants.insert("canvases".into(), Decision::Ask);
            twice.remembered.extend(answers.map(|allow| kept("plan", allow)));
            assert_eq!(read(&twice, "plan"), Decision::Deny, "{answers:?}");
        }
        // What is too long to be shown whole is never asked about.
        let long = "x".repeat(LONGEST + 1);
        assert_eq!(read(&policy, &long[1..]), Decision::Ask);
        assert_eq!(read(&policy, &long), Decision::Deny);
        // The kind is on: a no for one resource still stands.
        policy.grants.insert("canvases".into(), Decision::Allow);
        assert_eq!(read(&policy, "diary"), Decision::Deny);
        assert_eq!(read(&policy, "anything"), Decision::Allow);
        // Looking has no switch.
        policy.grants.clear();
        assert_eq!(policy.authorize(Operation::Look, ""), Decision::Allow);
        assert_eq!(policy.authorize(Operation::Paint, ""), Decision::Deny);
    }

    #[test]
    fn a_standing_instruction_is_asked_about_every_time_and_no_grant_allows_it() {
        let grants = Kind::ALL.into_iter().map(|kind| (kind.name().to_owned(), Decision::Allow)).collect();
        let mut policy = Policy { grants, ..Policy::default() };
        let line = "Use blue for risks.";
        assert_eq!(policy.authorize(Operation::Instruct, line), Decision::Ask);
        // A yes that was kept does not let the same line in again unasked, and a no that was kept refuses it.
        let kept = |allow| Remembered { operation: Operation::Instruct, resource: line.into(), allow };
        policy.remembered.push(kept(true));
        assert_eq!(policy.authorize(Operation::Instruct, line), Decision::Ask);
        policy.remembered.push(kept(false));
        assert_eq!(policy.authorize(Operation::Instruct, line), Decision::Deny);
        assert_eq!(policy.authorize(Operation::Instruct, "Use green for wins."), Decision::Ask);
        // What cannot be read whole in the question is not asked about.
        assert_eq!(policy.authorize(Operation::Instruct, &"x".repeat(LONGEST + 1)), Decision::Deny);
        assert_eq!(
            Operation::Instruct.question(line),
            "May the assistant always keep in mind \u{201c}Use blue for risks.\u{201d}?"
        );
    }

    #[tokio::test]
    async fn an_always_to_a_standing_instruction_is_a_yes_for_once_and_writes_nothing_down() {
        let (authority, mut viewport) = fresh();
        let mut kept = authority.ask(Operation::Instruct, "Use blue for risks.");
        told(&mut viewport);
        authority.request(Request::Answer { id: 1, answer: "always".into() });
        assert_eq!(kept.try_recv(), Ok(Verdict::Yes));
        assert!(authority.state().policy.remembered.is_empty());
        // A never is kept, so that line is not asked about again.
        let mut refused = authority.ask(Operation::Instruct, "Use green for wins.");
        told(&mut viewport);
        authority.request(Request::Answer { id: 2, answer: "never".into() });
        assert_eq!(refused.try_recv(), Ok(Verdict::No));
        assert_eq!(authority.authorize(Operation::Instruct, "Use green for wins."), Decision::Deny);
    }

    #[test]
    fn a_kind_that_a_file_from_before_it_existed_does_not_mention_is_at_its_level_out_of_the_box() {
        let file = scratch("before-export");
        let old = r#"{"version":1,"grants":{"paint":"allow","canvases":"ask","external":"deny","shell":"deny","messages":"deny"}}"#;
        std::fs::write(&file, old).unwrap();
        let (authority, _viewport) = authority_with(Some(file.clone()), PATIENCE);
        // The file is read as it is, with nothing wrong with it, and what it says holds.
        let greeting: Value = serde_json::from_str(&authority.greeting()[0]).unwrap();
        assert_eq!(greeting["damaged"], Value::Null);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Deny);
        // The new kind is asked about, not denied: its tool is offered, and the page shows that level.
        assert_eq!(authority.authorize(Operation::Export, "the clipboard"), Decision::Ask);
        assert!(authority.offers(Operation::Export));
        assert_eq!(greeting["grants"]["export"], "ask");
        // So is a picture for the assistant, which the file does not name either.
        assert_eq!(authority.authorize(Operation::Picture, ""), Decision::Ask);
        assert!(authority.offers(Operation::Picture));
        assert_eq!(greeting["grants"]["pictures"], "ask");
        authority.serves([Kind::Export]);
        let line: Value = serde_json::from_str(&authority.greeting()[0]).unwrap();
        assert_eq!(line["kinds"][0]["kind"], "export");
        assert_eq!(line["kinds"][0]["level"], "ask");
        // Setting it is kept beside what the file already said.
        authority.set(Kind::Export, Decision::Deny);
        assert_eq!(authority.authorize(Operation::Export, "the clipboard"), Decision::Deny);
        let kept: Policy = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((kept.level(Kind::Export), kept.level(Kind::Canvases)), (Decision::Deny, Decision::Ask));
    }

    #[test]
    fn a_file_that_is_wrong_grants_nothing() {
        // A level that is not known is a no, a kind that is missing is a no or at most a question, and a kind that is
        // not known means nothing.
        let policy: Policy =
            serde_json::from_str(r#"{"version":1,"grants":{"canvases":"yes","everything":"allow"}}"#).unwrap();
        let granted = |operation: &Operation| !matches!(operation, Operation::Look | Operation::Instruct);
        for operation in Operation::ALL.into_iter().filter(granted) {
            // What asks out of the box still asks when the file does not name it, and is never allowed by that.
            let asks = [Operation::Picture, Operation::Export].contains(&operation);
            let expected = if asks { Decision::Ask } else { Decision::Deny };
            assert_eq!(policy.authorize(operation, "x"), expected, "{operation:?}");
        }
        // Asking is not granting.
        assert_eq!(policy.authorize(Operation::Instruct, "x"), Decision::Ask);
        let files = [
            ("broken", "{"),
            ("newer", r#"{"version":2,"grants":{"shell":"allow"}}"#),
            // A kind that is there twice, in either order, and an answer for something that is not known.
            ("twice", r#"{"version":1,"grants":{"shell":"deny","shell":"allow"}}"#),
            ("again", r#"{"version":1,"grants":{"shell":"allow","shell":"deny"}}"#),
            // A level is a word, and nothing else that could be read as one.
            ("level", r#"{"version":1,"grants":{"shell":{"allow":null}}}"#),
            (
                "unknown",
                r#"{"version":1,"grants":{"shell":"ask"},"remembered":[{"operation":"all","resource":"ls","allow":true}]}"#,
            ),
            (
                "older",
                r#"{"version":1,"grants":{"shell":"ask"},"remembered":[{"kind":"shell","resource":"ls","allow":true}]}"#,
            ),
        ];
        for (name, broken) in files {
            let file = scratch(name);
            std::fs::write(&file, broken).unwrap();
            let (authority, _viewport) = authority_with(Some(file.clone()), PATIENCE);
            assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Deny, "{name}");
            assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Allow);
            let problems = |authority: &Authority| {
                let greeting = authority.greeting();
                greeting.iter().filter(|m| serde_json::from_str::<Value>(m).unwrap()["type"] == "problem").count()
            };
            assert_eq!(problems(&authority), 1, "{name}");
            // It is somebody's file. Whatever is changed now holds, but is not written over it.
            authority.set(Kind::Canvases, Decision::Ask);
            assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
            assert_eq!(authority.hears("yes", false, None), Heard::Other);
            assert_eq!(authority.hears("please reset my permissions", false, None), Heard::Other);
            // Not from the canvas's own voice: nothing is written over, and what was set stays.
            assert_eq!(authority.hears("reset permissions", true, None), Heard::Unsure);
            assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), broken, "{name}");
            // Until the person resets: then it is the default again, and that is kept.
            assert_eq!(authority.hears("Reset permissions.", false, None), Heard::Taken);
            assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Deny);
            assert_eq!(problems(&authority), 0);
            let kept: Policy = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(kept, Policy::default());
            // Only then do these words belong to the assistant again.
            assert_eq!(authority.hears("reset permissions", false, None), Heard::Other);
        }
    }

    #[test]
    fn a_page_can_reset_and_a_policy_that_cannot_be_saved_is_told_to_every_page() {
        // Something is in the way of what is written first and then renamed.
        let file = scratch("unsaved");
        let partial = format!("canvas-permissions.json.{}.partial", std::process::id());
        std::fs::create_dir(file.with_file_name(partial)).unwrap();
        let (authority, _viewport) = authority_with(Some(file), PATIENCE);
        authority.set(Kind::Paint, Decision::Deny);
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Deny);
        let greeting =
            authority.greeting().iter().map(|m| serde_json::from_str::<Value>(m).unwrap()).collect::<Vec<_>>();
        let problem = greeting.iter().find(|message| message["type"] == "problem").expect("nobody would know");
        assert!(problem["text"].as_str().unwrap().contains("could not be saved"), "{problem}");
        authority.request(Request::Reset);
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Allow);
    }

    #[test]
    fn the_policy_is_kept_with_the_settings_and_never_where_the_canvas_is() {
        let config = || Some(PathBuf::from("/settings"));
        let file = PathBuf::from("/settings/gruve/canvas-permissions.json");
        assert_eq!(place(Some(Path::new("/drawings/canvas.json")), config()).unwrap(), Some(file.clone()));
        // A canvas that saves nothing keeps no policy either.
        assert_eq!(place(None, config()).unwrap(), None);
        assert_eq!(place(Some(Path::new("/drawings/canvas.json")), None).unwrap(), None);
        // Each of the two is written beside itself first, and none of the four names may be the same.
        for canvas in ["canvas-permissions.json", "canvas-permissions.json.partial"] {
            assert!(place(Some(&Path::new("/settings/gruve").join(canvas)), config()).is_err(), "{canvas}");
        }
        assert!(place(Some(&file), config()).is_err());
    }

    #[test]
    fn what_the_person_sets_is_kept_in_the_file() {
        let file = scratch("kept");
        let (authority, _viewport) = authority_with(Some(file.clone()), PATIENCE);
        assert!(!file.exists());
        authority.set(Kind::Canvases, Decision::Ask);
        let (again, _viewport) = authority_with(Some(file.clone()), PATIENCE);
        assert_eq!(again.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        assert_eq!(again.authorize(Operation::Fetch, "budget"), Decision::Deny);
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        // Without a file nothing is written anywhere.
        let (nowhere, _viewport) = fresh();
        nowhere.set(Kind::Canvases, Decision::Allow);
        assert_eq!(nowhere.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
    }

    #[test]
    fn only_words_that_are_an_answer_and_nothing_else_count() {
        for (text, answer) in [
            ("Yes.", Answer::Once),
            ("okay", Answer::Once),
            ("Go ahead, please!", Answer::Once),
            ("Always.", Answer::Always),
            ("always allow it", Answer::Always),
            ("No.", Answer::No),
            ("Don't.", Answer::No),
            ("never", Answer::Never),
        ] {
            assert_eq!(Answer::said(text), Some(answer), "{text}");
        }
        for text in ["yes and make it red", "no more cards", "I said yes", "always use blue", "", "please", "yeah no"] {
            assert_eq!(Answer::said(text), None, "{text}");
        }
        // The words that act at once without the assistant are theirs, also under a question: none of them answers it.
        for text in [
            "home",
            "laser",
            "laser off",
            "numbers",
            "no numbers",
            "hide the numbers",
            "use sol",
            "switch to opus",
            "think harder",
            "fast mode",
            "fast mode off",
            "which model",
            "settings",
        ] {
            assert_eq!(Answer::said(text), None, "{text}");
        }
        // A page that sends anything but the four words has said no.
        for word in ["yes", "allow", "", "Once", "always "] {
            assert_eq!(Answer::sent(word), Answer::No, "{word}");
        }
    }

    #[tokio::test]
    async fn a_question_is_shown_and_an_answer_for_once_is_not_remembered() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Canvases, Decision::Ask);
        told(&mut viewport);
        let mut answered = authority.ask(Operation::ReadCanvas, "budget");
        let ask = told(&mut viewport);
        let question =
            json!({"type": "ask", "id": 1, "kind": "canvases", "text": "May the assistant read the canvas “budget”?"});
        assert_eq!(ask, std::slice::from_ref(&question));
        // A page that comes now sees it as well.
        assert!(authority.greeting().iter().any(|message| serde_json::from_str::<Value>(message).unwrap() == question));
        assert_eq!(answered.try_recv(), Err(TryRecvError::Empty));

        authority.request(Request::Answer { id: 1, answer: "once".into() });
        assert_eq!(answered.await, Ok(Verdict::Yes));
        assert_eq!(told(&mut viewport), [json!({"type": "ask", "id": 1, "done": true})]);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        assert_eq!(authority.greeting().len(), 2);
    }

    #[tokio::test]
    async fn an_answer_for_good_is_remembered_and_can_be_taken_back() {
        let file = scratch("remembered");
        let (authority, mut viewport) = authority_with(Some(file.clone()), PATIENCE);
        authority.set(Kind::Canvases, Decision::Ask);
        let yes = authority.ask(Operation::ReadCanvas, "budget");
        authority.request(Request::Answer { id: 1, answer: "always".into() });
        let no = authority.ask(Operation::OpenCanvas, "diary");
        authority.request(Request::Answer { id: 2, answer: "never".into() });
        assert_eq!((yes.await, no.await), (Ok(Verdict::Yes), Ok(Verdict::No)));
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
        assert_eq!(authority.authorize(Operation::OpenCanvas, "diary"), Decision::Deny);
        // The answer was for that operation and no other: a yes to reading is none to opening.
        assert_eq!(authority.authorize(Operation::OpenCanvas, "budget"), Decision::Ask);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "diary"), Decision::Ask);
        // Asking again needs no question: the policy says it.
        told(&mut viewport);
        assert_eq!(authority.ask(Operation::ReadCanvas, "budget").await, Ok(Verdict::Policy));
        assert_eq!(authority.ask(Operation::OpenCanvas, "diary").await, Ok(Verdict::Policy));
        assert!(told(&mut viewport).is_empty());

        let (again, _viewport) = authority_with(Some(file), PATIENCE);
        assert_eq!(again.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
        assert_eq!(again.authorize(Operation::OpenCanvas, "diary"), Decision::Deny);

        authority.request(Request::Forget { operation: Operation::OpenCanvas, resource: "budget".into() });
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
        authority.request(Request::Forget { operation: Operation::ReadCanvas, resource: "budget".into() });
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        let permissions = told(&mut viewport).pop().unwrap();
        assert_eq!(permissions["type"], "permissions");
        assert_eq!(permissions["grants"]["canvases"], "ask");
        assert_eq!(
            permissions["remembered"],
            json!([{"operation": "open_canvas", "resource": "diary", "allow": false, "text": "open the canvas \u{201c}diary\u{201d}"}])
        );
    }

    #[test]
    fn a_page_is_told_a_line_for_each_kind_that_a_tool_needs_and_for_no_other() {
        let file = scratch("menu");
        std::fs::write(&file, "{").unwrap();
        let (authority, mut viewport) = authority_with(Some(file), PATIENCE);
        let menu = |authority: &Authority| serde_json::from_str::<Value>(&authority.greeting()[0]).unwrap();
        // Before the assistant has said what it can do, there is nothing to grant.
        assert_eq!(menu(&authority)["kinds"], json!([]));
        authority.serves([Kind::Shell, Kind::Paint, Kind::Paint]);
        let all = ["ask", "allow", "deny"];
        let lines = json!([
            {"kind": "paint", "title": "Paint on this canvas", "level": "allow", "levels": all},
            // All of the shell is not offered. Whoever granted it at the start sees that it holds.
            {"kind": "shell", "title": "Run commands and use files", "level": "deny", "levels": ["ask", "deny"]},
        ]);
        assert_eq!(told(&mut viewport).pop().unwrap()["kinds"], lines);
        authority.set(Kind::Shell, Decision::Allow);
        assert_eq!(menu(&authority)["kinds"][1]["levels"], json!(all));
        assert_eq!(menu(&authority)["grants"]["messages"], "deny");
        // Why the file could not be used, until it is reset.
        assert!(menu(&authority)["damaged"].as_str().unwrap().contains("EOF"));
        authority.request(Request::Reset);
        assert_eq!(menu(&authority)["damaged"], Value::Null);
        assert_eq!(menu(&authority)["kinds"][1]["level"], "deny");

        // An answer that is kept comes with the words for it.
        authority.set(Kind::Paint, Decision::Ask);
        let mut policy = authority.state();
        policy.policy.remembered.push(Remembered { operation: Operation::Paint, resource: String::new(), allow: true });
        let menu: Value = serde_json::from_str(&policy.message()).unwrap();
        assert_eq!(menu["remembered"][0]["text"], "paint on the canvas");
    }

    #[tokio::test]
    async fn an_answer_that_is_no_answer_is_a_no() {
        let (authority, _viewport) = fresh();
        authority.set(Kind::Shell, Decision::Ask);
        let answered = authority.ask(Operation::Run, "ls");
        // Nothing but the question that is shown can be answered.
        authority.request(Request::Answer { id: 7, answer: "always".into() });
        authority.request(Request::Answer { id: 0, answer: "always".into() });
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        authority.request(Request::Answer { id: 1, answer: "yes".into() });
        assert_eq!(answered.await, Ok(Verdict::No));
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        // It is answered, and a second answer does nothing.
        authority.request(Request::Answer { id: 1, answer: "always".into() });
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
    }

    #[tokio::test]
    async fn without_an_answer_in_time_it_is_a_no() {
        let (authority, mut viewport) = authority_with(None, Duration::from_millis(30));
        authority.set(Kind::External, Decision::Ask);
        told(&mut viewport);
        let answered = authority.ask(Operation::Fetch, "https://example.com/");
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), answered).await.unwrap(), Ok(Verdict::No));
        assert_eq!(told(&mut viewport).last().unwrap(), &json!({"type": "ask", "id": 1, "done": true}));
        assert_eq!(authority.authorize(Operation::Fetch, "https://example.com/"), Decision::Ask);
    }

    #[tokio::test]
    async fn one_question_at_a_time_and_each_yes_is_for_one_call() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Shell, Decision::Ask);
        told(&mut viewport);
        // The same file, read and written, and read once more: three calls, three questions.
        let mut read = authority.ask(Operation::ReadFile, "notes");
        let mut write = authority.ask(Operation::WriteFile, "notes");
        let mut again = authority.ask(Operation::ReadFile, "notes");
        let first = told(&mut viewport);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["text"], "May the assistant read the file “notes”?");
        // The ones that wait cannot be answered before a person has seen them.
        authority.request(Request::Answer { id: 2, answer: "always".into() });
        assert_eq!(write.try_recv(), Err(TryRecvError::Empty));

        authority.request(Request::Answer { id: 1, answer: "once".into() });
        assert_eq!(read.try_recv(), Ok(Verdict::Yes));
        assert_eq!((write.try_recv(), again.try_recv()), (Err(TryRecvError::Empty), Err(TryRecvError::Empty)));
        let next = told(&mut viewport);
        assert_eq!(next[0], json!({"type": "ask", "id": 1, "done": true}));
        assert_eq!(
            (&next[1]["id"], &next[1]["text"]),
            (&json!(2), &json!("May the assistant write the file “notes”?"))
        );

        // "Always" for writing is not kept for reading, so the third call still has its question.
        authority.request(Request::Answer { id: 2, answer: "always".into() });
        assert_eq!(write.try_recv(), Ok(Verdict::Yes));
        assert_eq!(again.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(authority.authorize(Operation::ReadFile, "notes"), Decision::Ask);
        assert_eq!(told(&mut viewport).last().unwrap()["id"], 3);

        // A question stays as long as somebody waits for its answer, and leaves when nobody does.
        let unseen = authority.ask(Operation::Run, "ls");
        authority.withdraw();
        assert!(told(&mut viewport).is_empty());
        drop(again);
        authority.withdraw();
        let next = told(&mut viewport);
        assert_eq!(next[0], json!({"type": "ask", "id": 3, "done": true}));
        assert_eq!(next[1]["id"], 4);
        // An answer that comes when the asker has let go, but before anyone took the question back, counts for nothing.
        drop(unseen);
        authority.request(Request::Answer { id: 4, answer: "always".into() });
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        assert_eq!(told(&mut viewport), [json!({"type": "ask", "id": 4, "done": true})]);
        assert_eq!(authority.greeting().len(), 2);
    }

    #[tokio::test]
    async fn stop_ends_every_question_and_a_later_answer_does_nothing() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Shell, Decision::Ask);
        let (mut one, mut other) = (authority.ask(Operation::Run, "ls"), authority.ask(Operation::Run, "pwd"));
        told(&mut viewport);
        authority.stop();
        assert_eq!((one.try_recv(), other.try_recv()), (Ok(Verdict::Stopped), Ok(Verdict::Stopped)));
        assert_eq!(told(&mut viewport), [json!({"type": "ask", "id": 1, "done": true})]);
        authority.request(Request::Answer { id: 1, answer: "always".into() });
        authority.request(Request::Answer { id: 2, answer: "always".into() });
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        assert_eq!(authority.authorize(Operation::Run, "pwd"), Decision::Ask);
    }

    #[tokio::test]
    async fn a_question_for_a_call_from_before_a_stop_is_never_put() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Shell, Decision::Ask);
        told(&mut viewport);
        let before = authority.stops();
        authority.stop();
        let mut stopped = authority.ask_since(before, Operation::Run, "ls");
        assert_eq!(stopped.try_recv(), Ok(Verdict::Stopped));
        assert!(told(&mut viewport).is_empty());
        // There is nothing to answer, so nothing can be remembered for it.
        authority.request(Request::Answer { id: 1, answer: "always".into() });
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        // A call that comes after the stop is asked about as ever.
        let mut asked = authority.ask_since(authority.stops(), Operation::Run, "ls");
        assert_eq!(asked.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(told(&mut viewport).len(), 1);
    }

    #[tokio::test]
    async fn an_answer_past_the_minute_is_a_no_even_before_the_timer() {
        let (authority, _viewport) = fresh();
        authority.set(Kind::Shell, Decision::Ask);
        let (mut late, mut timely) = (authority.ask(Operation::Run, "ls"), authority.ask(Operation::Run, "pwd"));
        assert!(authority.answer_at(1, Answer::Always, Instant::now() + PATIENCE));
        assert_eq!(late.try_recv(), Ok(Verdict::No));
        assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Ask);
        assert!(authority.answer_at(2, Answer::Always, Instant::now() + PATIENCE / 2));
        assert_eq!(timely.try_recv(), Ok(Verdict::Yes));
        assert_eq!(authority.authorize(Operation::Run, "pwd"), Decision::Allow);
    }

    #[tokio::test]
    async fn switching_a_kind_off_answers_its_open_question() {
        let (authority, _viewport) = fresh();
        authority.set(Kind::Canvases, Decision::Ask);
        let answered = authority.ask(Operation::ReadCanvas, "budget");
        authority.request(Request::Grant { kind: Kind::Canvases, level: Decision::Deny });
        // Not with a yes or a no: whoever asked has to go by what the policy says now.
        assert_eq!(answered.await, Ok(Verdict::Policy));
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Deny);
        // And what is denied is never asked.
        assert_eq!(authority.ask(Operation::ReadCanvas, "budget").await, Ok(Verdict::Policy));
        assert_eq!(authority.ask(Operation::Run, "ls").await, Ok(Verdict::Policy));
        assert_eq!(authority.greeting().len(), 2);
    }

    #[tokio::test]
    async fn words_answer_only_a_question_that_has_been_there_for_a_moment() {
        let (authority, _viewport) = fresh();
        // Without a question, "yes" is for the assistant.
        assert!(!yes("yes", &authority, later()));
        authority.set(Kind::Paint, Decision::Ask);
        let mut answered = authority.ask(Operation::Paint, "");
        // Words that were on their way when it appeared may be about something else.
        assert_eq!(authority.hears("yes", false, Some(1)), Heard::Other);
        assert!(!yes("yes", &authority, Instant::now() + SETTLED - Duration::from_millis(1)));
        assert!(!yes("yes, and make it red", &authority, later()));
        assert_eq!(answered.try_recv(), Err(TryRecvError::Empty));
        assert!(yes("Yes.", &authority, later()));
        assert_eq!(answered.await, Ok(Verdict::Yes));
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Ask);

        let answered = authority.ask(Operation::Paint, "");
        assert!(yes("never", &authority, later()));
        assert_eq!(answered.await, Ok(Verdict::No));
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Deny);
    }

    #[tokio::test]
    async fn words_answer_only_the_question_that_was_shown_when_they_began() {
        let (authority, _viewport) = fresh();
        authority.set(Kind::Canvases, Decision::Ask);
        let mut first = authority.ask(Operation::ReadCanvas, "budget");
        let mut second = authority.ask(Operation::OpenCanvas, "plan");
        let heard = |text: &str, question| authority.hears_at(text, false, question, later());
        // Words that began with no question on the screen, or that do not say which, are for the assistant.
        assert_eq!(heard("yes", None), Heard::Other);
        // So are words for a question that is not there yet, or that waits behind the one that is shown.
        assert_eq!(heard("always", Some(2)), Heard::Other);
        assert_eq!(heard("never", Some(7)), Heard::Other);
        assert_eq!(first.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(heard("yes", Some(1)), Heard::Taken);
        assert_eq!(first.await, Ok(Verdict::Yes));
        // The next question is another one. A yes that began under the first is not a yes to it, and neither is a no.
        assert_eq!(heard("always", Some(1)), Heard::Other);
        assert_eq!(heard("no", Some(1)), Heard::Other);
        assert_eq!(second.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(authority.authorize(Operation::OpenCanvas, "plan"), Decision::Ask);
        assert_eq!(heard("no", Some(2)), Heard::Taken);
        assert_eq!(second.await, Ok(Verdict::No));
    }

    #[tokio::test]
    async fn while_the_canvas_speaks_a_no_counts_and_a_yes_does_not() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Paint, Decision::Ask);
        let mut answered = authority.ask(Operation::Paint, "");
        told(&mut viewport);
        // It may be the canvas's own voice. The words are kept from the assistant, and the person is told.
        for words in ["yes", "always"] {
            assert_eq!(authority.hears_at(words, true, Some(1), later()), Heard::Unsure);
            assert_eq!(told(&mut viewport)[0]["type"], "problem");
        }
        assert_eq!(answered.try_recv(), Err(TryRecvError::Empty));
        // Other words are for the assistant, as ever.
        assert_eq!(authority.hears_at("make it red", true, Some(1), later()), Heard::Other);
        // A no is safe whoever says it, but then "never" is not kept.
        assert_eq!(authority.hears_at("never", true, Some(1), later()), Heard::Taken);
        assert_eq!(answered.await, Ok(Verdict::No));
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Ask);
    }

    #[test]
    fn a_question_shows_all_of_what_it_is_about() {
        assert_eq!(Operation::Paint.question(""), "May the assistant paint on the canvas?");
        // Nothing is left out: what would not show has a mark in its place.
        assert_eq!(
            Operation::Run.question("ls\nrm x\u{1b}[2J\t"),
            "May the assistant run “ls⏎rm x\u{fffd}[2J\u{2423}”?"
        );
        // Nor does anything look like less than it is: other blanks and what takes no room are marked too.
        assert_eq!(
            Operation::ReadFile.question("a\u{a0}b\u{200b}c\u{202e}d  e"),
            "May the assistant read the file “a\u{2423}b\u{fffd}c\u{fffd}d  e”?"
        );
        let long = format!("git status {}; rm -rf x", " ".repeat(LONGEST - 22));
        assert!(Operation::Run.question(&long).ends_with("; rm -rf x”?"));
    }

    #[test]
    fn a_grant_at_the_start_must_be_spelled_right() {
        assert_eq!(grant("paint=ask").unwrap(), (Kind::Paint, Decision::Ask));
        assert_eq!(grant("shell=deny").unwrap(), (Kind::Shell, Decision::Deny));
        for wrong in ["paint", "paint=yes", "everything=allow", "=allow", "paint=Allow"] {
            assert!(grant(wrong).is_err(), "{wrong}");
        }
    }
}
