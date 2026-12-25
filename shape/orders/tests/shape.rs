//! The shaper against a stand-in for the service. Every order is invented.

use std::time::{Duration, Instant};

use gruve_events::{Event, Problem, UttId};
use gruve_openrouter::Key;
use gruve_openrouter::stand_in::{Reply, StandIn};
use gruve_spoken_order::{Service, Shaper};
use serde_json::json;

const UTT: UttId = UttId(7);
const RAW: &str = "press left three times and paws the video";

fn answer(text: &str, finish: &str) -> Reply {
    Reply::Json(json!({"choices": [
        {"finish_reason": finish, "message": {"role": "assistant", "content": text}},
    ]}))
}

async fn start(replies: impl IntoIterator<Item = Reply>) -> (Shaper, StandIn) {
    let (stand_in, url) = StandIn::start(replies).await;
    let key = Key::new("invented-key".to_owned());
    let service = Service {
        url,
        ..Service::new("some/model".to_owned(), key)
    };
    (Shaper::new(service).unwrap(), stand_in)
}

fn failed(problem: Problem) -> Event {
    Event::ShapeFailed { utt: UTT, problem }
}

#[tokio::test]
async fn an_order_is_repaired() {
    let repaired = "Press left three times and pause the video.";
    let (shaper, stand_in) = start([answer(&format!("{repaired}\n"), "stop")]).await;
    let text = repaired.to_owned();
    assert_eq!(
        shaper.shape(UTT, RAW).await,
        Event::Shaped { utt: UTT, text }
    );

    let request = &stand_in.requests()[0];
    assert_eq!(request["model"], "some/model");
    assert_eq!(request["messages"][1]["content"], RAW);
    assert_eq!(request["provider"]["data_collection"], "deny");
    assert_eq!(stand_in.keys(), ["Bearer invented-key"]);
}

#[tokio::test]
async fn a_text_that_cannot_be_trusted_is_refused() {
    let replies = [
        answer("Press left and pause the video.", "stop"),
        answer("Done! I paused it for you.", "stop"),
        // It was cut off, or somebody withheld it.
        answer("Press left three times and pause the video.", "length"),
        answer(
            "Press left three times and pause the video.",
            "content_filter",
        ),
        answer(" \n", "stop"),
        // It says no beside a text.
        Reply::Json(json!({"choices": [{"finish_reason": "stop", "message": {
            "role": "assistant", "content": RAW, "refusal": "I cannot help with that.",
        }}]})),
        Reply::Json(json!({
            "error": {"message": "no"},
            "choices": [{"finish_reason": "stop", "message": {"content": RAW}}],
        })),
        Reply::Json(json!({"choices": []})),
        Reply::Json(json!({"error": {"message": "no"}})),
    ];
    let count = replies.len();
    let (shaper, stand_in) = start(replies).await;
    for _ in 0..count {
        assert_eq!(shaper.shape(UTT, RAW).await, failed(Problem::Unknown));
    }
    assert_eq!(stand_in.requests().len(), count);
}

#[tokio::test]
async fn a_problem_of_the_service_is_named() {
    let refusals = [
        (401, Problem::SignIn),
        (402, Problem::Usage),
        (429, Problem::Network),
        (503, Problem::Network),
        (404, Problem::Unknown),
    ];
    let replies = refusals.map(|(status, _)| Reply::Refusal(status, RAW.to_owned()));
    let (shaper, _) = start(replies).await;
    for (_, problem) in refusals {
        assert_eq!(shaper.shape(UTT, RAW).await, failed(problem));
    }
}

#[tokio::test]
async fn the_answer_has_to_come_in_time() {
    let (shaper, _) = start([Reply::Silence]).await;
    let asked = Instant::now();
    assert_eq!(shaper.shape(UTT, RAW).await, failed(Problem::Timeout));
    // The machine gives up after four seconds.
    assert!(asked.elapsed() < Duration::from_secs(4));
}
