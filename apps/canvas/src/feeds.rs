//! Feeds: what other people and programs wrote, shown beside the canvas and never part of it. An experiment.
//!
//! A source is a program that prints one message per line (`feeds/README.md`). What it prints is kept in memory only: it
//! is not in the canvas file, not in the history and not in what the assistant is told. A surface of the module `chat`
//! shows one still page of a feed, and a page only changes when the person turns it.
//!
//! The switch is `--feed NAME=PROGRAM`, at startup only. Without it there is no feed, and everything here refuses.
//!
//! The store has its own lock. It is taken after the hub's, because painting reads a page, and it is never held while a
//! source is read or while the hub is called.

// skeleton: the parts that call this are built at the same time. Remove when they are joined.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, ensure};
use serde::Deserialize;

use crate::hub::Hub;

/// Rows on a page. Few and large, so that a number is said or hit without care.
pub const ROWS: usize = 6;

/// A longer line is dropped before it is decoded.
pub const LONGEST_LINE: usize = 64 * 1024;

/// A feed named at startup, and the program that prints it.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub name: String,
    /// The program and its arguments. No shell reads them.
    pub command: Vec<String>,
}

/// Reads the value of `--feed`: `NAME=PROGRAM`, the program split at spaces as `--voice` does.
pub fn flag(value: &str) -> anyhow::Result<Source> {
    let (name, program) = value.split_once('=').context("--feed needs NAME=PROGRAM")?;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ensure!(plain, "the name of a feed is made of letters, digits, - and _");
    let command: Vec<_> = program.split_whitespace().map(str::to_owned).collect();
    ensure!(!command.is_empty(), "--feed {name}= needs the name of a program");
    Ok(Source { name: name.to_owned(), command })
}

/// One message, as its source printed it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Message {
    /// Names it within its feed, for as long as the source runs.
    pub id: String,
    /// Who wrote it.
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub text: String,
    /// When, as `2026-01-27T09:14:00+01:00`: the time on the wall where it is read. Not every source knows it.
    #[serde(default)]
    pub at: Option<String>,
}

/// A line of a source.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Message(Message),
    /// The message with this id was withdrawn.
    Gone(String),
}

/// Decodes a line, or drops it: too long, no JSON, or without an id.
pub fn parse(line: &str) -> Option<Line> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        gone: bool,
        #[serde(flatten)]
        message: Message,
    }
    if line.len() > LONGEST_LINE {
        return None;
    }
    let Raw { gone, message } = serde_json::from_str(line).ok()?;
    if message.id.is_empty() {
        return None;
    }
    Some(if gone { Line::Gone(message.id) } else { Line::Message(message) })
}

/// A message's time as a person reads it, such as `Tue 09:14`. It is the time that was written, in no other zone.
pub fn when(at: &str) -> Option<String> {
    let number = |range: std::ops::Range<usize>| at.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let (date, time) = ((1..=12).contains(&month) && (1..=31).contains(&day), (0..24).contains(&hour));
    if !date || !time || !(0..60).contains(&minute) {
        return None;
    }
    // Days since 1970-01-01, which was a Thursday.
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day - 719_469;
    let name = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    Some(format!("{name} {hour:02}:{minute:02}"))
}

/// What a row of a page is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RowKind {
    #[default]
    Message,
    /// Its message was withdrawn. The row keeps its place and its number, and has no text any more.
    Gone,
    /// The source stopped and came back here, so messages may be missing.
    Gap,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// What the person says to mean it: 1 for the first row of the page.
    pub n: u32,
    pub kind: RowKind,
    /// The message's id. A gap has one of its own.
    pub id: String,
    pub from: String,
    pub at: Option<String>,
    pub text: String,
}

/// One still page of a feed, as one surface shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// Changes whenever a row of this page does, and with every turn. Whoever acts on rows says which page they saw.
    pub rev: u64,
    /// The feed's name.
    pub source: String,
    /// The feed was started with the canvas, and its program runs.
    pub connected: bool,
    /// The time of the oldest message that is kept.
    pub since: Option<String>,
    /// How many messages are kept.
    pub kept: usize,
    /// How many came after the last row of this page.
    pub newer: usize,
    /// One row is open: it is the only one in `rows`, and is shown in full.
    pub open: bool,
    pub rows: Vec<Row>,
}

/// Where to turn a page to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    Latest,
    Earlier,
    Later,
    /// Shows this row of the page alone and in full. Any other turn closes it.
    Open(u32),
}

/// Why the store did not do what was asked. `chat_tools` has the sentence for each.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// No feed of this name was started with the canvas.
    NoFeed(String),
    /// The page is not the one the person saw when they spoke.
    Changed,
    /// The page has no row of this number.
    NoRow(u32),
    Withdrawn(u32),
    /// The row says that messages are missing, and is none itself.
    Gap(u32),
    /// There is no page further that way.
    NoFurther,
}

/// What may be done with a feed. Reading by a model, sending and steering are not among them yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grant {
    /// Showing its pages on the canvas.
    Show,
    /// Copying rows the person names to a surface, where they are saved and read like anything else.
    Copy,
}

#[derive(Default)]
struct Feed {
    entries: Vec<Row>,
    connected: bool,
}

/// The page one surface shows.
#[derive(Default)]
struct View {
    feed: String,
    /// The first entry on the page.
    start: usize,
    /// The entry that is open.
    open: Option<usize>,
    rev: u64,
    /// The rows as they were when `rev` was given.
    rows: Vec<Row>,
}

#[derive(Default)]
struct Store {
    feeds: BTreeMap<String, Feed>,
    /// By surface.
    views: BTreeMap<String, View>,
    revs: u64,
}

/// Every feed of this canvas. An empty one is the switch being off.
#[derive(Default)]
pub struct Feeds {
    store: Mutex<Store>,
}

impl Feeds {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether any feed was started: the switch.
    pub fn on(&self) -> bool {
        !self.store().feeds.is_empty()
    }

    pub fn names(&self) -> Vec<String> {
        self.store().feeds.keys().cloned().collect()
    }

    /// The one place that decides what may be done with a feed. For now a feed that was named at startup may be shown and
    /// copied from, and nothing else may be done with any.
    // chats (tools): this moves behind `authorize` when the authority lane lands. Every use of a feed asks here, on
    // every call.
    pub fn granted(&self, feed: &str, grant: Grant) -> Result<(), Refusal> {
        match grant {
            Grant::Show | Grant::Copy if self.store().feeds.contains_key(feed) => Ok(()),
            _ => Err(Refusal::NoFeed(feed.to_owned())),
        }
    }

    /// Adds a feed without a program, or says that its program runs again.
    pub fn add(&self, feed: &str) {
        self.store().feeds.entry(feed.to_owned()).or_default().connected = true;
    }

    /// Takes in a line of a source. The caller tells the windows with `Hub::refresh`, after this has returned.
    // skeleton (store): no limit to what is kept yet.
    pub fn take(&self, feed: &str, line: Line) {
        let mut store = self.store();
        let Some(feed) = store.feeds.get_mut(feed) else { return };
        match line {
            Line::Message(Message { id, from, text, at }) => {
                let row = Row { n: 0, kind: RowKind::Message, id, from, at, text };
                match feed.entries.iter_mut().find(|entry| entry.id == row.id) {
                    Some(entry) => *entry = row,
                    None => feed.entries.push(row),
                }
            }
            Line::Gone(id) => {
                if let Some(entry) = feed.entries.iter_mut().find(|entry| entry.id == id) {
                    (entry.kind, entry.text) = (RowKind::Gone, String::new());
                }
            }
        }
    }

    /// Notes that the source of a feed stopped and came back, so that the page says where messages may be missing.
    // skeleton (store): the row is there, its wording and its id are the store's to choose.
    pub fn gap(&self, feed: &str) {
        let mut store = self.store();
        let Some(feed) = store.feeds.get_mut(feed) else { return };
        let id = format!("gap-{}", feed.entries.len());
        feed.entries.push(Row { kind: RowKind::Gap, id, ..Row::default() });
    }

    /// The page that a surface shows of a feed. The first look is at the latest messages; after that it stays where it is
    /// until it is turned, and only fills up if it has room. Without the feed it is not connected and empty.
    pub fn page(&self, surface: &str, feed: &str) -> Page {
        let store = &mut *self.store();
        let Some(source) = store.feeds.get(feed) else {
            return Page { source: feed.to_owned(), ..Page::default() };
        };
        let latest = source.entries.len().saturating_sub(ROWS);
        let view = store.views.entry(surface.to_owned()).or_default();
        if view.feed != feed {
            *view = View { feed: feed.to_owned(), start: latest, ..View::default() };
        }
        let range = match view.open {
            Some(open) => open..(open + 1).min(source.entries.len()),
            None => view.start.min(source.entries.len())..(view.start + ROWS).min(source.entries.len()),
        };
        let numbered = |(i, row): (usize, &Row)| Row { n: (i - view.start + 1) as u32, ..row.clone() };
        let rows: Vec<Row> =
            source.entries.iter().enumerate().skip(range.start).take(range.len()).map(numbered).collect();
        if view.rev == 0 || rows != view.rows {
            store.revs += 1;
            (view.rev, view.rows) = (store.revs, rows.clone());
        }
        Page {
            rev: view.rev,
            source: feed.to_owned(),
            connected: source.connected,
            since: source.entries.iter().find_map(|entry| entry.at.clone()),
            kept: source.entries.iter().filter(|entry| entry.kind != RowKind::Gap).count(),
            newer: source.entries.len() - range.end,
            open: view.open.is_some(),
            rows,
        }
    }

    /// Turns the page of a surface, and returns the new one. The caller tells the windows with `Hub::refresh`. This is no
    /// edit: nothing is saved and there is nothing to undo.
    pub fn turn(&self, surface: &str, feed: &str, to: Turn) -> Result<Page, Refusal> {
        self.granted(feed, Grant::Show)?;
        let before = self.page(surface, feed);
        {
            let store = &mut *self.store();
            let kept = store.feeds.get(feed).map_or(0, |feed| feed.entries.len());
            let view = store.views.entry(surface.to_owned()).or_default();
            let latest = kept.saturating_sub(ROWS);
            if let Turn::Open(n) = to {
                let row = before.rows.iter().find(|row| row.n == n).ok_or(Refusal::NoRow(n))?;
                view.open = Some(view.start + row.n as usize - 1);
            } else {
                // Any other turn closes an open row, and that alone is a turn.
                let was_open = view.open.take().is_some();
                match to {
                    Turn::Latest if view.start < latest => view.start = latest,
                    Turn::Later if view.start < latest => view.start = (view.start + ROWS).min(latest),
                    Turn::Earlier if view.start > 0 => view.start = view.start.saturating_sub(ROWS),
                    _ if was_open => {}
                    _ => return Err(Refusal::NoFurther),
                }
            }
        }
        Ok(self.page(surface, feed))
    }

    /// The messages of these rows, if the surface still shows the page with this revision and every row is a message.
    /// All of them or none.
    pub fn pick(&self, surface: &str, feed: &str, rev: u64, rows: &[u32]) -> Result<Vec<Message>, Refusal> {
        self.granted(feed, Grant::Copy)?;
        let page = self.page(surface, feed);
        if page.rev != rev {
            return Err(Refusal::Changed);
        }
        let message = |n: &u32| {
            let row = page.rows.iter().find(|row| row.n == *n).ok_or(Refusal::NoRow(*n))?;
            match row.kind {
                RowKind::Message => Ok(Message {
                    id: row.id.clone(),
                    from: row.from.clone(),
                    text: row.text.clone(),
                    at: row.at.clone(),
                }),
                RowKind::Gone => Err(Refusal::Withdrawn(*n)),
                RowKind::Gap => Err(Refusal::Gap(*n)),
            }
        };
        rows.iter().map(message).collect()
    }
}

/// Starts the feeds that were named at startup, each with its program. From then on the hub's store has them.
// skeleton (store): the feeds are there, and no program is started yet. Each is to be a child that is read line by line,
// started again with a growing pause unless it ended with 0, with a gap noted and `Hub::refresh` after what it printed.
pub fn start(hub: &Arc<Hub>, sources: Vec<Source>) {
    let feeds = hub.feeds();
    for source in sources {
        feeds.add(&source.name);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A store with one feed that holds these texts, from `Sam`, a minute apart from 09:00 on a Tuesday. The ids are
    /// `m1`, `m2` and so on. For the tests of every part.
    pub fn filled(feed: &str, texts: &[&str]) -> Feeds {
        let feeds = Feeds::default();
        feeds.add(feed);
        for (i, text) in texts.iter().enumerate() {
            let line = format!(
                r#"{{"id":"m{}","from":"Sam","text":{},"at":"2026-01-27T09:{:02}:00+01:00"}}"#,
                i + 1,
                serde_json::Value::from(*text),
                i % 60
            );
            feeds.take(feed, parse(&line).unwrap());
        }
        feeds
    }

    #[test]
    fn a_flag_names_a_feed_and_its_program() {
        let source = flag("team=bun feeds/played.js day.jsonl").unwrap();
        assert_eq!(source.name, "team");
        assert_eq!(source.command, ["bun", "feeds/played.js", "day.jsonl"]);
        for wrong in ["team", "=bun", "team=", "my team=bun"] {
            assert!(flag(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_line_is_a_message_or_a_withdrawal_or_nothing() {
        let message = parse(r#"{"id":"7","from":"Sam","text":"Budget by Friday"}"#);
        assert!(matches!(message, Some(Line::Message(m)) if m.from == "Sam" && m.at.is_none()));
        assert_eq!(parse(r#"{"id":"7","gone":true}"#), Some(Line::Gone("7".into())));
        for wrong in ["", "Budget", r#"{"from":"Sam"}"#, r#"{"id":""}"#] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_time_reads_as_it_was_written() {
        assert_eq!(when("2026-01-27T09:14:00+01:00").as_deref(), Some("Tue 09:14"));
        assert_eq!(when("1970-01-01T00:00:00Z").as_deref(), Some("Thu 00:00"));
        assert_eq!(when("2024-02-29T23:59:00-03:00").as_deref(), Some("Thu 23:59"));
        assert_eq!(when("yesterday"), None);
    }

    #[test]
    fn a_page_stays_while_messages_arrive_and_turns_when_asked() {
        let feeds = filled("team", &["a", "b", "c", "d", "e", "f", "g", "h"]);
        let page = feeds.page("s", "team");
        assert_eq!(page.rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(), ["c", "d", "e", "f", "g", "h"]);
        assert_eq!((page.rows[0].n, page.kept, page.newer, page.connected), (1, 8, 0, true));
        feeds.take("team", parse(r#"{"id":"m9","text":"i"}"#).unwrap());
        let later = feeds.page("s", "team");
        assert_eq!((later.rev, later.newer, &later.rows), (page.rev, 1, &page.rows));
        let latest = feeds.turn("s", "team", Turn::Latest).unwrap();
        assert_eq!((latest.rows[5].text.as_str(), latest.newer), ("i", 0));
        assert_ne!(latest.rev, page.rev);
        assert_eq!(feeds.turn("s", "team", Turn::Latest), Err(Refusal::NoFurther));
    }

    #[test]
    fn only_rows_of_the_page_that_was_seen_are_picked() {
        let feeds = filled("team", &["a", "b", "c"]);
        let page = feeds.page("s", "team");
        assert_eq!(feeds.pick("s", "team", page.rev, &[2]).unwrap()[0].text, "b");
        assert_eq!(feeds.pick("s", "team", page.rev, &[4]), Err(Refusal::NoRow(4)));
        assert_eq!(feeds.pick("s", "other", page.rev, &[1]), Err(Refusal::NoFeed("other".into())));
        feeds.take("team", Line::Gone("m2".into()));
        assert_eq!(feeds.pick("s", "team", page.rev, &[2]), Err(Refusal::Changed));
        let now = feeds.page("s", "team");
        assert_eq!(feeds.pick("s", "team", now.rev, &[1, 2]), Err(Refusal::Withdrawn(2)));
    }

    #[test]
    fn without_a_feed_nothing_is_connected() {
        let feeds = Feeds::default();
        assert!(!feeds.on());
        assert!(!feeds.page("s", "team").connected);
        assert_eq!(feeds.granted("team", Grant::Show), Err(Refusal::NoFeed("team".into())));
    }
}
