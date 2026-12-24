//! What the person has set for conversations, in GRUVE's configuration.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, bail};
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
        };
        assert_eq!(load_text(content).unwrap(), expected);
        let empty = format!("{content}repair_model = \"\"\n");
        assert_eq!(load_text(&empty).unwrap(), expected);

        let with_repairs = format!("{content}repair_model = \"other/model\"\n");
        expected.repair_model = Some("other/model".to_owned());
        assert_eq!(load_text(&with_repairs).unwrap(), expected);
    }

    #[test]
    fn a_misspelt_setting_is_an_error() {
        let why = complaint("[converse]\nenabled = true\nthinkin = \"low\"\n");
        assert!(why.contains("thinkin"), "{why}");
    }
}
