//! What happened during a series of exact desktop actions.

use gruve_desk::DeskStop;
use gruve_events::{Outcome, Step};

fn count(steps: &[Step], count_one: impl Fn(&Step) -> usize) -> usize {
    steps.iter().map(count_one).sum()
}

fn count_keys(steps: &[Step]) -> usize {
    count(steps, |step| match step {
        Step::Key { times, .. } => usize::from(*times),
        _ => 0,
    })
}

fn count_turns(steps: &[Step]) -> usize {
    count(steps, |step| match step {
        Step::Scroll { lines } => usize::from(lines.unsigned_abs()),
        _ => 0,
    })
}

fn name(number: usize, one: &str, several: &str) -> Option<String> {
    match number {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{number} {several}")),
    }
}

/// Count actual input including each character, as DeskStop does.
pub fn describe_end<T>(steps: &[Step], end: &Result<T, DeskStop>) -> (Outcome, String) {
    let (keys, turns) = (count_keys(steps), count_turns(steps));
    let clicks = count(steps, |step| {
        usize::from(matches!(step, Step::Click { .. }))
    });
    let typed = count(steps, |step| match step {
        Step::Text { text } => text.chars().count(),
        _ => 0,
    });
    let inputs = keys + turns + clicks + typed;
    let pictures = count(steps, |step| usize::from(*step == Step::Picture));
    let stop = match end {
        Ok(_) => {
            let parts = [
                name(keys, "key press", "key presses"),
                name(turns, "turn of the wheel", "turns of the wheel"),
                name(typed, "character typed", "characters typed"),
                name(clicks, "click", "clicks"),
                name(pictures, "picture", "pictures"),
            ];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            let has_waited = steps
                .iter()
                .any(|step| matches!(step, Step::Wait { ms: 1.. }));
            let report = match parts.is_empty() {
                true if has_waited => "The wait is done.".to_owned(),
                true => "There was nothing to do.".to_owned(),
                false => format!("{} done.", parts.join(", ")),
            };
            return (Outcome::Finished, report);
        }
        Err(stop) => stop,
    };

    // Some can have been taken before the end, but nobody gets them. If a file could not be deleted,
    // `why` names it.
    let about_pictures = match pictures {
        0 => "",
        _ => " No picture came back.",
    };
    let (why, done) = match stop {
        DeskStop::FocusChanged { done } => ("Another window took the keyboard", *done),
        DeskStop::PersonActed { done } => ("The person used the keyboard or the mouse", *done),
        DeskStop::Stopped { done } => ("It was stopped", *done),
        DeskStop::Refused(why) => {
            // This can also come in the middle, if something covers the place to scroll.
            let report = format!("It could not be done: {why}.{about_pictures}");
            return (Outcome::Failed, report);
        }
        // Pictures are saved last, so this can come after every press.
        DeskStop::Failed(why) if inputs > 0 => {
            let doubt = "Some or all of the input may already have reached the window.";
            let report = format!("It failed: {why}. {doubt}{about_pictures}");
            return (Outcome::Failed, report);
        }
        DeskStop::Failed(why) => {
            let report = format!("It failed: {why}.{about_pictures}");
            return (Outcome::Failed, report);
        }
    };
    let outcome = match stop {
        DeskStop::Stopped { .. } => Outcome::Stopped,
        _ if done == 0 => Outcome::Failed,
        _ => Outcome::Partly,
    };
    let presses = match turns {
        _ if clicks + typed > 0 => "input actions",
        0 => "key presses",
        _ => "key presses and turns of the wheel",
    };
    let report = match inputs {
        0 => format!("{why} before it was over.{about_pictures}"),
        total => format!("{why} after {done} of {total} {presses}.{about_pictures}"),
    };
    (outcome, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(steps: &str) -> Vec<Step> {
        serde_json::from_str(steps).unwrap()
    }

    const LOOK: &str = r#"[{"do":"key","key":"Left","times":3,"gap_ms":250},{"do":"wait","ms":250},{"do":"picture"}]"#;

    #[test]
    fn the_report_says_what_was_done() {
        for (steps, report) in [
            (LOOK, "3 key presses, 1 picture done."),
            (
                r#"[{"do":"text","text":"Café"},{"do":"click","x":1,"y":2}]"#,
                "4 characters typed, 1 click done.",
            ),
            (
                r#"[{"do":"scroll","lines":-2},{"do":"key","key":"Left"}]"#,
                "1 key press, 2 turns of the wheel done.",
            ),
            (r#"[{"do":"wait","ms":50}]"#, "The wait is done."),
            (r#"[{"do":"scroll","lines":0}]"#, "There was nothing to do."),
            ("[]", "There was nothing to do."),
        ] {
            let end = describe_end(&read(steps), &Ok(()));
            assert_eq!(end, (Outcome::Finished, report.to_owned()));
        }
    }

    #[test]
    fn the_report_says_how_far_it_came() {
        let end = |stop: DeskStop| describe_end(&read(LOOK), &Err::<(), _>(stop));
        assert_eq!(
            end(DeskStop::FocusChanged { done: 1 }),
            (
                Outcome::Partly,
                "Another window took the keyboard after 1 of 3 key presses. No picture came back."
                    .to_owned()
            )
        );
        let only_pictures = read(r#"[{"do":"picture"},{"do":"wait","ms":9},{"do":"picture"}]"#);
        let stopped = Err::<(), _>(DeskStop::Stopped { done: 0 });
        let report = "It was stopped before it was over. No picture came back.";
        assert_eq!(describe_end(&only_pictures, &stopped).1, report);
        let presses = read(r#"[{"do":"key","key":"Left","times":2}]"#);
        let report = "It was stopped after 0 of 2 key presses.";
        assert_eq!(describe_end(&presses, &stopped).1, report);
        assert_eq!(end(DeskStop::PersonActed { done: 0 }).0, Outcome::Failed);
        assert_eq!(end(DeskStop::Stopped { done: 2 }).0, Outcome::Stopped);
        let failed = end(DeskStop::Failed("the disk is full".to_owned()));
        let report = "It failed: the disk is full. Some or all of the input may already have reached the window. No picture came back.";
        assert_eq!(failed, (Outcome::Failed, report.to_owned()));
        assert_eq!(
            end(DeskStop::Refused("no such key".to_owned())),
            (
                Outcome::Failed,
                "It could not be done: no such key. No picture came back.".to_owned()
            )
        );
    }
}
