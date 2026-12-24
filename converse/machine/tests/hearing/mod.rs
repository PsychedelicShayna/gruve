//! What was really said and by whom, and what GRUVE got to hear of it. The recogniser can miss
//! words or make some up, so these are two different things.

use gruve_events::{AskId, Command, Rest, SegId, UttId, Witness};

/// One stretch of sound between two pauses.
pub struct Piece {
    /// Empty for a noise.
    pub words: Vec<String>,
    pub witness: Witness,
    /// The newest open question when it began.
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
    pub is_warned: bool,
}

impl Piece {
    fn is_known_echo(&self) -> bool {
        self.heard.is_some() && self.witness == Witness::Echo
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

    /// The event with which the whole recording was given to the recogniser last.
    pub whole_asked: Option<u64>,
    pub whole: Option<Vec<String>>,
}

/// A command that GRUVE may have heard.
pub struct Said {
    pub command: Command,
    /// The event with which it began, or with which the key was pressed after that.
    pub began: u64,
}

/// What GRUVE knows about the words of one spoken order.
pub struct Hearing<'a> {
    pub pieces: Vec<&'a Piece>,
    pub whole: Option<&'a [String]>,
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

    /// The text of the whole recording, unless it can contain what this PC said itself.
    fn find_usable_whole(&self) -> Option<Vec<String>> {
        let may_be_echo = |piece: &&Piece| {
            let is_open = piece.heard.is_none() && (piece.is_over_sound || piece.is_warned);
            is_open || piece.is_known_echo()
        };
        let is_usable = !self.pieces.iter().any(may_be_echo);
        self.whole.filter(|_| is_usable).map(<[String]>::to_vec)
    }

    /// Every text that the order may go out with.
    pub fn list_texts(&self) -> Vec<Vec<String>> {
        let texts = self.join_pieces().into_iter();
        texts.chain(self.find_usable_whole()).collect()
    }

    pub fn has_nothing(&self) -> bool {
        self.join_pieces().is_some_and(|it| is_nothing(&it))
            && self.find_usable_whole().is_none_or(|it| is_nothing(&it))
    }

    /// The command that the pieces make up, and the pieces in which it was said.
    fn find_in_pieces(&self) -> Option<(Command, Vec<&Piece>)> {
        let command = read_command(&self.join_pieces()?)?;
        let pieces = self.pieces.iter().copied();
        Some((command, pieces.filter(|it| it.has_own_words()).collect()))
    }

    /// Nobody can tell in which piece a command was said that only the whole recording has.
    fn list_places_of(&self, command: Command) -> Vec<&Piece> {
        match self.find_in_pieces() {
            Some((it, places)) if it == command => places,
            _ => self.pieces.clone(),
        }
    }

    pub fn list_commands(&self) -> Vec<Said> {
        let texts = self.list_texts().into_iter();
        let commands = texts.filter_map(|text| read_command(&text));
        let said = commands.filter_map(|command| {
            let began = self.list_places_of(command).last()?.began;
            let began = began.max(self.given);
            Some(Said { command, began })
        });
        said.collect()
    }

    /// Whether the command was said while this question was the open one.
    pub fn is_about(&self, command: Command, ask: AskId) -> bool {
        let places = self.list_places_of(command);
        places.iter().all(|piece| piece.asked == Some(ask))
    }

    pub fn is_named(&self) -> bool {
        self.list_texts().iter().any(|text| is_named(text))
    }

    /// Whether the person said yes, and neither this PC nor a slip of the recogniser.
    pub fn is_sure_yes(&self) -> bool {
        let is_contradicted = self
            .join_pieces()
            .is_some_and(|it| !it.is_empty() && read_command(&it) != Some(Command::Approve));
        let places = self.list_places_of(Command::Approve);
        !is_contradicted && places.iter().all(|piece| piece.is_surely_theirs())
    }
}
