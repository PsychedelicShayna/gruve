//! Turns answers into tables: what each threshold would have done.

use std::fmt::Write;
use std::time::Duration;

use crate::sentences::{Labels, Sentence};

/// The rules that the table of groups and the list of mistakes apply.
const ENDS_AT: f32 = 0.99;
/// The ending that was planned at first. What it cuts short is listed.
const PLANNED_END_AT: f32 = 0.90;
const SENDS_AT: f32 = 0.50;
const SENDS_AFTER_WAKE_AT: f32 = 0.20;
const SPEAKS_AT: f32 = 0.70;
const STAYS_SILENT_AT: f32 = 0.30;

const COMPLETE_STEPS: [f32; 7] = [0.50, 0.70, 0.80, 0.90, 0.95, 0.97, 0.99];
const FOR_US_STEPS: [f32; 8] = [0.10, 0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80];
const SPEECH_STEPS: [f32; 6] = [0.10, 0.30, 0.50, 0.70, 0.80, 0.90];

#[derive(Clone, Copy)]
pub struct Answers {
    pub complete: f32,
    pub for_us: f32,
    pub needs_speech: f32,
}

/// One question to the judge. Without an answer it failed.
pub struct Asked<'a> {
    pub sentence: &'a Sentence,
    pub answers: Option<Answers>,
    pub took: Duration,
}

/// An answer and what it should have been.
struct Scored {
    probability: f32,
    label: bool,
}

struct Mistakes {
    complete: bool,
    for_us: bool,
    needs_speech: bool,
}

fn is_sent(sentence: &Sentence, for_us: f32) -> bool {
    if sentence.is_in_window() {
        for_us >= SENDS_AT
    } else if sentence.is_after_wake() {
        for_us >= SENDS_AFTER_WAKE_AT
    } else {
        // Whoever holds the key means the assistant.
        true
    }
}

/// Whether the assistant is left to choose between words and a sound.
fn is_undecided(needs_speech: f32) -> bool {
    needs_speech > STAYS_SILENT_AT && needs_speech < SPEAKS_AT
}

fn find_mistakes(sentence: &Sentence, answers: Answers) -> Mistakes {
    let labels = sentence.labels;
    let is_order = labels.complete && labels.for_us;
    Mistakes {
        // Whether other people have finished does not matter.
        complete: labels.for_us && (answers.complete >= ENDS_AT) != labels.complete,
        for_us: is_sent(sentence, answers.for_us) != labels.for_us,
        needs_speech: is_order
            && !is_undecided(answers.needs_speech)
            && (answers.needs_speech >= SPEAKS_AT) != labels.needs_speech,
    }
}

fn score(
    asked: &[Asked],
    counts: impl Fn(&Sentence) -> bool,
    pick: impl Fn(Answers, Labels) -> (f32, bool),
) -> Vec<Scored> {
    let counted = asked.iter().filter(|asked| counts(asked.sentence));
    counted
        .filter_map(|asked| {
            let (probability, label) = pick(asked.answers?, asked.sentence.labels);
            Some(Scored { probability, label })
        })
        .collect()
}

/// For each threshold: how many reach it although they should not, how many do and should, and
/// how many are on the right side of it.
fn write_steps(report: &mut String, heading: [&str; 2], scored: &[Scored], steps: &[f32]) {
    if scored.is_empty() {
        *report += "No answers.\n\n";
        return;
    }

    let should = scored.iter().filter(|scored| scored.label).count();
    let should_not = scored.len() - should;
    let [wrong, right] = heading;
    let _ = writeln!(report, "| From | {wrong} | {right} | Right |");
    let _ = writeln!(report, "|---|---|---|---|");

    for step in steps {
        let reach = |label: bool| {
            scored
                .iter()
                .filter(|scored| scored.label == label && scored.probability >= *step)
                .count()
        };
        let (wrongly, rightly) = (reach(false), reach(true));
        let accuracy = (rightly + should_not - wrongly) as f32 / scored.len() as f32 * 100.0;
        let _ = writeln!(
            report,
            "| {step:.2} | {wrongly} of {should_not} | {rightly} of {should} | {accuracy:.1}% |"
        );
    }
    report.push('\n');
}

fn write_groups(report: &mut String, asked: &[Asked]) {
    let mut groups: Vec<&str> = Vec::new();
    for question in asked {
        if !groups.contains(&question.sentence.group()) {
            groups.push(question.sentence.group());
        }
    }

    let _ = writeln!(
        report,
        "| Group | Answers | No answer | `complete` wrong | `for_us` wrong | `needs_speech` wrong |"
    );
    let _ = writeln!(report, "|---|---|---|---|---|---|");
    for group in groups {
        let of_group = || asked.iter().filter(|asked| asked.sentence.group() == group);
        let mistakes: Vec<_> = of_group()
            .filter_map(|asked| Some(find_mistakes(asked.sentence, asked.answers?)))
            .collect();
        let count =
            |pick: fn(&Mistakes) -> bool| mistakes.iter().filter(|mistakes| pick(mistakes)).count();
        let _ = writeln!(
            report,
            "| {group} | {} | {} | {} | {} | {} |",
            mistakes.len(),
            of_group().count() - mistakes.len(),
            count(|mistakes| mistakes.complete),
            count(|mistakes| mistakes.for_us),
            count(|mistakes| mistakes.needs_speech),
        );
    }
    report.push('\n');
}

fn write_mistakes(report: &mut String, asked: &[Asked]) {
    let mut lines: Vec<String> = Vec::new();
    for question in asked {
        let Some(answers) = question.answers else {
            continue;
        };
        let mistakes = find_mistakes(question.sentence, answers);
        let text = &question.sentence.text;
        let wrong = [
            (mistakes.complete, "complete", answers.complete),
            (mistakes.for_us, "for_us", answers.for_us),
            (mistakes.needs_speech, "needs_speech", answers.needs_speech),
        ];
        for (_, name, answer) in wrong.into_iter().filter(|(is_wrong, ..)| *is_wrong) {
            lines.push(format!("- `{name}` {answer:.2}: {text}\n"));
        }
    }
    lines.sort();
    report.extend(lines);
}

fn write_cut_short(report: &mut String, asked: &[Asked]) {
    let mut lines: Vec<String> = Vec::new();
    for question in asked {
        let labels = question.sentence.labels;
        let is_unfinished = labels.for_us && !labels.complete;
        if let Some(answers) = question.answers
            && is_unfinished
            && answers.complete >= PLANNED_END_AT
        {
            let text = &question.sentence.text;
            lines.push(format!("- {:.2}: {text}\n", answers.complete));
        }
    }
    lines.sort();
    let _ = writeln!(report, "Unfinished, but {PLANNED_END_AT:.2} or more:\n");
    report.extend(lines);
    report.push('\n');
}

fn write_times(report: &mut String, asked: &[Asked]) {
    let answered = asked.iter().filter(|asked| asked.answers.is_some());
    let mut times: Vec<_> = answered.map(|asked| asked.took.as_millis()).collect();
    times.sort_unstable();

    let _ = writeln!(
        report,
        "Without an answer in 1.5 s, or failed: {} of {}.",
        asked.len() - times.len(),
        asked.len(),
    );
    if let Some(longest) = times.last() {
        let _ = writeln!(
            report,
            "Time of an answer: median {} ms, 9 of 10 within {} ms, longest {longest} ms.",
            times[times.len() / 2],
            times[times.len() * 9 / 10],
        );
    }
    report.push('\n');
}

/// The whole report. There has to be at least one question.
pub fn write_report(asked: &[Asked]) -> String {
    let mut report = String::new();
    write_times(&mut report, asked);

    let is_ours = |sentence: &Sentence| sentence.labels.for_us;
    let is_order = |sentence: &Sentence| sentence.labels.for_us && sentence.labels.complete;

    report += "### `complete`, of what was meant for the assistant\n\n";
    let scored = score(asked, is_ours, |answers, labels| {
        (answers.complete, labels.complete)
    });
    let heading = ["Cut short", "Finished ones ended"];
    write_steps(&mut report, heading, &scored, &COMPLETE_STEPS);
    write_cut_short(&mut report, asked);

    let pick = |answers: Answers, labels: Labels| (answers.for_us, labels.for_us);
    let heading = ["Others' words sent", "Ours sent"];
    report += "### `for_us` in a window\n\n";
    let scored = score(asked, Sentence::is_in_window, pick);
    write_steps(&mut report, heading, &scored, &FOR_US_STEPS);
    report += "### `for_us` after a wake phrase\n\n";
    let scored = score(asked, Sentence::is_after_wake, pick);
    write_steps(&mut report, heading, &scored, &FOR_US_STEPS);

    report += "### `needs_speech`, of finished orders\n\n";
    let scored = score(asked, is_order, |answers, labels| {
        (answers.needs_speech, labels.needs_speech)
    });
    let heading = ["Needs none", "Needs words"];
    write_steps(&mut report, heading, &scored, &SPEECH_STEPS);
    let undecided = scored
        .iter()
        .filter(|scored| is_undecided(scored.probability))
        .count();
    let _ = writeln!(
        report,
        "Above {STAYS_SILENT_AT:.2} and below {SPEAKS_AT:.2}, where the assistant chooses: \
         {undecided} of {}.\n",
        scored.len()
    );

    let _ = writeln!(
        report,
        "### By group\n\nWith an ending from {ENDS_AT:.2}, sending from {SENDS_AT:.2} in a \
         window and from {SENDS_AFTER_WAKE_AT:.2} after a wake phrase, words required from \
         {SPEAKS_AT:.2} and not needed up to {STAYS_SILENT_AT:.2}. In between, the assistant \
         chooses, which is not counted as wrong. The tables count answers only; a question \
         without one counts nowhere else.\n"
    );
    write_groups(&mut report, asked);
    write_mistakes(&mut report, asked);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sentences::read_sentences;

    const FILE: &str = "[order]\nstarted by: wake\nyes yes yes | What time is it?\n\
                        [pause]\nstarted by: window\nno yes no | Take the.\n\
                        [phone]\nstarted by: window\nyes no no | See you later.\n";

    /// A report about the three sentences above, with these answers in the same order.
    fn write_about(answers: [Option<[f32; 3]>; 3]) -> String {
        let sentences = read_sentences(FILE).unwrap();
        let asked: Vec<_> = sentences
            .iter()
            .zip(answers)
            .map(|(sentence, answers)| Asked {
                sentence,
                answers: answers.map(|[complete, for_us, needs_speech]| Answers {
                    complete,
                    for_us,
                    needs_speech,
                }),
                took: Duration::from_millis(200),
            })
            .collect();
        write_report(&asked)
    }

    #[test]
    fn a_threshold_counts_from_exactly_its_value() {
        let report = write_about([
            Some([0.99, 0.20, 0.70]),
            Some([0.90, 0.50, 0.0]),
            Some([0.0, 0.50, 0.0]),
        ]);
        assert!(report.contains("| 0.90 | 1 of 1 | 1 of 1 | 50.0% |"));
        assert!(report.contains("| 0.95 | 0 of 1 | 1 of 1 | 100.0% |"));
        assert!(report.contains("| 0.50 | 1 of 1 | 1 of 1 | 50.0% |"));
        assert!(report.contains("- 0.90: Take the.\n"));
        assert!(report.contains("| order | 1 | 0 | 0 | 0 | 0 |"));
        assert!(report.contains("| pause | 1 | 0 | 0 | 0 | 0 |"));
        assert!(report.contains("| phone | 1 | 0 | 0 | 1 | 0 |"));
    }

    #[test]
    fn just_below_a_threshold_is_the_other_side() {
        let report = write_about([
            Some([0.98, 0.19, 0.30]),
            Some([0.99, 0.49, 0.0]),
            Some([1.0, 0.49, 1.0]),
        ]);
        assert!(report.contains("| order | 1 | 0 | 1 | 1 | 1 |"));
        assert!(report.contains("| pause | 1 | 0 | 1 | 1 | 0 |"));
        assert!(report.contains("| phone | 1 | 0 | 0 | 0 | 0 |"));
    }

    #[test]
    fn a_question_without_an_answer_is_counted_as_such() {
        let report = write_about([None, Some([0.1, 0.9, 0.0]), None]);
        assert!(report.contains("or failed: 2 of 3."));
        assert!(report.contains("| order | 0 | 1 | 0 | 0 | 0 |"));
        assert!(report.contains("No answers."));
        assert!(!report.contains("NaN"));
    }

    #[test]
    fn the_limits_themselves_are_decided() {
        assert!(!is_undecided(0.30));
        assert!(is_undecided(0.31));
        assert!(is_undecided(0.69));
        assert!(!is_undecided(0.70));
    }
}
