//! Thousands of random conversations with a microphone. The person speaks, goes on, presses the key
//! at any moment and loses the microphone, while the recogniser fails, is late or answers twice.
//! The test knows every word that was really said, and by whom.
//!
//! The assistant is well-behaved here, because `random.rs` is about the other kind. A failure
//! prints the conversation as a trace. `CONVERSATION` and `CONVERSATIONS` work as there.

mod dice;
mod player;

use std::collections::{BTreeMap, BTreeSet};

use dice::{Dice, play_all};
use gruve_events::{
    AskId, Began, CallId, Command, EarState, Effect, Event, KeptWhy, Kind, Outcome, Problem,
    PromptId, Prompting, Report, Rest, SegId, Stage, State, Tool, UttId, Witness, WorkerId,
};
use player::Player;

const SAMPLES_PER_MS: u64 = 16;
/// The end of speech is only noticed after a short silence.
const SILENCE_MS: u64 = 400;
/// A conversation that is still busy after so many steps never comes to rest.
const PATIENCE: usize = 4_000;

/// One stretch of sound between two pauses, as it really was.
struct Piece {
    /// Empty for a noise.
    words: Vec<String>,
    witness: Witness,
    /// The newest open question when it began.
    asked: Option<AskId>,
    /// The PC made sound at some moment of it.
    is_over_sound: bool,
    is_going_on: bool,
    /// The order that it is a part of.
    order: Option<UttId>,
}

#[derive(Default)]
struct Order {
    /// The words, if it was typed.
    typed: Option<Vec<String>>,
    pieces: Vec<SegId>,
    rest: Option<Rest>,
    was_kept: bool,
    is_sent: bool,
    times_sent: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Person,
    Recogniser,
    Assistant,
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
    dice: Dice,
    player: Player,
    now_ms: u64,
    due: Vec<Due>,

    is_mic_up: bool,
    is_dictating: bool,
    is_pc_playing: bool,
    is_media_paused: bool,
    pieces: BTreeMap<SegId, Piece>,
    revisions: BTreeMap<SegId, u32>,
    orders: BTreeMap<UttId, Order>,
    /// The order that was spoken last.
    capturing: Option<UttId>,
    words: u64,
    calls: u64,
    questions: u64,
    serious_questions: BTreeSet<AskId>,
    /// Those that still work, with the event that gave the job.
    workers: BTreeMap<WorkerId, u64>,
    /// When the assistant is free again.
    free_ms: u64,
}

/// The words alone, as somebody would compare two texts by ear.
fn list_words(text: &str) -> Vec<String> {
    let words = text.split(|it: char| !it.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

fn write_text(words: &[String]) -> String {
    match words.is_empty() {
        true => String::new(),
        false => format!("{}.", words.join(" ")),
    }
}

fn is_named(words: &[String]) -> bool {
    words.iter().any(|word| word == "computer")
}

/// What the words mean if they are exactly one command. GRUVE's name or a "yes" can lead in, and
/// the name or "thank you" can follow.
fn read_command(words: &[String]) -> Option<Command> {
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

impl Conversation {
    fn new(number: u64, is_smooth: bool) -> Conversation {
        Conversation {
            number,
            is_smooth,
            dice: Dice::new(number),
            player: Player::new(),
            now_ms: 0,
            due: Vec::new(),
            is_mic_up: false,
            is_dictating: false,
            is_pc_playing: false,
            is_media_paused: false,
            pieces: BTreeMap::new(),
            revisions: BTreeMap::new(),
            orders: BTreeMap::new(),
            capturing: None,
            words: 0,
            calls: 0,
            questions: 0,
            serious_questions: BTreeSet::new(),
            workers: BTreeMap::new(),
            free_ms: 0,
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

    /// The words of an order, without what the PC said itself.
    fn list_words_of(&self, utt: UttId) -> Vec<String> {
        let order = &self.orders[&utt];
        if let Some(typed) = &order.typed {
            return typed.clone();
        }
        let pieces = order.pieces.iter().map(|seg| &self.pieces[seg]);
        let own = pieces.filter(|piece| piece.witness != Witness::Echo);
        own.flat_map(|piece| piece.words.clone()).collect()
    }

    /// Everything that the recording of an order contains by now.
    fn list_recorded_words(&self, utt: UttId) -> Vec<String> {
        let pieces = self.orders[&utt].pieces.iter().map(|seg| &self.pieces[seg]);
        let over = pieces.filter(|piece| !piece.is_going_on);
        over.flat_map(|piece| piece.words.clone()).collect()
    }

    fn think_of_words(&mut self) -> Vec<String> {
        let phrases = [
            "stop",
            "never mind",
            "try again",
            "yes",
            "yes",
            "no",
            "computer yes",
            "computer yes",
            "computer",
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

    fn begin_to_speak(&mut self) -> Event {
        let seg = SegId(self.pieces.len() as u64 + 1);
        let is_pc = self.is_pc_playing && self.dice.one_in(3);
        let is_noise = self.dice.one_in(10);
        let witness = match (is_pc, self.is_pc_playing && self.dice.one_in(4)) {
            (true, false) => Witness::Echo,
            (_, true) => Witness::Unknown,
            (false, false) => Witness::Clear,
        };
        let words = match is_noise {
            true => Vec::new(),
            false => self.think_of_words(),
        };
        let asks = self.player.snapshot().asks;
        let piece = Piece {
            words,
            witness,
            asked: asks.last().map(|ask| ask.ask),
            is_over_sound: self.is_pc_playing,
            is_going_on: true,
            order: None,
        };
        let length_ms = SILENCE_MS + 200 + self.dice.below(2_500);
        let end = Event::SpeechEnd {
            seg,
            from: self.now_ms * SAMPLES_PER_MS,
            to: (self.now_ms + length_ms - SILENCE_MS) * SAMPLES_PER_MS,
        };
        self.pieces.insert(seg, piece);
        self.expect(length_ms, Source::Person, 0, end);
        Event::SpeechStart {
            seg,
            sample: self.now_ms * SAMPLES_PER_MS,
        }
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

    fn person_acts(&mut self) -> Option<Event> {
        let is_silent = !self.is_anybody_speaking();
        Some(match self.dice.below(24) {
            0..=9 if is_silent && self.is_mic_up => self.begin_to_speak(),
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
                Event::Typed {
                    text: format!("word{}", self.words),
                }
            }
            18 => {
                let commands = [Command::Stop, Command::NeverMind, Command::TryAgain];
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
            self.expect(again_ms, source, cause, event.clone());
        }
        self.expect(after_ms, source, cause, event);
    }

    fn recognise_piece(&mut self, cause: u64, seg: SegId) {
        let piece = &self.pieces[&seg];
        let (text, witness) = (write_text(&piece.words), piece.witness);
        let rev = self.revisions.entry(seg).or_default();
        *rev += 2;
        let rev = *rev;
        if self.dice.one_in(4) {
            let draft = Event::TextSegment {
                seg,
                rev: rev - 1,
                text: "draft".to_owned(),
                last: false,
                witness,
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
        let state = self.dice.pick(&[State::Complete, State::Yes]);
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

    fn check_order(&mut self, utt: UttId, raw: &str, cleaned: Option<&str>) {
        let order = &self.orders[&utt];
        let mut others = self.orders.range(..utt);
        let is_waiting = |order: &Order| order.rest.is_none() && !order.is_sent && !order.was_kept;
        self.demand(
            order.was_kept || !others.any(|(_, order)| is_waiting(order)),
            "a later order overtakes an earlier one",
        );
        self.demand(
            order.times_sent == 0 || order.was_kept,
            "an order is sent twice",
        );
        let mut pieces = order.pieces.iter().map(|seg| &self.pieces[seg]);
        self.demand(
            !pieces.any(|piece| piece.is_going_on),
            "an order is sent while somebody still speaks",
        );
        self.demand(
            list_words(raw) == self.list_words_of(utt),
            "an order is sent with other words than were said",
        );
        let is_its_own = cleaned.is_none_or(|text| text == clean_up(raw));
        self.demand(
            is_its_own,
            "an order is sent with the clean text of another",
        );

        if let Some(order) = self.orders.get_mut(&utt) {
            order.times_sent += 1;
        }
    }

    fn check_rest(&mut self, event: &Event, utt: UttId, rest: Rest, is_by_command: bool) {
        let words = self.list_words_of(utt);
        let order = &self.orders[&utt];
        let was_open = matches!(order.rest, None | Some(Rest::Kept(_)));
        self.demand(was_open, "an order comes to rest twice");
        match rest {
            Rest::Empty => self.demand(
                words.iter().all(|word| word == "computer"),
                "words are thrown away",
            ),
            Rest::Done => self.demand(
                order.times_sent > 0 || read_command(&words).is_some(),
                "an order is done that was never sent",
            ),
            Rest::Dropped => {
                let is_by_hand = matches!(event, Event::User { .. } | Event::KeptChosen { .. });
                self.demand(
                    is_by_hand || is_by_command,
                    "an order is dropped, and nobody said so",
                );
            }
            Rest::Kept(why) => self.demand(
                !self.is_smooth || why == KeptWhy::MicLost || order.was_kept,
                "an order is kept although everything went well",
            ),
            Rest::Parked => self.demand(false, "nothing can be parked yet"),
        }
        if let Some(order) = self.orders.get_mut(&utt) {
            order.rest = Some(rest);
            order.was_kept |= matches!(rest, Rest::Kept(_));
        }
    }

    /// A "yes" or "no" has to be about the question that was open when it was said.
    fn check_answer(&self, ask: AskId, allow: bool, spoken: Option<UttId>) {
        let Some(utt) = spoken else {
            return;
        };
        let answer = match allow {
            true => "yes",
            false => "no",
        };
        let pieces = self.orders[&utt].pieces.iter().map(|seg| &self.pieces[seg]);
        let has_answer = |piece: &&Piece| piece.words.iter().any(|word| word == answer);
        let own = |piece: &&Piece| piece.witness != Witness::Echo;
        let Some(piece) = pieces.filter(own).find(has_answer) else {
            return self.demand(!allow, "a step is allowed, and nobody said yes");
        };
        self.demand(
            piece.asked == Some(ask),
            "the answer was for another question",
        );
        if allow && !is_named(&self.list_words_of(utt)) {
            self.demand(
                !self.serious_questions.contains(&ask),
                "a bare yes allows what cannot be undone",
            );
            self.demand(
                !piece.is_over_sound && piece.witness == Witness::Clear,
                "a yes counts without the name although the PC may have said it",
            );
        }
    }

    fn follow_effect(&mut self, event: &Event, cause: u64, effect: &Effect, by: Option<UttId>) {
        match effect {
            Effect::TranscribeSegment { utt, seg, .. } => {
                let is_part = self.pieces[seg].order == Some(*utt);
                self.demand(is_part, "speech is transcribed that belongs to no order");
                self.recognise_piece(cause, *seg);
            }
            Effect::TranscribeWhole { utt, .. } => {
                let (utt, problem) = (*utt, Problem::Network);
                let text = write_text(&self.list_recorded_words(utt));
                let good = Event::TextWhole { utt, text };
                let bad = Event::TextWholeFailed { utt, problem };
                self.answer(Source::Recogniser, cause, good, bad);
            }
            Effect::AskJudge { ask, .. } => self.judge(*ask),
            Effect::Shape { utt, raw } => {
                let (utt, problem, text) = (*utt, Problem::Network, clean_up(raw));
                let good = Event::Shaped { utt, text };
                let bad = Event::ShapeFailed { utt, problem };
                self.answer(Source::Recogniser, cause, good, bad);
            }

            Effect::StartAgent => {
                let after_ms = 500 + self.dice.below(2_000);
                self.expect(after_ms, Source::Assistant, 0, Event::AgentUp);
            }
            Effect::Prompt { prompt, body } => {
                if let Prompting::Order(facts) = body {
                    self.check_order(facts.utt, &facts.raw, facts.cleaned.as_deref());
                }
                self.assistant_takes(*prompt);
            }
            Effect::StopAgent => {
                self.due.retain(|due| due.source != Source::Assistant);
                self.free_ms = self.now_ms;
                let is_said = by.is_some_and(|utt| {
                    read_command(&self.list_words_of(utt)) == Some(Command::Stop)
                });
                let is_by_hand = matches!(event, Event::User { .. } | Event::KeptChosen { .. });
                self.demand(
                    is_said
                        || is_by_hand
                        || by.is_some()
                        || matches!(event, Event::TimerFired { .. }),
                    "the assistant is stopped, and nobody said so",
                );
            }
            Effect::ProbeAgent => self.expect(50, Source::Assistant, cause, Event::AgentAlive),
            Effect::StartWorker { worker, .. } => self.worker_begins(cause, *worker),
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
                if let Event::Typed { text } = event {
                    order.typed = Some(list_words(text));
                }
                if *began == Began::Key {
                    self.capturing = Some(*utt);
                }
            }
            Effect::Emit(Event::UttStage { utt, stage }) => {
                if let Some(order) = self.orders.get_mut(utt) {
                    order.rest = None;
                    order.is_sent = *stage == Stage::Sent;
                }
            }
            Effect::Emit(Event::UttRest { utt, rest }) => {
                self.check_rest(event, *utt, *rest, by.is_some());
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
                let is_new = order.typed.is_none() && order.times_sent == 0;
                is_new.then_some(*utt)
            }
            _ => None,
        })
    }

    /// Which order the speech that has just begun is a part of.
    fn place_speech(
        &mut self,
        event: &Event,
        before: (EarState, Option<Stage>),
        effects: &[Effect],
    ) {
        let is_reopened = effects
            .iter()
            .any(|effect| matches!(effect, Effect::Emit(Event::UttReopened { .. })));
        match event {
            Event::SpeechStart { seg, .. } => {
                let (ear, stage) = before;
                let is_open = matches!(stage, Some(Stage::Settling | Stage::Checking));
                self.demand(
                    ear != EarState::Tail || !is_open || is_reopened,
                    "somebody goes on, and it is not noticed",
                );
                if ear == EarState::Capturing || is_reopened {
                    self.join_speech(*seg);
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
                self.orders.entry(utt).or_default();
                self.capturing = Some(utt);
                // Whoever has just begun to speak means the whole sentence.
                let speaking = self.pieces.iter();
                let mut speaking = speaking.filter(|(_, it)| it.is_going_on && it.order.is_none());
                if let Some(seg) = speaking.next().map(|(seg, _)| *seg) {
                    self.join_speech(seg);
                }
            }
            _ => {}
        }
    }

    fn join_speech(&mut self, seg: SegId) {
        let order = self.capturing;
        if let Some(piece) = self.pieces.get_mut(&seg) {
            piece.order = order;
        }
        if let Some(order) = order.and_then(|utt| self.orders.get_mut(&utt)) {
            order.pieces.push(seg);
        }
    }

    // How it goes

    /// What the event means for the world, before the machine has seen it.
    fn follow_event(&mut self, event: &Event) {
        match event {
            Event::MicUp { .. } => self.is_mic_up = true,
            Event::MicDown { .. } => {
                self.is_mic_up = false;
                for piece in self.pieces.values_mut() {
                    piece.is_going_on = false;
                }
                let is_end = |due: &Due| matches!(due.event, Event::SpeechEnd { .. });
                self.due.retain(|due| !is_end(due));
            }
            Event::SpeechEnd { seg, .. } => {
                if let Some(piece) = self.pieces.get_mut(seg) {
                    piece.is_going_on = false;
                }
            }
            Event::PcAudio { playing } => {
                self.is_pc_playing = *playing;
                for piece in self.pieces.values_mut().filter(|it| it.is_going_on) {
                    piece.is_over_sound |= playing;
                }
            }
            Event::Dictation { active } => self.is_dictating = *active,
            Event::WorkerDone { worker, .. } => {
                self.workers.remove(worker);
            }
            _ => {}
        }
    }

    fn follow_effects(&mut self, event: &Event, effects: &[Effect]) {
        let cause = self.player.count_events();
        let by = self.find_obeyed(effects);
        for effect in effects {
            self.follow_effect(event, cause, effect, by);
        }
    }

    fn feed(&mut self, cause: u64, event: Event) {
        self.follow_event(&event);
        let snapshot = self.player.snapshot();
        let mut open = snapshot.utterances.iter();
        let current = open.find(|open| Some(open.utt) == self.capturing);
        let before = (snapshot.ear, current.map(|open| open.stage));

        let cause = (cause > 0).then_some(cause);
        let effects = self.player.play_event(self.now_ms, cause, event.clone());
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
        self.demand(
            !self.is_media_paused || snapshot.run_open,
            "the music never goes on",
        );
    }

    fn play(&mut self) {
        let source = "desk".to_owned();
        self.feed(0, Event::MicUp { source });

        let length = 12 + (self.number / 50).min(60);
        for _ in 0..length {
            let longest_ms = match self.dice.one_in(8) {
                true => 15_000,
                false => 1_500,
            };
            let length_ms = self.dice.below(longest_ms);
            self.wait(length_ms);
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

fn clean_up(raw: &str) -> String {
    format!("Clean: {raw}")
}

#[test]
fn no_spoken_conversation_breaks_a_rule() {
    play_all(|number| Conversation::new(number, false).play());
}

#[test]
fn no_smooth_spoken_conversation_breaks_a_rule() {
    play_all(|number| Conversation::new(number, true).play());
}
