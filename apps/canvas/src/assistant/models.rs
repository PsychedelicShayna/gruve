//! Which model the assistant answers with: a short list to choose from, how each is served and how long it thinks.
//!
//! A page or a spoken word only wishes. One task carries the wishes out in order with the assistant's own commands,
//! reads back what it settled on, and tells every page. Nothing is shown as chosen that the assistant did not confirm,
//! and nothing is offered that it did not list.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use super::session::{Model, Session};
use super::{Assistant, Page};
use crate::hub::Hub;
use crate::settings::{Settings, Values};

/// Every level of thinking there is, from none to the most.
pub const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    OpenAi,
    Claude,
}

impl Family {
    fn name(self) -> &'static str {
        match self {
            Family::OpenAi => "openai",
            Family::Claude => "claude",
        }
    }

    /// Who serves its models, the preferred one first.
    fn providers(self) -> &'static [&'static str] {
        match self {
            Family::OpenAi => &["openai-codex", "openai"],
            Family::Claude => &["anthropic"],
        }
    }

    /// The one that is meant when only the family is named.
    fn first(self) -> &'static str {
        match self {
            Family::OpenAi => "sol",
            Family::Claude => "sonnet",
        }
    }
}

/// How a model is served. For the assistant most of these are models of their own, named with a suffix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Serving {
    Standard,
    Fast,
    Ultra,
    Long,
    FastLong,
}

impl Serving {
    /// The longer suffixes come first, so that one is never taken for the end of another.
    const ALL: [Serving; 5] = [Serving::FastLong, Serving::Long, Serving::Ultra, Serving::Fast, Serving::Standard];

    fn name(self) -> &'static str {
        match self {
            Serving::Standard => "standard",
            Serving::Fast => "fast",
            Serving::Ultra => "ultra",
            Serving::Long => "900k",
            Serving::FastLong => "fast-900k",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Serving::Standard => "",
            Serving::Fast => "-fast",
            Serving::Ultra => "-ultra",
            Serving::Long => "-900k",
            Serving::FastLong => "-fast-900k",
        }
    }

    /// As it stands after the name of a model.
    fn words(self) -> &'static str {
        match self {
            Serving::Standard => "",
            Serving::Fast => "fast",
            Serving::Ultra => "ultra-fast",
            Serving::Long => "900K",
            Serving::FastLong => "fast 900K",
        }
    }
}

/// One model of the short list.
pub struct Entry {
    pub key: &'static str,
    pub name: &'static str,
    /// What the assistant calls it when it is served the standard way.
    pub id: &'static str,
    pub family: Family,
    pub servings: &'static [Serving],
    /// The levels of thinking that are offered for it, if not all the assistant lists.
    pub efforts: Option<&'static [&'static str]>,
    /// How long it thinks when it is chosen without saying.
    pub effort: &'static str,
}

const PLAIN: &[Serving] = &[Serving::Standard];
const QUICK: &[Serving] = &[Serving::Standard, Serving::Fast];

const fn claude(key: &'static str, name: &'static str, id: &'static str) -> Entry {
    Entry { key, name, id, family: Family::Claude, servings: QUICK, efforts: None, effort: "medium" }
}

/// The only models that are offered, in the order they are shown.
pub const SHORTLIST: &[Entry] = &[
    Entry {
        key: "astra",
        name: "Astra",
        id: "gpt-6.3-astra",
        family: Family::OpenAi,
        servings: &[Serving::Standard, Serving::Fast, Serving::Long, Serving::FastLong],
        efforts: None,
        effort: "low",
    },
    Entry {
        key: "sol",
        name: "Sol",
        id: "gpt-6.2-sol",
        family: Family::OpenAi,
        servings: &[Serving::Standard, Serving::Fast, Serving::Ultra],
        efforts: None,
        effort: "low",
    },
    Entry {
        key: "terra",
        name: "Terra",
        id: "gpt-6.1-terra",
        family: Family::OpenAi,
        servings: QUICK,
        efforts: Some(&["low", "medium", "high"]),
        effort: "low",
    },
    Entry {
        key: "luna",
        name: "Luna",
        id: "gpt-6-luna",
        family: Family::OpenAi,
        servings: PLAIN,
        efforts: None,
        effort: "low",
    },
    claude("sonnet", "Sonnet 5.6", "claude-sonnet-5-6"),
    claude("opus", "Opus 5.6", "claude-opus-5-6"),
    claude("opus-5-5", "Opus 5.5", "claude-opus-5-5"),
    claude("haiku", "Haiku 5.5", "claude-haiku-5-5"),
    claude("fable", "Fable 5.2", "claude-fable-5-2"),
];

fn entry(key: &str) -> Option<&'static Entry> {
    let key = match key {
        "openai" => Family::OpenAi.first(),
        "claude" => Family::Claude.first(),
        key => key,
    };
    SHORTLIST.iter().find(|entry| entry.key == key)
}

/// How long to think, as it is wished.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effort {
    Level(&'static str),
    Harder,
    Easier,
}

/// What a person wants changed. What is left out stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wish {
    /// A key of the short list, or `openai` or `claude` for the first of a family.
    pub entry: Option<&'static str>,
    pub serving: Option<Serving>,
    pub effort: Option<Effort>,
    /// Faster or not, without leaving the long context if that is what runs. `serving` goes first.
    pub quick: Option<bool>,
    /// Only to hear which model answers now.
    pub tell: bool,
}

impl Wish {
    /// A wish as a page sends it.
    pub fn read(entry: Option<&str>, serving: Option<&str>, effort: Option<&str>) -> Result<Self, String> {
        let unknown = |what: &str, name: &str| format!("There is no {what} called `{name}`.");
        let entry = entry.map(|name| {
            let family = [Family::OpenAi.name(), Family::Claude.name()].into_iter().find(|family| *family == name);
            family.or_else(|| self::entry(name).map(|entry| entry.key)).ok_or_else(|| unknown("model", name))
        });
        let serving = serving.map(|name| {
            Serving::ALL.into_iter().find(|serving| serving.name() == name).ok_or_else(|| unknown("speed", name))
        });
        let effort = effort.map(|name| match name {
            "harder" => Ok(Effort::Harder),
            "easier" => Ok(Effort::Easier),
            name => level(name).map(Effort::Level).ok_or_else(|| unknown("level of thinking", name)),
        });
        let (entry, serving, effort) = (entry.transpose()?, serving.transpose()?, effort.transpose()?);
        Ok(Self { entry, serving, effort, ..Self::default() })
    }
}

fn level(name: &str) -> Option<&'static str> {
    LEVELS.into_iter().find(|level| *level == name)
}

/// The words that are a wish when they are all a person says, already in small letters and without punctuation.
/// Everything else about models is for the assistant, or for the sheet.
pub fn word(words: &str) -> Option<Wish> {
    let wish = Wish::default();
    let effort = |effort| Some(Wish { effort: Some(effort), ..wish });
    match words {
        "think harder" => return effort(Effort::Harder),
        "think less" => return effort(Effort::Easier),
        "fast mode" => return Some(Wish { quick: Some(true), ..wish }),
        "fast mode off" => return Some(Wish { quick: Some(false), ..wish }),
        "which model" => return Some(Wish { tell: true, ..wish }),
        _ => {}
    }
    if let Some(name) = words.strip_prefix("think ") {
        return effort(Effort::Level(match name {
            "extra high" => "xhigh",
            "maximum" => "max",
            name => level(name)?,
        }));
    }
    let name = words.strip_prefix("use ").or_else(|| words.strip_prefix("switch to "))?;
    let (name, serving) = match name.strip_suffix(" fast") {
        Some(name) => (name, Some(Serving::Fast)),
        None => (name, None),
    };
    // A recogniser writes some of these names as the words it knows.
    let entry = match name {
        "astra" | "astro" => "astra",
        "sol" | "soul" | "sole" | "saul" => "sol",
        "terra" | "tara" => "terra",
        "luna" => "luna",
        "sonnet" | "sonnet 5 6" => "sonnet",
        "opus" | "opus 5 6" => "opus",
        "opus 5 5" | "opus five five" => "opus-5-5",
        "haiku" | "haiku 5 5" => "haiku",
        "fable" | "fable 5 2" => "fable",
        "gpt" | "openai" | "open ai" => "openai",
        "claude" => "claude",
        _ => return None,
    };
    Some(Wish { entry: Some(entry), serving, ..wish })
}

/// Which of the short list a model of the assistant is, and how it is served by its name alone.
fn place(provider: &str, id: &str) -> Option<(&'static Entry, Serving)> {
    SHORTLIST.iter().filter(|entry| entry.family.providers().contains(&provider)).find_map(|entry| {
        let rest = id.strip_prefix(entry.id)?;
        Some((entry, Serving::ALL.into_iter().find(|serving| serving.suffix() == rest)?))
    })
}

/// The model the assistant has to be set to for an entry served this way, and whether its own fast mode has to be on
/// for that. `None`: this account does not have it. `prefer` is the provider that serves the running model.
fn way<'a>(entry: &Entry, serving: Serving, session: &'a Session, prefer: &str) -> Option<(&'a Model, Option<bool>)> {
    let listed = |id: String| {
        let providers = [prefer].into_iter().chain(entry.family.providers().iter().copied());
        let mut providers = providers.filter(|provider| entry.family.providers().contains(provider));
        providers.find_map(|provider| session.models.iter().find(|model| model.provider == provider && model.id == id))
    };
    let named = listed(format!("{}{}", entry.id, serving.suffix()));
    match serving {
        // A model without a suffix is served as fast as the assistant's fast mode says.
        Serving::Standard => named.map(|model| (model, Some(false))),
        Serving::Fast => named.map(|model| (model, None)).or_else(|| {
            let plain = listed(entry.id.to_owned())?;
            plain.fast.then_some((plain, Some(true)))
        }),
        _ => named.map(|model| (model, None)),
    }
}

/// The levels that are offered for an entry out of these.
fn efforts<'a>(entry: Option<&Entry>, levels: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let offered = entry.and_then(|entry| entry.efforts);
    levels.into_iter().filter(|level| offered.is_none_or(|offered| offered.contains(level))).collect()
}

fn effort_words(level: &str) -> &str {
    match level {
        "off" => "no",
        "xhigh" => "extra high",
        level => level,
    }
}

/// A choice in the words a person reads: "Sol, fast · low thinking".
fn label(name: &str, serving: Serving, effort: Option<&str>) -> String {
    let served = if serving == Serving::Standard { String::new() } else { format!(", {}", serving.words()) };
    let thinks = effort.map(|level| format!(" · {} thinking", effort_words(level))).unwrap_or_default();
    format!("{name}{served}{thinks}")
}

fn choice(entry: Option<&Entry>, name: &str, serving: Serving, effort: Option<&str>, model: &str) -> Value {
    json!({
        "entry": entry.map(|entry| entry.key),
        "family": entry.map(|entry| entry.family.name()),
        "name": name,
        "serving": serving.name(),
        "effort": effort,
        "model": model,
        "label": label(name, serving, effort),
    })
}

/// A saved model and level of thinking as a choice, for what the next start uses. `model` is `provider/id`.
pub fn describe(model: &str, thinking: Option<&str>) -> Value {
    let (provider, id) = model.split_once('/').unwrap_or(("", model));
    match place(provider, id) {
        Some((entry, serving)) => choice(Some(entry), entry.name, serving, thinking, model),
        None => choice(None, model, Serving::Standard, thinking, model),
    }
}

/// How the running model is served: by its name, or else by the assistant's fast mode.
fn served(session: &Session, serving: Serving) -> Serving {
    if serving == Serving::Standard && session.fast { Serving::Fast } else { serving }
}

/// What a page gets about the models: what answers now, and what can be chosen. While the assistant has not listed its
/// models, `known` is false and only the standard way of each entry is offered, for the next start.
pub fn view(session: &Session) -> Value {
    let known = !session.models.is_empty();
    let placed = session.model.as_ref().and_then(|model| place(&model.provider, &model.id));
    let now = session.model.as_ref().map(|model| {
        let serving = served(session, placed.map_or(Serving::Standard, |(_, serving)| serving));
        let name = placed.map_or(model.name.as_str(), |(entry, _)| entry.name);
        let running = format!("{}/{}", model.provider, model.id);
        choice(placed.map(|(entry, _)| entry), name, serving, session.thinking.as_deref(), &running)
    });
    let prefer = session.model.as_ref().map_or("", |model| model.provider.as_str());
    let entries: Vec<Value> = SHORTLIST
        .iter()
        .map(|entry| {
            let offers = |serving: &&Serving| way(entry, **serving, session, prefer).is_some();
            let servings: Vec<_> = if known {
                entry.servings.iter().filter(offers).map(|serving| serving.name()).collect()
            } else {
                vec![Serving::Standard.name()]
            };
            json!({
                "key": entry.key,
                "name": entry.name,
                "family": entry.family.name(),
                "offered": !servings.is_empty(),
                "servings": servings,
            })
        })
        .collect();
    let levels = match session.model {
        Some(_) => efforts(placed.map(|(entry, _)| entry), session.levels.iter().map(String::as_str)),
        None => LEVELS.to_vec(),
    };
    json!({"type": "models", "known": known, "now": now, "entries": entries, "efforts": levels})
}

/// The view together with what the next start uses, which is what was chosen last.
pub fn message(hub: &Hub, settings: &Settings) -> Value {
    let mut message = view(&hub.session());
    let (model, thinking) = (settings.next("model"), settings.next("thinking"));
    message["next"] = model.as_str().map(|model| describe(model, thinking.as_str())).unwrap_or_default();
    // The assistant was to run and does not: a choice is for when it starts again.
    message["away"] = json!(hub.models.away.load(Ordering::Relaxed));
    // While nothing runs, a level is chosen for the model that starts next.
    if let Some(next) = message["next"]["entry"].as_str().and_then(entry).filter(|_| message["now"].is_null()) {
        message["efforts"] = json!(efforts(Some(next), LEVELS));
    }
    message
}

/// What carrying out a wish takes.
#[derive(Debug, PartialEq)]
pub struct Plan {
    /// Commands for the assistant, one after the other.
    pub commands: Vec<Value>,
    /// Whether the assistant's own fast mode has to be on afterwards, where that matters. The assistant keeps one for
    /// each family of models, so whether it is on already is only known once the model is set.
    pub mode: Option<bool>,
    /// How the model is then served, if the wish was about that.
    pub serving: Option<Serving>,
    /// The model it then runs, as `provider/id`.
    pub model: String,
    pub thinking: Option<String>,
    /// Something to tell the person, for example that it cannot think any harder.
    pub remark: Option<String>,
}

/// Works out what a wish means for the session as it is. An error is for the person to read, and nothing is sent then.
pub fn resolve(wish: &Wish, session: &Session) -> Result<Plan, String> {
    let running = session.model.as_ref().ok_or("The assistant has not told its model yet.")?;
    let now = place(&running.provider, &running.id);
    let wished = wish.entry.and_then(entry);
    let same = wished.is_none_or(|entry| now.is_some_and(|(running, _)| running.key == entry.key));
    let chosen = wished.or(now.map(|(entry, _)| entry));
    let name = chosen.map_or(running.name.as_str(), |entry| entry.name);

    // A model that was not asked before takes its own usual level, and lists its levels only once it runs.
    let allowed =
        if same { efforts(chosen, session.levels.iter().map(String::as_str)) } else { efforts(chosen, LEVELS) };
    let current = if same { session.thinking.as_deref() } else { chosen.map(|entry| entry.effort) };
    let rank = |level: &str| LEVELS.iter().position(|known| *known == level);
    let mut remark = None;
    let thinking = match wish.effort {
        None => current,
        Some(Effort::Level(level)) if allowed.contains(&level) => Some(level),
        Some(Effort::Level(level)) => return Err(format!("{name} does not offer {} thinking.", effort_words(level))),
        Some(step) => {
            let from = current.ok_or("The assistant has not told how long it thinks.")?;
            let next = match step {
                Effort::Harder => {
                    allowed.iter().filter(|level| rank(level) > rank(from)).min_by_key(|level| rank(level))
                }
                _ => allowed.iter().filter(|level| rank(level) < rank(from)).max_by_key(|level| rank(level)),
            };
            if next.is_none() {
                let most = if step == Effort::Harder { "most" } else { "least" };
                remark = Some(format!("{name} thinks the {most} it can: {} thinking.", effort_words(from)));
            }
            Some(next.copied().unwrap_or(from))
        }
    };

    // Only faster or not: the long context stays if that is what runs.
    let long = same && matches!(now, Some((_, Serving::Long | Serving::FastLong)));
    let serving = wish.serving.or(wish.quick.map(|quick| match (quick, long) {
        (true, true) => Serving::FastLong,
        (false, true) => Serving::Long,
        (true, false) => Serving::Fast,
        (false, false) => Serving::Standard,
    }));
    let (target, mode, serving) = match chosen {
        // Only how long it thinks changes, whatever the model is.
        _ if same && serving.is_none() => (running, None, None),
        None => return Err(format!("{name} is not on the list here. Choose a model first.")),
        Some(entry) => {
            let serving = serving.unwrap_or(Serving::Standard);
            // Only the ways the short list names, whatever else the account has.
            let listed = entry.servings.contains(&serving).then(|| way(entry, serving, session, &running.provider));
            let (target, mode) = listed
                .flatten()
                .ok_or_else(|| format!("{} is not offered by this account.", label(entry.name, serving, None)))?;
            (target, mode, Some(serving))
        }
    };
    let mut commands = Vec::new();
    if target.provider != running.provider || target.id != running.id {
        let mut set = json!({"type": "set_model", "provider": target.provider, "modelId": target.id});
        if let Some(level) = thinking {
            set["thinkingLevel"] = json!(level);
        }
        commands.push(set);
    } else if let Some(level) = thinking.filter(|level| Some(*level) != session.thinking.as_deref()) {
        commands.push(json!({"type": "set_thinking_level", "level": level}));
    }
    Ok(Plan {
        commands,
        mode,
        serving,
        model: format!("{}/{}", target.provider, target.id),
        thinking: thinking.map(str::to_owned),
        remark,
    })
}

/// What is saved for the next start when no assistant runs that could be asked: only what needs no asking.
/// `begins` is the model the next start uses as things are, as `provider/id`.
fn later(wish: &Wish, begins: Option<&str>) -> Result<Values, String> {
    let mut patch = Values::new();
    if wish.serving.is_some_and(|serving| serving != Serving::Standard) || wish.quick == Some(true) {
        return Err("Without the assistant nobody knows whether this account offers that.".into());
    }
    let chosen = wish.entry.and_then(entry);
    if let Some(entry) = chosen {
        patch.insert("model".into(), json!(format!("{}/{}", entry.family.providers()[0], entry.id)));
        patch.insert("thinking".into(), json!(entry.effort));
    }
    // The level has to be one of the model that starts next: the one just wished, or else the saved one.
    let saved = begins.and_then(|model| model.split_once('/')).and_then(|(provider, id)| place(provider, id));
    let starts = chosen.or(saved.map(|(entry, _)| entry));
    // Taking the faster serving off a saved choice needs the account's other way to that model, which nobody knows.
    let slow = [Serving::Standard, Serving::Long];
    if wish.quick == Some(false) && chosen.is_none() && saved.is_some_and(|(_, serving)| !slow.contains(&serving)) {
        return Err("No assistant is running. Choose the model again to start it without its faster serving.".into());
    }
    match wish.effort {
        Some(Effort::Level(level)) if efforts(starts, [level]).is_empty() => {
            let name = starts.map_or("It", |entry| entry.name);
            return Err(format!("{name} does not offer {} thinking.", effort_words(level)));
        }
        Some(Effort::Level(level)) => drop(patch.insert("thinking".into(), json!(level))),
        Some(_) => return Err("No assistant is running. Choose a level of thinking in the settings.".into()),
        None => {}
    }
    if patch.is_empty() && begins.is_none() {
        return Err("No assistant is running, and no model is chosen for the next start.".into());
    }
    Ok(patch)
}

/// The way in for wishes, kept in the hub so that words and pages reach it alike.
pub struct Door {
    wishes: mpsc::UnboundedSender<Asked>,
    /// Taken by the one task that carries the wishes out.
    taken: Mutex<Option<mpsc::UnboundedReceiver<Asked>>>,
    changed: Notify,
    /// The assistant was to run and does not, because it could not start or has gone.
    away: AtomicBool,
}

/// A wish, and the page that waits for what came of it, with its own number for the question.
type Asked = (Wish, Option<(Page, u64)>);

impl Default for Door {
    fn default() -> Self {
        let (wishes, taken) = mpsc::unbounded_channel();
        Self { wishes, taken: Mutex::new(Some(taken)), changed: Notify::new(), away: AtomicBool::new(false) }
    }
}

impl Door {
    /// Wishes are carried out in the order they come, so that two steps of thinking harder are two steps.
    pub fn ask(&self, wish: Wish, asker: Option<(Page, u64)>) {
        let _ = self.wishes.send((wish, asker));
    }

    /// Whether the assistant is gone, or there again. Until it is there, a choice is for when it starts.
    pub fn away(&self, away: bool) {
        self.away.store(away, Ordering::Relaxed);
        self.changed();
    }

    /// The session may be another now.
    pub fn changed(&self) {
        self.changed.notify_one();
    }
}

/// Carries out the wishes that come through the hub's door, and tells every page when the model, its serving or its
/// thinking is another, whoever changed it.
pub fn start(hub: Arc<Hub>, settings: Arc<Settings>, assistant: Option<Assistant>) {
    let taken = hub.models.taken.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let Some(mut wishes) = taken else { return };
    // What a page is told is compared whole: that the assistant has gone changes nothing in its session. It is taken
    // here and not in the task, which may first run after the assistant has gone.
    let mut told = message(&hub, &settings);
    tokio::spawn(async move {
        loop {
            let asked = tokio::select! {
                asked = wishes.recv() => asked,
                () = hub.models.changed.notified() => None,
            };
            let outcome = match &asked {
                Some((wish, _)) => Some(carry(&hub, &settings, assistant.as_ref(), wish).await),
                None => None,
            };
            let seen = message(&hub, &settings);
            let mut news = seen.clone();
            // A page says in a line what was chosen, and what another window or a word has changed.
            let other = !told["now"].is_null() && !seen["now"].is_null() && told["now"] != seen["now"];
            let runs = news["now"]["label"].as_str().map(str::to_owned);
            let later = news["next"]["label"].as_str().map(|next| format!("{next} at the next start"));
            match &outcome {
                Some(Ok(remark)) => news["note"] = json!(remark.clone().or(runs).or(later)),
                _ if other => news["note"] = json!(runs),
                _ => {}
            }
            if seen != told || matches!(outcome, Some(Ok(_))) {
                hub.tell(news);
            }
            told = seen;
            match (outcome, asked) {
                (Some(outcome), Some((_, Some((page, id))))) => {
                    let mut reply = json!({"type": "models", "reply": id});
                    if let Err(problem) = outcome {
                        reply["error"] = json!(problem);
                    }
                    page.tell(&reply);
                }
                (Some(Err(problem)), _) => hub.tell(json!({"type": "problem", "text": problem})),
                _ => {}
            }
        }
    });
}

/// Carries out one wish. `Ok` may hold a remark for the person; an error is for them, too.
async fn carry(
    hub: &Hub,
    settings: &Settings,
    assistant: Option<&Assistant>,
    wish: &Wish,
) -> Result<Option<String>, String> {
    let mut session = hub.session();
    let there = assistant.filter(|_| !hub.models.away.load(Ordering::Relaxed));
    if let Some(assistant) = there.filter(|_| !session.models.is_empty() && session.model.is_none()) {
        // Reading back failed after an earlier change. It is asked once more before anything is said or refused.
        for question in Session::questions_after_a_change() {
            let _ = assistant.command(question).await;
        }
        session = hub.session();
    }
    if wish.tell {
        if there.is_some() && session.model.is_none() {
            return Err("The assistant has not told which model runs now. Try again in a moment.".into());
        }
        let known = session.model.is_some() || !settings.next("model").is_null();
        return known.then_some(None).ok_or_else(|| "No assistant is running, and no model is chosen.".into());
    }
    let Some(assistant) = there else {
        // One that is to run starts again with what was chosen in this run, saved or not, and else with what this run
        // began with, which its command line may have set. Without one, the next start uses what is saved.
        let (model, thinking) = assistant.and_then(Assistant::begins_with).unwrap_or_default();
        // What is saved follows from what is saved now, so both are one step of the store: a model that the sheet or
        // another canvas saved in between is the one the level has to fit.
        let mut made = None;
        let kept = settings.change(|latest| {
            let begun = |key: &str| {
                let value = if assistant.is_some() { latest.get(key) } else { latest.next(key) };
                value.as_str().map(str::to_owned)
            };
            let (model, thinking) = (model.or_else(|| begun("model")), thinking.or_else(|| begun("thinking")));
            let patch = later(wish, model.as_deref());
            made = Some((patch.clone(), model, thinking));
            patch.map_err(|problem| (String::new(), problem))
        });
        let Some((patch, model, thinking)) = made else { return Err("The settings could not be read.".into()) };
        let patch = patch?;
        let kept = kept.map_err(|(_, problem)| problem);
        let Some(assistant) = assistant else { return kept.map(|_| None) };
        let text = |key: &str, was: Option<String>| patch.get(key).and_then(Value::as_str).map(str::to_owned).or(was);
        assistant.begin_with(text("model", model), text("thinking", thinking));
        return Ok(kept
            .err()
            .map(|problem| format!("Chosen for when the assistant starts again. Not saved: {problem}")));
    };
    if session.models.is_empty() {
        return Err("The assistant has not told which models it has. Try again in a moment.".into());
    }
    let plan = resolve(wish, &session)?;
    for command in &plan.commands {
        assistant.command(command.clone()).await.map_err(|why| why.to_string())?;
    }
    // The fast mode of the model that runs now, which may be of another family than the one before.
    // Only if that is the model wished for: the mode of another one is not this wish's to change.
    let read = hub.session();
    let took = read.model.as_ref().is_some_and(|model| format!("{}/{}", model.provider, model.id) == plan.model);
    if let Some(enabled) = plan.mode.filter(|enabled| took && *enabled != read.fast) {
        let mode = json!({"type": "set_fast_mode", "enabled": enabled});
        assistant.command(mode).await.map_err(|why| why.to_string())?;
    }
    // Only the assistant knows what it settled on.
    let session = hub.session();
    let now = view(&session)["now"].take();
    let runs = now["label"].as_str().unwrap_or("something it has not told");
    if now["model"] != plan.model.as_str() || plan.serving.is_some_and(|serving| now["serving"] != serving.name()) {
        return Err(format!("The assistant did not take that. It runs {runs}."));
    }
    if plan.thinking.is_some() && session.thinking != plan.thinking {
        return Err(format!("The assistant settled on something else: {runs}."));
    }
    // What runs is what the assistant starts with again in this run, and what the next start begins with. Where
    // nothing is saved, the sheet says so.
    assistant.begin_with(Some(plan.model.clone()), session.thinking.clone());
    let mut patch = Values::new();
    patch.insert("model".into(), json!(plan.model));
    if let Some(level) = session.thinking.as_deref().filter(|level| LEVELS.contains(level)) {
        patch.insert("thinking".into(), json!(level));
    }
    if settings.message()["capabilities"]["saves"] == true
        && let Err((_, problem)) = settings.configure(&patch)
    {
        return Ok(Some(format!("{runs}, but it was not saved: {problem}")));
    }
    Ok(plan.remark)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(provider: &str, id: &str, fast: bool) -> Model {
        Model { provider: provider.into(), id: id.into(), name: id.to_uppercase(), fast, ..Model::default() }
    }

    /// An account that has everything of the two families but Opus 5.5, Sol's fast serving only as a mode, and Haiku
    /// without a fast mode.
    fn session(provider: &str, id: &str, thinking: &str) -> Session {
        let codex = ["gpt-6.3-astra", "gpt-6.3-astra-fast", "gpt-6.3-astra-900k", "gpt-6.3-astra-fast-900k"];
        let codex =
            codex.into_iter().chain(["gpt-6.2-sol", "gpt-6.2-sol-ultra", "gpt-6.1-terra", "gpt-6.1-terra-fast"]);
        let claude = ["claude-sonnet-5-6", "claude-opus-5-6", "claude-haiku-5-5", "claude-fable-5-2"];
        let mut models: Vec<Model> =
            codex.chain(["gpt-6-luna"]).map(|id| model("openai-codex", id, id == "gpt-6.2-sol")).collect();
        models.extend(claude.into_iter().map(|id| model("anthropic", id, id != "claude-haiku-5-5")));
        models.push(model("elsewhere", "other-1", false));
        Session {
            model: models.iter().find(|model| model.provider == provider && model.id == id).cloned(),
            thinking: Some(thinking.into()),
            levels: LEVELS.map(String::from).to_vec(),
            models,
            ..Session::default()
        }
    }

    fn wish(entry: Option<&str>, serving: Option<&str>, effort: Option<&str>) -> Wish {
        Wish::read(entry, serving, effort).unwrap()
    }

    fn types(plan: &Plan) -> Vec<&str> {
        plan.commands.iter().map(|command| command["type"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_page_sees_what_runs_and_only_what_the_account_offers() {
        let seen = view(&session("openai-codex", "gpt-6.3-astra-fast-900k", "low"));
        assert_eq!(seen["known"], true);
        assert_eq!(
            seen["now"],
            json!({"entry": "astra", "family": "openai", "name": "Astra", "serving": "fast-900k", "effort": "low",
                "model": "openai-codex/gpt-6.3-astra-fast-900k", "label": "Astra, fast 900K · low thinking"})
        );
        let offered = |key: &str| {
            let entry = seen["entries"].as_array().unwrap().iter().find(|entry| entry["key"] == key).unwrap();
            (entry["offered"].as_bool().unwrap(), entry["servings"].clone())
        };
        assert_eq!(offered("astra"), (true, json!(["standard", "fast", "900k", "fast-900k"])));
        // Its fast serving is no model of its own here, but the assistant's fast mode.
        assert_eq!(offered("sol"), (true, json!(["standard", "fast", "ultra"])));
        assert_eq!(offered("luna"), (true, json!(["standard"])));
        assert_eq!(offered("sonnet"), (true, json!(["standard", "fast"])));
        assert_eq!(offered("haiku"), (true, json!(["standard"])));
        assert_eq!(offered("opus-5-5"), (false, json!([])));
        assert_eq!(seen["efforts"], json!(LEVELS));
    }

    #[test]
    fn the_fast_mode_and_a_narrower_range_show_in_what_runs() {
        let mut running = session("anthropic", "claude-sonnet-5-6", "medium");
        running.fast = true;
        let seen = view(&running);
        assert_eq!(
            (&seen["now"]["serving"], &seen["now"]["label"]),
            (&json!("fast"), &json!("Sonnet 5.6, fast · medium thinking"))
        );
        let seen = view(&session("openai-codex", "gpt-6.1-terra", "off"));
        assert_eq!(seen["efforts"], json!(["low", "medium", "high"]));
        assert_eq!(seen["now"]["label"], "Terra · no thinking");
    }

    #[test]
    fn a_model_outside_the_list_is_named_as_the_assistant_names_it() {
        let seen = view(&session("elsewhere", "other-1", "high"));
        assert_eq!((&seen["now"]["entry"], &seen["now"]["name"]), (&Value::Null, &json!("OTHER-1")));
        assert_eq!(seen["now"]["label"], "OTHER-1 · high thinking");
        // The same name from another provider is not the listed model.
        assert_eq!(describe("elsewhere/gpt-6.2-sol", None)["entry"], Value::Null);
        assert_eq!(describe("openai/gpt-6.2-sol-ultra", Some("max"))["label"], "Sol, ultra-fast · max thinking");
    }

    #[test]
    fn before_the_assistant_has_told_anything_only_the_plain_models_are_offered() {
        let seen = view(&Session::default());
        assert_eq!((&seen["known"], &seen["now"]), (&json!(false), &Value::Null));
        for entry in seen["entries"].as_array().unwrap() {
            assert_eq!((&entry["offered"], &entry["servings"]), (&json!(true), &json!(["standard"])), "{entry}");
        }
        assert_eq!(seen["efforts"], json!(LEVELS));
    }

    #[test]
    fn another_model_starts_at_its_own_thinking_and_the_standard_serving() {
        let running = session("openai-codex", "gpt-6.3-astra-fast", "max");
        let plan = resolve(&wish(Some("claude"), None, None), &running).unwrap();
        assert_eq!(
            plan.commands,
            [
                json!({"type": "set_model", "provider": "anthropic", "modelId": "claude-sonnet-5-6", "thinkingLevel": "medium"})
            ]
        );
        assert_eq!((plan.model.as_str(), plan.thinking.as_deref()), ("anthropic/claude-sonnet-5-6", Some("medium")));
        // One wish can say all of it.
        let plan = resolve(&wish(Some("sol"), Some("ultra"), Some("high")), &running).unwrap();
        assert_eq!(
            plan.commands,
            [
                json!({"type": "set_model", "provider": "openai-codex", "modelId": "gpt-6.2-sol-ultra", "thinkingLevel": "high"})
            ]
        );
        let plan =
            resolve(&wish(Some("openai"), None, None), &session("anthropic", "claude-fable-5-2", "high")).unwrap();
        assert_eq!(
            (&plan.commands[0]["modelId"], &plan.commands[0]["thinkingLevel"]),
            (&json!("gpt-6.2-sol"), &json!("low"))
        );
    }

    #[test]
    fn the_same_model_keeps_what_was_not_wished() {
        let running = session("openai-codex", "gpt-6.3-astra-fast", "high");
        let plan = resolve(&wish(None, None, Some("max")), &running).unwrap();
        assert_eq!(plan.commands, [json!({"type": "set_thinking_level", "level": "max"})]);
        assert_eq!(plan.model, "openai-codex/gpt-6.3-astra-fast");
        let plan = resolve(&wish(None, Some("fast-900k"), None), &running).unwrap();
        assert_eq!(plan.commands[0]["modelId"], "gpt-6.3-astra-fast-900k");
        assert_eq!(plan.commands[0]["thinkingLevel"], "high");
        // Asking for what runs already sends nothing.
        let plan = resolve(&wish(Some("astra"), Some("fast"), Some("high")), &running).unwrap();
        assert_eq!((plan.commands.len(), plan.remark), (0, None));
    }

    #[test]
    fn fast_is_a_model_of_its_own_where_there_is_one_and_else_the_fast_mode() {
        let plan = resolve(&wish(None, Some("fast"), None), &session("openai-codex", "gpt-6.1-terra", "low")).unwrap();
        assert_eq!((types(&plan), &plan.commands[0]["modelId"]), (vec!["set_model"], &json!("gpt-6.1-terra-fast")));
        let mut running = session("anthropic", "claude-sonnet-5-6", "medium");
        let plan = resolve(&wish(None, Some("fast"), None), &running).unwrap();
        assert_eq!((plan.commands.len(), plan.mode, plan.serving), (0, Some(true), Some(Serving::Fast)));
        running.fast = true;
        let plan = resolve(&wish(None, Some("standard"), None), &running).unwrap();
        assert_eq!((plan.commands.len(), plan.mode, plan.serving), (0, Some(false), Some(Serving::Standard)));
        // Another model is chosen as it is usually served, so the mode has to be off for it, too.
        let plan = resolve(&wish(Some("opus"), None, None), &running).unwrap();
        assert_eq!((types(&plan), plan.mode), (vec!["set_model"], Some(false)));
        let plan = resolve(&wish(Some("sol"), Some("fast"), None), &running).unwrap();
        assert_eq!((types(&plan), &plan.commands[0]["modelId"]), (vec!["set_model"], &json!("gpt-6.2-sol")));
        assert_eq!(plan.mode, Some(true));
        // Leaving a family says nothing about the mode of the one that comes: it is asked to be off there as well.
        let plan = resolve(&wish(Some("sonnet"), None, None), &session("openai-codex", "gpt-6-luna", "low")).unwrap();
        assert_eq!((types(&plan), plan.mode, plan.serving), (vec!["set_model"], Some(false), Some(Serving::Standard)));
    }

    #[test]
    fn only_the_ways_of_the_short_list_are_taken_whatever_the_account_has() {
        let mut running = session("openai-codex", "gpt-6-luna", "low");
        running.models.push(model("openai-codex", "gpt-6-luna-fast", false));
        running.models.push(model("openai-codex", "gpt-6.2-sol-900k", false));
        running.models.iter_mut().for_each(|model| model.fast = true);
        for wished in [word("fast mode").unwrap(), word("use luna fast").unwrap(), wish(None, Some("fast"), None)] {
            assert_eq!(resolve(&wished, &running), Err("Luna, fast is not offered by this account.".into()));
        }
        let problem = resolve(&wish(Some("sol"), Some("900k"), None), &running);
        assert_eq!(problem, Err("Sol, 900K is not offered by this account.".into()));
    }

    #[test]
    fn faster_or_not_keeps_the_long_context() {
        let to = |id: &str, words: &str| {
            let plan = resolve(&word(words).unwrap(), &session("openai-codex", id, "low")).unwrap();
            (plan.model, plan.commands.len())
        };
        assert_eq!(to("gpt-6.3-astra-900k", "fast mode"), ("openai-codex/gpt-6.3-astra-fast-900k".into(), 1));
        assert_eq!(to("gpt-6.3-astra-fast-900k", "fast mode off"), ("openai-codex/gpt-6.3-astra-900k".into(), 1));
        assert_eq!(to("gpt-6.3-astra-900k", "fast mode off"), ("openai-codex/gpt-6.3-astra-900k".into(), 0));
        assert_eq!(to("gpt-6.3-astra", "fast mode"), ("openai-codex/gpt-6.3-astra-fast".into(), 1));
        assert_eq!(to("gpt-6.2-sol-ultra", "fast mode off"), ("openai-codex/gpt-6.2-sol".into(), 1));
        // A click on Standard means the standard serving, also from the long context.
        let plan = resolve(&wish(None, Some("standard"), None), &session("openai-codex", "gpt-6.3-astra-900k", "low"));
        assert_eq!(plan.unwrap().model, "openai-codex/gpt-6.3-astra");
    }

    #[test]
    fn what_the_account_lacks_is_refused_and_nothing_is_sent() {
        let running = session("openai-codex", "gpt-6-luna", "low");
        for (wished, problem) in [
            (wish(Some("opus-5-5"), None, None), "Opus 5.5 is not offered by this account."),
            (wish(None, Some("fast"), None), "Luna, fast is not offered by this account."),
            (wish(Some("haiku"), Some("fast"), None), "Haiku 5.5, fast is not offered by this account."),
            (wish(Some("terra"), Some("ultra"), None), "Terra, ultra-fast is not offered by this account."),
            (wish(Some("terra"), None, Some("max")), "Terra does not offer max thinking."),
        ] {
            assert_eq!(resolve(&wished, &running), Err(problem.into()));
        }
        let other = session("elsewhere", "other-1", "low");
        assert_eq!(
            resolve(&wish(None, Some("fast"), None), &other),
            Err("OTHER-1 is not on the list here. Choose a model first.".into())
        );
        // How long it thinks can be set all the same.
        let plan = resolve(&wish(None, None, Some("high")), &other).unwrap();
        assert_eq!(plan.commands, [json!({"type": "set_thinking_level", "level": "high"})]);
        assert!(resolve(&wish(None, None, Some("high")), &Session::default()).is_err());
    }

    #[test]
    fn thinking_goes_one_step_and_stops_at_the_end_of_what_is_offered() {
        let step = |running: &Session, way: &str| {
            let plan = resolve(&wish(None, None, Some(way)), running).unwrap();
            (plan.thinking.unwrap(), plan.commands.len(), plan.remark)
        };
        let terra = session("openai-codex", "gpt-6.1-terra", "medium");
        assert_eq!(step(&terra, "harder"), ("high".into(), 1, None));
        assert_eq!(step(&terra, "easier"), ("low".into(), 1, None));
        let terra = session("openai-codex", "gpt-6.1-terra", "high");
        let said = "Terra thinks the most it can: high thinking.";
        assert_eq!(step(&terra, "harder"), ("high".into(), 0, Some(said.into())));
        // From a level that was set elsewhere it goes to the nearest one that is offered.
        assert_eq!(step(&session("openai-codex", "gpt-6.1-terra", "max"), "easier"), ("high".into(), 1, None));
        let mut sol = session("openai-codex", "gpt-6.2-sol", "low");
        sol.levels = vec!["off".into(), "low".into(), "high".into()];
        assert_eq!(step(&sol, "harder"), ("high".into(), 1, None));
        assert_eq!(step(&sol, "easier"), ("off".into(), 1, None));
        sol.thinking = Some("off".into());
        assert_eq!(step(&sol, "easier"), ("off".into(), 0, Some("Sol thinks the least it can: no thinking.".into())));
    }

    #[test]
    fn a_wish_is_only_a_whole_utterance_of_the_few_words() {
        let entry = |key| Some(Wish { entry: Some(key), ..Wish::default() });
        assert_eq!(word("use sol"), entry("sol"));
        assert_eq!(word("switch to soul"), entry("sol"));
        assert_eq!(word("use astro"), entry("astra"));
        assert_eq!(word("use opus"), entry("opus"));
        assert_eq!(word("switch to opus 5 5"), entry("opus-5-5"));
        assert_eq!(word("use open ai"), entry("openai"));
        assert_eq!(word("switch to claude"), entry("claude"));
        assert_eq!(
            word("use terra fast"),
            Some(Wish { entry: Some("terra"), serving: Some(Serving::Fast), ..Wish::default() })
        );
        let effort = |effort| Some(Wish { effort: Some(effort), ..Wish::default() });
        assert_eq!(word("think harder"), effort(Effort::Harder));
        assert_eq!(word("think less"), effort(Effort::Easier));
        assert_eq!(word("think extra high"), effort(Effort::Level("xhigh")));
        assert_eq!(word("think maximum"), effort(Effort::Level("max")));
        assert_eq!(word("think off"), effort(Effort::Level("off")));
        assert_eq!(word("fast mode"), Some(Wish { quick: Some(true), ..Wish::default() }));
        assert_eq!(word("fast mode off"), Some(Wish { quick: Some(false), ..Wish::default() }));
        assert!(word("which model").unwrap().tell);
        for other in [
            "use sol for the chart",
            "use red",
            "use",
            "think about it",
            "think",
            "stop thinking",
            "go faster",
            "models",
            "show models",
            "long context",
            "normal speed",
            "which model is best for charts",
            "sol",
            "use ultra",
        ] {
            assert_eq!(word(other), None, "{other}");
        }
    }

    #[test]
    fn a_page_cannot_wish_for_what_does_not_exist() {
        assert_eq!(wish(Some("openai"), Some("900k"), Some("xhigh")).serving, Some(Serving::Long));
        for (entry, serving, effort) in
            [(Some("gpt-9"), None, None), (None, Some("warp"), None), (None, None, Some("huge"))]
        {
            assert!(Wish::read(entry, serving, effort).is_err());
        }
    }
}
