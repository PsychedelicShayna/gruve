//! Preparing an answer while the words still come.
//!
//! Dictated words wait a moment in the viewport before they send themselves. With `--eager ready` the viewport reports
//! them when that moment begins, and the assistant starts on them as soon as they have stood for an instant. Everything
//! it produces until the final words arrive is held back: no call is answered or drafted, no text is shown or said, and
//! the line stays still. Then one decision is made on the complete words, `decide`: what was prepared is carried out as
//! if it had been asked for just now, or it is dropped unseen and the final words go to the assistant the ordinary way.
//!
//! Here are the switch, what a viewport reports, the decision, and the gate that holds an early turn back.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::bail;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::instant;
use super::live::Phone;
use super::neopi::{Event, NeoPi};
use super::tally::{Stopped, Tally, Timings};
use super::tools::{LOOK, Reply};
use super::{Ask, Assistant, Conversation, Mood, Page, Pointed, Utterance, session_context};
use crate::permissions::{Decision, Operation};
use crate::voice::Ear;

/// How eager the canvas is, as `--eager` says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Eager {
    /// Viewports report nothing, and nothing differs.
    #[default]
    Off,
    /// Viewports report how the words came, in numbers only, and the canvas counts how long answers take.
    Measure,
    /// As `Measure`, and the assistant starts on dictated words while they wait to be sent.
    Ready,
}

impl Eager {
    pub fn name(self) -> &'static str {
        match self {
            Eager::Off => "off",
            Eager::Measure => "measure",
            Eager::Ready => "ready",
        }
    }
}

impl FromStr for Eager {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> anyhow::Result<Self> {
        match [Eager::Off, Eager::Measure, Eager::Ready].into_iter().find(|eager| eager.name() == name) {
            Some(eager) => Ok(eager),
            None => bail!("--eager needs `off`, `measure` or `ready`"),
        }
    }
}

/// The switch and the tally, shared by the server and the conversation.
#[derive(Default)]
pub struct Early {
    pub mode: Eager,
    pub tally: Tally,
}

impl Early {
    pub fn new(mode: Eager) -> Self {
        Self { mode, tally: Tally::default() }
    }

    /// What a viewport is told when it connects, so that it reports at all. Without it, it never does.
    pub fn hello(&self) -> Option<Arc<str>> {
        (self.mode != Eager::Off).then(|| json!({"type": "early", "mode": self.mode.name()}).to_string().into())
    }

    /// Takes a viewport's report. Numbers go to the tally. Words only go on if they may be prepared, and to nobody else.
    pub fn hear(&self, report: Report, assistant: Option<&Assistant>, page: &Page, ear: &Arc<Ear>) {
        match (self.mode, report, assistant) {
            (Eager::Off, ..) => {}
            (_, Report::Timings(timings), _) => self.tally.timings(&timings),
            (Eager::Ready, report, Some(assistant)) => assistant.early(report, page.clone(), ear.clone()),
            _ => {}
        }
    }

    /// The tally for `GET /early`. There is none while the switch is off.
    pub fn report(&self) -> Option<String> {
        (self.mode != Eager::Off).then(|| self.tally.report(self.mode))
    }
}

/// Names words that are not sent yet: which request of its viewport they are, and how often that was armed.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Stamp {
    pub request: u64,
    pub revision: u64,
}

/// Words that send themselves within a moment unless something stops them, and what they are about.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Armed {
    pub request: u64,
    pub revision: u64,
    pub text: String,
    #[serde(default)]
    pub pointed: Vec<Pointed>,
    /// The surfaces in view.
    pub view: Vec<String>,
}

/// Reads the stamp that words carry, and takes anything else under that name for none: whoever sends words to the
/// canvas may have put something of their own there, and their words count all the same.
pub fn stamp<'de, D: Deserializer<'de>>(given: D) -> Result<Option<Stamp>, D::Error> {
    Ok(Value::deserialize(given).ok().and_then(|given| serde_json::from_value(given).ok()))
}

impl Armed {
    pub fn stamp(&self) -> Stamp {
        Stamp { request: self.request, revision: self.revision }
    }
}

/// What a viewport reports about words before it sends them: `{"type": "early", "is": ...}`.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "is", rename_all = "lowercase")]
pub enum Report {
    /// The fuse began to burn on these words. Only with `--eager ready`.
    Armed(Armed),
    /// Something stopped the fuse of this revision. Only with `--eager ready`.
    Withdrawn { request: u64, revision: u64, by: Stopped },
    /// How the words of a request came, when it is sent. Never words.
    Timings(Timings),
}

/// Why an early turn was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// The final words are not the early ones.
    Text,
    /// They point at something else.
    Pointing,
    /// Other surfaces are in view.
    View,
    /// Something changed on the canvas since the early turn began.
    News,
    /// The final words are not this request and revision of this viewport: another viewport or `/say` spoke, or the
    /// viewport sent several pieces.
    Other,
    /// The assistant took back a call that was held.
    Cancelled,
    /// The viewport said that the fuse was stopped.
    Withdrawn,
    /// No final words came in time.
    Expired,
    /// The person said stop, or pressed Escape.
    Stopped,
    /// The assistant failed or went away.
    Failed,
    /// The viewport went away.
    Gone,
    /// A live conversation began. Its voice hands over what the person says from then on.
    Live,
}

/// The decision on an early turn once the final words are there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// What was prepared stands, and is carried out as the answer to the final words.
    Confirm,
    /// It is dropped unseen, and the final words go to the assistant as if nothing had been prepared.
    Drop(Why),
}

/// What is known when the final words arrive, beyond the words themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    /// The final words come from the viewport that reported the early ones.
    pub same_page: bool,
    /// Since the early turn began, the canvas has news for the assistant (`Hub::has_news`), the person sees another
    /// part of it or drew on it with the laser pointer, or another document was opened.
    pub news: bool,
    /// The assistant took back a held call (`host_tool_cancel`).
    pub cancelled: bool,
}

/// Decides, once and on the complete words, whether what was prepared for `early` answers `last`. `last` has its view.
///
/// This is the one place where eagerness lives. Today it is "ready": everything has to be the same. A later stage lets
/// final words pass that continue the early ones and only add, first by rules and then by asking a model.
pub fn decide(early: &Armed, last: &Utterance, context: &Context) -> Verdict {
    let why = if !context.same_page || last.early != Some(early.stamp()) {
        Why::Other
    } else if context.cancelled {
        Why::Cancelled
    } else if last.text.trim() != early.text.trim() {
        Why::Text
    } else if last.pointed != early.pointed {
        Why::Pointing
    } else if last.view.as_deref() != Some(&early.view[..]) {
        Why::View
    } else if context.news {
        Why::News
    } else {
        return Verdict::Confirm;
    };
    Verdict::Drop(why)
}

/// How long an early turn waits for its final words. The longest fuse burns for 1.4 s.
pub const PATIENCE: Duration = Duration::from_secs(3);

/// How long reported words have to stand before the assistant begins on them. A program that types the words lights the
/// fuse at the end of every word, and its next letter stops it again, less than 30 ms later. None of those is a pause,
/// and beginning on each would cost an answer per word.
pub const SETTLE: Duration = Duration::from_millis(120);

/// The early turn, if there is one, with everything it has produced so far and that is held back.
///
/// The books of the conversation know nothing of an early turn: it is no open prompt, its words are not among the
/// unheard ones, and the mood stays as it is. Only when its final words confirm it does it enter them, as if it had
/// been asked for at that moment.
pub(super) struct Gate {
    /// Words that a viewport reported and that have not stood long enough yet. Nothing was done for them.
    waiting: Option<Waiting>,
    /// How long they have to stand.
    pub(super) settle: Duration,
    turn: Option<Turn>,
    /// How long an early turn waits for its final words, from when they were reported.
    pub(super) patience: Duration,
    /// The prompts of early turns that were dropped before the assistant was done with them. It still reports how they
    /// ended, and that never reaches the books.
    dropped: Vec<u64>,
    /// The assistant was told to stop a dropped turn and has not said yet that it did: why that turn was dropped. What
    /// it does until then belongs to that turn, as after a stop by the person.
    draining: Option<Why>,
    /// What was held back is being carried out, so it passes.
    passing: bool,
    /// An early turn was dropped, and the assistant has not been told yet that nobody saw what it did for it: the
    /// words of that turn.
    unseen: Option<String>,
    /// The prompt that told it last, and the words it named. If that prompt never reaches the assistant, it is not told.
    telling: Option<(u64, String)>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            waiting: None,
            settle: SETTLE,
            turn: None,
            patience: PATIENCE,
            dropped: vec![],
            draining: None,
            passing: false,
            unseen: None,
            telling: None,
        }
    }
}

/// Words that wait to be sent, the viewport that reported them, and its ear, by which its final words are known.
struct Waiting {
    armed: Armed,
    page: Page,
    ear: Arc<Ear>,
    since: Instant,
}

/// A turn that the assistant began on words that were not sent yet.
struct Turn {
    armed: Armed,
    page: Page,
    ear: Arc<Ear>,
    /// The number of its prompt.
    prompt: u64,
    /// The opening of the document that the words were about when it began, from `Hub::turn`.
    document: u64,
    /// When the wait for its final words ends.
    until: Instant,
    /// What the assistant had been told of what the person sees before this turn told it more.
    sight: Vec<(String, String)>,
    /// The surfaces of which this turn told it something else. That stays in its conversation when the turn is dropped.
    shown: Vec<String>,
    /// The assistant read the canvas after something on it or in view had changed. What it prepared before that is
    /// about how it was, and the reading took the change, so nothing else shows it any more.
    stale: bool,
    /// What the assistant did for it, in order, and that waits to be carried out or dropped.
    held: Vec<Event>,
    /// The assistant took back a call that was held.
    cancelled: bool,
    /// The assistant is done with it, so there is nothing to stop.
    done: bool,
}

impl Turn {
    fn holds_a_call(&self) -> bool {
        self.held.iter().any(|event| matches!(event, Event::Call { .. }))
    }

    /// Keeps what the assistant did. Pieces of one text or one call become one piece, so that it is carried out in as
    /// few steps as it can be.
    fn hold(&mut self, event: Event) {
        match (self.held.last_mut(), event) {
            (Some(Event::Say { block, delta }), Event::Say { block: same, delta: more }) if *block == same => {
                delta.push_str(&more);
            }
            (Some(Event::CallGrows { block, delta }), Event::CallGrows { block: same, delta: more })
                if *block == same =>
            {
                delta.push_str(&more);
            }
            (_, event) => self.held.push(event),
        }
    }
}

impl Gate {
    /// Resolves when reported words have stood long enough, or when the early turn has waited long enough for its final
    /// words. Never without either.
    pub(super) async fn due(&self) {
        let begin = self.waiting.as_ref().map(|waiting| waiting.since + self.settle);
        match begin.into_iter().chain(self.turn.as_ref().map(|turn| turn.until)).min() {
            Some(due) => tokio::time::sleep_until(due).await,
            None => std::future::pending().await,
        }
    }

    /// Whether what is held or waits came from this viewport.
    fn concerns(&self, page: &Page) -> bool {
        let waits = self.waiting.as_ref().is_some_and(|waiting| waiting.page.is(page));
        waits || self.turn.as_ref().is_some_and(|turn| turn.page.is(page))
    }
}

/// What the assistant is told with the next words after an early turn was dropped. That turn stays in its conversation,
/// and without this it would take its answer for one that the person got. It names the words of that turn, because the
/// assistant may never have got them, and then its last answer is one that counts.
fn unseen(early: &str) -> String {
    format!(
        "If you were given the words \"{early}\" just before this: the person had not finished speaking then, and \
         whatever you answered to them was dropped: none of it was shown, said or carried out. Answer what follows in \
         full.\n"
    )
}

/// What the assistant is told about a call that was held and is not carried out.
fn refusal(why: Why) -> String {
    match why {
        Why::Stopped => super::STOPPED.into(),
        _ => "The person had not finished speaking. Nothing was changed, and what they say next counts instead.".into(),
    }
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    /// A viewport reports about words that are not sent yet: they are armed, which may start an early turn once they
    /// have stood for a moment, or their fuse was stopped, which drops it.
    pub(super) async fn early_report(&mut self, report: Report, page: Page, ear: Arc<Ear>) {
        let held = self.gate.turn.as_ref().filter(|turn| Arc::ptr_eq(&turn.ear, &ear)).map(|turn| turn.armed.stamp());
        match report {
            Report::Armed(armed) => {
                // Its fuse burns anew, so the words it reported before are not the ones that will be sent.
                if held.is_some() {
                    self.drop_early(Why::Withdrawn);
                }
                self.gate.waiting = Some(Waiting { armed, page, ear, since: Instant::now() });
            }
            Report::Withdrawn { request, revision, .. } if held == Some(Stamp { request, revision }) => {
                self.drop_early(Why::Withdrawn);
            }
            Report::Withdrawn { request, revision, .. } => {
                let meant = |waiting: &mut Waiting| {
                    Arc::ptr_eq(&waiting.ear, &ear) && waiting.armed.stamp() == Stamp { request, revision }
                };
                self.gate.waiting.take_if(meant);
            }
            // `Early::hear` keeps the numbers.
            Report::Timings(_) => {}
        }
    }

    /// Something is due: words have stood long enough to begin on them, or an early turn has waited long enough.
    pub(super) fn early_due(&mut self) {
        let now = Instant::now();
        let settle = self.gate.settle;
        if let Some(waiting) = self.gate.waiting.take_if(|waiting| waiting.since + settle <= now) {
            self.start_early(waiting);
        }
        if self.gate.turn.as_ref().is_some_and(|turn| turn.until <= now) {
            self.drop_early(Why::Expired);
        }
    }

    /// Lets the assistant begin on words that are about to be sent, if it has nothing else to do. They go to it as final
    /// words would, with what the canvas has to tell, but nothing here counts them as said.
    fn start_early(&mut self, Waiting { armed, page, ear, since }: Waiting) {
        let text = armed.text.trim();
        let free = self.open == 0 && !self.spoken && self.gate.turn.is_none() && self.engaged.is_none();
        // While the person is asked whether a line is kept, nothing begins that could come to be read out over it.
        let free = free && self.keeping.is_none();
        // Words that ask for a line to be remembered or forgotten are the canvas's to act on first, and it asks the
        // person before it keeps anything. An early turn that answered them would pass that by.
        let kept = session_context::remembered(text).is_some() || session_context::too_long(text).is_some();
        let plain = !kept && !session_context::is_forget(text);
        let wanted = self.early.mode == Eager::Ready
            && !text.is_empty()
            && instant::find(text).is_none_or(|action| !super::acts(&self.hub, &action))
            && plain;
        // A stroke of the laser pointer stops glowing when the assistant is told of it, and a person would see that. So
        // an early turn never tells one: not one that waits now, and not one that is drawn a moment later.
        let drawn = self.hub.marks.waiting(&armed.view);
        if !wanted || !free || drawn || !matches!(self.phone, Phone::Free) || self.neopi.is_none() {
            return;
        }
        let sight = self.hub.sight.told();
        let told = self.describe(&armed.view, &armed.pointed, false);
        self.prompts += 1;
        // What is due before the person's next words goes with these, as it goes with final ones. `drop_early` has it
        // told again.
        let news = self.told.news(&self.host.settings, self.prompts);
        let message = format!("{news}{told}{}The person says: {text}", self.unseen(self.prompts));
        let (prompt, document, until) = (self.prompts, self.hub.turn(), since + self.gate.patience);
        let (held, cancelled, done, stale, shown) = (vec![], false, false, false, self.hub.sight.since(&sight));
        let turn = Turn { armed, page, ear, prompt, document, until, sight, shown, stale, held, cancelled, done };
        self.gate.turn = Some(turn);
        self.early.tally.started();
        // The assistant does one thing at a time, so being asked for its models waits as it does for any words.
        self.put_off();
        if let Some(neopi) = &mut self.neopi {
            let sent = neopi.prompt(prompt, message);
            self.check(sent);
        }
    }

    /// What the words of this prompt begin with if an early turn was dropped since the assistant last got any. Said
    /// once, unless `untold` takes it back.
    pub(super) fn unseen(&mut self, prompt: u64) -> String {
        let Some(early) = self.gate.unseen.take() else { return String::new() };
        let note = unseen(&early);
        self.gate.telling = Some((prompt, early));
        note
    }

    /// The words of this prompt never reached the assistant, so neither did what they began with.
    pub(super) fn untold(&mut self, prompt: Option<u64>) {
        if let Some((_, early)) = self.gate.telling.take_if(|(told, _)| Some(*told) == prompt) {
            self.gate.unseen.get_or_insert(early);
        }
    }

    /// The words of this prompt reached the assistant, so what they began with needs no keeping.
    pub(super) fn told(&mut self, prompt: u64) {
        self.gate.telling.take_if(|(told, _)| *told == prompt);
    }

    /// Looks at what is asked for before it is done. A live conversation that begins takes the early turn with it,
    /// because from then on its voice hands over what the person says. So does the viewport of the turn when it goes.
    pub(super) fn notice(&mut self, ask: &Ask) {
        let why = match ask {
            Ask::Call(..) => Why::Live,
            Ask::HangUp(page, None) if self.gate.concerns(page) => Why::Gone,
            _ => return,
        };
        self.drop_early(why);
    }

    /// Takes what the assistant does for an early turn and holds it back. Returns what is not for the gate.
    pub(super) fn withhold(&mut self, event: Event) -> Option<Event> {
        if self.gate.passing {
            return Some(event);
        }
        match &event {
            Event::Answered { prompt: Some(prompt), .. } if self.gate.dropped.contains(prompt) => {
                self.gate.dropped.retain(|dropped| dropped != prompt);
                // Like a stop by the person: once all that was stopped has ended, what follows is something else.
                self.gate.draining.take_if(|_| self.gate.dropped.is_empty());
                return None;
            }
            // The conversation counts its own stops by this too.
            Event::Stopped => {
                self.gate.draining = None;
                return Some(event);
            }
            // Neither a live conversation nor the outcome of a command is part of any turn.
            Event::Live(_) | Event::Reply { .. } => return Some(event),
            // Words from a live conversation are in the same answer now, and nothing tells the two apart.
            Event::Spoken { .. } => {
                self.drop_early(Why::Live);
                return Some(event);
            }
            _ => {}
        }
        // How the turn that is held ended is its own, also while an earlier one is still being stopped.
        let own = |turn: &Turn| matches!(event, Event::Answered { prompt, .. } if prompt == Some(turn.prompt));
        let ends_held = self.gate.turn.as_ref().is_some_and(own);
        if let Some(why) = self.gate.draining.filter(|_| !ends_held) {
            return match event {
                // A call always waits for an answer, also one that comes too late.
                Event::Call { id, .. } => {
                    self.refuse_early(id, why);
                    None
                }
                // A call that is taken back is the conversation's to forget, whoever answered it.
                Event::Answered { .. } | Event::Cancel { .. } => Some(event),
                _ => None,
            };
        }
        // Reading is always allowed today. If it ever is not, the call waits for the final words like any other.
        let reads = self.host.authority.authorize(Operation::Look, "") == Decision::Allow;
        let Some(turn) = &mut self.gate.turn else { return Some(event) };
        match event {
            Event::Answered { prompt, ref problem, dropped } if prompt == Some(turn.prompt) => {
                turn.done = true;
                if problem.is_some() || dropped {
                    // Nothing is said about it: the person has not asked for anything yet. Their final words go the
                    // ordinary way, and if that fails too, they hear it and get all of them back.
                    self.drop_early(Why::Failed);
                } else {
                    turn.hold(event);
                }
            }
            Event::Answered { .. } => return Some(event),
            Event::Cancel { ref id } => {
                let before = turn.held.len();
                turn.held.retain(|held| !matches!(held, Event::Call { id: other, .. } if other == id));
                // Only a call that is held is the gate's. Any other is one the conversation may still be busy with.
                if turn.held.len() == before {
                    return Some(event);
                }
                turn.cancelled = true;
            }
            // Reading changes nothing that a person could see, and the assistant may need it to prepare the rest. After
            // a call that is held it would read what that call has not changed yet, so then it waits with it.
            Event::Call { id, tool, arguments, .. } if tool == LOOK && reads && !turn.holds_a_call() => {
                // Reading takes what is new, so `meet` would not find it any more. What the turn holds by now, down to
                // the beginning of this call, was written without it.
                let view = turn.armed.view.clone();
                let before = self.hub.sight.told();
                let moved = !self.hub.sight.news(&self.hub.picture(), &view).is_empty();
                let news = moved || self.hub.marks.waiting(&view) || self.hub.has_news(&view);
                let result = self.call(&tool, &arguments, (0, 0)).map(Reply::from);
                // A viewport reports on its own, also between that question and the reading. The reading takes such a
                // report as well, so what it told is compared with what was told before.
                let told = self.hub.sight.since(&before);
                if let Some(turn) = &mut self.gate.turn {
                    turn.stale |= news || !told.is_empty();
                    turn.shown.extend(told);
                }
                self.reply(id, result);
            }
            event => turn.hold(event),
        }
        None
    }

    /// The final words meet the early turn, and `decide` says what becomes of it. Returns the words if they still have
    /// to go to the assistant the ordinary way, and nothing if what was prepared answers them.
    ///
    /// `document` is the opening of the document that the words were said to, from `Hub::turn`.
    pub(super) fn meet(
        &mut self,
        utterance: Utterance,
        view: &[String],
        ear: Option<&Arc<Ear>>,
        document: u64,
    ) -> Option<Utterance> {
        // Whatever waited to be begun on: these words are final, whoever says them.
        self.gate.waiting = None;
        let Some(turn) = &self.gate.turn else { return Some(utterance) };
        let last = Utterance { view: Some(view.to_vec()), ..utterance };
        // The wait can be over without the timer having said so yet, if both came due together.
        if turn.until <= Instant::now() {
            self.drop_early(Why::Expired);
            return Some(last);
        }
        // What was prepared is for the document it began on, and the words are for the one that is open.
        let elsewhere = document != turn.document || document != self.hub.turn();
        // Asking what the person sees also tells it. That only counts if there is something to tell, and then the early
        // turn is dropped, which forgets all that was told.
        let moved = !self.hub.sight.news(&self.hub.picture(), view).is_empty();
        let context = Context {
            same_page: ear.is_some_and(|ear| Arc::ptr_eq(ear, &turn.ear)),
            news: turn.stale || elsewhere || moved || self.hub.marks.waiting(view) || self.hub.has_news(view),
            cancelled: turn.cancelled,
        };
        match decide(&turn.armed, &last, &context) {
            Verdict::Confirm => {
                self.confirm(last, ear, document);
                None
            }
            Verdict::Drop(why) => {
                self.drop_early(why);
                Some(last)
            }
        }
    }

    /// The early turn becomes the answer to the final words: it enters the books as `say` would enter them, and what
    /// was held back is carried out in the order it came, by the same code that carries out any other answer.
    fn confirm(&mut self, last: Utterance, ear: Option<&Arc<Ear>>, document: u64) {
        let Some(turn) = self.gate.turn.take() else { return };
        self.hush();
        self.phone.outdone();
        self.answer(ear.cloned());
        // An early turn only begins while nothing else is open, and any other words would have ended it.
        (self.asked, self.bound) = (self.hub.begin(), document);
        self.open += 1;
        self.put_off();
        // Until the assistant has heard them, they come back if it fails: the final words, never the early ones.
        self.unheard.push((turn.prompt, last, document));
        self.feel(Mood::Thinking);
        self.early.tally.said();
        self.early.tally.ended(Verdict::Confirm);
        self.gate.passing = true;
        for event in turn.held {
            // Carrying out a call can show that the assistant is gone, and then the rest has nobody to answer to.
            if self.neopi.is_none() {
                break;
            }
            self.hear(event);
        }
        self.gate.passing = false;
    }

    /// Drops the early turn unseen: refuses the held calls, stops the assistant, forgets what it knows. Words that still
    /// wait to be begun on are forgotten with it.
    pub(super) fn drop_early(&mut self, why: Why) {
        self.gate.waiting = None;
        let Some(turn) = self.gate.turn.take() else { return };
        self.early.tally.ended(Verdict::Drop(why));
        // What the early words told about the stage and the view is taken back with them, so the next words describe
        // both again. Of the view the assistant is taken to know what it knew before them: then it also hears that
        // everything is in view again, which is only worth saying to one who was told otherwise. What the early turn
        // itself told of the view stays in its conversation, so of those surfaces it hears how they are seen now. A
        // stroke of the laser pointer stays told: an early turn never tells one, so the ones that are told were told
        // with words the person sent. What `Hub::news` hands out once (another canvas was opened, what is
        // being dragged) is not told again either; it stays in the assistant's conversation with the dropped words.
        self.hub.describe_anew();
        self.hub.sight.recall(turn.sight, &turn.shown);
        self.gate.unseen = Some(turn.armed.text.trim().to_owned());
        // What the early words carried of the person's standing instructions, or of the conversation before, is told
        // again with the next ones: the assistant is taken not to have read words that were dropped.
        self.told.refused(turn.prompt);
        for event in turn.held {
            if let Event::Call { id, .. } = event {
                self.refuse_early(id, why);
            }
        }
        if turn.done {
            return;
        }
        if let Some(neopi) = &mut self.neopi {
            self.gate.dropped.push(turn.prompt);
            self.gate.draining = Some(why);
            let sent = neopi.stop();
            self.check(sent);
        }
    }

    fn refuse_early(&mut self, call: String, why: Why) {
        self.reply(call, Err(refusal(why)));
    }

    /// The assistant is gone, and with it the early turn and whatever it still owed.
    pub(super) fn lose_early(&mut self) {
        self.gate.waiting = None;
        if self.gate.turn.take().is_some() {
            self.early.tally.ended(Verdict::Drop(Why::Failed));
        }
        self.gate.dropped.clear();
        self.gate.draining = None;
        // A new assistant begins a new conversation, without the dropped turn.
        (self.gate.unseen, self.gate.telling) = (None, None);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::from_value;

    use super::*;

    #[test]
    fn words_count_whatever_else_they_carry_as_their_stamp() {
        let stamp = |early: Value| from_value::<Utterance>(json!({"text": "Draw", "early": early})).unwrap().early;
        assert_eq!(stamp(json!({"request": 1, "revision": 2})), Some(Stamp { request: 1, revision: 2 }));
        for other in [json!(false), json!(null), json!("soon"), json!({"request": 1}), json!([1])] {
            assert_eq!(stamp(other), None);
        }
        assert_eq!(from_value::<Utterance>(json!({"text": "Draw"})).unwrap().early, None);
    }

    #[test]
    fn the_switch_is_off_unless_it_names_a_mode() {
        assert_eq!(Eager::default(), Eager::Off);
        assert_eq!("measure".parse::<Eager>().unwrap(), Eager::Measure);
        assert_eq!("ready".parse::<Eager>().unwrap(), Eager::Ready);
        assert!("on".parse::<Eager>().is_err());
        // A viewport that hears nothing reports nothing, and there is no tally to ask for.
        assert_eq!((Early::default().hello(), Early::default().report()), (None, None));
        let hello: Value = serde_json::from_str(&Early::new(Eager::Ready).hello().unwrap()).unwrap();
        assert_eq!(hello, json!({"type": "early", "mode": "ready"}));
    }

    #[test]
    fn a_viewport_reports_in_these_shapes() {
        let armed = json!({"is": "armed", "request": 3, "revision": 2, "text": "Draw a chart", "view": ["s"]});
        let Report::Armed(armed) = from_value(armed).unwrap() else { panic!("not armed") };
        assert_eq!((armed.stamp(), armed.pointed.len()), (Stamp { request: 3, revision: 2 }, 0));
        let withdrawn = json!({"is": "withdrawn", "request": 3, "revision": 2, "by": "composition"});
        let expected = Report::Withdrawn { request: 3, revision: 2, by: Stopped::Composition };
        assert_eq!(from_value::<Report>(withdrawn).unwrap(), expected);
        // What stopped it can be something this canvas does not know yet.
        let timings = json!({"is": "timings", "request": 3, "bursts": [{"words": 4, "gap": 0}], "fuse": 740, "stopped": ["edit", "yawn"], "continued": 1});
        let Report::Timings(timings) = from_value(timings).unwrap() else { panic!("no timings") };
        assert_eq!((timings.bursts[0].words, timings.fuse), (4, 740));
        assert_eq!(timings.stopped, [Stopped::Edit, Stopped::Other]);
    }

    #[test]
    fn only_the_same_words_about_the_same_things_are_confirmed() {
        let armed = json!({"request": 1, "revision": 1, "text": "Draw a chart ", "view": ["s"]});
        let early: Armed = from_value(armed).unwrap();
        let last = |text: &str| Utterance {
            text: text.into(),
            pointed: vec![],
            view: Some(vec!["s".into()]),
            early: Some(early.stamp()),
            question: None,
        };
        let same = Context { same_page: true, ..Context::default() };
        assert_eq!(decide(&early, &last("Draw a chart"), &same), Verdict::Confirm);
        assert_eq!(decide(&early, &last("Draw a chart of it"), &same), Verdict::Drop(Why::Text));
        assert_eq!(decide(&early, &last("Draw a chart"), &Context { news: true, ..same }), Verdict::Drop(Why::News));
        assert_eq!(decide(&early, &last("Draw a chart"), &Context::default()), Verdict::Drop(Why::Other));
    }
}
