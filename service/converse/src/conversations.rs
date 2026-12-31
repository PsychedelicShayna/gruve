//! The conversations of a profile: which there are, which one is open, and what they are called.
//!
//! A conversation is what the two assistants remember together: one NeoPi session of Number One
//! and one of Epsilon's backend. The session files stay where NeoPi writes them. A small index
//! beside them says which two belong together, what the person called them, and which
//! conversation is open. The `current` notes of the session folders still say what each NeoPi
//! goes on with, so a restart opens what it always opened.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const INDEX: &str = "conversations.json";
/// A title is found in the beginning of a session file. The rest is never read for it.
const HEAD: u64 = 256 * 1024;
const TITLE_LIMIT: usize = 60;

/// One of the two assistants that share a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    NumberOne,
    Epsilon,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Record {
    id: u32,
    began: String,
    /// Only what the person chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// Kept once found, so that no session file is read for it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_words: Option<String>,
    /// The names of the session files. A session without a message has no file yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number_one: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    epsilon: Option<String>,
}

impl Record {
    fn session(&self, who: Who) -> Option<&String> {
        match who {
            Who::NumberOne => self.number_one.as_ref(),
            Who::Epsilon => self.epsilon.as_ref(),
        }
    }

    fn session_mut(&mut self, who: Who) -> &mut Option<String> {
        match who {
            Who::NumberOne => &mut self.number_one,
            Who::Epsilon => &mut self.epsilon,
        }
    }

    fn shown_title(&self) -> String {
        let known = self.title.as_ref().or(self.first_words.as_ref());
        known.map_or_else(|| format!("Conversation {}", self.id), Clone::clone)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    /// The number that the next conversation gets. Numbers are never used twice.
    #[serde(default)]
    next: u32,
    #[serde(default)]
    open: Option<u32>,
    #[serde(default)]
    conversations: Vec<Record>,
}

/// One assistant's part of a conversation, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedSession {
    /// NeoPi's session ID.
    pub id: String,
    pub file: PathBuf,
    /// The command that opens it in a terminal. Absent while nothing was said in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// The NeoPi process that holds it now, as far as its lease says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<u32>,
    /// What the person should know before using the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub id: u32,
    pub title: String,
    /// The person chose the title. Otherwise it is their first words, or the number.
    pub named: bool,
    pub began: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<String>,
    pub open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_one: Option<ListedSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epsilon: Option<ListedSession>,
}

/// What Epsilon has to do to be in the open conversation.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    Nothing,
    Open(PathBuf),
    New,
}

pub struct Conversations {
    /// The folder of the profile's start. The index is in it.
    folder: PathBuf,
    index: Index,
}

fn now() -> String {
    Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// NeoPi names a session file by its beginning and its ID: `2026-12-28T02-15-33-518Z_<id>.jsonl`.
fn began_by_name(name: &str) -> Option<String> {
    let stamp = name.get(..19)?;
    let (date, time) = stamp.split_once('T')?;
    let good = stamp
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'T'));
    good.then(|| format!("{date}T{}Z", time.replace('-', ":")))
}

fn session_id(name: &str) -> String {
    let stem = name.strip_suffix(".jsonl").unwrap_or(name);
    stem.rsplit_once('_').map_or(stem, |(_, id)| id).to_owned()
}

fn quote_for_shell(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn stamp(time: SystemTime) -> Option<String> {
    let time = Timestamp::try_from(time).ok()?;
    Some(time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// One line of at most [`TITLE_LIMIT`] characters, cut between words.
fn shorten(text: &str) -> Option<String> {
    let mut title = String::new();
    for word in text.split_whitespace() {
        if title.chars().count() + word.chars().count() + 1 > TITLE_LIMIT {
            if title.is_empty() {
                title = word.chars().take(TITLE_LIMIT - 1).collect();
            }
            title.push('…');
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    (!title.is_empty()).then_some(title)
}

/// The person's own words in a message, without what GRUVE or NeoPi put around them.
fn her_words(role: &str, text: &str) -> Option<String> {
    if text.starts_with("[gruve order ") {
        let (_, words) = text.split_once("\n\n")?;
        let words = words.split("\n\nAs heard:").next()?;
        return shorten(words);
    }
    if let Some((_, rest)) = text.split_once("<input>") {
        let words = rest.split("</input>").next()?;
        let words = words
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        return shorten(&words);
    }
    // News for the assistant and the like are no words of hers.
    (role == "user" && !text.starts_with('[') && !text.starts_with('<'))
        .then(|| shorten(text))
        .flatten()
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The first thing the person said in a session, from the beginning of its file.
fn first_words(file: &Path) -> Option<String> {
    let mut head = Vec::new();
    fs::File::open(file)
        .ok()?
        .take(HEAD)
        .read_to_end(&mut head)
        .ok()?;
    // The last line may be cut off. Then it does not parse, and is passed over.
    for line in head.split(|byte| *byte == b'\n') {
        let Ok(entry) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if entry["type"] != "message" {
            continue;
        }
        let message = &entry["message"];
        let role = message["role"].as_str().unwrap_or_default();
        if !matches!(role, "user" | "custom") {
            continue;
        }
        if let Some(words) = her_words(role, &text_of(&message["content"])) {
            return Some(words);
        }
    }
    None
}

impl Conversations {
    /// Reads what is known, and takes in every session that the index does not know. Sessions
    /// from before there was an index become conversations this way. Nothing is written.
    pub fn read(folder: &Path) -> Conversations {
        let index = fs::read(folder.join(INDEX))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut conversations = Conversations {
            folder: folder.to_owned(),
            index,
        };
        conversations.take_in();
        conversations
    }

    fn sessions(&self, who: Who) -> PathBuf {
        match who {
            Who::NumberOne => self.folder.join("session"),
            Who::Epsilon => self.folder.join("live/session"),
        }
    }

    fn file(&self, who: Who, name: &str) -> PathBuf {
        self.sessions(who).join(name)
    }

    fn exists(&self, who: Who, name: &str) -> bool {
        self.file(who, name).is_file()
    }

    /// The name of the session file that this assistant's NeoPi goes on with.
    fn noted(&self, who: Who) -> Option<String> {
        let note = fs::read_to_string(self.sessions(who).join("current")).ok()?;
        let name = Path::new(&note).file_name()?.to_str()?;
        Some(name.to_owned())
    }

    fn owner(&self, who: Who, name: &str) -> Option<u32> {
        let records = self.index.conversations.iter();
        let mut owners = records.filter(|record| record.session(who).is_some_and(|it| it == name));
        owners.next().map(|record| record.id)
    }

    fn record(&self, id: u32) -> Option<&Record> {
        self.index.conversations.iter().find(|it| it.id == id)
    }

    fn record_mut(&mut self, id: u32) -> Option<&mut Record> {
        self.index.conversations.iter_mut().find(|it| it.id == id)
    }

    fn add(&mut self, began: Option<String>) -> &mut Record {
        self.index.next = self.index.next.max(1);
        let id = self.index.next;
        self.index.next += 1;
        self.index.conversations.push(Record {
            id,
            began: began.unwrap_or_else(now),
            ..Record::default()
        });
        self.index.conversations.last_mut().expect("just added")
    }

    fn take_in(&mut self) {
        // The first time, the two sessions that are going on are one conversation.
        if self.index.conversations.is_empty() {
            let (one, epsilon) = (self.noted(Who::NumberOne), self.noted(Who::Epsilon));
            if one.is_some() || epsilon.is_some() {
                let began = one
                    .as_deref()
                    .or(epsilon.as_deref())
                    .and_then(began_by_name);
                let record = self.add(began);
                record.number_one = one;
                record.epsilon = epsilon;
                self.index.open = Some(record.id);
            }
        }
        // A session that was left behind by "fresh" before there was an index is a
        // conversation of its own.
        for who in [Who::NumberOne, Who::Epsilon] {
            let Ok(entries) = fs::read_dir(self.sessions(who)) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|name| name.ends_with(".jsonl") && !name.starts_with('.'))
                .collect();
            names.sort();
            for name in names {
                if self.owner(who, &name).is_none() {
                    let record = self.add(began_by_name(&name));
                    *record.session_mut(who) = Some(name);
                }
            }
        }
        if self.index.open.is_none_or(|id| self.record(id).is_none()) {
            let noted = self.noted(Who::NumberOne);
            self.index.open = noted.and_then(|name| self.owner(Who::NumberOne, &name));
        }
    }

    /// Written beside the old index and then renamed, so that a crash leaves one of the two.
    pub(crate) fn save(&self) -> io::Result<()> {
        let draft = self.folder.join(format!("{INDEX}.new"));
        fs::write(&draft, serde_json::to_vec_pretty(&self.index)?)?;
        fs::rename(draft, self.folder.join(INDEX))
    }

    pub(crate) fn open(&self) -> Option<u32> {
        self.index.open
    }

    /// The title as far as it is known without reading a session file.
    pub(crate) fn title(&self, id: u32) -> String {
        self.record(id)
            .map_or_else(|| format!("Conversation {id}"), Record::shown_title)
    }

    /// Looks for first words where none are known yet. Returns whether it found any.
    fn learn_titles(&mut self) -> bool {
        let mut learned = false;
        for place in 0..self.index.conversations.len() {
            let record = &self.index.conversations[place];
            if record.first_words.is_some() {
                continue;
            }
            let words = [Who::NumberOne, Who::Epsilon].into_iter().find_map(|who| {
                let name = record.session(who)?;
                first_words(&self.file(who, name))
            });
            if words.is_some() {
                self.index.conversations[place].first_words = words;
                learned = true;
            }
        }
        learned
    }

    fn holder(&self, who: Who, name: &str) -> Option<u32> {
        let lease = self.sessions(who).join(format!(".{name}.lease"));
        let lease: Value = serde_json::from_slice(&fs::read(lease).ok()?).ok()?;
        let pid = u32::try_from(lease["pid"].as_u64()?).ok()?;
        // NeoPi removes the note when it lets go. One that a killed NeoPi left names nobody.
        Path::new("/proc")
            .join(pid.to_string())
            .exists()
            .then_some(pid)
    }

    /// A NeoPi outside this service that holds a session of this conversation.
    pub(crate) fn find_holder(&self, id: u32) -> Option<u32> {
        let record = self.record(id)?;
        [Who::NumberOne, Who::Epsilon].into_iter().find_map(|who| {
            let name = record.session(who)?;
            self.holder(who, name)
        })
    }

    fn list_session(&self, record: &Record, who: Who, in_service: bool) -> Option<ListedSession> {
        let name = record.session(who)?;
        let file = self.file(who, name);
        let exists = file.is_file();
        let held_by = self.holder(who, name);
        let note = if !exists {
            Some("Nothing was said in it yet.".to_owned())
        } else if in_service {
            Some("The voice service has it open. NeoPi offers to read it or to fork it.".to_owned())
        } else {
            held_by.map(|pid| {
                format!("NeoPi process {pid} has it open. Another NeoPi offers to read it or to fork it.")
            })
        };
        Some(ListedSession {
            id: session_id(name),
            resume: exists.then(|| {
                format!(
                    "{} --resume {}",
                    crate::service::PROGRAM,
                    quote_for_shell(&file)
                )
            }),
            file,
            held_by,
            note,
        })
    }

    /// The open one first, then the one that was used last. `running` says that a voice service
    /// has the open conversation right now.
    pub fn list(&mut self, running: bool) -> Vec<Listed> {
        if self.learn_titles() && running {
            // Only the service writes the index. Without it the words are found again.
            let _ = self.save();
        }
        let mut list: Vec<Listed> = self
            .index
            .conversations
            .iter()
            .map(|record| {
                let open = self.index.open == Some(record.id);
                let last_used = [Who::NumberOne, Who::Epsilon]
                    .into_iter()
                    .filter_map(|who| {
                        let file = self.file(who, record.session(who)?);
                        fs::metadata(file).ok()?.modified().ok()
                    })
                    .max()
                    .and_then(stamp);
                Listed {
                    id: record.id,
                    title: record.shown_title(),
                    named: record.title.is_some(),
                    began: record.began.clone(),
                    last_used,
                    open,
                    number_one: self.list_session(record, Who::NumberOne, open && running),
                    epsilon: self.list_session(record, Who::Epsilon, open && running),
                }
            })
            .collect();
        list.sort_by(|a, b| {
            let key = |it: &Listed| (it.open, it.last_used.clone(), it.id);
            key(b).cmp(&key(a))
        });
        list
    }

    /// Finds a conversation by its number, or by a title that only one of them has.
    pub fn find(&mut self, which: &str) -> Result<u32, String> {
        let which = which.trim().trim_start_matches('#');
        if which.is_empty() {
            return Err("Say which conversation: its number, or a part of its title.".to_owned());
        }
        if let Ok(id) = which.parse::<u32>() {
            return match self.record(id) {
                Some(_) => Ok(id),
                None => Err(format!("There is no conversation {id}.")),
            };
        }
        self.learn_titles();
        let wanted = which.to_lowercase();
        let titles: Vec<(u32, String)> = self
            .index
            .conversations
            .iter()
            .map(|record| (record.id, record.shown_title()))
            .collect();
        let exact = |(_, title): &&(u32, String)| title.to_lowercase() == wanted;
        let partly = |(_, title): &&(u32, String)| title.to_lowercase().contains(&wanted);
        let mut found: Vec<_> = titles.iter().filter(exact).collect();
        if found.is_empty() {
            found = titles.iter().filter(partly).collect();
        }
        match &found[..] {
            [] => Err(format!("No conversation has “{which}” in its title.")),
            [(id, _)] => Ok(*id),
            _ => {
                let names: Vec<_> = found
                    .iter()
                    .take(5)
                    .map(|(id, title)| format!("{id} “{title}”"))
                    .collect();
                Err(format!(
                    "{} conversations have “{which}” in their title: {}. Use the number.",
                    found.len(),
                    names.join(", ")
                ))
            }
        }
    }

    /// An empty title brings the person's first words back.
    pub(crate) fn rename(&mut self, id: u32, title: &str) -> Result<String, String> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.chars().count() > 80 {
            return Err("A title has 80 characters at most.".to_owned());
        }
        let record = self
            .record_mut(id)
            .ok_or_else(|| format!("There is no conversation {id}."))?;
        record.title = (!title.is_empty()).then_some(title);
        let shown = record.shown_title();
        self.save()
            .map_err(|why| format!("The title could not be saved: {why}"))?;
        Ok(shown)
    }

    /// An empty conversation that was left has nothing to come back to.
    fn forget_empty(&mut self) {
        let open = self.index.open;
        let empty: Vec<u32> = self
            .index
            .conversations
            .iter()
            .filter(|record| Some(record.id) != open && record.title.is_none())
            .filter(|record| {
                ![Who::NumberOne, Who::Epsilon].into_iter().any(|who| {
                    record
                        .session(who)
                        .is_some_and(|name| self.exists(who, name))
                })
            })
            .map(|record| record.id)
            .collect();
        self.index
            .conversations
            .retain(|record| !empty.contains(&record.id));
    }

    /// Makes another conversation the open one, or a new one without a target. Returns the
    /// session file that Number One has to open, if the conversation has one.
    pub(crate) fn begin(&mut self, target: Option<u32>) -> Option<PathBuf> {
        let id = match target.filter(|id| self.record(*id).is_some()) {
            Some(id) => id,
            None => self.add(None).id,
        };
        self.index.open = Some(id);
        self.forget_empty();
        let _ = self.save();
        let name = self.record(id)?.number_one.clone()?;
        self.exists(Who::NumberOne, &name)
            .then(|| self.file(Who::NumberOne, &name))
    }

    /// An assistant's NeoPi has noted the session it goes on with. Returns whether another
    /// conversation is open because of it.
    pub(crate) fn arrived(&mut self, who: Who) -> bool {
        self.take_note(who, true)
    }

    /// The same for a NeoPi that has only started. It goes on where it was, which says nothing
    /// about a change that still waits for it. Only a session that nobody knows is taken in.
    pub(crate) fn started(&mut self, who: Who) {
        self.take_note(who, false);
    }

    fn take_note(&mut self, who: Who, has_changed: bool) -> bool {
        let Some(name) = self.noted(who) else {
            return false;
        };
        let owner = self.owner(who, &name);
        let open = self.index.open.filter(|id| self.record(*id).is_some());
        if owner.is_some() && (owner == open || !has_changed) {
            return false;
        }
        let mut moved = false;
        match (who, owner, open) {
            // Number One is where the person is. It stayed in a conversation, or went back.
            (Who::NumberOne, Some(owner), _) => {
                self.index.open = Some(owner);
                moved = true;
            }
            // Epsilon is still in another conversation. It follows when it can.
            (Who::Epsilon, Some(_), _) => return false,
            (_, None, Some(open)) => {
                let kept = self
                    .record(open)
                    .and_then(|record| record.session(who))
                    .is_some_and(|known| self.exists(who, known));
                if kept && who == Who::NumberOne {
                    // A fresh conversation that nobody announced, as before there was an index.
                    let record = self.add(began_by_name(&name));
                    record.number_one = Some(name);
                    self.index.open = Some(record.id);
                    moved = true;
                } else if let Some(record) = self.record_mut(open) {
                    *record.session_mut(who) = Some(name);
                }
            }
            (_, None, None) => {
                let record = self.add(began_by_name(&name));
                *record.session_mut(who) = Some(name);
                self.index.open = Some(record.id);
                moved = true;
            }
        }
        self.forget_empty();
        let _ = self.save();
        moved
    }

    /// What Epsilon has to do to be in the open conversation.
    pub(crate) fn wanted(&self) -> Wanted {
        let who = Who::Epsilon;
        let Some(record) = self.index.open.and_then(|id| self.record(id)) else {
            return Wanted::Nothing;
        };
        let noted = self.noted(who);
        if record.epsilon.is_some() && record.epsilon == noted {
            return Wanted::Nothing;
        }
        match &record.epsilon {
            Some(name) if self.exists(who, name) => Wanted::Open(self.file(who, name)),
            // It has never run, so it begins in this conversation.
            _ if noted.is_none() => Wanted::Nothing,
            _ => Wanted::New,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "2026-12-28T02-15-33-518Z_01a2ba6e-7f8e-7211-8066-3934f3e34958.jsonl";
    const SECOND: &str = "2026-12-30T20-30-51-002Z_01a2c8a5-fc7a-72ae-871a-40ebedfb21d1.jsonl";
    const THIRD: &str = "2026-12-31T10-00-00-000Z_01a2cd9e-b01f-75d1-be02-eb78d5dd7b67.jsonl";

    fn order(words: &str) -> String {
        let text =
            format!("[gruve order 4]\nbegan: wake\nwords: required\n\n{words}\n\nAs heard: x\n");
        let message = serde_json::json!({"type": "message", "message": {
            "role": "user", "content": [{"type": "text", "text": text}],
        }});
        format!("{{\"type\":\"title\",\"title\":\"\"}}\n{{\"type\":\"session\"}}\n{message}\n")
    }

    /// A profile as it is on disk today: sessions and notes, and no index.
    fn profile() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let (one, epsilon) = (
            folder.path().join("session"),
            folder.path().join("live/session"),
        );
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&epsilon).unwrap();
        fs::write(one.join(FIRST), order("Where is the   tax form?")).unwrap();
        fs::write(one.join("current"), one.join(FIRST).to_str().unwrap()).unwrap();
        fs::write(epsilon.join(SECOND), "").unwrap();
        fs::write(
            epsilon.join("current"),
            epsilon.join(SECOND).to_str().unwrap(),
        )
        .unwrap();
        folder
    }

    fn note(folder: &Path, who: Who, name: &str) {
        let sessions = match who {
            Who::NumberOne => folder.join("session"),
            Who::Epsilon => folder.join("live/session"),
        };
        fs::write(
            sessions.join("current"),
            sessions.join(name).to_str().unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn the_sessions_that_are_going_on_become_one_conversation_without_any_change_on_disk() {
        let folder = profile();
        let before: Vec<_> = fs::read_dir(folder.path()).unwrap().collect();
        let list = Conversations::read(folder.path()).list(false);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), before.len());

        let [only] = &list[..] else {
            panic!("{list:?}")
        };
        assert!(only.open);
        assert_eq!(only.title, "Where is the tax form?");
        assert!(!only.named);
        assert_eq!(only.began, "2026-12-28T02:15:33Z");
        let one = only.number_one.as_ref().unwrap();
        assert_eq!(one.id, "01a2ba6e-7f8e-7211-8066-3934f3e34958");
        let file = folder.path().join("session").join(FIRST);
        assert_eq!(
            one.resume.as_deref(),
            Some(format!("npi-nightly --resume '{}'", file.display()).as_str())
        );
        assert_eq!(one.note, None);
        let epsilon = only.epsilon.as_ref().unwrap();
        assert_eq!(epsilon.id, "01a2c8a5-fc7a-72ae-871a-40ebedfb21d1");
    }

    #[test]
    fn a_session_that_fresh_left_behind_is_a_conversation_of_its_own() {
        let folder = profile();
        let one = folder.path().join("session");
        fs::write(one.join(THIRD), order("What is the weather?")).unwrap();
        note(folder.path(), Who::NumberOne, THIRD);

        let list = Conversations::read(folder.path()).list(true);
        let titles: Vec<_> = list.iter().map(|it| (it.title.as_str(), it.open)).collect();
        assert_eq!(
            titles,
            [
                ("What is the weather?", true),
                ("Where is the tax form?", false)
            ]
        );
        // The service has the open one, and says so beside the command.
        let held = list[0].number_one.as_ref().unwrap();
        assert!(held.note.as_ref().unwrap().contains("voice service"));
        assert!(held.resume.is_some());
        assert_eq!(list[1].number_one.as_ref().unwrap().note, None);
    }

    #[test]
    fn a_new_conversation_gets_both_sessions_and_the_old_one_can_be_opened_again() {
        let folder = profile();
        let mut all = Conversations::read(folder.path());
        let old = all.open().unwrap();

        // New: Number One opens an empty session, and Epsilon has to follow.
        assert_eq!(all.begin(None), None);
        let new = all.open().unwrap();
        assert_ne!(new, old);
        assert_eq!(all.wanted(), Wanted::New);
        fs::write(folder.path().join("session").join(THIRD), "").unwrap();
        note(folder.path(), Who::NumberOne, THIRD);
        assert!(!all.arrived(Who::NumberOne));
        let fourth = "2026-12-31T10-00-05-000Z_0000.jsonl";
        note(folder.path(), Who::Epsilon, fourth);
        assert!(!all.arrived(Who::Epsilon));
        assert_eq!(all.wanted(), Wanted::Nothing);

        // Back: both sessions of the old one are asked for.
        let first = folder.path().join("session").join(FIRST);
        assert_eq!(all.begin(Some(old)), Some(first));
        let second = folder.path().join("live/session").join(SECOND);
        assert_eq!(all.wanted(), Wanted::Open(second));
        note(folder.path(), Who::NumberOne, FIRST);
        note(folder.path(), Who::Epsilon, SECOND);
        assert!(!all.arrived(Who::NumberOne));
        assert_eq!(all.wanted(), Wanted::Nothing);

        // A restart reads the same.
        let again = Conversations::read(folder.path());
        assert_eq!(again.open(), Some(old));
        assert_eq!(again.index.conversations.len(), 2);
    }

    #[test]
    fn number_one_staying_where_it_was_keeps_that_conversation_open() {
        let folder = profile();
        let mut all = Conversations::read(folder.path());
        let old = all.open().unwrap();
        all.begin(None);
        // NeoPi could not change the session. Its note still names the old file.
        assert!(all.arrived(Who::NumberOne));
        assert_eq!(all.open(), Some(old));
        assert_eq!(all.wanted(), Wanted::Nothing);
        assert_eq!(all.index.conversations.len(), 1);
    }

    #[test]
    fn a_neopi_that_only_starts_does_not_undo_a_change_that_waits_for_it() {
        let folder = profile();
        let one = folder.path().join("session");
        fs::write(one.join(THIRD), order("What is the weather?")).unwrap();
        let mut all = Conversations::read(folder.path());
        let other = all.find("weather").unwrap();
        all.begin(Some(other));
        // NeoPi starts with the session it had, and is told to change only after that.
        all.started(Who::NumberOne);
        assert_eq!(all.open(), Some(other));
    }

    #[test]
    fn an_empty_conversation_that_is_left_is_forgotten() {
        let folder = profile();
        let mut all = Conversations::read(folder.path());
        let old = all.open().unwrap();
        all.begin(None);
        all.begin(None);
        all.begin(Some(old));
        assert_eq!(all.index.conversations.len(), 1);
    }

    #[test]
    fn a_title_of_her_own_comes_first_and_finds_the_conversation() {
        let folder = profile();
        let one = folder.path().join("session");
        fs::write(one.join(THIRD), order("What is the tax rate?")).unwrap();
        let mut all = Conversations::read(folder.path());
        let ids: Vec<u32> = all.list(true).iter().map(|it| it.id).collect();

        assert_eq!(
            all.find("weather"),
            Err("No conversation has “weather” in its title.".into())
        );
        let both = all.find("TAX").unwrap_err();
        assert!(both.starts_with("2 conversations have “TAX”"), "{both}");
        assert_eq!(all.find("tax form"), Ok(ids[0]));
        assert_eq!(all.find(&format!("#{}", ids[1])), Ok(ids[1]));
        assert_eq!(all.find("99"), Err("There is no conversation 99.".into()));

        assert_eq!(
            all.rename(ids[1], "  Taxes   2026 "),
            Ok("Taxes 2026".into())
        );
        assert_eq!(all.find("taxes 2026"), Ok(ids[1]));
        let list = Conversations::read(folder.path()).list(false);
        let named = list.iter().find(|it| it.id == ids[1]).unwrap();
        assert!(named.named && named.title == "Taxes 2026");
        // Without a title, her first words are back.
        assert_eq!(all.rename(ids[1], ""), Ok("What is the tax rate?".into()));
    }

    #[test]
    fn a_title_never_needs_more_than_the_beginning_of_a_file() {
        let folder = profile();
        let file = folder.path().join("session").join(FIRST);
        let padding = format!("{{\"type\":\"custom\",\"pad\":\"{}\"}}\n", "x".repeat(4096));
        let mut text = padding.repeat(HEAD as usize / padding.len() + 1);
        text.push_str(&order("Too far down"));
        fs::write(&file, text).unwrap();
        let list = Conversations::read(folder.path()).list(false);
        assert_eq!(list[0].title, format!("Conversation {}", list[0].id));

        let long = "word ".repeat(40);
        assert_eq!(shorten(&long).unwrap().chars().count(), 60);
        let call = "<realtime_delegation>\n <input>Tom &amp; I</input>\n</realtime_delegation>";
        assert_eq!(her_words("custom", call).as_deref(), Some("Tom & I"));
        assert_eq!(her_words("user", "[news] a worker finished"), None);
    }

    #[test]
    fn a_lease_of_a_living_process_names_the_holder() {
        let folder = profile();
        let lease = folder
            .path()
            .join("session")
            .join(format!(".{FIRST}.lease"));
        fs::write(&lease, format!("{{\"pid\":{}}}", std::process::id())).unwrap();
        let mut all = Conversations::read(folder.path());
        let id = all.open().unwrap();
        assert_eq!(all.find_holder(id), Some(std::process::id()));
        let list = all.list(false);
        let note = list[0].number_one.as_ref().unwrap().note.clone().unwrap();
        assert!(note.contains("to read it or to fork it"), "{note}");

        // One that a killed NeoPi left behind names nobody.
        fs::write(&lease, "{\"pid\":4194399}").unwrap();
        assert_eq!(all.find_holder(id), None);
    }
}
