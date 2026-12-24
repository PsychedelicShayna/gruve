//! The second listen: the recogniser transcribes what was heard of a sentence up to the moment
//! when the spotter noticed a phrase.

use std::{
    fs,
    time::{Duration, Instant},
};

use gruve_wake::{AGAIN_AFTER, Around, Dropped, Phrase, listen_again};
use parakeet_rs::{ExecutionConfig, ParakeetUnified};

use crate::audio;

/// The listener keeps this much in memory.
const LONGEST: usize = 15 * 16_000;

/// The spotter notices a phrase at most this long after its sentence.
const LATE: usize = 2 * 16_000;

/// The recogniser, and the silence that it hears before each sentence.
pub struct Recogniser {
    parakeet: ParakeetUnified,
    lead_in: Vec<f32>,
}

pub fn load(folder: &str, lead_in_ms: &str) -> Recogniser {
    let threads = ExecutionConfig::new()
        .with_intra_threads(2)
        .with_inter_threads(1);
    let lead_in_ms: usize = lead_in_ms.parse().expect("a number of milliseconds");
    Recogniser {
        parakeet: ParakeetUnified::from_pretrained(folder, Some(threads)).expect("the recogniser"),
        lead_in: vec![0.0; lead_in_ms * 16],
    }
}

pub fn read_rows(path: &str) -> Vec<Vec<String>> {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split('\t').map(String::from).collect())
        .collect()
}

impl Recogniser {
    pub fn recognise(&mut self, samples: &[i16]) -> Option<String> {
        let samples = samples.iter().map(|sample| f32::from(*sample) / 32_768.0);
        let heard = self.lead_in.iter().copied().chain(samples).collect();
        let text = self.parakeet.transcribe_audio(heard, 16_000, 1);
        text.ok().map(|text| text.trim().to_string())
    }
}

/// What the second listen says of one hit.
pub struct Answers {
    pub first: Result<Around, Dropped>,
    pub last: Result<Around, Dropped>,
    /// Since the spotter noticed the phrase.
    pub after: Duration,
    /// Everything the recogniser heard.
    pub texts: Vec<String>,
}

/// Asks about the sound from `begin` on, and a second time as [`listen_again`] recommends.
pub fn ask(
    recogniser: &mut Recogniser,
    phrase: Phrase,
    samples: &[i16],
    begin: usize,
    noticed_at: usize,
) -> Answers {
    let begin = begin.max(noticed_at.saturating_sub(LONGEST));
    let mut texts = Vec::new();
    let mut ask_until = |end: usize, waited: Duration| {
        let started = Instant::now();
        let heard = &samples[begin..end.min(samples.len())];
        let answer = listen_again(phrase, heard, waited, |heard| {
            let text = recogniser.recognise(heard)?;
            texts.push(text.clone());
            Some(text)
        });
        (answer, waited + started.elapsed())
    };

    let (first, mut after) = ask_until(noticed_at, Duration::ZERO);
    let mut last = first.clone();
    if first == Err(Dropped::NotSaid) {
        let later = AGAIN_AFTER.as_millis() as usize * 16;
        (last, after) = ask_until(noticed_at + later, after.max(AGAIN_AFTER));
    }
    Answers {
        first,
        last,
        after,
        texts,
    }
}

pub fn find_phrase(name: &str) -> Phrase {
    match name {
        "Computer" => Phrase::Computer,
        _ => Phrase::NumberOne,
    }
}

/// The recogniser hears each sentence from `earlier_ms` before its beginning on, and is asked a
/// second time if needed. Prints the hit, the answer to the first and to the
/// last question, where the sentence begins, the silence before that in samples, how long after
/// noticing the answer came in ms, and everything the recogniser heard, with bars in between.
pub fn print(
    recogniser: &str,
    lead_in_ms: &str,
    earlier_ms: &str,
    path: &str,
    segments: &str,
    hits: &str,
) {
    let samples = audio::read(path);
    let earlier = earlier_ms
        .parse::<usize>()
        .expect("a number of milliseconds")
        * 16;
    let segments: Vec<(usize, usize)> = read_rows(segments)
        .iter()
        .map(|row| (row[0].parse().unwrap(), row[1].parse().unwrap()))
        .collect();
    let mut recogniser = load(recogniser, lead_in_ms);

    for hit in read_rows(hits) {
        let noticed_at: usize = hit[1].parse().unwrap();
        let index = segments.partition_point(|(begin, _)| *begin < noticed_at);
        let is_near = |end: usize| end + LATE > noticed_at;
        let (begin, end_before) = match index.checked_sub(1).map(|last| segments[last]) {
            Some((begin, end)) if is_near(end) => (
                begin,
                index.checked_sub(2).map_or(0, |last| segments[last].1),
            ),
            // The spotter heard a word where the detector heard no speech.
            last => (
                noticed_at.saturating_sub(LATE),
                last.map_or(0, |(_, end)| end),
            ),
        };

        let answers = ask(
            &mut recogniser,
            find_phrase(&hit[0]),
            &samples,
            begin.saturating_sub(earlier),
            noticed_at,
        );
        let name = |answer: &Result<Around, Dropped>| {
            if answer.is_ok() { "found" } else { "dropped" }
        };
        println!(
            "{}\t{noticed_at}\t{}\t{}\t{begin}\t{}\t{}\t{}",
            hit[0],
            name(&answers.first),
            name(&answers.last),
            begin.saturating_sub(end_before),
            answers.after.as_millis(),
            answers.texts.join(" | "),
        );
    }
}
