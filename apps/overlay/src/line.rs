//! The line of speech: its pieces, their letters, and where every letter stands.
//!
//! A piece begins as unknown letters that grow while somebody speaks. When its text arrives,
//! each letter gets a place and a moment at which it settles. Whenever a text changes, letters
//! that survive glide to their new places, and only the others are exchanged.

use std::ops::Range;

use gruve_events::SegId;

use crate::{
    matching::find_surviving_letters,
    motion::{GLIDE_MS, Motion, eased, passed},
    unknown::{next_drawing, scrambled},
    wrap::{Place, cell_at, place_after, wrap_words},
};

/// At most this many rows are shown. Older ones move out at the top.
pub const VISIBLE_ROWS: usize = 3;

const FIRST_LETTERS: f32 = 2.0;
const LETTERS_PER_SECOND: f32 = 13.0;

/// Speech levels come every 100 ms. Growth goes on a little longer, so that it is not jerky.
const LEVEL_LASTS_MS: u64 = 150;
const SPEECH_PROBABILITY: f32 = 0.5;

/// Room kept free ahead of growing speech, so that a new row is there before it is needed.
const ROOM_AHEAD: f32 = 4.0;

const REVEAL_MS_PER_LETTER: u64 = 18;
const SHORTEST_REVEAL_MS: u64 = 300;
const LONGEST_REVEAL_MS: u64 = 900;
/// How many places a letter may settle later than its turn.
const REVEAL_DISORDER: u64 = 3;

/// A piece that ended this long ago and has no text will not get one. Very short sounds never do.
const TEXT_IS_OVERDUE_MS: u64 = 8000;
/// A sound up to this long is shorter than any word. The recogniser says nothing about it.
const CLICK_MS: u64 = 150;
/// Speech that goes on is heard about ten times a second. After this long, it does not go on.
const SILENT_MS: u64 = 1000;
/// Levels that were on their way when a piece was delivered arrive within this time.
const LEVELS_ARRIVE_MS: u64 = 500;

/// A piece without words fades away in this time.
pub const NOISE_FADES_MS: u64 = 300;
/// A letter that was taken out of the text fades away in this time.
pub const LEAVING_MS: u64 = 110;
/// A letter that was put into the text appears in this time, after the others have left.
pub const APPEARING_MS: u64 = GLIDE_MS - LEAVING_MS;
/// A letter glides at most this many columns.
const LONGEST_GLIDE: f32 = 4.0;
/// The green of a settled letter turns into white, and its underline fades.
pub const SETTLED_MS: u64 = 280;
pub const UNDERLINE_FADES_MS: u64 = 800;

/// How a letter becomes visible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrival {
    /// An unknown letter turns into it.
    Settles {
        at: u64,
        /// When all letters before it have settled too.
        underlined: u64,
    },
    Appears {
        at: u64,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Letter {
    pub letter: char,
    pub place: Place,
    /// Where it stood before, and when it left there.
    pub was: Place,
    pub moved_at: u64,
    pub arrival: Arrival,
    /// It has no place yet, so it will not glide to its first one.
    is_new: bool,
}

impl Letter {
    fn new(letter: char, arrival: Arrival) -> Letter {
        let nowhere = Place {
            row: 0,
            column: 0.0,
        };

        Letter {
            letter,
            place: nowhere,
            was: nowhere,
            moved_at: 0,
            arrival,
            is_new: true,
        }
    }

    /// When it stops being unknown.
    fn known_from(&self) -> u64 {
        match self.arrival {
            Arrival::Settles { at, .. } => at,
            Arrival::Appears { .. } => 0,
        }
    }

    pub fn is_known(&self, now: u64) -> bool {
        self.known_from() <= now
    }

    /// Whether it glides to its place. Over a longer way it fades instead of flying, because
    /// flying words would cross others.
    fn is_near(&self) -> bool {
        let way = self.place.column - self.was.column;
        self.was.row == self.place.row && way.abs() <= LONGEST_GLIDE
    }

    /// Where it is on its way, and how visible.
    pub fn standing(&self, now: u64) -> (Place, f32) {
        if self.is_near() {
            let way = self.place.column - self.was.column;
            let column = self.was.column + way * eased(now, self.moved_at, GLIDE_MS);
            return (
                Place {
                    column,
                    ..self.place
                },
                1.0,
            );
        }

        let arrives_at = self.moved_at + LEAVING_MS;
        if now < arrives_at {
            return (self.was, 1.0 - passed(now, self.moved_at, LEAVING_MS));
        }
        (self.place, passed(now, arrives_at, APPEARING_MS))
    }

    /// Where it is while it still has to get to its place.
    fn in_the_way(&self, now: u64) -> Option<Place> {
        let lasts = if self.is_near() { GLIDE_MS } else { LEAVING_MS };
        let is_visible = self.letter != ' ' && self.is_known(now);
        let is_moving = self.was != self.place && now < self.moved_at + lasts;
        (is_visible && is_moving).then(|| self.standing(now).0)
    }

    fn move_to(&mut self, place: Place, now: u64) {
        if self.is_new {
            self.is_new = false;
            self.was = place;
            self.place = place;
            return;
        }

        if place != self.place {
            self.was = self.standing(now).0;
            self.place = place;
            self.moved_at = now;
        }
    }
}

/// A letter that is no longer part of the text.
#[derive(Clone, Copy, Debug)]
pub struct Leaving {
    /// The piece it was in.
    seg: SegId,
    pub letter: char,
    pub place: Place,
    pub since: u64,
}

/// The letters at the end of a text settling one after the other, from left to right.
struct Reveal {
    seg: SegId,
    /// The place of its first letter in the text.
    first: usize,
    letters: u64,
    begins: u64,
    lasts: u64,
}

impl Reveal {
    fn new(seg: SegId, first: usize, letters: usize, begins: u64) -> Reveal {
        let letters = letters as u64;
        let lasts = (letters * REVEAL_MS_PER_LETTER).clamp(SHORTEST_REVEAL_MS, LONGEST_REVEAL_MS);

        Reveal {
            seg,
            first,
            letters,
            begins,
            lasts,
        }
    }

    /// When the letter at this place settles, a little out of turn. `None` before the reveal.
    fn settles_at(&self, place: usize) -> Option<u64> {
        let turn = place.checked_sub(self.first)? as u64 + 1;
        let late = scrambled([self.seg.0, place as u64, 0, 0]) % (REVEAL_DISORDER + 1);
        Some(self.begins + self.lasts * (turn + late) / (self.letters + REVEAL_DISORDER))
    }

    fn ends(&self) -> u64 {
        self.begins + self.lasts
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Course {
    GoesOn,
    /// It ended before the audio sample `to`.
    Ended {
        to: u64,
    },
    /// Nobody said that it ended, but no more is expected. It goes on when speech is heard in it
    /// after `since`.
    PresumedOver {
        since: u64,
    },
}

/// One stretch of speech between two pauses.
#[derive(Clone, Debug)]
pub struct Piece {
    pub seg: SegId,
    course: Course,
    rev: Option<u32>,
    /// It gets no text any more, so what is still being said has no unknown letters.
    has_failed: bool,
    began_at: Option<u64>,
    heard_at: u64,
    /// The last moment with speech, if levels tell it.
    spoken_until: Option<u64>,

    /// Unknown letters so far, and since when more are coming.
    grown: f32,
    growing_since: Option<u64>,

    pub letters: Vec<Letter>,
    pub reveal_begins: u64,
    reveal_ends: u64,
    /// When it goes away, because it has no words.
    fades_at: Option<u64>,
    /// Whether the words after it have closed its gap.
    is_gap_closed: bool,
    /// Unknown letters that were too many are gone by then.
    shrinks_until: u64,

    /// The first cell after the piece, once its text is known. It does not contain what has
    /// grown since then.
    end: Option<Motion>,
    grown_when_known: f32,
    /// Unknown letters that remain after a text, because somebody is still speaking.
    unknown_after: f32,
    /// Whether a space follows. At the end of a row there is none.
    space_after: f32,
}

impl Piece {
    fn new(seg: SegId) -> Piece {
        Piece {
            seg,
            course: Course::GoesOn,
            rev: None,
            has_failed: false,
            began_at: None,
            heard_at: 0,
            spoken_until: None,
            grown: FIRST_LETTERS,
            growing_since: None,
            letters: Vec::new(),
            reveal_begins: 0,
            reveal_ends: 0,
            fades_at: None,
            is_gap_closed: false,
            shrinks_until: 0,
            end: None,
            grown_when_known: 0.0,
            unknown_after: 0.0,
            space_after: 1.0,
        }
    }

    fn grown_at(&self, now: u64) -> f32 {
        let Some(since) = self.growing_since else {
            return self.grown;
        };

        let speaking_ms = now.saturating_sub(since).min(LEVEL_LASTS_MS);
        self.grown + speaking_ms as f32 / 1000.0 * LETTERS_PER_SECOND
    }

    fn is_growing(&self, now: u64) -> bool {
        self.growing_since
            .is_some_and(|since| now < since + LEVEL_LASTS_MS)
    }

    fn hear(&mut self, prob: f32, now: u64) {
        let is_speech = prob >= SPEECH_PROBABILITY;
        let goes_on = match self.course {
            Course::GoesOn => true,
            Course::Ended { .. } => false,
            Course::PresumedOver { since } => is_speech && now > since,
        };
        if !goes_on || self.has_failed {
            return;
        }

        self.course = Course::GoesOn;
        self.heard_at = now;
        let began_at = *self.began_at.get_or_insert(now);
        let spoken_until = self.spoken_until.get_or_insert(began_at);
        if is_speech {
            *spoken_until = now;
        }

        if is_speech && self.has_faded(now) {
            // It began as a noise, but goes on as speech.
            self.fades_at = None;
            self.is_gap_closed = false;
            self.grown = FIRST_LETTERS;
            self.growing_since = None;
        }

        self.grown = self.grown_at(now);
        self.growing_since = is_speech.then_some(now);
    }

    fn finish(&mut self, to: u64, now: u64) {
        if self.is_growing(now) {
            self.spoken_until = self.spoken_until.map(|_| now);
        }
        if self.is_unwritten() || self.has_more_than_words(now) {
            // Whole letters only, so that the next piece stands on the grid.
            self.grown = self.grown_at(now).ceil();
            self.fades_at.get_or_insert(now + TEXT_IS_OVERDUE_MS);
        }
        self.growing_since = None;
        self.course = Course::Ended { to };
    }

    fn has_ended(&self) -> bool {
        self.course != Course::GoesOn
    }

    fn is_click(&self) -> bool {
        let spoken = self.began_at.zip(self.spoken_until);
        spoken.is_some_and(|(began, until)| until - began <= CLICK_MS)
    }

    /// Whether unknown letters follow its words, because the text was about less than was said.
    fn has_more_than_words(&self, now: u64) -> bool {
        !self.is_unwritten()
            && (self.unknown_after > 0.0 || self.grown_at(now) > self.grown_when_known)
    }

    /// Lets the unknown letters after its words go.
    fn keep_only_words(&mut self, now: u64) {
        if self.has_more_than_words(now) {
            self.end = self.end.as_ref().map(|end| {
                let grown_since = self.grown_at(now) - self.grown_when_known;
                Motion::resting(end.at(now) + grown_since)
            });
            self.grown = self.grown_at(now);
            self.grown_when_known = self.grown;
            self.unknown_after = 0.0;
            self.shrinks_until = now + GLIDE_MS;
        }
        self.growing_since = None;
        self.fades_at = None;
    }

    fn is_unwritten(&self) -> bool {
        self.letters.is_empty()
    }

    fn has_faded(&self, now: u64) -> bool {
        self.fades_at.is_some_and(|begins| begins <= now)
    }

    /// When its letters stand still, or are gone.
    fn settles_at(&self, now: u64) -> u64 {
        match self.fades_at {
            Some(begins) if self.is_unwritten() && begins <= now => begins + NOISE_FADES_MS,
            _ => self.reveal_ends,
        }
    }

    /// How much of a piece without words is left, from 1 to 0.
    pub fn unfaded(&self, now: u64) -> f32 {
        self.fades_at
            .map_or(1.0, |begins| 1.0 - passed(now, begins, NOISE_FADES_MS))
    }

    /// The first cell after the piece, with the space that follows it.
    fn end_at(&self, begin: f32, now: u64) -> f32 {
        match &self.end {
            Some(end) => end.at(now) + self.grown_at(now) - self.grown_when_known,
            None => begin + (self.grown_at(now) + self.space_after) * self.unfaded(now),
        }
    }

    /// Takes note that `letters` letters are known now. It begins at the cell `begin`.
    fn become_known(&mut self, letters: usize, begin: f32, now: u64) {
        let had_unknown = self.has_unknown_letters(now);
        let is_speaking = self.is_growing(now);

        self.end = Some(Motion::resting(self.end_at(begin, now)));
        self.grown = self.grown_at(now).ceil();
        self.growing_since = is_speaking.then_some(now);
        self.grown_when_known = self.grown;
        self.fades_at = None;
        self.is_gap_closed = false;
        self.has_failed = false;

        // In a pause the text covers everything. While somebody speaks, more is coming.
        self.unknown_after = if is_speaking {
            (self.grown - letters as f32).max(0.0)
        } else {
            0.0
        };
        if had_unknown {
            self.shrinks_until = now + GLIDE_MS;
        }
    }

    /// Where its unknown letters are, as cells. Empty when there are none.
    pub fn unknown_cells(&self, begin: f32, now: u64) -> (f32, f32) {
        (begin, self.end_at(begin, now) - self.space_after)
    }

    pub fn first_unknown(&self, now: u64) -> usize {
        self.letters
            .iter()
            .position(|letter| !letter.is_known(now))
            .unwrap_or(self.letters.len())
    }

    pub fn has_unknown_letters(&self, now: u64) -> bool {
        if self.is_unwritten() {
            return self.unfaded(now) > 0.0;
        }

        now < self.reveal_ends.max(self.shrinks_until) || self.has_more_than_words(now)
    }

    /// When it looks different next: `now` while something moves.
    fn next_change(&self, now: u64) -> Option<u64> {
        let is_fading = self.has_faded(now) && self.unfaded(now) > 0.0;
        if self.is_growing(now) || is_fading {
            return Some(now);
        }

        let next_drawing = self.has_unknown_letters(now).then(|| next_drawing(now));
        let fades_at = self.fades_at.filter(|begins| *begins > now);
        next_drawing.into_iter().chain(fades_at).min()
    }
}

/// The line of one utterance.
#[derive(Clone, Debug)]
pub struct Line {
    pub columns: usize,
    pub pieces: Vec<Piece>,
    pub leaving: Vec<Leaving>,
    /// The first row that is shown, and how many.
    pub top: Motion,
    pub rows: Motion,
    /// The text up to this piece has been cleaned up. Late words for it change nothing.
    cleaned_up_to: Option<SegId>,
    /// When the last planned movement of a letter is over.
    pub settled_at: u64,
}

impl Line {
    pub fn new(columns: usize) -> Line {
        Line {
            columns,
            pieces: Vec::new(),
            leaving: Vec::new(),
            top: Motion::resting(0.0),
            rows: Motion::resting(1.0),
            cleaned_up_to: None,
            settled_at: 0,
        }
    }

    /// When the last of it has faded away, if there are no words and none are expected.
    pub fn gone_at(&self) -> Option<u64> {
        self.pieces.iter().try_fold(0, |latest, piece| {
            let fades_at = piece.fades_at.filter(|_| piece.is_unwritten())?;
            Some(latest.max(fades_at + NOISE_FADES_MS))
        })
    }

    pub fn newest(&self) -> Option<SegId> {
        self.pieces.iter().map(|piece| piece.seg).max()
    }

    pub fn has_words(&self) -> bool {
        self.pieces.iter().any(|piece| !piece.letters.is_empty())
    }

    pub fn contains(&self, seg: SegId) -> bool {
        self.pieces.iter().any(|piece| piece.seg == seg)
    }

    /// Every piece with the cell at which it begins.
    pub fn pieces_with_begin(&self, now: u64) -> impl Iterator<Item = (&Piece, f32)> {
        self.pieces.iter().scan(0.0, move |begin, piece| {
            let here = *begin;
            *begin = piece.end_at(here, now);
            Some((piece, here))
        })
    }

    /// The cells in which unknown letters of a piece can be seen now. While letters before them
    /// are still on their way, they wait. They never cover the words after them.
    pub fn room_for_unknown(&self, piece: &Piece, now: u64) -> Range<f32> {
        let cell = |place: Place| cell_at(place, self.columns);
        let is_before = |seg: SegId| seg <= piece.seg;
        let removed = |before: bool| {
            let leaving = self.leaving.iter();
            leaving
                .filter(move |gone| is_before(gone.seg) == before)
                .filter(move |gone| now < gone.since + LEAVING_MS)
                .map(|gone| gone.place)
        };
        let letters = |before: bool| {
            let pieces = self.pieces.iter();
            pieces
                .filter(move |other| is_before(other.seg) == before)
                .flat_map(|other| &other.letters)
        };

        let from = letters(true)
            .filter_map(|letter| letter.in_the_way(now))
            .chain(removed(true))
            .map(|place| cell(place) + 1.0)
            .fold(0.0, f32::max);
        let to = letters(false)
            .filter(|letter| letter.letter != ' ' && letter.is_known(now))
            .map(|letter| letter.standing(now).0)
            .chain(removed(false))
            .map(cell)
            .fold(f32::MAX, f32::min);

        from..to
    }

    /// Forgets the oldest pieces.
    pub fn keep_newest(&mut self, count: usize) {
        let too_many = self.pieces.len().saturating_sub(count);
        self.pieces.drain(..too_many);
    }

    /// Takes what was heard since the audio sample `from`, and gives it new places. A piece
    /// that has not ended yet always comes along.
    pub fn take_since(&mut self, from: u64, now: u64) -> Line {
        let mut line = Line::new(self.columns);
        let heard = std::mem::take(&mut self.pieces)
            .into_iter()
            .filter(|piece| match piece.course {
                Course::GoesOn => true,
                Course::Ended { to } => to > from,
                Course::PresumedOver { .. } => false,
            });

        line.settled_at = self.settled_at;
        line.append(heard, now);
        line
    }

    /// Takes out what is still being said.
    pub fn take_open(&mut self) -> Vec<Piece> {
        let pieces = std::mem::take(&mut self.pieces).into_iter();
        let (open, ended) = pieces.partition(|piece| !piece.has_ended());
        self.pieces = ended;
        open
    }

    /// What is still open was delivered as it is. It goes on only if speech is heard in it later.
    pub fn presume_over(&mut self, now: u64) {
        for piece in self.pieces.iter_mut().filter(|piece| !piece.has_ended()) {
            let since = now + LEVELS_ARRIVE_MS;
            piece.course = Course::PresumedOver { since };
        }
    }

    /// What was not heard lately does not go on.
    pub fn presume_silent_over(&mut self, now: u64) {
        for piece in self.pieces.iter_mut().filter(|piece| !piece.has_ended()) {
            if now > piece.heard_at + SILENT_MS {
                piece.course = Course::PresumedOver { since: now };
            }
        }
    }

    pub fn append(&mut self, pieces: impl IntoIterator<Item = Piece>, now: u64) {
        for mut piece in pieces {
            for letter in &mut piece.letters {
                letter.is_new = true;
            }
            self.pieces.push(piece);
        }
        self.arrange(now);
    }

    /// Lets the letters of the line before fade while this one begins. The rows go on from
    /// where they were.
    pub fn follow_after(&mut self, before: Line, now: u64) {
        let rows = self.rows.target();
        self.rows = before.rows.clone();
        self.rows.go(now, rows, now, GLIDE_MS);

        self.leaving = before.into_leaving(now);
        self.settled_at = self.settled_at.max(now + LEAVING_MS);
    }

    fn into_leaving(mut self, now: u64) -> Vec<Leaving> {
        let top = self.top.target() as usize;
        for piece in std::mem::take(&mut self.pieces) {
            self.let_go(piece.seg, piece.letters, now);
        }

        self.leaving
            .into_iter()
            .filter(|gone| gone.place.row >= top)
            .map(|gone| Leaving {
                place: Place {
                    row: gone.place.row - top,
                    ..gone.place
                },
                ..gone
            })
            .collect()
    }

    /// When the line looks different next: `now` while something moves.
    pub fn next_change(&self, now: u64) -> Option<u64> {
        if now < self.settled_at {
            return Some(now);
        }

        self.pieces
            .iter()
            .filter_map(|piece| piece.next_change(now))
            .chain(self.top.next_change(now))
            .chain(self.rows.next_change(now))
            .min()
    }

    /// When the last planned letter has settled.
    pub fn words_settle_at(&self) -> u64 {
        let ends = self.pieces.iter().map(|piece| piece.reveal_ends);
        ends.max().unwrap_or(0)
    }

    fn piece_mut(&mut self, seg: SegId) -> Option<&mut Piece> {
        if self.cleaned_up_to.is_some_and(|cleaned| seg <= cleaned) {
            return None;
        }

        if !self.contains(seg) {
            self.pieces.push(Piece::new(seg));
        }
        self.pieces.iter_mut().find(|piece| piece.seg == seg)
    }

    pub fn start(&mut self, seg: SegId, now: u64) {
        if let Some(piece) = self.piece_mut(seg) {
            piece.growing_since = Some(now);
            piece.began_at = Some(now);
            piece.heard_at = now;
            self.arrange(now);
        }
    }

    pub fn hear(&mut self, seg: SegId, prob: f32, now: u64) {
        if let Some(piece) = self.piece_mut(seg) {
            piece.hear(prob, now);
            self.arrange(now);
        }
    }

    pub fn finish(&mut self, seg: SegId, to: u64, now: u64) {
        if let Some(piece) = self.piece_mut(seg) {
            piece.finish(to, now);
            self.arrange(now);
        }
    }

    /// The cell at which a piece begins.
    fn begin_of(&self, index: usize, now: u64) -> f32 {
        self.pieces_with_begin(now)
            .nth(index)
            .map_or(0.0, |(_, begin)| begin)
    }

    /// Lets a piece without words fade away.
    fn fade(&mut self, index: usize, now: u64) {
        let begin = self.begin_of(index, now);
        let piece = &mut self.pieces[index];

        piece.grown = piece.end_at(begin, now) - begin - piece.space_after;
        piece.growing_since = None;
        piece.end = None;
        piece.fades_at = Some(piece.fades_at.map_or(now, |planned| planned.min(now)));

        let gone = std::mem::take(&mut piece.letters);
        let seg = piece.seg;
        self.let_go(seg, gone, now);
    }

    /// Short sounds before this piece fade away, because no text is coming for them. A longer
    /// piece keeps waiting: when pieces are recognised side by side, texts come in any order.
    fn give_up_before(&mut self, index: usize, now: u64) {
        for earlier in 0..index {
            let piece = &self.pieces[earlier];
            if piece.is_unwritten() && piece.has_ended() && piece.is_click() {
                self.fade(earlier, now);
            }
        }
    }

    /// Lets unknown letters go when their time is over, and the words after them close the gap.
    pub fn pass_time(&mut self, now: u64) {
        let mut has_changed = false;
        for piece in self.pieces.iter_mut().filter(|piece| piece.has_faded(now)) {
            if !piece.is_unwritten() {
                piece.keep_only_words(now);
                has_changed = true;
            } else if !piece.is_gap_closed {
                piece.is_gap_closed = true;
                has_changed = true;
            }
        }

        if has_changed {
            self.arrange(now);
        }
    }

    /// A piece will get no text. Words that it has already stay.
    pub fn give_up(&mut self, seg: SegId, now: u64) {
        let Some(index) = self.pieces.iter().position(|piece| piece.seg == seg) else {
            return;
        };

        self.pieces[index].has_failed = true;
        self.give_up_unknown_of(index, now);
        self.arrange(now);
    }

    fn give_up_unknown_of(&mut self, index: usize, now: u64) {
        if self.pieces[index].is_unwritten() {
            self.fade(index, now);
        } else {
            self.pieces[index].keep_only_words(now);
        }
    }

    /// Unknown letters fade away. Nobody will explain them any more.
    pub fn give_up_unknown(&mut self, now: u64) {
        for index in 0..self.pieces.len() {
            // Only what is still being said, without a word so far, may get some.
            let piece = &self.pieces[index];
            if piece.has_ended() || !piece.is_unwritten() {
                self.give_up_unknown_of(index, now);
            }
        }
        self.arrange(now);
    }

    fn let_go(&mut self, seg: SegId, letters: impl IntoIterator<Item = Letter>, now: u64) {
        self.leaving.retain(|gone| now < gone.since + LEAVING_MS);

        let gone = letters
            .into_iter()
            .filter(|letter| letter.letter != ' ' && letter.is_known(now))
            .map(|letter| Leaving {
                seg,
                letter: letter.letter,
                place: letter.standing(now).0,
                since: now,
            });
        self.leaving.extend(gone);
        self.settled_at = self.settled_at.max(now + LEAVING_MS);
    }

    /// The recognised words of a piece. An `echo` is not something the person said.
    pub fn write(&mut self, seg: SegId, rev: u32, text: &str, echo: bool, now: u64) {
        let Some(piece) = self.piece_mut(seg) else {
            return;
        };
        if piece.rev.is_some_and(|known| rev <= known) {
            return;
        }

        let words: Vec<&str> = text.split_whitespace().collect();
        let text: Vec<char> = words.join(" ").chars().collect();
        let index = self
            .pieces
            .iter()
            .position(|piece| piece.seg == seg)
            .unwrap_or(0);

        if text.is_empty() || echo {
            self.fade(index, now);
        } else {
            self.give_up_before(index, now);

            // Engines send a text again when it is final. That changes nothing.
            let piece = &mut self.pieces[index];
            let is_known = piece
                .letters
                .iter()
                .map(|letter| letter.letter)
                .eq(text.iter().copied());
            let is_repeated = is_known && piece.grown_at(now) == piece.grown_when_known;

            if !is_repeated || piece.unknown_after > 0.0 {
                self.reveal(index, &text, now);
            }
        }
        self.pieces[index].rev = Some(rev);
        self.arrange(now);
    }

    fn reveal(&mut self, index: usize, text: &[char], now: u64) {
        let begin = self.begin_of(index, now);
        // From left to right also across pieces: the one before finishes first.
        let earlier_ends = self.pieces[..index]
            .iter()
            .map(|piece| piece.settles_at(now))
            .max()
            .unwrap_or(0);

        let piece = &mut self.pieces[index];
        let had_unknown_after = piece.unknown_after > 0.0;
        piece.become_known(text.len(), begin, now);
        let old = std::mem::take(&mut piece.letters);
        let old_text: Vec<char> = old.iter().map(|letter| letter.letter).collect();
        let survivors = find_surviving_letters(&old_text, text);

        // What comes after the last known letter settles out of unknown ones, unless it is
        // so little that this would only flicker.
        let kept = survivors
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |last| last + 1);
        let added = text.len() - kept;
        let is_reveal = kept == 0 || had_unknown_after || added as u64 > REVEAL_DISORDER;
        // A reveal that is still going on finishes first.
        let old_ends = old.iter().map(Letter::known_from).max().unwrap_or(0);
        let begins = now.max(earlier_ends).max(old_ends);
        let reveal = (is_reveal && added > 0).then(|| Reveal::new(piece.seg, kept, added, begins));

        // When everything to the left is known.
        let mut known_from = 0;
        for (place, letter) in text.iter().enumerate() {
            let letter = if let Some(survivor) = survivors[place] {
                old[survivor]
            } else {
                // No letter is readable before those to its left.
                let turn = reveal.as_ref().and_then(|reveal| reveal.settles_at(place));
                let at = turn.unwrap_or(known_from);
                let underlined = known_from.max(at);
                let arrival = if at >= now {
                    Arrival::Settles { at, underlined }
                } else {
                    let at = now + LEAVING_MS;
                    Arrival::Appears { at }
                };
                Letter::new(*letter, arrival)
            };
            known_from = known_from.max(letter.known_from());
            piece.letters.push(letter);
        }

        if let Some(reveal) = reveal {
            if now >= piece.reveal_ends {
                piece.reveal_begins = begins;
            }
            piece.reveal_ends = reveal.ends();
            self.settled_at = self.settled_at.max(reveal.ends() + UNDERLINE_FADES_MS);
        }

        let mut has_survived = vec![false; old.len()];
        for survivor in survivors.into_iter().flatten() {
            has_survived[survivor] = true;
        }
        let gone: Vec<Letter> = old
            .into_iter()
            .zip(has_survived)
            .filter(|(_, survived)| !survived)
            .map(|(letter, _)| letter)
            .collect();
        let seg = self.pieces[index].seg;
        self.let_go(seg, gone, now);
        self.settled_at = self.settled_at.max(now + LEAVING_MS + APPEARING_MS);
    }

    /// Everything takes its final form and place at once. A piece that is not heard again has
    /// ended.
    pub fn settle(&mut self) {
        for piece in &mut self.pieces {
            for letter in &mut piece.letters {
                letter.arrival = Arrival::Appears { at: 0 };
                letter.was = letter.place;
            }
            piece.reveal_begins = 0;
            piece.reveal_ends = 0;
            piece.shrinks_until = 0;
            piece.fades_at = piece.fades_at.map(|_| 0);
            piece.course = Course::PresumedOver { since: 0 };
            piece.end = piece.end.as_ref().map(Motion::finished);
        }
        self.leaving.clear();
        self.top = self.top.finished();
        self.rows = self.rows.finished();
        self.settled_at = 0;
    }

    /// Replaces the whole line by its cleaned text. Pieces do not matter any more.
    pub fn clean_up(&mut self, text: &str, now: u64) {
        let Some(last) = self.newest() else {
            return;
        };

        let mut whole = Piece::new(last);
        whole.finish(0, now);
        for piece in std::mem::take(&mut self.pieces) {
            let Some(before) = whole.letters.last().copied() else {
                whole.letters = piece.letters;
                continue;
            };
            if !piece.letters.is_empty() {
                whole.letters.push(Letter {
                    letter: ' ',
                    ..before
                });
                whole.letters.extend(piece.letters);
            }
        }

        let had_words = !whole.letters.is_empty();
        whole.reveal_ends = now;
        self.pieces.push(whole);
        // A new whole-line revision supersedes an earlier one even if no new
        // segment arrived between them, as when deleting part of a draft.
        // Reinstate the barrier against late per-segment text below.
        self.cleaned_up_to = None;
        self.write(last, 0, text, false, now);

        if had_words {
            // Words that the clean-up added at the end are as certain as the others.
            for letter in &mut self.pieces[0].letters {
                if matches!(letter.arrival, Arrival::Settles { at, .. } if at > now) {
                    letter.arrival = Arrival::Appears {
                        at: now + LEAVING_MS,
                    };
                }
            }
            self.pieces[0].reveal_ends = now;
        }
        self.cleaned_up_to = Some(last);
        self.arrange(now);
    }

    /// Gives every letter its place. Called after every change.
    fn arrange(&mut self, now: u64) {
        let mut begin = 0;
        let mut begin_now = 0.0;

        for piece in &mut self.pieces {
            if piece.is_unwritten() {
                begin_now = piece.end_at(begin_now, now);
                if !piece.has_faded(now) {
                    begin += (piece.grown_at(now) + piece.space_after).ceil() as usize;
                }
                continue;
            }

            let text: Vec<char> = piece.letters.iter().map(|letter| letter.letter).collect();
            let wrapped = wrap_words(&text, begin, self.columns);
            for (letter, cell) in piece.letters.iter_mut().zip(wrapped.cells) {
                letter.move_to(place_after(cell as f32, self.columns), now);
            }

            let mut end = wrapped.end + piece.unknown_after.ceil() as usize;
            let fills_row = end.is_multiple_of(self.columns);
            piece.space_after = if fills_row { 0.0 } else { 1.0 };
            end += piece.space_after as usize;

            let grown_since = piece.grown_at(now) - piece.grown_when_known;
            if let Some(motion) = &mut piece.end {
                let begins = now.max(piece.reveal_begins);
                let lasts = piece.reveal_ends.saturating_sub(begins).max(GLIDE_MS);
                motion.go(now, end as f32, begins, lasts);
                if motion.next_change(now).is_some() {
                    self.settled_at = self.settled_at.max(begins + lasts);
                }
            }
            begin_now = piece.end_at(begin_now, now);
            begin = end + grown_since.ceil() as usize;
        }

        self.show_newest_rows(begin, now);
    }

    fn show_newest_rows(&mut self, end: usize, now: u64) {
        let Some(last) = self.pieces.last() else {
            return;
        };

        let cells = end as f32 - last.space_after;
        let rows_for = |cells: f32| (cells / self.columns as f32).ceil().max(1.0) as usize;
        let top_for = |cells: f32| rows_for(cells).saturating_sub(VISIBLE_ROWS) as f32;
        let with_room = cells + ROOM_AHEAD;
        let cells = if last.is_growing(now) {
            with_room
        } else {
            cells
        };
        let mut top = top_for(cells);
        let mut rows = rows_for(cells).min(VISIBLE_ROWS) as f32;

        // While somebody speaks, the panel does not shrink, or the picture would be restless.
        // Rows that have left come back only if a text was clearly shorter than its guess. The
        // cleaned text is final, so there everything may move.
        if self.cleaned_up_to != Some(last.seg) {
            top = self.top.target().clamp(top, top_for(with_room));
            rows = rows.max(self.rows.target());
        }

        self.top.go(now, top, now, GLIDE_MS);
        self.rows.go(now, rows, now, GLIDE_MS);
    }
}
