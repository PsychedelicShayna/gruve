//! Which series may be done at all, and what is said about how one ended.

use gruve_desk::{Aim, DeskStop};
use gruve_events::{Class, Outcome, Step};
use gruve_permit::{Focus, Window, classify};

/// The assistant writes the names of keys, so one could be a whole page.
const LONGEST_NAME: usize = 30;

fn describe(step: &Step) -> String {
    match step {
        Step::Key { key, .. } => {
            let is_shown = |it: &char| !it.is_control();
            let name: String = key.chars().filter(is_shown).take(LONGEST_NAME).collect();
            format!("the key \"{name}\"")
        }
        Step::Text { .. } => "typing".to_owned(),
        Step::Click { .. } => "a click".to_owned(),
        Step::Scroll { .. } => "scrolling".to_owned(),
        Step::Picture => "a picture".to_owned(),
        Step::Wait { .. } => "waiting".to_owned(),
    }
}

/// Why this series may not be done in this window, or nothing if every step is free. A part of it
/// alone could do something that nobody meant, so one forbidden step is enough.
pub fn find_objection(steps: &[Step], aim: &Aim) -> Option<String> {
    let window = Window {
        class: &aim.class,
        program: &aim.program,
        runs_terminal: aim.runs_terminal,
        focus: match aim.asks_password {
            true => Focus::Password,
            false => Focus::Unknown,
        },
    };
    // The space bar pauses a video, but it also presses the button that has the focus, such as "Send".
    // Nobody can tell here which one it is.
    let can_press_a_button = |step: &Step| matches!(step, Step::Key { key, .. } if key == "space");
    let object = |(place, step): (usize, &Step)| {
        let why = match classify(step, &window) {
            Class::Free if !can_press_a_button(step) => return None,
            Class::Free | Class::Named | Class::Confirm => {
                "needs the person's permission in this window, and GRUVE cannot ask for that yet"
            }
            Class::Never => "is never allowed in this window",
        };
        let (number, what) = (place + 1, describe(step));
        Some(format!("Step {number}, {what}, {why}. Nothing was done."))
    };
    steps.iter().enumerate().find_map(object)
}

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

/// How the series ended, and the sentence that the assistant gets. Only free steps come here, so
/// there is no typing and no click.
pub fn describe_end<T>(steps: &[Step], end: &Result<T, DeskStop>) -> (Outcome, String) {
    let (keys, turns) = (count_keys(steps), count_turns(steps));
    let pictures = count(steps, |step| usize::from(*step == Step::Picture));
    let stop = match end {
        Ok(_) => {
            let parts = [
                name(keys, "key press", "key presses"),
                name(turns, "turn of the wheel", "turns of the wheel"),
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
        DeskStop::Failed(why) if keys + turns > 0 => {
            let doubt = "Some or all of the keys may have been pressed already.";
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
        0 => "key presses",
        _ => "key presses and turns of the wheel",
    };
    let report = match keys + turns {
        0 => format!("{why} before it was over.{about_pictures}"),
        total => format!("{why} after {done} of {total} {presses}.{about_pictures}"),
    };
    (outcome, report)
}

#[cfg(test)]
mod tests {
    use gruve_desk::Area;

    use super::*;

    fn read(steps: &str) -> Vec<Step> {
        serde_json::from_str(steps).unwrap()
    }

    fn window(class: &str) -> Aim {
        Aim {
            window: 7,
            process: Some(70),
            program: class.to_lowercase(),
            class: class.to_owned(),
            title: "A title".to_owned(),
            area: Area {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            runs_terminal: false,
            asks_password: false,
        }
    }

    const LOOK: &str = r#"[{"do":"key","key":"Left","times":3,"gap_ms":250},{"do":"wait","ms":250},{"do":"picture"}]"#;

    #[test]
    fn looking_around_is_free() {
        assert_eq!(find_objection(&read(LOOK), &window("Firefox")), None);
        let scroll = read(r#"[{"do":"scroll","lines":3}]"#);
        assert_eq!(find_objection(&scroll, &window("Firefox")), None);
    }

    #[test]
    fn one_other_step_is_enough_to_decline_all() {
        let object = |steps: &str| find_objection(&read(steps), &window("Firefox"));
        let answer = object(r#"[{"do":"key","key":"Left"},{"do":"key","key":"Return"}]"#).unwrap();
        assert_eq!(
            answer,
            "Step 2, the key \"Return\", needs the person's permission in this window, and GRUVE \
             cannot ask for that yet. Nothing was done."
        );
        let answer = object(r#"[{"do":"key","key":"space"}]"#).unwrap();
        assert!(answer.contains("needs the person's permission"), "{answer}");
        assert!(object(r#"[{"do":"text","text":"hello"}]"#).is_some());
        assert!(object(r#"[{"do":"click","x":1,"y":2}]"#).is_some());
    }

    #[test]
    fn a_terminal_and_a_password_are_never_free() {
        let steps = read(LOOK);
        let mut aim = window("Editor");
        aim.runs_terminal = true;
        let answer = find_objection(&steps, &aim).unwrap();
        assert!(answer.contains("needs the person's permission"), "{answer}");
        aim.asks_password = true;
        let answer = find_objection(&steps, &aim).unwrap();
        assert!(answer.contains("is never allowed"), "{answer}");
    }

    #[test]
    fn a_long_name_of_a_key_is_cut() {
        let key = format!("a\n{}", "b".repeat(5_000));
        let steps = [Step::Key {
            key,
            times: 1,
            gap_ms: 50,
        }];
        let answer = find_objection(&steps, &window("Firefox")).unwrap();
        assert!(answer.len() < 200 && !answer.contains('\n'), "{answer}");
    }

    #[test]
    fn the_report_says_what_was_done() {
        for (steps, report) in [
            (LOOK, "3 key presses, 1 picture done."),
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
        let report = "It failed: the disk is full. Some or all of the keys may have been pressed \
                      already. No picture came back.";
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
