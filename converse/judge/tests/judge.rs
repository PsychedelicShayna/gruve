//! The judge against a stand-in for the service. Every sentence is invented.

use std::time::{Duration, Instant};

use gruve_events::{AskId, Began, Event, Problem, Report, State, Window};
use gruve_judge::{DeskStep, Earlier, Heard, Judge, Key, Service, Unusable};
use gruve_openrouter::stand_in::{Reply, StandIn};
use serde_json::{Value, json};

const ASK: AskId = AskId(7);

fn coin(noul: f64) -> Reply {
    Reply::Json(json!({"answers": {"coin": {"type": "noul", "noul": noul}}}))
}

fn verdict(complete: f32, for_us: f32, needs_speech: f32) -> Reply {
    Reply::Json(json!({"answers": {
        "complete": {"type": "noul", "noul": complete},
        "for_us": {"type": "noul", "noul": for_us},
        "needs_speech": {"type": "noul", "noul": needs_speech},
    }}))
}

fn report(state: State, note: &str) -> Report {
    Report {
        state,
        note: note.to_owned(),
    }
}

fn heard(utterance: &str) -> Heard {
    Heard {
        assistant_waits_for: None,
        earlier: Vec::new(),
        started_by: Began::Key,
        utterance: utterance.to_owned(),
        silence_ms: 0,
        pc_is_playing_sound: false,
    }
}

fn service(url: String) -> Service {
    Service {
        url,
        ..Service::new(Key::new("invented-key".to_owned()))
    }
}

/// A judge that has started, and the service it asks.
async fn start(replies: impl IntoIterator<Item = Reply>) -> (Judge, StandIn) {
    let replies = std::iter::once(coin(0.5)).chain(replies);
    let (stand_in, url) = StandIn::start(replies).await;
    let judge = Judge::start(service(url)).await.unwrap();
    stand_in.wait_until_asked().await;
    (judge, stand_in)
}

fn read_example(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[tokio::test]
async fn the_question_about_an_utterance_matches_the_example() {
    let (judge, stand_in) = start([verdict(0.98, 0.91, 0.87)]).await;

    let answer = judge
        .ask(
            ASK,
            &Heard {
                assistant_waits_for: Some(report(
                    State::Holding,
                    "Found the article, 12 sections.",
                )),
                earlier: vec![
                    Earlier::Order("Find the article about tides.".to_owned()),
                    Earlier::Report(report(State::Received, "Looking for it.")),
                ],
                started_by: Began::Window(Window::Long),
                silence_ms: 1_200,
                ..heard("Read me the third section.")
            },
        )
        .await;

    assert_eq!(
        answer,
        Event::JudgeAnswer {
            ask: ASK,
            complete: 0.98,
            for_us: 0.91,
            needs_speech: 0.87,
        }
    );
    let example = read_example(include_str!("examples/utterance.json"));
    assert_eq!(stand_in.requests()[1], example);
    assert_eq!(stand_in.keys()[1], "Bearer invented-key");
}

#[tokio::test]
async fn the_question_about_a_desk_step_matches_the_example() {
    let answers = json!({"answers": {"asked_for": {"type": "noul", "noul": 0.93}}});
    let (judge, stand_in) = start([Reply::Json(answers)]).await;

    let step = DeskStep {
        said: "Type lighthouse into the search field.".to_owned(),
        action: "type \"lighthouse\"".to_owned(),
        window: "Tide tables (browser)".to_owned(),
    };

    assert_eq!(judge.was_asked_for(&step).await, Ok(0.93));
    let example = read_example(include_str!("examples/desk-step.json"));
    assert_eq!(stand_in.requests()[1], example);
}

#[tokio::test]
async fn only_the_newest_history_is_passed_on() {
    let (judge, stand_in) = start([verdict(0.5, 0.5, 0.5), verdict(0.5, 0.5, 0.5)]).await;

    let many = (1..=8).map(|number| Earlier::Order(format!("step {number}")));
    let many = Heard {
        earlier: many.collect(),
        ..heard("Go on.")
    };
    judge.ask(ASK, &many).await;

    let long = ["ä".repeat(3_000), "ö".repeat(1_500)];
    let long = Heard {
        earlier: long.into_iter().map(Earlier::Order).collect(),
        ..heard("Go on.")
    };
    judge.ask(ASK, &long).await;

    let passed_on: Vec<Vec<String>> = stand_in.requests()[1..]
        .iter()
        .map(|request| serde_json::from_value(request["state"]["earlier"].clone()).unwrap())
        .collect();
    assert_eq!(passed_on[0].len(), 6);
    assert_eq!(passed_on[0][0], "order: step 3");
    assert_eq!(passed_on[0][5], "order: step 8");

    let characters: usize = passed_on[1].iter().map(|entry| entry.chars().count()).sum();
    assert_eq!(characters, 2_000);
    assert!(passed_on[1][1].ends_with(&"ö".repeat(1_500)));
}

#[tokio::test]
async fn one_question_tells_whether_a_model_answers_in_degrees() {
    for (answer, is_usable) in [
        (0.0, false),
        (1.0, false),
        (0.5, true),
        (0.999_999_99, true),
    ] {
        let (stand_in, url) = StandIn::start([coin(answer)]).await;
        let problem = Judge::start(service(url)).await.err();

        let expected = (!is_usable).then_some(Unusable::OnlyYesOrNo);
        assert_eq!(problem, expected, "for {answer}");
        assert_eq!(stand_in.requests().len(), 1);
    }
}

#[tokio::test]
async fn questions_share_one_connection() {
    let (judge, stand_in) = start([verdict(0.1, 0.9, 0.1), verdict(0.9, 0.9, 0.1)]).await;
    judge.ask(ASK, &heard("Open the")).await;
    judge.ask(ASK, &heard("Open the window list.")).await;
    assert_eq!(stand_in.requests().len(), 3);
    assert_eq!(stand_in.connections(), 1);
}

#[tokio::test]
async fn a_late_answer_is_given_up_and_not_asked_for_again() {
    let (judge, stand_in) = start([Reply::Silence, verdict(0.9, 0.9, 0.1)]).await;
    let begun = Instant::now();

    let answer = judge.ask(ASK, &heard("Open the window list.")).await;

    let waited = begun.elapsed();
    let problem = Problem::Timeout;
    assert_eq!(answer, Event::JudgeFailed { ask: ASK, problem });
    assert!(waited >= Duration::from_millis(1_400) && waited < Duration::from_secs(3));
    assert_eq!(stand_in.requests().len(), 2);

    let next = judge.ask(ASK, &heard("Open the window list.")).await;
    assert!(matches!(next, Event::JudgeAnswer { .. }));
}

#[tokio::test]
async fn a_dropped_question_is_withdrawn() {
    let (judge, stand_in) = start([Reply::Silence, verdict(0.9, 0.9, 0.1)]).await;
    let too_early = heard("Open the");

    tokio::select! {
        _ = judge.ask(ASK, &too_early) => panic!("nobody answered"),
        () = stand_in.wait_until_asked() => {}
    }
    // Well before the limit would have ended it.
    let hung_up = tokio::time::timeout(Duration::from_secs(1), stand_in.wait_until_hung_up());
    hung_up.await.expect("the question went on");

    let next = judge.ask(ASK, &heard("Open the window list.")).await;
    assert!(matches!(next, Event::JudgeAnswer { .. }));
}

#[tokio::test]
async fn a_problem_is_named_without_the_words() {
    let sentence = "Where did I leave the green umbrella?";
    let refusals = [
        (401, Problem::SignIn),
        (402, Problem::Usage),
        (429, Problem::Network),
        (503, Problem::Network),
        (400, Problem::Unknown),
    ];

    for (status, problem) in refusals {
        let (judge, _) = start([Reply::Refusal(status, format!("cannot judge {sentence}"))]).await;
        let answer = judge.ask(ASK, &heard(sentence)).await;
        assert_eq!(answer, Event::JudgeFailed { ask: ASK, problem });
    }
}

#[tokio::test]
async fn a_redirect_is_no_answer() {
    let Reply::Json(body) = verdict(0.9, 0.9, 0.1) else {
        unreachable!()
    };
    let (judge, _) = start([Reply::Refusal(307, body.to_string())]).await;
    let problem = Problem::Unknown;
    let answer = judge.ask(ASK, &heard("Open the window list.")).await;
    assert_eq!(answer, Event::JudgeFailed { ask: ASK, problem });
}

#[tokio::test]
async fn an_answer_that_breaks_off_is_a_problem_of_the_network() {
    let (judge, _) = start([Reply::HalfAnAnswer, verdict(0.9, 0.9, 0.1)]).await;
    let problem = Problem::Network;
    let answer = judge.ask(ASK, &heard("Open the window list.")).await;
    assert_eq!(answer, Event::JudgeFailed { ask: ASK, problem });

    let next = judge.ask(ASK, &heard("Open the window list.")).await;
    assert!(matches!(next, Event::JudgeAnswer { .. }));
}

#[tokio::test]
async fn an_answer_that_makes_no_sense_is_a_failure() {
    let replies = [
        json!({"answers": {"complete": {"noul": 0.9}, "for_us": {"noul": 0.9}}}),
        json!({"answers": {
            "complete": {"noul": 1.00000001}, "for_us": {"noul": 0.9}, "needs_speech": {"noul": 0.1},
        }}),
        json!({"answers": {"complete": [0.9], "for_us": [0.9], "needs_speech": [0.1]}}),
        json!({"choices": [{"message": {"content": "yes"}}]}),
    ];
    let count = replies.len();
    let (judge, _) = start(replies.map(Reply::Json)).await;

    for _ in 0..count {
        let problem = Problem::Unknown;
        let answer = judge.ask(ASK, &heard("Open the window list.")).await;
        assert_eq!(answer, Event::JudgeFailed { ask: ASK, problem });
    }
}

#[tokio::test]
async fn without_a_service_the_start_fails_with_a_reason() {
    let nobody = "http://127.0.0.1:1/decisions".to_owned();
    let problem = Judge::start(service(nobody)).await.err().unwrap();
    assert_eq!(problem, Unusable::NoAnswer(Problem::Network));
}

#[tokio::test]
async fn an_address_that_cannot_be_used_is_no_problem_of_the_network() {
    let problem = Judge::start(service("no address".to_owned())).await.err();
    assert_eq!(problem, Some(Unusable::NoAnswer(Problem::Unknown)));
}

#[tokio::test]
async fn dictation_keeps_boundary_and_correction_confidence_separate() {
    let (judge, server) = start([Reply::Json(json!({"answers": {
        "join": {"noul": 0.01}, "context": {"noul": 0.94}, "correct": {"noul": 0.98}
    }}))])
    .await;
    let pair = gruve_judge::Dictation {
        earlier: "Water the firms".into(),
        later: "The ferns by the door".into(),
        current: "Water the firms The ferns by the door".into(),
        proposed_join: None,
        proposed_correction: Some("Water the ferns".into()),
    };
    assert_eq!(judge.dictation(&pair).await, Ok([0.01, 0.94, 0.98]));
    assert_eq!(server.requests()[1]["state"]["earlier"], pair.earlier);
}
