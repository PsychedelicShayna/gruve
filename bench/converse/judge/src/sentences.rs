//! Reads the files of sentences with their labels. The README explains the format.

use anyhow::{Context, bail, ensure};
use gruve_events::{Began, Phrase, Report, UttId, Window};
use gruve_judge::{Earlier, Heard};
use serde_json::json;

/// The three questions as they should be answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Labels {
    pub complete: bool,
    pub for_us: bool,
    pub needs_speech: bool,
}

/// What the sentences below a heading have in common.
#[derive(Clone)]
struct Situation {
    group: String,
    began: Option<Began>,
    waits_for: Option<Report>,
    /// Orders and reports, oldest first.
    earlier: Vec<(bool, String)>,
}

pub struct Sentence {
    pub text: String,
    pub labels: Labels,
    situation: Situation,
}

fn read_report(text: &str) -> anyhow::Result<Report> {
    let (state, note) = text
        .split_once(": ")
        .context("a report is written as `state: note`")?;
    let state = serde_json::from_value(json!(state)).with_context(|| format!("state {state:?}"))?;
    Ok(Report {
        state,
        note: note.to_owned(),
    })
}

fn read_beginning(name: &str) -> anyhow::Result<Began> {
    Ok(match name {
        "wake" => Began::Wake(Phrase::Computer),
        "window" => Began::Window(Window::Long),
        "continuation" => Began::Continuation(UttId(1)),
        "key" => Began::Key,
        _ => bail!("an utterance does not begin by {name:?}"),
    })
}

fn read_labels(words: &str) -> anyhow::Result<Labels> {
    let answers: Vec<_> = words
        .split_whitespace()
        .map(|word| match word {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => bail!("a label is yes or no, not {word:?}"),
        })
        .collect::<Result<_, _>>()?;
    let [complete, for_us, needs_speech] = answers[..] else {
        bail!("every sentence has three labels");
    };
    Ok(Labels {
        complete,
        for_us,
        needs_speech,
    })
}

impl Situation {
    fn named(group: &str) -> Self {
        Self {
            group: group.to_owned(),
            began: None,
            waits_for: None,
            earlier: Vec::new(),
        }
    }

    fn add(&mut self, line: &str) -> anyhow::Result<()> {
        let (name, value) = line.split_once(": ").context("this is no `name: value`")?;
        match name {
            "started by" => self.began = Some(read_beginning(value)?),
            "waits for" => self.waits_for = Some(read_report(value)?),
            "order" => self.earlier.push((true, value.to_owned())),
            "report" => {
                read_report(value)?;
                self.earlier.push((false, value.to_owned()));
            }
            _ => bail!("{name:?} is not known"),
        }
        Ok(())
    }
}

impl Sentence {
    pub fn group(&self) -> &str {
        &self.situation.group
    }

    fn began(&self) -> Began {
        self.situation.began.expect("checked while reading")
    }

    pub fn is_after_wake(&self) -> bool {
        matches!(self.began(), Began::Wake(_))
    }

    /// Whether it was said while anybody's words count, without a wake phrase or a key.
    pub fn is_in_window(&self) -> bool {
        matches!(self.began(), Began::Window(_) | Began::Continuation(_))
    }

    pub fn make_heard(&self) -> Heard {
        let earlier = self.situation.earlier.iter().map(|(is_order, text)| {
            if *is_order {
                Earlier::Order(text.clone())
            } else {
                Earlier::Report(read_report(text).expect("checked while reading"))
            }
        });
        Heard {
            assistant_waits_for: self.situation.waits_for.clone(),
            earlier: earlier.collect(),
            started_by: self.began(),
            utterance: self.text.clone(),
            silence_ms: 1_200,
            pc_is_playing_sound: false,
        }
    }
}

fn read_line(
    line: &str,
    situation: &mut Situation,
    sentences: &mut Vec<Sentence>,
) -> anyhow::Result<()> {
    if line.is_empty() || line.starts_with('#') {
        return Ok(());
    }

    if let Some(group) = line.strip_prefix('[') {
        let group = group.strip_suffix(']').context("the heading has no end")?;
        *situation = Situation::named(group);
        return Ok(());
    }

    let Some((labels, text)) = line.split_once('|') else {
        return situation.add(line);
    };
    ensure!(situation.began.is_some(), "`started by` is missing above");
    sentences.push(Sentence {
        text: text.trim().to_owned(),
        labels: read_labels(labels)?,
        situation: situation.clone(),
    });
    Ok(())
}

pub fn read_sentences(file: &str) -> anyhow::Result<Vec<Sentence>> {
    let mut situation = Situation::named("");
    let mut sentences = Vec::new();

    for (index, line) in file.lines().enumerate() {
        read_line(line.trim(), &mut situation, &mut sentences)
            .with_context(|| format!("line {}", index + 1))?;
    }
    Ok(sentences)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRACTICE: &str = include_str!("../sentences/practice.txt");
    const FINAL: &str = include_str!("../sentences/final.txt");

    fn count(sentences: &[Sentence], group: &str) -> usize {
        sentences
            .iter()
            .filter(|sentence| sentence.group() == group)
            .count()
    }

    #[test]
    fn both_files_have_the_same_groups_in_the_same_sizes() {
        let practice = read_sentences(PRACTICE).unwrap();
        let last = read_sentences(FINAL).unwrap();
        assert!(
            count(&practice, "yes-or-no follow-up") + count(&last, "yes-or-no follow-up") >= 30
        );
        assert!(practice.len() + last.len() >= 200);
        assert!(count(&practice, "thinking pause") + count(&last, "thinking pause") >= 30);
        for sentence in practice.iter().chain(&last) {
            let group = sentence.group();
            assert_eq!(count(&practice, group), count(&last, group), "{group}");
        }
    }

    #[test]
    fn no_sentence_is_in_both_files() {
        let practice = read_sentences(PRACTICE).unwrap();
        for sentence in read_sentences(FINAL).unwrap() {
            assert!(practice.iter().all(|other| other.text != sentence.text));
        }
    }

    #[test]
    fn a_mistake_is_reported_with_its_line() {
        let file = "[a group]\nstarted by: wake\n\nyes yes | Open the door.";
        let problem = read_sentences(file).err().unwrap();
        assert_eq!(
            format!("{problem:#}"),
            "line 4: every sentence has three labels"
        );
    }
}
