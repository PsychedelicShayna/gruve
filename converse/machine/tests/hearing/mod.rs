//! What was really said and by whom, and what GRUVE got to hear of it. The recogniser can miss
//! words or make some up, so these are two different things.

use gruve_events::{AskId, Command, Rest, SegId, UttId, Witness};

/// "Yes", "never mind" and "try again" wait so long for every answer that is still to come.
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

/// A final answer about one piece.
pub struct Final {
    pub rev: u32,
    pub words: Vec<String>,
    pub witness: Witness,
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
    /// The last one with which it can have begun, as far as the machine can know.
    pub began_last: u64,
    pub began_ms: u64,
    /// The sample behind its last word.
    pub to: u64,
    /// The PC made sound at some moment of it.
    pub is_over_sound: bool,
    pub is_going_on: bool,
    /// GRUVE died or the microphone was lost while it went on, so nobody has told where it ends.
    pub is_cut: bool,
    /// The listener has fallen silent, and tells of the end much too late.
    pub is_end_withheld: bool,
    /// The listener has told that it began.
    pub is_noticed: bool,
    /// The order that it is a part of.
    pub order: Option<UttId>,

    /// Its final text as GRUVE knows it. Empty if the recogniser found no words.
    pub heard: Option<Vec<String>>,
    pub finals: Vec<Final>,
    /// Every final text that was not from this PC, also those that did not count.
    pub answers: Vec<Vec<String>>,
    /// Those of them that no newer answer took for this PC.
    pub counting: Vec<Vec<String>>,
    /// When it had words of the person for the first time.
    pub first_words_ms: Option<u64>,
    /// The newest answer or the one that counts is not sure that the person said it.
    pub is_doubted: bool,
    pub requests: Vec<Request>,
    pub rev: Option<u32>,
    pub is_heard_as_echo: bool,
    /// A draft said that it may be from this PC.
    pub is_draft_warned: bool,
    /// Nobody told of any words here, but there may be some between the last ones and the key, because
    /// GRUVE died before it could know.
    pub is_untold_end: bool,
}

impl Piece {
    pub fn is_known_echo(&self) -> bool {
        self.is_heard_as_echo
    }

    /// Something speaks against the person, or nobody knows.
    fn is_warned(&self) -> bool {
        match self.heard {
            Some(_) => self.is_doubted,
            None => self.is_draft_warned,
        }
    }

    /// Every answer about it.
    fn list_heard(&self) -> impl Iterator<Item = &Vec<String>> {
        self.counting.iter().chain(&self.heard)
    }

    /// In whatever order the answers come, one with fewer words does not take back what another one
    /// had. Only a newer one that takes it for this PC does.
    pub fn note_final(&mut self, now_ms: u64, answer: Final) {
        if answer.witness != Witness::Echo {
            self.answers.push(answer.words.clone());
        }
        let doubt = |it: &Final| match it.witness {
            Witness::Clear => 0,
            Witness::Unknown => 1,
            Witness::Echo => 2,
        };
        self.finals.push(answer);
        self.finals.sort_by_key(|it| (it.rev, doubt(it)));

        let last_echo = self
            .finals
            .iter()
            .rposition(|it| it.witness == Witness::Echo);
        let counting = &self.finals[last_echo.map_or(0, |it| it + 1)..];
        self.counting = counting.iter().map(|it| it.words.clone()).collect();
        self.is_heard_as_echo = counting.is_empty();
        let mut best: Option<&Final> = None;
        for answer in counting {
            let is_better = best.is_none_or(|best| {
                let (known, count) = (best.words.len(), answer.words.len());
                count > known || count == known && answer.rev > best.rev
            });
            best = if is_better { Some(answer) } else { best };
        }
        let newest = self.finals.last();
        let best = best.or(newest);
        let mut deciding = best.into_iter().chain(newest);
        self.is_doubted = deciding.any(|it| it.witness != Witness::Clear);
        self.heard = best.map(|it| it.words.clone());
        if self.has_own_words() {
            self.first_words_ms.get_or_insert(now_ms);
        }
    }

    fn has_own_words(&self) -> bool {
        !self.is_known_echo() && self.heard.as_ref().is_some_and(|heard| !heard.is_empty())
    }

    pub fn cut_off(&mut self) {
        self.is_cut |= self.is_going_on;
        self.is_going_on = false;
    }

    /// Whoever would have answered is gone, and so is the person's place in the sentence.
    pub fn lose_answers(&mut self) {
        self.cut_off();
        for request in &mut self.requests {
            request.is_answered = true;
        }
    }

    fn is_surely_theirs(&self) -> bool {
        self.heard.is_some() && !self.is_doubted && !self.is_over_sound
    }
}

#[derive(Default)]
pub struct Order {
    /// The words, if it was typed.
    pub typed: Option<Vec<String>>,
    /// The newest sample when the key began it.
    pub pressed: u64,
    /// When that really was.
    pub pressed_ms: u64,
    /// This PC made sound while it was recorded.
    pub is_over_sound: bool,
    /// It made some after that. If the order goes on, that is in the recording too.
    pub is_sound_behind_it: bool,
    pub pieces: Vec<SegId>,
    /// The event with which it was given, or given again.
    pub given: u64,
    /// The first of them. Sending a recording again makes nothing newer that was said in it.
    pub first_given: u64,
    pub rest: Option<Rest>,
    pub was_kept: bool,
    /// The words that it had after a restart, and the last event before that.
    pub restored: Option<(u64, Vec<String>)>,
    pub is_sent: bool,
    pub times_sent: usize,
    /// The event with which it was sent last.
    pub sent: u64,

    /// The last event before the microphone was lost, if nobody had told of everything by then.
    pub lost: Option<u64>,
    /// Every time the recording so far was given to the recogniser.
    pub passes: Vec<Pass>,
    /// The event with which it was kept.
    pub kept: u64,
    /// The last event with an answer about it.
    pub answered: u64,

    /// When it waited to be sent, and when it was kept: from one event until before another.
    pub waiting: Vec<(u64, u64)>,
    pub resting: Vec<(u64, u64)>,
    /// What the recording can mean by now, and since when.
    pub meanings: Vec<(Command, u64)>,
}

/// The last time that it began and was still so with one of these events or in between.
fn find_since(times: &[(u64, u64)], first: u64, last: u64) -> Option<u64> {
    let mut times = times.iter();
    let time = times.rfind(|(from, until)| *from <= last && first < *until)?;
    Some(time.0)
}

fn end_last(times: &mut [(u64, u64)], seq: u64) {
    if let Some((_, until)) = times.last_mut() {
        *until = seq.min(*until);
    }
}

impl Order {
    /// Whether somebody listened to the whole recording again after it was kept.
    pub fn is_heard_since_kept(&self) -> bool {
        let is_heard = |it: &Pass| it.asked > self.kept && it.heard.is_some();
        self.was_kept && self.passes.iter().any(is_heard)
    }

    pub fn begin_to_wait(&mut self, seq: u64) {
        self.stop_all(seq);
        self.waiting.push((seq, u64::MAX));
    }

    pub fn begin_to_rest(&mut self, seq: u64) {
        self.stop_all(seq);
        self.resting.push((seq, u64::MAX));
    }

    /// It is sent, dropped or done.
    pub fn stop_all(&mut self, seq: u64) {
        end_last(&mut self.waiting, seq);
        end_last(&mut self.resting, seq);
    }

    /// Whoever would have answered is gone.
    pub fn lose_answers(&mut self) {
        for pass in self.passes.iter_mut().filter(|it| it.is_unanswered()) {
            pass.has_failed = true;
        }
    }

    /// It was a command or a noise.
    fn is_no_order(&self) -> bool {
        match self.rest {
            Some(Rest::Empty) => true,
            // It can have gone out before with other words.
            Some(Rest::Done) => !self.is_sent,
            _ => false,
        }
    }

    /// The last time that it began to wait and still waited with one of these events or in between.
    pub fn find_waiting_since(&self, first: u64, last: u64) -> Option<u64> {
        let since = find_since(&self.waiting, first, last);
        since.filter(|_| !self.is_no_order())
    }

    pub fn find_kept_since(&self, first: u64, last: u64) -> Option<u64> {
        find_since(&self.resting, first, last)
    }
}

/// The recording so far, recognised in one go. If a request is answered twice with different words,
/// there is one for each answer, and the first answer is the last of them.
#[derive(Clone)]
pub struct Pass {
    /// The event for which it was asked.
    pub asked: u64,
    pub asked_ms: u64,
    /// Whatever began before this moment was in the recording.
    pub until_ms: u64,
    /// How many of its pieces that are.
    pub pieces: usize,
    /// How many GRUVE knew when it asked, and of how many it knew that they were over.
    pub pieces_known: usize,
    pub pieces_over: usize,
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
    /// Any of them has a "don't". Then nothing is taken back or sent.
    pub is_denied: bool,
}

/// What GRUVE knows about the words of one spoken order.
pub struct Hearing<'a> {
    pub pieces: Vec<&'a Piece>,
    pub passes: &'a [Pass],
    pub meanings: &'a [(Command, u64)],
    /// The event with which the key was pressed.
    pub given: u64,
    /// The last event with which its recording can still have gone on.
    pub ended: u64,
    /// The last event before nobody could tell any more what was said at its end.
    pub lost: Option<u64>,
    /// This PC made sound while it was recorded.
    pub is_over_sound: bool,
}

/// The words alone, as somebody would compare two texts by ear.
pub fn list_words(text: &str) -> Vec<String> {
    let text = text.replace(['’', '‘', 'ʼ', 'ʻ', '′', '´', '`', '＇'], "'");
    let text = text.replace("''", "'");
    let words = text.split(|it: char| !it.is_alphanumeric() && it != '\'');
    let words = words.map(|word| word.trim_matches('\''));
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
            ["cancel", "that", ..] => (Command::Stop, 2),
            ["yes", ..] => (Command::Approve, 1),
            ["no" | "don't", ..] => (Command::Refuse, 1),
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

/// The words with which somebody begins to say this command. Only commands that end something have
/// any here, because for the others nobody asks when they began.
fn list_first_words(command: Command) -> &'static [&'static str] {
    match command {
        Command::Stop => &["stop", "cancel"],
        Command::NeverMind => &["never"],
        Command::TryAgain => &["try"],
        Command::Fresh => &["fresh"],
        _ => &[],
    }
}

fn count_first_words(words: &[String], command: Command) -> usize {
    let first_words = list_first_words(command);
    let is_first = |word: &&String| first_words.contains(&word.as_str());
    words.iter().filter(is_first).count()
}

/// Where this command begins and is said to its end.
fn find_whole_commands(words: &[String], command: Command) -> Vec<usize> {
    let first_words = list_first_words(command);
    let is_whole = |at: &usize| {
        let rest = &words[*at..];
        let mut lengths = 1..=rest.len().min(2);
        first_words.contains(&rest[0].as_str())
            && lengths.any(|it| read_command(&rest[..it]) == Some(command))
    };
    (0..words.len()).filter(is_whole).collect()
}

/// The first of the words that this word of the text can stand for, if as few as possible differ.
fn find_counterpart(text: &[String], at: usize, words: &[String]) -> Option<usize> {
    let count = |place: &usize| {
        let differs = usize::from(text[at] != words[*place]);
        let before = count_differences(&text[..at], &words[..*place]);
        differs + before + count_differences(&text[at + 1..], &words[place + 1..])
    };
    (0..words.len()).min_by_key(count)
}

/// How many words have to be put in, left out or replaced to turn one text into the other.
fn count_differences(one: &[String], other: &[String]) -> usize {
    let mut table = vec![vec![0; other.len() + 1]; one.len() + 1];
    for left in 0..=one.len() {
        for right in 0..=other.len() {
            table[left][right] = match (left, right) {
                (0, _) => right,
                (_, 0) => left,
                _ => {
                    let differs = usize::from(one[left - 1] != other[right - 1]);
                    let kept = table[left - 1][right - 1] + differs;
                    let shorter = table[left - 1][right].min(table[left][right - 1]);
                    kept.min(shorter + 1)
                }
            };
        }
    }
    table[one.len()][other.len()]
}

/// Whether any word can be no part of this command and nothing around it.
fn has_order_words(words: &[String], command: Command) -> bool {
    let around = ["computer", "thank", "you", "yes", "no"];
    let mut words = words.iter();
    words.any(|word| !around.contains(&word.as_str()) && !is_part(word, command))
}

fn is_part(word: &str, command: Command) -> bool {
    let parts = match command {
        Command::Stop => ["stop", "cancel", "that"].as_slice(),
        Command::NeverMind => &["never", "mind"],
        Command::TryAgain => &["try", "again"],
        Command::Fresh => &["fresh", "conversation"],
        _ => &[],
    };
    parts.contains(&word)
}

fn is_denial(word: &str) -> bool {
    word.ends_with("n't") || ["dont", "not", "never", "cannot", "without"].contains(&word)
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
        let mut pieces = self.pieces.iter();
        pieces.any(|piece| piece.is_going_on && !piece.is_end_withheld)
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
    fn combine_answers(
        &self,
        count: usize,
        list: &dyn Fn(&Piece) -> Vec<Vec<String>>,
        counts: &dyn Fn(&Pass) -> bool,
    ) -> Vec<Vec<String>> {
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
        for before in self.combine_answers(last, list, counts) {
            if !piece.has_own_words() {
                texts.push(before.clone());
            }
            let answers = list(piece);
            let answers = answers.iter();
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
        let mut is_doubtful = self.is_from_silence(pieces);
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
        // It does not wait for an end that nobody told of.
        let told = self.pieces.iter().filter(|it| !it.is_untold_end).count();
        let in_parts = self.combine_answers(told, &|it| it.counting.clone(), &|it| {
            self.use_theirs(it).is_some()
        });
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
        if has_more && self.is_from_silence(pieces) {
            return None;
        }
        // Somebody was cut off. Then more words are theirs, unless this PC surely made a sound.
        let is_unfinished =
            |it: &&Piece| it.is_cut && it.heard.is_none() && !it.is_over_sound && !it.is_warned();
        let has_unfinished = pieces.iter().any(is_unfinished);
        let is_near_sound = |piece: &Piece| match has_unfinished {
            true => piece.is_over_sound || piece.is_heard_as_echo,
            false => piece.is_over_sound || piece.is_warned(),
        };
        let is_doubtful =
            |piece: &&Piece| piece.is_known_echo() || has_more && is_near_sound(piece);
        (!pieces.iter().any(is_doubtful)).then_some(whole)
    }

    /// Whether a piece tells when at least some of these words were said. GRUVE's name alone tells
    /// nothing about the other words.
    pub fn has_place_for(&self, sent: &[String]) -> bool {
        let heard = self.pieces.iter().filter_map(|it| it.heard.as_deref());
        let mut heard = heard.filter(|it| !it.is_empty());
        heard.any(|it| !is_nothing(it) || is_nothing(sent))
    }

    /// Whether the words of an answer about these pieces can be from this PC because no piece has any.
    fn is_from_silence(&self, pieces: &[&Piece]) -> bool {
        let mut theirs = pieces.iter().filter(|it| !it.is_known_echo());
        let has_words = theirs.any(|it| it.heard.as_ref().is_some_and(|it| !is_nothing(it)));
        self.is_over_sound && !has_words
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
            if !piece.counting.iter().any(|it| it == next) {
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
        let is_missing = !list_missing(&self.list_known_words(), text).is_empty();
        !is_made_up && self.has_fewer_words(text) && is_missing
    }

    /// Whether any answer, together with the pieces behind it, had more words than this text.
    fn has_fewer_words(&self, text: &[String]) -> bool {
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
        longest.is_some_and(|it| text.len() + count(&echoed) < it)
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

    /// Whether its last words may have been lost with the microphone, and nobody has heard the whole
    /// recording since then.
    fn is_end_unknown(&self) -> bool {
        let is_heard = |lost| {
            let mut passes = self.passes.iter();
            passes.any(|it| it.asked > lost && it.heard.is_some())
        };
        self.lost.is_some_and(|lost| !is_heard(lost))
    }

    /// Whether every piece has its text, and that or the whole recording says "stop" and nothing
    /// else.
    pub fn is_stop_known(&self) -> bool {
        let is_any_made_up = self.passes.iter().any(|it| it.is_made_up);
        let count = self.join_pieces().map_or(0, |it| it.len());
        // With fewer words than the pieces, or than an earlier answer and the pieces behind it, it
        // proves nothing.
        let proves_it =
            |it: &Vec<String>| !is_any_made_up && it.len() >= count && !self.has_fewer_words(it);
        let whole = self.find_usable_whole().filter(proves_it);
        let stops = self.list_stops().into_iter().filter(proves_it);
        let mut texts = self.join_pieces().into_iter().chain(whole).chain(stops);
        !self.is_going_on()
            && !self.is_end_unknown()
            && !self.has_words_of_a_silent_echo()
            && self.pieces.iter().all(|it| it.heard.is_some())
            && texts.any(|it| read_command(&it) == Some(Command::Stop) && !self.loses_words(&it))
    }

    /// Whether an answer has words of a piece that was heard as this PC without any. Then GRUVE cannot
    /// know that they are not the person's.
    fn has_words_of_a_silent_echo(&self) -> bool {
        self.passes.iter().any(|pass| {
            let heard = pass.heard.as_deref().unwrap_or_default();
            let pieces = self.pieces[..pass.pieces].iter();
            let echoes = pieces.filter(|it| it.is_known_echo());
            let mut silent = echoes.filter(|it| it.heard.as_ref().is_none_or(Vec::is_empty));
            silent.any(|it| it.words.iter().any(|word| heard.contains(word)))
        })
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

    /// The pieces of the person, and how often this command begins in each of them, by the answer
    /// that has it most often.
    fn count_in_pieces(&self, command: Command) -> Vec<(usize, &Piece)> {
        let theirs = self.pieces.iter().filter(|it| !it.is_known_echo());
        let count = |piece: &Piece| {
            let answers = piece.counting.iter().chain(&piece.heard);
            let counts = answers.map(|it| count_first_words(it, command));
            counts.max().unwrap_or(0)
        };
        theirs.map(|it| (count(it), *it)).collect()
    }

    /// The first and the last place where the command can have begun, as far as the texts of the
    /// pieces tell. If none of them has it, an answer about several tells until when.
    fn find_beginnings_of(&self, command: Command, text: &[String]) -> Option<(&Piece, &Piece)> {
        let theirs = self.pieces.iter().copied();
        let theirs: Vec<_> = theirs.filter(|it| !it.is_known_echo()).collect();
        let has_it = |piece: &&&Piece| {
            let heard = piece.heard.as_deref().unwrap_or_default();
            count_first_words(heard, command) > 0
        };
        // The last time counts if nobody ever heard anything but the command.
        let last = theirs.iter().rfind(has_it).copied();
        if self.has_only(command, &theirs) {
            let is_whole = |words: &Vec<String>| !find_whole_commands(words, command).is_empty();
            let said = theirs.iter().rfind(|it| it.list_heard().all(is_whole));
            if let (Some(said), Some(last)) = (said, last) {
                return Some((said, last));
            }
        }

        let counts = self.count_in_pieces(command);
        let begun = counts.iter().position(|(count, _)| *count > 0);
        let first = begun.map_or(0, |begun| {
            self.find_first_place(command, text, &theirs, begun)
        });
        let last = last.or_else(|| self.find_in_passes(command, 0));
        Some((theirs.get(first)?, last.or(theirs.last().copied())?))
    }

    /// The answers about several pieces, and how many of these pieces each is about.
    fn list_common_answers(&self) -> Vec<(usize, Vec<String>)> {
        let answers = self.passes.iter().filter_map(|pass| {
            let before = self.pieces[..pass.pieces].iter();
            let count = before.filter(|it| !it.is_known_echo()).count();
            Some((count, self.use_theirs(pass)?))
        });
        answers.collect()
    }

    fn has_only(&self, command: Command, theirs: &[&Piece]) -> bool {
        let common = self.list_common_answers();
        let mut common = common.iter().map(|(_, words)| words);
        let mut heard = theirs.iter().flat_map(|it| it.list_heard());
        theirs.iter().all(|it| it.heard.is_some())
            && common.all(|it| !has_order_words(it, command))
            && heard.all(|it| !has_order_words(it, command))
    }

    /// The earliest piece in which anybody heard the command begin.
    fn find_first_place(
        &self,
        command: Command,
        text: &[String],
        theirs: &[&Piece],
        begun: usize,
    ) -> usize {
        let first_words = list_first_words(command);
        let mut place = begun;
        let mut common = self.list_common_answers();
        common.push((theirs.len(), text.to_vec()));
        for (count, answer) in common {
            let is_first = |it: &String| first_words.contains(&it.as_str());
            let Some(at) = answer.iter().position(is_first) else {
                continue;
            };
            let mut said: Vec<(String, usize)> = Vec::new();
            for (nth, piece) in theirs[..count].iter().enumerate() {
                let words = piece.heard.clone().unwrap_or(vec!["?".to_owned()]);
                said.extend(words.into_iter().map(|word| (word, nth)));
            }
            let words: Vec<_> = said.iter().map(|(word, _)| word.clone()).collect();
            let found = find_counterpart(&answer, at, &words);
            place = place.min(found.map_or(0, |it| said[it].1));
        }
        place
    }

    /// Whether anybody heard a "don't" from the person.
    fn is_denied(&self, command: Command) -> bool {
        let in_pieces = self.pieces.iter().flat_map(|it| it.answers.clone());
        let common = self.list_common_answers().into_iter();
        let mut words = in_pieces.chain(common.map(|(_, words)| words)).flatten();
        words.any(|it| is_denial(&it) && !is_part(&it, command))
    }

    /// The beginning of the last piece in which any answer has the command, or in which somebody can
    /// have said it once more, because an answer about several has it more often than the pieces.
    fn find_last_possible(&self, command: Command) -> u64 {
        let counts = self.count_in_pieces(command);
        // If no piece has a whole "stop" or "fresh conversation", nobody can tell where it was said,
        // and in doubt it ends too much.
        let is_whole = |words: &Vec<String>| !find_whole_commands(words, command).is_empty();
        let mut heard = counts.iter().flat_map(|(_, it)| it.list_heard());
        if matches!(command, Command::Stop | Command::Fresh) && !heard.any(is_whole) {
            return counts.last().map_or(0, |(_, it)| it.began_last);
        }
        let known = counts.iter().map(|(count, _)| count).sum();
        let begun = counts.iter().rfind(|(count, _)| *count > 0);
        let begun = begun.map(|(_, it)| *it);
        let last = begun.into_iter().chain(self.find_in_passes(command, known));
        last.map(|it| it.began_last).max().unwrap_or(0)
    }

    /// An answer that was asked for after the recording had ended can have the command at the end, in
    /// words that nobody told GRUVE about.
    fn find_last_in_end(&self, command: Command) -> u64 {
        let counts = self.count_in_pieces(command);
        let known: usize = counts.iter().map(|(count, _)| count).sum();
        let mut passes = self.passes.iter().filter(|it| it.asked > self.ended);
        let is_in_end = passes.any(|it| {
            let words = self.use_theirs(it);
            words.is_some_and(|words| count_first_words(&words, command) > known)
        });
        if is_in_end { self.ended } else { 0 }
    }

    /// The person's last piece when an answer about several had for the first time every beginning of
    /// this command that any of them has. None if they do not have more than these.
    fn find_in_passes(&self, command: Command, known: usize) -> Option<&Piece> {
        let mut most = known;
        let mut found = None;
        let mut passes: Vec<_> = self.passes.iter().collect();
        passes.sort_by_key(|it| it.pieces);
        for pass in passes {
            let words = self.use_theirs(pass);
            let count = words.map_or(0, |it| count_first_words(&it, command));
            if count > most {
                most = count;
                let mut pieces = self.pieces[..pass.pieces].iter();
                found = pieces.rfind(|it| !it.is_known_echo()).copied();
            }
        }
        found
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
        let commands = texts
            .iter()
            .filter_map(|text| Some((read_command(text)?, text)));
        let said = commands.filter_map(|(command, text)| {
            let mut others = texts.iter().map(|text| read_command(text));
            if self.pieces.is_empty() {
                // Only the whole recording has it, so it can have been at any time.
                return Some(Said {
                    command,
                    began: self.ended,
                    began_first: self.given,
                    said_last: self.ended,
                    is_certain: others.all(|it| it == Some(command)),
                    is_denied: self.is_denied(command),
                });
            }
            let (first, last) = self.find_beginnings_of(command, text)?;
            Some(Said {
                command,
                began: last.began.max(self.given),
                began_first: first.began.max(self.given),
                said_last: self
                    .find_last_possible(command)
                    .max(self.find_last_in_end(command))
                    .max(last.began_last)
                    .max(self.given),
                is_certain: others.all(|it| it == Some(command)),
                is_denied: self.is_denied(command),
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
        // Only GRUVE's name and a "yes" can lead in to it.
        let has_call = |piece: &&&Piece| {
            let words = piece.heard.iter().flatten();
            let words = words.skip_while(|word| ["computer", "yes"].contains(&word.as_str()));
            let words: Vec<_> = words.map(String::as_str).take(2).collect();
            ["fresh", "conversation"].starts_with(&words)
        };
        let first = self.pieces.iter().find(is_word_of_order);
        let place = first.filter(has_call).or(self.pieces.first())?;
        let is_call = |piece: &&&Piece| {
            let heard = piece.heard.as_deref();
            heard.and_then(read_command) == Some(Command::Fresh)
        };
        let last_call = self.pieces.iter().rfind(is_call).map(|it| it.began_last);
        Some(Said {
            command: Command::Fresh,
            began: place.began.max(self.given),
            began_first: place.began.max(self.given),
            said_last: place.began_last.max(last_call.unwrap_or(0)).max(self.given),
            is_certain: texts.iter().all(has_order),
            is_denied: false,
        })
    }

    /// The commands that this can be by now, each with the time since when. A piece without a text may
    /// be a noise, so a command stays as long as the known words, or an answer about several pieces,
    /// have it.
    pub fn list_meanings(&self, now_ms: u64) -> Vec<(Command, u64)> {
        let texts = self.list_texts();
        let mut possible: Vec<_> = texts.iter().map(|it| read_command(it)).collect();
        if self.pieces.iter().any(|it| it.heard.is_none()) {
            let theirs = self.pieces.iter().filter(|it| it.has_own_words());
            let known: Vec<_> = theirs.flat_map(|it| it.heard.clone()).flatten().collect();
            let passes = self.passes.iter().filter_map(|it| self.leave_out_echo(it));
            possible.extend(passes.chain([known]).map(|it| read_command(&it)));
        }

        let is_possible = |it: &&(Command, u64)| possible.contains(&Some(it.0));
        let mut meanings: Vec<_> = self.meanings.iter().filter(is_possible).copied().collect();
        for command in texts.iter().filter_map(|it| read_command(it)) {
            if !meanings.iter().any(|(known, _)| *known == command) {
                meanings.push((command, now_ms));
            }
        }
        meanings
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
        !self.is_answer_awaited(Command::Approve, now_ms)
            && in_pieces.all(|it| agrees(it))
            && passes.all(|it| agrees(&self.leave_out_echo(it).unwrap_or_default()))
    }

    /// Whether any answer is missing that could still come in time for this command. Each has its time
    /// from when it was asked for. It gets it anew when the words can first mean the command, and when
    /// somebody says more.
    pub fn is_answer_awaited(&self, command: Command, now_ms: u64) -> bool {
        let first_words = self.pieces.iter().filter_map(|it| it.first_words_ms);
        let mut meanings = self.meanings.iter();
        let since_ms = meanings.find(|(known, _)| *known == command);
        let renewed_ms = first_words.chain(since_ms.map(|(_, it)| *it)).max();

        let of_pieces = self.pieces.iter().flat_map(|it| &it.requests);
        let of_pieces = of_pieces.filter(|it| !it.is_answered).map(|it| it.asked_ms);
        let of_passes = self.passes.iter().filter(|it| it.is_unanswered());
        let mut asked = of_pieces.chain(of_passes.map(|it| it.asked_ms));
        asked.any(|it| now_ms < it.max(renewed_ms.unwrap_or(it)) + IN_TIME_MS)
    }

    /// Whether any answer had GRUVE's name.
    pub fn has_name(&self) -> bool {
        self.list_texts().iter().any(|it| is_named(it))
    }

    /// Whether GRUVE's name is in the yes in every way in which the recording was ever understood.
    fn is_named_everywhere(&self) -> bool {
        let is_named_yes =
            |words: &[String]| is_named(words) && read_command(words) == Some(Command::Approve);
        let texts = self.combine_answers(self.pieces.len(), &|it| it.answers.clone(), &|_| true);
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
            // With no words in any piece, they can also have been said before the question.
            let can_have_it =
                |it: &&Piece| it.heard.as_ref().is_none_or(|heard| !is_nothing(heard));
            // If every piece has its text, this PC can have said what none of them has.
            let known: Option<Vec<_>> = pieces.iter().map(|it| it.heard.as_ref()).collect();
            let known = known.map(|it| it.into_iter().map(Vec::len).sum::<usize>());
            let is_from_pc = self.is_over_sound && known.is_some_and(|it| it < words.len());
            read_command(words) == Some(Command::Approve)
                && pieces.iter().any(can_have_it)
                && !is_from_pc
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
