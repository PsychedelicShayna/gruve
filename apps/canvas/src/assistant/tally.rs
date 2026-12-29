//! The tally of preparing early: counts and milliseconds, to see whether it would help and whether it does.
//!
//! It holds no words and nothing of the canvas. What a viewport reports is taken apart into numbers here, and anything
//! else in a report is left unread.

use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::early::{Eager, Verdict, Why};

/// What stopped a burning fuse.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Stopped {
    /// The words were changed.
    Edit,
    Key,
    /// An input method was composing.
    Composition,
    /// The person turned to another surface, or to another canvas.
    Tab,
    /// The person began to drag or to draw something.
    Gesture,
    #[serde(other)]
    Other,
}

/// One run of dictated words.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Burst {
    /// How many words it added.
    pub words: u32,
    /// Milliseconds since the burst before it. 0 for the first.
    pub gap: u32,
}

/// How the words of one request came, as its viewport reports when it sends them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Timings {
    pub request: u64,
    #[serde(default)]
    pub bursts: Vec<Burst>,
    /// How long the last fuse was, in milliseconds. 0 if a key sent the words.
    #[serde(default)]
    pub fuse: u32,
    /// What stopped a burning fuse, each time that happened.
    #[serde(default)]
    pub stopped: Vec<Stopped>,
    /// How often a burst left the words before it as they were and only added to them.
    #[serde(default)]
    pub continued: u32,
}

#[derive(Default)]
pub struct Tally(Mutex<Counts>);

/// Words that arrive this soon after one another are one request: when an early turn is dropped, its final words are
/// counted by the gate and again on their ordinary way. A confirmation this close to them is theirs as well.
const TOGETHER: Duration = Duration::from_millis(100);

/// How many of something there were, and how large: enough for an average and the two ends.
#[derive(Clone, Copy, Default)]
struct Spread {
    count: u64,
    sum: u64,
    least: u64,
    most: u64,
}

impl Spread {
    fn add(&mut self, value: u64) {
        self.least = if self.count == 0 { value } else { self.least.min(value) };
        self.most = self.most.max(value);
        self.count += 1;
        self.sum = self.sum.saturating_add(value);
    }

    /// "640 ms on average, 500 to 1400 (12 times)", or "2.5 on average, 1 to 4 (12 times)" without a unit.
    fn show(&self, unit: &str) -> String {
        if self.count == 0 {
            return "never".into();
        }
        let mean = self.sum as f64 / self.count as f64;
        let mean = if unit.is_empty() { format!("{mean:.1}") } else { format!("{mean:.0} {unit}") };
        format!("{mean} on average, {} to {} ({} times)", self.least, self.most, self.count)
    }
}

/// A request whose words have arrived, and what of its answer has been seen.
struct Wait {
    since: Instant,
    changed: bool,
    spoke: bool,
}

/// How long the first change and the first sentence of an answer took, in milliseconds.
#[derive(Default)]
struct Answers {
    change: Spread,
    sentence: Spread,
}

#[derive(Default)]
struct Counts {
    /// Requests a viewport reported about.
    requests: u64,
    /// Per request: its bursts, and its words.
    bursts: Spread,
    words: Spread,
    /// Milliseconds between a burst and the one before it.
    gaps: Spread,
    /// Milliseconds the last fuse of a request was, and how many requests were sent without one.
    fuses: Spread,
    keyed: u64,
    /// What stopped a burning fuse, and in how many requests that happened at all.
    stops: HashMap<Stopped, u64>,
    stopped: u64,
    /// Bursts that only added to the words before them, and in how many requests there was one.
    continued: u64,
    continuing: u64,
    /// Requests whose words arrived, and the last of them.
    said: u64,
    wait: Option<Wait>,
    /// Answers that were asked for the ordinary way, and answers that were prepared early.
    plain: Answers,
    prepared: Answers,
    /// Early turns.
    started: u64,
    confirmed: u64,
    confirmed_at: Option<Instant>,
    dropped: HashMap<Why, u64>,
}

impl Counts {
    fn said(&mut self, now: Instant) {
        // The same words, counted a second time on their ordinary way: the clock runs since the first.
        let again = |wait: &Wait| !wait.changed && !wait.spoke && now.saturating_duration_since(wait.since) < TOGETHER;
        if self.wait.as_ref().is_some_and(again) {
            return;
        }
        self.said += 1;
        self.wait = Some(Wait { since: now, changed: false, spoke: false });
    }

    /// The first change (`change`) or the first sentence of the answer to the words that arrived last.
    fn answered(&mut self, change: bool, now: Instant) {
        let Some(wait) = &mut self.wait else { return };
        let seen = if change { &mut wait.changed } else { &mut wait.spoke };
        if std::mem::replace(seen, true) {
            return;
        }
        let since = wait.since;
        let near = |at: Instant| at.max(since).duration_since(at.min(since)) < TOGETHER;
        let answers = if self.confirmed_at.is_some_and(near) { &mut self.prepared } else { &mut self.plain };
        let took = now.saturating_duration_since(since).as_millis() as u64;
        if change { answers.change.add(took) } else { answers.sentence.add(took) }
    }

    fn ended(&mut self, verdict: Verdict, now: Instant) {
        match verdict {
            Verdict::Confirm => {
                self.confirmed += 1;
                self.confirmed_at = Some(now);
            }
            Verdict::Drop(why) => *self.dropped.entry(why).or_default() += 1,
        }
    }

    fn report(&self, mode: Eager) -> String {
        let mut text = format!("eager: {}\n", mode.name());
        let mut line = |line: String| {
            text.push_str(&line);
            text.push('\n');
        };
        line(format!("requests reported: {}", self.requests));
        line(format!("  bursts in a request: {}", self.bursts.show("")));
        line(format!("  words in a request: {}", self.words.show("")));
        line(format!("  gap between bursts: {}", self.gaps.show("ms")));
        line(format!("  fuse: {}", self.fuses.show("ms")));
        line(format!("  sent without a fuse: {}", self.keyed));
        let (stops, kinds) = named(&self.stops);
        line(format!("  a burning fuse was stopped: {stops} times in {} requests{kinds}", self.stopped));
        let (continued, continuing) = (self.continued, self.continuing);
        line(format!("  a burst continued the words before it: {continued} times in {continuing} requests"));
        line(format!("requests heard: {}", self.said));
        line(format!("  first change: {}", self.plain.change.show("ms")));
        line(format!("  first sentence: {}", self.plain.sentence.show("ms")));
        if mode == Eager::Ready {
            let (dropped, whys) = named(&self.dropped);
            let (started, confirmed) = (self.started, self.confirmed);
            line(format!("early turns: {started} started, {confirmed} confirmed, {dropped} dropped{whys}"));
            line(format!("  first change when prepared: {}", self.prepared.change.show("ms")));
            line(format!("  first sentence when prepared: {}", self.prepared.sentence.show("ms")));
        }
        text
    }
}

/// How many there were in all, and " (edit 2, key 1)": by the name of each kind, which is never anything a person said.
fn named<K: Debug>(counts: &HashMap<K, u64>) -> (u64, String) {
    let mut kinds: Vec<_> = counts.iter().map(|(kind, count)| (format!("{kind:?}").to_lowercase(), count)).collect();
    kinds.sort();
    let kinds: Vec<_> = kinds.iter().map(|(kind, count)| format!("{kind} {count}")).collect();
    let kinds = if kinds.is_empty() { String::new() } else { format!(" ({})", kinds.join(", ")) };
    (counts.values().sum(), kinds)
}

impl Tally {
    fn counts(&self) -> MutexGuard<'_, Counts> {
        // Counting cannot leave the numbers half written, so a panic elsewhere does not spoil them.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A viewport's report about one request.
    pub fn timings(&self, timings: &Timings) {
        let mut counts = self.counts();
        counts.requests += 1;
        counts.bursts.add(timings.bursts.len() as u64);
        counts.words.add(timings.bursts.iter().map(|burst| u64::from(burst.words)).sum());
        // The first burst has nothing before it.
        for burst in timings.bursts.iter().skip(1) {
            counts.gaps.add(burst.gap.into());
        }
        match timings.fuse {
            0 => counts.keyed += 1,
            fuse => counts.fuses.add(fuse.into()),
        }
        for stopped in &timings.stopped {
            *counts.stops.entry(*stopped).or_default() += 1;
        }
        counts.stopped += u64::from(!timings.stopped.is_empty());
        counts.continued += u64::from(timings.continued);
        counts.continuing += u64::from(timings.continued > 0);
    }

    /// The words of a request have arrived, early or not. Times are counted from here.
    pub fn said(&self) {
        self.counts().said(Instant::now());
    }

    /// A change was carried out. Only the first since `said` counts.
    pub fn changed(&self) {
        self.counts().answered(true, Instant::now());
    }

    /// A sentence of the answer is complete. Only the first since `said` counts.
    pub fn spoke(&self) {
        self.counts().answered(false, Instant::now());
    }

    /// An early turn was started.
    pub fn started(&self) {
        self.counts().started += 1;
    }

    /// An early turn was confirmed, or dropped and why.
    pub fn ended(&self, verdict: Verdict) {
        self.counts().ended(verdict, Instant::now());
    }

    /// Everything counted so far, as text for `GET /early`.
    pub fn report(&self, mode: Eager) -> String {
        self.counts().report(mode)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json};

    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn requests_are_counted_by_how_their_words_came() {
        let tally = Tally::default();
        let first = json!({"request": 1, "fuse": 740, "stopped": ["edit", "key", "edit"], "continued": 2,
            "bursts": [{"words": 4, "gap": 0}, {"words": 3, "gap": 900}, {"words": 2, "gap": 300}]});
        tally.timings(&from_value(first).unwrap());
        // Sent by a key: one burst, no fuse, nothing stopped.
        tally.timings(&from_value(json!({"request": 2, "bursts": [{"words": 5, "gap": 0}]})).unwrap());
        let report = tally.report(Eager::Measure);
        for line in [
            "eager: measure\n",
            "requests reported: 2\n",
            "  bursts in a request: 2.0 on average, 1 to 3 (2 times)\n",
            "  words in a request: 7.0 on average, 5 to 9 (2 times)\n",
            "  gap between bursts: 600 ms on average, 300 to 900 (2 times)\n",
            "  fuse: 740 ms on average, 740 to 740 (1 times)\n",
            "  sent without a fuse: 1\n",
            "  a burning fuse was stopped: 3 times in 1 requests (edit 2, key 1)\n",
            "  a burst continued the words before it: 2 times in 1 requests\n",
            "requests heard: 0\n",
            "  first change: never\n",
        ] {
            assert!(report.contains(line), "no {line:?} in:\n{report}");
        }
        // Early turns belong to `ready`.
        assert!(!report.contains("early turns"), "{report}");
    }

    #[test]
    fn only_the_first_change_and_the_first_sentence_after_the_words_count() {
        let mut counts = Counts::default();
        let start = Instant::now();
        // Nothing was asked yet, so this is nobody's answer.
        counts.answered(true, start);
        counts.said(start);
        counts.answered(false, start + ms(800));
        counts.answered(true, start + ms(1500));
        counts.answered(true, start + ms(1900));
        counts.answered(false, start + ms(2500));
        counts.said(start + ms(5000));
        counts.answered(true, start + ms(5500));
        let report = counts.report(Eager::Measure);
        assert!(report.contains("requests heard: 2\n"), "{report}");
        assert!(report.contains("  first change: 1000 ms on average, 500 to 1500 (2 times)\n"), "{report}");
        assert!(report.contains("  first sentence: 800 ms on average, 800 to 800 (1 times)\n"), "{report}");
    }

    #[test]
    fn early_turns_are_counted_by_how_they_ended_and_their_answers_apart() {
        let mut counts = Counts::default();
        let start = Instant::now();
        // Dropped: the gate counts the final words, and then they go the ordinary way and are counted again.
        counts.started += 1;
        counts.ended(Verdict::Drop(Why::Text), start);
        counts.said(start);
        counts.said(start + ms(1));
        counts.answered(true, start + ms(2000));
        // Confirmed: what was prepared is carried out at once.
        counts.started += 1;
        counts.said(start + ms(9000));
        counts.ended(Verdict::Confirm, start + ms(9000));
        counts.answered(true, start + ms(9040));
        counts.answered(false, start + ms(9300));
        // Dropped before any final words, and then an ordinary request.
        counts.started += 1;
        counts.ended(Verdict::Drop(Why::Expired), start + ms(15_000));
        counts.ended(Verdict::Drop(Why::Text), start + ms(15_000));
        counts.said(start + ms(20_000));
        counts.answered(true, start + ms(23_000));
        let report = counts.report(Eager::Ready);
        for line in [
            "requests heard: 3\n",
            "  first change: 2500 ms on average, 2000 to 3000 (2 times)\n",
            "  first sentence: never\n",
            "early turns: 3 started, 1 confirmed, 3 dropped (expired 1, text 2)\n",
            "  first change when prepared: 40 ms on average, 40 to 40 (1 times)\n",
            "  first sentence when prepared: 300 ms on average, 300 to 300 (1 times)\n",
        ] {
            assert!(report.contains(line), "no {line:?} in:\n{report}");
        }
    }

    #[test]
    fn nothing_a_person_said_reaches_the_report() {
        let tally = Tally::default();
        // A viewport that sends more than numbers: none of it is read, and an unknown reason is just another one.
        let report = json!({"request": 7, "text": "Budget", "pointed": [{"id": "Confirm"}], "fuse": 560,
            "bursts": [{"words": 2, "gap": 0, "text": "Form"}], "stopped": ["Sign-up"]});
        tally.timings(&from_value(report).unwrap());
        tally.said();
        tally.changed();
        tally.spoke();
        tally.started();
        tally.ended(Verdict::Drop(Why::Pointing));
        tally.ended(Verdict::Confirm);
        let report = tally.report(Eager::Ready);
        assert!(report.contains("stopped: 1 times in 1 requests (other 1)\n"), "{report}");
        assert!(report.contains("early turns: 1 started, 1 confirmed, 1 dropped (pointing 1)\n"), "{report}");
        for word in ["Budget", "Confirm", "Form", "Sign-up"] {
            assert!(!report.contains(word), "{word:?} in:\n{report}");
        }
    }
}
