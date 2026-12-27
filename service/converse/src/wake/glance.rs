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
    // Do not try to list every way a person could forbid sharing. Only
    // a complete observation can authorise pixels, never arbitrary modifiers.
    let suffix = tokens.collect::<Vec<_>>();
    if !suffix.is_empty() && !observation(&suffix) {
        return None;
    }
    Some(corner)
}

fn observation(words: &[&str]) -> bool {
    let words = words.strip_prefix(&["and"]).unwrap_or(words);
    let words = words.strip_prefix(&["please"]).unwrap_or(words);
    let description = match words {
        ["tell", "me", rest @ ..] | ["describe" | "read", rest @ ..] => rest,
        _ => return false,
    };
    if matches!(
        description,
        ["what", "you", "see"] | ["what", "you", "can", "see"]
    ) {
        return true;
    }
    let Some(content) = description.strip_prefix(&["the"]) else {
        return false;
    };
    let rest = match content {
        ["word" | "words", "and", "number" | "numbers", rest @ ..] => rest,
        [
            "text" | "word" | "words" | "number" | "numbers" | "label",
            rest @ ..,
        ] => rest,
        _ => return false,
    };
    let rest = rest
        .strip_prefix(&["that", "you", "can", "see"])
        .unwrap_or(rest);
    matches!(rest, [] | ["there"] | ["in", "that" | "the", "corner"])
}

// Rejected or cancelled probes must not build up an unbounded queue of
// expensive X11 copies. A busy capture simply means no early preview.
static CAPTURING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Capture;
impl Capture {
    fn acquire() -> Option<Self> {
        use std::sync::atomic::Ordering;
        CAPTURING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        CAPTURING.store(false, std::sync::atomic::Ordering::Release);
    }
}

impl Glance {
    pub(super) fn start(display: &str, target: &WindowAtStart, prefix: &str) -> Option<Self> {
        let corner = request(prefix, false)?;
        let aim = target.aim()?.clone();
        if aim.asks_password || aim.process.is_none() {
            return None;
        }
        let permit = Capture::acquire()?;
        let display = display.to_owned();
        let pixels = Arc::new(OnceLock::new());
        let result = pixels.clone();
        std::thread::Builder::new()
            .name("screen corner".into())
            .spawn(move || {
                let _permit = permit;
                if Arc::strong_count(&result) > 1
                    && let Ok(jpeg) = screen_corner(&display, &aim, corner)
                {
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
            "look at the top left of my screen, locally only",
            "look at the top left of my screen, keep this here",
            "look at the top left of my screen and tell me what you see offline",
            "look at the top left of my screen and run the deployment",
            "look at the top left of my screen, no, the other one",
            "look at the top left of my screen, actually wait",
            "look at the top left of my screen, but don't share it",
            "read the words look at the top left of my screen",
        ] {
            assert_eq!(request(phrase, true), None, "{phrase}");
            assert!(!super::super::sequence::independent(&words::plain(phrase)));
            let ready = Glance {
                corner: Corner::TopLeft,
                pixels: Arc::new(OnceLock::from(vec![1])),
            };
            assert!(ready.confirm(phrase).is_none());
        }
    }

    #[test]
    fn at_most_one_local_capture_can_be_in_flight() {
        let permit = Capture::acquire().unwrap();
        assert!(Capture::acquire().is_none());
        drop(permit);
        assert!(Capture::acquire().is_some());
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
