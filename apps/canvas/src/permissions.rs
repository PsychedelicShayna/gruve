//! What the assistant may do besides looking at this canvas, as the person has set it. Everything is decided here, on the
//! server: a page only shows the question and carries the answer back.
//!
//! Out of the box the assistant paints on this canvas and nothing else.

use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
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
    /// Messages to other agent sessions.
    Messages,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Paint, Kind::Canvases, Kind::External, Kind::Shell, Kind::Messages];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Paint => "paint",
            Kind::Canvases => "canvases",
            Kind::External => "external",
            Kind::Shell => "shell",
            Kind::Messages => "messages",
        }
    }
}

/// Something the assistant wants to do. A tool says which one a call is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code, reason = "the tools for most of these come later, each with the lane that owns it")]
pub enum Operation {
    /// Reading this canvas: its words, its geometry, a picture of it. That is in every prompt anyway, so no switch
    /// could keep it away.
    Look,
    Paint,
    ReadCanvas,
    OpenCanvas,
    Fetch,
    Run,
    ReadFile,
    WriteFile,
    Message,
}

impl Operation {
    #[allow(dead_code, reason = "for whoever lists them, such as the menu")]
    pub const ALL: [Operation; 9] = [
        Operation::Look,
        Operation::Paint,
        Operation::ReadCanvas,
        Operation::OpenCanvas,
        Operation::Fetch,
        Operation::Run,
        Operation::ReadFile,
        Operation::WriteFile,
        Operation::Message,
    ];

    /// The grant it takes. `None` is always allowed.
    pub fn kind(self) -> Option<Kind> {
        Some(match self {
            Operation::Look => return None,
            Operation::Paint => Kind::Paint,
            Operation::ReadCanvas | Operation::OpenCanvas => Kind::Canvases,
            Operation::Fetch => Kind::External,
            Operation::Run | Operation::ReadFile | Operation::WriteFile => Kind::Shell,
            Operation::Message => Kind::Messages,
        })
    }

    /// The question for the person. Only these words and the resource are in it, never anything the assistant wrote
    /// about why.
    fn question(self, resource: &str) -> String {
        let (all, one) = match self {
            Operation::Look => ("look at the canvas", "look at"),
            Operation::Paint => ("paint on the canvas", "paint on"),
            Operation::ReadCanvas => ("read another canvas", "read the canvas"),
            Operation::OpenCanvas => ("open another canvas", "open the canvas"),
            Operation::Fetch => ("fetch something from outside", "fetch"),
            Operation::Run => ("run a command", "run"),
            Operation::ReadFile => ("read a file", "read the file"),
            Operation::WriteFile => ("write a file", "write the file"),
            Operation::Message => ("send a message to another session", "send a message to"),
        };
        let resource = shown(resource);
        if resource.is_empty() {
            format!("May the assistant {all}?")
        } else {
            format!("May the assistant {one} \u{201c}{resource}\u{201d}?")
        }
    }
}

/// A resource as a person can read it in one line.
fn shown(resource: &str) -> String {
    let clean: String = resource.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.chars().count() <= LONGEST {
        return clean.to_owned();
    }
    clean.chars().take(LONGEST - 1).chain(['\u{2026}']).collect()
}

const LONGEST: usize = 60;

/// A level of the policy, and what `authorize` says. A word that is not known reads as `Deny`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Ask,
    #[serde(other)]
    Deny,
}

/// An answer that the person wanted kept, for exactly this resource.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Remembered {
    kind: String,
    resource: String,
    allow: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Policy {
    version: u32,
    /// By the name of the kind. One that is missing is denied, and one that is not known means nothing.
    grants: BTreeMap<String, Decision>,
    #[serde(default)]
    remembered: Vec<Remembered>,
}

impl Default for Policy {
    fn default() -> Self {
        let level = |kind| if kind == Kind::Paint { Decision::Allow } else { Decision::Deny };
        let grants = Kind::ALL.into_iter().map(|kind| (kind.name().to_owned(), level(kind))).collect();
        Self { version: 1, grants, remembered: vec![] }
    }
}

impl Policy {
    fn level(&self, kind: Kind) -> Decision {
        self.grants.get(kind.name()).copied().unwrap_or(Decision::Deny)
    }

    fn remembered(&self, kind: Kind, resource: &str) -> Option<bool> {
        let about = |r: &&Remembered| r.kind == kind.name() && r.resource == resource;
        self.remembered.iter().find(about).map(|r| r.allow)
    }

    /// Denying always wins: over what was remembered when the kind is off, and over the level when this very resource
    /// was refused for good.
    fn authorize(&self, operation: Operation, resource: &str) -> Decision {
        let Some(kind) = operation.kind() else { return Decision::Allow };
        match (self.level(kind), self.remembered(kind, resource)) {
            (Decision::Deny, _) | (_, Some(false)) => Decision::Deny,
            (Decision::Allow, _) | (_, Some(true)) => Decision::Allow,
            (Decision::Ask, None) => Decision::Ask,
        }
    }

    fn forget(&mut self, kind: Kind, resource: &str) -> bool {
        let before = self.remembered.len();
        self.remembered.retain(|r| r.kind != kind.name() || r.resource != resource);
        self.remembered.len() < before
    }

    fn message(&self) -> Arc<str> {
        let grants: BTreeMap<_, _> = Kind::ALL.into_iter().map(|kind| (kind.name(), self.level(kind))).collect();
        json!({"type": "permissions", "grants": grants, "remembered": self.remembered}).to_string().into()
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
        kind: Kind,
        resource: String,
    },
}

struct Question {
    id: u64,
    kind: Kind,
    operation: Operation,
    resource: String,
    /// Since when a person can see it. Only the first one is shown.
    since: Option<Instant>,
    waiting: Vec<oneshot::Sender<bool>>,
}

impl Question {
    fn message(&self) -> Value {
        let text = self.operation.question(&self.resource);
        json!({"type": "ask", "id": self.id, "kind": self.kind, "text": text})
    }
}

struct State {
    policy: Policy,
    questions: VecDeque<Question>,
    asked: u64,
    /// Why the file could not be used. Every page that comes is told.
    problem: Option<String>,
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
    /// as it is until the person changes something.
    pub fn open(file: Option<PathBuf>, hub: Arc<Hub>) -> Arc<Self> {
        Self::patient(file, hub, PATIENCE, SETTLED)
    }

    /// One that takes words as an answer at once, for tests that cannot wait.
    #[cfg(test)]
    pub fn quick(hub: Arc<Hub>) -> Arc<Self> {
        Self::patient(None, hub, PATIENCE, Duration::ZERO)
    }

    fn patient(file: Option<PathBuf>, hub: Arc<Hub>, patience: Duration, settled: Duration) -> Arc<Self> {
        let (policy, problem) = match file.as_deref().map(read) {
            None | Some(Ok(None)) => (Policy::default(), None),
            Some(Ok(Some(policy))) => (policy, None),
            Some(Err(error)) => {
                let problem = format!("The permissions could not be read, so only painting is allowed: {error:#}");
                (Policy::default(), Some(problem))
            }
        };
        let state = Mutex::new(State { policy, questions: VecDeque::new(), asked: 0, problem });
        let changes = watch::channel(0).0;
        Arc::new_cyclic(|own| Self { hub, file, state, changes, patience, settled, own: own.clone() })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The one decision. `resource` is what the operation is done to, exactly as a remembered answer names it.
    pub fn authorize(&self, operation: Operation, resource: &str) -> Decision {
        self.state().policy.authorize(operation, resource)
    }

    /// Whether a tool for this may be offered at all: its kind is not switched off.
    pub fn offers(&self, operation: Operation) -> bool {
        operation.kind().is_none_or(|kind| self.state().policy.level(kind) != Decision::Deny)
    }

    /// Puts the question to the person, unless the policy already has the answer. Resolves to whether it may be done
    /// this once. No answer in time is a no.
    pub fn ask(&self, operation: Operation, resource: &str) -> oneshot::Receiver<bool> {
        let (answer, answered) = oneshot::channel();
        let mut state = self.state();
        let decision = state.policy.authorize(operation, resource);
        let Some(kind) = operation.kind().filter(|_| decision == Decision::Ask) else {
            let _ = answer.send(decision == Decision::Allow);
            return answered;
        };
        match state.questions.iter_mut().find(|q| q.kind == kind && q.resource == resource) {
            Some(same) => same.waiting.push(answer),
            None => {
                state.asked += 1;
                let (id, resource) = (state.asked, resource.to_owned());
                state.questions.push_back(Question {
                    id,
                    kind,
                    operation,
                    resource,
                    since: None,
                    waiting: vec![answer],
                });
                self.advance(&mut state);
            }
        }
        answered
    }

    /// Shows the first question that still is one, and answers those before it that the policy has decided meanwhile.
    fn advance(&self, state: &mut State) {
        while let Some(first) = state.questions.front_mut() {
            let decision = state.policy.authorize(first.operation, &first.resource);
            if decision != Decision::Ask {
                let question = state.questions.pop_front().expect("it is there");
                self.resolve(question, decision == Decision::Allow);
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

    fn resolve(&self, question: Question, allow: bool) {
        if question.since.is_some() {
            self.hub.tell(json!({"type": "ask", "id": question.id, "done": true}));
        }
        for waiting in question.waiting {
            let _ = waiting.send(allow);
        }
    }

    /// Answers the question that is shown, if it is this one. Returns whether it was.
    fn answer(&self, id: u64, answer: Answer) -> bool {
        let mut state = self.state();
        if state.questions.front().is_none_or(|first| first.id != id || first.since.is_none()) {
            return false;
        }
        let question = state.questions.pop_front().expect("it is there");
        if answer.is_kept() {
            state.policy.forget(question.kind, &question.resource);
            let kept = Remembered {
                kind: question.kind.name().into(),
                resource: question.resource.clone(),
                allow: answer.allows(),
            };
            state.policy.remembered.push(kept);
            self.changed(&state);
        }
        self.resolve(question, answer.allows());
        self.advance(&mut state);
        true
    }

    /// Whether these words answered the question that is shown. Then they are not for the assistant.
    pub fn hears(&self, text: &str) -> bool {
        self.hears_at(text, Instant::now())
    }

    fn hears_at(&self, text: &str, now: Instant) -> bool {
        let Some(answer) = Answer::said(text) else { return false };
        let shown =
            |first: &Question| first.since.filter(|since| now.duration_since(*since) >= self.settled).map(|_| first.id);
        let id = self.state().questions.front().and_then(shown);
        id.is_some_and(|id| self.answer(id, answer))
    }

    /// Takes back the questions that nobody waits for any more: whoever asked has dropped what `ask` gave it, because
    /// the person said stop or the assistant is gone. Nothing is remembered.
    pub fn withdraw(&self) {
        let mut state = self.state();
        let waited_for = |question: &Question| question.waiting.iter().any(|waiting| !waiting.is_closed());
        let (open, gone): (VecDeque<_>, VecDeque<_>) =
            std::mem::take(&mut state.questions).into_iter().partition(waited_for);
        state.questions = open;
        gone.into_iter().for_each(|question| self.resolve(question, false));
        self.advance(&mut state);
    }

    /// Sets the level of a kind, as the person does.
    pub fn set(&self, kind: Kind, level: Decision) {
        let mut state = self.state();
        if state.policy.level(kind) != level {
            state.policy.grants.insert(kind.name().into(), level);
            self.changed(&state);
            self.advance(&mut state);
        }
    }

    /// Takes back an answer that was kept.
    pub fn forget(&self, kind: Kind, resource: &str) {
        let mut state = self.state();
        if state.policy.forget(kind, resource) {
            self.changed(&state);
        }
    }

    /// What a page asks for. A page shows only what the server tells it, and decides nothing.
    pub fn request(&self, request: Request) {
        match request {
            Request::Answer { id, answer } => {
                self.answer(id, Answer::sent(&answer));
            }
            Request::Grant { kind, level } => self.set(kind, level),
            Request::Forget { kind, resource } => self.forget(kind, &resource),
        }
    }

    /// For a page that has just come: the policy, the question that is shown, and what is wrong with the file.
    pub fn greeting(&self) -> Vec<Arc<str>> {
        let state = self.state();
        let mut messages = vec![state.policy.message()];
        let shown = state.questions.front().filter(|first| first.since.is_some());
        messages.extend(shown.map(|first| first.message().to_string().into()));
        messages.extend(state.problem.iter().map(|text| json!({"type": "problem", "text": text}).to_string().into()));
        messages
    }

    /// Counts up whenever the policy changes.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn changed(&self, state: &State) {
        self.hub.tell(serde_json::from_str(&state.policy.message()).expect("it was written as JSON"));
        if let Some(file) = &self.file
            && let Err(error) = save(file, &state.policy)
        {
            self.hub.tell(json!({"type": "problem", "text": format!("The permissions could not be saved: {error:#}")}));
        }
        self.changes.send_modify(|count| *count += 1);
    }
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

/// Written beside and then renamed, so that there is never half a policy.
fn save(path: &Path, policy: &Policy) -> anyhow::Result<()> {
    let write = || {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut partial = path.as_os_str().to_owned();
        partial.push(".partial");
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
        policy.remembered.push(Remembered { kind: "canvases".into(), resource: "budget".into(), allow: true });
        policy.remembered.push(Remembered { kind: "canvases".into(), resource: "diary".into(), allow: false });
        // The kind is off: a yes from before does not count.
        assert_eq!(read(&policy, "budget"), Decision::Deny);
        policy.grants.insert("canvases".into(), Decision::Ask);
        assert_eq!(read(&policy, "budget"), Decision::Allow);
        assert_eq!(read(&policy, "diary"), Decision::Deny);
        // Only exactly what was answered: nothing that merely looks alike.
        for other in ["Budget", "budget ", "budget/2", ""] {
            assert_eq!(read(&policy, other), Decision::Ask, "{other}");
        }
        // And only for its own kind.
        policy.grants.insert("external".into(), Decision::Ask);
        assert_eq!(policy.authorize(Operation::Fetch, "budget"), Decision::Ask);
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
    fn a_file_that_is_wrong_grants_nothing() {
        // A level that is not known is a no, a kind that is missing is a no, and a kind that is not known means nothing.
        let policy: Policy =
            serde_json::from_str(r#"{"version":1,"grants":{"canvases":"yes","everything":"allow"}}"#).unwrap();
        for operation in Operation::ALL.into_iter().filter(|operation| *operation != Operation::Look) {
            assert_eq!(policy.authorize(operation, "x"), Decision::Deny, "{operation:?}");
        }
        for (name, broken) in [("broken", "{"), ("newer", r#"{"version":2,"grants":{"shell":"allow"}}"#)] {
            let file = scratch(name);
            std::fs::write(&file, broken).unwrap();
            let (authority, _viewport) = authority_with(Some(file.clone()), PATIENCE);
            assert_eq!(authority.authorize(Operation::Run, "ls"), Decision::Deny);
            assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Allow);
            let greeting: Vec<Value> = authority.greeting().iter().map(|m| serde_json::from_str(m).unwrap()).collect();
            assert!(greeting.iter().any(|message| message["type"] == "problem"), "{greeting:?}");
            // It is somebody's file, and stays as it is until they change something.
            assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
        }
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
        assert_eq!(answered.await, Ok(true));
        assert_eq!(told(&mut viewport), [json!({"type": "ask", "id": 1, "done": true})]);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        assert_eq!(authority.greeting().len(), 1);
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
        assert_eq!((yes.await, no.await), (Ok(true), Ok(false)));
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "diary"), Decision::Deny);
        // Asking again needs no question.
        told(&mut viewport);
        assert_eq!(authority.ask(Operation::ReadCanvas, "budget").await, Ok(true));
        assert_eq!(authority.ask(Operation::ReadCanvas, "diary").await, Ok(false));
        assert!(told(&mut viewport).is_empty());

        let (again, _viewport) = authority_with(Some(file), PATIENCE);
        assert_eq!(again.authorize(Operation::ReadCanvas, "budget"), Decision::Allow);
        assert_eq!(again.authorize(Operation::ReadCanvas, "diary"), Decision::Deny);

        authority.request(Request::Forget { kind: Kind::Canvases, resource: "budget".into() });
        assert_eq!(authority.authorize(Operation::ReadCanvas, "budget"), Decision::Ask);
        let permissions = told(&mut viewport).pop().unwrap();
        assert_eq!(permissions["type"], "permissions");
        assert_eq!(permissions["grants"]["canvases"], "ask");
        assert_eq!(permissions["remembered"], json!([{"kind": "canvases", "resource": "diary", "allow": false}]));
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
        assert_eq!(answered.await, Ok(false));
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
        assert_eq!(tokio::time::timeout(Duration::from_secs(5), answered).await.unwrap(), Ok(false));
        assert_eq!(told(&mut viewport).last().unwrap(), &json!({"type": "ask", "id": 1, "done": true}));
        assert_eq!(authority.authorize(Operation::Fetch, "https://example.com/"), Decision::Ask);
    }

    #[tokio::test]
    async fn one_question_at_a_time_and_one_for_the_same_thing() {
        let (authority, mut viewport) = fresh();
        authority.set(Kind::Canvases, Decision::Ask);
        told(&mut viewport);
        let first = authority.ask(Operation::ReadCanvas, "budget");
        let same = authority.ask(Operation::ReadCanvas, "budget");
        let mut other = authority.ask(Operation::ReadCanvas, "plan");
        assert_eq!(told(&mut viewport).len(), 1);
        // The one that waits cannot be answered before a person has seen it.
        authority.request(Request::Answer { id: 2, answer: "always".into() });
        assert_eq!(other.try_recv(), Err(TryRecvError::Empty));

        authority.request(Request::Answer { id: 1, answer: "once".into() });
        assert_eq!((first.await, same.await), (Ok(true), Ok(true)));
        let next = told(&mut viewport);
        assert_eq!(next[0], json!({"type": "ask", "id": 1, "done": true}));
        assert_eq!(
            (&next[1]["id"], &next[1]["text"]),
            (&json!(2), &json!("May the assistant read the canvas “plan”?"))
        );

        // A question stays as long as somebody waits for its answer, and leaves when nobody does.
        let unseen = authority.ask(Operation::ReadCanvas, "notes");
        authority.withdraw();
        assert!(told(&mut viewport).is_empty());
        drop(other);
        authority.withdraw();
        let next = told(&mut viewport);
        assert_eq!(next[0], json!({"type": "ask", "id": 2, "done": true}));
        assert_eq!(next[1]["id"], 3);
        drop(unseen);
        authority.withdraw();
        assert_eq!(told(&mut viewport), [json!({"type": "ask", "id": 3, "done": true})]);
        assert_eq!(authority.authorize(Operation::ReadCanvas, "plan"), Decision::Ask);
        assert_eq!(authority.greeting().len(), 1);
    }

    #[tokio::test]
    async fn switching_a_kind_off_answers_its_open_question() {
        let (authority, _viewport) = fresh();
        authority.set(Kind::Canvases, Decision::Ask);
        let answered = authority.ask(Operation::ReadCanvas, "budget");
        authority.request(Request::Grant { kind: Kind::Canvases, level: Decision::Deny });
        assert_eq!(answered.await, Ok(false));
        // And what is denied is never asked.
        assert_eq!(authority.ask(Operation::ReadCanvas, "budget").await, Ok(false));
        assert_eq!(authority.ask(Operation::Run, "ls").await, Ok(false));
        assert_eq!(authority.greeting().len(), 1);
    }

    #[tokio::test]
    async fn words_answer_only_a_question_that_has_been_there_for_a_moment() {
        let (authority, _viewport) = fresh();
        // Without a question, "yes" is for the assistant.
        assert!(!authority.hears_at("yes", later()));
        authority.set(Kind::Paint, Decision::Ask);
        let mut answered = authority.ask(Operation::Paint, "");
        // Words that were on their way when it appeared may be about something else.
        assert!(!authority.hears("yes"));
        assert!(!authority.hears_at("yes", Instant::now() + SETTLED - Duration::from_millis(1)));
        assert!(!authority.hears_at("yes, and make it red", later()));
        assert_eq!(answered.try_recv(), Err(TryRecvError::Empty));
        assert!(authority.hears_at("Yes.", later()));
        assert_eq!(answered.await, Ok(true));
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Ask);

        let answered = authority.ask(Operation::Paint, "");
        assert!(authority.hears_at("never", later()));
        assert_eq!(answered.await, Ok(false));
        assert_eq!(authority.authorize(Operation::Paint, ""), Decision::Deny);
    }

    #[test]
    fn a_question_holds_one_short_clean_line() {
        assert_eq!(Operation::Paint.question(""), "May the assistant paint on the canvas?");
        assert_eq!(Operation::Run.question("ls\n\u{1b}[2J -la\t"), "May the assistant run “ls[2J -la”?");
        let long = Operation::Fetch.question(&"x".repeat(500));
        assert_eq!(long.chars().count(), "May the assistant fetch “”?".chars().count() + LONGEST);
        assert!(long.ends_with("x…”?"));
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
