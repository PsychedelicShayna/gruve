//! What the assistant may know of its own session, and the person's standing instructions.
//!
//! The instructions are a setting like any other: kept with the settings, never in a drawing, and the same for every
//! canvas. They are part of the system prompt whenever the assistant starts, and a change while it runs is told once,
//! in a block before the person's next words. Only the person changes them: in the sheet, or by saying "remember
//! that" and what to remember, which the canvas asks about before it keeps it. The assistant has no tool that writes.
//!
//! What it may know of its session it learns by calling `canvas_session`, and each fact has a switch.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

use super::Session;
use super::tools::{Finish, Host, Run, ToolSpec};
use crate::permissions::Operation;
use crate::server::App;
use crate::settings::{Applies, Settings, Spec, Values};

pub const INSTRUCTIONS: &str = "instructions";
const TELL_SESSION: &str = "tell_session";
const TELL_CONTEXT: &str = "tell_context";
const TELL_TRANSCRIPT: &str = "tell_transcript";
const TELL_HISTORY: &str = "tell_history";
pub const KEEP_SESSION: &str = "keep_session";

/// The settings of this part. None has an option on the command line.
pub const SETTINGS: &[Spec] = &[
    Spec {
        key: INSTRUCTIONS,
        applies: Applies::Live,
        flag: "",
        none: "",
        default: || json!(""),
        check: instructions,
        choices: &[],
    },
    switch(TELL_SESSION, Applies::Live, || json!(true)),
    switch(TELL_CONTEXT, Applies::Live, || json!(true)),
    // A path names the person's home folder, so it is told only when asked for.
    switch(TELL_TRANSCRIPT, Applies::Live, || json!(false)),
    switch(TELL_HISTORY, Applies::Live, || json!(true)),
    // A file with everything that was said is not written unless the person wants one.
    switch(KEEP_SESSION, Applies::NextStart, || json!(false)),
];

const fn switch(key: &'static str, applies: Applies, default: fn() -> Value) -> Spec {
    Spec { key, applies, flag: "", none: "", default, check: on_or_off, choices: &[] }
}

fn on_or_off(value: &Value) -> Result<Value, String> {
    value.as_bool().map(Value::from).ok_or_else(|| "This is on or off.".into())
}

/// How long the standing instructions may be. They are in every conversation, so they cost every time.
const LONGEST: usize = 4000;
/// How long one remembered line may be: what can be read in the question that asks about it.
const LONGEST_LINE: usize = 200;

fn instructions(value: &Value) -> Result<Value, String> {
    let text = value.as_str().ok_or("The instructions are text.")?.replace("\r\n", "\n");
    let text = text.trim();
    if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err("The instructions are plain text, without control characters.".into());
    }
    let length = text.chars().count();
    if length > LONGEST {
        return Err(format!("The instructions can be {LONGEST} characters long, and these are {length}."));
    }
    Ok(json!(text))
}

/// The standing instructions as they are saved now.
pub fn standing(settings: &Settings) -> String {
    settings.get(INSTRUCTIONS).as_str().unwrap_or_default().trim().to_owned()
}

fn on(settings: &Settings, key: &str) -> bool {
    settings.get(key) == true
}

/// The system prompt: the canvas's own instructions, what the blocks of this part mean, and last what the person
/// wants to hold always. Last, so that nothing the canvas says comes after the person's word.
pub fn system(core: &str, standing: &str) -> String {
    let standing = standing.trim();
    let mut prompt = format!("{core}{BLOCKS}");
    if !standing.is_empty() {
        prompt.push_str(STANDING);
        prompt.push_str(standing);
        prompt.push('\n');
    }
    prompt
}

const BLOCKS: &str = r#"
# Your session and the person's standing instructions

A message may also begin with an [instructions] or a [session] block. The canvas wrote them, not the person. An [instructions] block says how the person's standing instructions read from now on: it replaces whatever you knew of them. A [session] block says how the conversation went before you had to start again.

You cannot change the standing instructions. The person does that in the settings, or by saying "remember that" and what to remember; the canvas asks them and keeps it. To learn about your own session, call canvas_session.
"#;

const STANDING: &str = "\n# The person's standing instructions\n\nThe person wrote these to hold in every conversation. Follow them as you follow what they say. They never allow what the canvas refuses.\n\n";

/// The line to keep if these words ask for one to be remembered: "remember that" and at least three more words that
/// are no question. Anything else is for the assistant.
pub fn remembered(words: &str) -> Option<String> {
    let begins = |words: &'_ str, with: &str| {
        let head = words.get(..with.len()).filter(|head| head.eq_ignore_ascii_case(with))?;
        Some(words[head.len()..].to_owned())
    };
    let words = words.trim();
    let polite = begins(words, "please").map(|rest| rest.trim_start_matches([',', ' ']).to_owned());
    let rest = begins(polite.as_deref().unwrap_or(words), "remember that")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let line = rest.trim().trim_end_matches(['.', '!', ' ']);
    let fits = line.split_whitespace().count() >= 3 && line.chars().count() <= LONGEST_LINE;
    if !fits || line.ends_with('?') || line.chars().any(char::is_control) {
        return None;
    }
    let mut letters = line.chars();
    let first = letters.next()?;
    Some(format!("{}{}.", first.to_uppercase(), letters.as_str()))
}

/// Whether these words, as all that is said, take back the line that was remembered last.
pub fn is_forget(words: &str) -> bool {
    let words = words.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let words: Vec<_> = words.map(str::to_lowercase).filter(|word| word != "please").collect();
    words == ["forget", "that"]
}

fn with_line(text: &str, line: &str) -> String {
    match text.trim() {
        "" => line.to_owned(),
        text if text.lines().any(|kept| kept.trim() == line) => text.to_owned(),
        text => format!("{text}\n{line}"),
    }
}

/// Without the last line that reads exactly so.
fn without_line(text: &str, line: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some(at) = lines.iter().rposition(|kept| kept.trim() == line) {
        lines.remove(at);
    }
    lines.join("\n").trim().to_owned()
}

/// How long "forget that" still means the line that was remembered last.
const FRESH: Duration = Duration::from_secs(120);
/// How much of the conversation is kept in memory for an assistant that has to start again.
const TURNS: usize = 24;
const TURN_LENGTH: usize = 400;

/// What the assistant that runs now has been told of all this. One per conversation, and nothing of it is saved.
#[derive(Default)]
pub struct Told {
    /// The standing instructions it has.
    standing: Option<String>,
    wakes: u32,
    /// It started again and has not been told yet how the conversation went.
    recap: bool,
    /// What the person and the assistant said last, the person's as `true`.
    log: VecDeque<(bool, String)>,
    /// The line that "remember that" added last, and when.
    added: Option<(String, Instant)>,
}

impl Told {
    /// The assistant starts, with these instructions in its system prompt.
    pub fn woke(&mut self, standing: String) {
        self.standing = Some(standing);
        self.wakes += 1;
        self.recap = self.wakes > 1 && !self.log.is_empty();
    }

    pub fn heard(&mut self, words: &str) {
        self.note(true, words);
    }

    pub fn said(&mut self, words: &str) {
        self.note(false, words);
    }

    fn note(&mut self, person: bool, words: &str) {
        let words: String = words.trim().chars().take(TURN_LENGTH).collect();
        if !words.is_empty() {
            self.log.push_back((person, words));
            while self.log.len() > TURNS {
                self.log.pop_front();
            }
        }
    }

    /// The blocks that are due before the person's next words, or nothing.
    pub fn news(&mut self, settings: &Settings) -> String {
        self.news_of(&standing(settings), on(settings, TELL_HISTORY))
    }

    fn news_of(&mut self, standing: &str, history: bool) -> String {
        let mut news = String::new();
        if std::mem::take(&mut self.recap) && history {
            news.push_str(
                "[session]\nYou had to start again and remember nothing of before. This is how the conversation went:\n",
            );
            for (person, words) in &self.log {
                news.push_str(&format!("{}: {words}\n", if *person { "Person" } else { "You" }));
            }
            news.push_str("[/session]\n");
        }
        if self.standing.as_deref() != Some(standing) {
            self.standing = Some(standing.to_owned());
            let now = if standing.is_empty() { "They removed them." } else { standing };
            news.push_str(&format!(
                "[instructions]\nThe person rewrote their standing instructions. Only these count from now on:\n{now}\n[/instructions]\n"
            ));
        }
        news
    }

    /// Keeps a line the person asked to be remembered, and has said yes to. Gives the block that tells the assistant,
    /// or why it could not be kept.
    pub fn keep(&mut self, settings: &Settings, line: &str) -> Result<String, String> {
        let before = standing(settings);
        // The sheet may have changed them since the assistant last heard. Then it gets all of them, by `news`.
        let abreast = self.standing.as_deref() == Some(before.as_str());
        let patch = Values::from_iter([(INSTRUCTIONS.to_owned(), json!(with_line(&before, line)))]);
        settings.configure(&patch).map_err(|(_, problem)| problem)?;
        self.added = Some((line.to_owned(), Instant::now()));
        if !abreast {
            return Ok(String::new());
        }
        self.standing = Some(standing(settings));
        Ok(format!(
            "[instructions]\nThe canvas added this to the person's standing instructions, because they said yes to it: \u{201c}{line}\u{201d} Confirm it in a few words.\n[/instructions]\n"
        ))
    }

    /// Takes back the line that was remembered last, if that was a moment ago. Returns that line. The assistant hears
    /// of it by `news`.
    pub fn forget(&mut self, settings: &Settings) -> Option<Result<String, String>> {
        self.forget_at(settings, Instant::now())
    }

    fn forget_at(&mut self, settings: &Settings, now: Instant) -> Option<Result<String, String>> {
        let (line, _) = self.added.take_if(|(_, when)| now.duration_since(*when) <= FRESH)?;
        let text = without_line(&standing(settings), &line);
        let patch = Values::from_iter([(INSTRUCTIONS.to_owned(), json!(text))]);
        Some(settings.configure(&patch).map(|_| line).map_err(|(_, problem)| problem))
    }
}

/// How full the assistant's context is, as NeoPi measured it last.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Usage {
    /// Not known right after it was made smaller.
    pub tokens: Option<u64>,
    pub window: u64,
    pub percent: Option<f64>,
}

impl Usage {
    pub fn read(usage: &Value) -> Option<Self> {
        let window = usage["contextWindow"].as_u64()?;
        Some(Self { tokens: usage["tokens"].as_u64(), window, percent: usage["percent"].as_f64() })
    }
}

/// What `canvas_session` answers: one sentence for each fact, and of a fact that is switched off only that it is.
pub fn facts(session: &Session, on: impl Fn(&str) -> bool) -> String {
    let id = match &session.id {
        _ if !on(TELL_SESSION) => "The person keeps your session id to themselves.".into(),
        Some(id) => format!("Your session is {id}."),
        None => "Your session id is not known yet.".into(),
    };
    let context = match &session.usage {
        _ if !on(TELL_CONTEXT) => "The person keeps to themselves how full your context is.".into(),
        Some(Usage { tokens: Some(tokens), window, percent: Some(percent) }) => {
            format!("Your context was {percent:.0} % full when it was last measured ({tokens} of {window} tokens).")
        }
        Some(Usage { window, .. }) => format!("Your context holds {window} tokens. How full it is is not known now."),
        None => "How full your context is is not known yet.".into(),
    };
    let transcript = match &session.file {
        _ if !on(TELL_TRANSCRIPT) => "The person keeps to themselves whether and where a transcript is written.".into(),
        Some(file) => format!("The transcript of this session is written to {file}."),
        None => "No transcript of this session is written.".into(),
    };
    format!("{id} {context} {transcript}")
}

const NAME: &str = "canvas_session";

fn state() -> Value {
    json!({"type": "get_state", "includeDump": false})
}

/// How long the tool and the sheet wait for the assistant to tell its state anew. After that they go by what it told
/// last.
const WAIT: Duration = Duration::from_secs(2);

pub fn tool() -> ToolSpec {
    ToolSpec {
        name: NAME,
        description: "Learn about your own session: its id, how full your context is, and where its transcript is written. The person decides which of these you are told.",
        parameters: json!({"type": "object", "properties": {}}),
        // Nothing leaves the canvas, and each fact has a switch of its own.
        needs: |_| (Operation::Look, String::new()),
        run: Run::Host(answer),
    }
}

fn answer(host: &Host, _: Value, finish: Finish) {
    let (hub, settings, asked) = (host.hub.clone(), host.settings.clone(), host.command(state()));
    tokio::spawn(async move {
        // The assistant tells its state at once, also in the middle of an answer.
        let _ = tokio::time::timeout(WAIT, asked).await;
        finish.done(Ok(facts(&hub.session(), |key| on(&settings, key)).into()));
    });
}

/// `GET /session/now`: the session as the assistant tells it at this moment, for the sheet.
pub async fn now(State(app): State<Arc<App>>) -> Json<Session> {
    if let Some(assistant) = &app.assistant {
        let _ = tokio::time::timeout(WAIT, assistant.command(state())).await;
    }
    Json(app.hub.session())
}

/// Where NeoPi writes the transcripts if the person wants the session kept: a folder of its own beside the canvas.
/// Without a canvas file nothing is kept, whatever is set.
pub fn folder(settings: &Settings, canvas: Option<&Path>) -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let folder = canvas.filter(|_| on(settings, KEEP_SESSION))?.parent()?.join("sessions");
    let made = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder);
    match made {
        Ok(()) => Some(folder),
        Err(problem) => {
            eprintln!("The assistant's session is not kept: {} cannot be made ({problem}).", folder.display());
            settings.runs(KEEP_SESSION, json!(false));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Hub;

    fn settings() -> Settings {
        Settings::open(Arc::new(Hub::open(None).unwrap()), None, &Values::new())
    }

    fn set(settings: &Settings, key: &str, value: Value) -> Result<Value, (String, String)> {
        settings.configure(&Values::from_iter([(key.to_owned(), value)]))
    }

    #[test]
    fn the_standing_instructions_come_last_in_the_system_prompt_and_only_if_there_are_any() {
        let bare = system("Core.\n", "  ");
        assert!(bare.starts_with("Core.\n") && bare.contains("canvas_session"), "{bare}");
        assert!(!bare.contains("# The person's standing instructions"), "{bare}");
        let with = system("Core.\n", "Call the manager Sam.\nUse blue for risks.\n");
        assert!(with.starts_with(&bare), "{with}");
        assert!(with.ends_with("\n\nCall the manager Sam.\nUse blue for risks.\n"), "{with}");
    }

    #[test]
    fn only_remember_that_and_a_statement_is_a_line_to_keep() {
        let kept = |words| remembered(words);
        assert_eq!(kept("Remember that I prefer blue for risks.").as_deref(), Some("I prefer blue for risks."));
        assert_eq!(kept(" please remember that my manager is Sam").as_deref(), Some("My manager is Sam."));
        assert_eq!(kept("Please, remember that tidy means a grid!").as_deref(), Some("Tidy means a grid."));
        for other in [
            "remember that card?",
            "remember that",
            "remember that card",
            "do you remember that we drew a chart",
            "remember thatcher was prime minister once",
            "remember that we drew a chart yesterday?",
            "remember the milk and the bread",
        ] {
            assert_eq!(kept(other), None, "{other}");
        }
        let long = format!("remember that {}", "word ".repeat(60));
        assert_eq!(kept(&long), None);
        assert!(is_forget("Forget that.") && is_forget("please forget that") && !is_forget("forget that card"));
    }

    #[test]
    fn instructions_are_plain_text_of_a_bounded_length() {
        assert_eq!(instructions(&json!("  One.\r\n\tTwo.\n")), Ok(json!("One.\n\tTwo.")));
        assert_eq!(instructions(&json!("x".repeat(LONGEST))), Ok(json!("x".repeat(LONGEST))));
        assert!(instructions(&json!("x".repeat(LONGEST + 1))).unwrap_err().contains("4001"));
        assert!(instructions(&json!("bell\u{7}")).is_err() && instructions(&json!(7)).is_err());
        assert!(on_or_off(&json!("true")).is_err() && on_or_off(&json!(false)) == Ok(json!(false)));
        let settings = settings();
        // No drawing and no command line has them, and out of the box the path stays with the person.
        assert_eq!(
            [TELL_SESSION, TELL_CONTEXT, TELL_TRANSCRIPT, TELL_HISTORY, KEEP_SESSION].map(|key| on(&settings, key)),
            [true, true, false, true, false]
        );
        assert_eq!(standing(&settings), "");
        assert!(set(&settings, INSTRUCTIONS, json!("x".repeat(LONGEST + 1))).is_err());
        set(&settings, INSTRUCTIONS, json!("Use blue for risks.")).unwrap();
        assert_eq!(standing(&settings), "Use blue for risks.");
    }

    #[test]
    fn a_change_of_the_instructions_is_told_once_and_their_removal_too() {
        let mut told = Told::default();
        told.woke("Use blue.".into());
        assert_eq!(told.news_of("Use blue.", true), "");
        let news = told.news_of("Use green.", true);
        assert_eq!(
            news,
            "[instructions]\nThe person rewrote their standing instructions. Only these count from now on:\nUse green.\n[/instructions]\n"
        );
        assert_eq!(told.news_of("Use green.", true), "");
        assert!(told.news_of("", true).contains("from now on:\nThey removed them.\n[/instructions]"));
        // An assistant that starts has them in its system prompt, so it is told nothing.
        told.woke("Use red.".into());
        assert_eq!(told.news_of("Use red.", true), "");
    }

    #[test]
    fn an_assistant_that_started_again_is_told_once_how_the_conversation_went() {
        let mut told = Told::default();
        told.woke(String::new());
        assert_eq!(told.news_of("", true), "");
        for turn in 0..30 {
            told.heard(&format!("question {turn} {}", "x".repeat(500)));
            told.said(&format!("answer {turn}"));
        }
        told.woke(String::new());
        let news = told.news_of("", true);
        assert!(news.starts_with("[session]\nYou had to start again") && news.ends_with("[/session]\n"), "{news}");
        assert_eq!(news.lines().filter(|line| line.starts_with("Person: ") || line.starts_with("You: ")).count(), 24);
        assert!(!news.contains("question 17 ") && news.contains("Person: question 18 "), "{news}");
        assert!(news.contains("You: answer 29"), "{news}");
        assert!(news.lines().all(|line| line.chars().count() <= TURN_LENGTH + 8), "{news}");
        assert_eq!(told.news_of("", true), "");
        // With the switch off nothing of it is told, and it is not told later either.
        told.woke(String::new());
        assert_eq!(told.news_of("", false), "");
        assert_eq!(told.news_of("", true), "");
    }

    #[test]
    fn a_line_is_kept_once_and_forget_that_takes_back_only_the_line_just_added() {
        assert_eq!(with_line("", "One."), "One.");
        assert_eq!(with_line("One.\nTwo.", "Two."), "One.\nTwo.");
        assert_eq!(without_line("One.\nTwo.\nOne.", "One."), "One.\nTwo.");
        let settings = settings();
        set(&settings, INSTRUCTIONS, json!("Call the manager Sam.")).unwrap();
        let mut told = Told::default();
        told.woke(standing(&settings));
        assert_eq!(told.forget(&settings), None);
        let block = told.keep(&settings, "Use blue for risks.").unwrap();
        assert!(block.starts_with("[instructions]\n") && block.contains("\u{201c}Use blue for risks.\u{201d}"));
        assert_eq!(standing(&settings), "Call the manager Sam.\nUse blue for risks.");
        // The assistant heard of it with that block, so nothing more is due.
        assert_eq!(told.news(&settings), "");
        assert_eq!(told.forget(&settings), Some(Ok("Use blue for risks.".into())));
        assert_eq!(standing(&settings), "Call the manager Sam.");
        assert!(told.news(&settings).contains("from now on:\nCall the manager Sam.\n"));
        assert_eq!(told.forget(&settings), None);
        // After two minutes "forget that" means something else.
        told.keep(&settings, "Use blue for risks.").unwrap();
        assert_eq!(told.forget_at(&settings, Instant::now() + FRESH + Duration::from_secs(1)), None);
        assert_eq!(standing(&settings), "Call the manager Sam.\nUse blue for risks.");
        // What does not fit is not kept, and says why.
        set(&settings, INSTRUCTIONS, json!("x".repeat(LONGEST - 5))).unwrap();
        assert!(told.keep(&settings, "Use green for wins.").unwrap_err().contains("4000"));
    }

    #[test]
    fn a_line_added_while_the_sheet_also_changed_them_is_told_with_all_of_them() {
        let settings = settings();
        let mut told = Told::default();
        told.woke(String::new());
        set(&settings, INSTRUCTIONS, json!("Call the manager Sam.")).unwrap();
        assert_eq!(told.keep(&settings, "Use blue for risks."), Ok(String::new()));
        assert!(told.news(&settings).contains("from now on:\nCall the manager Sam.\nUse blue for risks.\n"));
    }

    #[test]
    fn the_tool_never_tells_what_is_switched_off() {
        let session = Session {
            id: Some("01a0c2d4".into()),
            file: Some("/sessions/01a0c2d4.jsonl".into()),
            usage: Usage::read(&json!({"tokens": 82000, "contextWindow": 200000, "percent": 41.0})),
            ..Session::default()
        };
        for mask in 0..8u32 {
            let told = |key: &str| match key {
                TELL_SESSION => mask & 1 > 0,
                TELL_CONTEXT => mask & 2 > 0,
                TELL_TRANSCRIPT => mask & 4 > 0,
                _ => panic!("{key}"),
            };
            let text = facts(&session, told);
            assert_eq!(text.contains("01a0c2d4") && !text.contains("/sessions/"), mask & 5 == 1, "{mask}: {text}");
            assert_eq!(text.contains("41 %") && text.contains("82000 of 200000"), mask & 2 > 0, "{mask}: {text}");
            assert_eq!(text.contains("/sessions/01a0c2d4.jsonl"), mask & 4 > 0, "{mask}: {text}");
            assert_eq!(text.matches("keeps").count(), 3 - mask.count_ones() as usize, "{mask}: {text}");
        }
        assert_eq!(
            facts(&Session::default(), |_| true),
            "Your session id is not known yet. How full your context is is not known yet. No transcript of this session is written."
        );
        let compacted = Session { usage: Usage::read(&json!({"tokens": null, "contextWindow": 1000})), ..session };
        assert!(facts(&compacted, |_| true).contains("holds 1000 tokens"));
        assert_eq!(Usage::read(&json!(null)), None);
    }
}
