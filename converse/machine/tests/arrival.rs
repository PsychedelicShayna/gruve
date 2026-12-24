//! What a recording means must not depend on the order in which the answers about it arrive, nor on
//! whether something else was heard in it before. These are the same few conversations with every
//! order of arrival, and with a last answer right at the limit of the time that commands wait for it.

mod player;

use gruve_events::{Command, Effect, Event, Rest, SegId, Stage, UttId, Witness};
use player::Player;

/// An order was kept because the microphone was lost, and another one waits for the assistant.
const ORDERS: &str = r#"{"at":0,"event":{"type":"mic.up","source":"desk"}}
{"at":10,"event":{"type":"key.talk","down":true}}
{"at":100,"event":{"type":"speech.start","seg":1,"sample":1600}}
{"at":500,"event":{"type":"speech.end","seg":1,"from":1600,"to":8000}}
{"at":600,"cause":4,"event":{"type":"text.segment","seg":1,"rev":1,"text":"Sort the pictures.","last":true,"witness":"clear"}}
{"at":700,"event":{"type":"mic.down","why":"no_microphone"}}
{"at":1000,"event":{"type":"mic.up","source":"desk"}}
{"at":1100,"event":{"type":"typed","text":"Tidy the folder."}}
{"at":1100,"event":{"type":"judge.answer","ask":2,"complete":1.0,"for_us":1.0,"needs_speech":0.1}}"#;
/// The assistant works on it, and a helper asks something serious.
const QUESTION: &str = r#"{"at":1200,"event":{"type":"agent.up"}}
{"at":1300,"event":{"type":"prompt.accepted","prompt":1}}
{"at":1400,"event":{"type":"turn.started"}}
{"at":1500,"event":{"type":"desk.ask","ask":1,"worker":null,"what":"click \"Move\"","serious":true}}"#;
/// The person speaks again.
const SPEECH: &str = r#"{"at":2000,"event":{"type":"key.talk","down":true}}
{"at":2100,"event":{"type":"speech.start","seg":2,"sample":33600}}
{"at":3000,"event":{"type":"speech.end","seg":2,"from":33600,"to":48000}}"#;
/// The same with a short pause in it.
const SPEECH_IN_TWO: &str = r#"{"at":2000,"event":{"type":"key.talk","down":true}}
{"at":2100,"event":{"type":"speech.start","seg":2,"sample":33600}}
{"at":2500,"event":{"type":"speech.end","seg":2,"from":33600,"to":40000}}
{"at":2600,"event":{"type":"speech.start","seg":3,"sample":41600}}
{"at":3000,"event":{"type":"speech.end","seg":3,"from":41600,"to":48000}}"#;
const ENDED_MS: u64 = 3000;
/// How long a command waits for an answer that is still missing, behind its first words.
const WAIT_MS: u64 = 2000;

const KEPT: UttId = UttId(1);
const WAITING: UttId = UttId(2);
const RECORDING: UttId = UttId(3);

#[derive(Clone, Copy)]
enum Answer {
    Piece(u32, &'static str, Witness),
    /// About what follows the pause.
    Next(u32, &'static str, Witness),
    Whole(&'static str),
}

use Answer::{Next, Piece, Whole};
use Witness::{Clear, Echo};

/// Every order in which these can come.
fn list_orders<T: Copy>(items: &[T]) -> Vec<Vec<T>> {
    let Some((first, rest)) = items.split_first() else {
        return vec![Vec::new()];
    };
    let mut orders = Vec::new();
    for order in list_orders(rest) {
        for place in 0..=order.len() {
            let mut order = order.clone();
            order.insert(place, *first);
            orders.push(order);
        }
    }
    orders
}

struct Talk {
    player: Player,
    /// The events with which the first piece and everything was over.
    asked: (u64, u64),
    done: Vec<(u64, Effect)>,
}

impl Talk {
    fn begin(before: &[&str], speech: &str) -> Talk {
        let player = Player::play(&[before, &[speech]].concat().join("\n"));
        let last = player.count_events();
        let first = match speech {
            SPEECH_IN_TWO => last - 2,
            _ => last,
        };
        Talk {
            player,
            asked: (first, last),
            done: Vec::new(),
        }
    }

    fn wait(&mut self, until_ms: u64) {
        while let Some((at_ms, effects)) = self.player.fire_next(until_ms) {
            self.done.extend(effects.into_iter().map(|it| (at_ms, it)));
        }
    }

    fn play(&mut self, at_ms: u64, cause: Option<u64>, event: Event) {
        self.wait(at_ms);
        let effects = self.player.play_event(at_ms, cause, event);
        self.done.extend(effects.into_iter().map(|it| (at_ms, it)));
    }

    fn answer(&mut self, at_ms: u64, answer: Answer) {
        let recognise = |seg, rev, text: &str, witness| Event::TextSegment {
            seg: SegId(seg),
            rev,
            text: text.to_owned(),
            last: true,
            witness,
        };
        let (first, last) = self.asked;
        let (cause, event) = match answer {
            Piece(rev, text, witness) => (first, recognise(2, rev, text, witness)),
            Next(rev, text, witness) => (last, recognise(3, rev, text, witness)),
            Whole(text) => {
                let (utt, text) = (RECORDING, text.to_owned());
                (last, Event::TextWhole { utt, text })
            }
        };
        self.play(at_ms, Some(cause), event);
    }

    fn release(&mut self, at_ms: u64) {
        self.play(at_ms, None, Event::KeyTalk { down: true });
    }

    fn find_time(&self, fits: impl Fn(&Effect) -> bool) -> Option<u64> {
        let mut done = self.done.iter();
        done.find(|(_, it)| fits(it)).map(|(at_ms, _)| *at_ms)
    }

    /// When this command did what it is for.
    fn find_time_of(&self, command: Command) -> Option<u64> {
        self.find_time(|effect| match (command, effect) {
            (Command::Approve, Effect::AnswerAsk { allow, .. }) => *allow,
            (Command::NeverMind, Effect::Emit(Event::UttRest { utt, rest })) => {
                (*utt, *rest) == (WAITING, Rest::Dropped)
            }
            (Command::TryAgain, Effect::Emit(Event::UttStage { utt, stage })) => {
                (*utt, *stage) == (KEPT, Stage::Settling)
            }
            _ => false,
        })
    }

    fn is_undecided(&self) -> bool {
        let utterances = self.player.snapshot().utterances;
        let mut recordings = utterances.iter().filter(|it| it.utt == RECORDING);
        recordings.any(|it| matches!(it.stage, Stage::Collecting | Stage::Settling))
    }

    fn show(&self, about: &str) -> String {
        let speech = self
            .player
            .lines
            .iter()
            .skip_while(|it| !it.contains("speech.end"));
        let lines: Vec<_> = speech.map(String::as_str).collect();
        format!("{about}:\n{}", lines.join("\n"))
    }
}

#[test]
fn a_serious_yes_does_not_depend_on_the_order_of_the_answers() {
    let named = "Computer, yes.";
    let cases: &[(&str, bool, &[Answer])] = &[
        (
            "the name is in all of them",
            true,
            &[Piece(1, named, Clear), Piece(2, named, Clear), Whole(named)],
        ),
        (
            "a try without words says nothing about the others",
            true,
            &[Piece(1, "", Clear), Piece(2, named, Clear), Whole(named)],
        ),
        (
            "the name is missing once",
            false,
            &[
                Piece(1, "Yes.", Clear),
                Piece(2, named, Clear),
                Piece(3, named, Clear),
                Whole(named),
            ],
        ),
        (
            "the name is missing before an echo and before silence",
            false,
            &[
                Piece(1, "Yes.", Clear),
                Piece(2, "Yes.", Echo),
                Piece(3, "", Clear),
                Whole(named),
            ],
        ),
        (
            "the name is missing before two echoes",
            false,
            &[
                Piece(1, "Yes.", Clear),
                Piece(2, named, Echo),
                Piece(3, "", Echo),
                Piece(4, named, Clear),
                Whole(named),
            ],
        ),
        (
            "this PC may have said it",
            false,
            &[Piece(1, named, Clear), Piece(2, named, Echo), Whole(named)],
        ),
        (
            "one of them is a no",
            false,
            &[
                Piece(1, named, Clear),
                Piece(2, "Computer, no.", Clear),
                Piece(3, named, Clear),
                Whole(named),
            ],
        ),
        (
            "the whole recording is a no",
            false,
            &[Piece(1, "", Clear), Piece(2, named, Clear), Whole("No.")],
        ),
    ];

    for (about, is_allowed, answers) in cases {
        for order in list_orders(answers) {
            let mut talk = Talk::begin(&[ORDERS, QUESTION], SPEECH);
            let mut at_ms = ENDED_MS;
            for answer in &order {
                at_ms += 50;
                talk.answer(at_ms, *answer);
            }
            talk.release(at_ms + 50);
            talk.wait(at_ms + 20_000);
            let is_done = talk.find_time_of(Command::Approve).is_some();
            assert_eq!(is_done, *is_allowed, "{}", talk.show(about));
        }
    }
}

/// Whatever was heard before the command, a noise or only a part of it, has a time limit of its own.
/// The command can be complete just before that, just after it, or while the part of it is already
/// being checked as an order. It always gets its whole time from then on.
#[test]
fn a_command_waits_its_whole_time_for_a_denial() {
    let commands: [(Command, [&str; 3], &[&str]); 3] = [
        (
            Command::Approve,
            ["Computer, do it.", "Computer, do", "it."],
            &[ORDERS, QUESTION],
        ),
        (
            Command::NeverMind,
            ["Never mind.", "Never", "mind."],
            &[ORDERS],
        ),
        (
            Command::TryAgain,
            ["Try again.", "Try", "again."],
            &[ORDERS],
        ),
    ];

    for (meaning, [command, first, rest], before) in commands {
        // What is heard at first, and what completes it.
        let ways: [(&str, &[Answer], Answer); 5] = [
            (SPEECH, &[], Piece(2, command, Clear)),
            (SPEECH, &[Piece(1, "", Clear)], Piece(2, command, Clear)),
            (SPEECH, &[Piece(1, first, Clear)], Piece(2, command, Clear)),
            (
                SPEECH_IN_TWO,
                &[Piece(1, first, Clear), Next(1, rest, Echo)],
                Next(2, rest, Clear),
            ),
            (
                SPEECH_IN_TWO,
                &[Piece(1, first, Clear), Next(1, "", Clear)],
                Next(2, rest, Clear),
            ),
        ];
        let needs_name = meaning == Command::Approve;
        for (way, (speech, heard, completes)) in ways.into_iter().enumerate() {
            let is_noise = matches!(heard, [Piece(_, "", _)]);
            // An answer about the same words that is no yes is enough to doubt a serious one.
            let is_doubted =
                needs_name && matches!(heard, [Piece(_, "Computer, do", _)] | [_, Next(_, "", _)]);
            for later_ms in [1, 1000, WAIT_MS - 1, WAIT_MS, WAIT_MS + 1, WAIT_MS + 1000] {
                // Nobody waits longer for the words of a noise.
                if is_noise && later_ms >= WAIT_MS {
                    continue;
                }
                for (denied_ms, wanted) in [(1, false), (WAIT_MS - 1, false), (WAIT_MS + 1, true)] {
                    let mut talk = Talk::begin(before, speech);
                    talk.release(ENDED_MS + 10);
                    let heard_ms = ENDED_MS + 100;
                    heard.iter().for_each(|it| talk.answer(heard_ms, *it));
                    let said_ms = heard_ms + later_ms;
                    talk.answer(said_ms, completes);
                    talk.answer(said_ms + denied_ms, Whole("Don't."));
                    talk.wait(said_ms + 20_000);
                    let about = format!(
                        "{command} way {way}, complete after {later_ms}, denied after {denied_ms}"
                    );
                    let is_done = talk.find_time_of(meaning).is_some();
                    assert_eq!(is_done, wanted && !is_doubted, "{}", talk.show(&about));
                }
            }
        }
    }
}

/// What the recogniser can take the same words for, one after the other.
const READINGS: [(&str, Witness, Option<Command>); 5] = [
    ("Computer, yes.", Clear, Some(Command::Approve)),
    ("Never mind.", Clear, Some(Command::NeverMind)),
    ("Try again.", Clear, Some(Command::TryAgain)),
    ("Open it.", Clear, None),
    ("Never mind.", Echo, None),
];

/// What has to happen, and when, if these readings come at these times and the whole recording is
/// never answered: a command counts once the words have meant it for two seconds.
fn foretell(
    answers: &[(u64, usize)],
    has_question: bool,
    is_released: bool,
) -> Option<(Command, u64)> {
    let mut meaning = None;
    let (mut is_yes_doubted, mut has_never) = (false, false);
    // When nobody waits for the whole recording any more.
    let mut ends_ms = answers[0].0 + WAIT_MS;
    let (mut is_theirs, mut has_given_up) = (false, false);
    let ends = answers[1..]
        .iter()
        .map(|(at_ms, _)| *at_ms)
        .chain([u64::MAX]);
    for ((at_ms, reading), next_ms) in answers.iter().zip(ends) {
        let (_, witness, command) = READINGS[*reading];
        is_theirs |= witness == Clear;
        is_yes_doubted |= witness == Clear && command != Some(Command::Approve);
        has_never |= command == Some(Command::NeverMind);
        has_given_up |= ends_ms <= *at_ms;
        if command != meaning {
            meaning = command;
            ends_ms = *at_ms + WAIT_MS;
        }

        let is_over = ends_ms <= next_ms;
        if witness == Echo && is_released && (is_over || has_given_up || !is_theirs) {
            // Only this PC has spoken.
            return None;
        }
        match meaning.filter(|_| is_over) {
            None => {}
            Some(Command::Approve) if !has_question || is_yes_doubted => {}
            // The assistant already has the order.
            Some(Command::NeverMind) if has_question => return None,
            // It can have been "never try again".
            Some(Command::TryAgain) if has_never => return None,
            Some(command) => return Some((command, ends_ms)),
        }
    }
    None
}

#[test]
fn a_command_counts_exactly_when_the_words_have_meant_it_for_its_time() {
    let steps = [900, WAIT_MS - 1, WAIT_MS, WAIT_MS + 1];
    let count = READINGS.len();
    for number in 0..count * count * count * steps.len() * steps.len() * 4 {
        let mut rest = number;
        let mut draw = |end: usize| {
            let drawn = rest % end;
            rest /= end;
            drawn
        };
        let (has_question, is_released) = (draw(2) == 1, draw(2) == 1);
        let mut at_ms = ENDED_MS + 100;
        let mut answers = vec![(at_ms, draw(count))];
        for _ in 0..2 {
            at_ms += steps[draw(steps.len())];
            answers.push((at_ms, draw(count)));
        }

        let before: &[&str] = match has_question {
            true => &[ORDERS, QUESTION],
            false => &[ORDERS],
        };
        let mut talk = Talk::begin(before, SPEECH);
        if is_released {
            talk.release(ENDED_MS + 10);
        }
        for (rev, (at_ms, reading)) in (1..).zip(&answers) {
            let (text, witness, _) = READINGS[*reading];
            talk.answer(*at_ms, Piece(rev, text, witness));
        }
        talk.wait(at_ms + 60_000);

        let about = format!("{answers:?}, question {has_question}, released {is_released}");
        let wanted = foretell(&answers, has_question, is_released);
        for command in [Command::Approve, Command::NeverMind, Command::TryAgain] {
            let wanted_ms = wanted.filter(|it| it.0 == command).map(|it| it.1);
            let done_ms = talk.find_time_of(command);
            assert_eq!(done_ms, wanted_ms, "{command:?} {}", talk.show(&about));
        }
        assert!(!talk.is_undecided(), "{}", talk.show(&about));
    }
}
