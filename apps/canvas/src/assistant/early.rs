//! Preparing an answer while the words still come.
//!
//! Dictated words wait a moment in the viewport before they send themselves. With `--eager ready` the viewport reports
//! them when that moment begins, and the assistant starts on them at once. Everything it produces until the final words
//! arrive is held back: no call is answered or drafted, no text is shown or said, and the line stays still. Then one
//! decision is made on the complete words, `decide`: what was prepared is carried out as if it had been asked for just
//! now, or it is dropped unseen and the final words go to the assistant the ordinary way.
//!
//! Here are the switch, what a viewport reports, the decision, and the gate that holds an early turn back.

// skeleton: the parts fill this file in, and then this goes.
#![allow(dead_code)]

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::bail;
use serde::Deserialize;
use serde_json::json;

use super::neopi::{Event, NeoPi};
use super::tally::{Stopped, Tally, Timings};
use super::{Assistant, Conversation, Page, Pointed, Utterance};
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
    /// The canvas has news for the assistant since the early turn began (`Hub::has_news`).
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

/// The early turn, if there is one, with everything it has produced so far and that is held back.
#[derive(Default)]
pub(super) struct Gate {
    // skeleton (part gate): the early prompt's own slot, the held calls by their id, the held text, and since when.
}

impl Gate {
    /// Resolves when the early turn has waited `PATIENCE` for its final words. Never without an early turn.
    pub(super) async fn expired(&self) {
        // skeleton (part gate)
        std::future::pending().await
    }
}

impl<C: Fn() -> anyhow::Result<NeoPi>> Conversation<C> {
    /// A viewport reports about words that are not sent yet: they are armed, which may start an early turn, or their
    /// fuse was stopped, which drops it.
    pub(super) async fn early_report(&mut self, report: Report, page: Page, ear: Arc<Ear>) {
        // skeleton (part gate)
        let _ = (report, page, ear, &self.gate);
    }

    /// Takes what the assistant does for an early turn and holds it back. Returns what is not for the gate.
    pub(super) fn withhold(&mut self, event: Event) -> Option<Event> {
        // skeleton (part gate)
        Some(event)
    }

    /// The final words meet the early turn, and `decide` says what becomes of it. Returns the words if they still have
    /// to go to the assistant the ordinary way, and nothing if what was prepared answers them.
    pub(super) fn meet(&mut self, utterance: Utterance, view: &[String], ear: Option<&Arc<Ear>>) -> Option<Utterance> {
        // skeleton (part gate)
        let _ = (view, ear);
        Some(utterance)
    }

    /// Drops the early turn unseen: refuses the held calls, stops the assistant, forgets what it knows.
    pub(super) fn drop_early(&mut self, why: Why) {
        // skeleton (part gate)
        let _ = why;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, from_value};

    use super::*;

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
        };
        let same = Context { same_page: true, ..Context::default() };
        assert_eq!(decide(&early, &last("Draw a chart"), &same), Verdict::Confirm);
        assert_eq!(decide(&early, &last("Draw a chart of it"), &same), Verdict::Drop(Why::Text));
        assert_eq!(decide(&early, &last("Draw a chart"), &Context { news: true, ..same }), Verdict::Drop(Why::News));
        assert_eq!(decide(&early, &last("Draw a chart"), &Context::default()), Verdict::Drop(Why::Other));
    }
}
