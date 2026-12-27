//! A screen request during an explicit step-by-step sequence can be prepared
//! locally before the sentence ends. Only the confirmed order can use it.

use gruve_desk::{Corner, screen_corner};
use gruve_steps::WindowAtStart;
use std::sync::{Arc, OnceLock};

use super::words;

pub(crate) struct Glance {
    corner: Corner,
    pixels: Arc<OnceLock<Vec<u8>>>,
}

pub(crate) struct Image {
    pub name: &'static str,
    pub jpeg: Vec<u8>,
}

pub(super) fn request(text: &str, complete: bool) -> Option<Corner> {
    let text = words::address(text).map_or(text, |(_, rest)| rest);
    let plain = words::plain(text);
    let mut tokens = plain.split_whitespace().peekable();
    while matches!(tokens.peek(), Some(&"now" | &"please" | &"then")) {
        tokens.next();
    }
    if (tokens.next(), tokens.next()) != (Some("look"), Some("at")) {
        return None;
    }
    tokens.next_if_eq(&"the");
    let corner = match (tokens.next()?, tokens.next()?) {
        ("top" | "upper", "left") => Corner::TopLeft,
        ("top" | "upper", "right") => Corner::TopRight,
        ("bottom" | "lower", "left") => Corner::BottomLeft,
        ("bottom" | "lower", "right") => Corner::BottomRight,
        _ => return None,
    };
    let ending = ["corner", "quarter"];
    tokens.next_if(|t| ending.contains(t));
    // The short local probe may end before "of my screen". Require it on
    // the final pass so a window or some other picture cannot authorise this.
    for expected in [
        &["of"][..],
        &["the", "my"],
        &["screen", "monitor", "display"],
    ] {
        match tokens.next() {
            None if !complete => return Some(corner),
            Some(word) if expected.contains(&word) => {}
            _ => return None,
        }
    }
    if tokens.any(|word| {
        matches!(
            word,
            "no" | "don"
                | "not"
                | "wait"
                | "stop"
                | "instead"
                | "cancel"
                | "actually"
                | "unless"
                | "before"
                | "without"
                | "private"
                | "never"
                | "except"
                | "right"
                | "left"
                | "other"
                | "correction"
                | "sorry"
                | "wrong"
                | "ignore"
        )
    }) {
        return None;
    }
    Some(corner)
}

impl Glance {
    pub(super) fn start(display: &str, target: &WindowAtStart, prefix: &str) -> Option<Self> {
        let corner = request(prefix, false)?;
        let aim = target.aim()?.clone();
        if aim.asks_password || aim.process.is_none() {
            return None;
        }
        let display = display.to_owned();
        let pixels = Arc::new(OnceLock::new());
        let result = pixels.clone();
        std::thread::Builder::new()
            .name("screen corner".into())
            .spawn(move || {
                if let Ok(jpeg) = screen_corner(&display, &aim, corner) {
                    let _ = result.set(jpeg);
                }
            })
            .ok()?;
        Some(Self { corner, pixels })
    }

    pub(super) fn confirm(self, text: &str) -> Option<Image> {
        if request(text, true) != Some(self.corner) {
            return None;
        }
        let name = match self.corner {
            Corner::TopLeft => "top left",
            Corner::TopRight => "top right",
            Corner::BottomLeft => "bottom left",
            Corner::BottomRight => "bottom right",
        };
        Some(Image {
            name,
            jpeg: self.pixels.get()?.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_request_can_only_prepare_the_corner_it_names() {
        assert_eq!(
            request("Look at the top left", false),
            Some(Corner::TopLeft)
        );
        assert_eq!(request("Look at the top left", true), None);
        assert_eq!(
            request(
                "Number one, please look at the lower right corner of the monitor.",
                true
            ),
            Some(Corner::BottomRight)
        );
        for phrase in [
            "don't look at the top left of my screen",
            "look at the top left of the picture",
            "look at the top left of my screen, no, the other one",
            "look at the top left of my screen, actually wait",
            "look at the top left of my screen, but don't share it",
            "read the words look at the top left of my screen",
        ] {
            assert_eq!(request(phrase, true), None, "{phrase}");
        }
    }

    #[test]
    fn a_correction_or_an_unfinished_capture_gives_the_model_nothing() {
        let words = "Look at the top left corner of my screen and tell me what you see.";
        let preview = |corner, bytes| Glance {
            corner,
            pixels: Arc::new(bytes),
        };
        assert!(
            preview(Corner::TopLeft, OnceLock::new())
                .confirm(words)
                .is_none()
        );
        assert!(
            preview(Corner::TopRight, OnceLock::from(vec![42]))
                .confirm(words)
                .is_none()
        );
        let image = preview(Corner::TopLeft, OnceLock::from(vec![77]))
            .confirm(words)
            .unwrap();
        assert_eq!(image.name, "top left");
        assert_eq!(image.jpeg, [77]);
    }
}
