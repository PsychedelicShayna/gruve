//! What was really said and by whom, and what GRUVE got to hear of it. The recogniser can miss
//! words or make some up, so these are two different things.

use gruve_events::{AskId, Command, Rest, SegId, UttId, Witness};

/// One stretch of sound between two pauses.
pub struct Piece {
    /// Empty for a noise.
    pub words: Vec<String>,
    pub witness: Witness,
    /// The question that was the newest open one from its beginning to its end.
    pub asked: Option<AskId>,
    /// The event with which it began.
    pub began: u64,
    /// The PC made sound at some moment of it.
    pub is_over_sound: bool,
    pub is_going_on: bool,
    /// The order that it is a part of.
    pub order: Option<UttId>,

    /// Its final text as GRUVE knows it. Empty if the recogniser found no words.
    pub heard: Option<Vec<String>>,
    pub rev: Option<u32>,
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
    pub has_whole_failed: bool,
    /// The event with which it was kept.
    pub kept: u64,
}

/// The recording so far, recognised in one go.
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
}

/// A command that GRUVE may have heard.
pub struct Said {
    pub command: Command,
    /// The event with which it began, or with which the key was pressed after that.
    pub began: u64,
    /// Every answer of the recogniser says so.
    pub is_certain: bool,
}

/// What GRUVE knows about the words of one spoken order.
pub struct Hearing<'a> {
    pub pieces: Vec<&'a Piece>,
    pub passes: &'a [Pass],
    /// The event with which the key was pressed.
    pub given: u64,
    /// The recogniser gave up on the whole recording.
    pub has_whole_failed: bool,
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

/// What the words mean if they are exactly one command. GRUVE's name or a "yes" can lead in, and
/// the name or "thank you" can follow.
pub fn read_command(words: &[String]) -> Option<Command> {
    let said: Vec<_> = words.iter().map(String::as_str).collect();
    let mut begin = 0;
    let mut is_called = false;
    loop {
        let mut end = said.len();
        loop {
            match said.get(begin..end)? {
                ["stop"] => return Some(Command::Stop),
                ["never", "mind"] => return Some(Command::NeverMind),
                ["try", "again"] => return Some(Command::TryAgain),
                ["fresh", "conversation"] => return Some(Command::Fresh),
                ["yes"] => return Some(Command::Approve),
                ["no"] => return Some(Command::Refuse),
                [.., "thank", "you"] => end -= 2,
                [.., "computer"] => end -= 1,
                _ => break,
            }
        }
        match *said.get(begin)? {
            "yes" => begin += 1,
            "computer" if !is_called => {
                is_called = true;
                begin += 1;
            }
            _ => return None,
        }
    }
}

/// The first order of a fresh conversation, if the words ask for one.
pub fn find_first_order(words: &[String]) -> Option<&[String]> {
    let mut begin = 0;
    let mut is_called = false;
    loop {
        match words.get(begin)?.as_str() {
            "yes" => begin += 1,
            "computer" if !is_called => {
                is_called = true;
                begin += 1;
            }
            "fresh" if words.get(begin + 1)? == "conversation" => {
                return Some(&words[begin + 2..]);
            }
            _ => return None,
        }
    }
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
        let whole = self.find_whole()?.heard.clone()?;
        let heard = self.pieces.iter().filter_map(|piece| piece.heard.clone());
        let has_more = whole.len() > heard.flatten().count();
        let is_doubtful = |piece: &&Piece| {
            piece.is_known_echo() || has_more && (piece.is_over_sound || piece.is_warned())
        };
        (!self.pieces.iter().any(is_doubtful)).then_some(whole)
    }

    /// Every text that the order may go out with.
    pub fn list_texts(&self) -> Vec<Vec<String>> {
        let texts = self.join_pieces().into_iter();
        texts.chain(self.find_usable_whole()).collect()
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
        let is_made_up = self
            .find_whole()
            .is_some_and(|whole| whole.is_made_up && whole.heard.as_deref() == Some(text));
        let count = |pieces: &[&Piece]| {
            let heard = pieces.iter().filter_map(|it| it.heard.as_ref());
            heard.flatten().count()
        };
        // An answer can have what this PC said itself, which is not theirs.
        let pieces = self.pieces.iter().copied();
        let echoed: Vec<_> = pieces.filter(|it| it.is_known_echo()).collect();
        let passes = self.passes.iter().filter(|it| !it.is_made_up);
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
        let is_in_time = |it: &Pass| it.heard.is_none() && now_ms < it.asked_ms + 2_000;
        !self.has_whole_failed && self.find_whole().is_some_and(is_in_time)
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

    /// Nobody can tell in which piece a command was said that only the whole recording has.
    fn list_places_of(&self, command: Command) -> Vec<&Piece> {
        match self.find_in_pieces() {
            Some((it, places)) if it == command => places,
            _ => self.pieces.clone(),
        }
    }

    pub fn list_commands(&self) -> Vec<Said> {
        let texts = self.list_texts();
        let commands = texts.iter().filter_map(|text| read_command(text));
        let said = commands.filter_map(|command| {
            let began = self.list_places_of(command).last()?.began;
            let mut others = texts.iter().map(|text| read_command(text));
            Some(Said {
                command,
                began: began.max(self.given),
                is_certain: others.all(|it| it == Some(command)),
            })
        });
        said.collect()
    }

    /// The call for a fresh conversation in front of the first order in it.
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
        Some(Said {
            command: Command::Fresh,
            began: place.began.max(self.given),
            is_certain: texts.iter().all(has_order),
        })
    }

    /// Whether the command was said while this question was the open one.
    pub fn is_about(&self, command: Command, ask: AskId) -> bool {
        let places = self.list_places_of(command);
        places.iter().all(|piece| piece.asked == Some(ask))
    }

    pub fn is_named(&self) -> bool {
        self.list_texts().iter().any(|text| is_named(text))
    }

    /// Whether every answer of the recogniser agrees that this was a yes, and none is missing that
    /// could still come in time.
    pub fn is_clear_yes(&self, now_ms: u64) -> bool {
        let is_yes = |words: &[String]| read_command(words) == Some(Command::Approve);
        let agrees = |pass: &Pass| {
            let pieces = self.pieces[..pass.pieces].iter();
            let known = pieces.filter_map(|it| it.heard.clone()).flatten();
            let known: Vec<_> = known.collect();
            let heard = pass.heard.as_deref().unwrap_or_default();
            is_nothing(heard) || is_yes(heard) || heard == known
        };
        !self.is_whole_awaited(now_ms)
            && self.passes.iter().all(agrees)
            && self
                .join_pieces()
                .is_none_or(|it| is_nothing(&it) || is_yes(&it))
    }

    /// Whether the person said yes to this question, and with `is_sure` also that it was surely
    /// not this PC. Whatever they say after that does not matter.
    pub fn is_yes_to(&self, ask: AskId, is_sure: bool) -> bool {
        let is_meant =
            |piece: &Piece| piece.asked == Some(ask) && (piece.is_surely_theirs() || !is_sure);
        let pieces = self.pieces.iter().filter(|it| it.has_own_words());
        let mut words = Vec::new();
        for piece in pieces.take_while(|it| is_meant(it)) {
            words.extend(piece.heard.iter().flatten().cloned());
            if read_command(&words) == Some(Command::Approve) {
                return true;
            }
        }
        // Only the whole recording has it, so it can have been any piece.
        self.find_in_pieces()
            .is_none_or(|it| it.0 != Command::Approve)
            && self.pieces.iter().all(|it| is_meant(it))
    }
}
