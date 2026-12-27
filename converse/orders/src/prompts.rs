//! Writes the message for an order or for news.
//!
//! Workers read pages that anyone may have written, and window titles come from such pages
//! too. Their words must never look like GRUVE's own. A report therefore stands between data
//! marks that it cannot contain, with every line marked as a quotation. What was asked or
//! refused may name such a title, and the reason may repeat what a model made up, so each stands
//! on a marked line of its own. Everything quoted within a line stays within that line.

use gruve_events::{Aloud, Began, Kind, News, OrderFacts, Outcome, Prompting, Words, WorkerId};
use serde::Serialize;
use serde_json::Value;

use crate::worker_name;

/// The most characters of a worker's report that the assistant receives.
pub const REPORT_LIMIT: usize = 12_000;

/// The most characters of anything that stands within a line: a title, a note, a reason.
const LINE_LIMIT: usize = 300;

/// How much of the beginning of a text for reading aloud the assistant sees. The rest is only
/// for the person's ears.
const ALOUD_LIMIT: usize = 200;

/// What the machine cannot know.
#[derive(Clone, Debug, Default)]
pub struct Surroundings {
    /// The window the person was in when they began to speak.
    pub window: Option<WindowThen>,
    /// Only present if a matching image accompanies this order.
    pub screen_corner: Option<&'static str>,
    /// The workers that the message may mention.
    pub workers: Vec<WorkerFacts>,
    /// Random and new for each message.
    pub data_mark: String,
}

#[derive(Clone, Debug)]
pub struct WindowThen {
    pub xid: u32,
    pub pid: Option<u32>,
    pub title: String,
    pub program: String,
}

#[derive(Clone, Debug)]
pub struct WorkerFacts {
    pub worker: WorkerId,
    pub kind: Kind,
    pub running_seconds: u64,
    /// Its latest progress.
    pub last_line: Option<String>,
}

impl Surroundings {
    fn find_worker(&self, worker: WorkerId) -> Option<&WorkerFacts> {
        self.workers.iter().find(|facts| facts.worker == worker)
    }

    /// `w1 scout`, or `w1` if nothing more is known about it.
    fn describe(&self, worker: WorkerId) -> String {
        let name = worker_name(worker);
        match self.find_worker(worker) {
            Some(facts) => format!("{name} {}", name_choice(facts.kind)),
            None => name,
        }
    }
}

/// The name that the tools use for a state or a kind.
fn name_choice(choice: impl Serialize) -> String {
    match serde_json::to_value(choice) {
        Ok(Value::String(name)) => name,
        other => unreachable!("states and kinds are written as plain names, not {other:?}"),
    }
}

/// Cuts text and puts it on one line. Line breaks of every kind count as spaces.
fn make_one_line(text: &str, most_characters: usize) -> String {
    let (beginning, ending) = match text.char_indices().nth(most_characters) {
        Some((end, _)) => (&text[..end], "…"),
        None => (text, ""),
    };
    let words: Vec<_> = beginning
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ") + ending
}

/// Text in quotation marks that it cannot close itself.
fn quote(text: &str, most_characters: usize) -> String {
    let line = make_one_line(text, most_characters).replace('"', "'");
    format!("\"{line}\"")
}

/// The first characters of a text, and how many it has in all if some are missing.
fn cut_report(report: &str) -> (&str, Option<usize>) {
    match report.char_indices().nth(REPORT_LIMIT) {
        Some((end, _)) => (&report[..end], Some(report.chars().count())),
        None => (report, None),
    }
}

/// Marks every line as a quotation. A list of what a false heading may look like would never be
/// complete.
fn quote_lines(report: &str) -> String {
    let lines: Vec<_> = report
        .replace("\r\n", "\n")
        .split([
            '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
        ])
        .map(|line| format!("> {line}"))
        .collect();
    lines.join("\n")
}

/// Cuts text and puts it on one line that is marked as a quotation. Unlike quotation marks, it
/// has no end that the text could imitate.
fn quote_on_one_line(text: &str) -> String {
    format!("> {}", make_one_line(text, LINE_LIMIT))
}

/// The reports that a message passes on.
fn find_reports(news: &[News]) -> impl Iterator<Item = &str> {
    news.iter().filter_map(|item| match item {
        News::Worker {
            report,
            from_before: false,
            ..
        } => Some(cut_report(report).0),
        _ => None,
    })
}

/// A mark that none of the reports contains, whatever a worker has guessed.
fn make_unforgeable(mark: &str, news: &[News]) -> String {
    let is_free = |mark: &String| find_reports(news).all(|report| !report.contains(mark));
    let numbered = (2_u32..).map(|number| format!("{mark}-{number}"));

    std::iter::once(mark.to_owned())
        .chain(numbered)
        .find(is_free)
        .expect("a report is too short to contain every number")
}

fn name_beginning(began: Began) -> String {
    match began {
        Began::Wake(_) => "wake".to_owned(),
        Began::Window(_) => "window".to_owned(),
        Began::Continuation(utt) => format!("continuation of {}", utt.0),
        Began::Key => "key".to_owned(),
        Began::Typed => "typed".to_owned(),
        Began::Released => "released".to_owned(),
    }
}

fn name_words(words: Words) -> &'static str {
    match words {
        Words::Required => "required",
        Words::NotNeeded => "not needed",
        Words::Undecided => "your choice",
    }
}

fn render_running(worker: WorkerId, surroundings: &Surroundings) -> String {
    let mut line = format!("running: {}", surroundings.describe(worker));

    if let Some(facts) = surroundings.find_worker(worker) {
        line += &format!(", {} s", facts.running_seconds);
        if let Some(last_line) = &facts.last_line {
            line += &format!(", {}", quote(last_line, LINE_LIMIT));
        }
    }

    line
}

fn destination(words: &str) -> Option<u8> {
    let name = words
        .strip_prefix("move this window to workspace ")
        .or_else(|| words.strip_prefix("move the current window to workspace "))
        .or_else(|| words.strip_prefix("move the focused window to workspace "))?;
    let name = name.strip_prefix("number ").unwrap_or(name);
    if name.len() <= 2 && !name.starts_with('0') && name.bytes().all(|b| b.is_ascii_digit()) {
        return name.parse().ok();
    }
    let numbers = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    numbers.iter().position(|n| *n == name).map(|n| n as u8 + 1)
}

/// Prepare one reversible desktop step for NeoPi. Match the *whole* final
/// transcript, never a prefix or a model's rewrite. A compound order, repair,
/// retry, question or ambiguous target must go through the ordinary turn.
fn window_step(order: &OrderFacts, window: &WindowThen) -> Option<String> {
    let pid = window.pid?;
    if window.xid == 0
        || pid == 0
        || order.resend
        || order.held.is_some()
        || !order.news.is_empty()
        || !order.workers.is_empty()
        || !matches!(
            order.began,
            Began::Wake(_) | Began::Window(_) | Began::Typed
        )
        || order
            .cleaned
            .as_ref()
            .is_some_and(|s| s.trim() != order.raw.trim())
    {
        return None;
    }
    let raw = order
        .raw
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase();
    let words = raw.strip_prefix("please ").unwrap_or(&raw);
    let words = words.strip_suffix(" please").unwrap_or(words);
    let action = match words {
        "full screen the current window"
        | "full-screen the current window"
        | "fullscreen the current window"
        | "full screen this window"
        | "full-screen this window"
        | "fullscreen this window"
        | "make this window full screen"
        | "make this window fullscreen"
        | "make the current window full screen"
        | "make the current window fullscreen" => "fullscreen",
        "exit full screen"
        | "exit fullscreen"
        | "exit full-screen"
        | "restore this window"
        | "restore the current window"
        | "take this window out of full screen" => "restore",
        _ => {
            let number = destination(words)?;
            return Some(format!(
                "window step: workspace {} {pid} {number}",
                window.xid
            ));
        }
    };
    Some(format!("window step: {action} {} {pid}", window.xid))
}

/// Does the renderer give the startup hook a chance to act on this prompt?
pub fn offers_window_step(body: &Prompting, surroundings: &Surroundings) -> bool {
    matches!((body, &surroundings.window), (Prompting::Order(order), Some(window))
        if window_step(order, window).is_some())
}

fn render_order(order: &OrderFacts, surroundings: &Surroundings) -> String {
    let mut lines = vec![
        format!("[gruve order {}]", order.utt.0),
        format!("began: {}", name_beginning(order.began)),
        format!("words: {}", name_words(order.words)),
    ];

    if let Some(corner) = surroundings.screen_corner {
        lines.push(format!(
            "attached image: {corner} quarter of the active monitor during this request"
        ));
    }
    if let Some(window) = &surroundings.window {
        if let Some(step) = window_step(order, window) {
            lines.push(step);
        }
        let owner = window
            .pid
            .map_or_else(|| "unknown".to_owned(), |pid| pid.to_string());
        lines.push(format!(
            "window then: {} (program {}, X11 id {}, owner PID {owner})",
            quote(&window.title, LINE_LIMIT),
            quote(&window.program, LINE_LIMIT),
            window.xid
        ));
    }

    if let Some(held) = &order.held {
        let state = name_choice(held.state);
        lines.push(format!(
            "you hold: {state} {}",
            quote(&held.note, LINE_LIMIT)
        ));
    }

    for worker in &order.workers {
        lines.push(render_running(*worker, surroundings));
    }

    if order.closed_unanswered {
        lines.push("last run: closed after no reply".to_owned());
    }

    if let Some((sentence, of)) = order.speech_stopped {
        lines.push(format!("speech stopped at sentence {sentence} of {of}"));
    }

    for utt in &order.missing {
        lines.push(format!("earlier order {} did not arrive", utt.0));
    }

    if order.resend {
        lines.push("resend: may have run before; check before repeating anything".to_owned());
    }

    let cleaned = order.cleaned.as_ref();
    let text = cleaned
        .filter(|cleaned| !cleaned.trim().is_empty())
        .unwrap_or(&order.raw);
    format!(
        "{}\n\n{text}\n\nAs heard: {}\n",
        lines.join("\n"),
        order.raw
    )
}

fn render_outcome(worker: WorkerId, outcome: Outcome, surroundings: &Surroundings) -> String {
    let name = surroundings.describe(worker);
    let ending = match outcome {
        Outcome::Finished => "finished",
        Outcome::Partly => "did part of it",
        Outcome::Failed => "failed",
        Outcome::Stopped => "stopped by the person",
        Outcome::TimedOut => "had no progress for 15 minutes and was stopped",
    };
    format!("{name} {ending}.")
}

/// A worker from before the fresh conversation. The new one gets a single line about it.
fn render_earlier_outcome(worker: WorkerId, outcome: Outcome) -> String {
    let name = worker_name(worker);
    let (ending, result) = match outcome {
        Outcome::Finished => ("finished", " Its result is saved."),
        Outcome::Partly => ("did part of it", " Its result is saved."),
        Outcome::Failed => ("failed", ""),
        Outcome::Stopped => ("stopped by the person", ""),
        Outcome::TimedOut => ("was stopped without progress", ""),
    };
    format!("{name} {ending}, from before the fresh conversation.{result}")
}

fn render_aloud(worker: WorkerId, aloud: &Aloud) -> String {
    format!(
        "{} has a text ready to be read aloud: {} characters, begins {}.",
        worker_name(worker),
        aloud.chars,
        quote(&aloud.begins, ALOUD_LIMIT)
    )
}

/// The report between its data marks, or nothing if there is none.
fn render_report(report: &str, mark: &str) -> String {
    if report.trim().is_empty() {
        return String::new();
    }

    let (passed_on, all) = cut_report(report);
    let notice = all
        .map(|all| {
            format!(
                "report cut: {REPORT_LIMIT} of {all} characters. Ask the worker for the rest.\n"
            )
        })
        .unwrap_or_default();

    format!(
        "{notice}--- data {mark} ---\n{}\n--- end {mark} ---\n",
        quote_lines(passed_on)
    )
}

fn render_item(item: &News, surroundings: &Surroundings, mark: &str) -> String {
    let line = match item {
        News::Worker {
            worker,
            outcome,
            from_before: true,
            ..
        } => render_earlier_outcome(*worker, *outcome),
        News::Worker {
            worker,
            outcome,
            report,
            aloud,
            from_before: false,
        } => {
            let aloud = aloud
                .as_ref()
                .map(|aloud| render_aloud(*worker, aloud) + "\n")
                .unwrap_or_default();
            let outcome = render_outcome(*worker, *outcome, surroundings);
            return format!("{aloud}{outcome}\n{}", render_report(report, mark));
        }
        News::SpeechFinished => "speech finished, heard in full.".to_owned(),
        News::SpeechFailed => "speech failed; the text is on their screen.".to_owned(),
        News::Asked { what, .. } => {
            format!(
                "asked them to allow this; the worker gets the answer, so do not ask again:\n{}",
                quote_on_one_line(what)
            )
        }
        News::Refused { what, why } if what.trim().is_empty() => {
            format!("refused, because:\n{}", quote_on_one_line(why))
        }
        News::Refused { what, why } => {
            format!(
                "refused:\n{}\nbecause:\n{}",
                quote_on_one_line(what),
                quote_on_one_line(why)
            )
        }
        News::Unreported => {
            "your turn ended and they learned nothing. Report where things stand.".to_owned()
        }
        News::LostInRestart { worker } => {
            format!("{} was lost when GRUVE restarted.", worker_name(*worker))
        }
    };
    line + "\n"
}

fn render_news(news: &[News], surroundings: &Surroundings) -> String {
    let mark = make_unforgeable(&surroundings.data_mark, news);
    let items: String = news
        .iter()
        .map(|item| render_item(item, surroundings, &mark))
        .collect();
    format!("[gruve news]\n{items}")
}

/// The message that is sent to the assistant. News that comes with an order stands above it.
pub fn render(body: &Prompting, surroundings: &Surroundings) -> String {
    match body {
        Prompting::Order(order) if order.news.is_empty() => render_order(order, surroundings),
        Prompting::Order(order) => {
            let news = render_news(&order.news, surroundings);
            format!("{news}\n{}", render_order(order, surroundings))
        }
        Prompting::News(news) => render_news(news, surroundings),
    }
}
