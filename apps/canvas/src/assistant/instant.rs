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
        "talk to me" | "talk with me" | "start listening" | "go live" => Action::Call,
        "hang up" | "stop listening" | "stop talking to me" => Action::HangUp,
        other => Action::Viewport(export(other)?),
    })
}

/// Which export is asked for: the choice of them, or one of them right away. "Export this as a picture" and "export 4K"
/// are both that, "export the cards to a list" is for the assistant.
fn export(words: &str) -> Option<&'static str> {
    let mut rest = words.split(' ');
    if !matches!(rest.next(), Some("export" | "exports")) {
        return None;
    }
    let all: Vec<&str> = rest.collect();
    // "Export this image to the canvas" names where something should go, which is for the assistant.
    if all.windows(2).any(|pair| pair[0] == "to" && matches!(pair[1], "the" | "this" | "it" | "canvas")) {
        return None;
    }
    let small = ["as", "a", "an", "the", "to", "in", "this", "it", "canvas", "file"];
    let mut what: Vec<&str> = all.into_iter().filter(|word| !small.contains(word)).collect();
    // "A 4K picture" and "in 4K as a PNG" are the size, and "a vector image" is the vector.
    if what.len() > 1 {
        what.retain(|word| !matches!(*word, "picture" | "image" | "png"));
    }
    Some(match what.join(" ").as_str() {
        "" => "export",
        "1080p" | "1080 p" | "1080" | "hd" | "full hd" | "png" | "picture" | "image" => "export-1080p",
        "2k" | "2 k" | "1440p" | "1440 p" => "export-2k",
        "4k" | "4 k" | "2160p" | "2160 p" | "uhd" => "export-4k",
        "html" | "page" | "web page" | "webpage" => "export-html",
        "svg" | "vector" | "vectors" | "vector drawing" => "export-svg",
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
    }

    #[test]
    fn an_export_is_asked_for_by_its_format_or_left_to_choose() {
        for (text, what) in [
            ("Export.", "export"),
            ("Export this, please", "export"),
            ("Export 4K.", "export-4k"),
            ("export as a picture", "export-1080p"),
            ("Export the canvas as a web page.", "export-html"),
            ("export to SVG", "export-svg"),
            ("Export 2 K", "export-2k"),
            ("Export as an HTML file", "export-html"),
            ("export as a PNG file", "export-1080p"),
            ("export an SVG file", "export-svg"),
            ("Export as a 4K picture.", "export-4k"),
            ("export in 4K as a PNG", "export-4k"),
            ("export as a vector image", "export-svg"),
        ] {
            assert_eq!(find(text), Some(Action::Viewport(what)), "{text}");
        }
        for text in [
            "export the cards to a list",
            "exported",
            "can you export this",
            "export 8k",
            "export this image to the canvas",
            "export this to the canvas",
            "export 4k 2k",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn the_same_word_inside_a_sentence_is_for_the_assistant() {
        for text in ["undo the last two links but keep the card", "stop using red", "please", ""] {
            assert_eq!(find(text), None, "{text}");
        }
    }
}
