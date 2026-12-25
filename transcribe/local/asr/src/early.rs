use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crate::windows::Splits;

/// Identifies audio by its exact samples. Never 0, which stands for no audio.
pub fn key(samples: &[f32]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for sample in samples {
        hasher.write_u32(sample.to_bits());
    }
    hasher.finish().max(1)
}

/// Which audio matters now, as known to the thread that reads the requests.
#[derive(Default)]
pub struct Wanted {
    key: AtomicU64,
    ended: AtomicBool,
}

impl Wanted {
    pub fn guess(&self, samples: &[f32]) {
        self.set(key(samples), false);
    }

    pub fn recording(&self, samples: &[f32]) {
        self.set(key(samples), true);
    }

    pub fn nothing(&self) {
        self.set(0, false);
    }

    fn set(&self, key: u64, ended: bool) {
        self.key.store(key, Ordering::Relaxed);
        self.ended.store(ended, Ordering::Relaxed);
    }
}

/// What the recording would be if it ended now.
pub struct Guess {
    pub pcm: Vec<f32>,
    /// Where `pcm` may be split.
    pub splits: Splits,
    /// The parts of the recording that `pcm` was joined from, in samples.
    pub spans: Vec<Range<u64>>,
    /// Whether to report the text of each segment as it becomes known.
    pub report: bool,
}

/// Text of one stretch of a recording that is still running.
#[derive(Debug, PartialEq)]
pub struct Segment<'a> {
    /// In samples of the recording, silence included.
    pub start: u64,
    pub end: u64,
    pub text: &'a str,
    /// Otherwise a later segment with the same start replaces this one.
    pub is_final: bool,
    /// It could not be transcribed. A later segment replaces this one if that works.
    pub failed: bool,
}

type Report = Box<dyn Fn(Segment)>;

struct Decoded {
    text: String,
    /// Finality of the last report about it, if there was one.
    reported: Option<bool>,
}

/// Text decoded while the recording was still running.
///
/// Text is found again only by the exact audio it came from, so a guess can
/// save time but never change the result.
pub struct Early {
    done: HashMap<u64, Decoded>,
    wanted: Arc<Wanted>,
    guess: Option<u64>,
    spans: Vec<Range<u64>>,
    report: Report,
}

/// Where a sample of the joined audio lies in the recording.
fn position(spans: &[Range<u64>], mut index: u64, end: bool) -> u64 {
    for span in spans {
        let len = span.end - span.start;
        // The end of one part and the start of the next are the same index.
        if index < len || (end && index == len) {
            return span.start + index;
        }
        index -= len;
    }
    spans.last().map_or(0, |span| span.end)
}

impl Early {
    pub fn new(wanted: Arc<Wanted>, report: Report) -> Self {
        Self {
            done: HashMap::new(),
            wanted,
            guess: None,
            spans: Vec::new(),
            report,
        }
    }

    pub fn guess(&mut self, guess: &Guess) {
        self.guess = Some(key(&guess.pcm));
        self.spans.clear();
        if guess.report {
            self.spans.extend_from_slice(&guess.spans);
        }
    }

    /// The recording ended: this audio is needed, and nothing more is reported.
    pub fn required(&mut self) {
        self.guess = None;
        self.spans.clear();
    }

    pub fn clear(&mut self) {
        self.done.clear();
    }

    /// The guess being decoded turned out wrong. Required work never is.
    pub fn outdated(&self) -> bool {
        self.guess
            .is_some_and(|guess| guess != self.wanted.key.load(Ordering::Relaxed))
    }

    /// The recording is waiting, and takes over whatever is still to be decoded.
    pub fn overtaken(&self) -> bool {
        self.is_guess() && self.wanted.ended.load(Ordering::Relaxed)
    }

    pub fn get(&self, key: u64) -> Option<&str> {
        self.done.get(&key).map(|decoded| decoded.text.as_str())
    }

    pub fn keep(&mut self, key: u64, text: &str) {
        let text = text.to_owned();
        self.done.insert(key, Decoded { text, reported: None });
    }

    /// Reports kept text once, and once more if it has become final.
    pub fn report(&mut self, key: u64, samples: Range<usize>, is_final: bool) {
        let Some(decoded) = self.done.get_mut(&key) else {
            return;
        };
        if self.spans.is_empty() || decoded.reported.is_some_and(|before| before >= is_final) {
            return;
        }
        decoded.reported = Some(is_final);
        (self.report)(Segment {
            start: position(&self.spans, samples.start as u64, false),
            end: position(&self.spans, samples.end as u64, true),
            text: &decoded.text,
            is_final,
            failed: false,
        });
    }

    pub fn is_guess(&self) -> bool {
        self.guess.is_some()
    }

    pub fn report_failure(&self, samples: Range<usize>) {
        if !self.spans.is_empty() {
            (self.report)(Segment {
                start: position(&self.spans, samples.start as u64, false),
                end: position(&self.spans, samples.end as u64, true),
                text: "",
                is_final: false,
                failed: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    type Reported = mpsc::Receiver<(u64, u64, String, bool)>;

    fn early() -> (Early, Arc<Wanted>, Reported) {
        let wanted = Arc::new(Wanted::default());
        let (tx, rx) = mpsc::channel();
        let report = move |s: Segment| {
            tx.send((s.start, s.end, s.text.to_owned(), s.is_final)).unwrap();
        };
        (Early::new(wanted.clone(), Box::new(report)), wanted, rx)
    }

    #[test]
    fn only_the_same_audio_finds_its_text_until_the_recording_ends() {
        let (mut early, _, _) = early();
        early.keep(key(&[0.1, 0.2]), "one");
        assert_eq!(early.get(key(&[0.1, 0.2])), Some("one"));
        assert_eq!(early.get(key(&[0.1, 0.2, 0.0])), None);
        assert_eq!(early.get(key(&[0.2, 0.1])), None);
        early.clear();
        assert_eq!(early.get(key(&[0.1, 0.2])), None);
    }

    #[test]
    fn a_guess_is_outdated_once_other_audio_is_wanted_but_the_recording_never() {
        let (mut early, wanted, _) = early();
        let guess = Guess { pcm: vec![0.5], splits: Splits::default(), spans: vec![], report: false };
        wanted.guess(&guess.pcm);
        early.guess(&guess);
        assert!(!early.outdated());
        wanted.nothing();
        assert!(early.outdated());
        early.required();
        assert!(!early.outdated());
    }

    #[test]
    fn reports_places_in_the_recording_once_and_again_when_final() {
        let (mut early, _, reported) = early();
        // Samples 100 to 200 were silence and left out.
        let mut guess = Guess {
            pcm: vec![0.5; 100],
            splits: Splits::default(),
            spans: vec![10..100, 200..210],
            report: false,
        };
        early.keep(7, "text");
        early.guess(&guess);
        early.report(7, 0..90, false);
        guess.report = true;
        early.guess(&guess);
        early.report(7, 0..90, false);
        early.report(7, 0..90, false);
        early.report(7, 0..90, true);
        early.report(7, 0..90, true);
        early.keep(8, "more");
        early.report(8, 90..100, false);
        early.keep(9, "late");
        early.required();
        early.report(9, 90..100, true);
        assert_eq!(
            reported.try_iter().collect::<Vec<_>>(),
            [
                (10, 100, "text".into(), false),
                (10, 100, "text".into(), true),
                (200, 210, "more".into(), false),
            ]
        );
    }
}
