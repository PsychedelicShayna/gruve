//! The third of the local checks: did this PC say it? It compares words, not waves, so the delay
//! of a wireless microphone does not matter.
//!
//! What the PC said is known already if GRUVE spoke. For any other sound, the recogniser listens
//! to the monitor of the output.

use std::time::{Duration, Instant};

use gruve_events::{Phrase, Witness};

use crate::{
    SAMPLE_RATE,
    words::{find_phrase, split_into_words, unify_spelling},
};

const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// At least this share of the words of a segment must come from the PC to call it an echo.
const ECHO_SHARE: f32 = 0.7;

/// 20 ms, short enough that one spoken sound fills it.
const MOMENT: usize = SAMPLE_RATE as usize / 50;

/// About -70 dBFS on average. Nobody hears less than that from a speaker in a room.
const SILENT: f64 = 10.0;

/// A program that plays may still play silence: browsers do for seconds after every pause.
fn is_silent(playback: &[i16]) -> bool {
    playback.chunks(MOMENT).all(|moment| {
        let energy: f64 = moment.iter().map(|sample| f64::from(*sample).powi(2)).sum();
        energy <= SILENT.powi(2) * moment.len() as f64
    })
}

/// What the PC said, as text. Empty if it was silent, whatever was running. Nothing if there is no
/// recording of that time, or if the recogniser failed or took too long.
pub fn listen_to_playback(
    playback: &[i16],
    recognise: impl FnOnce(&[i16]) -> Option<String>,
) -> Option<String> {
    if playback.is_empty() {
        return None;
    }
    if is_silent(playback) {
        return Some(String::new());
    }
    let started = Instant::now();
    recognise(playback).filter(|_| started.elapsed() <= LONGEST_WAIT)
}

/// Whether the PC said the phrase. `playback` is what it said around that time.
pub fn judge_wake(phrase: Phrase, playback: Option<&str>) -> Witness {
    match playback {
        None => Witness::Unknown,
        Some(said) if find_phrase(said, phrase).is_empty() => Witness::Clear,
        Some(_) => Witness::Echo,
    }
}

/// Whether a segment is what the PC said. A person who repeats a part of it word for word counts as
/// the PC too, even if that part means something else: "open the door" is in "do not open the
/// door". Recognisers miss words, so nobody could tell that from a video that was heard in part.
pub fn judge_segment(text: &str, playback: Option<&str>) -> Witness {
    let Some(playback) = playback else {
        return Witness::Unknown;
    };
    let words = unify_spelling(&split_into_words(text));
    let echoed = words.len() - remove_playback(&words, playback).len();

    if !words.is_empty() && echoed as f32 >= ECHO_SHARE * words.len() as f32 {
        Witness::Echo
    } else {
        Witness::Clear
    }
}

/// Leaves only the words that the PC did not say. Words count as said by the PC if they occur
/// there in the same order, however far apart. So the rest may not be an order: with "not now" in
/// the video, "do not delete the file" becomes "do delete the file".
pub fn remove_playback(words: &[String], playback: &str) -> Vec<String> {
    let words = &unify_spelling(words);
    let said = unify_spelling(&split_into_words(playback));

    // The longest common sequence: how much of it is left from each pair of places on.
    let mut left = vec![vec![0u32; said.len() + 1]; words.len() + 1];
    for at in (0..words.len()).rev() {
        for there in (0..said.len()).rev() {
            left[at][there] = if words[at] == said[there] {
                left[at + 1][there + 1] + 1
            } else {
                left[at + 1][there].max(left[at][there + 1])
            };
        }
    }

    let mut own = Vec::new();
    let mut there = 0;
    for (at, word) in words.iter().enumerate() {
        while there < said.len() && *word != said[there] && left[at][there + 1] == left[at][there] {
            there += 1;
        }
        if there < said.len() && *word == said[there] && left[at][there] > left[at + 1][there] {
            there += 1;
        } else {
            own.push(word.clone());
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep(words: &str, playback: &str) -> String {
        remove_playback(&split_into_words(words), playback).join(" ")
    }

    #[test]
    fn a_phrase_from_the_pc_is_an_echo() {
        let video = Some("So I bought a new computer. It is fast.");
        assert_eq!(judge_wake(Phrase::Computer, video), Witness::Echo);
        assert_eq!(judge_wake(Phrase::NumberOne, video), Witness::Clear);
        assert_eq!(judge_wake(Phrase::Computer, Some("")), Witness::Clear);
        assert_eq!(judge_wake(Phrase::Computer, None), Witness::Unknown);
    }

    #[test]
    fn silence_is_no_witness_against_the_person() {
        let broken = |_: &[i16]| None;
        let faint = [3, -4].repeat(8_000);
        assert_eq!(listen_to_playback(&faint, broken), Some(String::new()));

        // Without a recording, nobody knows.
        assert_eq!(listen_to_playback(&[], broken), None);

        // One short sound is enough to ask.
        let mut playback = faint;
        playback[8_000..8_400].fill(500);
        assert_eq!(listen_to_playback(&playback, broken), None);
        let said = listen_to_playback(&playback, |_| Some("computer".to_string()));
        assert_eq!(judge_wake(Phrase::Computer, said.as_deref()), Witness::Echo);
    }

    #[test]
    fn a_segment_is_an_echo_if_most_of_its_words_are() {
        let video = Some("The river is long and it runs through seven towns");
        let judge = |text| judge_segment(text, video);
        assert_eq!(
            judge("the river is long and runs through some towns"),
            Witness::Echo
        );
        assert_eq!(judge("what is the name of the river"), Witness::Clear);
        // The same words in another order are something else.
        assert_eq!(judge("towns seven through runs it"), Witness::Clear);
        assert_eq!(judge(""), Witness::Clear);
        assert_eq!(judge_segment("the river", None), Witness::Unknown);
        assert_eq!(judge_segment("number one", Some("No. 1")), Witness::Echo);
    }

    #[test]
    fn the_words_of_the_person_remain() {
        let video = "and then we add the flour and stir it slowly";
        assert_eq!(keep("then we add the hey flour and stir", video), "hey");
        assert_eq!(keep("open the second tab", video), "open second tab");
        assert_eq!(keep("open the second tab", ""), "open the second tab");
        assert_eq!(keep("", video), "");
    }
}
