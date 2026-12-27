//! What the person has set for conversations, in GRUVE's configuration.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

use anyhow::{Context, bail};
use gruve_events::Phrase;
use gruve_gate::Target;
use gruve_machine::Limits;
use serde::Deserialize;

/// The table `[converse]`. A name that is not known here is an error, because a misspelt
/// setting would otherwise be ignored without a word.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    enabled: bool,
    model: Option<String>,
    thinking: Option<String>,
    repair_model: Option<String>,
    scout_model: Option<String>,
    scout_model_at: Option<String>,
    voice_model: Option<PathBuf>,
    pause_media: Option<bool>,
    wake_enabled: bool,
    wake_word: Option<Phrase>,
    wake_model: Option<PathBuf>,
    end_phrase_ms: Option<u64>,
    no_words_ms: Option<u64>,
}

/// The rest of the file belongs to other parts of GRUVE.
#[derive(Default, Deserialize)]
struct Configuration {
    #[serde(default)]
    converse: Settings,
}

/// The model that directs, chosen by the person. There is no default for either.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    pub thinking: String,
}

/// What a conversation begins with.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub model: Model,
    /// The model at OpenRouter that repairs what the recogniser got wrong. Without it, the words
    /// go to nobody but the assistant.
    pub repair_model: Option<String>,
    /// The model that looks things up on the Internet. Without it, the one that directs does that
    /// too.
    pub scout_model: Option<String>,
    /// Where that model is, if it runs on this PC or at home.
    pub scout_model_at: Option<Target>,
    /// The folder with the model of GRUVE's own voice. Without it, words are only shown.
    pub voice_model: Option<PathBuf>,
    /// Whether music and videos pause while somebody speaks. They do unless the person says no.
    pub pause_media: bool,
    pub wake: Option<(Phrase, PathBuf)>,
    pub end_phrase: Duration,
    pub no_words: Duration,
}

/// People write a path as in a shell.
fn expand_home(path: PathBuf) -> PathBuf {
    let below_home = path.strip_prefix("~").ok();
    let expanded = below_home.and_then(|it| Some(env::home_dir()?.join(it)));
    expanded.unwrap_or(path)
}

/// Reads an address like `127.0.0.1:8080` or `[::1]:8080`.
fn read_address(address: &str) -> anyhow::Result<Target> {
    let is_host = |it: &&str| !it.is_empty() && !it.contains(['/', ' ', '[', ']']);
    let read = || {
        let (host, port) = address.trim().rsplit_once(':')?;
        let bare = host.strip_prefix('[').and_then(|it| it.strip_suffix(']'));
        let host = bare.or(Some(host).filter(|it| !it.contains(':')));
        Some(Target {
            host: host.filter(is_host)?.to_owned(),
            port: port.parse().ok()?,
        })
    };
    read().with_context(|| {
        format!("scout_model_at is \"{address}\", but it has to be like \"127.0.0.1:8080\"")
    })
}

fn read(path: &Path) -> anyhow::Result<Settings> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
        Err(why) => return Err(why).with_context(|| format!("reading {}", path.display())),
    };
    let configuration: Configuration =
        toml::from_str(&content).with_context(|| format!("reading {}", path.display()))?;
    Ok(configuration.converse)
}

/// The settings with which a conversation can begin, or everything that is still missing.
pub fn load(path: &Path) -> anyhow::Result<Choices> {
    let settings = read(path)?;
    let is_chosen = |choice: &String| !choice.trim().is_empty();
    let name = settings.model.filter(is_chosen);
    let thinking = settings.thinking.filter(is_chosen);
    let repair_model = settings.repair_model.filter(is_chosen);
    let scout_model = settings.scout_model.filter(is_chosen);
    let scout_model_at = settings.scout_model_at.filter(is_chosen);
    let scout_model_at = scout_model_at.as_deref().map(read_address).transpose()?;

    let voice_model = settings.voice_model;
    let voice_model = voice_model.filter(|it| !it.as_os_str().is_empty());

    let defaults = Limits::default();
    let end_phrase = settings
        .end_phrase_ms
        .map_or(defaults.end_phrase, Duration::from_millis);
    let no_words = settings
        .no_words_ms
        .map_or(defaults.no_words, Duration::from_millis);
    if end_phrase.is_zero()
        || no_words.is_zero()
        || end_phrase > Duration::from_secs(3600)
        || no_words > Duration::from_secs(3600)
    {
        bail!("end_phrase_ms and no_words_ms must be between 1 and 3600000");
    }

    let wake = if settings.wake_enabled {
        let folder = settings
            .wake_model
            .or_else(|| env::var_os("GRUVE_WAKE_MODEL").map(PathBuf::from))
            .context("wake_enabled needs wake_model or GRUVE_WAKE_MODEL")?;
        Some((
            settings.wake_word.unwrap_or(Phrase::NumberOne),
            expand_home(folder),
        ))
    } else {
        None
    };

    let mut missing = Vec::new();
    if !settings.enabled {
        missing.push("enabled = true");
    }
    if name.is_none() {
        missing.push("model = \"…\"       # which model directs, as NeoPi names it");
    }
    if thinking.is_none() {
        missing.push("thinking = \"…\"    # how much it thinks, such as \"low\" or \"high\"");
    }

    match (name, thinking) {
        (Some(name), Some(thinking)) if missing.is_empty() => Ok(Choices {
            model: Model { name, thinking },
            repair_model,
            scout_model,
            scout_model_at,
            voice_model: voice_model.map(expand_home),
            pause_media: settings.pause_media.unwrap_or(true),
            wake,
            end_phrase,
            no_words,
        }),
        _ => bail!(
            "Conversations are not set up yet. In {}, under [converse], this is missing:\n\n    {}\n",
            path.display(),
            missing.join("\n    ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_text(content: &str) -> anyhow::Result<Choices> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        fs::write(&path, content).unwrap();
        load(&path)
    }

    fn complaint(content: &str) -> String {
        format!("{:#}", load_text(content).unwrap_err())
    }

    #[test]
    fn listening_settings_are_independent() {
        let table = "[converse]\nenabled=true\nmodel='some/model'\nthinking='low'\nwake_word='computer'\nwake_model='models'\nend_phrase_ms=1600\nno_words_ms=2900\n";
        let off = load_text(table).unwrap();
        assert_eq!(off.wake, None);
        assert_eq!(off.end_phrase, Duration::from_millis(1600));
        assert_eq!(off.no_words, Duration::from_millis(2900));
        let on = load_text(&format!("{table}wake_enabled=true")).unwrap();
        assert_eq!(on.wake, Some((Phrase::Computer, PathBuf::from("models"))));
        assert!(load_text(&table.replace("1600", "0")).is_err());
        assert!(load_text(&table.replace("computer", "other")).is_err());
    }

    #[test]
    fn without_a_file_everything_is_missing() {
        let why = load(Path::new("/nowhere/config.toml")).unwrap_err();
        let why = why.to_string();
        for name in ["enabled = true", "model = ", "thinking = "] {
            assert!(why.contains(name), "{why}");
        }
    }

    #[test]
    fn only_what_is_missing_is_named() {
        let why = complaint("[converse]\nenabled = true\nmodel = \"some/model\"\n");
        assert!(why.contains("thinking = "), "{why}");
        assert!(!why.contains("model = "), "{why}");
        assert!(!why.contains("enabled"), "{why}");
    }

    #[test]
    fn an_empty_choice_is_none() {
        let why = complaint("[converse]\nenabled = true\nmodel = \"\"\nthinking = \" \"\n");
        assert!(why.contains("model = "), "{why}");
        assert!(why.contains("thinking = "), "{why}");
    }

    #[test]
    fn a_complete_table_beside_other_settings_is_enough() {
        let content = "[sounds]\nstart = [\"true\"]\n\n[converse]\nenabled = true\nmodel = \"some/model\"\nthinking = \"low\"\n";
        let mut expected = Choices {
            model: Model {
                name: "some/model".to_owned(),
                thinking: "low".to_owned(),
            },
            repair_model: None,
            scout_model: None,
            scout_model_at: None,
            voice_model: None,
            pause_media: true,
            wake: None,
            end_phrase: Limits::default().end_phrase,
            no_words: Limits::default().no_words,
        };
        assert_eq!(load_text(content).unwrap(), expected);
        let empty = format!("{content}repair_model = \"\"\n");
        assert_eq!(load_text(&empty).unwrap(), expected);

        let with_repairs = format!("{content}repair_model = \"other/model\"\n");
        expected.repair_model = Some("other/model".to_owned());
        assert_eq!(load_text(&with_repairs).unwrap(), expected);

        let with_scout = format!(
            "{with_repairs}scout_model = \"third/model\"\nscout_model_at = \"[::1]:8080\"\n"
        );
        expected.scout_model = Some("third/model".to_owned());
        expected.scout_model_at = Some(Target {
            host: "::1".to_owned(),
            port: 8080,
        });
        assert_eq!(load_text(&with_scout).unwrap(), expected);

        let with_voice = format!("{with_scout}voice_model = \"/models/phonon\"\n");
        expected.voice_model = Some("/models/phonon".into());
        assert_eq!(load_text(&with_voice).unwrap(), expected);

        let undisturbed = format!("{with_voice}pause_media = false\n");
        expected.pause_media = false;
        assert_eq!(load_text(&undisturbed).unwrap(), expected);
    }

    #[test]
    fn an_address_that_makes_no_sense_is_an_error() {
        assert_eq!(read_address("localhost:1").unwrap().host, "localhost");
        for address in [
            "8080",
            ":8080",
            "::1",
            "127.0.0.1:web",
            "http://localhost:8080",
        ] {
            assert!(read_address(address).is_err(), "{address}");
        }
    }

    #[test]
    fn a_path_can_begin_at_home() {
        let home = env::home_dir().unwrap();
        assert_eq!(expand_home("~/models".into()), home.join("models"));
        assert_eq!(expand_home("/~/models".into()), Path::new("/~/models"));
    }

    #[test]
    fn a_misspelt_setting_is_an_error() {
        let why = complaint("[converse]\nenabled = true\nthinkin = \"low\"\n");
        assert!(why.contains("thinkin"), "{why}");
    }
}
