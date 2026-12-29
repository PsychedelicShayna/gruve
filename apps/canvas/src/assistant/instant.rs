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
    /// Another model, another serving of it, or more or less thinking.
    Model(super::models::Wish),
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
        "settings" => Action::Viewport("settings"),
        "close settings" => Action::Viewport("no-settings"),
        "connect" => Action::Viewport("connect"),
        "connect off" | "done connecting" => Action::Viewport("no-connect"),
        "talk to me" | "talk with me" | "start listening" | "go live" => Action::Call,
        "hang up" | "stop listening" | "stop talking to me" => Action::HangUp,
        // The last of them: whoever adds words after these goes on from here with `or_else`.
        other => return export(other).map(Action::Viewport).or_else(|| super::models::word(other).map(Action::Model)),
    })
}

/// Which export is asked for: "export" alone opens the choice, "export" and a format exports the whole surface right
/// away. Every other sentence about exporting is for the assistant.
fn export(words: &str) -> Option<&'static str> {
    if words == "export" {
        return Some("export");
    }
    Some(match words.strip_prefix("export ")? {
        "1080p" | "1080 p" | "png" => "export-1080p",
        "2k" | "2 k" => "export-2k",
        "4k" | "4 k" => "export-4k",
        "html" => "export-html",
        "svg" => "export-svg",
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
        assert_eq!(find("Settings."), Some(Action::Viewport("settings")));
        assert_eq!(find("Close settings."), Some(Action::Viewport("no-settings")));
        assert_eq!(find("Connect, please."), Some(Action::Viewport("connect")));
        for text in ["Connect off.", "Done connecting."] {
            assert_eq!(find(text), Some(Action::Viewport("no-connect")), "{text}");
        }
    }

    #[test]
    fn an_export_is_asked_for_by_its_format_or_left_to_choose() {
        for (text, what) in [
            ("Export.", "export"),
            ("Export, please", "export"),
            ("Export 4K.", "export-4k"),
            ("Export 2 K", "export-2k"),
            ("export 1080p", "export-1080p"),
            ("Export PNG", "export-1080p"),
            ("export HTML", "export-html"),
            ("Export SVG.", "export-svg"),
        ] {
            assert_eq!(find(text), Some(Action::Viewport(what)), "{text}");
        }
        // Ordinary words about exporting are not taken away from the assistant.
        for text in [
            "export the cards to a list",
            "exported",
            "exports",
            "can you export this",
            "export this",
            "export 8k",
            "export this as a picture",
            "export as an image",
            "export the page",
            "export a vector",
            "export this image to the canvas",
            "export it as SVG",
            "export 4k 2k",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn a_wish_for_another_model_comes_after_every_other_word() {
        let wish = |text: &str| match find(text) {
            Some(Action::Model(wish)) => Some(wish),
            _ => None,
        };
        assert_eq!(wish("Use Sol, please.").unwrap().entry, Some("sol"));
        assert_eq!(wish("Switch to Opus 5.5.").unwrap().entry, Some("opus-5-5"));
        assert!(wish("Think harder.").is_some() && wish("Which model?").is_some());
        // Words that end something stay what they are, and thinking is nothing that "stop" stops.
        assert_eq!(find("stop"), Some(Action::Stop));
        for text in ["stop thinking", "use sol for the chart", "export sol"] {
            assert_eq!(find(text), None, "{text}");
        }
        assert_eq!(find("export svg"), Some(Action::Viewport("export-svg")));
    }

    #[test]
    fn the_same_word_inside_a_sentence_is_for_the_assistant() {
        for text in [
            "undo the last two links but keep the card",
            "stop using red",
            "open the settings for the model",
            "show settings",
            "connect the form to the mail",
            "please",
            "",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }
}
