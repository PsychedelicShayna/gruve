//! An utterance while it is being spoken: what was heard so far, and when it is over.
//!
//! Silence is measured in samples from the end of the last words, so a slow recogniser never
//! looks like a pause, and a humming fan never looks like speech.

use std::cmp::Reverse;
use std::ops::Range;
use std::slice;
use std::time::Duration;

use gruve_events::{
    Began, Command, Cue, Effect, Ending, Event, KeptWhy, Problem, Rest, SegId, SegmentText, Stage,
    Timer, UttId, Witness,
};

use crate::Machine;
use crate::asks::NewestAsk;
use crate::ear::NewSpeech;
use crate::phrases::{
    Meaning, begins_command, count_beginnings, count_denials, cut_words, find_end_phrase,
    find_waiting_command, fits_into, has_content, has_other_number, has_word_of, is_command,
    is_denial, is_lead_in, is_unnamed, list_words, needs_every_answer, understand,
};
use crate::places::count_changes;
use crate::repeated::{Answer, Evidence, Piece};
use crate::utterance::Utterance;

/// The microphone's samples per millisecond.
pub(crate) const SAMPLES_PER_MS: u64 = 16;

/// Timers that end an utterance after a silence.
const SILENCES: [Timer; 4] = [
    Timer::EndPhrase,
    Timer::JudgePause,
    Timer::JudgeAgain,
    Timer::NoWords,
];

/// A sound that comes after every pause must not compete with the words.
const QUIETER_DB: i8 = -6;
const QUIETER_OVER_SPEECH_DB: i8 = -10;

/// More than three answers about each of five pieces.
const MOST_COMBINATIONS: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Heard {
    /// It still goes on, or its text has not come yet.
    Awaited,
    Words,
    /// A noise, or something that this PC said itself.
    Nothing,
    /// Something was said, and nobody knows what.
    Failed,
}

/// A final answer about one piece.
#[derive(Debug, PartialEq)]
struct Final {
    rev: u32,
    text: String,
    words: Vec<String>,
    witness: Witness,
}

/// If two answers claim to be equally old, the one with the greater doubt counts as the newer one.
fn measure_doubt(witness: Witness) -> u8 {
    match witness {
        Witness::Clear => 0,
        Witness::Unknown => 1,
        Witness::Echo => 2,
    }
}

impl Final {
    fn new(rev: u32, text: &str, witness: Witness) -> Final {
        Final {
            rev,
            text: text.to_owned(),
            words: list_words(text),
            witness,
        }
    }

    /// For the order in which the answers count, whenever they came.
    fn age(&self) -> (u32, u8, &str) {
        (self.rev, measure_doubt(self.witness), &self.text)
    }
}

/// When something was asked of the recogniser.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    /// The event for which it was asked.
    pub(crate) seq: u64,
    pub(crate) ms: u64,
    /// The newest sample then.
    pub(crate) sample: u64,
}

/// One stretch of speech between two pauses.
#[derive(Debug)]
struct Segment {
    seg: SegId,
    /// Its first sample.
    from: u64,
    /// Its last sample, once it has ended.
    to: Option<u64>,
    rev: Option<u32>,
    text: String,
    heard: Heard,
    /// The requests for its text that have no answer yet. A text can be known before, from an
    /// earlier one.
    awaited: Vec<Asked>,
    /// The microphone went away before it ended.
    is_cut: bool,
    /// The newest sample when nobody waited for its end any longer.
    given_up_at: Option<u64>,
    /// Who said it, once its text is final. Before that, only what speaks against the person.
    witness: Option<Witness>,
    /// This PC made sound meanwhile.
    is_over_sound: bool,
    /// Perhaps it belongs to an earlier recording.
    is_place_unclear: bool,
    /// Perhaps it is already meant for the dictation.
    may_be_dictated: bool,
    /// The question that was the newest one when it began.
    question: Option<NewestAsk>,
    /// The event with which it began.
    began_seq: u64,
    /// Every answer to an earlier request is about the recording without it.
    told_seq: u64,
    /// The last event that its words can be about.
    noticed_seq: u64,
    /// Every final answer it was given.
    finals: Vec<Final>,
    /// The newest draft that had a doubt that the person said it.
    doubt: Option<(u32, Witness)>,
    /// Its words were taken for the person's once, and a command began to wait anew for that.
    has_renewed_wait: bool,
}

/// How long nobody has said anything.
#[derive(Clone, Copy, Debug)]
struct Silence {
    so_far: Duration,
    /// The part of it in which surely nobody began to speak. Whoever did that a moment ago has not
    /// been noticed yet.
    certain: Duration,
}

impl Segment {
    /// Whether all of it was said by this sample, as far as anybody can know. If nobody ever told of its
    /// end, that was when GRUVE stopped waiting for it.
    fn was_over_by(&self, sample: u64) -> bool {
        self.to
            .or(self.given_up_at)
            .is_some_and(|end| end <= sample)
    }

    fn is_going_on(&self) -> bool {
        self.to.is_none() && !self.is_cut
    }

    fn is_echo(&self) -> bool {
        self.witness == Some(Witness::Echo)
    }

    /// Not only a draft says that this PC spoke. If the final text never came, somebody can still have
    /// said something there.
    fn is_known_echo(&self) -> bool {
        self.is_echo() && self.has_final_text()
    }

    /// Who said it in the eyes of the newest answer, or of a draft that is newer and has a doubt.
    fn find_newest_witness(&self) -> Option<Witness> {
        let newest = self
            .finals
            .iter()
            .max_by(|one, other| one.age().cmp(&other.age()));
        let newest = newest.map(|it| (it.rev, it.witness));
        let doubt = self
            .doubt
            .filter(|(rev, _)| newest.is_none_or(|it| it.0 < *rev));
        doubt.or(newest).map(|(_, witness)| witness)
    }

    fn is_newly_doubted(&self) -> bool {
        let newest = self.find_newest_witness();
        newest.is_some_and(|it| it != Witness::Clear)
    }

    /// Whether the person said it, and surely not this PC.
    fn is_surely_theirs(&self) -> bool {
        self.witness == Some(Witness::Clear) && !self.is_doubtful()
    }

    /// Whether this PC made a sound then. A recogniser that cannot tell who spoke is no sign of that.
    fn is_near_sound(&self) -> bool {
        self.is_over_sound || self.find_newest_witness() == Some(Witness::Echo)
    }

    /// Whether this PC may have said it.
    fn is_doubtful(&self) -> bool {
        self.is_over_sound
            || self.is_newly_doubted()
            || self.witness.is_some_and(|it| it != Witness::Clear)
    }

    /// Nobody waits any more for the answer to this request. Returns whether anybody did.
    fn note_answered(&mut self, asked: Option<u64>) -> bool {
        let before = self.awaited.len();
        self.awaited
            .retain(|it| asked.is_some_and(|asked| it.seq != asked));
        self.awaited.len() < before
    }

    fn has_final_text(&self) -> bool {
        matches!(self.heard, Heard::Words | Heard::Nothing)
    }

    fn note_final(&mut self, answer: Final) {
        if !self.finals.contains(&answer) {
            self.finals.push(answer);
        }
    }

    /// Before the text is final, the newest draft has it.
    fn note_draft(&mut self, rev: u32, text: &str, witness: Witness) {
        if witness != Witness::Clear {
            let doubts = self.doubt.into_iter().chain([(rev, witness)]);
            self.doubt = doubts.max_by_key(|(rev, witness)| (*rev, measure_doubt(*witness)));
        }
        if self.has_final_text() {
            // A draft of a second try is no better than what is known.
            return;
        }
        if self.rev.is_none_or(|known| known < rev) {
            self.rev = Some(rev);
            self.text = text.to_owned();
        }
        // The final text may never come. Then a doubt remains, and good news proves nothing.
        self.witness = self.doubt.map(|(_, witness)| witness);
    }

    /// Whether it has other words now. None if this answer changes nothing at all.
    fn note_answer(&mut self, answer: Final) -> Option<bool> {
        self.note_final(answer);
        let best = self.find_best()?;
        let has_words = best.witness != Witness::Echo && !best.words.is_empty();
        let (rev, text, witness) = (best.rev, best.text.clone(), best.witness);
        let is_known = self.has_final_text()
            && self.rev == Some(rev)
            && self.text == text
            && self.witness == Some(witness);
        if is_known {
            return None;
        }

        let is_new = self.heard != Heard::Words || self.text != text;
        self.rev = Some(rev);
        self.text = text;
        self.witness = Some(witness);
        self.heard = match has_words {
            true => Heard::Words,
            false => Heard::Nothing,
        };
        Some(has_words && is_new)
    }

    /// The answers that can have the text, oldest first. The answers can come in any order, so all of
    /// them decide: if one says that this PC spoke, no older one counts.
    fn list_counting(&self) -> Vec<&Final> {
        let mut finals: Vec<_> = self.finals.iter().collect();
        finals.sort_by(|one, other| one.age().cmp(&other.age()));
        let last_echo = finals.iter().rposition(|it| it.witness == Witness::Echo);
        finals.split_off(last_echo.map_or(0, |it| it + 1))
    }

    /// Everything that was ever taken for the person's words. For a proof, an answer that this PC spoke
    /// does not take back an earlier one.
    fn list_theirs(&self) -> Vec<&Final> {
        let finals = self.finals.iter();
        finals.filter(|it| it.witness != Witness::Echo).collect()
    }

    /// How often this command can have begun in this piece, by the answer that has it most often.
    fn count(&self, wanted: Command) -> usize {
        let answers = self.list_counting().into_iter();
        let counts = answers.map(|it| count_beginnings(&it.text, wanted));
        counts.max().unwrap_or_default()
    }

    /// The answer that has the text: the newest one that takes back no words that another one heard.
    fn find_best(&self) -> Option<&Final> {
        let counting = self.list_counting();
        let is_whole = |it: &&&Final| {
            let mut others = counting.iter();
            !others.any(|other| has_fewer_words(&it.words, &other.words))
        };
        let best = counting.iter().rfind(is_whole).copied();
        best.or_else(|| {
            self.finals
                .iter()
                .max_by(|one, other| one.age().cmp(&other.age()))
        })
    }
}

/// The text of the whole utterance, recognised in one pass. It is better than the segments.
#[derive(Debug, Default, PartialEq)]
pub(crate) enum Whole {
    #[default]
    Missing,
    /// The event for which it was asked. Every other answer is about a shorter utterance.
    Asked(u64),
    /// The event for which it was asked. All answers to that are among the passes.
    Text(u64),
}

/// One time that the whole recording was to be recognised.
#[derive(Debug)]
struct Request {
    asked: Asked,
    /// How many segments there were. An answer is about those.
    segments: usize,
    /// If somebody could have spoken without being told of, it is also about whatever began before
    /// this sample. Zero if everything was told.
    until: u64,
    is_answered: bool,
}

impl Request {
    /// Whoever is asked hears everything up to this moment, or up to that sample if it is later.
    fn find_end_of_sound(&self, until: u64) -> u64 {
        until.max(self.asked.sample)
    }
}

/// One answer to that. When more is said it is no longer the text, but it still tells whether a
/// piece has lost words.
#[derive(Debug)]
struct Pass {
    asked: u64,
    segments: usize,
    until: u64,
    /// The last sample that it can have heard.
    heard_until: u64,
    text: String,
    words: Vec<String>,
}

/// What a spoken "yes" is worth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Yes {
    /// It allows the step.
    Allows,
    /// It is surely a "yes", but GRUVE's name is missing, and this step needs it.
    LacksName,
    /// Something speaks against it, or nobody can tell whose words they are.
    IsDoubtful,
    /// It was not said for the question that is open.
    IsElsewhere,
}

/// One way to read a "yes" or "no" to the question that is open.
struct Reply {
    by_name: bool,
    /// Surely the person said it, and not this PC.
    is_theirs: bool,
}

/// The words that nobody had noticed yet when an utterance was kept, or when nobody waited for them any
/// more.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MissingEnd {
    /// Whoever was asked for the whole recording since this event has them.
    pub(crate) since_seq: u64,
    /// The last event with which these words can have begun.
    pub(crate) last_seq: u64,
    /// This PC made sound, so it can also have been that.
    pub(crate) is_over_sound: bool,
}

/// What only a spoken utterance has.
#[derive(Debug)]
pub(crate) struct Spoken {
    from: u64,
    /// The sample at which the key began it. Whoever was still speaking then means all of that.
    pressed: u64,
    /// The last one at which that can have been, because sound comes with a delay.
    pressed_latest: u64,
    /// The pieces in a later recording that began so close to the next press of the key that it can have
    /// been before that. If they have words, those can also be the end of this one.
    pub(crate) maybe_its_end: Vec<SegId>,
    /// The last sample at which the key can have ended it, because sound comes with a delay.
    pub(crate) ended_latest: u64,
    /// This PC made sound after it had ended. If it goes on after all, that is in it.
    is_sound_behind_it: bool,
    /// A later recording is gone, and had words that can have been its end.
    pub(crate) has_lost_end: bool,
    /// This PC made sound while it was recorded.
    pub(crate) is_over_sound: bool,
    segments: Vec<Segment>,
    requests: Vec<Request>,
    passes: Vec<Pass>,

    /// The words that the judge was asked about last.
    asked_about: Option<Vec<String>>,
    /// How sure the judge is that they are complete.
    complete: Option<f32>,
    /// It was asked about the same words a second time, after a longer silence.
    is_asked_again: bool,
    /// The key ended it, and no words have come since.
    is_ended_by_key: bool,
    /// Too long to be sent without asking.
    pub(crate) is_too_long: bool,

    pub(crate) whole: Whole,
    /// Why recognition failed last.
    pub(crate) problem: Problem,
    /// The command that the words mean, if it has to wait for missing answers, and since when they
    /// mean it. Each answer gets its time from then on, or from when it was asked if that was later.
    /// The first words of the person in a piece begin a new wait. A noise does not, and neither does
    /// an answer that changes nothing. They could make the wait last for ever.
    meaning: Option<(Command, u64)>,
    /// When the last of these answers is too late.
    pub(crate) waits_until_ms: Option<u64>,
    /// Nobody waits for the missing answers any more. Once something new is asked, they can still
    /// come together with that.
    has_given_up: bool,
    /// It was kept, and somebody wants it to be sent after all.
    pub(crate) is_sent_again: bool,
    /// It was kept before anybody could know whether there are more words at its end.
    pub(crate) missing_end: Option<MissingEnd>,
    /// The local recogniser has the last try.
    pub(crate) is_last_try: bool,
    /// All words are known, and the utterance has its final text.
    pub(crate) is_final: bool,
    /// That text.
    settled: String,
    /// The event for which cleaning up was asked, while that goes on.
    pub(crate) shaping: Option<u64>,
    /// It is the first order of a fresh conversation, which has not begun yet. Whatever was ordered
    /// after this event belongs there too.
    pub(crate) opens_fresh: Option<u64>,
}

impl Spoken {
    pub(crate) fn new(from: u64, pressed: u64, pressed_latest: u64) -> Spoken {
        Spoken {
            from,
            pressed,
            pressed_latest,
            maybe_its_end: Vec::new(),
            ended_latest: 0,
            is_sound_behind_it: false,
            has_lost_end: false,
            is_over_sound: false,
            segments: Vec::new(),
            requests: Vec::new(),
            passes: Vec::new(),
            asked_about: None,
            complete: None,
            is_asked_again: false,
            is_ended_by_key: false,
            is_too_long: false,
            whole: Whole::Missing,
            problem: Problem::Recognition,
            meaning: None,
            waits_until_ms: None,
            has_given_up: false,
            is_sent_again: false,
            missing_end: None,
            is_last_try: false,
            is_final: false,
            settled: String::new(),
            shaping: None,
            opens_fresh: None,
        }
    }

    /// It goes on, so whatever this PC played since then is in it.
    pub(crate) fn take_back_end(&mut self) {
        self.is_over_sound |= self.is_sound_behind_it;
    }

    /// Whether speech that lasted until then is no part of it.
    fn was_over_before(&self, to: u64) -> bool {
        to <= self.pressed
    }

    /// Whoever was asked for the whole recording has heard them too, so no answer to that counts.
    /// Returns whether anybody was asked.
    fn forget_early_words(&mut self, seg: SegId) -> bool {
        self.from = self.pressed;
        let Some(place) = self.segments.iter().position(|it| it.seg == seg) else {
            return false;
        };
        self.segments.remove(place);
        let known = self.requests.len();
        self.requests.retain(|it| it.segments <= place);
        self.passes.retain(|it| it.segments <= place);
        self.requests.len() < known
    }

    /// Whether nobody can tell on which side of the key that began it, or of a dictation, some words
    /// were.
    fn is_side_unclear(&self) -> bool {
        let mut pieces = self.segments.iter();
        // Without an end, it can have been over as soon as it had begun.
        let is_early = |it: &Segment| it.to.unwrap_or(it.from) <= self.pressed_latest;
        pieces.any(|it| it.heard != Heard::Nothing && (is_early(it) || it.may_be_dictated))
    }

    /// Whether this later recording has words that no piece tells the place of, and that can have been
    /// said before the key ended this one. As long as an answer about all of it is missing, it may.
    pub(crate) fn may_have_end_in(&self, later: &Spoken) -> bool {
        let is_awaited = later.requests.iter().any(|it| !it.is_answered);
        later.from < self.ended_latest && (is_awaited || later.is_piece_incomplete())
    }

    /// Whether words that nobody was told of in this later recording can be its end. They cannot if its
    /// own words were heard until behind its end.
    pub(crate) fn may_have_untold_words_in(&self, later: &Spoken) -> bool {
        later.from < self.ended_latest && self.known_until() < self.ended_latest
    }

    /// Whether some of its pieces are perhaps a part of an earlier one.
    pub(crate) fn has_pieces_of_another(&self) -> bool {
        self.segments.iter().any(|it| it.is_place_unclear)
    }

    /// Whether everybody who was asked has heard no words in this piece. Every word that anybody heard
    /// around it has to be in another piece, in the same order and as often. If one is not, it can be
    /// in this one.
    fn is_noise(&self, piece: &Segment) -> bool {
        let is_silent = piece.heard == Heard::Nothing && piece.awaited.is_empty();
        let mut theirs = piece.list_theirs().into_iter();
        let passes = self.passes.iter();
        let passes = passes.map(|it| (it, self.list_heard_by(it)));
        let is_about_it = |pieces: &[Segment]| pieces.iter().any(|it| it.seg == piece.seg);
        let passes: Vec<_> = passes.filter(|(_, pieces)| is_about_it(pieces)).collect();
        let is_explained = |(pass, pieces): &(&Pass, &[Segment])| {
            let mut known = list_final_words(pieces).into_iter();
            pass.words.iter().all(|word| known.any(|it| it == *word))
        };
        is_silent
            && theirs.all(|it| it.words.is_empty())
            && self.requests.iter().all(|it| it.is_answered)
            && !passes.is_empty()
            && passes.iter().all(is_explained)
    }

    /// Those of its pieces.
    pub(crate) fn list_noises(&self) -> Vec<SegId> {
        let noises = self.segments.iter().filter(|it| self.is_noise(it));
        noises.map(|it| it.seg).collect()
    }

    pub(crate) fn add_segment(&mut self, speech: NewSpeech) {
        self.segments.push(Segment {
            seg: speech.seg,
            from: speech.from,
            to: None,
            rev: None,
            text: String::new(),
            heard: Heard::Awaited,
            awaited: Vec::new(),
            is_cut: false,
            given_up_at: None,
            witness: None,
            is_over_sound: speech.is_over_sound,
            is_place_unclear: speech.is_place_unclear,
            may_be_dictated: speech.may_be_dictated,
            question: speech.asked,
            began_seq: speech.seq,
            told_seq: speech.told_seq,
            noticed_seq: speech.noticed_seq,
            finals: Vec::new(),
            doubt: None,
            has_renewed_wait: false,
        });
    }

    // After a restart

    /// If these words are no part of it, this returns the event with which GRUVE had learned of them.
    pub(crate) fn remember_end(&mut self, seg: SegId, to: u64) -> Option<u64> {
        let is_early = self.was_over_before(to);
        let segment = self.find_segment(seg)?;
        if !is_early {
            segment.to.get_or_insert(to);
            return None;
        }
        let told_seq = segment.told_seq;
        self.forget_early_words(seg);
        Some(told_seq)
    }

    pub(crate) fn remember_draft(&mut self, seg: SegId, rev: u32, text: &str, witness: Witness) {
        if let Some(segment) = self.find_segment(seg) {
            segment.note_draft(rev, text, witness);
        }
    }

    pub(crate) fn remember_text(&mut self, seg: SegId, rev: u32, text: &str, witness: Witness) {
        if let Some(segment) = self.find_segment(seg) {
            segment.note_answer(Final::new(rev, text, witness));
        }
    }

    /// Something was asked for at this event, and the whole recording always is. The journal only
    /// shows it by the answers, and nobody waits for more of them.
    pub(crate) fn remember_request(&mut self, asked: Asked, until: u64) {
        let seq = asked.seq;
        let place = self.requests.partition_point(|it| it.asked.seq < seq);
        if self
            .requests
            .get(place)
            .is_some_and(|it| it.asked.seq == seq)
        {
            return;
        }
        if place == self.requests.len() {
            self.whole = Whole::Missing;
        }
        let segments = self.segments.iter();
        let request = Request {
            asked,
            segments: segments.filter(|it| it.told_seq < seq).count(),
            until,
            is_answered: true,
        };
        self.requests.insert(place, request);
    }

    pub(crate) fn remember_whole(&mut self, asked: u64, text: &str, until: u64) {
        self.note_pass(asked, Some(text), until);
        if self.takes_whole(Some(asked)) && !list_words(text).is_empty() {
            self.whole = Whole::Text(asked);
        }
    }

    /// Nobody will tell when the last word was over.
    pub(crate) fn cut_off(&mut self, sample: u64) {
        self.stop_waiting_for_ends(sample);
        for segment in &mut self.segments {
            segment.is_cut |= segment.to.is_none();
        }
    }

    /// Whoever is asked from now on hears all of a piece whose end nobody has told.
    pub(crate) fn stop_waiting_for_ends(&mut self, sample: u64) {
        for segment in &mut self.segments {
            segment.given_up_at.get_or_insert(sample);
        }
    }

    /// Nobody knows whether anything else was said before GRUVE died. So only an answer about the
    /// whole recording can complete it, like after the microphone was lost.
    pub(crate) fn expect_unknown_words(&mut self, utt: UttId, is_over_sound: bool, sample: u64) {
        let began = self.segments.last().map_or(0, |it| it.began_seq);
        // No recogniser is ever asked about this piece, so its number only has to be unused.
        self.add_segment(NewSpeech {
            seg: SegId(u64::MAX - utt.0),
            seq: began,
            told_seq: self.segments.last().map_or(0, |it| it.told_seq),
            noticed_seq: self.segments.last().map_or(0, |it| it.noticed_seq),
            from: self.from,
            asked: None,
            is_over_sound,
            is_place_unclear: false,
            may_be_dictated: false,
        });
        if let Some(unknown) = self.segments.last_mut() {
            unknown.is_cut = true;
            unknown.given_up_at = Some(sample);
            unknown.heard = Heard::Failed;
        }
    }

    fn find_segment(&mut self, seg: SegId) -> Option<&mut Segment> {
        self.segments.iter_mut().find(|segment| segment.seg == seg)
    }

    fn any(&self, heard: Heard) -> bool {
        self.segments.iter().any(|segment| segment.heard == heard)
    }

    pub(crate) fn is_talking(&self) -> bool {
        self.segments.iter().any(Segment::is_going_on)
    }

    /// Whether the pieces are all known and are exactly this command.
    pub(crate) fn is_exactly(&self, wanted: Command) -> bool {
        !self.is_text_missing() && is_command(&self.join_text(), wanted)
    }

    /// The piece in which the words began that mean this. They can be spread over several, like
    /// "fresh" and "conversation". GRUVE's name before them and a "thank you" after them say nothing
    /// new.
    fn find_beginning<'a>(
        pieces: &[&'a Segment],
        is_meant: impl Fn(Meaning) -> bool,
    ) -> Option<&'a Segment> {
        let says_it = |pieces: &[&Segment]| {
            let texts: Vec<_> = pieces.iter().map(|it| it.text.as_str()).collect();
            is_meant(understand(&texts.join(" ")))
        };
        let end = (1..=pieces.len()).find(|end| says_it(&pieces[..*end]))?;
        let begin = (0..end).rfind(|begin| says_it(&pieces[*begin..end]))?;
        Some(pieces[begin])
    }

    fn list_pieces_with_words(&self) -> Vec<&Segment> {
        let pieces = self.segments.iter().filter(|it| it.heard == Heard::Words);
        pieces.collect()
    }

    /// The pieces that this PC did not say.
    fn list_theirs(&self) -> impl DoubleEndedIterator<Item = &Segment> {
        self.segments.iter().filter(|it| !it.is_known_echo())
    }

    /// The text of all pieces, and every other one that comes out if one piece is taken from another
    /// answer about it.
    fn list_readings(&self) -> Vec<String> {
        let read = |place: usize, instead: &str| {
            let texts = self
                .segments
                .iter()
                .enumerate()
                .map(|(at, it)| match at == place {
                    true => instead,
                    false if it.heard == Heard::Words => &it.text,
                    false => "",
                });
            let texts: Vec<_> = texts.filter(|it| !it.is_empty()).collect();
            texts.join(" ")
        };
        let others = self
            .segments
            .iter()
            .enumerate()
            .flat_map(|(place, segment)| {
                let answers = segment.list_counting().into_iter();
                let answers = answers.filter(|it| !it.words.is_empty());
                answers.map(move |it| read(place, &it.text))
            });
        [self.join_text()].into_iter().chain(others).collect()
    }

    /// Every text that comes out if each part of the recording is taken from any answer about it. An
    /// answer about the first few pieces can stand for all of them, without what this PC said. Only
    /// the answers that are wanted count. None if there are too many texts.
    fn list_combinations(
        &self,
        list_answers: impl Fn(&Segment) -> Vec<&Final>,
        wants: impl Fn(&str) -> bool,
        wants_pass: impl Fn(&Pass) -> bool,
    ) -> Option<Vec<String>> {
        let list_passes = |heard: usize| {
            let passes = self.passes.iter().filter(|it| wants_pass(it));
            let passes = passes.filter(move |it| self.list_heard_by(it).len() == heard);
            let passes = passes.map(|it| self.list_own_parts(it).join(" "));
            passes.filter(|it| wants(it))
        };
        let mut texts = vec![String::new()];
        texts.extend(list_passes(0));
        for (place, piece) in self.segments.iter().enumerate() {
            if piece.heard == Heard::Failed {
                texts.clear();
            }
            if piece.has_final_text() {
                let answers = list_answers(piece).into_iter();
                let answers = answers.filter(|it| wants(&it.text));
                let answers: Vec<_> = answers.collect();
                if texts.len() * (answers.len() + 1) > MOST_COMBINATIONS {
                    return None;
                }
                // Where the best answer has no words, an earlier one can have had some.
                let without = match piece.heard {
                    Heard::Nothing => texts.clone(),
                    _ => Vec::new(),
                };
                let add = |text: &String| {
                    let text = text.clone();
                    let longer = answers.iter().map(move |it| format!("{text} {}", it.text));
                    longer.collect::<Vec<_>>()
                };
                texts = texts.iter().flat_map(add).chain(without).collect();
            }

            texts.extend(list_passes(place + 1));
            texts.sort();
            texts.dedup();
        }
        Some(texts)
    }

    /// Whether GRUVE's name is in this "yes" however anybody heard it. The name stands for a proof
    /// that the person meant it, so one answer without it is enough to doubt that. Whoever is not
    /// believed can say it again.
    fn is_named_by_all(&self) -> bool {
        let is_named_yes = |text: &str| {
            let command = Command::Approve;
            understand(text)
                == Meaning::Command {
                    command,
                    by_name: true,
                }
        };
        let is_from_pc = |it: &Segment| {
            it.heard != Heard::Nothing && it.find_newest_witness() == Some(Witness::Echo)
        };
        // Nobody knows where the name was if a piece could not be recognised. So whatever was heard
        // needs it.
        let has_gap = self.segments.iter().any(|it| it.heard == Heard::Failed);
        let in_pieces = self.segments.iter().flat_map(Segment::list_theirs);
        let in_passes = self
            .passes
            .iter()
            .map(|it| self.list_own_parts(it).join(" "));
        let mut answers = in_pieces.map(|it| it.text.clone()).chain(in_passes);

        !self.segments.iter().any(is_from_pc)
            && !(has_gap && answers.any(|it| is_unnamed(&it)))
            && self
                .list_combinations(Segment::list_theirs, |_| true, |_| true)
                .is_some_and(|texts| {
                    // A try that heard nothing at all says nothing about the others.
                    let mut texts = texts.iter().filter(|it| !list_words(it).is_empty());
                    texts.all(|it| is_named_yes(it))
                })
    }

    /// Every way to read this text as this "yes" or "no" to the question that is open now. All of it
    /// has to be said while that question was the open one, GRUVE's name too. What follows does not
    /// matter.
    fn list_replies(&self, wanted: Command, text: &str, newest: Option<NewestAsk>) -> Vec<Reply> {
        let Some(ask) = newest else {
            return Vec::new();
        };
        let is_named_by_all = self.is_named_by_all();
        let read = |text: &str, pieces: &[&Segment]| match understand(text) {
            Meaning::Command { command, by_name }
                if command == wanted && pieces.iter().all(|it| it.question == Some(ask)) =>
            {
                Some(Reply {
                    by_name: by_name && is_named_by_all,
                    is_theirs: pieces.iter().all(|it| it.is_surely_theirs()),
                })
            }
            _ => None,
        };

        let pieces: Vec<_> = self.segments.iter().collect();
        if self.is_text_missing() || list_words(text) != list_words(&self.join_text()) {
            // Nobody can tell in which piece it was said. The missing end comes after all of them. But
            // if nothing was heard in any, it can also have been before the question. For a "yes",
            // GRUVE's name alone is nothing.
            let can_have_it = pieces.iter().any(|it| match it.heard {
                Heard::Nothing => false,
                Heard::Words => wanted != Command::Approve || has_content(&it.text),
                Heard::Awaited | Heard::Failed => true,
            });
            let reply = read(text, &pieces).filter(|_| can_have_it);
            return reply.into_iter().collect();
        }
        let mut said = String::new();
        let mut places = Vec::new();
        let mut replies = Vec::new();
        for piece in pieces.into_iter().filter(|it| it.heard == Heard::Words) {
            said.push_str(&piece.text);
            said.push(' ');
            places.push(piece);
            replies.extend(read(&said, &places));
        }
        replies
    }

    /// This is the only place that decides about a spoken "yes". Every doubt is looked at first, and
    /// nothing takes one back, neither GRUVE's name nor an answer that failed. Whoever is not believed
    /// can say it again. `is_end_unclear` tells that a word in a later recording can belong to it.
    fn weigh_yes(
        &self,
        text: &str,
        newest: Option<NewestAsk>,
        needs_name: bool,
        is_end_unclear: bool,
    ) -> Yes {
        let replies = self.list_replies(Command::Approve, text, newest);
        if replies.is_empty() {
            return Yes::IsElsewhere;
        }
        let is_doubtful = is_end_unclear
            || self.is_side_unclear()
            || self.is_yes_disputed(text)
            || !self.is_yes_complete(text);
        if is_doubtful {
            return Yes::IsDoubtful;
        }

        let is_named = replies.iter().any(|it| it.by_name);
        let is_theirs = replies.iter().any(|it| it.is_theirs);
        match needs_name {
            _ if is_named => Yes::Allows,
            false if is_theirs => Yes::Allows,
            true if is_unnamed(text) => Yes::LacksName,
            _ => Yes::IsDoubtful,
        }
    }

    /// Whether the person surely said all the words that make this a "yes". The pieces tell that if
    /// they are one by themselves. If only the whole recording is one, this PC must have been silent,
    /// and the pieces must have nothing but words of it, in their order: two times "go" is no "go
    /// ahead".
    fn is_yes_complete(&self, text: &str) -> bool {
        let known = self.join_text();
        if !self.is_text_missing() && is_command(&known, Command::Approve) {
            return true;
        }
        let words = list_words(text);
        let mut rest = words.iter();
        !self.is_over_sound
            && list_words(&known)
                .iter()
                .all(|it| rest.any(|word| word == it))
    }

    /// Whether any answer that the recogniser ever gave speaks against this "yes". It can be a part
    /// of it, like "go" of "go ahead".
    fn is_yes_disputed(&self, text: &str) -> bool {
        let yes = list_words(text);
        let is_part = |words: &[String]| yes.windows(words.len()).any(|part| part == words);
        let disputes = |answer: &str| match understand(answer) {
            Meaning::Command { command, .. } => command != Command::Approve,
            _ => has_other_number(answer) || has_content(answer) && !is_part(&list_words(answer)),
        };
        let mut in_pieces = self.segments.iter().flat_map(Segment::list_theirs);
        let mut in_passes = self.passes.iter().flat_map(|it| self.list_own_parts(it));
        in_pieces.any(|it| disputes(&it.text)) || in_passes.any(disputes)
    }

    /// Whoever records everything also records what this PC says. This is the answer without that, or
    /// all of it if it has other words for that, because then nobody can tell.
    fn list_own_parts<'a>(&self, pass: &'a Pass) -> Vec<&'a str> {
        self.cut_out_echo(pass).unwrap_or_else(|| vec![&pass.text])
    }

    /// What is left of an answer around the words that this PC said. None if they are not in it.
    fn cut_out_echo<'a>(&self, pass: &'a Pass) -> Option<Vec<&'a str>> {
        let mut parts = Vec::new();
        let mut begin = 0;
        let mut theirs = 0;
        for piece in self.list_heard_by(pass) {
            let words = list_final_words(slice::from_ref(piece));
            if !piece.is_echo() {
                theirs += words.len();
            } else if !words.is_empty() {
                let place = find_same_letters(&pass.words[begin..], &words.concat(), theirs)?;
                parts.push(cut_words(&pass.text, begin..begin + place.start));
                begin += place.end;
                theirs = 0;
            }
        }
        parts.push(cut_words(&pass.text, begin..pass.words.len()));
        Some(parts)
    }

    /// Whether nothing in this answer can be from this PC, apart from what is known to be. Behind
    /// that, more words than the pieces have are the person's if one of their pieces has none.
    fn is_from_person(&self, pass: &Pass) -> bool {
        let (echoes, theirs): (Vec<_>, Vec<_>) = self
            .list_heard_by(pass)
            .iter()
            .partition(|it| it.is_known_echo());
        let known: Vec<_> = theirs
            .iter()
            .map(|it| list_final_words(slice::from_ref(it)))
            .collect();
        let has_place = echoes.is_empty() || known.iter().any(Vec::is_empty);
        let can_have_more = has_place && !self.can_be_from_pc(&theirs);
        self.cut_out_echo(pass).is_some_and(|parts| {
            can_have_more || !is_more(&list_words(&parts.join(" ")), &known.concat())
        })
    }

    /// The last moment at which a missing answer about any part of the recording is still in time, if
    /// each has this long. None if that is over, or if none is missing.
    pub(crate) fn find_last_moment(&self, now_ms: u64, time: Duration) -> Option<u64> {
        if self.has_given_up {
            return None;
        }
        let of_pieces = self
            .segments
            .iter()
            .flat_map(|it| it.awaited.iter().copied());
        let of_passes = self.requests.iter().filter(|it| !it.is_answered);
        let asked = of_pieces.chain(of_passes.map(|it| it.asked));
        let since_ms = self.meaning.map_or(now_ms, |(_, since_ms)| since_ms);
        let last = asked.map(|it| it.ms.max(since_ms)).max()?;
        let until_ms = last + time.as_millis() as u64;
        (until_ms > now_ms).then_some(until_ms)
    }

    /// What the words mean by now, if that is a command that has to wait. While the person can still
    /// go on, the pieces tell it, and afterwards rather the whole recording. None if a piece has no
    /// text yet and nothing else tells it.
    fn read_meaning(&self, is_captured: bool) -> Option<Option<Command>> {
        let in_pieces = find_waiting_command(&self.join_text());
        let is_awaited = self.is_text_awaited();
        let is_gap = is_awaited || self.is_text_missing() || self.is_piece_incomplete();
        let pieces = (!is_gap).then_some(in_pieces);
        let whole = self.find_usable_whole().map(find_waiting_command);
        let meaning = match is_captured {
            true => pieces.or(whole),
            false => whole.or(pieces),
        };

        // What is still to come can be a noise, so the command stays. But that does not bring one
        // back that is gone from the words before it.
        let known = self.meaning.map(|(command, _)| command);
        let can_stay = is_awaited && in_pieces == known;
        meaning.or((!can_stay).then_some(None))
    }

    /// Returns whether they mean something else than before.
    fn note_meaning(&mut self, now_ms: u64, is_captured: bool) -> bool {
        let known = self.meaning.map(|(command, _)| command);
        let Some(command) = self.read_meaning(is_captured).filter(|it| *it != known) else {
            return false;
        };
        self.begin_wait_anew();
        self.meaning = command.map(|command| (command, now_ms));
        true
    }

    pub(crate) fn is_waiting_command(&self) -> bool {
        self.meaning.is_some()
    }

    /// Whatever is decided now is a new decision. The time of an earlier one is not taken from it.
    pub(crate) fn begin_wait_anew(&mut self) {
        self.meaning = None;
        self.has_given_up = false;
    }

    /// Whatever has no text by now gets none.
    pub(crate) fn give_up_awaited_text(&mut self, sample: u64) {
        for segment in &mut self.segments {
            if segment.heard == Heard::Awaited {
                segment.heard = Heard::Failed;
            }
        }
        self.stop_waiting_for_ends(sample);
    }

    /// The text is chosen without the missing answers. They can still speak against it.
    pub(crate) fn give_up_other_answers(&mut self) {
        self.has_given_up = true;
        if matches!(self.whole, Whole::Asked(_)) {
            self.whole = Whole::Missing;
        }
    }

    /// The answer that has this command more often than this, without what this PC said. It did
    /// not begin behind the pieces that the answer is about, so the one about the fewest counts.
    /// The command can go on behind them.
    fn find_pass_with_more(&self, wanted: Command, known: usize) -> Option<&Pass> {
        let passes = self.passes.iter().filter(|it| self.is_from_person(it));
        let passes = passes.map(|it| (self.list_own_parts(it).join(" "), it));
        let passes = passes.map(|(text, it)| (count_beginnings(&text, wanted), it));
        let with_more = passes.filter(|(count, _)| *count > known);
        let best =
            with_more.max_by_key(|(count, it)| (*count, Reverse(self.list_heard_by(it).len())));
        best.map(|(_, it)| it)
    }

    /// The first piece in which somebody can have begun the command when they said it for the last time.
    fn find_first_beginning_of(&self, command: Command) -> Option<&Segment> {
        let pieces: Vec<_> = self.list_theirs().collect();
        let heard = pieces.iter().map(|it| Piece {
            words: it.has_final_text().then(|| list_words(&it.text)),
            answers: it
                .list_counting()
                .iter()
                .map(|it| it.words.clone())
                .collect(),
        });
        let answers = self.passes.iter().map(|pass| {
            let before = self.list_heard_by(pass).iter();
            Answer {
                pieces: before.filter(|it| !it.is_known_echo()).count(),
                words: list_words(&self.list_own_parts(pass).join(" ")),
            }
        });
        let evidence = Evidence {
            command,
            pieces: &heard.collect::<Vec<_>>(),
            answers: &answers.collect::<Vec<_>>(),
        };
        evidence.find_piece().map(|it| pieces[it])
    }

    /// Whether any answer has a "don't", wherever it stands. The recogniser can have lost it in the
    /// final text, and then the person meant the opposite. That a later answer took them for this PC
    /// does not matter.
    pub(crate) fn is_denied(&self, command: Command) -> bool {
        let in_pieces = self.segments.iter().flat_map(|it| &it.finals);
        let in_pieces = in_pieces.filter(|it| it.witness != Witness::Echo);
        let in_pieces = in_pieces.map(|it| it.words.clone());
        let passes = self.passes.iter();
        let in_passes = passes.map(|it| list_words(&self.list_own_parts(it).join(" ")));
        let mut words = in_pieces.chain(in_passes).flatten();
        words.any(|it| is_denial(&it, command))
    }

    /// The events with which the command can have begun, the first and the last possible one.
    /// Whatever was ordered later is not meant by it. The command can come from any answer, so any
    /// answer about a piece can tell that it began there. If somebody says it again, the last time
    /// counts. If no piece tells, it can have been any of theirs, or the missing end.
    pub(crate) fn find_beginning_of(&self, command: Command) -> Option<(u64, u64)> {
        let counts = self.list_theirs().map(|it| (it.count(command), it));
        let begun: Vec<_> = counts.filter(|(count, _)| *count > 0).collect();
        let known = begun.iter().map(|(count, _)| count).sum();
        let said_more = self.find_pass_with_more(command, known).and_then(|it| {
            let mut pieces = self.list_heard_by(it).iter();
            pieces.rfind(|it| !it.is_known_echo())
        });

        let in_end = self.missing_end.filter(|end| {
            let mut passes = self.passes.iter().filter(|it| it.asked >= end.since_seq);
            passes.any(|it| count_beginnings(&self.list_own_parts(it).join(" "), command) > known)
        });
        let in_end = in_end.map(|it| it.last_seq);

        let first = self.find_first_beginning_of(command);
        let first = first.or(self.list_theirs().next());
        // Without a piece, it can have been at any time while GRUVE recorded.
        let first = first.map(|it| it.noticed_seq).or(in_end.map(|_| 0))?;
        // A piece can still have it later than such an answer.
        let ends = begun.last().map(|(_, it)| *it).into_iter().chain(said_more);
        let last = ends.max_by_key(|it| it.began_seq);
        let last = last.or(self.list_theirs().next_back());
        let last = last.map(|it| it.began_seq).max(in_end)?;
        Some((first, last))
    }

    /// The same for a fresh conversation whose first order follows at once. If no piece has the
    /// call, it began where the first words are, if they are a part of it, or else at the beginning:
    /// the order stands behind it, and all the other pieces can be that. So an order that was typed
    /// in between goes along, while it ends if nothing but the call was said.
    pub(crate) fn find_beginning_of_fresh(&self) -> Option<u64> {
        let fresh = Command::Fresh;
        let pieces = self.list_pieces_with_words();
        let place = Self::find_beginning(&pieces, |meaning| match meaning {
            Meaning::Command { command, .. } => command == fresh,
            Meaning::FreshThen(_) => true,
            Meaning::Order => false,
        });
        let place = place.or_else(|| {
            let mut pieces = self.segments.iter();
            let says_something = |it: &&Segment| it.heard == Heard::Words && !is_lead_in(&it.text);
            let begins_it = |it: &&Segment| begins_command(&it.text, fresh);
            let first = pieces.find(says_something);
            first.filter(begins_it).or(self.segments.first())
        });
        place.map(|it| it.began_seq)
    }

    /// The whole recording is being recognised.
    pub(crate) fn await_whole(&mut self, asked: Asked, until: u64) {
        self.requests.push(Request {
            asked,
            segments: self.segments.len(),
            until,
            is_answered: false,
        });
        self.whole = Whole::Asked(asked.seq);
        self.has_given_up = false;
    }

    /// Any answer is worth remembering, however late it is. A second one to the same request does not
    /// take back the first.
    /// Without a text the recognition failed. That is no silence, so it says nothing.
    /// It cannot be about what was said after the sample `until`.
    pub(crate) fn note_pass(&mut self, asked: u64, text: Option<&str>, until: u64) {
        let mut requests = self.requests.iter_mut();
        let Some(request) = requests.find(|it| it.asked.seq == asked) else {
            return;
        };
        request.is_answered = true;
        let (segments, until) = (request.segments, request.until.min(until));
        let heard_until = request.find_end_of_sound(until);
        let Some(text) = text.map(str::trim) else {
            return;
        };
        let is_known = |it: &Pass| it.asked == asked && it.text == text;
        if !self.passes.iter().any(is_known) {
            self.passes.push(Pass {
                asked,
                segments,
                until,
                heard_until,
                text: text.to_owned(),
                words: list_words(text),
            });
        }
    }

    /// Whether an answer to this request is the text of everything that was said. It can be, also
    /// after nobody waited for it any more, but not if somebody has begun to say more since.
    pub(crate) fn takes_whole(&self, asked: Option<u64>) -> bool {
        match self.whole {
            Whole::Asked(awaited) => asked == Some(awaited),
            Whole::Missing => self.requests.last().is_some_and(|it| {
                let heard_until = it.find_end_of_sound(it.until);
                let heard = self.count_heard(it.segments, it.until, heard_until);
                Some(it.asked.seq) == asked && heard == self.segments.len()
            }),
            Whole::Text(_) => false,
        }
    }

    /// Whether some answer is a "stop", about the whole recording or about its pieces. It is worth
    /// more than what the others say, unless they have more words.
    pub(crate) fn is_stop_in_any_answer(&self) -> bool {
        let command = Command::Stop;
        let can_count = |pass: &Pass| self.is_from_person(pass);
        let can_fit = |text: &str| !list_words(text).is_empty() && fits_into(text, command);
        let texts = self.list_combinations(Segment::list_counting, can_fit, can_count);
        // So many answers that could all be a part of it. In doubt, it was said.
        let is_said = || {
            let answers = self.segments.iter().flat_map(|it| it.list_counting());
            let passes = self.passes.iter().filter(|it| can_count(it));
            let mut texts = answers.map(|it| &it.text).chain(passes.map(|it| &it.text));
            texts.any(|it| has_word_of(it, command))
        };
        let is_in_any = texts.map_or_else(is_said, |texts| {
            let mut stops = texts.iter().filter(|it| is_stop(it));
            stops.any(|it| !self.lacks_words(it))
        });
        // Whoever only heard the pieces does not wait for more words.
        self.is_exactly(command) || is_in_any
    }

    /// Whether some answer has words that the pieces do not have.
    pub(crate) fn is_piece_incomplete(&self) -> bool {
        let mut passes = self.passes.iter();
        passes.any(|it| {
            // The words at the end can be in no piece.
            let has_end = self
                .missing_end
                .is_some_and(|end| it.asked >= end.since_seq);
            has_end && is_more(&it.words, &list_final_words(&self.segments))
                || has_more_words(&it.words, self.list_heard_by(it))
        })
    }

    /// What is known of the whole recording by now is not all of it.
    pub(crate) fn miss_end(&mut self, missing_end: MissingEnd) {
        self.missing_end = Some(missing_end);
        self.whole = Whole::Missing;
    }

    /// Whether the end is missing, and nobody has heard the whole recording since then.
    pub(crate) fn is_end_unheard(&self) -> bool {
        self.missing_end.is_some_and(|end| {
            let mut passes = self.passes.iter();
            !passes.any(|it| it.asked >= end.since_seq)
        })
    }

    /// The pieces that an answer is about.
    fn list_heard_by(&self, pass: &Pass) -> &[Segment] {
        self.split_after(pass).0
    }

    /// The pieces that an answer is about, and the later ones.
    fn split_after(&self, pass: &Pass) -> (&[Segment], &[Segment]) {
        self.segments
            .split_at(self.count_heard(pass.segments, pass.until, pass.heard_until))
    }

    /// How many pieces a request is about: so many that were known then, and those that nobody had
    /// told of although they began before this sample. Somebody who has only heard the beginning of a
    /// piece does not know its words. So a piece also has to be over where the sound ends.
    fn count_heard(&self, known: usize, until: u64, heard_until: u64) -> usize {
        let is_heard = |(place, it): &(usize, &Segment)| {
            let has_begun = *place < known || it.from < until;
            has_begun && it.was_over_by(heard_until)
        };
        let pieces = self.segments.iter().enumerate();
        pieces.take_while(is_heard).count()
    }

    /// The best text for everything that was said. None if words are known to be missing.
    pub(crate) fn choose_text(&self) -> Option<String> {
        let is_gap = self.is_text_missing() || self.is_piece_incomplete();
        let whole = self.find_usable_whole().map(str::to_owned);
        let pieces = || Some(self.join_text()).filter(|it| !is_gap && !self.lacks_denial(it));
        whole.or_else(pieces)
    }

    pub(crate) fn settle_on(&mut self, text: &str) {
        self.is_final = true;
        self.settled = text.to_owned();
    }

    /// Whether the final text would be chosen again, with everything that is known by now.
    pub(crate) fn does_text_hold(&self) -> bool {
        self.choose_text().as_ref() == Some(&self.settled)
            && !self.is_stop_in_any_answer()
            && !self.is_denied_elsewhere(&self.settled)
    }

    /// The text of the whole recording, if nothing speaks against it.
    pub(crate) fn find_usable_whole(&self) -> Option<&str> {
        // One that was asked for before the end was missing does not have it.
        let has_end = |it: &Pass| self.missing_end.is_none_or(|end| it.asked >= end.since_seq);
        let is_newest = |it: &&Pass| self.whole == Whole::Text(it.asked) && has_end(it);
        let passes = self.passes.iter().filter(is_newest);
        let usable = passes
            .filter(|it| self.is_usable(it))
            .map(|it| it.text.as_str());
        // If two answers to one request differ, it is always the same one, whichever came first.
        usable.max()
    }

    /// Whether this can be the text of everything. It must not bring back what this PC may have said,
    /// and it must not leave out what another answer had.
    fn is_usable(&self, pass: &Pass) -> bool {
        let text = pass.text.as_str();
        let is_echoed = self.segments.iter().any(Segment::is_echo);
        let words = list_words(text);
        let can_be_from_pc = match self.has_unfinished_words(pass) {
            true => {
                self.is_from_silence(&self.segments)
                    || self.segments.iter().any(Segment::is_near_sound)
            }
            false => self.can_be_from_pc(&self.segments.iter().collect::<Vec<_>>()),
        };
        let is_doubtful = has_more_words(&words, &self.segments) && can_be_from_pc;
        let is_end_over_sound = self.missing_end.is_some_and(|it| it.is_over_sound);
        let is_doubtful =
            is_doubtful || is_end_over_sound && is_more(&words, &list_final_words(&self.segments));
        !is_echoed && !is_doubtful && !self.lacks_words(text) && !self.lacks_denial(text)
    }

    /// Whether somebody was cut off in the middle, because GRUVE died or the microphone was lost, and
    /// this answer is about that too. Then the words that no piece has are theirs, unless this PC made
    /// a sound.
    fn has_unfinished_words(&self, pass: &Pass) -> bool {
        let mut pieces = self.list_heard_by(pass).iter();
        pieces.any(|it| it.is_cut && !it.has_final_text() && !it.is_doubtful())
    }

    /// Whether words that none of these pieces has can be from this PC. The pieces tell that. If none
    /// of them has more than GRUVE's name, nobody knows when they were said.
    fn can_be_from_pc(&self, pieces: &[&Segment]) -> bool {
        self.is_from_silence(pieces.iter().copied()) || pieces.iter().any(|it| it.is_doubtful())
    }

    /// Whether this PC made a sound while it was recorded, and none of these pieces has words.
    fn is_from_silence<'a>(&self, pieces: impl IntoIterator<Item = &'a Segment>) -> bool {
        let mut known = pieces.into_iter().map(slice::from_ref);
        let has_words = known.any(|it| has_content(&list_final_words(it).join(" ")));
        self.is_over_sound && !has_words
    }

    /// All words of the person by this answer, and by the pieces that came later. What this PC said is
    /// not among them.
    fn list_known_words(&self, pass: &Pass) -> Vec<String> {
        let (before, after) = self.split_after(pass);
        let heard = self.cut_out_echo(pass).map_or_else(
            || leave_out_as_many(&pass.words, before),
            |parts| list_words(&parts.join(" ")),
        );
        [heard, list_own_words(after)].concat()
    }

    /// The commands that wait for every answer look for a "don't" themselves, and then GRUVE says that
    /// it is not clear what was meant.
    fn lacks_denial(&self, text: &str) -> bool {
        find_waiting_command(text).is_none() && self.is_denied_elsewhere(text)
    }

    /// Whether another answer had a "don't" or "no" that this text does not have. "Do send it" has as
    /// many words as "don't send it", and means the opposite.
    pub(crate) fn is_denied_elsewhere(&self, text: &str) -> bool {
        let count = count_denials(&list_words(text));
        let readings = self.list_readings().into_iter();
        let mut readings = readings.map(|it| list_words(&it));
        let mut passes = self.passes.iter().map(|it| self.list_known_words(it));
        readings.any(|it| count_denials(&it) > count) || passes.any(|it| count_denials(&it) > count)
    }

    /// Whether this text leaves out what another answer had.
    fn lacks_words(&self, text: &str) -> bool {
        let words = list_words(text);
        let leaves_out = |pass: &Pass| {
            let before = self.list_heard_by(pass);
            has_more_words(&pass.words, before)
                && has_fewer_words(&words, &self.list_known_words(pass))
        };
        let mut readings = self.list_readings().into_iter();
        readings.any(|it| has_fewer_words(&words, &list_words(&it)))
            || self.passes.iter().any(leaves_out)
    }

    pub(crate) fn is_text_awaited(&self) -> bool {
        self.any(Heard::Awaited)
    }

    pub(crate) fn is_text_missing(&self) -> bool {
        self.any(Heard::Failed) || self.is_end_unheard()
    }

    pub(crate) fn join_text(&self) -> String {
        let texts: Vec<_> = self
            .segments
            .iter()
            .filter(|segment| segment.heard == Heard::Words)
            .map(|segment| segment.text.as_str())
            .collect();
        texts.join(" ")
    }

    /// What could not be recognised counts as words, so that nothing is thrown away.
    pub(crate) fn has_words(&self) -> bool {
        self.is_text_missing() || has_content(&self.join_text())
    }

    /// Whether nobody ever recognised all of a recording that somebody wants to be sent. Then it
    /// is not thrown away, although the pieces have no words.
    pub(crate) fn is_wanted_but_unheard(&self) -> bool {
        let mut passes = self.passes.iter();
        self.is_sent_again && !passes.any(|it| self.list_heard_by(it).len() == self.segments.len())
    }

    /// Whether the recording can still turn out to have words although the pieces have none. If nobody
    /// ever heard anything but this PC, it cannot.
    pub(crate) fn is_whole_awaited(&self) -> bool {
        let is_from_pc = |it: &Segment| it.is_echo() && it.list_theirs().is_empty();
        let is_only_pc = !self.segments.is_empty() && self.segments.iter().all(is_from_pc);
        matches!(self.whole, Whole::Asked(_)) && !self.has_words() && !is_only_pc
    }

    /// Up to this sample, everything that was said is in a piece.
    pub(crate) fn known_until(&self) -> u64 {
        let ends = self.segments.iter().filter_map(|it| it.to);
        ends.max().unwrap_or(self.from).max(self.from)
    }

    fn is_end_unknown(&self) -> bool {
        self.segments
            .iter()
            .rfind(|segment| segment.heard != Heard::Nothing)
            .is_some_and(|last| last.heard == Heard::Failed)
    }

    fn measure_silence(&self, now: u64) -> Duration {
        let words_ended = self
            .segments
            .iter()
            .filter(|segment| matches!(segment.heard, Heard::Words | Heard::Failed))
            .filter_map(|segment| segment.to)
            .max()
            .unwrap_or(self.from);
        Duration::from_millis(now.saturating_sub(words_ended) / SAMPLES_PER_MS)
    }

    /// Whether the judge knows the text, or almost the same words.
    pub(crate) fn is_judged(&self, text: &str, tolerance: f32) -> bool {
        self.asked_about
            .as_ref()
            .is_some_and(|known| differ(known, &list_words(text)) <= tolerance)
    }

    pub(crate) fn list_texts(&self) -> Vec<SegmentText> {
        // What this PC said itself is not part of the order.
        self.segments
            .iter()
            .filter(|segment| segment.heard != Heard::Nothing)
            .filter_map(|segment| {
                Some(SegmentText {
                    seg: segment.seg,
                    rev: segment.rev?,
                    text: segment.text.clone(),
                })
            })
            .collect()
    }

    /// The segments to recognise once more. One that never ended is only in the whole text.
    pub(crate) fn await_missing_text(&mut self, asked: Asked) -> Vec<SegId> {
        let mut missing = Vec::new();
        for segment in &mut self.segments {
            let is_missing = matches!(segment.heard, Heard::Awaited | Heard::Failed);
            if is_missing && segment.to.is_some() {
                segment.heard = Heard::Awaited;
                segment.awaited.push(asked);
                missing.push(segment.seg);
            }
        }
        missing
    }

    /// Those that have ended and still have no text.
    pub(crate) fn list_awaited(&self) -> Vec<SegId> {
        let segments = self.segments.iter();
        let awaited = segments.filter(|it| it.heard == Heard::Awaited && it.to.is_some());
        awaited.map(|segment| segment.seg).collect()
    }
}

/// The words of these pieces as far as they are known, also those that this PC said itself.
fn list_final_words(segments: &[Segment]) -> Vec<String> {
    let known = segments.iter().filter(|it| it.has_final_text());
    known.flat_map(|it| list_words(&it.text)).collect()
}

/// The words of these pieces that this PC did not say.
fn list_own_words(segments: &[Segment]) -> Vec<String> {
    let theirs = segments.iter().filter(|it| !it.is_echo());
    theirs
        .flat_map(|it| list_final_words(slice::from_ref(it)))
        .collect()
}

/// If an answer has other words for what this PC said, as many are left out at its end.
fn leave_out_as_many(words: &[String], segments: &[Segment]) -> Vec<String> {
    let echoes = segments.iter().filter(|it| it.is_echo());
    let echoes = echoes.map(|it| list_final_words(slice::from_ref(it)).len());
    let kept = words.len().saturating_sub(echoes.sum());
    words[..kept].to_vec()
}

/// The place with these letters that is the nearest to this one. "OK" can also be "O.K.", which is
/// two words.
fn find_same_letters(words: &[String], letters: &str, near: usize) -> Option<Range<usize>> {
    let find_end = |begin: &usize| {
        let mut rest = letters;
        let end = words[*begin..].iter().position(|word| {
            // Whatever does not fit leaves something that nothing can end.
            rest = rest.strip_prefix(word.as_str()).unwrap_or("\0");
            rest.is_empty()
        })?;
        Some(*begin..*begin + end + 1)
    };
    let places = (0..words.len()).filter_map(|begin| find_end(&begin));
    places.min_by_key(|place| place.start.abs_diff(near))
}

fn is_stop(text: &str) -> bool {
    let command = Command::Stop;
    matches!(understand(text), Meaning::Command { command: it, .. } if it == command)
}

/// "Cannot" has no fewer words than "can not".
fn has_fewer_words(words: &[String], others: &[String]) -> bool {
    words.len() < others.len() && words.concat() != others.concat()
}

/// Whether this answer about these pieces has more words than they have by themselves. GRUVE's name
/// alone is as good as nothing.
fn has_more_words(words: &[String], segments: &[Segment]) -> bool {
    let is_only_echo = !segments.is_empty() && segments.iter().all(Segment::is_echo);
    !is_only_echo && is_more(words, &list_final_words(segments))
}

fn is_more(words: &[String], known: &[String]) -> bool {
    let has_first_content = has_content(&words.join(" ")) && !has_content(&known.join(" "));
    has_fewer_words(known, words) || has_first_content
}

/// How many words would have to be changed, as a share of the longer text.
fn differ(one: &[String], other: &[String]) -> f32 {
    let changes = count_changes(one.iter(), other.iter());
    let longer = one.len().max(other.len()).max(1);
    changes[other.len()] as f32 / longer as f32
}

impl Machine {
    pub(crate) fn find_spoken(&mut self, utt: UttId) -> Option<&mut Spoken> {
        self.utterances.find_open(utt)?.spoken.as_mut()
    }

    /// This PC began to make sound. Words that are being said now may be its own.
    /// The key has just ended the `still_recorded` ones, but it can still be in their recordings.
    pub(crate) fn note_sound_over_speech(&mut self, still_recorded: &[UttId]) {
        for open in &mut self.utterances.open {
            if let Some(spoken) = &mut open.spoken {
                match open.stage {
                    Stage::Collecting => spoken.is_over_sound = true,
                    _ => spoken.is_sound_behind_it = true,
                }
            }
        }
        // A recording can be kept before its last word is over.
        let kept = self.utterances.kept.iter_mut().map(|it| &mut it.utterance);
        let all = self.utterances.open.iter_mut().chain(kept);
        let segments = all.filter_map(|it| it.spoken.as_mut());
        for segment in segments.flat_map(|it| &mut it.segments) {
            segment.is_over_sound |= segment.is_going_on();
        }
        for utt in still_recorded {
            if let Some(spoken) = self.utterances.find_unsent_speech(*utt) {
                spoken.is_over_sound = true;
            }
        }
    }

    /// The utterance with this piece, also if it is kept. The journal needs it as soon as the piece
    /// has begun, because GRUVE can die before its end.
    pub fn find_speaker_of(&self, seg: SegId) -> Option<UttId> {
        let has_segment = |spoken: &Spoken| spoken.segments.iter().any(|it| it.seg == seg);
        let kept = self.utterances.kept.iter().map(|kept| &kept.utterance);
        let mut all = self.utterances.open.iter().chain(kept);
        all.find(|it| it.spoken.as_ref().is_some_and(has_segment))
            .map(|it| it.utt)
    }

    /// `overheard` is speech that has already begun.
    pub(crate) fn begin_speech(&mut self, utt: UttId, began: Began, overheard: Option<NewSpeech>) {
        self.row("U1");
        let from = overheard.as_ref().map_or(self.sample, |it| it.from);
        let mut spoken = Spoken::new(from, self.sample, self.count_latest_sample());
        spoken.is_over_sound = self.is_over_sound();
        if let Some(speech) = overheard {
            spoken.add_segment(speech);
        }
        self.utterances.open.push(Utterance {
            stage: Stage::Collecting,
            spoken: Some(spoken),
            ..Utterance::new(utt, began, self.seq)
        });

        self.emit(Event::UttBegan { utt, began, from });
        self.act(Effect::KeepAudio { utt });
        self.limit_length(utt);
        self.consider_ending(utt);
    }

    /// The limits count from the first word, also after the utterance was opened again.
    pub(crate) fn limit_length(&mut self, utt: UttId) {
        let now = self.sample;
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        let length = Duration::from_millis(now.saturating_sub(spoken.from) / SAMPLES_PER_MS);
        let is_too_long = spoken.is_too_long;

        if !is_too_long {
            self.wait_for_silence(Timer::UttLong, self.limits.utt_long, length);
        }
        self.wait_for_silence(Timer::UttMax, self.limits.utt_max, length);
    }

    /// Starts the timer for what is left of the limit, unless it already runs.
    fn wait_for_silence(&mut self, timer: Timer, limit: Duration, passed: Duration) -> bool {
        let is_new = !self.timers.is_running(timer);
        if is_new {
            self.start_timer(timer, limit.saturating_sub(passed));
        }
        is_new
    }

    /// More is being said, so nothing that waits for silence counts.
    pub(crate) fn speech_goes_on(&mut self, utt: UttId, speech: NewSpeech) {
        self.row("U2");
        // They can also be the last words of an utterance before the one that is being spoken.
        if self.find_captured() == Some(utt) {
            for timer in SILENCES {
                self.clear_timer(timer);
            }
        }
        self.clear_timer(Timer::Whole(utt));
        self.cancel_question(utt);

        if let Some(spoken) = self.find_spoken(utt) {
            spoken.whole = Whole::Missing;
            spoken.add_segment(speech);
            if spoken.complete.is_none() {
                spoken.asked_about = None;
            }
        }
    }

    /// They were not over when the key was pressed, and nobody had noticed them yet.
    pub(crate) fn last_words_began(&mut self, utt: UttId, speech: NewSpeech) {
        self.speech_goes_on(utt, speech);
        self.start_timer(Timer::Settle(utt), self.limits.last_word);
    }

    pub(crate) fn segment_ended(&mut self, seg: SegId, to: u64) {
        let asked = self.ask_now();
        let Some(utt) = self.find_speaker_of(seg) else {
            return;
        };
        let until = self.find_untold_end(utt);
        let Some(spoken) = self.find_spoken(utt) else {
            return self.kept_segment_ended(utt, seg, to);
        };
        if spoken.was_over_before(to) {
            // Only now anybody tells that they were over before this began.
            let is_asked = spoken.forget_early_words(seg);
            return match self.find_captured() == Some(utt) {
                true => self.consider_ending(utt),
                false if is_asked && self.can_correct(utt) => {
                    self.settle_again(utt);
                    self.recognise_again(utt, false);
                }
                false => self.consider_settled(utt),
            };
        }
        if spoken.find_segment(seg).is_none_or(|it| it.to.is_some()) {
            return;
        }
        if self.can_correct(utt) {
            // Nobody waited for this end any longer. Now everything can be recognised once more.
            self.settle_again(utt);
        }
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        if let Some(segment) = spoken.find_segment(seg) {
            segment.to = Some(to);
            segment.awaited.push(asked);
            if segment.heard == Heard::Failed {
                // It had been given up. The new answer can still tell that this PC spoke.
                segment.heard = Heard::Awaited;
            }
        }
        spoken.await_whole(asked, until);

        self.row("U3");
        self.play_trimmed(Cue::Transcribing, QUIETER_DB);
        let local = false;
        self.act(Effect::TranscribeSegment { utt, seg, local });
        self.act(Effect::TranscribeWhole { utt, local });
        self.start_timer(Timer::Segment(seg), self.limits.segment);

        if self.find_captured() != Some(utt) {
            self.start_timer(Timer::Settle(utt), self.limits.settle);
        }
    }

    /// Nobody recognises it before the recording is sent again.
    fn kept_segment_ended(&mut self, utt: UttId, seg: SegId, to: u64) {
        let Some(spoken) = self.utterances.find_unsent_speech(utt) else {
            return;
        };
        if spoken.was_over_before(to) {
            spoken.forget_early_words(seg);
        } else if let Some(segment) = spoken.find_segment(seg).filter(|it| !it.is_cut) {
            segment.to = segment.to.or(Some(to));
        }
    }

    /// They belong to a kept recording, and it goes to the recogniser with them if it is sent again.
    pub(crate) fn kept_words_began(&mut self, utt: UttId, speech: NewSpeech) {
        if let Some(spoken) = self.utterances.find_unsent_speech(utt) {
            spoken.add_segment(speech);
        }
    }

    pub(crate) fn segment_recognised(
        &mut self,
        seg: SegId,
        rev: u32,
        text: &str,
        is_last: bool,
        witness: Witness,
    ) {
        let cause = self.cause;
        let Some(utt) = self.find_speaker_of(seg) else {
            return;
        };
        let is_kept = self.utterances.find_open(utt).is_none();
        let Some(spoken) = self.utterances.find_unsent_speech(utt) else {
            return;
        };
        let is_final = spoken.is_final;
        let Some(segment) = spoken.find_segment(seg) else {
            return;
        };
        if !is_last {
            segment.note_draft(rev, text, witness);
            if is_kept || is_final {
                self.check_final_text(utt);
            }
            return;
        }

        segment.note_answered(cause);
        let Some(is_new) = segment.note_answer(Final::new(rev, text, witness)) else {
            // It still counts as evidence, and somebody may have waited for it.
            return self.weigh_earlier_answer(utt);
        };
        let has_words = segment.heard == Heard::Words;
        let is_wait_renewed = has_words && !segment.has_renewed_wait;
        segment.has_renewed_wait |= has_words;
        let text = segment.text.clone();
        if is_kept || is_final {
            // It says nothing new to anybody, but it can show that the text is wrong, or when the
            // fresh conversation was asked for.
            if spoken.opens_fresh.is_some() {
                spoken.opens_fresh = spoken.opens_fresh.max(spoken.find_beginning_of_fresh());
            }
            return self.check_final_text(utt);
        }
        if has_words {
            spoken.is_ended_by_key = false;
        }
        let trim_db = match spoken.is_talking() {
            true => QUIETER_OVER_SPEECH_DB,
            false => QUIETER_DB,
        };

        self.clear_timer(Timer::Segment(seg));
        if is_wait_renewed {
            self.renew_wait(utt);
        }
        if !has_words {
            self.row("U5");
        } else if is_new {
            self.row("U4");
            if self.find_captured() == Some(utt) {
                self.play_trimmed(Cue::Transcribed, trim_db);
            }
            self.emit(Event::UttText { utt, seg, text });
        }
        self.text_changed(utt);
    }

    /// Every command gets its own time from the moment at which the words mean it. What is left of any
    /// time before that must not end it.
    pub(crate) fn note_meaning(&mut self, utt: UttId) {
        let (now_ms, is_captured) = (self.now_ms, self.find_captured() == Some(utt));
        let spoken = self.find_spoken(utt);
        if spoken.is_some_and(|it| it.note_meaning(now_ms, is_captured)) {
            self.clear_timer(Timer::Whole(utt));
        }
    }

    /// Whoever says something more wants every answer about that to count too.
    fn renew_wait(&mut self, utt: UttId) {
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.begin_wait_anew();
        }
        self.clear_timer(Timer::Whole(utt));
    }

    /// Nobody knows what was said there. Only the whole text can still tell.
    pub(crate) fn segment_failed(&mut self, seg: SegId, problem: Problem) {
        let cause = self.cause;
        let Some(utt) = self.find_speaker_of(seg) else {
            return;
        };
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        let Some(segment) = spoken.find_segment(seg) else {
            return;
        };
        let newest = segment.awaited.last().map(|it| it.seq);
        // Without a cause it only took too long, and the answer can still come.
        if cause.is_some() && !segment.note_answered(cause) {
            return;
        }
        if segment.heard != Heard::Awaited {
            // Another try already brought the text.
            return self.weigh_earlier_answer(utt);
        }
        if cause.is_some() && cause != newest {
            // It says nothing about the later try.
            return;
        }
        segment.heard = Heard::Failed;
        spoken.problem = problem;

        self.row("U6");
        self.clear_timer(Timer::Segment(seg));
        self.text_changed(utt);
    }

    pub(crate) fn text_changed(&mut self, utt: UttId) {
        if self.find_captured() == Some(utt) {
            self.consider_ending(utt);
        } else {
            self.consider_settled(utt);
        }
    }

    /// One of the timers has fired that wait for silence.
    pub(crate) fn silence_lasted(&mut self) {
        if let Some(utt) = self.find_captured() {
            self.consider_ending(utt);
        }
    }

    /// Looks at everything known, and ends the utterance if it is over. Otherwise it makes sure
    /// that it is looked at again after the next silence that counts.
    pub(crate) fn consider_ending(&mut self, utt: UttId) {
        self.note_meaning(utt);
        let (now, heard_until) = (self.sample, self.heard_until());
        let Some(spoken) = self.find_spoken(utt) else {
            return;
        };
        if spoken.is_text_awaited() {
            return;
        }

        let silence = Silence {
            so_far: spoken.measure_silence(now),
            certain: spoken.measure_silence(heard_until),
        };
        let text = spoken.join_text();
        let is_text_missing = spoken.is_text_missing();
        let is_incomplete = spoken.is_piece_incomplete();
        let is_end_unknown = spoken.is_end_unknown();
        let has_words = spoken.has_words();
        if spoken.is_ended_by_key {
            // Meanwhile somebody may have begun to speak.
            return self.end_by_key(utt);
        }

        if spoken.is_stop_in_any_answer() {
            // It cannot wait.
            return self.consider_command(utt, Command::Stop, silence);
        }

        if !has_words {
            let may_have_words = spoken.is_whole_awaited() || is_incomplete;
            if silence.certain < self.limits.no_words {
                self.wait_for_silence(Timer::NoWords, self.limits.no_words, silence.so_far);
            } else if may_have_words {
                self.row("U11");
                self.end_speech(utt, Ending::NoWords);
            } else {
                self.row("U12");
                self.rest_empty(utt);
            }
            return;
        }

        if !is_text_missing
            && let Meaning::Command { command, by_name } = understand(&text)
            && !is_incomplete
            && (self.is_spoken_command_now(utt, &text, command, by_name)
                || command == Command::Explain)
        {
            return self.consider_command(utt, command, silence);
        }
        if !is_end_unknown
            && (self.consider_phrase(utt, &text, silence)
                || self.consider_judge(utt, &text, silence))
        {
            return;
        }

        if silence.certain < self.limits.no_words {
            self.wait_for_silence(Timer::NoWords, self.limits.no_words, silence.so_far);
        } else {
            self.row("U11");
            self.end_speech(utt, Ending::NoWords);
        }
    }

    /// A "yes" or "no" is for the question that was open when it was said. One that came later is
    /// about something else.
    pub(crate) fn is_spoken_command_now(
        &mut self,
        utt: UttId,
        text: &str,
        command: Command,
        by_name: bool,
    ) -> bool {
        match command {
            Command::Approve => self.weigh_spoken_yes(utt, text) == Yes::Allows,
            Command::Refuse => {
                self.is_spoken_refusal(utt, text) && self.is_command_now(command, by_name)
            }
            Command::TryAgain => by_name || !self.is_spoken_answer(utt, command),
            _ => self.is_command_now(command, by_name),
        }
    }

    fn weigh_spoken_yes(&mut self, utt: UttId, text: &str) -> Yes {
        let newest = self.find_newest_ask();
        let Some(is_serious) = self.is_newest_serious() else {
            return Yes::IsElsewhere;
        };
        let needs_name = is_serious || self.has_assistant_asked_since();
        let noises = self.utterances.list_noises();
        let is_end_elsewhere = self.utterances.may_later_ones_have_end_of(utt);
        let Some(spoken) = self.find_spoken(utt) else {
            return Yes::IsElsewhere;
        };
        let mut last_words = spoken.maybe_its_end.iter();
        let is_end_unclear = is_end_elsewhere || last_words.any(|it| !noises.contains(it));
        spoken.weigh_yes(text, newest, needs_name, is_end_unclear)
    }

    /// Whether a "no" in it was said for the question that is open.
    fn is_spoken_refusal(&mut self, utt: UttId, text: &str) -> bool {
        let newest = self.find_newest_ask();
        let spoken = self.find_spoken(utt);
        spoken.is_some_and(|it| !it.list_replies(Command::Refuse, text, newest).is_empty())
    }

    /// Says how to answer the question that is open if a "yes" or "no" was meant for it and did not
    /// count.
    pub(crate) fn explain_spoken_reply(&mut self, utt: UttId, text: &str) {
        if self.has_assistant_asked_since() && self.is_spoken_refusal(utt, text) {
            return self.explain_missing_name();
        }
        match self.weigh_spoken_yes(utt, text) {
            Yes::LacksName => self.explain_missing_name(),
            Yes::IsDoubtful => self.explain_doubtful_yes(),
            Yes::Allows | Yes::IsElsewhere => {}
        }
    }

    /// "Stop" cannot wait. Everything else may be the beginning of a sentence.
    fn consider_command(&mut self, utt: UttId, command: Command, silence: Silence) {
        let pause = match command {
            Command::Stop => Duration::ZERO,
            _ => self.limits.judge_pause,
        };
        if silence.certain < pause {
            self.wait_for_silence(Timer::JudgePause, pause, silence.so_far);
            return;
        }
        if needs_every_answer(command) && self.wait_for_answers(utt) {
            return;
        }

        self.row("U7");
        let ending = Ending::Command(command);
        if command == Command::Explain {
            // GRUVE cannot explain anything itself yet, so it goes on as an order.
            return self.end_speech(utt, ending);
        }

        self.clear_capture_timers();
        self.emit(Event::UttEnded { utt, ending });
        self.listen_for_more(utt);
        self.obey_spoken(utt, command);
    }

    /// Returns whether the utterance has ended.
    fn consider_phrase(&mut self, utt: UttId, text: &str, silence: Silence) -> bool {
        let Some(phrase) = find_end_phrase(text) else {
            return false;
        };
        if silence.certain < self.limits.end_phrase {
            self.wait_for_silence(Timer::EndPhrase, self.limits.end_phrase, silence.so_far);
            return false;
        }

        self.row("U8");
        self.end_speech(utt, Ending::Phrase(phrase));
        true
    }

    /// Returns whether the utterance has ended.
    fn consider_judge(&mut self, utt: UttId, text: &str, silence: Silence) -> bool {
        let Some(spoken) = self.find_spoken(utt) else {
            return false;
        };
        if !spoken.is_judged(text, 0.0) {
            spoken.is_asked_again = false;
            self.ask_about_speech(utt, text, silence.so_far);
            return false;
        }
        let Some(complete) = spoken.complete else {
            return false;
        };
        let is_asked_again = spoken.is_asked_again;

        if complete >= self.limits.complete {
            if silence.certain < self.limits.judge_pause {
                self.wait_for_silence(Timer::JudgePause, self.limits.judge_pause, silence.so_far);
                return false;
            }
            self.row("U9");
            self.end_speech(utt, Ending::Judge(complete));
            return true;
        }

        if is_asked_again {
            return false;
        }
        if silence.so_far < self.limits.judge_again {
            if self.wait_for_silence(Timer::JudgeAgain, self.limits.judge_again, silence.so_far) {
                self.row("U10");
            }
        } else {
            if let Some(spoken) = self.find_spoken(utt) {
                spoken.is_asked_again = true;
            }
            self.ask_about_speech(utt, text, silence.so_far);
        }
        false
    }

    fn ask_about_speech(&mut self, utt: UttId, text: &str, silence: Duration) {
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.asked_about = Some(list_words(text));
            spoken.complete = None;
        }
        self.ask_judge(utt, text, silence);
    }

    /// Asks about the final text, after the utterance has ended.
    pub(crate) fn ask_about_final_text(&mut self, utt: UttId, text: &str) {
        let now = self.sample;
        if let Some(spoken) = self.find_spoken(utt) {
            let silence = spoken.measure_silence(now);
            self.ask_about_speech(utt, text, silence);
        }
    }

    /// Without an answer the words count as unfinished, and only the other endings are left.
    pub(crate) fn note_completeness(&mut self, utt: UttId, complete: Option<f32>) {
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.complete = Some(complete.unwrap_or(0.0));
        }
        if self.find_captured() == Some(utt) {
            self.consider_ending(utt);
        }
    }

    pub(crate) fn end_by_key(&mut self, utt: UttId) {
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.is_ended_by_key = true;
        }
        self.wait_for_last_words(utt);
        self.end_speech(utt, Ending::Key);
    }

    pub(crate) fn speech_is_long(&mut self) {
        let Some(utt) = self.find_captured() else {
            return;
        };
        self.row("U13");
        self.play(Cue::Working);
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.is_too_long = true;
        }
    }

    /// The recording stops. Nobody ended the utterance, so nobody says so.
    pub(crate) fn speech_is_too_long(&mut self) {
        let Some(utt) = self.find_captured() else {
            return;
        };
        self.row("U13");
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.is_too_long = true;
        }
        self.settle(utt);
    }

    pub(crate) fn clear_capture_timers(&mut self) {
        for timer in SILENCES.into_iter().chain([Timer::UttLong, Timer::UttMax]) {
            self.clear_timer(timer);
        }
    }

    pub(crate) fn forget_timers_of(&mut self, utt: UttId, stage: Stage, spoken: &Spoken) {
        // These belong to whatever is being spoken now, which may be the next utterance.
        if stage == Stage::Collecting {
            self.clear_capture_timers();
        }
        self.clear_timer(Timer::Heard(utt));
        self.clear_timer(Timer::Settle(utt));
        self.clear_timer(Timer::Whole(utt));
        for segment in &spoken.segments {
            self.clear_timer(Timer::Segment(segment.seg));
        }
    }

    /// The microphone is gone. Half an order is never sent. Returns whether anything is kept.
    ///
    /// There can be two: the key begins the next order while the last word of the one before
    /// still goes on.
    pub(crate) fn lose_unfinished_speech(&mut self) -> bool {
        let open = self.utterances.open.iter();
        let unfinished = open.filter(|open| open.is_being_spoken());
        let unfinished: Vec<_> = unfinished.map(|open| open.utt).collect();

        let mut is_any_kept = false;
        for utt in unfinished {
            // A stop in the one before can have ended this one too.
            if self.find_spoken(utt).is_none() {
                continue;
            }
            self.row("U14");
            is_any_kept |= self.lose_speech(utt);
        }
        is_any_kept
    }

    /// Returns whether it had words, or may have had some, and is kept.
    fn lose_speech(&mut self, utt: UttId) -> bool {
        let sample = self.sample;
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.give_up_awaited_text(sample);
            spoken.cut_off(sample);
        }
        let is_stop = |it: &mut Spoken| it.is_stop_in_any_answer();
        if self.find_spoken(utt).is_some_and(is_stop) {
            // All of it was heard, because a piece that was cut off has no text and leaves a gap.
            self.row("U7");
            if self.utterances.is_collecting(utt) {
                let ending = Ending::Command(Command::Stop);
                self.emit(Event::UttEnded { utt, ending });
            }
            self.obey_spoken(utt, Command::Stop);
            return false;
        }
        let spoken = self.find_spoken(utt);
        let may_have_words =
            |it: &mut Spoken| it.has_words() || it.is_piece_incomplete() || it.is_whole_awaited();
        let has_words = spoken.is_some_and(may_have_words);

        if self.utterances.is_collecting(utt) {
            let ending = Ending::MicLost;
            self.emit(Event::UttEnded { utt, ending });
        }
        if has_words {
            self.keep(utt, KeptWhy::MicLost);
        } else {
            // Its last words may be lost with it, and one of them can be a "no" behind a "yes".
            if self.find_untold_end(utt) > 0 {
                self.utterances.note_lost_words(utt);
            }
            self.take_to_rest(utt, Rest::Empty);
            self.act(Effect::DropAudio { utt });
        }
        has_words
    }
}

/// Everything about the words that has to outlast a restart. What the machine publishes has numbers of
/// its own in the journal, between those of the `steps` that made it do so.
#[cfg(test)]
impl Spoken {
    pub(crate) fn list_facts(&self, steps: &[u64]) -> Vec<String> {
        let find_step = |seq: u64| steps[..steps.partition_point(|it| *it <= seq)].last();
        let find_next = |seq: u64| steps[steps.partition_point(|it| *it < seq)..].first();
        let end = self.missing_end.map(|it| {
            let (since, last) = (find_next(it.since_seq), find_step(it.last_seq));
            format!("missing end {since:?} {last:?} {}", it.is_over_sound)
        });
        let segments = self.segments.iter().map(|it| {
            let places = [it.began_seq, it.told_seq, it.noticed_seq].map(find_step);
            let (seg, to, cut, over_sound) = (
                it.seg,
                it.to.or(it.given_up_at),
                it.is_cut,
                it.is_over_sound,
            );
            let (has_final, finals) = (it.has_final_text(), &it.finals);
            let text = has_final.then_some((&it.text, it.witness));
            format!(
                "{seg:?} {}-{to:?} {cut} {over_sound} {places:?} {text:?} {finals:?}",
                it.from
            )
        });
        let passes = self.passes.iter().map(|it| {
            let asked = find_step(it.asked);
            let (until, heard_until) = (it.until, it.heard_until);
            format!(
                "pass {asked:?} {} {until} {heard_until} {}",
                it.segments, it.text
            )
        });
        let begin = format!(
            "from {}, pressed at {} to {}, over sound {}, perhaps its end {:?}",
            self.from, self.pressed, self.pressed_latest, self.is_over_sound, self.maybe_its_end,
        );
        let facts = end.into_iter().chain(segments).chain(passes);
        facts.chain([begin]).collect()
    }

    /// The final text, and the answers that count as the text of everything.
    pub(crate) fn list_newest_texts(&self) -> Vec<&str> {
        let passes = self.passes.iter();
        let newest = passes.filter(|it| self.whole == Whole::Text(it.asked));
        let newest = newest.map(|it| it.text.as_str());
        [self.settled.as_str()].into_iter().chain(newest).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_of_different_words_counts_every_change_once() {
        let differ_in = |one, other| differ(&list_words(one), &list_words(other));

        assert_eq!(differ_in("open the door", "Open the door."), 0.0);
        assert_eq!(differ_in("open the door", "open a door now"), 0.5);
        assert_eq!(differ_in("", "open"), 1.0);
        assert_eq!(differ_in("", ""), 0.0);
    }

    fn segment() -> Segment {
        let mut spoken = Spoken::new(0, 0, 0);
        spoken.add_segment(NewSpeech {
            seg: SegId(1),
            seq: 1,
            told_seq: 1,
            noticed_seq: 1,
            from: 0,
            asked: None,
            is_over_sound: false,
            is_place_unclear: false,
            may_be_dictated: false,
        });
        spoken.segments.remove(0)
    }

    /// So many pieces, and all of these answers about each of them.
    fn hear(pieces: usize, texts: &[&str]) -> Spoken {
        let mut spoken = Spoken::new(0, 0, 0);
        for _ in 0..pieces {
            let mut segment = segment();
            segment.heard = Heard::Words;
            for text in texts {
                segment.note_final(Final {
                    rev: 1,
                    text: (*text).to_owned(),
                    words: list_words(text),
                    witness: Witness::Clear,
                });
            }
            spoken.segments.push(segment);
        }
        spoken
    }

    #[test]
    fn a_name_that_was_heard_in_too_many_ways_does_not_count() {
        let texts = ["Computer, yes.", "Computer: yes.", "Computer yes."];
        assert!(hear(6, &texts).is_named_by_all());
        assert!(!hear(7, &texts).is_named_by_all());
    }

    #[test]
    fn a_stop_that_was_heard_in_too_many_ways_counts() {
        let is_stop = |texts: &[&str]| hear(7, texts).is_stop_in_any_answer();
        assert!(is_stop(&["Hey.", "Stop.", "Computer."]));
        assert!(!is_stop(&["Hey.", "Okay.", "Computer."]));
        // No answer about any piece leaves room for it.
        assert!(!is_stop(&["Buy milk.", "Buy silk.", "Stop it."]));
    }

    /// Every order in which these can come.
    fn shuffle(numbers: &[usize]) -> Vec<Vec<usize>> {
        if numbers.is_empty() {
            return vec![Vec::new()];
        }
        let first = |place: usize| {
            let mut others = numbers.to_vec();
            let first = others.remove(place);
            let rest = shuffle(&others).into_iter();
            rest.map(move |rest| [vec![first], rest].concat())
        };
        (0..numbers.len()).flat_map(first).collect()
    }

    #[test]
    fn answers_mean_the_same_in_any_order() {
        let texts = [
            "",
            "Yes.",
            "Pay Bob.",
            "Pay Ann.",
            "Computer, yes.",
            "Can not",
            "Cannot",
        ];
        let witnesses = [Witness::Clear, Witness::Unknown, Witness::Echo];
        let kinds = texts.len() * witnesses.len();
        // Each of the three is newer than the one before, or all are equally old.
        for number in 0..2 * kinds.pow(3) {
            let is_equal = number >= kinds.pow(3);
            let say = |place: usize| {
                let kind = number / kinds.pow(place as u32) % kinds;
                let text = texts[kind % texts.len()];
                Final {
                    rev: if is_equal { 1 } else { place as u32 },
                    text: text.to_owned(),
                    words: list_words(text),
                    witness: witnesses[kind / texts.len()],
                }
            };
            let mut results = shuffle(&[0, 1, 2]).into_iter().map(|places| {
                let mut segment = segment();
                for place in places {
                    segment.note_final(say(place));
                }
                let best = segment
                    .find_best()
                    .map(|it| (it.rev, it.witness, it.text.clone()));
                (best, segment.is_newly_doubted())
            });
            let first = results.next();
            assert!(
                results.all(|it| Some(it) == first),
                "{:?}",
                [say(0), say(1), say(2)]
            );
        }
    }
}
