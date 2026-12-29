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

use std::collections::{BTreeMap, VecDeque};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use serde::Deserialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::hub::Hub;

/// Rows on a page. Few and large, so that a number is said or hit without care.
pub const ROWS: usize = 6;

/// A longer line is dropped before it is decoded.
pub const LONGEST_LINE: usize = 64 * 1024;
/// An id is sent to the page with its row and comes back with a click, so a line whose id is longer is dropped.
pub const LONGEST_ID: usize = 200;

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

/// Takes every `--feed VALUE` out of the arguments of the canvas, and gives the feeds and what is left. A feed is given
/// when the canvas starts and in no other way, so it is no setting and is taken before those are read.
pub fn arguments(mut args: impl Iterator<Item = String>) -> anyhow::Result<(Vec<Source>, Vec<String>)> {
    let (mut sources, mut rest) = (Vec::new(), Vec::new());
    while let Some(arg) = args.next() {
        if arg == "--feed" {
            sources.push(flag(&args.next().context("--feed needs a value")?)?);
        } else {
            rest.push(arg);
        }
    }
    Ok((sources, rest))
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
    if message.id.is_empty() || message.id.len() > LONGEST_ID {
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
    /// The feed was started with the canvas, and its program runs or has finished. Not while a program that stopped
    /// waits to be started again, and never for one that cannot run.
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

/// How many rows of a feed are kept, gaps among them. Older ones go; a page that shows them keeps its own.
pub const KEPT: usize = 1000;

/// What the kept rows of a feed may weigh together, so that long messages go earlier than short ones.
pub const KEPT_BYTES: usize = 4 * 1024 * 1024;

/// The pause before a source that stopped is started again. It doubles with every stop, up to `LONGEST_PAUSE`.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

/// The windows hear of new messages at most this often, however fast a source prints.
const BETWEEN_PICTURES: Duration = Duration::from_millis(100);

fn weight(row: &Row) -> usize {
    row.id.len() + row.from.len() + row.text.len() + row.at.as_ref().map_or(0, String::len)
}

#[derive(Default)]
struct Feed {
    /// What is kept, oldest first.
    entries: VecDeque<Row>,
    /// How many older rows went. A row's position counts from the first that ever came, so that it stays what it is
    /// when the front is cut.
    cut: u64,
    bytes: usize,
    connected: bool,
    gaps: u64,
}

impl Feed {
    /// The position after the last row.
    fn end(&self) -> u64 {
        self.cut + self.entries.len() as u64
    }

    /// Where the page of the latest rows begins.
    fn latest(&self) -> u64 {
        self.end().saturating_sub(ROWS as u64).max(self.cut)
    }

    fn at(&self, position: u64) -> Option<&Row> {
        self.entries.get(usize::try_from(position.checked_sub(self.cut)?).ok()?)
    }

    /// A message by its id. A gap is never meant, whatever a source calls its messages.
    fn message(&mut self, id: &str) -> Option<&mut Row> {
        self.entries.iter_mut().rev().find(|entry| entry.kind != RowKind::Gap && entry.id == id)
    }

    fn push(&mut self, row: Row) {
        self.bytes += weight(&row);
        self.entries.push_back(row);
        self.trim();
    }

    /// Lets the oldest rows go until what is kept is within its bounds.
    fn trim(&mut self) {
        while self.entries.len() > KEPT || self.bytes > KEPT_BYTES {
            let Some(old) = self.entries.pop_front() else { break };
            self.bytes -= weight(&old);
            self.cut += 1;
        }
    }
}

/// The page one surface shows.
#[derive(Default)]
struct View {
    feed: String,
    /// The position of the first row of the page.
    start: u64,
    /// The position of the row that is open.
    open: Option<u64>,
    /// 0 asks for a new one with the next look.
    rev: u64,
    /// The rows as they were when `rev` was given. A row that the feed no longer keeps is shown from here.
    rows: Vec<Row>,
}

#[derive(Default)]
struct Store {
    feeds: BTreeMap<String, Feed>,
    /// By surface.
    views: BTreeMap<String, View>,
    revs: u64,
}

impl Store {
    fn page(&mut self, surface: &str, feed: &str) -> Page {
        let Some(source) = self.feeds.get(feed) else {
            return Page { source: feed.to_owned(), ..Page::default() };
        };
        let view = self.views.entry(surface.to_owned()).or_default();
        if view.feed != feed {
            *view = View { feed: feed.to_owned(), start: source.latest(), ..View::default() };
        }
        let end = (view.start + ROWS as u64).min(source.end());
        let shown = match view.open {
            Some(open) => open..(open + 1).min(end),
            None => view.start..end,
        };
        let row = |position: u64| {
            let n = (position - view.start + 1) as u32;
            let row = source.at(position).or_else(|| view.rows.iter().find(|row| row.n == n))?;
            Some(Row { n, ..row.clone() })
        };
        let rows: Vec<Row> = shown.filter_map(row).collect();
        if view.rev == 0 || rows != view.rows {
            self.revs += 1;
            (view.rev, view.rows) = (self.revs, rows.clone());
        }
        Page {
            rev: view.rev,
            source: feed.to_owned(),
            connected: source.connected,
            since: source.entries.iter().find_map(|entry| entry.at.clone()),
            kept: source.entries.iter().filter(|entry| entry.kind != RowKind::Gap).count(),
            newer: (source.end() - end) as usize,
            open: view.open.is_some(),
            rows,
        }
    }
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

    /// Adds a feed without a program, for a test that fills it by hand.
    #[cfg(test)]
    pub fn add(&self, feed: &str) {
        self.connect(feed, true);
    }

    /// Says whether the program of a feed runs. The feed is there from the first word about it.
    fn connect(&self, feed: &str, connected: bool) {
        self.store().feeds.entry(feed.to_owned()).or_default().connected = connected;
    }

    /// Takes in a line of a source. The caller tells the windows with `Hub::refresh`, after this has returned.
    ///
    /// A message whose id is kept already takes that one's place, where it stands: it was edited. A withdrawn one keeps
    /// its place and loses its text, also on a page that still shows it after the feed let it go.
    pub fn take(&self, feed: &str, line: Line) {
        let store = &mut *self.store();
        let Some(source) = store.feeds.get_mut(feed) else { return };
        match line {
            Line::Message(Message { id, from, text, at }) => {
                let row = Row { n: 0, kind: RowKind::Message, id, from, at, text };
                match source.message(&row.id) {
                    Some(entry) => {
                        let before = weight(entry);
                        *entry = row;
                        let after = weight(entry);
                        source.bytes = source.bytes - before + after;
                        source.trim();
                    }
                    None => source.push(row),
                }
            }
            Line::Gone(id) => {
                if let Some(entry) = source.message(&id) {
                    let lighter = entry.text.len();
                    (entry.kind, entry.text) = (RowKind::Gone, String::new());
                    source.bytes -= lighter;
                }
                for view in store.views.values_mut().filter(|view| view.feed == feed) {
                    let shown = view.rows.iter_mut().filter(|row| row.kind == RowKind::Message && row.id == id);
                    for row in shown {
                        (row.kind, row.text, view.rev) = (RowKind::Gone, String::new(), 0);
                    }
                }
            }
        }
    }

    /// Notes that the source of a feed stopped, so that the page says where messages may be missing. A source that
    /// stops again and again leaves one row, not many, and one that never printed anything leaves none.
    pub fn gap(&self, feed: &str) {
        let mut store = self.store();
        let Some(feed) = store.feeds.get_mut(feed) else { return };
        if feed.entries.back().is_none_or(|last| last.kind == RowKind::Gap) {
            return;
        }
        feed.gaps += 1;
        let id = format!("gap-{}", feed.gaps);
        feed.push(Row { kind: RowKind::Gap, id, ..Row::default() });
    }

    /// Another document was opened: the pages of the surfaces that were put away are dropped, open rows with them. A
    /// surface of the next document begins at the latest messages, also when it has the name of one that was left, and
    /// its page has a revision that no page before it had.
    pub fn put_away(&self) {
        self.store().views.clear();
    }

    /// The page that a surface shows of a feed. The first look is at the latest messages; after that it stays where it is
    /// until it is turned, and only fills up if it has room. Without the feed it is not connected and empty.
    pub fn page(&self, surface: &str, feed: &str) -> Page {
        self.store().page(surface, feed)
    }

    /// Turns the page of a surface, and returns the new one. The caller tells the windows with `Hub::refresh`. This is no
    /// edit: nothing is saved and there is nothing to undo.
    ///
    /// `seen` is the revision of the page that a row number was said about. With it, nothing is turned unless the page
    /// is still that one, and that is looked at in the same breath as the turn.
    pub fn turn(&self, surface: &str, feed: &str, to: Turn, seen: Option<u64>) -> Result<Page, Refusal> {
        self.granted(feed, Grant::Show)?;
        let store = &mut *self.store();
        let before = store.page(surface, feed);
        if seen.is_some_and(|seen| seen != before.rev) {
            return Err(Refusal::Changed);
        }
        let (Some(source), Some(view)) = (store.feeds.get(feed), store.views.get_mut(surface)) else {
            return Err(Refusal::NoFeed(feed.to_owned()));
        };
        let (oldest, latest, rows) = (source.cut, source.latest(), ROWS as u64);
        if let Turn::Open(n) = to {
            let row = before.rows.iter().find(|row| row.n == n).ok_or(Refusal::NoRow(n))?;
            view.open = Some(view.start + u64::from(row.n) - 1);
        } else {
            // Any other turn closes an open row, and that alone is a turn.
            let was_open = view.open.take().is_some();
            let start = match to {
                Turn::Latest if view.start < latest => latest,
                Turn::Later if view.start < latest => (view.start + rows).min(latest),
                Turn::Earlier if view.start > oldest => view.start.saturating_sub(rows),
                _ if was_open => view.start,
                _ => return Err(Refusal::NoFurther),
            };
            // Never to where nothing is kept any more.
            view.start = start.max(oldest);
        }
        view.rev = 0;
        Ok(store.page(surface, feed))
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

/// Starts the feeds that were named at startup, each with its program, inside the runtime. From then on the hub's store
/// has them, whether or not their programs can run.
pub fn start(hub: &Arc<Hub>, sources: Vec<Source>) {
    start_with(hub, sources, FIRST_PAUSE);
}

fn start_with(hub: &Arc<Hub>, sources: Vec<Source>, pause: Duration) {
    let (feeds, news) = (hub.feeds(), Arc::new(Notify::new()));
    let mut any = false;
    for source in sources {
        if feeds.names().contains(&source.name) {
            eprintln!("feed {}: named twice, and only the first is started", source.name);
            continue;
        }
        feeds.connect(&source.name, false);
        tokio::spawn(run(feeds.clone(), source, news.clone(), pause));
        any = true;
    }
    if !any {
        return;
    }
    // One picture for whatever came in the meantime, and never while the store is locked.
    let hub = hub.clone();
    tokio::spawn(async move {
        loop {
            news.notified().await;
            hub.refresh();
            tokio::time::sleep(BETWEEN_PICTURES).await;
        }
    });
}

/// Runs the program of a feed for as long as the canvas does, and starts it again when it stops, unless it finished
/// (0) or cannot run as it is set up (2, or a program that cannot be started).
async fn run(feeds: Arc<Feeds>, source: Source, news: Arc<Notify>, first: Duration) {
    let name = source.name.as_str();
    let mut pause = first;
    loop {
        let began = Instant::now();
        let ended = play(&feeds, &source, &news).await;
        let again = match ended {
            // What a finished source printed is whole, and stays as it is.
            Ok(Some(0)) => return,
            Ok(Some(2)) => {
                eprintln!("feed {name}: cannot run as it is set up, and is not connected");
                false
            }
            Err(error) => {
                eprintln!("feed {name}: {} cannot be started: {error}", source.command[0]);
                false
            }
            Ok(_) => {
                eprintln!("feed {name}: stopped, and starts again in {pause:?}");
                true
            }
        };
        feeds.connect(name, false);
        if again {
            feeds.gap(name);
        }
        news.notify_one();
        if !again {
            return;
        }
        tokio::time::sleep(pause).await;
        // A source that ran for a good while is not one that keeps falling over.
        pause = if began.elapsed() > LONGEST_PAUSE + pause { first } else { (pause * 2).min(LONGEST_PAUSE) };
    }
}

/// Runs the program once and takes in what it prints. Returns how it ended.
async fn play(feeds: &Feeds, source: &Source, news: &Notify) -> std::io::Result<Option<i32>> {
    let name = source.name.as_str();
    let mut child = launch(source)?;
    // Held until the program has ended, and never written to.
    let _input = child.stdin.take();
    feeds.connect(name, true);
    news.notify_one();
    if let Some(errors) = child.stderr.take() {
        tokio::spawn(pass_on(name.to_owned(), BufReader::new(errors)));
    }
    let mut dropped = false;
    if let Some(output) = child.stdout.take() {
        let (mut output, mut line) = (BufReader::new(output), Vec::new());
        // An output that cannot be read any more is one that ended.
        while let Ok(Some(fits)) = read_line(&mut output, &mut line).await {
            let decoded = if fits { std::str::from_utf8(&line).ok().and_then(parse) } else { None };
            match decoded {
                Some(line) => {
                    feeds.take(name, line);
                    news.notify_one();
                }
                // Said once, and without the line: it is somebody's message, or as long as it likes.
                None if !dropped && (!fits || !line.iter().all(u8::is_ascii_whitespace)) => {
                    dropped = true;
                    eprintln!("feed {name}: a line that is no message was dropped (feeds/README.md)");
                }
                None => {}
            }
        }
    }
    Ok(child.wait().await.ok().and_then(|status| status.code()))
}

/// Starts the program of a source. Its standard input is a pipe that the canvas keeps open and writes nothing to. When
/// the canvas is gone, however it went, the pipe ends, and a source ends with it (`feeds/input.js`): after a kill or a
/// crash nothing here could stop it any more.
fn launch(source: &Source) -> std::io::Result<tokio::process::Child> {
    Command::new(&source.command[0])
        .args(&source.command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

/// What a source writes for the person goes to the canvas's own errors, with the feed's name. No model sees it.
async fn pass_on(name: String, mut errors: impl AsyncBufRead + Unpin) {
    let mut line = Vec::new();
    while let Ok(Some(fits)) = read_line(&mut errors, &mut line).await {
        if fits {
            eprintln!("feed {name}: {}", String::from_utf8_lossy(&line).trim_end());
        }
    }
}

/// Reads the next line into `line`, without its end. `None` when nothing is left. `Some(false)` for a line that is
/// longer than `LONGEST_LINE`: it is read past and not held, so `line` is empty then.
async fn read_line(reader: &mut (impl AsyncBufRead + Unpin), line: &mut Vec<u8>) -> std::io::Result<Option<bool>> {
    line.clear();
    let (mut fits, mut any) = (true, false);
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(any.then_some(fits));
        }
        any = true;
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if fits && line.len() + part.len() <= LONGEST_LINE {
            line.extend_from_slice(part);
        } else {
            fits = false;
            *line = Vec::new();
        }
        let read = end.map_or(chunk.len(), |end| end + 1);
        reader.consume(read);
        if end.is_some() {
            return Ok(Some(fits));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use serde_json::json;
    use tokio::io::AsyncReadExt;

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

    fn message(id: &str, text: &str) -> Line {
        Line::Message(Message { id: id.into(), from: "Sam".into(), text: text.into(), at: None })
    }

    fn texts(page: &Page) -> Vec<&str> {
        page.rows.iter().map(|row| row.text.as_str()).collect()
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
        let long = format!(r#"{{"id":"{}","from":"Sam","text":"x"}}"#, "x".repeat(LONGEST_ID + 1));
        assert_eq!(parse(&long), None);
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
        assert_eq!(texts(&page), ["c", "d", "e", "f", "g", "h"]);
        assert_eq!((page.rows[0].n, page.kept, page.newer, page.connected), (1, 8, 0, true));
        feeds.take("team", parse(r#"{"id":"m9","text":"i"}"#).unwrap());
        let later = feeds.page("s", "team");
        assert_eq!((later.rev, later.newer, &later.rows), (page.rev, 1, &page.rows));
        let latest = feeds.turn("s", "team", Turn::Latest, None).unwrap();
        assert_eq!((latest.rows[5].text.as_str(), latest.newer), ("i", 0));
        assert_ne!(latest.rev, page.rev);
        assert_eq!(feeds.turn("s", "team", Turn::Latest, None), Err(Refusal::NoFurther));
    }

    #[test]
    fn three_hundred_arrivals_leave_the_page_as_it_is() {
        let feeds = filled("team", &["a", "b", "c", "d", "e", "f", "g", "h"]);
        let page = feeds.page("s", "team");
        for i in 0..300 {
            feeds.take("team", message(&format!("n{i}"), "Budget"));
            let now = feeds.page("s", "team");
            assert_eq!((now.rev, &now.rows, now.newer), (page.rev, &page.rows, i + 1));
        }
        assert_eq!(feeds.page("s", "team").kept, 308);
        // Another surface that looks for the first time sees the latest, and does not disturb the first.
        assert_eq!(feeds.page("t", "team").rows[5].id, "n299");
        assert_eq!(feeds.page("s", "team").rev, page.rev);
    }

    #[test]
    fn a_page_that_is_not_full_fills_up_and_then_stays() {
        let feeds = filled("team", &["a", "b", "c", "d"]);
        let page = feeds.page("s", "team");
        feeds.take("team", message("m5", "e"));
        let fuller = feeds.page("s", "team");
        assert_eq!(texts(&fuller), ["a", "b", "c", "d", "e"]);
        assert_eq!(fuller.rows[..4], page.rows[..]);
        assert_ne!(fuller.rev, page.rev);
        feeds.take("team", message("m6", "f"));
        let full = feeds.page("s", "team");
        feeds.take("team", message("m7", "g"));
        let after = feeds.page("s", "team");
        assert_eq!((after.rev, &after.rows, after.newer), (full.rev, &full.rows, 1));
    }

    #[test]
    fn a_page_keeps_its_rows_when_old_messages_go() {
        let feeds = filled("team", &["a", "b", "c", "d", "e", "f"]);
        let page = feeds.page("s", "team");
        for i in 0..KEPT + 10 {
            let at = format!("2026-01-28T{:02}:{:02}:00+01:00", i / 60, i % 60);
            feeds.take("team", Line::Message(Message { id: format!("n{i}"), at: Some(at), ..Message::default() }));
        }
        let now = feeds.page("s", "team");
        assert_eq!((now.rev, &now.rows), (page.rev, &page.rows), "the page is what the person saw");
        assert_eq!((now.kept, now.newer), (KEPT, KEPT + 10));
        assert_eq!(now.since.as_deref(), Some("2026-01-28T00:10:00+01:00"), "the oldest that is kept");
        assert_eq!(feeds.pick("s", "team", page.rev, &[2]).unwrap()[0].text, "b");
        // A withdrawal reaches a row that only the page still has.
        feeds.take("team", Line::Gone("m2".into()));
        let withdrawn = feeds.page("s", "team");
        assert_ne!(withdrawn.rev, page.rev);
        let row = &withdrawn.rows[1];
        assert_eq!((row.kind, row.text.as_str(), row.n), (RowKind::Gone, "", 2));
        assert_eq!(feeds.turn("s", "team", Turn::Earlier, None), Err(Refusal::NoFurther));
        let later = feeds.turn("s", "team", Turn::Later, None).unwrap();
        assert_eq!((later.rows.len(), later.rows[0].id.as_str(), later.rows[0].n), (ROWS, "n10", 1));
        assert_eq!(
            feeds.turn("s", "team", Turn::Earlier, None),
            Err(Refusal::NoFurther),
            "what went does not come back"
        );
    }

    #[test]
    fn long_messages_go_before_there_are_too_many_bytes() {
        let feeds = filled("team", &[]);
        let long = "x".repeat(KEPT_BYTES / 4);
        for i in 0..9 {
            feeds.take("team", message(&format!("m{i}"), &long));
        }
        let page = feeds.page("s", "team");
        assert_eq!((page.kept, page.rows.last().unwrap().id.as_str()), (3, "m8"));
        // An edit that makes a message short gives the room back.
        feeds.take("team", message("m8", "Budget"));
        feeds.take("team", message("m9", &long));
        assert_eq!(feeds.page("s", "team").kept, 4);
        // An edit that makes messages long lets the oldest go at once, and not with the next message.
        let short = filled("team", &["a", "b", "c", "d", "e", "f"]);
        for i in 1..=6 {
            short.take("team", message(&format!("m{i}"), &long));
        }
        assert_eq!(short.page("t", "team").kept, 3);
    }

    #[test]
    fn a_row_is_opened_only_on_the_page_that_was_seen() {
        let feeds = filled("team", &["a", "b", "c"]);
        let page = feeds.page("s", "team");
        feeds.take("team", message("m2", "Budget"));
        assert_eq!(feeds.turn("s", "team", Turn::Open(2), Some(page.rev)), Err(Refusal::Changed));
        let now = feeds.page("s", "team");
        assert!(feeds.turn("s", "team", Turn::Open(2), Some(now.rev)).unwrap().open);
    }

    #[test]
    fn the_same_id_again_takes_the_place_of_the_message() {
        let feeds = filled("team", &["a", "b", "c"]);
        let page = feeds.page("s", "team");
        feeds.take("team", message("m2", "Budget"));
        let edited = feeds.page("s", "team");
        assert_eq!((texts(&edited), edited.kept), (vec!["a", "Budget", "c"], 3));
        assert_ne!(edited.rev, page.rev);
        assert_eq!(feeds.pick("s", "team", page.rev, &[2]), Err(Refusal::Changed));
        // A withdrawn message that is printed again is a message again, in its place.
        feeds.take("team", Line::Gone("m1".into()));
        assert_eq!(feeds.page("s", "team").rows[0].kind, RowKind::Gone);
        feeds.take("team", message("m1", "Form"));
        assert_eq!(texts(&feeds.page("s", "team")), ["Form", "Budget", "c"]);
    }

    #[test]
    fn a_gap_is_one_row_however_often_the_source_stops() {
        let feeds = filled("team", &[]);
        feeds.gap("team");
        assert!(feeds.page("s", "team").rows.is_empty(), "nothing came before it");
        feeds.take("team", message("1", "Form"));
        feeds.gap("team");
        feeds.gap("team");
        // Whatever a source calls its messages, none of them is the gap.
        feeds.take("team", message("gap-1", "Confirm"));
        feeds.gap("team");
        let page = feeds.page("s", "team");
        let kinds: Vec<_> = page.rows.iter().map(|row| row.kind).collect();
        assert_eq!(kinds, [RowKind::Message, RowKind::Gap, RowKind::Message, RowKind::Gap]);
        assert_eq!((page.kept, page.rows[1].n, page.rows[1].text.as_str()), (2, 2, ""));
        assert_ne!(page.rows[1].id, page.rows[3].id);
        assert_eq!(feeds.pick("s", "team", page.rev, &[1, 2]), Err(Refusal::Gap(2)));
    }

    #[test]
    fn every_turn_makes_a_new_page_and_an_open_row_keeps_its_number() {
        let feeds = filled("team", &["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n"]);
        let page = feeds.page("s", "team");
        assert_eq!(texts(&page), ["i", "j", "k", "l", "m", "n"]);
        assert_eq!(feeds.turn("s", "team", Turn::Later, None), Err(Refusal::NoFurther));
        let earlier = feeds.turn("s", "team", Turn::Earlier, None).unwrap();
        assert_eq!((texts(&earlier), earlier.newer), (vec!["c", "d", "e", "f", "g", "h"], 6));
        let first = feeds.turn("s", "team", Turn::Earlier, None).unwrap();
        assert_eq!((texts(&first), first.newer), (vec!["a", "b", "c", "d", "e", "f"], 8));
        assert_eq!(feeds.turn("s", "team", Turn::Earlier, None), Err(Refusal::NoFurther));
        assert_eq!(feeds.turn("s", "team", Turn::Open(7), None), Err(Refusal::NoRow(7)));
        let open = feeds.turn("s", "team", Turn::Open(4), None).unwrap();
        assert_eq!((open.open, open.rows.len(), open.rows[0].n, open.rows[0].text.as_str()), (true, 1, 4, "d"));
        assert_eq!(open.newer, first.newer);
        assert_eq!(feeds.pick("s", "team", open.rev, &[4]).unwrap()[0].text, "d");
        assert_eq!(feeds.pick("s", "team", open.rev, &[1]), Err(Refusal::NoRow(1)));
        // Turning a way that leads nowhere still closes the row.
        let closed = feeds.turn("s", "team", Turn::Earlier, None).unwrap();
        assert_eq!((closed.open, &closed.rows), (false, &first.rows));
        let later = feeds.turn("s", "team", Turn::Later, None).unwrap();
        assert_eq!(texts(&later), ["g", "h", "i", "j", "k", "l"]);
        let revs = [page.rev, earlier.rev, first.rev, open.rev, closed.rev, later.rev];
        assert!(revs.windows(2).all(|pair| pair[0] < pair[1]), "{revs:?}");
        // A page of one row is another page when that row is open.
        let one = filled("team", &["a"]);
        let (page, open) = (one.page("s", "team"), one.turn("s", "team", Turn::Open(1), None).unwrap());
        assert_ne!(page.rev, open.rev);
        assert_eq!(one.turn("s", "other", Turn::Latest, None), Err(Refusal::NoFeed("other".into())));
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
        assert_eq!((now.rows[1].n, now.rows[1].from.as_str(), now.rows[1].text.as_str()), (2, "Sam", ""));
    }

    #[test]
    fn without_a_feed_nothing_is_connected() {
        let feeds = Feeds::default();
        assert!(!feeds.on());
        assert!(!feeds.page("s", "team").connected);
        assert_eq!(feeds.granted("team", Grant::Show), Err(Refusal::NoFeed("team".into())));
    }

    #[tokio::test]
    async fn a_line_without_an_end_is_read_past_and_not_held() {
        let mut text = vec![b'x'; 3 * LONGEST_LINE];
        text.extend_from_slice(b"\nForm\n\nConfirm");
        let (mut reader, mut line) = (BufReader::new(&text[..]), Vec::new());
        assert_eq!(read_line(&mut reader, &mut line).await.unwrap(), Some(false));
        assert_eq!(line.capacity(), 0);
        for expected in ["Form", "", "Confirm"] {
            assert_eq!(read_line(&mut reader, &mut line).await.unwrap(), Some(true));
            assert_eq!(line, expected.as_bytes());
        }
        assert_eq!(read_line(&mut reader, &mut line).await.unwrap(), None);
        // A line of exactly the longest length is still one.
        let exact = vec![b'x'; LONGEST_LINE];
        assert_eq!(read_line(&mut BufReader::new(&exact[..]), &mut line).await.unwrap(), Some(true));
        assert_eq!(line.len(), LONGEST_LINE);
        // A source that never ends its line costs no more than one that does.
        let mut endless = BufReader::new(tokio::io::repeat(b'x').take(64 * 1024 * 1024));
        assert_eq!(read_line(&mut endless, &mut line).await.unwrap(), Some(false));
        assert_eq!(line.capacity(), 0);
    }

    /// A stand-in source of `feeds/fixtures/store`. The tests run in the folder of the canvas.
    fn played(feed: &str, program: &str, arguments: &[&str]) -> Source {
        let mut command = vec!["bun".to_owned(), format!("feeds/fixtures/store/{program}.js")];
        command.extend(arguments.iter().map(|argument| (*argument).to_owned()));
        Source { name: feed.to_owned(), command }
    }

    /// Waits for something a source brings about, and gives up after ten seconds.
    async fn until(what: &str, mut holds: impl FnMut() -> bool) {
        for _ in 0..1000 {
            if holds() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never came to: {what}");
    }

    const SOON: Duration = Duration::from_millis(20);
    /// Long enough for a source that is started again after `SOON` to have shown it many times over.
    const A_WHILE: Duration = Duration::from_millis(400);

    /// A folder of its own for a test, and the path of a file in it.
    fn scratch(test: &str, file: &str) -> (PathBuf, String) {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-feeds-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(file).to_str().unwrap().to_owned();
        (folder, path)
    }

    #[tokio::test]
    async fn what_is_no_message_is_dropped_and_the_rest_arrives() {
        let hub = Arc::new(Hub::open(None).unwrap());
        start_with(&hub, vec![played("team", "noise", &[])], SOON);
        let feeds = hub.feeds();
        until("both messages", || feeds.page("s", "team").kept == 2).await;
        tokio::time::sleep(A_WHILE).await;
        let page = feeds.page("s", "team");
        assert_eq!((texts(&page), page.kept), (vec!["Form", "Confirm"], 2));
    }

    #[tokio::test]
    async fn a_source_that_dies_comes_back_and_leaves_a_gap() {
        let (folder, mark) = scratch("dies", "mark");
        let hub = Arc::new(Hub::open(None).unwrap());
        start_with(&hub, vec![played("team", "dies", &[&mark])], SOON);
        let feeds = hub.feeds();
        until("the message after the fall", || feeds.page("s", "team").kept == 2).await;
        let page = feeds.page("s", "team");
        let kinds: Vec<_> = page.rows.iter().map(|row| row.kind).collect();
        assert_eq!(kinds, [RowKind::Message, RowKind::Gap, RowKind::Message]);
        assert_eq!((texts(&page), page.connected), (vec!["Form", "", "Confirm"], true));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn a_source_that_finished_is_not_played_again() {
        let hub = Arc::new(Hub::open(None).unwrap());
        start_with(&hub, vec![played("team", "ends", &[])], SOON);
        let feeds = hub.feeds();
        until("both messages", || feeds.page("s", "team").kept == 2).await;
        tokio::time::sleep(A_WHILE).await;
        let page = feeds.page("s", "team");
        assert_eq!((texts(&page), page.kept, page.connected), (vec!["Form", "Confirm"], 2, true));
    }

    #[tokio::test]
    async fn a_source_that_cannot_run_is_not_started_again_and_not_connected() {
        let (folder, mark) = scratch("refuses", "mark");
        let hub = Arc::new(Hub::open(None).unwrap());
        let nowhere = Source { name: "nowhere".into(), command: vec![format!("{mark}-is-no-program")] };
        // The same name twice is one feed, with the first program.
        start_with(&hub, vec![played("team", "refuses", &[&mark]), nowhere, played("team", "ends", &[])], SOON);
        let feeds = hub.feeds();
        assert_eq!(feeds.names(), ["nowhere", "team"]);
        let runs = || std::fs::read_to_string(&mark).unwrap_or_default().lines().count();
        until("its one run", || runs() == 1).await;
        until("not connected", || !feeds.page("s", "team").connected).await;
        tokio::time::sleep(A_WHILE).await;
        let page = feeds.page("s", "team");
        assert_eq!((runs(), page.connected, page.rows.len()), (1, false, 0));
        assert!(feeds.on() && !feeds.page("s", "nowhere").connected);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// What is left of the canvas when it is killed is only that its end of the pipe closes. The played source would go
    /// on for ten minutes, and nothing here stops it.
    #[tokio::test]
    async fn a_source_ends_when_the_canvas_lets_go_of_its_input() {
        let command = ["bun", "feeds/played.js", "feeds/fixtures/standup.jsonl", "--pace", "60000"];
        let source = Source { name: "team".into(), command: command.map(str::to_owned).to_vec() };
        let mut child = launch(&source).unwrap();
        // Taken out, as `play` does: waiting for a program closes an input that is still with it.
        let input = child.stdin.take().expect("its input is a pipe");
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = Vec::new();
        assert_eq!(read_line(&mut output, &mut line).await.unwrap(), Some(true));
        assert!(parse(std::str::from_utf8(&line).unwrap()).is_some());
        // It runs for as long as the input is held.
        let early = tokio::time::timeout(A_WHILE, child.wait()).await;
        assert!(early.is_err(), "it ended while its input was held: {early:?}");
        drop(input);
        let ended = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
        let status = ended.expect("the source went on without the canvas").unwrap();
        assert_eq!(status.code(), Some(0), "it ended by itself, and was not killed");
    }

    /// Another document has surfaces of its own, and may call one as the document before it did.
    #[test]
    fn the_pages_of_a_document_that_was_put_away_are_dropped() {
        let feeds = Feeds::default();
        feeds.add("team");
        (1..=8).for_each(|i| feeds.take("team", message(&format!("m{i}"), &format!("t{i}"))));
        feeds.turn("s", "team", Turn::Earlier, None).unwrap();
        feeds.turn("s", "team", Turn::Open(2), None).unwrap();
        let before = feeds.page("s", "team");
        assert_eq!((texts(&before), before.open), (vec!["t2"], true));
        feeds.put_away();
        let after = feeds.page("s", "team");
        assert_eq!(texts(&after), ["t3", "t4", "t5", "t6", "t7", "t8"]);
        assert!(!after.open && after.rev > before.rev);
        // The feed itself is the canvas's, and keeps what it has.
        assert_eq!((after.kept, feeds.on()), (8, true));
        assert!(matches!(feeds.pick("s", "team", before.rev, &[1]), Err(Refusal::Changed)));
    }

    #[tokio::test]
    async fn a_new_message_is_a_new_picture_and_nothing_else() {
        let (folder, file) = scratch("refresh", "canvas.json");
        let hub = Arc::new(Hub::open(Some(PathBuf::from(&file))).unwrap());
        hub.edit(&[json!({"op": "open", "surface": "s", "module": "board", "title": "Budget"})]).unwrap();
        hub.edit(&[json!({"op": "open", "surface": "t", "module": "board", "title": "Form"})]).unwrap();
        let saved = std::fs::read(&file).unwrap();
        let mut later = hub.watch().1;
        assert!(later.try_recv().is_err());
        hub.refresh();
        assert!(later.try_recv().unwrap().contains("\"type\":\"stage\""));

        start_with(&hub, vec![played("team", "ends", &[])], SOON);
        let feeds = hub.feeds();
        until("both messages", || feeds.page("s", "team").kept == 2).await;
        let mut pictures = 0;
        until("a picture for the windows", || {
            pictures += usize::from(later.try_recv().is_ok_and(|message| message.contains("\"type\":\"stage\"")));
            pictures > 0
        })
        .await;
        tokio::time::sleep(A_WHILE).await;
        assert_eq!(std::fs::read(&file).unwrap(), saved, "nothing of a feed is saved");
        assert!(!String::from_utf8_lossy(&saved).contains("Confirm"));
        // The history is the two steps the person made, and no more.
        assert_eq!([hub.step(true), hub.step(true), hub.step(true)], [true, true, false]);
        assert!(hub.news(&["s".to_owned(), "t".to_owned()]).iter().all(|line| !line.contains("Confirm")));
        drop(hub);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
