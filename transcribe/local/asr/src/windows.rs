use crate::early::{key, Early};

pub const RATE: usize = 16_000;
pub const WINDOW: usize = 28 * RATE;
/// A window this long ends at the next pause, so that its text is final early.
/// Ending sooner often puts a full stop where someone only stopped to think.
const ENOUGH: usize = 20 * RATE;

pub fn append(text: &mut String, segment: &str) {
    let segment = segment.trim();
    if !segment.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(segment);
    }
}

/// Where a recording may be split.
#[derive(Default)]
pub struct Splits {
    /// Positions in the recording, in samples.
    pub pauses: Vec<usize>,
    /// Split at every pause, so that each stretch of speech gets its own text.
    pub each: bool,
}

impl Splits {
    fn enough(&self) -> usize {
        if self.each {
            1
        } else {
            ENOUGH
        }
    }
}

/// `samples` begin at `start` in the recording.
fn window_len(samples: &[f32], start: usize, splits: &Splits) -> usize {
    let pause = splits.pauses.iter().find(|&&at| at >= start + splits.enough());
    if let Some(at) = pause.filter(|&&at| at <= start + samples.len().min(WINDOW)) {
        return at - start;
    }
    if samples.len() <= WINDOW {
        return samples.len();
    }
    const START: usize = 24 * RATE;
    const INTERVAL: usize = RATE / 10;
    let mut lowest = f64::INFINITY;
    let mut midpoint = START + INTERVAL / 2;
    for (i, frame) in samples[START..WINDOW].chunks_exact(INTERVAL).enumerate() {
        // All frames have equal length, so energy orders them exactly as RMS does.
        let energy: f64 = frame.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
        if energy < lowest {
            lowest = energy;
            midpoint = START + i * INTERVAL + INTERVAL / 2;
        }
    }
    midpoint
}

/// Whether the text being decoded is no longer needed.
pub type Stop<'a> = &'a dyn Fn() -> bool;

/// Transcribes a recording, reusing what is already decoded.
///
/// With `splits` it is split into windows. Without, `decode` gets it whole.
///
/// Returns None if the audio was a guess that turned out wrong. `decode` may
/// return None once its second argument says that its text is not needed.
pub fn transcribe(
    mut samples: &[f32],
    splits: Option<&Splits>,
    early: &mut Early,
    decode: impl Fn(&[f32], Stop) -> Result<Option<String>, ()>,
) -> Result<Option<String>, ()> {
    let mut text = String::new();
    let (mut end, mut failed) = (0, false);
    while !samples.is_empty() {
        let len = splits.map_or(samples.len(), |splits| window_len(samples, end, splits));
        let (window, remaining) = samples.split_at(len);
        samples = remaining;
        let start = end;
        end += window.len();
        // Every window but the last stays as it is however long speech goes on.
        let closed = |splits: &Splits| window.len() >= splits.enough() && splits.pauses.contains(&end);
        let is_final = !remaining.is_empty() || splits.is_some_and(closed);
        let window_key = key(window);
        if early.get(window_key).is_none() {
            let stop = || !is_final && early.outdated();
            if stop() || early.overtaken() {
                return Ok(None);
            }
            match decode(window, &stop) {
                Ok(Some(segment)) => early.keep(window_key, &segment),
                Ok(None) => return Ok(None),
                // It is tried again at the next pause and at the end.
                Err(()) if early.is_guess() => {
                    early.report_failure(start..end);
                    failed = true;
                    continue;
                }
                Err(()) => return Err(()),
            }
        }
        early.report(window_key, start..end, is_final);
        append(&mut text, early.get(window_key).ok_or(())?);
    }
    if failed {
        return Err(());
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use crate::early::{Guess, Segment, Wanted};

    #[test]
    fn speaking_on_drops_only_the_unfinished_window() {
        let wanted = Arc::new(Wanted::default());
        let mut early = Early::new(wanted.clone(), Box::new(|_| ()));
        let mut pcm = vec![0.5; 21 * RATE];
        pcm.extend(vec![0.25; RATE]);
        let decoded = RefCell::new(Vec::new());
        let decode = |window: &[f32], stop: Stop| {
            decoded.borrow_mut().push(window.len() / RATE);
            Ok((!stop()).then(|| window[0].to_string()))
        };
        let splits = Splits { pauses: vec![21 * RATE], each: false };
        let guess = Guess { pcm, splits, spans: vec![], report: false };
        early.guess(&guess);
        // Nothing wants this guess any more, but its first window is complete.
        assert_eq!(transcribe(&guess.pcm, Some(&guess.splits), &mut early, decode), Ok(None));
        assert_eq!(decoded.take(), [21]);
        wanted.guess(&guess.pcm);
        let text = Ok(Some("0.5 0.25".to_owned()));
        assert_eq!(transcribe(&guess.pcm, Some(&guess.splits), &mut early, decode), text);
        assert_eq!(decoded.take(), [1]);
        early.required();
        assert_eq!(transcribe(&guess.pcm, Some(&guess.splits), &mut early, decode), text);
        assert_eq!(decoded.take(), [0; 0]);
        // A model that gets recordings whole finds nothing it can reuse.
        let whole = Ok(Some("0.5".to_owned()));
        assert_eq!(transcribe(&guess.pcm, None, &mut early, decode), whole);
        assert_eq!(decoded.take(), [22]);
    }

    #[test]
    fn the_recording_takes_over_after_the_window_being_decoded() {
        let wanted = Arc::new(Wanted::default());
        let mut early = Early::new(wanted.clone(), Box::new(|_| ()));
        let pcm: Vec<f32> = [1.0, 2.0, 3.0].iter().flat_map(|&v| vec![v; RATE]).collect();
        let decoded = RefCell::new(Vec::new());
        let decode = |window: &[f32], _: Stop| {
            decoded.borrow_mut().push(window[0]);
            wanted.recording(&pcm); // Stop comes during the first window.
            Ok(Some(window[0].to_string()))
        };
        let splits = Splits { pauses: vec![RATE, 2 * RATE], each: true };
        let guess = Guess { pcm: pcm.clone(), splits, spans: vec![], report: false };
        early.guess(&guess);
        assert_eq!(transcribe(&pcm, Some(&guess.splits), &mut early, decode), Ok(None));
        assert_eq!(decoded.take(), [1.0]);
        early.required();
        assert_eq!(transcribe(&pcm, Some(&guess.splits), &mut early, decode), Ok(Some("1 2 3".into())));
        assert_eq!(decoded.take(), [2.0, 3.0]);
    }

    #[test]
    fn every_closed_segment_is_reported_also_empty_or_failed_ones() {
        let reported = Arc::new(Mutex::new(Vec::new()));
        let log = reported.clone();
        let report = move |s: Segment| {
            let ms = |at: u64| at * 1000 / RATE as u64;
            log.lock().unwrap().push((ms(s.start), ms(s.end), s.text.to_owned(), s.is_final, s.failed));
        };
        let mut early = Early::new(Arc::default(), Box::new(report));
        // One second each of speech, a cough, something that fails, and speech again.
        let pcm: Vec<f32> = [1.0, 0.0, -1.0, 2.0].iter().flat_map(|&v| vec![v; RATE]).collect();
        let splits = Splits { pauses: vec![RATE, 2 * RATE, 3 * RATE], each: true };
        let spans = vec![0..2 * RATE as u64, 3 * RATE as u64..5 * RATE as u64];
        early.guess(&Guess { pcm: pcm.clone(), splits, spans, report: true });
        let decode = |window: &[f32], _: Stop| match window[0] {
            -1.0 => Err(()),
            0.0 => Ok(Some(String::new())),
            v => Ok(Some(v.to_string())),
        };
        let splits = Splits { pauses: vec![RATE, 2 * RATE, 3 * RATE, 4 * RATE], each: true };
        assert_eq!(transcribe(&pcm, Some(&splits), &mut early, decode), Err(()));
        assert_eq!(
            *reported.lock().unwrap(),
            [
                (0, 1000, "1".into(), true, false),
                (1000, 2000, String::new(), true, false),
                (3000, 4000, String::new(), false, true),
                (4000, 5000, "2".into(), true, false),
            ]
        );
    }

    #[test]
    fn split_only_long_windows_at_the_quietest_midpoint() {
        let mut samples = vec![0.5; WINDOW + 1];
        samples[..24 * RATE].fill(0.0);
        samples[27 * RATE..27 * RATE + RATE / 10].fill(-0.01);
        assert_eq!(window_len(&samples[..WINDOW], 0, &Splits::default()), WINDOW);
        assert_eq!(window_len(&samples, 0, &Splits::default()), 27 * RATE + RATE / 20);
    }

    #[test]
    fn a_long_enough_window_ends_at_the_next_pause() {
        let samples = vec![0.5; WINDOW + 1];
        let splits = |pauses: &[usize], each| Splits { pauses: pauses.to_vec(), each };
        let len = |start, pauses: &[usize]| window_len(&samples[..25 * RATE], start, &splits(pauses, false));
        assert_eq!(len(0, &[4 * RATE, 21 * RATE, 24 * RATE]), 21 * RATE);
        // Positions count from the start of the recording.
        assert_eq!(len(4 * RATE, &[4 * RATE, 21 * RATE, 24 * RATE]), 20 * RATE);
        // The recording may end in the pause itself, or before the next one.
        assert_eq!(len(0, &[25 * RATE]), 25 * RATE);
        assert_eq!(len(0, &[4 * RATE]), 25 * RATE);
        // A pause beyond the longest window changes nothing.
        let unsplit = window_len(&samples, 0, &Splits::default());
        assert_eq!(window_len(&samples, 0, &splits(&[WINDOW + 1], false)), unsplit);
        // On request every pause ends a window, but only one that has begun.
        let each = splits(&[4 * RATE, 6 * RATE], true);
        assert_eq!(window_len(&samples, 0, &each), 4 * RATE);
        assert_eq!(window_len(&samples, 4 * RATE, &each), 2 * RATE);
    }

    #[test]
    fn join_only_nonempty_results() {
        let mut text = String::new();
        for segment in ["  ", " one", "", "two \n", "\t"] {
            append(&mut text, segment);
        }
        assert_eq!(text, "one two");
    }
}
