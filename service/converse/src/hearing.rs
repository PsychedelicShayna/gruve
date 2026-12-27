//! Makes the listener's events ready for the conversation, and knows what has to be recognised.
//!
//! The listener counts from the beginning whenever its program starts, takes GRUVE's own sounds for
//! speech, and does not know which utterance is being spoken.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use gruve_events::{Began, Cue, Envelope, Event, Problem, SegId, UttId, Witness};
use gruve_journal::SAMPLE_RATE;

use crate::own_sounds::{OwnSounds, Stretch, Verdict};
use crate::pc_sound::PcSound;
use crate::recordings::{Recordings, Saved};

const SAMPLES_PER_MS: u64 = SAMPLE_RATE as u64 / 1000;

/// How sure the listener must be that somebody speaks at this moment.
const SURELY_SPEECH: f32 = 0.6;

/// The listener tells that somebody speaks only when it is sure, and counts a moment before as part
/// of it: 20 ms of speech and 100 ms before that, 15 ms in which its last frame is heard, and one
/// block of the microphone, 32 ms. With real recordings it was 138 to 166 ms. Whatever began longer
/// ago than this has been told, as long as the blocks are not twice as long.
const NOTICED_AFTER: u64 = 200 * SAMPLES_PER_MS;

/// A piece of speech that may be one of GRUVE's own sounds. The conversation does not know of it
/// yet.
struct Waiting {
    seg: SegId,
    from: u64,
    /// The newest moment at which somebody surely spoke.
    spoken_until: u64,
    end: Option<End>,
    /// Its text can come before anybody can tell what it is.
    texts: Vec<Event>,
}

/// Where a piece of speech ends, and where the microphone was when somebody told so.
#[derive(Clone, Copy)]
struct End {
    to: u64,
    heard_until: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Whole,
    Piece(SegId),
}

/// Something that the conversation wants recognised.
struct Request {
    id: u64,
    utt: UttId,
    what: What,
    /// The event for which it was asked.
    cause: u64,
    /// Nothing once the recogniser has it.
    stretch: Option<Range<u64>>,
}

/// An event for the conversation, and the one that led to it.
pub type Caused = (Event, u64);

#[derive(Default)]
pub struct Hearing {
    /// Where the listener's program began to count.
    first_sample: u64,
    newest_sample: u64,
    /// The moment of sample 0 on the wall clock, as far as it is known. Events are only ever late,
    /// so the earliest estimate is the best.
    began_ms: Option<i64>,

    /// The conversation's number for each of the listener's. Without one it was GRUVE's own sound.
    numbers: HashMap<SegId, SegId>,
    last_number: u64,
    /// The piece that has not ended yet, by its number, and where it began.
    going_on: Option<(SegId, u64)>,
    /// The listener's number of the piece that a dictation cuts through. What comes before and after
    /// that are pieces of their own. The listener's text has the dictated words too, so it is never
    /// used. Theirs is recognised from the recording, which has silence there.
    split: Option<SegId>,
    /// The end of each piece of speech as an event of the conversation.
    ended_by: HashMap<SegId, u64>,
    /// The newest text of each piece.
    revisions: HashMap<SegId, u32>,
    /// The pieces whose text the conversation wants.
    asked: HashSet<SegId>,
    /// Those whose first text it has. The listener brings that one by itself.
    answered: HashSet<SegId>,

    pub own_sounds: OwnSounds,
    pub wake: Option<crate::wake::Wake>,
    pc_sound: PcSound,
    waiting: VecDeque<Waiting>,
    pub recordings: Recordings,
    /// What recordings lacked at their beginning, for the disk.
    earlier: Vec<(UttId, Vec<i16>)>,
    requests: Vec<Request>,
    last_request: u64,
}

impl Hearing {
    /// Goes on where the conversation was before a restart, so that nothing new has the place or the
    /// number of something old. `recordings` are the orders that can still be recognised again, and
    /// `find_owner` tells to which order a piece of speech belongs.
    pub fn restore(
        history: &[Envelope],
        mut recordings: HashMap<UttId, Saved>,
        find_owner: impl Fn(SegId) -> Option<UttId>,
    ) -> Hearing {
        let mut hearing = Hearing::default();
        for envelope in history {
            hearing.newest_sample = hearing.newest_sample.max(envelope.audio);
            match envelope.event {
                Event::UttBegan { utt, began, from } if began != Began::Typed => {
                    hearing.recordings.note_next(envelope.audio);
                    if let Some(saved) = recordings.remove(&utt) {
                        hearing.recordings.restore(utt, from, envelope.audio, saved);
                    }
                }
                Event::SpeechStart { seg, sample } => {
                    hearing.last_number = hearing.last_number.max(seg.0);
                    hearing.recordings.note_piece(seg, sample, find_owner(seg));
                }
                Event::SpeechEnd { seg, to, .. } => {
                    hearing.recordings.note_end(seg, to, envelope.audio);
                }
                Event::UttEnded { utt, .. } => {
                    hearing.recordings.note_ended(utt, envelope.audio);
                }
                Event::UttReopened { utt } => hearing.recordings.note_reopened(utt),
                // It can only come up twice if GRUVE died in between. Either way nobody tells any
                // more what was said before.
                Event::MicDown { .. } | Event::MicUp { .. } => hearing.recordings.stop(),
                Event::PcAudio { playing } => {
                    hearing.pc_sound.note(envelope.audio, Some(playing));
                }
                Event::TextSegment { seg, rev, .. } => {
                    let known = hearing.revisions.entry(seg).or_default();
                    *known = rev.max(*known);
                }
                _ => {}
            }
            let told_until = hearing.told_until();
            hearing.recordings.close_finished(told_until);
        }
        hearing.recordings.stop();
        hearing.pc_sound.note(hearing.newest_sample, None);
        hearing.first_sample = hearing.newest_sample;
        hearing.recordings.go_on_at(hearing.newest_sample);
        hearing
    }

    pub fn newest_sample(&self) -> u64 {
        self.newest_sample
    }

    /// The conversation knows of all speech that began before this sample.
    pub fn told_until(&self) -> u64 {
        let noticed = self.newest_sample.saturating_sub(NOTICED_AFTER);
        let held_back = self.waiting.iter().map(|it| it.from).min();
        held_back.map_or(noticed, |from| from.min(noticed))
    }

    /// The piece of speech that has not ended yet.
    pub fn find_going_on(&self) -> Option<SegId> {
        self.going_on.map(|(seg, _)| seg)
    }

    /// A new program of the listener counts from the beginning. Sound can be newer than the last thing
    /// that somebody told, and nothing new may have its place.
    pub fn begin_program(&mut self) {
        self.newest_sample = self.newest_sample.max(self.recordings.find_end());
        self.first_sample = self.newest_sample;
        self.began_ms = None;
        self.numbers.clear();
        self.going_on = None;
        self.split = None;
    }

    fn find_ms(&self, sample: u64) -> u64 {
        let began_ms = self.began_ms.unwrap_or_default();
        (began_ms + (sample / SAMPLES_PER_MS) as i64).max(0) as u64
    }

    fn note_time(&mut self, envelope: &Envelope) {
        self.newest_sample = self.newest_sample.max(self.first_sample + envelope.audio);
        let sample = self.first_sample + envelope.audio;
        let began_ms = envelope.mono_ms as i64 - (sample / SAMPLES_PER_MS) as i64;
        self.began_ms = Some(self.began_ms.map_or(began_ms, |known| known.min(began_ms)));
    }

    /// Returns what the conversation has to know now.
    pub fn follow(&mut self, envelope: &Envelope, now_ms: u64) -> Vec<Event> {
        // While the microphone is closed no samples are counted, but time goes on.
        if let Event::MicUp { .. } = envelope.event {
            self.began_ms = None;
        }
        self.note_time(envelope);

        let mut told = Vec::new();
        if let Some(wake) = &mut self.wake {
            if wake.idle(&envelope.event, self.first_sample, &self.recordings) {
                return told;
            }
            if let Some((phrase, onset)) = wake.confirm(&envelope.event, &self.recordings) {
                self.last_number += 1;
                told.push(Event::WakeHeard {
                    seg: SegId(self.last_number),
                    phrase,
                    onset,
                    before: Vec::new(),
                    after: Vec::new(),
                    quiet_ms: 0,
                    witness: self.pc_sound.judge(&(onset..self.newest_sample)),
                    closed: true,
                });
                return told;
            }
        }
        match &envelope.event {
            Event::SpeechStart { seg, sample } => {
                let from = self.first_sample + sample;
                if self.recordings.is_dictated(from) {
                    self.split = Some(*seg);
                    return told;
                }
                self.begin_piece(*seg, from);
                // The last word before a dictation can be noticed after that has begun.
                if let Some(dictated_from) = self.recordings.find_dictation() {
                    told.extend(self.cut_off(dictated_from));
                }
            }
            Event::SpeechLevel { seg, sample, prob } => {
                let sample = self.first_sample + sample;
                let is_rest = self.split == Some(*seg) && !self.numbers.contains_key(seg);
                if is_rest
                    && *prob >= SURELY_SPEECH
                    && let Some(from) = self.recordings.find_rest(sample)
                {
                    self.begin_piece(*seg, from);
                }
                let Some(seg) = self.numbers.get(seg).copied() else {
                    return told;
                };
                match self.waiting.iter_mut().find(|it| it.seg == seg) {
                    Some(waiting) if *prob >= SURELY_SPEECH => waiting.spoken_until = sample,
                    Some(_) => {}
                    None => told.push(Event::SpeechLevel {
                        seg,
                        sample,
                        prob: *prob,
                    }),
                }
            }
            Event::SpeechEnd { seg, from, to } => {
                let (from, to) = (self.first_sample + from, self.first_sample + to);
                // Without a number nobody waits for its text.
                let number = match self.split.take_if(|it| it == seg) {
                    Some(seg) => self.numbers.remove(&seg),
                    None => self.numbers.get(seg).copied(),
                };
                let Some(seg) = number else {
                    return told;
                };
                let heard_until = self.first_sample + envelope.audio;
                let begun = self.going_on.take_if(|(number, _)| *number == seg);
                let from = begun.map_or(from, |(_, from)| from);
                let to = to.max(from);
                told.extend(self.note_end(seg, from, End { to, heard_until }));
            }
            Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } => {
                let Some(seg) = self.numbers.get(seg).copied() else {
                    return told;
                };
                let text = self.renumber_text(&envelope.event, seg);
                match self.waiting.iter_mut().find(|it| it.seg == seg) {
                    Some(waiting) => waiting.texts.push(text),
                    None => told.push(self.add_witness(text)),
                }
            }
            Event::MicDown { .. } => {
                told.extend(self.release_all(now_ms));
                told.push(envelope.event.clone());
            }
            _ => {}
        }
        told.extend(self.settle(now_ms));
        told
    }

    pub fn note_pc_audio(&mut self, is_playing: bool) {
        self.pc_sound.note(self.newest_sample, Some(is_playing));
    }

    /// Who said this piece, if the silence of this PC tells it.
    fn find_witness(&self, seg: SegId) -> Witness {
        let stretch = self.recordings.find_piece(seg);
        stretch.map_or(Witness::Unknown, |it| self.pc_sound.judge(&it))
    }

    /// The listener only knows the microphone.
    fn add_witness(&self, mut event: Event) -> Event {
        if let Event::TextSegment { seg, witness, .. } = &mut event
            && *witness == Witness::Unknown
        {
            *witness = self.find_witness(*seg);
        }
        event
    }

    fn begin_piece(&mut self, theirs: SegId, from: u64) {
        self.last_number += 1;
        let seg = SegId(self.last_number);
        self.numbers.insert(theirs, seg);
        self.waiting.push_back(Waiting {
            seg,
            from,
            spoken_until: from,
            end: None,
            texts: Vec::new(),
        });
        self.going_on = Some((seg, from));
    }

    fn renumber_text(&mut self, event: &Event, number: SegId) -> Event {
        let mut event = event.clone();
        if let Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } = &mut event {
            *seg = number;
        }
        if let Event::TextSegment { rev, .. } = event {
            self.revisions.insert(number, rev);
        }
        event
    }

    /// Returns it for the conversation, if that knows of the piece.
    fn note_end(&mut self, seg: SegId, from: u64, end: End) -> Option<Event> {
        match self.waiting.iter_mut().find(|it| it.seg == seg) {
            Some(waiting) => {
                waiting.end = Some(end);
                None
            }
            None => Some(self.end_piece(seg, from, end)),
        }
    }

    fn end_piece(&mut self, seg: SegId, from: u64, end: End) -> Event {
        let End { to, heard_until } = end;
        self.recordings.note_end(seg, to, heard_until);
        Event::SpeechEnd { seg, from, to }
    }

    /// Ends the piece that goes on, because what follows is not for GRUVE. The listener does not
    /// notice that.
    fn cut_off(&mut self, heard_until: u64) -> Option<Event> {
        let (seg, from) = self.going_on.take()?;
        self.split = self.numbers.iter().find(|it| *it.1 == seg).map(|it| *it.0);
        self.numbers.retain(|_, number| *number != seg);
        let to = self.newest_sample.min(heard_until).max(from);
        self.note_end(seg, from, End { to, heard_until })
    }

    /// Somebody begins to dictate, maybe right behind their last word to GRUVE. Returns what the
    /// conversation has to know before that.
    pub fn begin_dictation(&mut self, now_ms: u64) -> Vec<Event> {
        if let Some(wake) = &mut self.wake {
            wake.forget();
        }
        let until = self.recordings.begin_dictation(self.newest_sample);
        let mut told: Vec<Event> = self.cut_off(until).into_iter().collect();
        told.extend(self.settle(now_ms));
        told
    }

    pub fn end_dictation(&mut self) {
        self.recordings.end_dictation(self.newest_sample);
    }

    fn judge(&self, waiting: &Waiting, now_ms: u64) -> Verdict {
        let stretch = Stretch {
            start_ms: self.find_ms(waiting.from),
            spoken_until_ms: self.find_ms(waiting.spoken_until),
            end_ms: waiting.end.map(|end| self.find_ms(end.to)),
        };
        self.own_sounds.judge(stretch, now_ms)
    }

    /// Returns the speech that turned out to be somebody's, and forgets what was GRUVE's own sound.
    pub fn settle(&mut self, now_ms: u64) -> Vec<Event> {
        self.decide(now_ms, false)
    }

    /// Nobody can wait any longer. In doubt it is speech.
    pub fn release_all(&mut self, now_ms: u64) -> Vec<Event> {
        self.decide(now_ms, true)
    }

    fn decide(&mut self, now_ms: u64, is_last_chance: bool) -> Vec<Event> {
        let mut told = Vec::new();
        while let Some(waiting) = self.waiting.pop_front() {
            match self.judge(&waiting, now_ms) {
                Verdict::Unclear if !is_last_chance => {
                    // Whatever began later has to wait too, so that the order stays.
                    self.waiting.push_front(waiting);
                    break;
                }
                Verdict::OwnSound => {
                    let to = waiting.end.map_or(self.newest_sample, |end| end.to);
                    self.recordings.note_own_sound(waiting.from..to);
                    self.numbers.retain(|_, number| *number != waiting.seg);
                }
                _ => {
                    let Waiting { seg, from, end, .. } = waiting;
                    self.earlier.extend(self.recordings.note_start(seg, from));
                    told.push(Event::SpeechStart { seg, sample: from });
                    told.extend(end.map(|end| self.end_piece(seg, from, end)));
                    let texts = waiting.texts.into_iter();
                    told.extend(texts.map(|text| self.add_witness(text)));
                }
            }
        }
        told
    }

    /// The event of the conversation that led to this one.
    pub fn find_cause(&self, event: &Event) -> Option<u64> {
        match event {
            Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } => {
                self.ended_by.get(seg).copied()
            }
            _ => None,
        }
    }

    pub fn note_told(&mut self, event: &Event, seq: u64) {
        match event {
            Event::SpeechEnd { seg, .. } => {
                self.ended_by.insert(*seg, seq);
            }
            Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } => {
                self.answered.insert(*seg);
            }
            _ => {}
        }
    }

    /// Returns what the microphone heard that is new, and the utterances that it is recorded for.
    pub fn add_samples(&mut self, from: u64, samples: &[i16]) -> (Vec<UttId>, Vec<i16>) {
        let from = self.first_sample + from;
        self.newest_sample = self.newest_sample.max(from + samples.len() as u64);
        let new = self.recordings.add(from, samples);
        self.recordings.close_finished(self.told_until());
        new
    }

    /// What some recordings turned out to lack before their first sample.
    pub fn take_earlier(&mut self) -> Vec<(UttId, Vec<i16>)> {
        std::mem::take(&mut self.earlier)
    }

    fn ask(&mut self, utt: UttId, what: What, stretch: Range<u64>, cause: u64) {
        self.last_request += 1;
        self.requests.push(Request {
            id: self.last_request,
            utt,
            what,
            cause,
            stretch: Some(stretch),
        });
    }

    fn answer(&mut self, request: &Request, text: Option<String>) -> Caused {
        let problem = Problem::Recognition;
        let utt = request.utt;
        let event = match (request.what, text) {
            (What::Whole, Some(text)) => Event::TextWhole { utt, text },
            (What::Whole, None) => Event::TextWholeFailed { utt, problem },
            (What::Piece(seg), Some(text)) => {
                let witness = self.find_witness(seg);
                let rev = self.revisions.entry(seg).or_default();
                *rev += 1;
                Event::TextSegment {
                    seg,
                    rev: *rev,
                    text,
                    last: true,
                    witness,
                }
            }
            (What::Piece(seg), None) => Event::TextFailed { seg, problem },
        };
        (event, request.cause)
    }

    /// The conversation wants the text of this piece. The listener brings the first one by itself.
    pub fn ask_piece(&mut self, utt: UttId, seg: SegId, cause: u64) -> Option<Caused> {
        self.recordings.note_owner(seg, utt);
        let is_first = self.asked.insert(seg) && !self.answered.contains(&seg);
        if is_first && self.numbers.values().any(|number| *number == seg) {
            return None;
        }
        let Some(stretch) = self.recordings.find_piece(seg) else {
            let problem = Problem::Recognition;
            return Some((Event::TextFailed { seg, problem }, cause));
        };
        self.ask(utt, What::Piece(seg), stretch, cause);
        None
    }

    /// The conversation wants the text of everything said so far. An earlier request for less is
    /// given up, so that the recogniser does not fall behind. Returns the numbers of such requests,
    /// and what the conversation has to know at once: it waits for every answer.
    pub fn ask_whole(&mut self, utt: UttId, cause: u64) -> (Vec<u64>, Vec<Caused>) {
        let is_outdated = |request: &mut Request| request.utt == utt && request.what == What::Whole;
        let outdated: Vec<Request> = self.requests.extract_if(.., is_outdated).collect();
        let mut told: Vec<Caused> = outdated
            .iter()
            .map(|request| self.answer(request, None))
            .collect();

        match self.recordings.find_speech(utt) {
            Some(stretch) => self.ask(utt, What::Whole, stretch, cause),
            None => {
                let problem = Problem::Recognition;
                told.push((Event::TextWholeFailed { utt, problem }, cause));
            }
        }
        (outdated.iter().map(|request| request.id).collect(), told)
    }

    /// The requests whose sound is complete, each with its samples. One without any is answered.
    pub fn take_ready(&mut self) -> (Vec<(u64, Vec<i16>)>, Vec<Caused>) {
        let mut ready = Vec::new();
        let mut empty = Vec::new();
        for request in &mut self.requests {
            let is_there = |it: &mut Range<u64>| self.recordings.is_there(request.utt, it);
            if let Some(stretch) = request.stretch.take_if(is_there) {
                match self.recordings.copy(request.utt, &stretch) {
                    Some(samples) => ready.push((request.id, samples)),
                    None => empty.push(request.id),
                }
            }
        }
        let told = empty
            .into_iter()
            .filter_map(|id| self.note_answer(id, None));
        (ready, told.collect())
    }

    /// Nothing if nobody waits for this answer any more.
    pub fn note_answer(&mut self, id: u64, text: Option<String>) -> Option<Caused> {
        let place = self.requests.iter().position(|request| request.id == id)?;
        let request = self.requests.remove(place);
        Some(self.answer(&request, text))
    }

    /// The listener's program is gone, and with it every answer that it still owes.
    pub fn lose_program(&mut self) -> Vec<Caused> {
        let requests = std::mem::take(&mut self.requests);
        let mut failed: Vec<Caused> = requests
            .iter()
            .map(|request| self.answer(request, None))
            .collect();

        let problem = Problem::Recognition;
        let mut owed: Vec<SegId> = self.numbers.drain().map(|(_, seg)| seg).collect();
        owed.retain(|seg| self.asked.contains(seg) && !self.answered.contains(seg));
        owed.sort();
        failed.extend(owed.into_iter().filter_map(|seg| {
            let cause = self.ended_by.get(&seg)?;
            Some((Event::TextFailed { seg, problem }, *cause))
        }));
        failed
    }

    /// The utterance needs its recording no more. Returns the numbers of requests that are useless
    /// now.
    pub fn forget(&mut self, utt: UttId) -> Vec<u64> {
        self.recordings.forget(utt);
        let waiting: HashSet<SegId> = self.waiting.iter().map(|it| it.seg).collect();
        let is_known = |seg: &SegId| waiting.contains(seg) || self.recordings.has_piece(*seg);
        self.numbers.retain(|_, seg| is_known(seg));
        self.ended_by.retain(|seg, _| is_known(seg));
        self.revisions.retain(|seg, _| is_known(seg));
        self.asked.retain(is_known);
        self.answered.retain(is_known);
        self.requests
            .extract_if(.., |request| request.utt == utt)
            .map(|request| request.id)
            .collect()
    }

    pub fn note_cue_heard(&mut self, cue: Cue, asked_by: u64, start_ms: u64, end_ms: u64) {
        self.own_sounds.note_heard(cue, asked_by, start_ms, end_ms);
    }
}

#[cfg(test)]
mod tests {
    use gruve_events::{Ending, VERSION};

    use super::*;

    const UTT: UttId = UttId(1);

    /// An event of a program that began at second 100 and counts samples since then.
    fn at(ms: u64, event: Event) -> Envelope {
        Envelope {
            v: VERSION,
            seq: 1,
            mono_ms: 100_000 + ms,
            audio: ms * SAMPLES_PER_MS,
            cause: None,
            event,
        }
    }

    fn start(ms: u64, seg: u64) -> Envelope {
        let sample = ms * SAMPLES_PER_MS;
        let seg = SegId(seg);
        at(ms, Event::SpeechStart { seg, sample })
    }

    fn end(from_ms: u64, to_ms: u64, seg: u64) -> Envelope {
        let ended = Event::SpeechEnd {
            seg: SegId(seg),
            from: from_ms * SAMPLES_PER_MS,
            to: to_ms * SAMPLES_PER_MS,
        };
        at(to_ms + 750, ended)
    }

    fn text(ms: u64, seg: u64) -> Envelope {
        let text = Event::TextSegment {
            seg: SegId(seg),
            rev: 1,
            text: "Hello.".to_owned(),
            last: true,
            witness: Witness::Unknown,
        };
        at(ms, text)
    }

    /// Follows them, each at its own time, and numbers what the conversation is told.
    fn follow(hearing: &mut Hearing, heard: &[Envelope]) -> Vec<Event> {
        let mut told = Vec::new();
        for envelope in heard {
            told.extend(hearing.follow(envelope, envelope.mono_ms));
        }
        for (place, event) in told.iter().enumerate() {
            hearing.note_told(event, place as u64 + 1);
        }
        told
    }

    fn list_segments(events: &[Event]) -> Vec<u64> {
        let find = |event: &Event| match event {
            Event::SpeechStart { seg, .. }
            | Event::SpeechEnd { seg, .. }
            | Event::TextSegment { seg, .. }
            | Event::TextFailed { seg, .. } => Some(seg.0),
            _ => None,
        };
        events.iter().filter_map(find).collect()
    }

    #[test]
    fn numbers_go_on_when_a_program_begins_again() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        let spoken = [start(1_000, 1), end(1_000, 2_000, 1), text(3_000, 1)];
        assert_eq!(list_segments(&follow(&mut hearing, &spoken)), [1, 1, 1]);
        hearing.lose_program();

        hearing.begin_program();
        let told = follow(&mut hearing, &spoken);
        assert_eq!(list_segments(&told), [2, 2, 2]);
        let sample = 4_000 * SAMPLES_PER_MS;
        let seg = SegId(2);
        assert_eq!(told[0], Event::SpeechStart { seg, sample });
    }

    #[test]
    fn a_sound_of_gruve_is_never_told() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        hearing.note_cue_heard(Cue::Listening, 1, 101_000, 101_300);
        let sound = [start(1_020, 1), end(1_020, 1_310, 1), text(2_400, 1)];
        assert_eq!(follow(&mut hearing, &sound), []);
        let spoken = [start(5_000, 2), end(5_000, 6_000, 2), text(7_000, 2)];
        assert_eq!(list_segments(&follow(&mut hearing, &spoken)), [2, 2, 2]);
    }

    #[test]
    fn what_may_be_a_sound_of_gruve_holds_back_what_is_told() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        let second = 1_000 * SAMPLES_PER_MS;
        hearing.add_samples(0, &vec![0; second as usize]);
        assert_eq!(hearing.told_until(), second - NOTICED_AFTER);

        // Nobody knows yet when this sound will be heard.
        hearing.own_sounds.ask(Cue::Listening, 1, 101_000);
        assert_eq!(follow(&mut hearing, &[start(1_020, 1)]), []);
        hearing.add_samples(second, &vec![0; second as usize]);
        assert_eq!(hearing.told_until(), 1_020 * SAMPLES_PER_MS);

        hearing.own_sounds.end(Cue::Listening, 1);
        assert_eq!(list_segments(&hearing.settle(102_000)), [1]);
        assert_eq!(hearing.told_until(), 2 * second - NOTICED_AFTER);
    }

    fn list_witnesses(events: &[Event]) -> Vec<Witness> {
        let find = |event: &Event| match event {
            Event::TextSegment { witness, .. } => Some(*witness),
            _ => None,
        };
        events.iter().filter_map(find).collect()
    }

    #[test]
    fn a_text_that_was_held_back_has_its_witness_too() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        hearing.note_pc_audio(false);
        hearing.own_sounds.ask(Cue::Listening, 1, 101_000);
        let spoken = [start(1_020, 1), end(1_020, 1_800, 1), text(2_900, 1)];
        assert_eq!(follow(&mut hearing, &spoken), []);
        hearing.own_sounds.end(Cue::Listening, 1);
        let told = hearing.settle(103_000);
        assert_eq!(list_witnesses(&told), [Witness::Clear]);
    }

    #[test]
    fn silence_before_a_restart_says_nothing_about_later_words() {
        let history = [at(0, Event::PcAudio { playing: false })];
        let mut hearing = Hearing::restore(&history, HashMap::new(), |_| None);
        hearing.begin_program();
        let spoken = |ms: u64, seg: u64| {
            [
                start(ms, seg),
                end(ms, ms + 900, seg),
                text(ms + 2_000, seg),
            ]
        };
        let told = follow(&mut hearing, &spoken(1_000, 1));
        assert_eq!(list_witnesses(&told), [Witness::Unknown]);
        hearing.note_pc_audio(false);
        let told = follow(&mut hearing, &spoken(5_000, 2));
        assert_eq!(list_witnesses(&told), [Witness::Clear]);
    }

    #[test]
    fn a_program_that_ends_owes_nothing_any_more() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        let spoken = [start(1_000, 1), end(1_000, 2_000, 1)];
        let told = follow(&mut hearing, &spoken);
        assert_eq!(list_segments(&told), [1, 1]);
        // The listener brings this text by itself.
        assert!(hearing.ask_piece(UTT, SegId(1), 2).is_none());

        let failed = hearing.lose_program();
        let problem = Problem::Recognition;
        let seg = SegId(1);
        assert_eq!(failed, [(Event::TextFailed { seg, problem }, 2)]);
        assert!(hearing.lose_program().is_empty());
    }

    #[test]
    fn two_recordings_from_before_a_restart_share_no_words() {
        let second = u64::from(SAMPLE_RATE);
        let begin = |utt: u64, ms: u64| {
            let (utt, began, from) = (UttId(utt), Began::Key, ms * SAMPLES_PER_MS);
            at(ms, Event::UttBegan { utt, began, from })
        };
        let finish = |utt: u64, ms: u64| {
            let (utt, ending) = (UttId(utt), Ending::Key);
            at(ms, Event::UttEnded { utt, ending })
        };
        let mic_down = || Event::MicDown {
            why: Problem::NoMicrophone,
        };
        let speech = [end(4_500, 6_000, 2), text(6_800, 2)];
        let spoken = [begin(1, 0), start(1_000, 1), end(1_000, 2_000, 1)];
        let next = [finish(1, 4_400), start(4_500, 2), begin(2, 5_000)];
        let spoken = [&spoken[..], &next, &speech].concat();
        let silent = [begin(1, 0), finish(1, 4_400), begin(2, 5_000)];
        let lost = [&spoken[..4], &[at(4_410, mic_down())], &spoken[4..]].concat();
        let find_speech = |history: &[Envelope]| {
            let recordings = (1..=2).map(|utt| {
                let samples = vec![500; 8 * second as usize];
                (
                    UttId(utt),
                    Saved {
                        samples,
                        earlier: 0,
                    },
                )
            });
            let hearing = Hearing::restore(history, recordings.collect(), |seg| Some(UttId(seg.0)));
            hearing.recordings.find_speech(UTT).unwrap()
        };

        assert_eq!(find_speech(&spoken), second..2 * second + 12_000);
        assert_eq!(find_speech(&silent), 0..4_500 * SAMPLES_PER_MS);
        // Without the microphone, nobody could tell of the last words.
        assert_eq!(find_speech(&lost), second..4_500 * SAMPLES_PER_MS);
        // Nobody told when the last word was over, but the next recording has begun.
        let endless = [
            begin(1, 0),
            start(4_500, 1),
            at(4_600, mic_down()),
            begin(2, 5_000),
        ];
        assert_eq!(find_speech(&endless), 4_500 * SAMPLES_PER_MS..5 * second);
        // GRUVE died before the key was pressed again, and the recording goes on until then.
        assert_eq!(find_speech(&spoken[..3]), second..8 * second);
    }

    #[test]
    fn what_was_over_before_the_key_stays_out_after_a_restart() {
        let began = Event::UttBegan {
            utt: UTT,
            began: Began::Key,
            from: 3_000 * SAMPLES_PER_MS,
        };
        // Somebody presses the key right behind a remark. Its end is told only later, and until then
        // it seemed to be the beginning of the order.
        let history = [
            start(3_000, 1),
            at(4_000, began),
            end(3_000, 3_900, 1),
            start(5_000, 2),
            end(5_000, 6_000, 2),
        ];
        let saved = Saved {
            samples: vec![500; 5_000 * SAMPLES_PER_MS as usize],
            earlier: 0,
        };
        let hearing = Hearing::restore(&history, [(UTT, saved)].into(), |_| Some(UTT));
        let speech = hearing.recordings.find_speech(UTT).unwrap();
        assert_eq!(speech.start, 5_000 * SAMPLES_PER_MS);
    }

    #[test]
    fn a_text_that_was_told_before_anybody_asked_is_recognised_again() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        hearing.add_samples(0, &[500; 4_000 * SAMPLES_PER_MS as usize]);
        let spoken = [start(1_000, 1), end(1_000, 2_000, 1), text(3_000, 1)];
        follow(&mut hearing, &spoken);

        hearing
            .recordings
            .begin(UTT, 1_000 * SAMPLES_PER_MS, 4_000 * SAMPLES_PER_MS);
        assert!(hearing.ask_piece(UTT, SegId(1), 7).is_none());
        let (ready, failed) = hearing.take_ready();
        assert!(failed.is_empty());
        assert_eq!(ready.len(), 1);
        let (event, cause) = hearing.note_answer(ready[0].0, Some("Hi.".into())).unwrap();
        assert!(
            matches!(event, Event::TextSegment { rev: 2, .. }),
            "{event:?}"
        );
        assert_eq!(cause, 7);
    }

    #[test]
    fn nothing_is_remembered_of_orders_that_are_over() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        for place in 1..=20 {
            let begun = place * 60_000;
            let (utt, seg) = (UttId(place), SegId(place));
            hearing
                .recordings
                .begin(utt, begun * SAMPLES_PER_MS, begun * SAMPLES_PER_MS);
            let second = begun + 1_000;
            let spoken = [start(begun, place), end(begun, second, place)];
            follow(&mut hearing, &spoken);
            hearing.ask_piece(utt, seg, place);
            follow(&mut hearing, &[text(second + 900, place)]);
            hearing.add_samples((second + 1_000) * SAMPLES_PER_MS, &[0; 160]);
            hearing.forget(utt);
        }
        let remembered = [
            hearing.numbers.len(),
            hearing.ended_by.len(),
            hearing.revisions.len(),
            hearing.asked.len(),
            hearing.answered.len(),
        ];
        assert!(remembered.iter().all(|it| *it <= 1), "{remembered:?}");
    }

    #[test]
    fn a_newer_recording_replaces_the_request_for_an_older_one() {
        let mut hearing = Hearing::default();
        hearing.begin_program();
        hearing.add_samples(0, &[500; 16_000]);
        hearing.recordings.begin(UTT, 0, 0);
        assert_eq!(hearing.ask_whole(UTT, 5), (vec![], vec![]));
        let (ready, _) = hearing.take_ready();

        let (outdated, failed) = hearing.ask_whole(UTT, 9);
        assert_eq!(outdated, [ready[0].0]);
        let utt = UTT;
        let problem = Problem::Recognition;
        assert_eq!(failed, [(Event::TextWholeFailed { utt, problem }, 5)]);
        // Its answer comes too late.
        assert!(
            hearing
                .note_answer(ready[0].0, Some("Hi.".into()))
                .is_none()
        );
    }
}
