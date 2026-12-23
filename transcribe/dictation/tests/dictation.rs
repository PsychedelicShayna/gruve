use gruve_dictation::{DictationEvent, SegId, SegmentState};

#[test]
fn a_revision_keeps_its_place_even_after_a_later_segment_arrives() {
    let stream = [
        r#"{"type":"segment","id":1,"from":0,"to":16000,"state":"listening","text":""}"#,
        r#"{"type":"segment","id":1,"from":0,"to":16000,"state":"pending","text":""}"#,
        r#"{"type":"segment","id":2,"from":12000,"to":20000,"state":"text","text":"on"}"#,
        r#"{"type":"segment","id":1,"from":0,"to":16000,"state":"text","text":"right"}"#,
        r#"{"type":"segment","id":1,"from":0,"to":16000,"state":"corrected","text":"write"}"#,
        r#"{"type":"done"}"#,
    ];
    let mut display = std::collections::BTreeMap::new();
    for line in stream {
        let event: DictationEvent = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_string(&event).unwrap(), line);
        match event {
            DictationEvent::Segment {
                id, state, text, ..
            } => {
                display.insert(id, (state, text));
            }
            DictationEvent::Done => {
                assert_eq!(display[&SegId(1)].0, SegmentState::Corrected);
                assert_eq!(display[&SegId(1)].1, "write");
                assert_eq!(display[&SegId(2)].1, "on");
            }
        }
    }
}
