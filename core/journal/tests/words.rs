//! No word reaches the log, whichever event carries it.

mod common;

use std::fs;

use common::{Places, UTT, all_text_in, numbered};
use gruve_events::{Began, Envelope, Event, KeptWhy, Problem, Rest, UttId};
use gruve_journal::{Journal, Tidied};
use serde_json::Value;

/// One of every event. The tests of gruve-events make sure that none is missing.
const EXAMPLES: &str = include_str!("../../events/tests/examples/events.jsonl");
const WORD: &str = "marmalade";

/// Every way to put the word into one field of the event, or into one of its lists.
fn with_the_word(event: &Value) -> Vec<Value> {
    let mut variants = match event {
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(name, value)| {
                with_the_word(value).into_iter().map(move |changed| {
                    let mut event = event.clone();
                    event[name] = changed;
                    event
                })
            })
            .collect(),
        Value::Array(items) => (0..items.len())
            .flat_map(|index| {
                with_the_word(&items[index])
                    .into_iter()
                    .map(move |changed| {
                        let mut items = items.clone();
                        items[index] = changed;
                        Value::Array(items)
                    })
            })
            .collect(),
        _ => vec![WORD.into()],
    };
    if event.as_array().is_some_and(Vec::is_empty) {
        variants.push(vec![WORD].into());
    }
    variants
}

/// Every event once for each of its fields that takes any text at all.
fn events_with_the_word() -> Vec<Event> {
    let examples = EXAMPLES.lines().map(|line| {
        let envelope: Value = serde_json::from_str(line).unwrap();
        envelope["event"].clone()
    });
    examples
        .flat_map(|event| with_the_word(&event))
        .filter_map(|event| serde_json::from_value::<Event>(event).ok())
        .collect()
}

#[test]
fn no_word_reaches_the_log() {
    let events = events_with_the_word();
    assert!(events.len() > 20, "the word fits nowhere");

    let mut leaked = Vec::new();
    for event in events {
        let places = Places::new();
        places.open().append(&numbered(1, event.clone())).unwrap();
        if all_text_in(&places.state.path().join("log")).contains(WORD) {
            leaked.push(serde_json::to_string(&event).unwrap());
        }
    }
    assert!(leaked.is_empty(), "in the log:\n{}", leaked.join("\n"));
}

/// Journals one of every event, the way the service does, and leaves a typed order unsent.
/// Returns what the journal has to know.
fn write_one_of_everything(journal: &mut Journal) -> Vec<Envelope> {
    let mut events: Vec<Event> = EXAMPLES
        .lines()
        .map(|line| serde_json::from_str::<Envelope>(line).unwrap().event)
        .filter(|event| !matches!(event, Event::Typed { .. } | Event::Addressed { .. }))
        .collect();
    // The examples are in no order, but an utterance has to begin before anything belongs to it.
    events.sort_by_key(|event| !matches!(event, Event::UttBegan { .. }));
    let mut written: Vec<Envelope> = (1..)
        .zip(events)
        .map(|(seq, event)| numbered(seq, event))
        .collect();

    let next = written.len() as u64 + 1;
    let typed = Event::Typed {
        text: "feed the fish".into(),
    };
    let began = Event::UttBegan {
        utt: UTT,
        began: Began::Typed,
        from: 0,
    };
    let not_sent = Event::UttRest {
        utt: UTT,
        rest: Rest::Kept(KeptWhy::NotSent(Problem::Usage)),
    };
    written.extend((next..).zip([typed, began, not_sent]).map(|(seq, event)| {
        let cause = Some(next);
        Envelope {
            cause,
            ..numbered(seq, event)
        }
    }));

    for envelope in &written {
        journal.append(envelope).unwrap();
        match envelope.event {
            Event::UttBegan { utt, .. } => journal.keep(utt).unwrap(),
            Event::SpeechStart { seg, .. } => journal.attach(seg, spoken_in(&written)).unwrap(),
            _ => {}
        }
    }
    written.retain(|envelope| {
        !matches!(
            envelope.event,
            Event::SpeechLevel { .. }
                | Event::LiveAudio { .. }
                | Event::LiveCaption { .. }
                | Event::WakeRefused { .. }
                | Event::OrderDraft { .. }
        )
    });
    written
}

fn spoken_in(events: &[Envelope]) -> UttId {
    match events[0].event {
        Event::UttBegan { utt, .. } => utt,
        _ => panic!("no example begins an utterance"),
    }
}

#[test]
fn a_crash_right_after_typing_loses_nothing() {
    let places = Places::new();
    let typed = Event::Typed {
        text: "feed the fish".into(),
    };
    let mut began = numbered(
        2,
        Event::UttBegan {
            utt: UTT,
            began: Began::Typed,
            from: 0,
        },
    );
    began.cause = Some(1);
    let written = [numbered(1, typed), began];

    let mut journal = places.open();
    for envelope in &written {
        journal.append(envelope).unwrap();
    }
    drop(journal);

    // As if it had stopped just before the beginning reached the log.
    let log = fs::read_dir(places.state.path().join("log")).unwrap();
    let today = log.last().unwrap().unwrap().path();
    let content = fs::read_to_string(&today).unwrap();
    let (first, _) = content.split_once('\n').unwrap();
    fs::write(&today, format!("{first}\n")).unwrap();

    let mut journal = places.open();
    assert_eq!(journal.history().unwrap(), written);
    assert!(journal.folder(UTT).is_some(), "it must be on disk now");

    journal.forget(UTT).unwrap();
    for place in [&places.state, &places.runtime] {
        assert!(!all_text_in(place.path()).contains("feed the fish"));
    }
}

fn after_days(days: i64) -> jiff::Timestamp {
    jiff::Timestamp::now() + jiff::SignedDuration::from_hours(days * 24)
}

#[test]
fn a_restart_finds_every_word_that_was_there_before() {
    let places = Places::new();
    let written = write_one_of_everything(&mut places.open());
    assert_eq!(places.open().history().unwrap(), written);
}

#[test]
fn after_a_week_only_the_words_of_an_unsent_order_are_left() {
    let places = Places::new();
    let mut journal = places.open();
    let written = write_one_of_everything(&mut journal);

    let removed = Tidied {
        word_days: 1,
        ..Default::default()
    };
    assert_eq!(journal.tidy(after_days(6)).unwrap(), Default::default());
    assert_eq!(journal.tidy(after_days(9)).unwrap(), removed);
    drop(journal);

    let mut journal = places.open();
    let history = journal.history().unwrap();
    assert_eq!(history.len(), written.len(), "every event is still known");
    let results: Vec<_> = history
        .iter()
        .filter_map(|envelope| match &envelope.event {
            Event::WorkerDone { report, .. } => Some(report.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        [""],
        "the worker came back, but what it said is gone"
    );
    let typed = |envelope: &Envelope| matches!(&envelope.event, Event::Typed { text } if text == "feed the fish");
    assert!(history.iter().any(typed));

    journal.forget(UTT).unwrap();
    assert!(!all_text_in(places.state.path()).contains("feed the fish"));
}
