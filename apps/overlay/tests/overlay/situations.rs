//! Checks what the status line says in every situation.

use crate::player::{Player, rows};
use gruve_events::Line;
use gruve_overlay::StatusRow;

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
    let knocking = r#"{"type":"ear","state":"knocking","until_ms":20000}"#;
    let knocked = r#"{"type":"ear","state":"knocked","until_ms":600000}"#;

    assert_status(&[HELD, long], "listening for your answer Nine letters.");
    assert_status(&[long], "listening for your answer No wake name needed");
    assert_status(
        &[short],
        "short replies only Say “explain” or start a new order with “Computer”",
    );
    assert_status(&[knocking], "waiting for a pause");
    assert_status(
        &[HELD, knocked],
        "say “Number One” or “Computer” Nine letters.",
    );
    assert_status(&[knocked], "say “Number One” or “Computer”");
}

#[test]
fn working_and_interrupted_capture_both_offer_the_next_spoken_action() {
    let active = r#"{"type":"run.open","open":true}"#;
    let playing = r#"{"type":"pc.audio","playing":true}"#;
    assert_status(
        &[active, playing],
        "working Wake names paused during playback",
    );
    let asleep = r#"{"type":"ear","state":"asleep","until_ms":null}"#;
    assert_status(
        &[asleep, active],
        "working Say “Computer, steer…” or “Computer, interrupt”",
    );
    let capturing = r#"{"type":"ear","state":"capturing","until_ms":null}"#;
    let gap = r#"{"type":"notice","text":"Playback interrupted listening. Request not sent.","hint":"Computer, resume draft","problem":null}"#;
    assert_status(
        &[capturing, gap, asleep],
        "Playback interrupted listening. Request not sent. say: Computer, resume draft",
    );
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

fn line(mono_ms: u64, event: &str) -> Line {
    let line = format!(
        r#"{{"v":1,"seq":{mono_ms},"mono_ms":{mono_ms},"audio":0,"cause":null,"event":{event}}}"#
    );
    serde_json::from_str(&line).expect("the event is in the format of the stream")
}

fn serious_ask(what: &str) -> String {
    format!(r#"{{"type":"desk.ask","ask":1,"worker":null,"what":"{what}","serious":true}}"#)
}

/// The person has to know exactly what they allow, and how.
#[test]
fn a_long_step_is_shown_in_full() {
    let steps = ["Letters", "Invoices"].map(|folder| {
        let what = "move everything from the desk and from the drawer below it, ".repeat(3);
        format!("{what}into the folder “{folder}”")
    });

    for what in &steps {
        let mut player = Player::over([line(1000, &serious_ask(what))]);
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
fn a_status_line_is_visible_only_where_the_panel_has_room() {
    let long = serious_ask(&"move everything from the desk into the drawer, ".repeat(4));
    let mut player = Player::over([
        line(1000, r#"{"type":"run.open","open":true}"#),
        line(3000, &long),
        line(5000, r#"{"type":"desk.ask_gone","ask":1}"#),
        line(7000, r#"{"type":"agent.alive"}"#),
    ]);
    let mut most_rows = 0;

    while player.advance(16) {
        let frame = player.frame();
        let status = frame.status.filter(|status| status.opacity > 0.0);
        let rows = status.map_or(Vec::new(), |status| status.rows);
        let widest = rows.iter().map(StatusRow::columns).fold(0.0, f32::max);

        // Half a row or letter less is where it begins to appear.
        assert!(
            rows.len() as f32 <= frame.panel.status_rows + 0.5,
            "at {}",
            player.now
        );
        assert!(widest <= frame.panel.columns + 0.5, "at {}", player.now);
        most_rows = most_rows.max(rows.len());
    }
    assert!(most_rows > 1);
}

/// Two events in quick succession: the line between them is never seen, or it would flash.
#[test]
fn a_status_line_that_is_replaced_at_once_does_not_flash() {
    let notice =
        r#"{"type":"notice","text":"Your order is saved.","hint":null,"problem":"network"}"#;
    let mut player = Player::over([
        line(1000, r#"{"type":"run.open","open":true}"#),
        line(3000, notice),
        line(3001, &serious_ask("click “Send”")),
        line(5000, r#"{"type":"agent.alive"}"#),
    ]);
    let mut opacity_before = 1.0;

    player.advance_to(2999);
    while player.advance(4) && player.now < 3400 {
        let status = player.frame().status.expect("there is always a status");
        assert_ne!(status.line.text, "Your order is saved.");
        if status.line.text == "working" {
            assert!(status.opacity <= opacity_before);
            opacity_before = status.opacity;
        }
    }
    assert!(opacity_before < 0.2);
}

#[test]
fn a_status_line_goes_from_where_it_had_come() {
    let notice =
        r#"{"type":"notice","text":"Your order is saved.","hint":null,"problem":"network"}"#;
    let mut player = Player::over([
        line(1000, r#"{"type":"dictation","active":true}"#),
        line(2000, r#"{"type":"speech.start","seg":1,"sample":32000}"#),
        line(4000, notice),
        line(4030, &serious_ask("click “Send”")),
        line(6000, r#"{"type":"agent.alive"}"#),
    ]);

    player.advance_to(3999);
    assert_eq!(player.frame().status, None);
    let mut brightest: f32 = 0.0;
    while player.advance(4) && player.now < 4400 {
        let status = player
            .frame()
            .status
            .filter(|status| status.line.text == "Your order is saved.");
        brightest = brightest.max(status.map_or(0.0, |status| status.opacity));
    }
    assert!(brightest > 0.1 && brightest < 0.3, "{brightest}");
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
fn the_example_for_other_programs_does_what_it_says() {
    let example = include_str!("../../README.md")
        .lines()
        .filter(|line| line.starts_with("{\"v\""))
        .map(|line| serde_json::from_str(line).expect("it is in the format of the stream"));
    let next = r#"{"type":"dictation","active":true}"#;
    let last = r#"{"type":"agent.alive"}"#;
    let mut player = Player::over(example.chain([line(20_000, next), line(30_000, last)]));

    player.advance_to(1500);
    assert!(!player.frame().glyphs.is_empty());
    player.advance_to(3500);
    assert_eq!(rows(&player.frame()), ["Water the firms."]);
    player.advance_to(3950);
    assert_eq!(rows(&player.frame()), ["Water the ferns."]);
    player.advance_to(5400);
    assert!(rows(&player.frame())[0].len() > "Water the ferns.".len());
    player.advance_to(6400);
    assert_eq!(rows(&player.frame()), ["Water the ferns."]);
    player.advance_to(6900);
    assert!(rows(&player.frame())[0].len() > "Water the ferns.".len());
    // The piece that was open does not come back with the next dictation.
    for later in [8500, 21_000, 29_000] {
        player.advance_to(later);
        assert_eq!(player.frame().panel.opacity, 0.0, "at {later}");
    }
}

#[test]
fn restored_text_does_not_enter_the_next_line() {
    let stored = include_str!("../../../../core/events/tests/examples/snapshot.jsonl");
    let mut parked: serde_json::Value = serde_json::from_str(stored.trim()).expect("it is valid");
    parked["snapshot"]["utterances"] = serde_json::json!([]);
    let words = r#"{"type":"text.segment","seg":9,"rev":1,"text":"good night","last":true,"witness":"clear"}"#;

    for snapshot in [stored.trim().to_owned(), parked.to_string()] {
        let mut player = Player::over([
            line(1100, r#"{"type":"dictation","active":true}"#),
            line(1200, r#"{"type":"speech.start","seg":9,"sample":19200}"#),
            line(2500, words),
        ]);
        let snapshot = serde_json::from_str(&snapshot).expect("it is a snapshot");
        player.view.follow(&snapshot, 1000);

        player.advance_to(4500);
        assert_eq!(rows(&player.frame()), ["good night"]);
    }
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

#[test]
fn a_held_draft_can_shrink_and_clear_without_an_order() {
    let events = [
        (
            100,
            r#"{"type":"ear","state":"capturing","until_ms":30100}"#,
        ),
        (
            200,
            r#"{"type":"order.draft","from":0,"text":"Focus. Open."}"#,
        ),
        (2100, r#"{"type":"order.draft","from":0,"text":"Focus."}"#),
        (4100, r#"{"type":"order.draft","from":0,"text":""}"#),
        (6200, r#"{"type":"ear","state":"asleep","until_ms":null}"#),
    ];
    let mut player = Player::over(events.into_iter().enumerate().map(|(index, (ms, event))| {
        serde_json::from_str::<Line>(&format!(
            r#"{{"v":1,"seq":{index},"mono_ms":{ms},"audio":0,"cause":null,"event":{event}}}"#
        ))
        .unwrap()
    }));
    player.advance_to(1850);
    assert_eq!(rows(&player.frame()).join(""), "Focus. Open.");
    assert!(
        player
            .frame()
            .status
            .unwrap()
            .line
            .hint
            .unwrap()
            .contains("drop the last part")
    );
    player.advance_to(3800);
    assert_eq!(rows(&player.frame()).join(""), "Focus.");
    player.advance_to(5900);
    assert!(player.frame().glyphs.is_empty());
    assert_eq!(player.view.lines_begun(), 1);
    player.advance_to(8100);
    assert!(player.frame().status.is_none());
}

#[test]
fn a_wake_grows_into_one_spoken_line_without_a_second_beginning() {
    let events = [
        (
            100,
            r#"{"type":"wake.heard","seg":4,"phrase":"computer","onset":1600,"before":[],"after":[],"quiet_ms":0,"witness":"clear","closed":false}"#,
        ),
        (101, r#"{"type":"ear","state":"capturing","until_ms":null}"#),
        (
            380,
            r#"{"type":"speech.level","seg":4,"sample":6000,"prob":0.97}"#,
        ),
        (
            740,
            r#"{"type":"speech.level","seg":4,"sample":11500,"prob":0.97}"#,
        ),
        (
            1010,
            r#"{"type":"addressed","began":{"wake":"computer"},"from":1600,"text":"Full screen."}"#,
        ),
        (
            1011,
            r#"{"type":"utt.began","utt":7,"began":{"wake":"computer"},"from":1600}"#,
        ),
        (1012, r#"{"type":"utt.stage","utt":7,"stage":"checking"}"#),
    ];
    let mut player = Player::over(events.into_iter().enumerate().map(|(index, (ms, event))| {
        serde_json::from_str::<Line>(&format!(
            r#"{{"v":1,"seq":{index},"mono_ms":{ms},"audio":0,"cause":null,"event":{event}}}"#
        ))
        .unwrap()
    }));
    player.advance_to(900);
    assert!(!player.frame().glyphs.is_empty());
    player.advance_to(2300);
    assert_eq!(player.view.lines_begun(), 1);
    assert_eq!(rows(&player.frame()).join(""), "Full screen.");
}
