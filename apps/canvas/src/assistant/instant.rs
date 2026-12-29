//! Words that act at once, without asking the assistant. They only count when they are all a person says.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Stop,
    Undo,
    Redo,
    /// Something each viewport does by itself.
    Viewport(&'static str),
    /// Begins or ends a live conversation, in the viewport where that was said.
    Call,
    HangUp,
}

pub fn find(text: &str) -> Option<Action> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
        .map(str::to_lowercase)
        .collect();
    Some(match words.join(" ").as_str() {
        "stop" | "stop it" | "quiet" | "be quiet" => Action::Stop,
        "undo" | "undo that" | "undo it" => Action::Undo,
        "redo" | "redo that" | "redo it" => Action::Redo,
        "numbers" | "show numbers" | "show the numbers" => Action::Viewport("numbers"),
        "hide numbers" | "hide the numbers" | "no numbers" => Action::Viewport("no-numbers"),
        "fit" | "show everything" | "show me everything" | "zoom out" => Action::Viewport("fit"),
        "light" | "light mode" | "lights on" => Action::Viewport("light"),
        "voice off" | "mute" => Action::Viewport("silent"),
        "voice on" | "unmute" => Action::Viewport("aloud"),
        "dark" | "dark mode" | "lights off" => Action::Viewport("dark"),
        "connect" => Action::Viewport("connect"),
        "connect off" | "done connecting" => Action::Viewport("no-connect"),
        "laser" => Action::Viewport("laser"),
        "laser off" => Action::Viewport("no-laser"),
        "wipe the laser" | "clear the laser" => Action::Viewport("wipe-laser"),
        "talk to me" | "talk with me" | "start listening" | "go live" => Action::Call,
        "hang up" | "stop listening" | "stop talking to me" => Action::HangUp,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_recognised_however_it_was_transcribed() {
        for text in ["undo", "Undo.", "Undo that, please!", " undo  it "] {
            assert_eq!(find(text), Some(Action::Undo), "{text}");
        }
        assert_eq!(find("Show the numbers."), Some(Action::Viewport("numbers")));
        assert_eq!(find("Connect, please."), Some(Action::Viewport("connect")));
        for text in ["Connect off.", "Done connecting."] {
            assert_eq!(find(text), Some(Action::Viewport("no-connect")), "{text}");
        }
    }

    #[test]
    fn the_laser_pointer_has_one_word_to_come_and_one_to_go() {
        assert_eq!(find("Laser."), Some(Action::Viewport("laser")));
        assert_eq!(find("laser off"), Some(Action::Viewport("no-laser")));
        for text in ["Wipe the laser.", "clear the laser, please"] {
            assert_eq!(find(text), Some(Action::Viewport("wipe-laser")), "{text}");
        }
        // Ordinary words stay with the assistant.
        for text in ["pointer", "wipe", "stop pointing", "point at the form", "what is the laser one around"] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn the_same_word_inside_a_sentence_is_for_the_assistant() {
        for text in [
            "undo the last two links but keep the card",
            "stop using red",
            "connect the form to the mail",
            "please",
            "",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }
}
