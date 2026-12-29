//! Settings: what the command line sets, kept in one place so that a page can show all of it and change what can change.
//!
//! Every setting has up to three layers, and the first that is there counts: the command line of this run, the settings
//! file, the default. Some apply while the canvas runs, some only at the next start, and some are never set from a page.

use std::collections::HashMap;
use std::fs::{File, Permissions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::hub::Hub;

pub type Values = Map<String, Value>;

/// When a change of a setting counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Applies {
    /// At once. Whoever uses the setting follows `Settings::watch`.
    Live,
    /// It is saved, and the next start uses it.
    NextStart,
    /// Only the command line sets it. A page shows it and never changes it.
    Fixed,
}

impl Applies {
    fn name(self) -> &'static str {
        match self {
            Applies::Live => "live",
            Applies::NextStart => "next-start",
            Applies::Fixed => "fixed",
        }
    }
}

/// One setting. A part of the program keeps its own in a `const SETTINGS: &[Spec]` and adds them to `specs`.
pub struct Spec {
    pub key: &'static str,
    pub applies: Applies,
    /// How the command line sets it, as `--help` writes it: `--port N`.
    pub flag: &'static str,
    /// The option that stands for "none" on the command line, if there is one: `--no-file`.
    pub none: &'static str,
    pub default: fn() -> Value,
    /// Says whether a page may set this value, and returns it the way it is kept.
    pub check: fn(&Value) -> Result<Value, String>,
    /// If there are only these, a page offers them instead of a field.
    pub choices: &'static [&'static str],
}

/// Every setting there is. Another part of the program adds its own with one more `chain`.
pub fn specs() -> Vec<&'static Spec> {
    RUNTIME.iter().chain(crate::assistant::session_context::SETTINGS).collect()
}

/// Everything the command line has.
pub const RUNTIME: &[Spec] = &[
    Spec {
        key: "port",
        applies: Applies::NextStart,
        flag: "--port N",
        none: "",
        default: || json!(8790),
        check: port,
        choices: &[],
    },
    Spec {
        key: "model",
        applies: Applies::NextStart,
        flag: "--model NAME",
        none: "",
        default: || Value::Null,
        check: model,
        choices: &[],
    },
    Spec {
        key: "thinking",
        applies: Applies::NextStart,
        flag: "--thinking LEVEL",
        none: "",
        default: || json!("low"),
        check: |value| one_of(value, THINKING),
        choices: THINKING,
    },
    Spec {
        key: "voice",
        applies: Applies::NextStart,
        flag: "--voice ENGINE",
        none: "",
        default: || json!("off"),
        check: voice,
        choices: VOICES,
    },
    Spec {
        key: "file",
        applies: Applies::Fixed,
        flag: "--file PATH",
        none: "--no-file",
        default: || path_value(crate::default_file()),
        check: never,
        choices: &[],
    },
    Spec {
        key: "assistant",
        applies: Applies::Fixed,
        flag: "--assistant PROGRAM",
        none: "--no-assistant",
        default: || path_value(crate::assistant::Launch::find_program()),
        check: never,
        choices: &[],
    },
    Spec {
        key: "web",
        applies: Applies::Fixed,
        flag: "--web DIR",
        none: "",
        default: || Value::Null,
        check: never,
        choices: &[],
    },
];

const THINKING: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// A page never names a program to run, so of all engines it can only choose the one that has a name.
const VOICES: &[&str] = &["off", "phonon"];

fn path_value(path: Option<PathBuf>) -> Value {
    path.map_or(Value::Null, |path| json!(path.display().to_string()))
}

fn never(_: &Value) -> Result<Value, String> {
    Err("Only the command line sets this.".into())
}

fn one_of(value: &Value, choices: &[&str]) -> Result<Value, String> {
    match value.as_str() {
        Some(word) if choices.contains(&word) => Ok(json!(word)),
        _ => Err(format!("This is one of: {}.", choices.join(", "))),
    }
}

/// A field on a page gives text, so a number may come as one.
fn port(value: &Value) -> Result<Value, String> {
    let number = match value {
        Value::String(text) => text.trim().parse::<u64>().ok(),
        other => other.as_u64(),
    };
    match number {
        Some(port @ 1..=65535) => Ok(json!(port)),
        _ => Err("A port is a number from 1 to 65535.".into()),
    }
}

/// The name becomes an argument of the assistant's program, so it must not look like an option of it.
fn model(value: &Value) -> Result<Value, String> {
    let name = value.as_str().map(str::trim).ok_or("A model is a name such as provider/model.")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "._:/@-".contains(c);
    if name.is_empty() || name.len() > 120 || name.starts_with('-') || !name.chars().all(plain) {
        return Err("A model is a name such as provider/model, without spaces.".into());
    }
    Ok(json!(name))
}

fn voice(value: &Value) -> Result<Value, String> {
    let name = one_of(value, VOICES)?;
    if name == "phonon" {
        crate::voice::command("phonon").map_err(|e| format!("{e:#}"))?;
    }
    Ok(name)
}

pub struct Settings {
    hub: Arc<Hub>,
    /// Where they are saved. Without one nothing is read or written.
    path: Option<PathBuf>,
    specs: Vec<&'static Spec>,
    state: Mutex<State>,
    changes: watch::Sender<Arc<Values>>,
    /// Which run of the canvas this is. A page tells the pictures of one run apart by their `revision`.
    run: u64,
}

#[derive(Clone, Default)]
struct State {
    /// What runs now.
    running: Values,
    /// Where each running value comes from: `command-line`, `saved` or `default`.
    from: HashMap<&'static str, &'static str>,
    /// What the file holds of the settings that are known, and valid.
    saved: Values,
    /// The file as it is, with whatever else is in it.
    file: Values,
    /// Why the file cannot be used. It is left as it is then.
    broken: Option<String>,
    /// Settings that apply in another way than their `Spec` says, and the choices they have instead.
    promoted: HashMap<&'static str, (Applies, Option<Vec<String>>)>,
    /// How many times the settings have changed in this run. Pages get news and answers by two ways, and tell by this
    /// which is the newer.
    revision: u64,
    /// The revision at which each setting last got another value, for those that did in this run. A save that was
    /// made from an older picture of that setting is refused.
    changed: HashMap<String, u64>,
}

/// The settings as they are at the moment of a change, under the lock that the change holds: the file was read
/// again for it, so what another canvas saved since is in it.
pub struct Latest<'a> {
    state: &'a State,
    specs: &'a [&'static Spec],
}

impl Latest<'_> {
    /// What runs now, as `Settings::get`.
    pub fn get(&self, key: &str) -> Value {
        self.state.running.get(key).cloned().unwrap_or_default()
    }

    /// What the next start uses, as `Settings::next`.
    pub fn next(&self, key: &str) -> Value {
        let default = || self.specs.iter().find(|spec| spec.key == key).map(|spec| (spec.default)());
        self.state.saved.get(key).cloned().or_else(default).unwrap_or_default()
    }
}

/// Why settings were not changed.
#[derive(Debug)]
pub struct Refused {
    /// The setting it is about, if it is about one.
    pub key: String,
    pub text: String,
    /// The settings as they are now, as `Settings::message`, when the change was made from an older picture of them.
    pub now: Option<Value>,
}

impl Refused {
    fn plain((key, text): (String, String)) -> Self {
        Self { key, text, now: None }
    }
}

const STALE: &str = "This was changed elsewhere in the meantime, so it was not saved over that. It shows as it is now.";

impl State {
    fn applies(&self, spec: &Spec) -> Applies {
        self.promoted.get(spec.key).map_or(spec.applies, |(applies, _)| *applies)
    }
}

impl Settings {
    /// `given` is what the command line of this run sets, which nothing saved changes.
    pub fn open(hub: Arc<Hub>, path: Option<PathBuf>, given: &Values) -> Self {
        Self::with(specs(), hub, path, given)
    }

    fn with(specs: Vec<&'static Spec>, hub: Arc<Hub>, path: Option<PathBuf>, given: &Values) -> Self {
        let mut state = State::default();
        match path.as_deref().map(read) {
            Some(Ok(file)) => state.file = file,
            Some(Err(problem)) => {
                eprintln!("{problem} It is left as it is, and no setting is saved.");
                state.broken = Some(problem);
            }
            None => {}
        }
        for spec in &specs {
            if let Some(value) = state.file.get(spec.key).filter(|_| spec.applies != Applies::Fixed) {
                match (spec.check)(value) {
                    Ok(value) => drop(state.saved.insert(spec.key.into(), value)),
                    Err(problem) => eprintln!("The saved setting `{}` is not used. {problem}", spec.key),
                }
            }
            let (value, from) = match (given.get(spec.key), state.saved.get(spec.key)) {
                (Some(value), _) => (value.clone(), "command-line"),
                (None, Some(value)) => (value.clone(), "saved"),
                (None, None) => ((spec.default)(), "default"),
            };
            state.running.insert(spec.key.into(), value);
            state.from.insert(spec.key, from);
        }
        let changes = watch::Sender::new(Arc::new(state.running.clone()));
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        Self { hub, path, specs, state: Mutex::new(state), changes, run }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn spec(&self, key: &str) -> Option<&'static Spec> {
        self.specs.iter().copied().find(|spec| spec.key == key)
    }

    /// What runs now. `Null` for a setting that is not set, or that does not exist.
    pub fn get(&self, key: &str) -> Value {
        self.state().running.get(key).cloned().unwrap_or_default()
    }

    /// What the next start uses if its command line does not say otherwise: what is saved, or else the default.
    pub fn next(&self, key: &str) -> Value {
        let saved = self.state().saved.get(key).cloned();
        saved.or_else(|| Some((self.spec(key)?.default)())).unwrap_or_default()
    }

    /// The running values, and every change of one that applies live.
    #[allow(dead_code, reason = "for the parts whose settings change while the canvas runs")]
    pub fn watch(&self) -> watch::Receiver<Arc<Values>> {
        self.changes.subscribe()
    }

    /// Something else runs than what was asked for, for example because a saved engine is not installed any more.
    pub fn runs(&self, key: &str, value: Value) {
        if let Some(spec) = self.spec(key) {
            let mut state = self.state();
            // Neither the command line nor the file has asked for what runs now.
            let from = if value == (spec.default)() { "default" } else { "fallback" };
            state.from.insert(spec.key, from);
            state.running.insert(spec.key.into(), value);
            state.revision += 1;
            let at = state.revision;
            state.changed.insert(spec.key.to_owned(), at);
            self.changes.send_replace(Arc::new(state.running.clone()));
        }
    }

    /// Lets a setting apply in another way from now on, with these choices if any are given. For a part that learns only
    /// while it runs what it can change.
    #[allow(dead_code, reason = "for the parts that can change a setting once the assistant is there")]
    pub fn promote(&self, key: &str, applies: Applies, choices: Option<Vec<String>>) {
        let Some(spec) = self.spec(key) else { return };
        let message = {
            let mut state = self.state();
            state.promoted.insert(spec.key, (applies, choices));
            state.revision += 1;
            self.message_of(&state)
        };
        self.hub.tell(message);
    }

    /// Changes settings: `null` takes one back to its default. All of the patch applies or none of it. Every page hears of
    /// what has changed. A refusal names the setting it is about, if it is about one.
    pub fn configure(&self, patch: &Values) -> Result<Value, (String, String)> {
        self.apply(None, |_| Ok(patch.clone())).map_err(|refused| (refused.key, refused.text))
    }

    /// The same for a patch that was made from the picture of the settings with this `revision`, as a page has it
    /// that was typed in for a while. If a setting it names got another value since, by anyone and also by another
    /// canvas that saved to the same file, nothing changes, and the refusal carries the settings as they are now:
    /// whoever asked can merge and ask again. Without a revision it is `configure`.
    pub fn configure_since(&self, patch: &Values, revision: Option<u64>) -> Result<Value, Refused> {
        self.apply(revision, |_| Ok(patch.clone()))
    }

    /// Changes settings from what they are at that moment: `make` gets the latest state and gives the patch, and
    /// nothing else can change them in between. For whoever adds to a value or derives one from another, where a
    /// value that was read before would write over what was saved since. `make` is always called, also when nothing
    /// can be saved, so that its caller knows what it asked for.
    pub fn change(
        &self,
        make: impl FnOnce(&Latest) -> Result<Values, (String, String)>,
    ) -> Result<Value, (String, String)> {
        self.apply(None, make).map_err(|refused| (refused.key, refused.text))
    }

    fn apply(
        &self,
        since: Option<u64>,
        make: impl FnOnce(&Latest) -> Result<Values, (String, String)>,
    ) -> Result<Value, Refused> {
        let mut state = self.state();
        let mut next = state.clone();
        next.revision += 1;
        // Every canvas of this person keeps its settings in the one file, so another may have written since it was read.
        // Only what this patch names changes in it.
        let mut unusable = state.broken.clone();
        if let Some(path) = self.path.as_ref().filter(|_| unusable.is_none()) {
            match read(path) {
                Ok(file) if file != next.file => {
                    next.saved = self.valid(&file);
                    next.file = file;
                    self.adopt(&state, &mut next);
                }
                Ok(_) => {}
                Err(problem) => unusable = Some(format!("{problem} Nothing was changed.")),
            }
        }
        let patch = make(&Latest { state: &next, specs: &self.specs }).map_err(Refused::plain)?;
        if let Some(problem) = unusable {
            return Err(Refused::plain((String::new(), problem)));
        }
        let moved = |key: &String| {
            next.saved.get(key) != state.saved.get(key) || state.changed.get(key).is_some_and(|at| Some(*at) > since)
        };
        if let Some(key) = patch.keys().find(|key| since.is_some() && moved(key)).cloned() {
            // What the file says now is what there is, and whoever asked gets it to go on from.
            if next.file != state.file {
                let live = next.running != state.running;
                *state = next;
                if live {
                    self.changes.send_replace(Arc::new(state.running.clone()));
                }
                self.hub.tell(self.message_of(&state));
            }
            return Err(Refused { key, text: STALE.into(), now: Some(self.message_of(&state)) });
        }
        let before = next.file.clone();
        for (key, value) in &patch {
            let refuse = |problem: String| Refused::plain((key.clone(), problem));
            let spec = self.spec(key).ok_or_else(|| refuse(format!("There is no setting called `{key}`.")))?;
            let applies = state.applies(spec);
            match applies {
                Applies::Fixed => return Err(refuse(format!("Only the command line sets this: {}", spec.flag))),
                Applies::NextStart if self.path.is_none() => return Err(refuse(NOT_KEPT.into())),
                _ => {}
            }
            let value = if value.is_null() { None } else { Some((spec.check)(value).map_err(refuse)?) };
            // Without a file a change lasts for this run, and the next start knows nothing of it.
            match &value {
                Some(value) if self.path.is_some() => {
                    next.saved.insert(key.clone(), value.clone());
                    next.file.insert(key.clone(), value.clone());
                }
                Some(_) => {}
                None => {
                    next.saved.remove(key);
                    next.file.remove(key);
                }
            }
            if applies == Applies::Live {
                let from = match (&value, self.path.is_some()) {
                    (Some(_), true) => "saved",
                    (Some(_), false) => "this-run",
                    (None, _) => "default",
                };
                next.from.insert(spec.key, from);
                next.running.insert(key.clone(), value.unwrap_or_else(spec.default));
            }
            if next.saved.get(key) != state.saved.get(key) || next.running.get(key) != state.running.get(key) {
                next.changed.insert(key.clone(), next.revision);
            }
        }
        if let Some(path) = self.path.as_deref().filter(|_| next.file != before) {
            write(path, &next.file).map_err(|problem| {
                Refused::plain((String::new(), format!("The settings could not be saved: {problem:#}")))
            })?;
        }
        let live = next.running != state.running;
        *state = next;
        let message = self.message_of(&state);
        if live {
            self.changes.send_replace(Arc::new(state.running.clone()));
        }
        drop(state);
        self.hub.tell(message.clone());
        Ok(message)
    }

    /// Another canvas has saved since the file was read. What it saved of a setting that applies at once runs here
    /// from now on, unless the command line of this run set it, and every setting it changed counts as changed now.
    fn adopt(&self, state: &State, next: &mut State) {
        for spec in &self.specs {
            if next.saved.get(spec.key) == state.saved.get(spec.key) {
                continue;
            }
            next.changed.insert(spec.key.to_owned(), next.revision);
            if state.applies(spec) != Applies::Live || state.from.get(spec.key) == Some(&"command-line") {
                continue;
            }
            let saved = next.saved.get(spec.key).cloned();
            next.from.insert(spec.key, if saved.is_some() { "saved" } else { "default" });
            next.running.insert(spec.key.to_owned(), saved.unwrap_or_else(spec.default));
        }
    }

    /// What of a file's content is a setting that can be saved, and valid.
    fn valid(&self, file: &Values) -> Values {
        let known = self.specs.iter().filter(|spec| spec.applies != Applies::Fixed);
        known.filter_map(|spec| Some((spec.key.to_owned(), (spec.check)(file.get(spec.key)?).ok()?))).collect()
    }

    /// What a page gets when it connects and after every change.
    pub fn message(&self) -> Value {
        self.message_of(&self.state())
    }

    fn message_of(&self, state: &State) -> Value {
        let mut options = Values::new();
        for spec in &self.specs {
            let running = state.running.get(spec.key).cloned().unwrap_or_default();
            let mut option = json!({
                "applies": state.applies(spec).name(),
                "from": state.from.get(spec.key).copied().unwrap_or("default"),
                "flag": spec.flag,
                "command": command(spec, &running),
            });
            // What the next start uses if its command line does not say otherwise. A setting that changes at once has
            // only what runs.
            let next = state.saved.get(spec.key).cloned().unwrap_or_else(spec.default);
            if next != running && state.applies(spec) == Applies::NextStart {
                option["next"] = next;
            }
            let promoted = state.promoted.get(spec.key).and_then(|(_, choices)| choices.clone());
            let choices = promoted.unwrap_or_else(|| spec.choices.iter().map(|&choice| choice.to_owned()).collect());
            if !choices.is_empty() {
                option["choices"] = json!(choices);
            }
            options.insert(spec.key.into(), option);
        }
        let saves = self.path.is_some() && state.broken.is_none();
        let file = self.path.as_ref().map(|path| path.display().to_string());
        json!({
            "type": "settings",
            "run": self.run,
            "revision": state.revision,
            "values": state.running,
            "capabilities": {"saves": saves, "file": file, "options": options},
        })
    }
}

const NOT_KEPT: &str = "Nothing is saved in this run, so this cannot be kept for the next start.";

/// The command line that sets `value`, to copy into a terminal.
fn command(spec: &Spec, value: &Value) -> String {
    let name = spec.flag.split(' ').next().unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || "._:/@=+-".contains(c);
    match value {
        Value::Null if spec.none.is_empty() => spec.flag.into(),
        Value::Null => spec.none.into(),
        Value::String(text) if !text.is_empty() && text.chars().all(plain) => format!("{name} {text}"),
        Value::String(text) => format!("{name} '{}'", text.replace('\'', "'\\''")),
        other => format!("{name} {other}"),
    }
}

/// Where the settings are kept for this person.
pub fn default_path() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let folder = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(folder.join("gruve/canvas-settings.json"))
}

/// A file that is not there yet holds nothing.
fn read(path: &Path) -> Result<Values, String> {
    let unreadable =
        |problem: String| format!("{} is not a settings file that can be read: {problem}.", path.display());
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Ok(Values::new()),
        Err(problem) => return Err(unreadable(problem.to_string())),
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(file)) => Ok(file),
        Ok(_) => Err(unreadable("it is not a list of settings".into())),
        Err(problem) => Err(unreadable(problem.to_string())),
    }
}

/// Writes beside the file and renames, so that a crash leaves the old or the new settings and never half of them.
fn write(path: &Path, file: &Values) -> anyhow::Result<()> {
    let write = || {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut name = path.as_os_str().to_owned();
        // Two canvases that save at the same moment do not write into each other's file.
        name.push(format!(".{}.partial", std::process::id()));
        let partial = PathBuf::from(name);
        let mode = std::fs::metadata(path).map_or(0o600, |file| file.permissions().mode() & 0o777);
        let mut new = File::options().create(true).truncate(true).write(true).mode(0o600).open(&partial)?;
        new.set_permissions(Permissions::from_mode(mode))?;
        new.write_all(format!("{}\n", serde_json::to_string_pretty(file)?).as_bytes())?;
        new.sync_all()?;
        std::fs::rename(&partial, path)
    };
    write().with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of each kind, and nothing that looks at this machine.
    const SPECS: &[Spec] = &[
        Spec {
            key: "port",
            applies: Applies::NextStart,
            flag: "--port N",
            none: "",
            default: || json!(8790),
            check: port,
            choices: &[],
        },
        Spec {
            key: "model",
            applies: Applies::NextStart,
            flag: "--model NAME",
            none: "",
            default: || Value::Null,
            check: model,
            choices: &[],
        },
        Spec {
            key: "pace",
            applies: Applies::Live,
            flag: "--pace WORD",
            none: "",
            default: || json!("calm"),
            check: |value| one_of(value, &["calm", "brisk"]),
            choices: &["calm", "brisk"],
        },
        Spec {
            key: "file",
            applies: Applies::Fixed,
            flag: "--file PATH",
            none: "--no-file",
            default: || json!("canvas.json"),
            check: never,
            choices: &[],
        },
    ];

    /// A folder of its own for one test, and the file in it.
    fn place(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("gruve-canvas-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("gruve/canvas-settings.json")
    }

    fn tidy(path: &Path) {
        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    fn keep(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn open(path: Option<&Path>, given: Value) -> Settings {
        let hub = Arc::new(Hub::open(None).unwrap());
        Settings::with(SPECS.iter().collect(), hub, path.map(Path::to_owned), given.as_object().unwrap())
    }

    /// With the settings that the canvas has, the person's standing instructions among them.
    fn real(path: Option<&Path>) -> Settings {
        Settings::open(Arc::new(Hub::open(None).unwrap()), path.map(Path::to_owned), &Values::new())
    }

    fn patch(settings: &Settings, patch: Value) -> Result<Value, (String, String)> {
        settings.configure(patch.as_object().unwrap())
    }

    fn option(settings: &Settings, key: &str) -> Value {
        settings.message()["capabilities"]["options"][key].clone()
    }

    #[test]
    fn the_command_line_comes_before_what_is_saved_and_that_before_the_default() {
        let path = place("layers");
        keep(&path, r#"{"port": 9000, "model": "saved/model"}"#);
        let settings = open(Some(&path), json!({"port": 9100}));
        assert_eq!(
            (settings.get("port"), settings.get("model"), settings.get("pace")),
            (json!(9100), json!("saved/model"), json!("calm"))
        );
        let from = |key| option(&settings, key)["from"].clone();
        assert_eq!(
            (from("port"), from("model"), from("pace")),
            (json!("command-line"), json!("saved"), json!("default"))
        );
        // The next start without that option uses what is saved, and the page can say so.
        assert_eq!(option(&settings, "port")["next"], json!(9000));
        assert_eq!(option(&settings, "port")["command"], json!("--port 9100"));
        assert_eq!(option(&settings, "model").get("next"), None);
        tidy(&path);
    }

    #[test]
    fn a_setting_for_the_next_start_is_saved_and_leaves_what_runs() {
        let path = place("next");
        let settings = open(Some(&path), json!({}));
        let answer = patch(&settings, json!({"port": "9001"})).unwrap();
        assert_eq!(answer["values"]["port"], json!(8790));
        assert_eq!(answer["capabilities"]["options"]["port"]["next"], json!(9001));
        assert_eq!(answer["capabilities"]["options"]["port"]["from"], json!("default"));
        assert_eq!(open(Some(&path), json!({})).get("port"), json!(9001));
        // Back to the default, which leaves nothing in the file.
        patch(&settings, json!({"port": null})).unwrap();
        assert_eq!(option(&settings, "port").get("next"), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "{}");
        tidy(&path);
    }

    #[test]
    fn a_live_setting_applies_at_once_and_wakes_whoever_follows_it() {
        let path = place("live");
        let settings = open(Some(&path), json!({"pace": "calm"}));
        let hub = settings.hub.clone();
        let (mut follows, mut pages) = (settings.watch(), hub.watch().1);
        assert!(!follows.has_changed().unwrap());
        patch(&settings, json!({"pace": "brisk"})).unwrap();
        assert!(follows.has_changed().unwrap());
        assert_eq!(follows.borrow_and_update()["pace"], json!("brisk"));
        assert_eq!((settings.get("pace"), option(&settings, "pace")["from"].clone()), (json!("brisk"), json!("saved")));
        let told: Value = serde_json::from_str(&pages.try_recv().unwrap()).unwrap();
        assert_eq!((&told["type"], &told["values"]["pace"]), (&json!("settings"), &json!("brisk")));
        // A setting for the next start does not wake them.
        patch(&settings, json!({"port": 9001})).unwrap();
        assert!(!follows.has_changed().unwrap());
        tidy(&path);
    }

    #[test]
    fn what_runs_instead_of_what_was_saved_is_told_as_such() {
        let path = place("instead");
        keep(&path, r#"{"port": 9000, "pace": "brisk"}"#);
        let settings = open(Some(&path), json!({}));
        let follows = settings.watch();
        settings.runs("port", json!(8790));
        settings.runs("pace", json!("slow"));
        // Whoever follows the running values, also from later on, has what runs.
        assert_eq!(
            (follows.borrow()["port"].clone(), settings.watch().borrow()["pace"].clone()),
            (json!(8790), json!("slow"))
        );
        let (port, pace) = (option(&settings, "port"), option(&settings, "pace"));
        assert_eq!((&port["from"], &pace["from"]), (&json!("default"), &json!("fallback")));
        // What was saved is still what the next start tries, so the sheet can show it and change it.
        assert_eq!(port["next"], json!(9000));
        tidy(&path);
    }

    #[test]
    fn a_patch_with_one_thing_wrong_changes_nothing() {
        let path = place("whole");
        let settings = open(Some(&path), json!({}));
        let before = settings.message();
        for (wrong, key) in [
            (json!({"pace": "brisk", "port": 0}), "port"),
            (json!({"pace": "brisk", "port": 70000}), "port"),
            (json!({"pace": "brisk", "tempo": 3}), "tempo"),
            (json!({"pace": "brisk", "file": "other.json"}), "file"),
            (json!({"pace": "hasty"}), "pace"),
            (json!({"pace": "brisk", "model": "--tools all"}), "model"),
            (json!({"pace": "brisk", "model": "a model"}), "model"),
        ] {
            assert_eq!(patch(&settings, wrong.clone()).unwrap_err().0, key, "{wrong}");
            assert_eq!(settings.message(), before, "{wrong}");
        }
        assert!(!path.exists());
        tidy_if_there(&path);
    }

    fn tidy_if_there(path: &Path) {
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_file_keeps_what_this_version_does_not_know() {
        let path = place("unknown");
        keep(&path, r#"{"later": {"a": 1}, "port": "many", "file": "other.json", "pace": "brisk"}"#);
        let settings = open(Some(&path), json!({}));
        // A saved value that is wrong is not used, and a saved file never names another place to save the canvas.
        assert_eq!(
            (settings.get("port"), settings.get("file"), settings.get("pace")),
            (json!(8790), json!("canvas.json"), json!("brisk"))
        );
        patch(&settings, json!({"model": "some/model"})).unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            file,
            json!({"later": {"a": 1}, "port": "many", "file": "other.json", "pace": "brisk", "model": "some/model"})
        );
        tidy(&path);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is() {
        let path = place("broken");
        keep(&path, "port = 9000");
        let settings = open(Some(&path), json!({}));
        assert_eq!(settings.get("port"), json!(8790));
        assert_eq!(settings.message()["capabilities"]["saves"], json!(false));
        let (key, problem) = patch(&settings, json!({"pace": "brisk"})).unwrap_err();
        assert!(key.is_empty() && problem.contains("canvas-settings.json"), "{problem}");
        assert_eq!(settings.get("pace"), json!("calm"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "port = 9000");
        tidy(&path);
    }

    #[test]
    fn without_a_file_nothing_is_kept_and_live_settings_still_change() {
        let settings = open(None, json!({}));
        assert_eq!(settings.message()["capabilities"]["saves"], json!(false));
        assert_eq!(patch(&settings, json!({"port": 9001})).unwrap_err(), ("port".into(), NOT_KEPT.into()));
        patch(&settings, json!({"pace": "brisk"})).unwrap();
        assert_eq!(settings.get("pace"), json!("brisk"));
    }

    #[test]
    fn a_setting_can_come_to_apply_live_with_choices_of_its_own() {
        let settings = open(None, json!({}));
        let mut pages = settings.hub.watch().1;
        settings.promote("model", Applies::Live, Some(vec!["one/a".into(), "two/b".into()]));
        let told: Value = serde_json::from_str(&pages.try_recv().unwrap()).unwrap();
        let option = &told["capabilities"]["options"]["model"];
        assert_eq!((&option["applies"], &option["choices"]), (&json!("live"), &json!(["one/a", "two/b"])));
        patch(&settings, json!({"model": "two/b"})).unwrap();
        assert_eq!(settings.get("model"), json!("two/b"));
    }

    #[test]
    fn a_live_setting_of_the_command_line_shows_only_what_runs() {
        let settings = open(None, json!({"pace": "brisk"}));
        let pace = option(&settings, "pace");
        assert_eq!(
            (settings.get("pace"), &pace["from"], pace.get("next")),
            (json!("brisk"), &json!("command-line"), None)
        );
        // A change without a file lasts for this run, and is neither saved nor the default.
        let before = settings.message()["revision"].as_u64().unwrap();
        patch(&settings, json!({"pace": "calm"})).unwrap();
        patch(&settings, json!({"pace": "brisk"})).unwrap();
        let pace = option(&settings, "pace");
        assert_eq!((&pace["from"], pace.get("next")), (&json!("this-run"), None));
        assert_eq!(settings.message()["revision"], json!(before + 2));
    }

    #[test]
    fn what_another_canvas_saved_in_the_meantime_is_kept() {
        let path = place("shared");
        let (one, other) = (open(Some(&path), json!({})), open(Some(&path), json!({})));
        patch(&other, json!({"model": "provider/model"})).unwrap();
        patch(&one, json!({"port": 9001})).unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file, json!({"model": "provider/model", "port": 9001}));
        assert_eq!(option(&one, "model")["next"], json!("provider/model"));
        // A file that has been broken since is not written over.
        keep(&path, "{ not settings");
        let (key, problem) = patch(&one, json!({"port": 9002})).unwrap_err();
        assert!(key.is_empty() && problem.contains("Nothing was changed"), "{problem}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not settings");
        tidy(&path);
    }

    #[test]
    fn a_value_is_changed_from_what_it_is_at_that_moment_also_after_another_canvas_saved() {
        let path = place("latest");
        let open = || real(Some(&path));
        let (one, other) = (open(), open());
        let add = |settings: &Settings, line: &str| {
            settings.change(|latest| {
                let was = latest.get("instructions").as_str().unwrap_or_default().to_owned();
                let all = if was.is_empty() { line.to_owned() } else { format!("{was}\n{line}") };
                Ok(Values::from_iter([("instructions".to_owned(), json!(all))]))
            })
        };
        add(&one, "first").unwrap();
        // The other canvas read the file before that line was there, and adds to what the file holds now.
        add(&other, "second").unwrap();
        add(&one, "third").unwrap();
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file, json!({"instructions": "first\nsecond\nthird"}));
        assert_eq!(one.get("instructions"), json!("first\nsecond\nthird"));
        // A patch that cannot be made changes nothing, and says why.
        let refused = one.change(|_| Err(("instructions".into(), "No.".into()))).unwrap_err();
        assert_eq!(refused, ("instructions".to_owned(), "No.".to_owned()));
        tidy(&path);
    }

    #[test]
    fn a_save_from_an_older_picture_of_a_setting_is_refused_with_how_it_is_now() {
        let settings = real(None);
        let set = |patch: Value, revision| settings.configure_since(patch.as_object().unwrap(), revision);
        let seen = settings.message()["revision"].as_u64().unwrap();
        // A line is added meanwhile, as by "remember that".
        patch(&settings, json!({"instructions": "Align to a grid."})).unwrap();
        let refused = set(json!({"instructions": "Use blue."}), Some(seen)).unwrap_err();
        assert_eq!((refused.key.as_str(), refused.text.as_str()), ("instructions", STALE));
        let now = refused.now.unwrap();
        assert_eq!(now["values"]["instructions"], "Align to a grid.");
        assert_eq!(settings.get("instructions"), json!("Align to a grid."));
        // From the picture that the refusal brought, the save counts.
        let merged = json!({"instructions": "Align to a grid.\nUse blue."});
        let saved = set(merged, now["revision"].as_u64()).unwrap();
        assert_eq!(saved["values"]["instructions"], "Align to a grid.\nUse blue.");
        // Another setting that changed since does not stand in the way, and neither does a save that names no picture.
        let seen = saved["revision"].as_u64();
        patch(&settings, json!({"tell_context": false})).unwrap();
        set(json!({"instructions": "Use blue."}), seen).unwrap();
        patch(&settings, json!({"instructions": ""})).unwrap();
        set(json!({"instructions": "Use red."}), None).unwrap();
    }

    #[test]
    fn a_save_is_stale_also_when_another_canvas_changed_the_setting() {
        let path = place("stale");
        let (one, other) = (real(Some(&path)), real(Some(&path)));
        let seen = one.message()["revision"].as_u64();
        patch(&other, json!({"instructions": "Align to a grid."})).unwrap();
        let mine = json!({"instructions": "Use blue."});
        let refused = one.configure_since(mine.as_object().unwrap(), seen).unwrap_err();
        // What the other canvas saved is what this one has now, and tells.
        let now = refused.now.unwrap();
        assert_eq!(now["values"]["instructions"], "Align to a grid.");
        assert_eq!(one.get("instructions"), json!("Align to a grid."));
        let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file, json!({"instructions": "Align to a grid."}));
        tidy(&path);
    }

    #[test]
    fn a_command_line_can_be_copied_into_a_terminal() {
        let line = |key: &str, value: Value| command(RUNTIME.iter().find(|spec| spec.key == key).unwrap(), &value);
        assert_eq!(line("port", json!(8790)), "--port 8790");
        assert_eq!(line("file", Value::Null), "--no-file");
        assert_eq!(line("model", Value::Null), "--model NAME");
        assert_eq!(line("voice", json!("speak --fast it's")), r"--voice 'speak --fast it'\''s'");
    }

    #[test]
    fn every_setting_of_the_command_line_is_in_its_help() {
        for spec in RUNTIME {
            assert!(crate::USAGE.contains(spec.flag), "{}", spec.flag);
            assert!(spec.none.is_empty() || crate::USAGE.contains(spec.none), "{}", spec.none);
        }
    }
}
