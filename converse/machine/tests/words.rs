//! Who asked for words waits for them until they come. This goes through the second table of the
//! README, "Reading aloud", in every combination: what the assistant did at first, whether a worker is
//! busy with it, when the voice is over, and what else was ordered meanwhile.

mod player;

use std::collections::VecDeque;
use std::fmt::Debug;

use gruve_events::{
    CallId, Effect, Event, Kind, News, Outcome, PromptId, Prompting, Purpose, Report, SpeechId,
    State, Tool, WorkerId,
};
use player::Player;

const REFUSAL: &str = "They asked to hear this. Call speak instead.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum First {
    Received,
    Progress,
    /// It is asked to speak, but has no words, so the sound is all there is.
    Sound,
    Answer,
    Reading,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Worker {
    Nobody,
    DoneInTheTurn,
    DoneLater,
    /// While the assistant is busy with the other order.
    DoneInTheNext,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Other {
    Nothing,
    /// The assistant reads it in the same turn.
    InTheTurn,
    Later,
    /// The assistant reads it while it puts together what it has learned since.
    InTheNextTurn,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    first: First,
    is_voice_over_early: bool,
    worker: Worker,
    other: Other,
}

struct Scene {
    case: Case,
    player: Player,
    now_ms: u64,
    calls: u32,
    /// Those that the assistant has not taken yet, and what is in them.
    prompts: VecDeque<(PromptId, Prompting)>,
    speech: Option<SpeechId>,
    delegated: u64,
}

impl Scene {
    fn tell(&mut self, event: Event, cause: Option<u64>) -> Vec<Effect> {
        self.now_ms += 20;
        let effects = self.player.play_event(self.now_ms, cause, event);
        let mut all = effects.clone();
        for effect in effects {
            match effect {
                Effect::Prompt { prompt, body } => self.prompts.push_back((prompt, body)),
                Effect::Speak { speech, .. } => self.speech = Some(speech),
                Effect::AskJudge { ask, .. } => {
                    let judged = Event::JudgeAnswer {
                        ask,
                        complete: 1.0,
                        for_us: 1.0,
                        needs_speech: 0.1,
                    };
                    all.extend(self.tell(judged, None));
                }
                _ => {}
            }
        }
        all
    }

    /// Returns what the assistant is told.
    fn call(&mut self, tool: Tool) -> String {
        self.calls += 1;
        let call = CallId(format!("call_{}", self.calls));
        let effects = self.tell(Event::ToolCall { call, tool }, None);
        let mut answers = effects.into_iter().filter_map(|effect| match effect {
            Effect::AnswerTool { text, .. } => Some(text),
            _ => None,
        });
        answers.next().unwrap()
    }

    fn report(&mut self, state: State, note: &str) -> String {
        let note = note.to_owned();
        self.call(Tool::Report(Report { state, note }))
    }

    fn end_voice(&mut self) {
        if let Some(speech) = self.speech.take() {
            self.tell(Event::VoiceFirst { speech }, None);
            self.tell(Event::VoiceEnded { speech }, None);
        }
    }

    fn accept(&mut self) -> Option<(PromptId, Prompting)> {
        let (prompt, body) = self.prompts.pop_front()?;
        self.tell(Event::PromptAccepted { prompt }, None);
        Some((prompt, body))
    }

    fn end_turn(&mut self, prompts: &[PromptId]) {
        let (text, error) = (String::new(), None);
        self.tell(Event::TurnEnded { text, error }, None);
        for prompt in prompts.iter().copied() {
            let (error, aborted) = (None, false);
            let done = Event::PromptDone {
                prompt,
                error,
                aborted,
            };
            self.tell(done, None);
        }
    }

    fn end_worker(&mut self) {
        let done = Event::WorkerDone {
            worker: WorkerId(1),
            outcome: Outcome::Finished,
            report: "The fuse blew.".to_owned(),
            aloud: None,
        };
        self.tell(done, Some(self.delegated));
    }

    fn order_something_else(&mut self) {
        let text = "Dim the light.".to_owned();
        self.tell(Event::Typed { text }, None);
    }

    /// The assistant only reports how it went. If they wait for words, it is told once, and then its note
    /// is read.
    fn check_report(&mut self, waits: bool, about: &dyn Debug) {
        let mut answer = self.report(State::Yes, "It is done.");
        if answer == REFUSAL {
            answer = self.report(State::Yes, "It is done.");
        }
        let is_read = answer.starts_with("Speaking.");
        let (case, trace) = (self.case, self.player.lines.join("\n"));
        assert_eq!(is_read, waits, "{case:?}, at {about:?}\n{trace}");
    }
}

fn list_news(body: &Prompting) -> Vec<News> {
    match body {
        Prompting::Order(facts) => facts.news.clone(),
        Prompting::News(news) => news.clone(),
    }
}

fn play(case: Case) {
    let mut scene = Scene {
        case,
        player: Player::new(),
        now_ms: 0,
        calls: 0,
        prompts: VecDeque::new(),
        speech: None,
        delegated: 0,
    };
    let source = "desk".to_owned();
    scene.tell(Event::MicUp { source }, None);
    let text = "Why?".to_owned();
    scene.tell(Event::Typed { text }, None);
    scene.tell(Event::AgentUp, None);

    let mut prompts = vec![scene.accept().unwrap().0];
    scene.tell(Event::TurnStarted, None);
    scene.report(State::Received, "");
    if case.worker != Worker::Nobody {
        scene.call(Tool::Delegate {
            task: "find out why".to_owned(),
            kind: Some(Kind::Scout),
            steps: Vec::new(),
            worker: None,
            folder: None,
            stop: false,
        });
        scene.delegated = scene.player.count_events();
    }
    let speak = |purpose| Tool::Speak {
        text: "I am looking into it.".to_owned(),
        worker: None,
        purpose,
    };
    match case.first {
        First::Received => {}
        First::Progress => {
            scene.report(State::Progress, "It takes a moment.");
        }
        First::Sound => {
            scene.report(State::No, "");
            scene.report(State::No, "");
        }
        First::Answer => {
            scene.call(speak(Purpose::Answer));
        }
        First::Reading => {
            scene.call(speak(Purpose::Reading));
        }
    }
    let is_answered = !matches!(case.first, First::Received | First::Progress);

    if case.is_voice_over_early {
        scene.end_voice();
    }
    if case.worker == Worker::DoneInTheTurn {
        scene.end_worker();
    }
    if case.other == Other::InTheTurn {
        scene.order_something_else();
        prompts.push(scene.accept().unwrap().0);
        // It has two orders now, and nobody knows which of them it means.
        scene.check_report(!is_answered, &"the other order");
    }
    scene.end_turn(&prompts);
    if case.worker == Worker::DoneLater {
        scene.end_worker();
    }
    if case.other == Other::Later {
        scene.order_something_else();
    }
    scene.end_voice();

    let mut is_result_told = case.worker == Worker::Nobody;
    let mut is_ordered = false;
    while let Some((prompt, body)) = scene.accept() {
        scene.tell(Event::TurnStarted, None);
        let mut prompts = vec![prompt];
        let mut read = list_news(&body);
        if case.other == Other::InTheNextTurn && !is_ordered {
            is_ordered = true;
            scene.order_something_else();
            // Whatever was sent before it is read in this turn as well.
            while let Some((prompt, body)) = scene.accept() {
                prompts.push(prompt);
                read.extend(list_news(&body));
            }
        }
        let brings_result = read.iter().any(|it| matches!(it, News::Worker { .. }));
        let is_reminder = read.contains(&News::Unreported);
        is_result_told |= brings_result;
        scene.check_report(brings_result || is_reminder, &read);
        if case.worker == Worker::DoneInTheNext && !is_result_told {
            scene.end_worker();
        }
        scene.end_turn(&prompts);
        scene.end_voice();
    }
    if case.worker == Worker::DoneInTheNext && !is_result_told {
        // There was no next turn.
        return;
    }
    assert!(
        is_result_told,
        "{case:?}\n{}",
        scene.player.lines.join("\n")
    );
}

#[test]
fn whoever_asked_for_words_gets_them_as_the_table_says() {
    let firsts = [
        First::Received,
        First::Progress,
        First::Sound,
        First::Answer,
        First::Reading,
    ];
    let workers = [
        Worker::Nobody,
        Worker::DoneInTheTurn,
        Worker::DoneLater,
        Worker::DoneInTheNext,
    ];
    let others = [
        Other::Nothing,
        Other::InTheTurn,
        Other::Later,
        Other::InTheNextTurn,
    ];
    for first in firsts {
        for worker in workers {
            for other in others {
                for is_voice_over_early in [false, true] {
                    let case = Case {
                        first,
                        is_voice_over_early,
                        worker,
                        other,
                    };
                    play(case);
                }
            }
        }
    }
}
