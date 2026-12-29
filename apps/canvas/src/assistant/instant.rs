//! Words that act at once, without asking the assistant. They only count when they are all a person says.
//!
//! Part cover (browser lane): words about pages are not in this list, because some of them ("done", "go back") are
//! ordinary words that only count while a page is being used. They are in `browser/words.rs`, and are asked first.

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
    /// Opens or makes a canvas.
    Library(crate::library::Ask),
    /// Goes back, forward, or to a surface by its number.
    Go(crate::navigation::Go),
    /// groups (store): one of the two sentences about groups of canvases. The name they say is read when they are
    /// carried out, and they act at once only where that experiment is on.
    Groups(crate::groups::Ask),
}

pub fn find(text: &str) -> Option<Action> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("please"))
        .map(str::to_lowercase)
        .collect();
    if let Some(ask) = crate::library::asked(&words.iter().map(String::as_str).collect::<Vec<_>>()) {
        return Some(Action::Library(ask));
    }
    if let Some(go) = crate::navigation::asked(&words.iter().map(String::as_str).collect::<Vec<_>>()) {
        return Some(Action::Go(go));
    }
    // groups (store): which group is meant is found where the hub is, in `at_once`.
    if let Some(ask) = crate::groups::asked(&words.iter().map(String::as_str).collect::<Vec<_>>()) {
        return Some(Action::Groups(ask));
    }
    Some(match words.join(" ").as_str() {
        "home" => Action::Viewport("home"),
        "close home" => Action::Viewport("no-home"),
        "switcher" => Action::Viewport("switcher"),
        "close switcher" => Action::Viewport("no-switcher"),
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
        "laser" => Action::Viewport("laser"),
        "laser off" => Action::Viewport("no-laser"),
        "wipe the laser" | "clear the laser" => Action::Viewport("wipe-laser"),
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
    fn going_back_and_the_switcher_are_single_words() {
        use crate::navigation::Go;
        assert_eq!(find("Back."), Some(Action::Go(Go::Back)));
        assert_eq!(find("forward"), Some(Action::Go(Go::Forward)));
        assert_eq!(find("Go to three, please."), Some(Action::Go(Go::Surface(3))));
        assert_eq!(find("Surface 2"), Some(Action::Go(Go::Surface(2))));
        assert_eq!(find("Switcher."), Some(Action::Viewport("switcher")));
        assert_eq!(find("close switcher"), Some(Action::Viewport("no-switcher")));
        for text in
            ["switch", "switch to the chart", "go back to the budget", "what is open", "back menu", "move it back"]
        {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn the_way_back_and_the_words_of_other_parts_leave_each_other_alone() {
        use crate::navigation::Go;
        // Next to the switcher, "switch to" still chooses a model, and the words of the other lists stay theirs.
        assert_eq!(find("switcher"), Some(Action::Viewport("switcher")));
        assert!(matches!(find("switch to opus"), Some(Action::Model(_))));
        assert_eq!(find("home"), Some(Action::Viewport("home")));
        assert_eq!(find("numbers"), Some(Action::Viewport("numbers")));
        assert_eq!(find("laser off"), Some(Action::Viewport("no-laser")));
        assert!(matches!(find("open canvas 2"), Some(Action::Library(_))));
        assert_eq!(find("go to 2"), Some(Action::Go(Go::Surface(2))));
        for text in [
            "back to sol",
            "forward to opus",
            "use the switcher",
            "switcher off",
            "switch to the switcher",
            "laser back",
            "back home",
            "close switcher and home",
            "go to canvas 2",
            "go to home",
            "numbers back",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn the_words_that_answer_a_question_are_no_instant_words() {
        // Without a question on the screen they go to the assistant as they are, and never choose a model or a tool.
        for text in [
            "yes",
            "allow it",
            "okay",
            "sure",
            "go ahead",
            "do it",
            "always",
            "always allow it",
            "no",
            "don't",
            "no thanks",
            "never",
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
    fn the_words_about_the_model_and_the_words_of_other_parts_leave_each_other_alone() {
        let model = |text: &str| matches!(find(text), Some(Action::Model(_)));
        // The words of the other parts stay theirs, with the model words behind them.
        assert_eq!(find("home"), Some(Action::Viewport("home")));
        assert_eq!(find("close home"), Some(Action::Viewport("no-home")));
        assert_eq!(find("laser"), Some(Action::Viewport("laser")));
        assert_eq!(find("laser off"), Some(Action::Viewport("no-laser")));
        assert_eq!(find("numbers"), Some(Action::Viewport("numbers")));
        assert_eq!(find("settings"), Some(Action::Viewport("settings")));
        assert_eq!(find("connect"), Some(Action::Viewport("connect")));
        assert!(matches!(find("open canvas 2"), Some(Action::Library(_))));
        assert!(matches!(find("new canvas"), Some(Action::Library(_))));
        // A wish for a model is one only as all that was said.
        for text in
            ["use sol", "switch to opus", "use terra fast", "think harder", "fast mode", "fast mode off", "which model"]
        {
            assert!(model(text), "{text}");
        }
        for text in [
            "use sol and open canvas 2",
            "switch to canvas 2",
            "switch to home",
            "use the laser",
            "use numbers",
            "think harder about the chart",
            "which model drew this",
            "fast mode for the laser",
            "new canvas with sol",
            "home use sol",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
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

    #[test]
    fn the_two_sentences_about_groups_of_canvases_are_taken_and_looser_words_are_left() {
        use crate::groups::Ask;
        for text in [
            "Add this canvas to group Budget.",
            "add this canvas to group budget please",
            "Please add this canvas to group Travel Plans!",
        ] {
            assert_eq!(find(text), Some(Action::Groups(Ask::Add)), "{text}");
        }
        for text in ["New canvas group Travel.", "new canvas group travel plans, please"] {
            assert_eq!(find(text), Some(Action::Groups(Ask::New)), "{text}");
        }
        // A board has groups of cards, and those are for the assistant. So is everything that names no group.
        for text in [
            "new group Budget",
            "group these cards",
            "add a card to Budget",
            "add this canvas to Budget",
            "add this canvas to group",
            "new canvas group",
            "new canvas group, please",
            "add canvas three to group Budget",
            "rename canvas group Budget to Travel",
            "delete canvas group Budget",
            "show group Budget",
            "groups",
            "new canvas group one two three four five",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
        // The words that open or make a canvas are still the library's.
        assert_eq!(find("new canvas"), Some(Action::Library(crate::library::Ask::New)));
    }
}
