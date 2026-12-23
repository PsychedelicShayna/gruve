//! Lines as the engines print them, and the events they stand for.

use gruve_events::{Event, Problem, SegId, Witness};
use gruve_segment_events::Segments;

fn line(start_ms: u64, text: &str, is_final: bool, failed: bool) -> String {
    format!(
        r#"{{"state":"recording","type":"segment","start_ms":{start_ms},"end_ms":{},"text":"{text}","final":{is_final},"failed":{failed}}}"#,
        start_ms + 900
    )
}

fn text(seg: u64, rev: u32, text: &str, last: bool) -> Option<Event> {
    Some(Event::TextSegment {
        seg: SegId(seg),
        rev,
        text: text.into(),
        last,
        witness: Witness::Unknown,
    })
}

#[test]
fn a_repeated_start_is_the_same_segment_revised() {
    let mut segments = Segments::starting_at(SegId(7));
    let early = segments.event(&line(0, "open the", false, false));
    assert_eq!(early, text(7, 1, "open the", false));
    let next = segments.event(&line(1_400, "", false, false));
    assert_eq!(next, text(8, 1, "", false));
    let done = segments.event(&line(0, "open the window", true, false));
    assert_eq!(done, text(7, 2, "open the window", true));
    assert_eq!(
        segments.event(&line(1_400, "", true, false)),
        text(8, 2, "", true)
    );
    assert_eq!(segments.next(), SegId(9));
}

#[test]
fn a_failed_segment_can_still_get_its_text() {
    let mut segments = Segments::starting_at(SegId(1));
    let failed = Event::TextFailed {
        seg: SegId(1),
        problem: Problem::Recognition,
    };
    assert_eq!(segments.event(&line(300, "", false, true)), Some(failed));
    let repaired = segments.event(&line(300, "water the plants", true, false));
    assert_eq!(repaired, text(1, 2, "water the plants", true));
}

#[test]
fn other_lines_give_nothing() {
    let mut segments = Segments::starting_at(SegId(1));
    for other in [
        r#"{"state":"recording","id":"start"}"#,
        r#"{"state":"idle","type":"completion","emitted_segments":1}"#,
        "a warning",
    ] {
        assert_eq!(segments.event(other), None);
    }
    assert_eq!(segments.next(), SegId(1));
}
