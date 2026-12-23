//! Checks what the status line says in every situation.

use crate::player::{Player, rows};
use gruve_events::Line;

/// Plays events that are 1 s apart, and returns the status after the last of them.
fn status_after(events: &[&str]) -> Option<String> {
    let lines = events.iter().enumerate().map(|(index, event)| {
        let mono_ms = 1000 * (index + 1);
        let line = format!(
            r#"{{"v":1,"seq":{index},"mono_ms":{mono_ms},"audio":0,"cause":null,"event":{event}}}"#
        );
        serde_json::from_str::<Line>(&line).expect("the event is in the format of the stream")
    });
    let mut player = Player::over(lines);
    player.advance(1000 * events.len() as u64 - 1);

    let status = player.frame().status?;
    let hint = status.line.hint.unwrap_or_default();
    Some(format!("{} {hint}", status.line.text).trim().to_owned())
}

const WAKE: &str = r#"{"type":"utt.began","utt":1,"began":{"wake":"computer"},"from":0}"#;
const HELD: &str = r#"{"type":"held","report":{"state":"holding","note":"Nine letters."}}"#;

#[track_caller]
fn assert_status(events: &[&str], expected: &str) {
    assert_eq!(status_after(events).as_deref(), Some(expected));
}

#[test]
fn it_listens_until_the_first_word() {
    let speech = r#"{"type":"speech.start","seg":1,"sample":0}"#;
    let words = r#"{"type":"text.segment","seg":1,"rev":1,"text":"computer","last":true,"witness":"clear"}"#;

    assert_status(&[WAKE, speech], "listening");
    assert_eq!(status_after(&[WAKE, speech, words]), None);
}

#[test]
fn it_follows_an_order() {
    let settling = r#"{"type":"utt.stage","utt":1,"stage":"settling"}"#;
    let checking = r#"{"type":"utt.stage","utt":1,"stage":"checking"}"#;
    let sent = r#"{"type":"utt.stage","utt":1,"stage":"sent"}"#;
    let done = r#"{"type":"utt.rest","utt":1,"rest":"done"}"#;

    assert_status(&[WAKE, settling], "recognising");
    assert_status(&[WAKE, settling, checking], "tidying");
    assert_status(&[WAKE, sent], "working");
    assert_eq!(status_after(&[WAKE, sent, done]), None);
}

#[test]
fn it_says_whose_turn_it_is() {
    let long = r#"{"type":"ear","state":"open_long","until_ms":600000}"#;
    let short = r#"{"type":"ear","state":"open_short","until_ms":12000}"#;
    let knocked = r#"{"type":"ear","state":"knocked","until_ms":600000}"#;

    assert_status(&[HELD, long], "your turn Nine letters.");
    assert_status(&[short], "anything else?");
    assert_status(&[HELD, knocked], "waiting for you: Nine letters.");
}

#[test]
fn it_shows_the_exact_step_that_needs_an_answer() {
    let harmless =
        r#"{"type":"desk.ask","ask":1,"worker":null,"what":"open “Letters”","serious":false}"#;
    let serious =
        r#"{"type":"desk.ask","ask":2,"worker":null,"what":"click “Send”","serious":true}"#;
    let gone = r#"{"type":"desk.ask_gone","ask":2}"#;

    assert_status(&[harmless], "open “Letters” say: yes");
    assert_status(&[harmless, serious], "click “Send” say: number one, do it");
    assert_status(&[harmless, serious, gone], "open “Letters” say: yes");
}

/// The person has to know exactly what they allow, and how.
#[test]
fn a_long_step_is_shown_in_full() {
    let steps = ["Letters", "Invoices"].map(|folder| {
        let what = "move everything from the desk and from the drawer below it, ".repeat(3);
        format!("{what}into the folder “{folder}”")
    });

    for what in &steps {
        let ask = format!(
            r#"{{"v":1,"seq":1,"mono_ms":1000,"audio":0,"cause":null,"event":{{"type":"desk.ask","ask":1,"worker":null,"what":"{what}","serious":true}}}}"#
        );
        let ask = serde_json::from_str(&ask).expect("the event is in the format of the stream");
        let mut player = Player::over([ask]);
        player.advance(1000);

        let frame = player.frame();
        let rows = frame.status.expect("the question is shown").rows;
        let shown: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(shown.join("").trim_end(), what);
        assert_eq!(rows[rows.len() - 1].hint, "say: number one, do it");
        assert_eq!(frame.panel.status_rows, rows.len() as f32);
        assert!(rows.iter().all(|row| row.columns() <= frame.panel.columns));
    }
}

#[test]
fn a_problem_is_one_sentence_that_goes_after_a_while() {
    let notice = r#"{"type":"notice","text":"The network is down. Your order is saved.","hint":"try again","problem":"network"}"#;
    let nothing = r#"{"type":"agent.alive"}"#;
    let mut events = vec![notice];
    assert_status(
        &events,
        "The network is down. Your order is saved. say: try again",
    );

    events.extend([nothing; 9]);
    assert_eq!(status_after(&events), None);
}

#[test]
fn a_new_subscriber_sees_everything_at_once() {
    let stored = include_str!("../../../../core/events/tests/examples/snapshot.jsonl");
    let line: Line = serde_json::from_str(stored.trim()).expect("the stored example is valid");
    let mut player = Player::over([line]);
    player.advance(5000);

    let frame = player.frame();
    assert_eq!(rows(&frame), ["and then"]);
    assert_eq!(
        frame.status.map(|status| status.line.text).as_deref(),
        Some("click \"Send\"")
    );
}
