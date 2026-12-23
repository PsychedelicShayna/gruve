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

/// `pauses` are positions in the recording, of which `samples` begins at `start`.
fn window_len(samples: &[f32], start: usize, pauses: &[usize]) -> usize {
    let pause = pauses.iter().find(|&&at| at >= start + ENOUGH);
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
/// With `pauses` it is split into windows. Without, `decode` gets it whole.
///
/// Returns None if the audio was a guess that turned out wrong. `decode` may
/// return None once its second argument says that its text is not needed.
pub fn transcribe(
    mut samples: &[f32],
    pauses: Option<&[usize]>,
    early: &mut Early,
    decode: impl Fn(&[f32], Stop) -> Result<Option<String>, ()>,
) -> Result<Option<String>, ()> {
    let mut text = String::new();
    let mut end = 0;
    while !samples.is_empty() {
        let len = pauses.map_or(samples.len(), |pauses| window_len(samples, end, pauses));
        let (window, remaining) = samples.split_at(len);
        samples = remaining;
        let start = end;
        end += window.len();
        // Every window but the last stays as it is however long speech goes on.
        let at_pause = pauses.is_some_and(|pauses| pauses.contains(&end));
        let is_final = !remaining.is_empty() || at_pause && window.len() >= ENOUGH;
        let window_key = key(window);
        if early.get(window_key).is_none() {
            let stop = || !is_final && early.outdated();
            if stop() {
                return Ok(None);
            }
            let Some(segment) = decode(window, &stop)? else {
                return Ok(None);
            };
            early.keep(window_key, &segment);
        }
        early.report(window_key, start..end, is_final);
        append(&mut text, early.get(window_key).ok_or(())?);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    use crate::early::Guess;

    #[test]
    fn speaking_on_drops_only_the_unfinished_window() {
        let wanted = Arc::new(AtomicU64::new(0));
        let mut early = Early::new(wanted.clone(), Box::new(|_| ()));
        let mut pcm = vec![0.5; 21 * RATE];
        pcm.extend(vec![0.25; RATE]);
        let decoded = RefCell::new(Vec::new());
        let decode = |window: &[f32], stop: Stop| {
            decoded.borrow_mut().push(window.len() / RATE);
            Ok((!stop()).then(|| window[0].to_string()))
        };
        let pauses = vec![21 * RATE];
        let guess = Guess { pcm, pauses, spans: vec![], report: false };
        early.guess(&guess);
        // Nothing wants this guess any more, but its first window is complete.
        assert_eq!(transcribe(&guess.pcm, Some(&guess.pauses), &mut early, decode), Ok(None));
        assert_eq!(decoded.take(), [21]);
        wanted.store(key(&guess.pcm), Ordering::Relaxed);
        let text = Ok(Some("0.5 0.25".to_owned()));
        assert_eq!(transcribe(&guess.pcm, Some(&guess.pauses), &mut early, decode), text);
        assert_eq!(decoded.take(), [1]);
        early.required();
        assert_eq!(transcribe(&guess.pcm, Some(&guess.pauses), &mut early, decode), text);
        assert_eq!(decoded.take(), [0; 0]);
        // A model that gets recordings whole finds nothing it can reuse.
        let whole = Ok(Some("0.5".to_owned()));
        assert_eq!(transcribe(&guess.pcm, None, &mut early, decode), whole);
        assert_eq!(decoded.take(), [22]);
    }

    #[test]
    fn split_only_long_windows_at_the_quietest_midpoint() {
        let mut samples = vec![0.5; WINDOW + 1];
        samples[..24 * RATE].fill(0.0);
        samples[27 * RATE..27 * RATE + RATE / 10].fill(-0.01);
        assert_eq!(window_len(&samples[..WINDOW], 0, &[]), WINDOW);
        assert_eq!(window_len(&samples, 0, &[]), 27 * RATE + RATE / 20);
    }

    #[test]
    fn a_long_enough_window_ends_at_the_next_pause() {
        let samples = vec![0.5; WINDOW + 1];
        let len = |start, pauses: &[usize]| window_len(&samples[..25 * RATE], start, pauses);
        assert_eq!(len(0, &[4 * RATE, 21 * RATE, 24 * RATE]), 21 * RATE);
        // Positions count from the start of the recording.
        assert_eq!(len(4 * RATE, &[4 * RATE, 21 * RATE, 24 * RATE]), 20 * RATE);
        // The recording may end in the pause itself, or before the next one.
        assert_eq!(len(0, &[25 * RATE]), 25 * RATE);
        assert_eq!(len(0, &[4 * RATE]), 25 * RATE);
        // A pause beyond the longest window changes nothing.
        assert_eq!(window_len(&samples, 0, &[WINDOW + 1]), window_len(&samples, 0, &[]));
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
