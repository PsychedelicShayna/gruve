//! What was really said and by whom, and what GRUVE got to hear of it. The recogniser can miss
//! words or make some up, so these are two different things.

use gruve_events::{AskId, Command, Rest, SegId, UttId, Witness};

/// A "yes" waits so long for every answer that is still to come.
const IN_TIME_MS: u64 = 2_000;

/// The question that was the newest open one, and how many times another one had become that before.
#[derive(Clone, Copy, PartialEq)]
pub struct Newest {
    pub ask: AskId,
    pub turn: u64,
}

/// A piece was given to the recogniser, for this event and at this time.
pub struct Request {
    pub asked: u64,
    pub asked_ms: u64,
    pub is_answered: bool,
}

/// One stretch of sound between two pauses.
pub struct Piece {
    /// Empty for a noise.
    pub words: Vec<String>,
    pub witness: Witness,
    /// The question that was the newest open one from its beginning to its end.
    pub asked: Option<Newest>,
    /// The event with which it began.
    pub began: u64,
    /// The PC made sound at some moment of it.
    pub is_over_sound: bool,
    pub is_going_on: bool,
    /// The order that it is a part of.
    pub order: Option<UttId>,

    /// Its final text as GRUVE knows it. Empty if the recogniser found no words.
    pub heard: Option<Vec<String>>,
    /// Every final text that was not from this PC, also those that did not count.
    pub answers: Vec<Vec<String>>,
    pub requests: Vec<Request>,
    pub rev: Option<u32>,
    pub is_heard_as_echo: bool,
    /// A draft said that it may be from this PC.
    pub is_draft_warned: bool,
}

impl Piece {
    fn is_known_echo(&self) -> bool {
        self.heard.is_some() && self.witness == Witness::Echo
    }

    /// Something speaks against the person, or nobody knows.
    fn is_warned(&self) -> bool {
        match self.heard {
            Some(_) => self.witness != Witness::Clear,
            None => self.is_draft_warned,
        }
    }

    fn has_own_words(&self) -> bool {
        !self.is_known_echo() && self.heard.as_ref().is_some_and(|heard| !heard.is_empty())
    }

    /// Whether an answer about it is still in time. The later try gives the first one more time too.
    fn is_awaited(&self, now_ms: u64) -> bool {
        let is_in_time = |it: &Request| now_ms < it.asked_ms + IN_TIME_MS;
        self.requests.iter().any(|it| !it.is_answered)
            && self.requests.last().is_some_and(is_in_time)
    }

    fn is_surely_theirs(&self) -> bool {
        self.heard.is_some() && self.witness == Witness::Clear && !self.is_over_sound
    }
}

#[derive(Default)]
pub struct Order {
    /// The words, if it was typed.
    pub typed: Option<Vec<String>>,
    pub pieces: Vec<SegId>,
    /// The event with which it was given, or given again.
    pub given: u64,
    pub rest: Option<Rest>,
    pub was_kept: bool,
    pub is_sent: bool,
    pub times_sent: usize,

    /// Every time the recording so far was given to the recogniser.
    pub passes: Vec<Pass>,
    /// The event with which it was kept.
    pub kept: u64,
}

/// The recording so far, recognised in one go. If a request is answered twice with different words,
/// there is one for each answer, and the first answer is the last of them.
#[derive(Clone)]
pub struct Pass {
    /// The event for which it was asked.
    pub asked: u64,
    pub asked_ms: u64,
    /// How many pieces the recording had by then.
    pub pieces: usize,
    /// The recogniser made its answer up.
    pub is_made_up: bool,
    /// What GRUVE was told. Empty if there were no words.
    pub heard: Option<Vec<String>>,
    pub has_failed: bool,
}

impl Pass {
    fn is_unanswered(&self) -> bool {
        self.heard.is_none() && !self.has_failed
    }

    /// Whether the answer is still in time.
    fn is_awaited(&self, now_ms: u64) -> bool {
        self.is_unanswered() && now_ms < self.asked_ms + IN_TIME_MS
    }
}

/// A command that GRUVE may have heard.
pub struct Said {
    pub command: Command,
    /// The event with which it began, or with which the key was pressed after that. If nobody can
    /// tell, it is the last possible one.
    pub began: u64,
    /// The first possible one.
    pub began_first: u64,
    /// Whatever was ordered before this may end with it. That is `began`, unless it was said again.
    pub said_last: u64,
    /// Every answer of the recogniser says so.
    pub is_certain: bool,
}

/// What GRUVE knows about the words of one spoken order.
pub struct Hearing<'a> {
    pub pieces: Vec<&'a Piece>,
    pub passes: &'a [Pass],
    /// The event with which the key was pressed.
    pub given: u64,
}

/// The words alone, as somebody would compare two texts by ear.
pub fn list_words(text: &str) -> Vec<String> {
    let words = text.split(|it: char| !it.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

fn is_named(words: &[String]) -> bool {
    words.iter().any(|word| word == "computer")
}

/// Those of `words` that `others` does not have, counting repeated words.
fn list_missing(words: &[String], others: &[String]) -> Vec<String> {
    let mut others = others.to_vec();
    let is_missing = |word: &&String| match others.iter().position(|it| it == *word) {
        Some(place) => {
            others.swap_remove(place);
            false
        }
        None => true,
    };
    words.iter().filter(is_missing).cloned().collect()
}

/// Whether nothing was said, or only GRUVE was called.
fn is_nothing(words: &[String]) -> bool {
    words.iter().all(|word| word == "computer")
}

/// What the words mean if they are exactly one command, said once or more often. GRUVE's name or a
/// "yes" can lead in every time, a "no" can lead in to a stop, and the name or "thank you" can follow
/// each of them.
pub fn read_command(words: &[String]) -> Option<Command> {
    let words = words.iter().map(String::as_str);
    let mut rest: Vec<_> = words.filter(|word| *word != "computer").collect();
    while let [.., "thank", "you"] = rest[..] {
        rest.truncate(rest.len() - 2);
    }

    let mut rest = &rest[..];
    let mut said = Vec::new();
    while !rest.is_empty() {
        let (command, count) = match rest {
            ["stop", ..] => (Command::Stop, 1),
            ["yes", ..] => (Command::Approve, 1),
            ["no", ..] => (Command::Refuse, 1),
            ["never", "mind", ..] => (Command::NeverMind, 2),
            ["try", "again", ..] => (Command::TryAgain, 2),
            ["fresh", "conversation", ..] => (Command::Fresh, 2),
            ["go", "ahead", ..] => (Command::Approve, 2),
            ["thank", "you", ..] if !said.is_empty() => {
                rest = &rest[2..];
                continue;
            }
            _ => return None,
        };
        said.push((command, rest[0]));
        rest = &rest[count..];
    }

    let (wanted, _) = *said.last()?;
    let can_be_there = |(command, word): &(Command, &str)| {
        *command == wanted || *word == "yes" || (*word == "no" && wanted == Command::Stop)
    };
    said.iter().all(can_be_there).then_some(wanted)
}

/// The first order of a fresh conversation, if the words ask for one.
pub fn find_first_order(words: &[String]) -> Option<&[String]> {
    let mut begin = 0;
    loop {
        match words.get(begin)?.as_str() {
            "yes" | "computer" => begin += 1,
            "fresh" if words.get(begin + 1)? == "conversation" => {
                return Some(&words[begin + 2..]);
            }
            _ => return None,
        }
    }
}

/// Whether all of this was said while the question was the newest one, and none came in between.
fn is_said_to(pieces: &[&Piece], ask: AskId) -> bool {
    let first = pieces.first().and_then(|it| it.asked);
    first.is_some_and(|it| it.ask == ask) && pieces.iter().all(|it| it.asked == first)
}

impl Hearing<'_> {
    pub fn is_going_on(&self) -> bool {
        self.pieces.iter().any(|piece| piece.is_going_on)
    }

    /// The person's words from piece to piece, unless one of them is unknown.
    fn join_pieces(&self) -> Option<Vec<String>> {
        let mut words = Vec::new();
        for piece in &self.pieces {
            let heard = piece.heard.clone()?;
            if !piece.is_known_echo() {
                words.extend(heard);
            }
        }
        Some(words)
    }

    /// The answer about the recording as it is now.
    fn find_whole(&self) -> Option<&Pass> {
        let last = self.passes.last()?;
        (last.pieces == self.pieces.len()).then_some(last)
    }

    /// The text of the whole recording, unless it can contain what this PC said itself.
    fn find_usable_whole(&self) -> Option<Vec<String>> {
        self.use_whole(self.find_whole()?)
    }

    /// Everything that the first pieces can say together: any answer about all of them, or any
    /// answer about the last of them behind everything that the ones before it can say.
    fn combine_answers(&self, count: usize, counts: &dyn Fn(&Pass) -> bool) -> Vec<Vec<String>> {
        let Some(last) = count.checked_sub(1) else {
            return vec![Vec::new()];
        };
        let passes = self.passes.iter().filter(|it| it.pieces == count);
        let passes = passes.filter(|it| counts(it));
        let mut texts: Vec<_> = passes.filter_map(|it| self.leave_out_echo(it)).collect();

        let piece = self.pieces[last];
        if piece.heard.is_none() {
            return texts;
        }
        for before in self.combine_answers(last, counts) {
            if !piece.has_own_words() {
                texts.push(before);
                continue;
            }
            let answers = piece.answers.iter();
            texts.extend(answers.map(|it| [&before[..], it].concat()));
        }
        texts
    }

    /// The words of an answer without what this PC said, or all of them if it has other ones for that.
    fn leave_out_echo(&self, pass: &Pass) -> Option<Vec<String>> {
        self.cut_out_echo(pass).or(pass.heard.clone())
    }

    /// The same, but none if this PC's words are not in it.
    fn cut_out_echo(&self, pass: &Pass) -> Option<Vec<String>> {
        let mut rest = &pass.heard.as_ref()?[..];
        let mut theirs = Vec::new();
        let mut count = 0;
        for piece in &self.pieces[..pass.pieces] {
            let heard = piece.heard.as_deref().unwrap_or_default();
            if !piece.is_known_echo() {
                count += heard.len();
            } else if !heard.is_empty() {
                let is_here = |at: &usize| rest[*at..].starts_with(heard);
                let places = (0..rest.len()).filter(is_here);
                let place = places.min_by_key(|it| it.abs_diff(count))?;
                theirs.extend_from_slice(&rest[..place]);
                rest = &rest[place + heard.len()..];
                count = 0;
            }
        }
        theirs.extend_from_slice(rest);
        Some(theirs)
    }

    /// The words of the person in an answer, unless this PC may have said some of them too. Next to
    /// this PC's words there can only be more than in the pieces if one of theirs has none.
    fn use_theirs(&self, pass: &Pass) -> Option<Vec<String>> {
        let pieces = &self.pieces[..pass.pieces];
        if !pieces.iter().any(|it| it.is_known_echo()) {
            return self.use_whole(pass);
        }
        let mut own = 0;
        let mut has_silence = false;
        let mut is_doubtful = false;
        for piece in pieces.iter().filter(|it| !it.is_known_echo()) {
            let count = piece.heard.as_ref().map_or(0, Vec::len);
            own += count;
            has_silence |= count == 0;
            is_doubtful |= piece.is_over_sound || piece.is_warned();
        }
        let can_have_more = has_silence && !is_doubtful;
        let theirs = self.cut_out_echo(pass);
        theirs.filter(|it| can_have_more || it.len() <= own)
    }

    /// Everybody who said "stop" wants it to count, also if another answer about the same recording
    /// has different words.
    fn list_stops(&self) -> Vec<Vec<String>> {
        let passes = self.passes.iter();
        let about_everything = passes.filter(|it| it.pieces == self.pieces.len());
        let texts = about_everything.filter_map(|it| self.use_theirs(it));
        let in_parts = self.combine_answers(self.pieces.len(), &|it| self.use_theirs(it).is_some());
        texts
            .chain(in_parts)
            .filter(|it| read_command(it) == Some(Command::Stop))
            .collect()
    }

    /// The words of an answer, unless this PC may have said some of them.
    fn use_whole(&self, pass: &Pass) -> Option<Vec<String>> {
        let whole = pass.heard.clone()?;
        let pieces = &self.pieces[..pass.pieces];
        let heard = pieces.iter().filter_map(|piece| piece.heard.clone());
        let heard: Vec<_> = heard.flatten().collect();
        let has_more = whole.len() > heard.len() || is_nothing(&heard) && !is_nothing(&whole);
        let is_doubtful = |piece: &&Piece| {
            piece.is_known_echo() || has_more && (piece.is_over_sound || piece.is_warned())
        };
        (!pieces.iter().any(is_doubtful)).then_some(whole)
    }

    /// Every text that the order may go out with. If the last request was answered twice, that can be
    /// either answer.
    pub fn list_texts(&self) -> Vec<Vec<String>> {
        let last = self.find_whole().map(|it| it.asked);
        let passes = self.passes.iter().filter(|it| Some(it.asked) == last);
        let wholes = passes.filter_map(|it| self.use_whole(it));
        self.join_pieces().into_iter().chain(wholes).collect()
    }

    /// Whether an order can go out with these words instead of the pieces' own ones. Where two
    /// answers about a piece have as many words, nobody can tell which of them is right.
    pub fn is_as_good(&self, words: &[String]) -> bool {
        let mut rest = words;
        let pieces = self.pieces.iter().filter(|it| !it.is_known_echo());
        for piece in pieces {
            let Some(heard) = &piece.heard else {
                return false;
            };
            let Some((next, others)) = rest.split_at_checked(heard.len()) else {
                return false;
            };
            if !piece.answers.iter().any(|it| it == next) {
                return false;
            }
            rest = others;
        }
        rest.is_empty()
    }

    /// Every answer that was not made up, and how many pieces it is about.
    fn list_answers(&self) -> Vec<(usize, Vec<String>)> {
        let pieces = self.pieces.iter().filter(|it| !it.is_known_echo());
        let in_pieces = pieces.filter_map(|it| it.heard.clone()).flatten();
        let passes = self.passes.iter().filter(|it| !it.is_made_up);
        // Whatever this PC said itself may be the person's too, but nobody can know that.
        let passes = passes.filter_map(|it| {
            let echoes = self.pieces[..it.pieces].iter();
            let echoes = echoes.filter(|it| it.is_known_echo());
            let echoed: Vec<_> = echoes.flat_map(|it| it.words.clone()).collect();
            Some((it.pieces, list_missing(it.heard.as_ref()?, &echoed)))
        });
        std::iter::once((self.pieces.len(), in_pieces.collect()))
            .chain(passes)
            .collect()
    }

    /// What the person really said, as far as any answer about it has reached GRUVE.
    fn list_known_words(&self) -> Vec<String> {
        let mut known: Vec<String> = Vec::new();
        for (pieces, heard) in self.list_answers() {
            let theirs = self.pieces[..pieces]
                .iter()
                .filter(|it| !it.is_known_echo());
            let said: Vec<_> = theirs.flat_map(|it| it.words.clone()).collect();
            let unheard = list_missing(&said, &heard);
            let is_right = list_missing(&said, &unheard);
            known.extend(list_missing(&is_right, &known));
        }
        known
    }

    /// Whether this text leaves out something that GRUVE knows. If the recogniser made it up,
    /// nobody could tell. Nor could anybody if it has different words, but as many of them as
    /// any answer.
    pub fn loses_words(&self, text: &[String]) -> bool {
        let passes = self.passes.iter();
        let mut wholes = passes.filter(|it| it.pieces == self.pieces.len());
        let is_made_up = wholes.any(|it| it.is_made_up && it.heard.as_deref() == Some(text));
        let count = |pieces: &[&Piece]| {
            let heard = pieces.iter().filter_map(|it| it.heard.as_ref());
            heard.flatten().count()
        };
        // An answer can have what this PC said itself, which is not theirs.
        let pieces = self.pieces.iter().copied();
        let echoed: Vec<_> = pieces.filter(|it| it.is_known_echo()).collect();
        let is_all_echo = |it: &Pass| self.pieces[..it.pieces].iter().all(|it| it.is_known_echo());
        let passes = self.passes.iter();
        let passes = passes.filter(|it| !it.is_made_up && !is_all_echo(it));
        let longest = passes
            .filter_map(|it| Some(it.heard.as_ref()?.len() + count(&self.pieces[it.pieces..])))
            .chain([count(&self.pieces)])
            .max();
        let is_shorter = longest.is_some_and(|it| text.len() + count(&echoed) < it);
        let is_missing = !list_missing(&self.list_known_words(), text).is_empty();
        !is_made_up && is_shorter && is_missing
    }

    /// Whether nobody has heard a word, and nobody still listens to the recording.
    pub fn has_nothing(&self, now_ms: u64) -> bool {
        let is_all_known =
            |text: &[String]| is_nothing(&self.list_known_words()) || !self.loses_words(text);
        let pieces = self.join_pieces();
        pieces.is_some_and(|it| is_nothing(&it) && is_all_known(&it))
            && self.find_usable_whole().is_none_or(|it| is_nothing(&it))
            && (!self.is_whole_awaited(now_ms) || self.pieces.iter().all(|it| it.is_known_echo()))
    }

    /// Whether the answer about the whole recording is still in time.
    fn is_whole_awaited(&self, now_ms: u64) -> bool {
        self.find_whole().is_some_and(|it| it.is_awaited(now_ms))
    }

    /// Whether every piece has its text, and that or the whole recording says "stop" and nothing
    /// else.
    pub fn is_stop_known(&self) -> bool {
        let is_any_made_up = self.passes.iter().any(|it| it.is_made_up);
        let count = self.join_pieces().map_or(0, |it| it.len());
        let whole = self.find_usable_whole();
        // With fewer words than the pieces it proves nothing.
        let whole = whole.filter(|it| !is_any_made_up && it.len() >= count);
        let stops = self.list_stops().into_iter();
        let stops = stops.filter(|it| !is_any_made_up && it.len() >= count);
        let mut texts = self.join_pieces().into_iter().chain(whole).chain(stops);
        !self.is_going_on()
            && self.pieces.iter().all(|it| it.heard.is_some())
            && texts.any(|it| read_command(&it) == Some(Command::Stop) && !self.loses_words(&it))
    }

    /// The command that the pieces make up, and the pieces in which it was said. A "thank you" or
    /// GRUVE's name after it is no part of it.
    fn find_in_pieces(&self) -> Option<(Command, Vec<&Piece>)> {
        let command = read_command(&self.join_pieces()?)?;
        let pieces = self.pieces.iter().copied();
        let mut places: Vec<_> = pieces.filter(|it| it.has_own_words()).collect();
        let is_courtesy = |piece: &Piece| {
            let mut words = piece.heard.iter().flatten();
            words.all(|word| ["thank", "you", "computer"].contains(&word.as_str()))
        };
        while places.last().is_some_and(|last| is_courtesy(last)) {
            places.pop();
        }
        Some((command, places))
    }

    /// The first and the last place where the words of the command can have begun, without what led in
    /// to them. If only the whole recording has all of them, the first one can still be the end of a
    /// piece.
    fn find_beginnings_of(&self, command: Command) -> Option<(&Piece, &Piece)> {
        let first_word = match command {
            Command::NeverMind => Some("never"),
            Command::TryAgain => Some("try"),
            Command::Fresh => Some("fresh"),
            _ => None,
        };
        let ends_with_it = |piece: &&&Piece| {
            let last = piece.heard.as_ref().and_then(|it| it.last());
            first_word.is_some() && last.map(String::as_str) == first_word
        };
        let is_in_pieces = self.find_in_pieces().map(|(it, _)| it) == Some(command);
        let begun: Vec<_> = self.pieces.iter().filter(ends_with_it).collect();
        if let ([first, ..], [.., last], false) = (&begun[..], &begun[..], is_in_pieces) {
            return Some((first, last));
        }
        let places = self.list_places_of(command);
        let says_it = |begin: &usize| {
            let theirs = places[*begin..].iter().filter(|it| !it.is_known_echo());
            let heard = theirs.filter_map(|it| it.heard.clone());
            read_command(&heard.flatten().collect::<Vec<_>>()) == Some(command)
        };
        let begin = (0..places.len()).rfind(says_it);
        // Somebody can say it again behind the end of the first time.
        let has_word = |piece: &&&Piece| {
            let mut words = piece.heard.iter().flatten();
            let is_theirs = !piece.is_known_echo();
            is_theirs && words.any(|word| Some(word.as_str()) == first_word.or(Some("stop")))
        };
        let last_time = |begin: usize| places[begin..].iter().rfind(has_word);
        let place = begin.map(|it| *last_time(it).unwrap_or(&places[it]));
        let place = place.map(|it| (it, it));
        let last = self.find_last_answer_with(command);
        let last = last.and_then(|it| self.find_last_of(it));
        let last = last.or(places.last().copied());
        place.or(places.first().copied().zip(last))
    }

    /// The person's last piece among the first ones.
    fn find_last_of(&self, pieces: usize) -> Option<&Piece> {
        let mut pieces = self.pieces[..pieces].iter().copied();
        pieces.rfind(|it| !it.is_known_echo())
    }

    /// The beginning of the last piece in which somebody can have said the command once more, because
    /// an answer has it more often than the pieces until then have it.
    fn find_last_repetition(&self, command: Command, known_until: u64) -> u64 {
        let phrase: &[&str] = match command {
            Command::Stop => &["stop"],
            Command::NeverMind => &["never", "mind"],
            Command::Fresh => &["fresh", "conversation"],
            _ => return 0,
        };
        let count = |words: &[String], end: usize| {
            let begins = |at: &usize| phrase.iter().eq(words[*at..].iter().take(phrase.len()));
            (0..end).filter(begins).count()
        };
        let mut words = Vec::new();
        let mut end = 0;
        for piece in self.pieces.iter().filter(|it| !it.is_known_echo()) {
            words.extend(piece.heard.clone().unwrap_or_default());
            if piece.began <= known_until {
                end = words.len();
            }
        }
        let known = count(&words, end);
        let passes = self.passes.iter().filter(|it| {
            let words = self.use_theirs(it);
            words.is_some_and(|it| {
                read_command(&it) == Some(command) && count(&it, it.len()) > known.max(1)
            })
        });
        let last = passes.filter_map(|it| Some(self.find_last_of(it.pieces)?.began));
        let last = last.max();
        last.unwrap_or(0)
    }

    /// So many pieces had been said when an answer first had all of the command, or when it had it
    /// once more than any before.
    fn find_last_answer_with(&self, command: Command) -> Option<usize> {
        let answers = self.passes.iter();
        let answers = answers.filter_map(|it| Some((it.pieces, self.leave_out_echo(it)?)));
        let mut answers: Vec<_> = answers
            .filter(|(_, words)| read_command(words) == Some(command))
            .collect();
        answers.sort_by_key(|(pieces, _)| *pieces);
        let (mut pieces, mut words) = answers.first().cloned()?;
        for (later, longer) in answers {
            if longer.len() > words.len() && read_command(&longer[words.len()..]) == Some(command) {
                (pieces, words) = (later, longer);
            }
        }
        Some(pieces)
    }

    /// Nobody can tell in which piece a command was said that only the whole recording has.
    fn list_places_of(&self, command: Command) -> Vec<&Piece> {
        match self.find_in_pieces() {
            Some((it, places)) if it == command => places,
            _ => self.pieces.clone(),
        }
    }

    pub fn list_commands(&self) -> Vec<Said> {
        let mut texts = self.list_texts();
        texts.extend(self.list_stops());
        let commands = texts.iter().filter_map(|text| read_command(text));
        let said = commands.filter_map(|command| {
            let (first, last) = self.find_beginnings_of(command)?;
            let mut others = texts.iter().map(|text| read_command(text));
            Some(Said {
                command,
                began: last.began.max(self.given),
                began_first: first.began.max(self.given),
                said_last: self
                    .find_last_repetition(command, last.began)
                    .max(last.began.max(self.given)),
                is_certain: others.all(|it| it == Some(command)),
            })
        });
        said.collect()
    }

    /// The call for a fresh conversation in front of the first order in it. Somebody can say it once
    /// more, and then everything before that is over.
    pub fn find_fresh_call(&self) -> Option<Said> {
        let texts = self.list_texts();
        let has_order = |text: &Vec<String>| find_first_order(text).is_some();
        texts.iter().find(|text| has_order(text))?;
        let is_word_of_order = |piece: &&&Piece| {
            let mut words = piece.heard.iter().flatten();
            piece.has_own_words() && words.any(|word| word != "computer" && word != "yes")
        };
        let has_call = |piece: &&&Piece| piece.heard.iter().flatten().any(|word| word == "fresh");
        let first = self.pieces.iter().find(is_word_of_order);
        let place = first.filter(has_call).or(self.pieces.first())?;
        let is_call = |piece: &&&Piece| {
            let heard = piece.heard.as_deref();
            heard.and_then(read_command) == Some(Command::Fresh)
        };
        let last_call = self.pieces.iter().rfind(is_call).map(|it| it.began);
        Some(Said {
            command: Command::Fresh,
            began: place.began.max(self.given),
            began_first: place.began.max(self.given),
            said_last: place.began.max(last_call.unwrap_or(0)).max(self.given),
            is_certain: texts.iter().all(has_order),
        })
    }

    /// Whether the command was said while this question was the open one.
    pub fn is_about(&self, command: Command, ask: AskId) -> bool {
        is_said_to(&self.list_places_of(command), ask)
    }

    /// Whether every answer that the recogniser ever gave agrees that this was a yes, and none is
    /// missing that could still come in time. An answer can also have only a part of the yes.
    pub fn is_clear_yes(&self, now_ms: u64) -> bool {
        let is_yes = |words: &[String]| read_command(words) == Some(Command::Approve);
        let texts: Vec<_> = self.list_texts();
        let yeses: Vec<_> = texts.iter().filter(|it| is_yes(it)).collect();
        let agrees = |words: &[String]| {
            let is_part = |yes: &&Vec<String>| list_missing(words, yes).is_empty();
            is_nothing(words)
                || is_yes(words)
                || read_command(words).is_none() && yeses.iter().any(is_part)
        };
        let mut in_pieces = self.pieces.iter().flat_map(|it| &it.answers);
        let mut passes = self.passes.iter();
        let is_in_time = |it: &Pass| now_ms < it.asked_ms + IN_TIME_MS;
        let is_any_in_time = self.passes.last().is_some_and(is_in_time);
        !self.pieces.iter().any(|it| it.is_awaited(now_ms))
            && in_pieces.all(|it| agrees(it))
            && passes.all(|it| {
                !(is_any_in_time && it.is_unanswered())
                    && agrees(&self.leave_out_echo(it).unwrap_or_default())
            })
    }

    /// Whether GRUVE's name is in the yes in every way in which the recording was ever understood.
    fn is_named_everywhere(&self) -> bool {
        let is_named_yes =
            |words: &[String]| is_named(words) && read_command(words) == Some(Command::Approve);
        let texts = self.combine_answers(self.pieces.len(), &|_| true);
        // With a gap, nobody can tell to which words the name belonged.
        let answers = self.pieces.iter().flat_map(|it| it.answers.iter().cloned());
        let passes = self.passes.iter();
        let mut answers = answers.chain(passes.filter_map(|it| self.leave_out_echo(it)));
        let has_gap = self.pieces.iter().any(|it| it.heard.is_none());
        if has_gap && answers.any(|it| !it.is_empty() && !is_named(&it)) {
            return false;
        }
        // Whoever heard nothing at all knows nothing about it.
        let mut texts = texts.iter().filter(|it| !it.is_empty());
        texts.all(|it| is_named_yes(it))
    }

    /// Whether the person said yes to this question. What cannot be undone needs GRUVE's name, and
    /// everything else needs it if this PC may have said it. The name has to be said to the same
    /// question. Whatever follows does not matter.
    pub fn is_yes_to(&self, ask: AskId, is_serious: bool) -> bool {
        let allows = |words: &[String], pieces: &[&Piece]| {
            let is_theirs = || pieces.iter().all(|it| it.is_surely_theirs());
            read_command(words) == Some(Command::Approve)
                && is_said_to(pieces, ask)
                && (is_named(words) && self.is_named_everywhere() || !is_serious && is_theirs())
        };
        let pieces = self.pieces.iter().copied();
        let pieces: Vec<_> = pieces.filter(|it| it.has_own_words()).collect();
        let in_pieces = (1..=pieces.len()).any(|count| {
            let heard = pieces[..count].iter().flat_map(|it| &it.heard);
            allows(
                &heard.flatten().cloned().collect::<Vec<_>>(),
                &pieces[..count],
            )
        });
        // If only the whole recording has it, it can have been any piece.
        in_pieces
            || self
                .find_usable_whole()
                .is_some_and(|it| allows(&it, &self.pieces))
    }
}
