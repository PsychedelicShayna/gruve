//! The rules, strictest first.

use gruve_events::{Class, Step};

use crate::{keys, programs};

/// How sure the judge must be that the person asked for exactly this step.
const ASKED_FOR: f32 = 0.90;

/// Where typed text would go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// Nobody could tell. This is the usual case.
    Unknown,
    TextField,
    /// The address bar of a browser.
    AddressBar,
    /// A password field, or a terminal that waits for a password.
    Password,
}

/// The window in front, as GRUVE sees it.
#[derive(Clone, Copy, Debug)]
pub struct Window<'a> {
    /// The class the window gives itself. Empty if it has none.
    pub class: &'a str,
    /// The name of its process. Empty if it is not known.
    pub program: &'a str,
    /// A shell or another text program runs inside it, whatever it is called.
    pub runs_terminal: bool,
    pub focus: Focus,
}

fn classify_key(key: &str, focus: Focus) -> Class {
    let writes = focus != Focus::Unknown && keys::is_arrow_or_space(key);

    if keys::is_moving(key) && !writes {
        Class::Free
    } else if writes || keys::is_ordinary(key) || (key == "Return" && focus == Focus::AddressBar) {
        Class::Named
    } else {
        Class::Confirm
    }
}

/// How much permission `step` needs in `window`.
pub fn classify(step: &Step, window: &Window) -> Class {
    let is_nameless = window.class.is_empty() && window.program.is_empty();

    if window.focus == Focus::Password || programs::guards_secrets(window) {
        return Class::Never;
    }

    if matches!(step, Step::Wait { .. }) {
        return Class::Free;
    }

    if window.runs_terminal || programs::is_terminal(window) || is_nameless {
        return Class::Confirm;
    }

    match step {
        Step::Wait { .. } | Step::Picture | Step::Scroll { .. } => Class::Free,
        Step::Key { key, .. } => classify_key(key, window.focus),
        // A line break sends the message in many programs, and a tab leaves the field.
        Step::Text { text } if text.contains(char::is_control) => Class::Confirm,
        Step::Text { .. } => Class::Named,
        Step::Click { button: 1..=3, .. } => Class::Named,
        Step::Click { .. } => Class::Confirm,
    }
}

/// The class after the judge was asked whether the person's words asked for this step.
/// `asked_for` is `None` if the judge gave no answer.
pub fn settle(class: Class, asked_for: Option<f32>) -> Class {
    match class {
        Class::Named if asked_for.is_some_and(|sure| sure >= ASKED_FOR) => Class::Free,
        Class::Named => Class::Confirm,
        settled => settled,
    }
}
