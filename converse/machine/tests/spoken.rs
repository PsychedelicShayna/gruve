//! Thousands of random conversations with a microphone. The person speaks, goes on, presses the key
//! at any moment and loses the microphone, while the recogniser fails, is late or answers twice.
//! The recogniser also misses words and makes some up. The test knows what was really said and by
//! whom, and what GRUVE got to hear of it.
//!
//! The assistant is well-behaved here, because `random.rs` is about the other kind. A failure
//! prints the conversation as a trace. `CONVERSATION` and `CONVERSATIONS` work as there.

mod dice;
mod hearing;
mod player;
mod voice;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use dice::{Dice, play_all};
use gruve_events::{
    AskId, Began, CallId, Command, EarState, Effect, Ending, Event, KeptWhy, Kind, OpenUtterance,
    Outcome, Problem, PromptId, Prompting, Purpose, Report, Rest, SegId, SpeechId, Stage, State,
    Tool, UttId, Witness, WorkerId,
};
use hearing::{
    Final, Hearing, Newest, Order, Pass, Piece, Request, Said, find_first_order, list_words,
    read_command,
};
use player::Player;
use voice::Voice;

const SAMPLES_PER_MS: u64 = 16;
/// The microphone can hear a sound of this PC a little longer than it lasts.
const LINGERS_MS: u64 = 200;
/// The newest sample that is known can be this old.
const LAG_MS: u64 = 100;
/// The beginning of speech is usually noticed within this time.
const NOTICED_MS: u64 = 5_000;
/// Nobody answers a question sooner than this.
const REACTION_MS: u64 = 200;
/// The end of speech is only noticed after a short silence.
const SILENCE_MS: u64 = 400;
/// A conversation that is still busy after so many steps never comes to rest.
const PATIENCE: usize = 4_000;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Person,
    Recogniser,
    Assistant,
    Voice,
    Worker(WorkerId),
}

struct Due {
    at_ms: u64,
    source: Source,
    cause: u64,
    event: Event,
}

struct Conversation {
    number: u64,
    /// Everything is recognised, judged and confirmed, and in good time.
    is_smooth: bool,
    /// GRUVE is killed now and then.
    has_restarts: bool,
    /// The person now and then does several things in a few hundredths of a second.
    is_hasty: bool,
    /// So many of them are still to come.
    haste: u64,
    dice: Dice,
    player: Player,
    now_ms: u64,
    due: Vec<Due>,

    is_mic_up: bool,
    is_dictating: bool,
    /// When the last dictation began and ended, as the machine can know it.
    dictated_ms: Range<u64>,
    is_pc_playing: bool,
    voice: Voice,
    was_voice_playing: bool,
    /// The orders after which the first word of the voice can have been heard, before this event.
    perhaps_older_than_voice: BTreeSet<UttId>,
    /// Something waits that can have been ordered after the voice was heard.
    is_order_perhaps_newest: bool,
    /// Until when the microphone can hear a sound of the PC that is over.
    sound_until_ms: u64,
    is_media_paused: bool,
    pieces: BTreeMap<SegId, Piece>,
    revisions: BTreeMap<SegId, u32>,
    orders: BTreeMap<UttId, Order>,
    /// The order that was spoken last.
    capturing: Option<UttId>,
    /// The orders that the key or a lost microphone ended, when that was, and with which event.
    ended_by_key: Vec<(UttId, u64, u64)>,
    /// This PC could be heard when it did that last.
    was_sound_at_key: bool,
    /// Behind this event GRUVE was restarted last. Whoever listens then only tells of what is still
    /// being said.
    restarted: u64,
    /// When there was a new microphone, and with which event.
    new_microphones: Vec<(u64, u64)>,
    words: u64,
    calls: u64,
    questions: u64,
    /// How many times another question became the newest one.
    question_turns: u64,
    newest_question: Option<AskId>,
    newest_question_ms: u64,
    /// The second half of a phrase, when the person paused in the middle of it.
    rest_of_phrase: Option<&'static str>,
    serious_questions: BTreeSet<AskId>,
    /// Counts the events, to tell who asked last.
    events: u64,
    questions_since: BTreeMap<AskId, u64>,
    /// When the assistant last asked something itself, or stopped without saying where things stand.
    assistant_asked: u64,
    /// Those that still work, with the event that gave the job.
    workers: BTreeMap<WorkerId, u64>,
    /// When the assistant is free again.
    free_ms: u64,
    /// The last event with which everything ended that the assistant did.
    stopped: u64,
}

/// The last word is taken for another one that could be a command, or for none.
fn mishear(words: &mut [String]) {
    let count = words.len();
    if let Some(last) = words.last_mut() {
        *last = match last.as_str() {
            "yes" => "no".to_owned(),
            "no" => "yes".to_owned(),
            _ if count == 1 => "shop".to_owned(),
            _ => return,
        };
    }
}

fn write_text(words: &[String]) -> String {
    match words.is_empty() {
        true => String::new(),
        false => format!("{}.", words.join(" ")),
    }
}

impl Conversation {
    fn new(number: u64, is_smooth: bool) -> Conversation {
        Conversation {
            number,
            is_smooth,
            has_restarts: false,
            is_hasty: false,
            haste: 0,
            dice: Dice::new(number),
            player: Player::new(),
            now_ms: 0,
            due: Vec::new(),
            is_mic_up: false,
            is_dictating: false,
            dictated_ms: 0..0,
            is_pc_playing: false,
            voice: Voice::default(),
            was_voice_playing: false,
            perhaps_older_than_voice: BTreeSet::new(),
            is_order_perhaps_newest: false,
            sound_until_ms: 0,
            is_media_paused: false,
            pieces: BTreeMap::new(),
            revisions: BTreeMap::new(),
            orders: BTreeMap::new(),
            capturing: None,
            ended_by_key: Vec::new(),
            was_sound_at_key: false,
            restarted: 0,
            new_microphones: Vec::new(),
            words: 0,
            calls: 0,
            questions: 0,
            question_turns: 0,
            newest_question: None,
            newest_question_ms: 0,
            rest_of_phrase: None,
            serious_questions: BTreeSet::new(),
            events: 0,
            questions_since: BTreeMap::new(),
            assistant_asked: 0,
            workers: BTreeMap::new(),
            free_ms: 0,
            stopped: 0,
        }
    }

    fn demand(&self, holds: bool, rule: &str) {
        assert!(
            holds,
            "conversation {}: {rule}{}\n{}\n{{\"until\":{}}}",
            self.number,
            if self.is_smooth { " (smooth)" } else { "" },
            self.player.lines.join("\n"),
            self.now_ms
        );
    }

    fn expect(&mut self, after_ms: u64, source: Source, cause: u64, event: Event) {
        let at_ms = self.now_ms + after_ms;
        self.due.push(Due {
            at_ms,
            source,
            cause,
            event,
        });
    }

    // What was really said

    /// What GRUVE knows about the words of a spoken order.
    fn find_hearing(&self, utt: UttId) -> Hearing<'_> {
        let order = &self.orders[&utt];
        Hearing {
            pieces: order.pieces.iter().map(|seg| &self.pieces[seg]).collect(),
            passes: &order.passes,
            meanings: &order.meanings,
            given: order.first_given,
            ended: self.find_last_moment_of(utt),
            lost: order.lost,
            is_over_sound: order.is_over_sound,
        }
    }

    /// The last event with which the recording of an order can still have gone on.
    fn find_last_moment_of(&self, utt: UttId) -> u64 {
        let mut ended = self.ended_by_key.iter();
        let ended = ended.rfind(|(it, ..)| *it == utt);
        ended.map_or_else(|| self.player.count_events(), |(_, _, seq)| *seq)
    }

    /// Everything that the recording of an order contains by now, also what nobody has told GRUVE.
    fn list_recorded_words(&self, utt: UttId) -> Vec<String> {
        let order = &self.orders[&utt];
        let pieces = order.pieces.iter().map(|seg| &self.pieces[seg]);
        let over = pieces.filter(|piece| !piece.is_going_on);
        let unnoticed = self.pieces.values().filter(|it| {
            // Another recording can have been ended since they began.
            let first = self.find_ended_before(it.began_ms, it.to, 0);
            let is_in_it = |(first, ended_ms, _): &(UttId, u64, u64)| {
                *first == utt && it.began_ms < *ended_ms && it.to > order.pressed
            };
            !it.is_noticed && first.as_ref().is_some_and(is_in_it)
        });
        let all = over.chain(unnoticed);
        all.flat_map(|piece| piece.words.clone()).collect()
    }

    /// What the person says next. Now and then they pause in the middle of a command.
    fn say_words(&mut self) -> Vec<String> {
        if let Some(rest) = self.rest_of_phrase.take()
            && !self.dice.one_in(6)
        {
            let mut words = list_words(rest);
            if rest == "conversation" && self.dice.one_in(2) {
                self.words += 1;
                words.push(format!("word{}", self.words));
            }
            return words;
        }
        if self.dice.one_in(10) {
            let halves = [
                ("go", "ahead"),
                ("go", "ahead"),
                ("computer go", "ahead"),
                ("never", "mind"),
                ("fresh", "conversation"),
                ("computer fresh", "conversation"),
                ("cancel", "that"),
                ("stop cancel", "that"),
            ];
            let (first, rest) = self.dice.pick(&halves);
            self.rest_of_phrase = Some(rest);
            return list_words(first);
        }
        if self.haste > 0 && self.newest_question.is_some() && self.dice.one_in(2) {
            return list_words("computer yes");
        }
        if self.haste > 0 && self.dice.one_in(2) {
            let commands = ["computer yes", "no", "never mind", "try again", "stop"];
            return list_words(self.dice.pick(&commands));
        }
        self.think_of_words()
    }

    fn think_of_words(&mut self) -> Vec<String> {
        let phrases = [
            "stop",
            "cancel that",
            "never mind",
            "try again",
            "don't try again",
            "yes",
            "yes",
            "no",
            "computer yes",
            "computer yes",
            "computer",
            "thank you",
            "fresh conversation",
            "computer fresh conversation",
        ];
        if self.dice.one_in(4) {
            return list_words(self.dice.pick(&phrases));
        }
        let mut words = Vec::new();
        for _ in 0..=self.dice.below(3) {
            self.words += 1;
            words.push(format!("word{}", self.words));
        }
        if self.dice.one_in(6) {
            words.extend(["thank".to_owned(), "you".to_owned()]);
        }
        words
    }

    // The person

    fn begin_to_speak(&mut self) {
        let seg = SegId(self.pieces.len() as u64 + 1);
        // Much of what is noticed right next to a key is only the key itself.
        let is_noise = self.dice.one_in(if self.haste > 0 { 3 } else { 10 });
        // What GRUVE says itself is an echo too, and it is not announced as sound.
        let rarely = match self.is_pc_playing {
            true => 3,
            false => 20,
        };
        let witness = match self.dice.below(rarely * 2) {
            0 | 1 => Witness::Echo,
            2 => Witness::Unknown,
            _ => Witness::Clear,
        };
        let words = match is_noise {
            true => Vec::new(),
            false => self.say_words(),
        };
        // The listener needs a moment to notice it, and now and then a very long one.
        let late_ms = match self.dice.below(40) {
            0 => self.dice.below(7_000),
            1..20 => self.dice.below(400),
            _ => 0,
        };
        let length_ms = SILENCE_MS + 200 + self.dice.below(2_500);
        let is_end_withheld = self.is_hasty && !self.is_smooth && self.dice.one_in(20);
        let turn = self.question_turns;
        let asked = self.newest_question.map(|ask| Newest { ask, turn });
        let piece = Piece {
            words,
            witness,
            asked,
            began: self.player.count_events(),
            began_last: self.player.count_events(),
            began_ms: self.now_ms,
            to: (self.now_ms + length_ms - SILENCE_MS) * SAMPLES_PER_MS,
            is_over_sound: self.is_pc_playing
                || self.voice.is_playing()
                || self.now_ms < self.sound_until_ms,
            is_going_on: true,
            is_cut: false,
            is_end_withheld,
            is_noticed: false,
            order: None,
            heard: None,
            finals: Vec::new(),
            answers: Vec::new(),
            counting: Vec::new(),
            first_words_ms: None,
            is_doubted: false,
            requests: Vec::new(),
            rev: None,
            is_heard_as_echo: false,
            is_draft_warned: false,
            is_untold_end: false,
        };
        let from = self.now_ms * SAMPLES_PER_MS;
        let end = Event::SpeechEnd {
            seg,
            from,
            to: from + (length_ms - SILENCE_MS) * SAMPLES_PER_MS,
        };
        self.pieces.insert(seg, piece);
        self.player.unnoticed.push(from);
        let start = Event::SpeechStart { seg, sample: from };
        self.expect(late_ms, Source::Person, 0, start);
        // Or it falls silent, and tells of the end when nobody waits for it any more.
        let end_ms = match is_end_withheld {
            true => 80_000,
            false => length_ms.max(late_ms + 1),
        };
        self.expect(end_ms, Source::Person, 0, end);
    }

    fn is_anybody_speaking(&self) -> bool {
        self.pieces.values().any(|piece| piece.is_going_on)
    }

    fn worker_asks(&mut self) -> Option<Event> {
        let workers: Vec<_> = self.workers.keys().copied().collect();
        let worker = self.dice.maybe_pick(&workers)?;
        self.questions += 1;
        let ask = AskId(self.questions);
        let serious = self.dice.one_in(3);
        if serious {
            self.serious_questions.insert(ask);
        }
        Some(Event::DeskAsk {
            ask,
            worker: Some(worker),
            what: format!("click {}", ask.0),
            serious,
        })
    }

    /// What happens before the listener tells of the last words is the hardest, and it would be rare.
    fn disturb_last_words(&mut self) -> Option<Event> {
        let is_waiting = !self.is_smooth && !self.player.unnoticed.is_empty();
        let (utt, ..) = *self.ended_by_key.last().filter(|_| is_waiting)?;
        let order = &self.orders[&utt];
        if order.rest.is_some() || order.times_sent > 0 || !self.dice.one_in(2) {
            return None;
        }
        match self.dice.below(5) {
            0..=2 if self.is_mic_up => Some(Event::MicDown {
                why: Problem::NoMicrophone,
            }),
            3 => Some(Event::KeyTalk { down: true }),
            _ => self.worker_asks(),
        }
    }

    /// They press the key several times, and speak or type in between.
    fn person_hurries(&mut self) -> Option<Event> {
        self.haste -= 1;
        match self.dice.below(6) {
            0 | 1 if !self.is_anybody_speaking() && self.is_mic_up => {
                self.begin_to_speak();
                None
            }
            2 => {
                self.words += 1;
                let text = format!("word{}", self.words);
                Some(Event::Typed { text })
            }
            _ => Some(Event::KeyTalk { down: true }),
        }
    }

    fn person_acts(&mut self) -> Option<Event> {
        let event = self.disturb_last_words();
        if event.is_some() {
            return event;
        }
        let is_silent = !self.is_anybody_speaking();
        Some(match self.dice.below(24) {
            0..=9 if is_silent && self.is_mic_up => {
                self.begin_to_speak();
                return None;
            }
            10..=13 => Event::KeyTalk { down: true },
            14 => Event::PcAudio {
                playing: !self.is_pc_playing,
            },
            15 if self.dice.one_in(3) => match self.is_mic_up {
                true => Event::MicDown {
                    why: Problem::NoMicrophone,
                },
                false => Event::MicUp {
                    source: "desk".to_owned(),
                },
            },
            16 if self.dice.one_in(4) => Event::Dictation {
                active: !self.is_dictating,
            },
            17 => {
                self.words += 1;
                let order = format!("word{}", self.words);
                let command = self.dice.pick(&["never mind", "fresh conversation"]);
                let text = match self.dice.one_in(6) {
                    true => command.to_owned(),
                    false => order,
                };
                Event::Typed { text }
            }
            18 => {
                let commands = [
                    Command::Stop,
                    Command::NeverMind,
                    Command::TryAgain,
                    Command::Fresh,
                ];
                Event::User {
                    command: self.dice.pick(&commands),
                }
            }
            19 => {
                let kept = self.player.snapshot().kept;
                Event::KeptChosen {
                    utt: self.dice.maybe_pick(&kept)?.utt,
                    send: !self.dice.one_in(3),
                }
            }
            20..=22 => self.worker_asks()?,
            23 if !self.is_smooth && self.dice.one_in(8) => Event::AgentDown {
                problem: Problem::Agent,
            },
            _ => return None,
        })
    }

    // The parts around the machine

    /// An answer in good time, or one that is late, comes twice or never comes.
    fn answer(&mut self, source: Source, cause: u64, good: Event, bad: Event) {
        let mut after_ms = 60 + self.dice.below(500);
        if self.is_smooth {
            return self.expect(after_ms, source, cause, good);
        }
        if self.dice.one_in(8) {
            return;
        }
        if self.dice.one_in(6) {
            after_ms = self.dice.below(14_000);
        }
        let event = match self.dice.one_in(6) {
            true => bad,
            false => good,
        };
        if self.dice.one_in(10) {
            let again_ms = after_ms + self.dice.below(5_000);
            let mut again = event.clone();
            if let Event::TextWhole { text, .. } = &mut again
                && self.dice.one_in(2)
            {
                let mut words = list_words(text);
                match self.dice.one_in(2) && !words.is_empty() {
                    true => mishear(&mut words),
                    false => words = self.think_of_words(),
                }
                *text = write_text(&words);
            }
            self.expect(again_ms, source, cause, again);
        }
        self.expect(after_ms, source, cause, event);
    }

    /// A "don't" that nobody said is as bad as a lost one: the answers differ in it.
    fn add_a_denial(&mut self, words: &mut Vec<String>) {
        if !self.is_smooth && !words.is_empty() && self.dice.one_in(20) {
            let place = self.dice.below(words.len() as u64) as usize;
            let denial = self.dice.pick(&["don't", "'Don't'", "donʼt", "didn't"]);
            words.insert(place, denial.to_owned());
        }
    }

    fn miss_a_word(&mut self, words: &mut Vec<String>) {
        if !self.is_smooth && !words.is_empty() && self.dice.one_in(12) {
            words.remove(self.dice.below(words.len() as u64) as usize);
        }
    }

    fn recognise_piece(&mut self, cause: u64, seg: SegId) {
        if let Some(piece) = self.pieces.get_mut(&seg) {
            piece.requests.push(Request {
                asked: cause,
                asked_ms: self.now_ms,
                is_answered: false,
            });
        }
        let is_missed = !self.is_smooth && self.dice.one_in(12);
        let piece = &self.pieces[&seg];
        let witness = piece.witness;
        let mut words = piece.words.clone();
        self.miss_a_word(&mut words);
        self.add_a_denial(&mut words);
        if !self.is_smooth && self.dice.one_in(12) {
            mishear(&mut words);
        }
        let text = match is_missed {
            true => String::new(),
            false => write_text(&words),
        };
        let rev = self.revisions.entry(seg).or_default();
        *rev += 2;
        let rev = *rev;
        if !self.is_smooth && self.dice.one_in(12) {
            // The witness changes its mind, in whatever order that is told.
            let before = Event::TextSegment {
                seg,
                rev: rev - 1,
                text: text.clone(),
                last: true,
                witness: self
                    .dice
                    .pick(&[Witness::Clear, Witness::Unknown, Witness::Echo]),
            };
            let after_ms = self.dice.below(2_500);
            self.expect(after_ms, Source::Recogniser, cause, before);
        } else if self.dice.one_in(4) {
            let draft = Event::TextSegment {
                seg,
                rev: rev - 1,
                text: "draft".to_owned(),
                last: false,
                witness: self.dice.pick(&[witness, witness, Witness::Clear]),
            };
            self.expect(50, Source::Recogniser, cause, draft);
        }
        let good = Event::TextSegment {
            seg,
            rev,
            text,
            last: true,
            witness,
        };
        let problem = Problem::Network;
        let bad = Event::TextFailed { seg, problem };
        self.answer(Source::Recogniser, cause, good, bad);
    }

    fn recognise_whole(&mut self, cause: u64, utt: UttId) {
        let mut words = self.list_recorded_words(utt);
        if !self.is_smooth && self.dice.one_in(12) {
            words = Vec::new();
        }
        self.miss_a_word(&mut words);
        self.add_a_denial(&mut words);
        let is_made_up = !self.is_smooth && self.dice.one_in(12);
        if is_made_up {
            words = self.think_of_words();
        }
        let until_ms = self.find_end_of(utt);
        if let Some(order) = self.orders.get_mut(&utt) {
            let pieces = order.pieces.iter().map(|seg| &self.pieces[seg]);
            order.passes.push(Pass {
                until_ms,
                asked: cause,
                asked_ms: self.now_ms,
                pieces: 0,
                pieces_known: order.pieces.len(),
                pieces_over: pieces.take_while(|it| !it.is_going_on).count(),
                is_made_up,
                heard: None,
                has_failed: false,
            });
        }
        self.count_pieces_in_answers(utt);

        let text = write_text(&words);
        let problem = Problem::Network;
        let good = Event::TextWhole { utt, text };
        let bad = Event::TextWholeFailed { utt, problem };
        self.answer(Source::Recogniser, cause, good, bad);
    }

    fn judge(&mut self, ask: AskId) {
        let good = Event::JudgeAnswer {
            ask,
            complete: self.dice.pick(&[0.995, 0.995, 0.4]),
            for_us: 1.0,
            needs_speech: self.dice.below(11) as f32 / 10.0,
        };
        let problem = Problem::Network;
        let bad = Event::JudgeFailed { ask, problem };
        self.answer(Source::Recogniser, 0, good, bad);
    }

    fn call(&mut self, after_ms: u64, tool: Tool) {
        self.calls += 1;
        let call = CallId(format!("call_{}", self.calls));
        self.expect(
            after_ms,
            Source::Assistant,
            0,
            Event::ToolCall { call, tool },
        );
    }

    fn report(&mut self, after_ms: u64, state: State) {
        let note = "So it is.".to_owned();
        self.call(after_ms, Tool::Report(Report { state, note }));
    }

    /// One turn after the other, each with its reports.
    fn assistant_takes(&mut self, prompt: PromptId) {
        if !self.is_smooth && self.dice.one_in(10) {
            let problem = Problem::Network;
            let refused = Event::PromptRefused { prompt, problem };
            return self.expect(100, Source::Assistant, 0, refused);
        }
        let accepted_ms = 50 + self.dice.below(300);
        let accepted = Event::PromptAccepted { prompt };
        self.expect(accepted_ms, Source::Assistant, 0, accepted);

        let begin_ms = accepted_ms.max(self.free_ms.saturating_sub(self.now_ms)) + 50;
        self.expect(begin_ms, Source::Assistant, 0, Event::TurnStarted);
        self.report(begin_ms + 100, State::Received);
        if self.workers.is_empty() && self.dice.one_in(2) {
            let job = Tool::Delegate {
                task: "look around".to_owned(),
                kind: Some(Kind::Hands),
                steps: Vec::new(),
                worker: None,
                folder: None,
                stop: false,
            };
            self.call(begin_ms + 200, job);
        }
        let end_ms = begin_ms + 400 + self.dice.below(4_000);
        if self.dice.one_in(3) {
            let speak = Tool::Speak {
                text: voice::TEXT.to_owned(),
                worker: None,
                purpose: self.dice.pick(&[Purpose::Answer, Purpose::Question]),
            };
            self.call(begin_ms + 300, speak);
        }
        let states = [State::Complete, State::Yes, State::NeedsInput];
        let state = self.dice.pick(&states);
        self.report(end_ms - 100, state);
        let text = "Done.".to_owned();
        let ended = Event::TurnEnded { text, error: None };
        self.expect(end_ms, Source::Assistant, 0, ended);
        let done = Event::PromptDone {
            prompt,
            error: None,
            aborted: false,
        };
        self.expect(end_ms, Source::Assistant, 0, done);
        self.free_ms = self.now_ms + end_ms;
    }

    /// What was said is over soon, or the voice fails, or nothing is heard of it any more.
    fn read(&mut self, speech: SpeechId, from: u16) {
        let is_broken = !self.is_smooth && self.dice.one_in(4);
        let fails_at = is_broken.then(|| self.dice.below(4) as u16);
        let mut at_ms = 0;
        for (after_ms, event) in voice::list_events(speech, from, fails_at) {
            if is_broken && self.dice.one_in(4) {
                return;
            }
            at_ms += after_ms;
            // A report can be missing, or come behind the next one.
            let late_ms = match self.dice.below(12) {
                0 if !self.is_smooth => continue,
                1 if !self.is_smooth => self.dice.below(1_500),
                _ => 0,
            };
            self.expect(at_ms + late_ms, Source::Voice, 0, event);
        }
    }

    fn worker_begins(&mut self, cause: u64, worker: WorkerId) {
        self.workers.insert(worker, cause);
        let done = Event::WorkerDone {
            worker,
            outcome: Outcome::Finished,
            report: format!("found {cause}"),
            aloud: None,
        };
        let after_ms = 3_000 + self.dice.below(60_000);
        self.expect(after_ms, Source::Worker(worker), cause, done);
    }

    // What has to be true

    fn check_order(&mut self, utt: UttId, resend: bool, raw: &str, cleaned: Option<&str>) {
        let order = &self.orders[&utt];
        let mut others = self.orders.range(..utt);
        let is_waiting = |order: &Order| order.rest.is_none() && !order.is_sent && !order.was_kept;
        self.demand(
            order.was_kept || !others.any(|(_, order)| is_waiting(order)),
            "a later order overtakes an earlier one",
        );
        self.demand(
            order.times_sent == 0 || order.was_kept || (resend && order.sent < self.stopped),
            "an order is sent twice",
        );
        let hearing = self.find_hearing(utt);
        self.demand(
            !hearing.is_going_on(),
            "an order is sent while somebody still speaks",
        );
        let texts = match &order.typed {
            Some(typed) => vec![typed.clone()],
            None => hearing.list_texts(),
        };
        let is_sent_as = |text: &Vec<String>| {
            let order = find_first_order(text).unwrap_or(text);
            order == list_words(raw)
        };
        // The call for a fresh conversation stands in the pieces too, but not in the order.
        let calls = texts.iter().filter_map(|text| {
            let order = find_first_order(text)?;
            Some(&text[..text.len() - order.len()])
        });
        let calls = calls.chain([[].as_slice()]);
        let raw_words = list_words(raw);
        let misheard = calls
            .map(|call| [call, &raw_words].concat())
            .find(|words| order.typed.is_none() && hearing.is_as_good(words));
        // A restart can take another answer that has as many words. That was checked then.
        let restored = order.restored.as_ref();
        let restored = restored.filter(|(seq, _)| order.answered <= *seq);
        let restored = restored.filter(|(_, text)| *text == raw_words);
        let misheard = misheard.or_else(|| restored.map(|(_, text)| text.clone()));
        self.demand(
            misheard.is_some() || texts.iter().any(is_sent_as),
            "an order is sent with other words than were said",
        );
        let is_as_long = |text: &Vec<String>| misheard.as_ref().map(Vec::len) == Some(text.len());
        let is_it = |text: &&Vec<String>| is_sent_as(text) || is_as_long(text);
        let mut texts = texts.iter().filter(is_it);
        self.demand(
            order.typed.is_some() || texts.any(|text| !hearing.loses_words(text)),
            "an order is sent without words that GRUVE knows",
        );
        // After a restart, another reading with the same words can count.
        let is_same = |text: &str| list_words(text) == list_words(&clean_up(raw));
        let is_its_own = cleaned.is_none_or(is_same);
        self.demand(
            order.typed.is_some() || hearing.has_place_for(&raw_words) || !order.is_over_sound,
            "an order is sent that this PC may have said",
        );
        self.demand(
            is_its_own,
            "an order is sent with the clean text of another",
        );

        if let Some(order) = self.orders.get_mut(&utt) {
            order.times_sent += 1;
            order.sent = self.player.count_events();
        }
    }

    fn check_rest(&mut self, event: &Event, utt: UttId, rest: Rest, said: &[Said]) {
        let order = &self.orders[&utt];
        self.demand(
            match order.rest {
                None => true,
                // A worker can still have begun for an order that was not sent, as far as known.
                Some(Rest::Kept(_)) => {
                    matches!(rest, Rest::Dropped | Rest::Kept(KeptWhy::MayHaveRun(_)))
                }
                _ => false,
            },
            "an order comes to rest twice",
        );
        let hearing = self.find_hearing(utt);
        self.demand(
            rest == Rest::Dropped || !hearing.is_going_on(),
            "an order comes to rest while somebody still speaks",
        );

        match rest {
            Rest::Empty => {
                self.demand(hearing.has_nothing(self.now_ms), "words are thrown away");
                let mut passes = hearing.passes.iter();
                let is_all = |it: &Pass| it.pieces == hearing.pieces.len() && it.heard.is_some();
                let mut pieces = hearing.pieces.iter();
                let is_from_pc = !hearing.pieces.is_empty() && pieces.all(|it| it.is_known_echo());
                self.demand(
                    !order.was_kept || is_from_pc || passes.any(is_all),
                    "a recording that was sent again is thrown away unheard",
                );
            }
            Rest::Done => self.demand(
                order.times_sent > 0
                    || !hearing.list_commands().is_empty()
                    || order.typed.as_deref().and_then(read_command).is_some(),
                "an order is done that was never sent",
            ),
            Rest::Dropped => {
                self.demand(
                    is_by_hand(event) || said.iter().any(|it| self.is_meant(order, it)),
                    "an order is dropped, and nobody said so",
                );
                self.demand(
                    !is_never_mind(event) || !self.perhaps_older_than_voice.contains(&utt),
                    "an order is dropped, and the voice may have been meant",
                );
            }
            Rest::Kept(why) => self.demand(
                !self.is_smooth
                    || why == KeptWhy::MicLost
                    || order.was_kept
                    || self.has_untold_words(utt),
                "an order is kept although everything went well",
            ),
            Rest::Parked => self.demand(false, "nothing can be parked yet"),
        }
        if let Some(order) = self.orders.get_mut(&utt) {
            order.rest = Some(rest);
            order.stop_all(self.player.count_events());
            if matches!(rest, Rest::Kept(_)) {
                order.begin_to_rest(self.player.count_events());
                order.was_kept = true;
                order.kept = self.player.count_events();
            }
        }
    }

    /// Whether the command can end this order. It cannot mean one that was given later, and "never
    /// mind" means the last one.
    fn is_meant(&self, order: &Order, said: &Said) -> bool {
        // Also one that went out or was dropped since then, because it was the one that was meant.
        let is_newer = |other: &Order| {
            other.find_waiting_since(said.began_first, said.began) > Some(order.given)
        };
        order.given <= said.said_last
            && match said.command {
                Command::Stop | Command::Fresh => true,
                Command::NeverMind => {
                    !said.is_denied
                        && order.given <= said.began_first
                        && !self.orders.values().any(is_newer)
                }
                _ => false,
            }
    }

    /// "Try again" means the last order that had failed by then, whichever possible time counts.
    fn is_retry_of(&self, order: &Order, said: &Said) -> bool {
        let is_newer =
            |other: &Order| other.find_kept_since(said.began_first, said.began) > Some(order.kept);
        !said.is_denied && order.kept <= said.began_first && !self.orders.values().any(is_newer)
    }

    /// A "yes" or "no" has to be about the question that was open when it was said.
    fn check_answer(&self, ask: AskId, allow: bool, spoken: Option<UttId>) {
        let Some(utt) = spoken else {
            return self.demand(!allow, "a step is allowed, and nobody said yes");
        };
        let hearing = self.find_hearing(utt);
        let commands = hearing.list_commands();
        let has = |command| commands.iter().any(|said| said.command == command);
        if !allow && (has(Command::Stop) || has(Command::Fresh)) {
            return;
        }

        let answer = match allow {
            true => Command::Approve,
            false => Command::Refuse,
        };
        self.demand(has(answer), "a step is answered, and nobody did");
        self.demand(
            match allow {
                true => hearing.is_yes_to(ask, self.needs_name(ask)),
                false => hearing.is_about(answer, ask),
            },
            "the answer was for another question, or lacks the name",
        );
        self.demand(
            allow || !self.has_assistant_asked_since(ask) || hearing.has_name(),
            "a no refuses a step, although the assistant has asked since",
        );
        self.demand(
            !allow || hearing.is_clear_yes(self.now_ms),
            "a yes counts although the recogniser is not sure of it",
        );
        self.demand(
            !allow || !self.has_unnoticed_words(utt),
            "a yes counts before everything that was said is known",
        );
        self.demand(
            !allow || !self.has_words_beyond(utt),
            "a yes counts although a key press divides the words",
        );
    }

    /// Without the name, a "yes" is not enough for what cannot be undone, and not if the assistant has
    /// asked something itself since.
    fn needs_name(&self, ask: AskId) -> bool {
        self.serious_questions.contains(&ask) || self.has_assistant_asked_since(ask)
    }

    fn has_assistant_asked_since(&self, ask: AskId) -> bool {
        self.questions_since[&ask] < self.assistant_asked
    }

    fn note_who_asks(&mut self, event: &Event, effects: &[Effect]) {
        self.events += 1;
        let is_question =
            |state| matches!(state, State::Holding | State::NeedsInput | State::Unclear);
        let is_taken = |it: &Effect| matches!(it, Effect::AnswerTool { error: false, .. });
        let asks = match event {
            Event::DeskAsk { ask, .. } => {
                self.questions_since.insert(*ask, self.events);
                false
            }
            Event::ToolCall {
                tool: Tool::Report(report),
                ..
            } => is_question(report.state) && effects.iter().any(is_taken),
            _ => false,
        };
        let is_held = |it: &Effect| matches!(it, Effect::Emit(Event::Held { report: Some(_) }));
        // Many people answer before a question is read to its end.
        let has_asked_aloud = self.voice.take_question();
        if asks || has_asked_aloud || effects.iter().any(is_held) {
            self.assistant_asked = self.events;
        }
    }

    /// A recording that goes to the assistant is no answer. So nobody can have said yes in it clearly
    /// and in good time.
    fn check_no_yes(&self, utt: UttId) {
        let order = &self.orders[&utt];
        if order.typed.is_some() || order.was_kept || !self.is_smooth {
            return;
        }
        let Some(ask) = self.newest_question else {
            return;
        };
        let hearing = self.find_hearing(utt);
        let turn = self.question_turns;
        let newest = Some(Newest { ask, turn });
        let since_ms = self.newest_question_ms + 2 * REACTION_MS;
        let is_in_time = |it: &&Piece| it.asked == newest && it.began_ms >= since_ms;
        let is_clear = hearing.is_yes_to(ask, self.needs_name(ask))
            && hearing.is_clear_yes(self.now_ms)
            && hearing.pieces.iter().all(is_in_time)
            && !self.is_key_near_words(utt);
        self.demand(
            !is_clear,
            "somebody clearly said yes, and it does not count",
        );
    }

    /// Whether there can be words next to one of the keys around this recording, or to the dictation
    /// that ended it.
    fn is_key_near_words(&self, utt: UttId) -> bool {
        let near_ms = 3 * LAG_MS;
        let order = &self.orders[&utt];
        let mut own = order.pieces.iter().map(|seg| &self.pieces[seg]);
        let dictated_ms = self.dictated_ms.start;
        let is_early = |it: &Piece| it.to <= (order.pressed_ms + near_ms) * SAMPLES_PER_MS;
        let is_at_dictation =
            |it: &Piece| (it.began_ms..it.began_ms + near_ms).contains(&dictated_ms);
        let has_early = own.any(|it| is_early(it) || is_at_dictation(it));
        let mut ended = self.ended_by_key.iter();
        let ended = ended.rfind(|(it, ..)| *it == utt);
        let is_late = |it: &Piece| ended.is_some_and(|(_, ms, _)| it.began_ms < ms + near_ms);
        let is_noise = |it: &Piece| {
            let of = it.order.map(|utt| &self.orders[&utt]);
            let mut passes = of.into_iter().flat_map(|it| &it.passes);
            it.words.is_empty()
                && it.heard.as_ref().is_some_and(Vec::is_empty)
                && passes.all(|it| it.heard.as_ref().is_some_and(Vec::is_empty))
        };
        let mut others = self.pieces.values().filter(|it| it.order != Some(utt));
        has_early || others.any(|it| is_late(it) && !is_noise(it) && it.to > order.pressed)
    }

    /// Whether somebody asked for a stop or a fresh conversation in this step.
    fn is_stop_wanted(&self, event: &Event, effects: &[Effect], said: &[Said]) -> bool {
        // The order that "never mind" takes back may already be on its way.
        let is_dropped = |effect: &Effect| {
            let rest = Rest::Dropped;
            matches!(effect, Effect::Emit(Event::UttRest { rest: it, .. }) if *it == rest)
        };
        let is_taken_back = effects.iter().any(is_dropped);
        let ends = |it: &Said| match it.command {
            Command::Stop | Command::Fresh => true,
            Command::NeverMind => is_taken_back,
            _ => false,
        };
        let is_first = |effect: &Effect| match effect {
            Effect::Emit(Event::UttStage {
                utt,
                stage: Stage::Sending,
            }) => {
                let texts = self.find_hearing(*utt).list_texts();
                texts.iter().any(|text| find_first_order(text).is_some())
            }
            _ => false,
        };
        is_by_hand(event) || said.iter().any(ends) || effects.iter().any(is_first)
    }

    fn follow_effect(
        &mut self,
        event: &Event,
        cause: u64,
        effect: &Effect,
        by: Option<UttId>,
        said: &[Said],
    ) {
        match effect {
            Effect::TranscribeSegment { utt, seg, .. } => {
                let is_part = self.pieces[seg].order == Some(*utt);
                self.demand(is_part, "speech is transcribed that belongs to no order");
                self.recognise_piece(cause, *seg);
            }
            Effect::TranscribeWhole { utt, .. } => self.recognise_whole(cause, *utt),
            Effect::AskJudge { ask, .. } => self.judge(*ask),
            Effect::Shape { utt, raw } => {
                let (utt, problem, text) = (*utt, Problem::Network, clean_up(raw));
                let good = Event::Shaped { utt, text };
                let bad = Event::ShapeFailed { utt, problem };
                self.answer(Source::Recogniser, cause, good, bad);
            }

            Effect::StartAgent => {
                let after_ms = 500 + self.dice.below(2_000);
                let problem = Problem::Agent;
                let event = match !self.is_smooth && self.dice.one_in(5) {
                    true => Event::AgentDown { problem },
                    false => Event::AgentUp,
                };
                self.expect(after_ms, Source::Assistant, 0, event);
            }
            Effect::NewSession => {
                let good = Event::NewSessionDone { ok: true };
                let bad = Event::NewSessionDone { ok: false };
                self.answer(Source::Assistant, cause, good, bad);
            }
            Effect::Prompt { prompt, body } => {
                if let Prompting::Order(facts) = body {
                    self.check_order(
                        facts.utt,
                        facts.resend,
                        &facts.raw,
                        facts.cleaned.as_deref(),
                    );
                }
                self.assistant_takes(*prompt);
            }
            Effect::StopAgent => {
                self.stopped = cause;
                self.due.retain(|due| due.source != Source::Assistant);
                self.free_ms = self.now_ms;
            }
            Effect::ProbeAgent => self.expect(50, Source::Assistant, cause, Event::AgentAlive),
            Effect::StartWorker { worker, .. } => self.worker_begins(cause, *worker),
            Effect::Speak { speech, from, .. } => self.read(*speech, *from),
            Effect::PauseSpeech { speech } | Effect::StopSpeech { speech } => {
                // What was on its way already still arrives.
                let arrives_ms = self.now_ms + 200;
                let is_told = |due: &Due| voice::is_told_of(&due.event, *speech);
                self.due
                    .retain(|due| !is_told(due) || due.at_ms <= arrives_ms);
            }
            Effect::StopWorker { worker } => {
                self.workers.remove(worker);
                self.due.retain(|due| due.source != Source::Worker(*worker));
            }
            Effect::AnswerAsk { ask, allow } => self.check_answer(*ask, *allow, by),

            Effect::PauseMedia => {
                self.demand(!self.is_media_paused, "the music is paused twice");
                self.is_media_paused = true;
            }
            Effect::ResumeMedia => {
                self.demand(self.is_media_paused, "music goes on that nobody paused");
                let is_recording = self.player.snapshot().ear == EarState::Capturing;
                self.demand(!is_recording, "music goes on over the person");
                self.is_media_paused = false;
            }

            Effect::Emit(Event::UttBegan { utt, began, .. }) => {
                let order = self.orders.entry(*utt).or_default();
                order.pressed_ms = self.now_ms;
                order.given = cause;
                order.first_given = cause;
                order.begin_to_wait(cause);
                if let Event::Typed { text } = event {
                    order.typed = Some(list_words(text));
                }
                if *began == Began::Key {
                    self.capturing = Some(*utt);
                }
            }
            Effect::Emit(Event::UttStage { utt, stage }) => {
                let order = &self.orders[utt];
                let was_kept = matches!(order.rest, Some(Rest::Kept(_)));
                let is_wanted =
                    |it: &Said| it.command == Command::TryAgain && self.is_retry_of(order, it);
                self.demand(
                    !was_kept
                        || *stage == Stage::Sent
                        || is_by_hand(event)
                        || said.iter().any(is_wanted),
                    "an order is sent again, and nobody meant it",
                );
                if *stage == Stage::Checking {
                    self.check_no_yes(*utt);
                }
                if let Some(order) = self.orders.get_mut(utt) {
                    order.is_sent = *stage == Stage::Sent;
                    if order.rest.take().is_some() && !order.is_sent {
                        order.given = cause;
                        order.begin_to_wait(cause);
                    }
                    if order.is_sent {
                        order.stop_all(cause);
                    }
                }
            }
            Effect::Emit(Event::UttRest { utt, rest }) => {
                self.check_rest(event, *utt, *rest, said);
                let is_dropped = *rest == Rest::Dropped && !is_by_hand(event);
                // If any answer has one of these, it can be what GRUVE went by. They end more.
                let ends_more = |it: &Said| matches!(it.command, Command::Stop | Command::Fresh);
                let is_never_mind = is_dropped && !said.iter().any(ends_more);
                let spoken = by.filter(|_| is_never_mind);
                self.demand(
                    !spoken.is_some_and(|it| self.is_said_in_an_earlier_one(it, *utt)),
                    "never mind takes back an order that was typed after it",
                );
            }
            _ => {}
        }
    }

    /// The order that was spoken and turned out to be a command, if this step obeyed one.
    fn find_obeyed(&self, effects: &[Effect]) -> Option<UttId> {
        effects.iter().find_map(|effect| match effect {
            Effect::Emit(Event::UttRest {
                utt,
                rest: Rest::Done,
            }) => {
                let order = self.orders.get(utt)?;
                let is_new = order.typed.is_none() && !order.is_sent;
                is_new.then_some(*utt)
            }
            _ => None,
        })
    }

    /// The first order that the key ended when this speech had already begun, as far as anybody knew
    /// then, or else the one that it ended last.
    fn find_ended_before(&self, began_ms: u64, to: u64, since: u64) -> Option<(UttId, u64, u64)> {
        let mut ended = self.ended_by_key.iter().filter(|it| it.2 >= since);
        let first = ended.find(|(utt, ended_ms, seq)| {
            let order = &self.orders[utt];
            let is_open = order.rest.is_none() && order.times_sent == 0;
            let is_before = began_ms < self.limit_by_next_key(*ended_ms, *seq);
            let is_waiting = is_open || matches!(order.rest, Some(Rest::Kept(_)));
            let has_begun = is_before || is_waiting && began_ms < self.find_latest(*ended_ms, *seq);
            // Of what was dropped nothing is needed, so they may be meant for the next one. The same goes
            // for a recording without words, if somebody listened to all of it again.
            let is_needed = is_open
                || matches!(order.rest, Some(Rest::Kept(_)))
                || order.rest == Some(Rest::Empty) && !order.is_heard_since_kept()
                || order.times_sent > 0;
            has_begun && to > order.pressed && is_needed
        });
        let last = self.ended_by_key.last().filter(|it| it.2 >= since);
        first.or(last).copied()
    }

    /// Before this moment, words that nobody has noticed yet can belong to the recording that the key
    /// ended then. The machine counts from the newest sample that it knew.
    fn find_latest(&self, ended_ms: u64, seq: u64) -> u64 {
        let known_ms = self.player.find_sample(ended_ms) / SAMPLES_PER_MS;
        let latest = self.limit_by_next_key(known_ms + LAG_MS, seq);
        // A new microphone records nothing for an old recording.
        // It is counted before its own event, and an ending after.
        let mut new = self.new_microphones.iter();
        let new = new.find(|(_, event)| *event >= seq);
        new.map_or(latest, |(ms, _)| {
            latest.min(self.player.find_sample(*ms) / SAMPLES_PER_MS)
        })
    }

    /// Once the key has begun the next recording, whatever begins then belongs to that one.
    fn limit_by_next_key(&self, ms: u64, seq: u64) -> u64 {
        let by_key = self.orders.values().filter(|it| it.typed.is_none());
        let next = by_key.filter(|it| it.first_given > seq);
        let pressed = next.map(|it| it.pressed / SAMPLES_PER_MS).min();
        pressed.map_or(ms, |it| it.min(ms))
    }

    /// Whether the person said more before the key ended this recording than GRUVE can know: nobody has
    /// told that it began, and nobody was asked for the whole recording since then.
    fn has_unnoticed_words(&self, utt: UttId) -> bool {
        let order = &self.orders[&utt];
        let mut ended = self.ended_by_key.iter();
        let Some((_, ended_ms, _)) = ended.rfind(|(it, ..)| *it == utt) else {
            return false;
        };
        let heard = order.passes.iter().filter(|it| it.heard.is_some());
        let asked_ms = heard.map(|it| it.asked_ms).max().unwrap_or(0);
        self.pieces.values().any(|it| {
            let is_in_it = it.began_ms < *ended_ms && it.to > order.pressed;
            let is_unknown = !it.is_noticed && it.began_ms > asked_ms;
            is_in_it && is_unknown && !it.words.is_empty()
        })
    }

    /// Whether some of its words were really over before the key began it, or the next recording has
    /// words that began before the key ended this one. GRUVE learns the time of a key press only from
    /// the newest sample.
    fn has_words_beyond(&self, utt: UttId) -> bool {
        let order = &self.orders[&utt];
        let mut own = order.pieces.iter().map(|seg| &self.pieces[seg]);
        let has_early = own.any(|it| {
            let heard = it.heard.as_ref().unwrap_or(&it.words);
            let has_words = !heard.is_empty();
            has_words && !it.is_known_echo() && it.to <= order.pressed_ms * SAMPLES_PER_MS
        });
        let mut ended = self.ended_by_key.iter();
        let ended_ms = ended.rfind(|(it, ..)| *it == utt).map_or(0, |it| it.1);
        let mut others = self.pieces.values().filter(|it| it.order > Some(utt));
        has_early || others.any(|it| it.began_ms < ended_ms && !it.words.is_empty())
    }

    /// Whether the command began while an earlier recording than this one still went on, and before the
    /// other order was given. Only from the key press on does it mean everything that was ordered.
    fn is_said_in_an_earlier_one(&self, utt: UttId, other: UttId) -> bool {
        let own = self.orders[&utt].pieces.iter();
        let mut own = own.map(|seg| &self.pieces[seg]);
        let said = own.find(|it| it.words.iter().any(|word| word == "never"));
        let given_ms = self.orders[&other].pressed_ms;
        said.is_some_and(|said| {
            let mut ended = self.ended_by_key.iter();
            // What was dropped by hand is as good as never begun.
            let is_there = |it: &UttId| self.orders[it].rest != Some(Rest::Dropped);
            let is_in_it =
                ended.any(|(it, ms, _)| *it < utt && said.began_ms < *ms && is_there(it));
            is_in_it && said.began_ms < given_ms
        })
    }

    /// If it was only a noise that went on, the order ends a second time, perhaps with a timer.
    fn note_key_ends(&mut self, effects: &[Effect]) {
        let seq = self.player.count_events();
        let ended = effects.iter().find_map(|effect| match effect {
            Effect::Emit(Event::UttEnded {
                utt,
                ending: Ending::Key | Ending::MicLost,
            }) => Some((*utt, self.now_ms, seq)),
            _ => None,
        });
        if ended.is_some() {
            self.was_sound_at_key = self.is_pc_playing || self.voice.is_playing();
        }
        self.ended_by_key.extend(ended);
    }

    /// Whether nobody was told of the last words before the microphone was gone. Then nobody can tell
    /// whether the words that the recording has at its end are from this PC.
    fn has_untold_words(&self, utt: UttId) -> bool {
        let pressed = self.orders[&utt].pressed;
        let mut pieces = self.pieces.values();
        pieces.any(|it| !it.is_noticed && it.to > pressed)
    }

    /// Which order the speech that has just begun is a part of.
    fn place_speech(
        &mut self,
        event: &Event,
        before: (EarState, Option<Stage>),
        effects: &[Effect],
    ) {
        let reopened = effects.iter().find_map(|effect| match effect {
            Effect::Emit(Event::UttReopened { utt }) => Some(*utt),
            _ => None,
        });
        if let Some(order) = reopened.and_then(|utt| self.orders.get_mut(&utt)) {
            order.is_over_sound |= order.is_sound_behind_it;
        }
        let is_reopened = reopened.is_some();
        match event {
            Event::SpeechStart { seg, .. } => {
                let (ear, stage) = before;
                let is_stage_open = matches!(stage, Some(Stage::Settling | Stage::Checking));
                let (began_ms, to) = (self.pieces[seg].began_ms, self.pieces[seg].to);
                let is_dictated = self.dictated_ms.contains(&began_ms);
                self.demand(
                    !is_dictated || !is_reopened,
                    "dictated words open an order again",
                );
                if let Some(utt) = reopened.filter(|_| self.is_dictating) {
                    let ear = self.player.snapshot().ear;
                    self.demand(ear != EarState::Capturing, "an order takes dictated words");
                    return self.join_speech(utt, *seg);
                }
                let dictated = self.dictated_ms.start.saturating_mul(SAMPLES_PER_MS);
                let is_before_dictation = |utt: &UttId| self.orders[utt].pressed < dictated;
                let ended = self.find_ended_before(began_ms, to, self.restarted);
                let ended = ended.filter(|(utt, ..)| !is_dictated || !is_before_dictation(utt));
                if let Some((utt, ended_ms, ended)) = ended {
                    let order = &self.orders[&utt];
                    let is_before = began_ms < self.limit_by_next_key(ended_ms, ended);
                    let is_before = is_before && to > order.pressed;
                    // One that was kept since then does not wait for them any more.
                    let is_open = order.rest.is_none() && order.kept < ended;
                    let is_lost = order.rest == Some(Rest::Empty) || order.times_sent > 0;
                    // The recording has them, if anybody listened to it since it was kept.
                    let is_lost = is_lost && !order.is_heard_since_kept();
                    self.demand(
                        !is_before || !is_lost,
                        "the last words before the key are lost",
                    );
                    self.demand(!is_before || !is_reopened, "the key does not end the order");
                    // Right behind the key, nobody can tell whether it was before.
                    let is_right_behind = began_ms < ended_ms + 2 * LAG_MS && !is_reopened;
                    let is_joined =
                        is_stage_open && is_right_behind && !is_dictated && ear == EarState::Tail;
                    let is_late = began_ms < self.find_latest(ended_ms, ended);
                    let is_just_behind = is_late && order.times_sent == 0;
                    let is_joined = is_joined || is_just_behind;
                    if is_open && to > order.pressed && (is_before || is_joined) {
                        return self.join_speech(utt, *seg);
                    }
                    // It was put aside before anybody told of these words. They stay its own, unless the
                    // whole recording has been heard since.
                    let is_kept = matches!(order.rest, Some(Rest::Kept(_)));
                    let is_unsent = order.rest.is_none() && order.times_sent == 0;
                    let is_its_own = is_kept || is_unsent || order.times_sent > 0;
                    let has_begun = is_before || is_late;
                    if is_its_own && !is_open && to > order.pressed && has_begun {
                        if is_unsent || is_kept && !order.is_heard_since_kept() {
                            self.join_speech(utt, *seg);
                        }
                        return;
                    }
                }
                let captured = self.capturing;
                // Words that were over before are no part of it.
                if captured.is_some_and(|utt| to <= self.orders[&utt].pressed) {
                    return;
                }
                self.demand(
                    ear != EarState::Tail || !is_stage_open || is_reopened || is_dictated,
                    "somebody goes on, and it is not noticed",
                );
                let captured = captured.filter(|_| ear == EarState::Capturing || is_reopened);
                if let Some(utt) = captured {
                    self.join_speech(utt, *seg);
                }
            }
            Event::KeyTalk { down: true } => {
                let began = effects.iter().find_map(|effect| match effect {
                    Effect::Emit(Event::UttBegan { utt, .. }) => Some(*utt),
                    _ => None,
                });
                let Some(utt) = began else {
                    return;
                };
                self.demand(!self.is_dictating, "the key takes words from the dictation");
                let pressed = self.player.find_sample(self.now_ms);
                let is_over_sound = self.is_pc_playing
                    || self.was_voice_playing
                    || pressed < self.sound_until_ms * SAMPLES_PER_MS;
                let order = self.orders.entry(utt).or_default();
                (order.pressed, order.pressed_ms) = (pressed, self.now_ms);
                order.is_over_sound = is_over_sound;
                self.capturing = Some(utt);
                // Whoever has just begun to speak means the whole sentence.
                let speaking = self.pieces.iter().filter(|(_, it)| it.to > pressed);
                let mut speaking = speaking
                    .filter(|(_, it)| it.is_noticed && it.is_going_on && it.order.is_none());
                if let Some(seg) = speaking.next().map(|(seg, _)| *seg) {
                    self.join_speech(utt, seg);
                }
            }
            _ => {}
        }
    }

    fn join_speech(&mut self, utt: UttId, seg: SegId) {
        let Some(piece) = self.pieces.get_mut(&seg) else {
            return;
        };
        piece.order = Some(utt);
        if let Some(order) = self.orders.get_mut(&utt) {
            order.pieces.push(seg);
        }
        self.count_pieces_in_answers(utt);
    }

    /// Whoever was asked for all of it has also heard pieces before anybody told of them. But somebody
    /// who has only heard the beginning of a piece does not know its words.
    fn count_pieces_in_answers(&mut self, utt: UttId) {
        let Some(order) = self.orders.get_mut(&utt) else {
            return;
        };
        for pass in &mut order.passes {
            let asked = self.player.find_sample(pass.asked_ms);
            let heard_until = pass.until_ms.saturating_mul(SAMPLES_PER_MS).max(asked);
            let pieces = order.pieces.iter().map(|seg| &self.pieces[seg]);
            let is_heard = |(place, it): &(usize, &Piece)| {
                let has_begun = *place < pass.pieces_known || it.began_ms < pass.until_ms;
                has_begun && (*place < pass.pieces_over || it.to <= heard_until)
            };
            pass.pieces = pieces.enumerate().take_while(is_heard).count();
        }
    }

    /// Whatever begins from then on is no part of this recording. Zero as long as it goes on, because
    /// then nobody is asked for more than what was told.
    fn find_end_of(&self, utt: UttId) -> u64 {
        let mut ended = self.ended_by_key.iter();
        let ended = ended.rfind(|(it, ..)| *it == utt);
        let end = ended.map(|(_, ms, seq)| self.find_latest(*ms, *seq));
        end.unwrap_or(if self.is_mic_up { 0 } else { u64::MAX })
    }

    // How it goes

    fn find_pass(&mut self, utt: UttId, asked: u64) -> Option<&mut Pass> {
        let passes = &mut self.orders.get_mut(&utt)?.passes;
        passes.iter_mut().rfind(|it| it.asked == asked)
    }

    fn note_whole(&mut self, utt: UttId, asked: u64, words: Vec<String>) {
        // Whoever has heard the whole recording since the restart knows its end too.
        let is_since = self.orders.get(&utt).is_some_and(|it| asked > it.kept);
        if let Some(end) = self.pieces.get_mut(&name_missing_end(utt))
            && is_since
            && end.is_noticed
        {
            end.heard.get_or_insert_default();
        }
        let known_ms = self.player.find_sample(self.now_ms) / SAMPLES_PER_MS;
        if let Some(pass) = self.find_pass(utt, asked) {
            // It cannot be about what was said after it came.
            pass.until_ms = pass.until_ms.min(known_ms);
        }
        self.count_pieces_in_answers(utt);
        let Some(pass) = self.find_pass(utt, asked) else {
            return;
        };
        if pass.heard.is_none() {
            pass.heard = Some(words);
            return;
        }
        let mut other = pass.clone();
        other.heard = Some(words);
        // Nobody said these words, or fewer of them.
        other.is_made_up = true;
        let passes = self.orders.get_mut(&utt).map(|it| &mut it.passes);
        if let Some(passes) = passes
            && let Some(place) = passes.iter().rposition(|it| it.asked == asked)
        {
            // An answer without words is no text yet.
            let is_first_text = passes[place].heard.as_ref().is_some_and(Vec::is_empty);
            passes.insert(place + usize::from(is_first_text), other);
        }
    }

    /// What GRUVE hears now. However late an answer is, it counts.
    fn note_heard(&mut self, event: &Event, cause: u64) {
        let about = match event {
            Event::TextSegment { seg, .. } => self.pieces.get(seg).and_then(|it| it.order),
            Event::TextWhole { utt, .. } => Some(*utt),
            _ => None,
        };
        if let Some(order) = about.and_then(|utt| self.orders.get_mut(&utt)) {
            order.answered = self.player.count_events() + 1;
        }
        match event {
            Event::TextSegment {
                seg,
                rev,
                text,
                last,
                witness,
            } => {
                let piece = self.pieces.get_mut(seg);
                let Some(piece) = piece.filter(|it| it.order.is_some()) else {
                    return;
                };
                let is_newer = piece.rev.is_none_or(|known| known < *rev);
                if !last {
                    if is_newer && piece.heard.is_none() {
                        piece.rev = Some(*rev);
                        piece.is_draft_warned |= *witness != Witness::Clear;
                    }
                    return;
                }
                note_answered(piece, cause);
                piece.note_final(
                    self.now_ms,
                    Final {
                        rev: *rev,
                        words: list_words(text),
                        witness: *witness,
                    },
                );
            }
            Event::TextFailed { seg, .. } => {
                if let Some(piece) = self.pieces.get_mut(seg) {
                    note_answered(piece, cause);
                }
            }
            Event::TextWhole { utt, text } => {
                self.note_whole(*utt, cause, list_words(text));
            }
            Event::TextWholeFailed { utt, .. } => {
                if let Some(pass) = self.find_pass(*utt, cause) {
                    pass.has_failed = true;
                }
            }
            _ => {}
        }
    }

    /// What the event means for the world, before the machine has seen it.
    fn follow_event(&mut self, event: &Event) {
        self.voice.now = self.player.count_events() + 1;
        self.voice.follow_event(event);
        let orders = self.orders.iter();
        let is_older = |order: &Order| self.voice.can_be_newer_than(order.given);
        let older = orders.filter(|(_, order)| is_older(order));
        self.perhaps_older_than_voice = older.map(|(utt, _)| *utt).collect();
        // Also one that the assistant has already.
        let mut waiting = self.orders.values().filter(|it| it.rest.is_none());
        self.is_order_perhaps_newest = waiting.any(|it| self.voice.can_be_older_than(it.given));
        match event {
            Event::MicUp { .. } => {
                if !self.is_mic_up {
                    let new = (self.now_ms, self.player.count_events());
                    self.new_microphones.push(new);
                }
                self.is_mic_up = true;
            }
            Event::MicDown { .. } => {
                self.is_mic_up = false;
                let known = self.player.count_events();
                let is_recording = self.player.snapshot().ear == EarState::Capturing;
                let captured = self.capturing.filter(|_| is_recording);
                for (utt, order) in &mut self.orders {
                    if self.player.is_end_awaited(*utt) || Some(*utt) == captured {
                        order.lost = Some(known);
                    }
                }
                for piece in self.pieces.values_mut() {
                    piece.cut_off();
                }
                let is_speech = |due: &Due| {
                    matches!(
                        due.event,
                        Event::SpeechStart { .. } | Event::SpeechEnd { .. }
                    )
                };
                self.due.retain(|due| !is_speech(due));
            }
            Event::SpeechStart { seg, .. } => {
                if let Some(piece) = self.pieces.get_mut(seg) {
                    piece.is_noticed = true;
                    // After that long, nobody knows any more what came before it.
                    // Next to its beginning, nobody can tell which came first.
                    let near_ms = self.now_ms.min(piece.began_ms + LAG_MS);
                    let known_ms = self.now_ms.saturating_sub(NOTICED_MS).max(near_ms);
                    let known = self.player.count_events_until(known_ms);
                    piece.began_last = piece.began_last.max(known);
                }
            }
            Event::SpeechEnd { seg, .. } => {
                if let Some(piece) = self.pieces.get_mut(seg) {
                    piece.is_going_on = false;
                }
            }
            Event::PcAudio { playing } => {
                // The machine counts from the newest sample that it knows, and allows for that.
                let known_ms = self.player.find_sample(self.now_ms) / SAMPLES_PER_MS;
                self.sound_until_ms = known_ms + LAG_MS + LINGERS_MS;
                self.is_pc_playing = *playing;
                if *playing {
                    self.note_sound_over_speech();
                }
            }
            Event::Dictation { active } => {
                let known_ms = self.player.find_sample(self.now_ms) / SAMPLES_PER_MS;
                match *active {
                    true => self.dictated_ms = known_ms + LAG_MS..u64::MAX,
                    false => self.dictated_ms.end = known_ms,
                }
                self.is_dictating = *active;
            }
            Event::AgentDown { .. } => {
                self.due.retain(|due| due.source != Source::Assistant);
                self.free_ms = self.now_ms;
            }
            Event::WorkerDone { worker, .. } => {
                self.workers.remove(worker);
            }
            _ => {}
        }
    }

    fn follow_effects(&mut self, event: &Event, effects: &[Effect]) {
        self.note_who_asks(event, effects);
        let cause = self.player.count_events();
        self.voice.now = cause;
        let rows = self.player.list_last_rows();
        let is_listening = self.is_dictating || self.player.snapshot().ear == EarState::Capturing;
        let result = self
            .voice
            .follow_effects(Some(event), &rows, effects, is_listening);
        self.demand(result.is_ok(), result.err().unwrap_or_default());
        self.follow_voice();
        let is_voice_stopped = effects
            .iter()
            .any(|it| matches!(it, Effect::StopSpeech { .. }));
        self.demand(
            !is_never_mind(event) || !is_voice_stopped || !self.is_order_perhaps_newest,
            "the voice is taken back, and an order may have been meant",
        );
        let by = self.find_obeyed(effects);
        let mut said = by.map_or_else(Vec::new, |utt| self.find_hearing(utt).list_commands());
        if let Some(utt) = by {
            // A "don't" can still come, so nothing may have been taken back or sent for these.
            let hearing = self.find_hearing(utt);
            let is_early = |it: &Said| {
                matches!(it.command, Command::NeverMind | Command::TryAgain)
                    && hearing.is_answer_awaited(it.command, self.now_ms)
            };
            said.retain(|it| !is_early(it));
        }
        said.extend(self.find_fresh_call(effects));
        for effect in effects {
            if matches!(effect, Effect::StopAgent) {
                self.demand(
                    self.is_stop_wanted(event, effects, &said)
                        || matches!(event, Event::TimerFired { .. }),
                    "the assistant is stopped, and nobody said so",
                );
            }
            self.follow_effect(event, cause, effect, by, &said);
        }
        self.check_ended(&said);
        self.check_stop();
        self.check_settling();
        self.follow_questions();
    }

    /// Whoever speaks while GRUVE does may be GRUVE.
    fn follow_voice(&mut self) {
        let is_playing = self.voice.is_playing();
        if self.was_voice_playing {
            let known_ms = self.player.find_sample(self.now_ms) / SAMPLES_PER_MS;
            self.sound_until_ms = known_ms + LAG_MS + LINGERS_MS;
        }
        self.was_voice_playing = is_playing;
        if is_playing {
            self.note_sound_over_speech();
        }
    }

    /// Answers can be lost, so nothing may depend on them alone.
    fn check_settling(&self) {
        let utterances = self.player.snapshot().utterances;
        let mut settling = utterances.iter().filter(|it| it.stage == Stage::Settling);
        self.demand(
            settling.all(|it| self.player.is_settling_limited(it.utt)),
            "an order waits for an answer without a time limit",
        );
    }

    /// The order that opens a fresh conversation goes out in this step.
    fn find_fresh_call(&self, effects: &[Effect]) -> Option<Said> {
        let sent = effects.iter().find_map(|effect| match effect {
            Effect::Emit(Event::UttStage {
                utt,
                stage: Stage::Sending,
            }) => Some(*utt),
            _ => None,
        })?;
        let order = &self.orders[&sent];
        let is_first_try = order.typed.is_none() && !order.was_kept && order.times_sent == 0;
        is_first_try.then(|| self.find_hearing(sent).find_fresh_call())?
    }

    /// After "stop" and "fresh conversation", nothing goes on that was ordered before.
    fn check_ended(&self, said: &[Said]) {
        let ends = |it: &&Said| matches!(it.command, Command::Stop | Command::Fresh);
        let Some(said) = said.iter().find(ends).filter(|it| it.is_certain) else {
            return;
        };
        let goes_on = |order: &Order| {
            order.rest.is_none()
                && !order.is_sent
                && order.typed.is_some()
                && order.given <= said.began
        };
        self.demand(
            !self.orders.values().any(goes_on),
            "an order goes on that was stopped",
        );
    }

    /// "Stop" never waits for anything once it is known. Only a kept one is recognised again first.
    fn check_stop(&self) {
        let is_waiting = |order: &Order| {
            let is_new = !order.was_kept && order.times_sent == 0;
            is_new && order.rest.is_none() && order.typed.is_none()
        };
        for (utt, _) in self.orders.iter().filter(|(_, order)| is_waiting(order)) {
            let is_known = self.find_hearing(*utt).is_stop_known();
            self.demand(!is_known, "somebody said stop, and it is not obeyed");
        }
    }

    /// This PC makes sound. It can be in every recording that is not finished.
    fn note_sound_over_speech(&mut self) {
        let utterances = self.player.snapshot().utterances;
        let is_unfinished = |utt: UttId| {
            let mut stages = utterances.iter().filter(|it| it.utt == utt);
            stages.any(|it| matches!(it.stage, Stage::Collecting | Stage::Settling))
        };
        // Nobody has told its end, but whoever has the text of the recording has gone on.
        let is_past = |it: &Piece| it.is_end_withheld && !it.order.is_none_or(is_unfinished);
        let pieces = self.pieces.values_mut().filter(|it| it.is_going_on);
        for piece in pieces.filter(|it| !is_past(it)) {
            piece.is_over_sound = true;
        }

        if !self.is_mic_up {
            return;
        }
        let known_ms = self.player.find_sample(self.now_ms) / SAMPLES_PER_MS;
        let is_recording = self.player.snapshot().ear == EarState::Capturing;
        let captured = self.capturing.filter(|_| is_recording);
        // The sound of the last moment comes after the key.
        let ended = self.ended_by_key.iter();
        let ended = ended.filter(|(_, ms, seq)| known_ms < self.find_latest(*ms, *seq));
        let recorded: Vec<_> = ended.map(|it| it.0).chain(captured).collect();
        for order in self.orders.values_mut() {
            order.is_sound_behind_it = true;
        }
        for utt in recorded {
            self.orders.entry(utt).or_default().is_over_sound = true;
        }
    }

    /// A question that comes or goes while somebody speaks leaves open which one they mean.
    fn follow_questions(&mut self) {
        let asks = self.player.snapshot().asks;
        let newest = asks.last().map(|ask| ask.ask);
        if newest != self.newest_question {
            self.question_turns += 1;
            self.newest_question_ms = self.now_ms;
        }
        self.newest_question = newest;
        for piece in self.pieces.values_mut().filter(|it| it.is_going_on) {
            piece.asked = piece.asked.filter(|asked| Some(asked.ask) == newest);
        }
    }

    fn note_meanings(&mut self) {
        let spoken = self.orders.iter().filter(|(_, it)| !it.pieces.is_empty());
        let spoken: Vec<_> = spoken.map(|(utt, _)| *utt).collect();
        for utt in spoken {
            let meanings = self.find_hearing(utt).list_meanings(self.now_ms);
            self.orders.get_mut(&utt).unwrap().meanings = meanings;
        }
    }

    fn feed(&mut self, cause: u64, event: Event) {
        self.follow_event(&event);
        self.note_heard(&event, cause);
        self.note_meanings();
        let snapshot = self.player.snapshot();
        let mut open = snapshot.utterances.iter();
        let current = open.find(|open| Some(open.utt) == self.capturing);
        let before = (snapshot.ear, current.map(|open| open.stage));

        let cause = (cause > 0).then_some(cause);
        let effects = self.player.play_event(self.now_ms, cause, event.clone());
        self.note_key_ends(&effects);
        self.place_speech(&event, before, &effects);
        self.follow_effects(&event, &effects);
    }

    /// Plays what is due next, an answer or a timer. Whether there was anything.
    fn go_on(&mut self, until_ms: u64) -> bool {
        let next = (0..self.due.len()).min_by_key(|place| self.due[*place].at_ms);
        let next = next.filter(|place| self.due[*place].at_ms <= until_ms);
        let due_ms = next.map_or(until_ms, |place| self.due[place].at_ms);
        if let Some((at_ms, effects)) = self.player.fire_next(due_ms) {
            self.now_ms = self.now_ms.max(at_ms);
            let generation = 0;
            let timer = gruve_events::Timer::Tail;
            self.note_key_ends(&effects);
            self.follow_effects(&Event::TimerFired { timer, generation }, &effects);
            return true;
        }
        let Some(place) = next else {
            return false;
        };
        let Due {
            at_ms,
            cause,
            event,
            ..
        } = self.due.remove(place);
        self.now_ms = self.now_ms.max(at_ms);
        self.feed(cause, event);
        true
    }

    fn wait(&mut self, length_ms: u64) {
        let until_ms = self.now_ms + length_ms;
        while self.go_on(until_ms) {}
        self.now_ms = until_ms;
    }

    fn check_end(&mut self) {
        let snapshot = self.player.snapshot();
        self.demand(!self.player.is_timer_running(), "a timer never ends");
        self.demand(snapshot.utterances.is_empty(), "an order never rests");
        let mut orders = self.orders.values();
        let is_every_rest_known = orders.all(|order| order.rest.is_some());
        self.demand(is_every_rest_known, "nobody hears that an order rests");
        let is_listening = matches!(snapshot.ear, EarState::Capturing | EarState::Tail);
        self.demand(!is_listening, "GRUVE never stops listening");
        // A dictation that never ends holds it up for good.
        let is_quiet = self.voice.is_quiet() && snapshot.speaking.is_none();
        self.demand(is_quiet || self.is_dictating, "a speech never ends");
        self.demand(
            !self.is_media_paused || snapshot.run_open,
            "the music never goes on",
        );
    }

    /// Whether GRUVE dies right behind the key, and nobody has told it yet that the last words were
    /// still going on.
    fn has_unnoticed_end(&self, utt: UttId) -> bool {
        let mut ended = self.ended_by_key.iter();
        let ended = ended.rfind(|(ended, ..)| *ended == utt);
        ended.is_some_and(|(_, ended_ms, _)| {
            let mut unnoticed = self.player.unnoticed.iter();
            unnoticed.any(|began| *began < ended_ms * SAMPLES_PER_MS)
        }) && self.has_unnoticed_words(utt)
    }

    /// Whoever was still speaking to this order may have said more, and nobody knows. If the key had
    /// ended it, an answer about the whole recording has it.
    fn miss_the_end(&mut self, utt: UttId, is_known_to_end: bool, is_over_sound: bool) {
        let seg = name_missing_end(utt);
        let piece = Piece {
            words: Vec::new(),
            witness: Witness::Unknown,
            asked: None,
            began: self.orders[&utt].given,
            began_last: self.orders[&utt].given,
            began_ms: self.now_ms,
            to: self.now_ms * SAMPLES_PER_MS,
            is_over_sound,
            is_going_on: false,
            is_cut: !is_known_to_end,
            is_end_withheld: false,
            is_noticed: is_known_to_end,
            order: Some(utt),
            heard: None,
            finals: Vec::new(),
            answers: Vec::new(),
            counting: Vec::new(),
            first_words_ms: None,
            is_doubted: false,
            requests: Vec::new(),
            rev: None,
            is_heard_as_echo: false,
            is_draft_warned: false,
            is_untold_end: is_known_to_end,
        };
        self.pieces.insert(seg, piece);
        if let Some(order) = self.orders.get_mut(&utt) {
            order.pieces.push(seg);
        }
    }

    /// Everything around the machine dies with it. What was really said stays as it was, but no
    /// answer about it comes any more.
    fn restart(&mut self) {
        let open = self.player.snapshot().utterances;
        let is_over_sound = self.is_pc_playing || self.voice.is_playing();
        for OpenUtterance { utt, stage, .. } in open {
            match stage {
                Stage::Collecting => self.miss_the_end(utt, false, is_over_sound),
                Stage::Settling if self.has_unnoticed_end(utt) => {
                    self.miss_the_end(utt, true, self.was_sound_at_key);
                }
                _ => {}
            }
        }
        self.due.clear();
        self.voice = Voice::default();
        // A restart takes longer than any sound lingers.
        self.now_ms += LAG_MS + LINGERS_MS;
        (self.was_voice_playing, self.sound_until_ms) = (false, 0);
        self.workers.clear();
        self.capturing = None;
        self.rest_of_phrase = None;
        self.free_ms = self.now_ms;
        // Whoever paused the music has to let it go on when GRUVE dies.
        self.is_media_paused = false;
        for piece in self.pieces.values_mut() {
            piece.lose_answers();
        }
        for order in self.orders.values_mut() {
            order.lose_answers();
        }

        let before = self.player.snapshot().kept;
        let effects = self.player.restart(self.now_ms);
        let after = self.player.snapshot().kept;
        let keeps_words = before.iter().all(|order| {
            let text = after.iter().find(|it| it.utt == order.utt);
            let truth = &self.orders[&order.utt];
            // What came after it was kept can show that its text was wrong.
            truth.answered > truth.kept
                || text.is_some_and(|it| has_as_many_words(&it.text, &order.text))
        });
        self.demand(keeps_words, "a restart changes the words of a kept order");
        let seq = self.player.count_events();
        for kept in after {
            if let Some(order) = self.orders.get_mut(&kept.utt) {
                order.restored = Some((seq, list_words(&kept.text)));
            }
        }
        let now = self.player.count_events();
        self.restarted = now;
        for effect in &effects {
            let is_quiet = matches!(effect, Effect::Emit(_) | Effect::Cue { .. });
            self.demand(is_quiet, "a restart does something by itself");
            let Effect::Emit(Event::UttRest { utt, rest }) = effect else {
                continue;
            };
            let is_open = self.orders[utt].rest.is_none();
            let is_kept = *rest == Rest::Kept(KeptWhy::Restarted);
            self.demand(is_open && is_kept, "a restart does not keep an order");
            if let Some(order) = self.orders.get_mut(utt) {
                order.rest = Some(*rest);
                order.begin_to_rest(now);
                (order.was_kept, order.kept) = (true, now);
            }
        }
        let mut orders = self.orders.values();
        let is_at_rest = orders.all(|order| order.rest.is_some());
        self.demand(is_at_rest, "a restart forgets an order");
        self.follow_questions();

        // The listener tells how things are as soon as it is there again.
        let source = "desk".to_owned();
        self.feed(0, Event::MicUp { source });
        if self.is_pc_playing {
            self.feed(0, Event::PcAudio { playing: true });
        }
        if self.is_dictating {
            self.feed(0, Event::Dictation { active: true });
        }
    }

    fn play(&mut self) {
        let source = "desk".to_owned();
        self.player.chunk_ms = self.dice.pick(&[1, 32, LAG_MS]);
        self.feed(0, Event::MicUp { source });

        let length = 12 + (self.number / 50).min(60);
        for _ in 0..length {
            let longest_ms = match self.dice.one_in(8) {
                true => 15_000,
                false => 1_500,
            };
            let length_ms = self.dice.below(longest_ms);
            self.wait(length_ms);
            if self.has_restarts && self.dice.one_in(20) {
                self.restart();
            }
            if self.is_hasty && self.dice.one_in(4) {
                self.haste = 2 + self.dice.below(5);
                if let Some(event) = self.worker_asks().filter(|_| self.is_smooth) {
                    self.feed(0, event);
                    self.wait(3 * REACTION_MS);
                }
            }
            while self.haste > 0 {
                if let Some(event) = self.person_hurries() {
                    self.feed(0, event);
                }
                let pause_ms = self.dice.below(60);
                self.wait(pause_ms);
            }
            if let Some(event) = self.person_acts() {
                self.feed(0, event);
            }
        }

        for _ in 0..PATIENCE {
            if !self.go_on(u64::MAX) {
                break;
            }
        }
        self.check_end();
    }
}

/// Whether the person used the bar or the keyboard, where a command is about everything so far.
fn is_by_hand(event: &Event) -> bool {
    match event {
        Event::User { .. } | Event::KeptChosen { .. } => true,
        Event::Typed { text } => read_command(&list_words(text)).is_some(),
        _ => false,
    }
}

/// No recogniser is ever asked about this piece, so its number only has to be unused.
fn name_missing_end(utt: UttId) -> SegId {
    SegId(u64::MAX - utt.0)
}

fn is_never_mind(event: &Event) -> bool {
    match event {
        Event::User { command } => *command == Command::NeverMind,
        Event::Typed { text } => read_command(&list_words(text)) == Some(Command::NeverMind),
        _ => false,
    }
}

fn note_answered(piece: &mut Piece, cause: u64) {
    let mut requests = piece.requests.iter_mut();
    if let Some(request) = requests.find(|it| it.asked == cause) {
        request.is_answered = true;
    }
}

fn has_as_many_words(text: &str, known: &str) -> bool {
    list_words(text).len() >= list_words(known).len()
}

fn clean_up(raw: &str) -> String {
    format!("Clean: {raw}")
}

#[test]
fn no_spoken_conversation_breaks_a_rule() {
    play_all(|number| Conversation::new(number, false).play());
}

/// Someone in a hurry, where nobody can tell from the sound alone what came first.
#[test]
fn no_hasty_spoken_conversation_breaks_a_rule() {
    play_all(|number| {
        let mut conversation = Conversation::new(number, false);
        conversation.is_hasty = true;
        conversation.play();
    });
}

#[test]
fn no_smooth_spoken_conversation_breaks_a_rule() {
    play_all(|number| Conversation::new(number, true).play());
}

#[test]
fn no_spoken_conversation_with_restarts_breaks_a_rule() {
    play_all(|number| {
        let mut conversation = Conversation::new(number, false);
        conversation.has_restarts = true;
        conversation.is_hasty = number % 2 == 0;
        conversation.play();
    });
}

/// Someone in a hurry who is always understood.
#[test]
fn no_quick_spoken_conversation_breaks_a_rule() {
    play_all(|number| {
        let mut conversation = Conversation::new(number, true);
        conversation.is_hasty = true;
        conversation.play();
    });
}
