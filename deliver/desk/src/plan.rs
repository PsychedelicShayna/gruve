//! Turns steps into single actions with the time between them. Everything that can be refused
//! is refused here, before the first key is pressed.

use std::time::Duration;

use gruve_events::Step;

use crate::DeskStop;
use crate::keyboard::{Chord, Keyboard};

const MOST_PRESSES: usize = 50;
const MOST_CHARACTERS: usize = 2000;
const LONGEST_SERIES: Duration = Duration::from_secs(60);

const BETWEEN_CHARACTERS: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Press(Chord),
    Picture,
    /// Only the time before it matters.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TimedAct {
    /// Counted from the previous act, so that a slow act shortens no later pause.
    pub(crate) after: Duration,
    pub(crate) act: Act,
}

fn refused<T>(why: impl Into<String>) -> Result<T, DeskStop> {
    Err(DeskStop::Refused(why.into()))
}

/// The acts of one step, and the pause between them.
fn split_step(step: &Step, keyboard: &Keyboard) -> Result<(Vec<Act>, Duration), DeskStop> {
    match step {
        Step::Key { key, times, gap_ms } => {
            let Some(chord) = keyboard.chord_for_name(key) else {
                return refused(format!("this keyboard has no key {key:?}"));
            };
            let is_letter = key.chars().count() == 1 && key.chars().all(char::is_alphabetic);
            if is_letter && keyboard.caps_lock {
                return refused("Caps Lock is on");
            }
            let gap = Duration::from_millis(u64::from(*gap_ms));
            Ok((vec![Act::Press(chord); usize::from(*times)], gap))
        }
        Step::Wait { .. } => Ok((Vec::new(), Duration::ZERO)),
        Step::Picture => Ok((vec![Act::Picture], Duration::ZERO)),
        Step::Text { text } => {
            if text.chars().count() > MOST_CHARACTERS {
                return refused(format!(
                    "the text has more than {MOST_CHARACTERS} characters"
                ));
            }
            if text.contains(char::is_control) {
                return refused(
                    "the text has a line break or a tab; press that key as its own step",
                );
            }
            if keyboard.caps_lock {
                return refused("Caps Lock is on");
            }
            let mut acts = Vec::new();
            for character in text.chars() {
                match keyboard.chord_for_character(character) {
                    Some(chord) => acts.push(Act::Press(chord)),
                    None => return refused(format!("this keyboard cannot type {character:?}")),
                }
            }
            Ok((acts, BETWEEN_CHARACTERS))
        }
        Step::Scroll { .. } | Step::Click { .. } => refused("this desk cannot use the mouse yet"),
    }
}

pub(crate) fn plan(steps: &[Step], keyboard: &Keyboard) -> Result<Vec<TimedAct>, DeskStop> {
    let mut plan = Vec::new();
    let mut presses = 0;
    let mut wait = Duration::ZERO;

    for step in steps {
        if let Step::Wait { ms } = step {
            wait += Duration::from_millis(u64::from(*ms));
        }

        let (acts, gap) = split_step(step, keyboard)?;
        if matches!(step, Step::Key { .. }) {
            presses += acts.len();
        }

        for (index, act) in acts.into_iter().enumerate() {
            let after = if index == 0 {
                std::mem::take(&mut wait)
            } else {
                gap
            };
            plan.push(TimedAct { after, act });
        }
    }

    plan.push(TimedAct {
        after: wait,
        act: Act::Nothing,
    });

    if presses > MOST_PRESSES {
        return refused(format!("{presses} presses are more than {MOST_PRESSES}"));
    }

    let length: Duration = plan.iter().map(|timed| timed.after).sum();
    if length > LONGEST_SERIES {
        return refused(format!("the series would take {} s", length.as_secs()));
    }

    Ok(plan)
}
