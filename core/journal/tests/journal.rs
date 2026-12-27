//! The journal as the service uses it, with real folders and a real crash.

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use common::{Places, UTT, all_text_in, numbered};
use gruve_events::{
    Began, Ending, Envelope, Event, Kind, Phrase, Problem, Rest, SegId, Stage, UttId, Window,
    Witness, WorkerId,
};
use gruve_journal::{Journal, SAMPLE_RATE, Tidied};

const SEG: SegId = SegId(3);

fn began(began: Began) -> Event {
    Event::UttBegan {
        utt: UTT,
        began,
        from: 0,
    }
}

fn heard(seg: SegId, text: &str) -> Event {
    Event::TextSegment {
        seg,
        rev: 1,
        text: text.into(),
        last: true,
        witness: Witness::Clear,
    }
}

#[test]
fn an_order_and_everything_about_it_comes_back_in_order() {
    let places = Places::new();
    let events = [
        Event::SpeechStart {
            seg: SEG,
            sample: 0,
        },
        began(Began::Wake(Phrase::Computer)),
        Event::SpeechEnd {
            seg: SEG,
            from: 0,
            to: 32_000,
        },
        heard(SEG, "water the plants"),
        Event::UttText {
            utt: UTT,
            seg: SEG,
            text: "water the plants".into(),
        },
        Event::UttStage {
            utt: UTT,
            stage: Stage::Sending,
        },
        Event::UttRest {
            utt: UTT,
            rest: Rest::Done,
        },
    ];
    let events: Vec<Envelope> = (1..)
        .zip(events)
        .map(|(seq, event)| numbered(seq, event))
        .collect();

    let mut journal = places.open();
    journal.append(&events[0]).unwrap();
    journal.append(&events[1]).unwrap();
    journal.keep(UTT).unwrap();
    journal.append(&events[2]).unwrap();
    journal.attach(SEG, UTT).unwrap();
    for event in &events[3..] {
        journal.append(event).unwrap();
    }
    drop(journal);

    let journal = places.open();
    assert_eq!(journal.history().unwrap(), events);
    let order = journal.order(UTT).unwrap();
    assert_eq!(order.segments[&SEG], "water the plants");
    assert_eq!(order.rest, Some(Rest::Done));
}

#[test]
fn a_job_without_an_end_can_be_found_after_a_restart() {
    let places = Places::new();
    let handed_out = numbered(
        1,
        Event::WorkerBegan {
            worker: WorkerId(4),
            kind: Kind::Scout,
            order: UTT,
        },
    );
    let mut journal = places.open();
    journal.append(&handed_out).unwrap();
    drop(journal);

    assert_eq!(places.open().history().unwrap(), [handed_out]);
}

#[test]
fn overheard_words_never_reach_the_disk() {
    let places = Places::new();
    let mut journal = places.open();

    // Nobody called: a segment without an utterance.
    journal
        .append(&numbered(1, heard(SegId(1), "secret one")))
        .unwrap();

    // Speech in a window that turns out not to be for us.
    journal
        .append(&numbered(2, began(Began::Window(Window::Long))))
        .unwrap();
    journal.attach(SEG, UTT).unwrap();
    journal
        .append(&numbered(3, heard(SEG, "secret two")))
        .unwrap();
    let text = Event::UttText {
        utt: UTT,
        seg: SEG,
        text: "secret two".into(),
    };
    journal.append(&numbered(4, text)).unwrap();
    let others = [
        Event::WakeHeard {
            seg: SEG,
            phrase: Phrase::Computer,
            onset: 0,
            before: vec!["secret before".into()],
            after: vec!["secret after".into()],
            quiet_ms: 0,
            witness: Witness::Clear,
            closed: true,
        },
        Event::TextWhole {
            utt: UTT,
            text: "secret whole".into(),
        },
        Event::Shaped {
            utt: UTT,
            text: "secret shaped".into(),
        },
    ];
    for (seq, event) in (5..).zip(others) {
        journal.append(&numbered(seq, event)).unwrap();
    }
    journal.record(UTT, &[500; SAMPLE_RATE as usize]).unwrap();
    let ended = Event::UttEnded {
        utt: UTT,
        ending: Ending::Phrase("secret three".into()),
    };
    journal.append(&numbered(8, ended)).unwrap();
    journal
        .append(&numbered(
            9,
            Event::UttRest {
                utt: UTT,
                rest: Rest::Parked,
            },
        ))
        .unwrap();

    assert!(all_text_in(places.runtime.path()).contains("secret two"));
    assert!(!all_text_in(places.state.path()).contains("secret"));
    let orders = fs::read_dir(places.state.path().join("orders")).unwrap();
    assert_eq!(orders.count(), 0, "the recording must not be there either");

    journal.forget(UTT).unwrap();
    assert!(!all_text_in(places.runtime.path()).contains("secret"));
    assert!(journal.recording(UTT).unwrap().is_none());
}

#[test]
fn a_restart_forgets_what_was_undecided_but_not_what_the_disk_refused() {
    let places = Places::new();
    let (undecided, moving) = (UttId(1), UttId(2));
    let mut journal = places.open();
    for (seq, utt) in [(1, undecided), (2, moving)] {
        let began = Event::UttBegan {
            utt,
            began: Began::Window(Window::Long),
            from: 0,
        };
        journal.append(&numbered(seq, began)).unwrap();
        journal.record(utt, &[5; 1000]).unwrap();
    }
    // The disk refuses the folder, so the order stays in memory for now.
    let day = journal.order(moving).unwrap().began_at;
    let day = day.to_zoned_datetime(jiff::tz::TimeZone::system()).date();
    let obstacle = places.state.path().join(format!("orders/{day}-2"));
    fs::write(&obstacle, "").unwrap();
    let changed_at = journal.order(moving).unwrap().changed_at;
    assert!(journal.keep(moving).is_err());
    assert_eq!(journal.order(moving).unwrap().changed_at, changed_at);
    drop(journal);

    let mut journal = places.open();
    assert!(journal.order(undecided).is_none());
    let recording = journal.recording(moving).unwrap().unwrap();
    assert!(recording.starts_with(places.runtime.path()));
    assert_eq!(journal.folder(moving), None);

    fs::remove_file(&obstacle).unwrap();
    journal.tidy(jiff::Timestamp::now()).unwrap();
    let recording = journal.recording(moving).unwrap().unwrap();
    assert!(recording.starts_with(places.state.path()));
    assert_eq!(samples_in(&recording), [5; 1000]);
    let left = fs::read_dir(places.runtime.path().join("undecided")).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn an_utterance_that_begins_anew_keeps_what_it_has() {
    let places = Places::new();
    let mut journal = places.open();
    let in_window = began(Began::Window(Window::Long));
    journal.append(&numbered(1, in_window)).unwrap();
    journal.record(UTT, &[5; 1000]).unwrap();
    journal.keep(UTT).unwrap();

    journal
        .append(&numbered(2, began(Began::Released)))
        .unwrap();
    assert_eq!(journal.order(UTT).unwrap().began, Began::Released);
    let recording = journal.recording(UTT).unwrap().unwrap();
    assert_eq!(samples_in(&recording), [5; 1000]);
}

#[test]
fn a_segment_recognised_again_after_a_restart_still_has_its_order() {
    let places = Places::new();
    let mut journal = places.open();
    let failed = Event::TextFailed {
        seg: SEG,
        problem: Problem::Network,
    };
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.keep(UTT).unwrap();
    journal.append(&numbered(2, failed)).unwrap();
    journal.attach(SEG, UTT).unwrap();
    drop(journal);

    let mut journal = places.open();
    let recognised = numbered(3, heard(SEG, "water the plants"));
    journal.append(&recognised).unwrap();
    assert_eq!(journal.history().unwrap().last(), Some(&recognised));

    // New speech under the same number is somebody else's until it is attached.
    let speech_started = Event::SpeechStart {
        seg: SEG,
        sample: 0,
    };
    journal.append(&numbered(4, speech_started)).unwrap();
    journal.append(&numbered(5, heard(SEG, "secret"))).unwrap();
    assert!(!all_text_in(places.state.path()).contains("secret"));
}

#[test]
fn cancelled_speech_that_was_never_kept_goes_after_a_day() {
    let places = Places::new();
    let mut journal = places.open();
    let in_window = began(Began::Window(Window::Long));
    journal.append(&numbered(1, in_window)).unwrap();
    let dropped = Event::UttRest {
        utt: UTT,
        rest: Rest::Dropped,
    };
    journal.append(&numbered(2, dropped)).unwrap();

    let after = |hours| jiff::Timestamp::now() + jiff::SignedDuration::from_hours(hours);
    assert_eq!(journal.tidy(after(23)).unwrap().orders, 0);
    assert_eq!(journal.tidy(after(25)).unwrap().orders, 1);
    assert!(journal.order(UTT).is_none());
}

#[test]
fn samples_that_the_header_misses_are_found_again() {
    let places = Places::new();
    let mut journal = places.open();
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.record(UTT, &[5; 1000]).unwrap();
    journal.keep(UTT).unwrap();
    let recording = journal.recording(UTT).unwrap().unwrap();
    drop(journal);

    // A crash between writing the samples and writing the length.
    let mut content = fs::read(&recording).unwrap();
    content.extend([5, 0].repeat(1000));
    fs::write(&recording, content).unwrap();

    let mut journal = places.open();
    let recording = journal.recording(UTT).unwrap().unwrap();
    assert_eq!(samples_in(&recording), [5; 2000]);
    assert_eq!(journal.samples(UTT).unwrap(), Some(vec![5; 2000]));

    assert_eq!(journal.samples(UttId(2)).unwrap(), None);
}

#[test]
fn a_recording_can_begin_earlier_than_was_known() {
    let places = Places::new();
    let mut journal = places.open();
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.record_before(UTT, &[3; 10]).unwrap();
    journal.record(UTT, &[5; 1000]).unwrap();
    journal.keep(UTT).unwrap();
    journal.record_before(UTT, &[2; 100]).unwrap();
    journal.record(UTT, &[7; 1000]).unwrap();
    journal.record_before(UttId(99), &[2]).unwrap();

    let recording = journal.recording(UTT).unwrap().unwrap();
    let expected = [vec![2; 100], vec![3; 10], vec![5; 1000], vec![7; 1000]];
    assert_eq!(samples_in(&recording), expected.concat());
    assert_eq!(journal.order(UTT).unwrap().earlier_samples, 110);
    drop(journal);
    assert_eq!(places.open().order(UTT).unwrap().earlier_samples, 110);
}

#[test]
fn a_finished_order_goes_after_a_week_and_its_log_a_day_later() {
    let places = Places::new();
    let mut journal = places.open();
    assert!(journal.keep(UTT).is_err(), "nothing has begun yet");
    assert!(journal.attach(SEG, UTT).is_err());
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.keep(UTT).unwrap();
    let done = Event::UttRest {
        utt: UTT,
        rest: Rest::Done,
    };
    journal.append(&numbered(2, done)).unwrap();

    let after = |days: i64| jiff::Timestamp::now() + jiff::SignedDuration::from_hours(days * 24);
    assert_eq!(journal.tidy(after(6)).unwrap(), Default::default());
    let removed = Tidied {
        orders: 1,
        log_days: 1,
        word_days: 0,
    };
    assert_eq!(journal.tidy(after(10)).unwrap(), removed);
    assert_eq!(places.open().history().unwrap(), []);
}

#[test]
fn a_complete_spoken_order_survives_restart_without_raw_audio() {
    for why in [Began::Wake(Phrase::Computer), Began::Window(Window::Long)] {
        let places = Places::new();
        let mut journal = places.open();
        let input = numbered(
            1,
            Event::Addressed {
                began: why,
                from: 0,
                text: "water the plants".into(),
            },
        );
        journal.append(&input).unwrap();
        let mut start = numbered(2, began(why));
        start.cause = Some(1);
        journal.append(&start).unwrap();
        journal.keep(UTT).unwrap();
        drop(journal);

        let mut journal = places.open();
        let order = journal.order(UTT).unwrap();
        assert_eq!(order.began, why);
        assert_eq!(order.whole.as_deref(), Some("water the plants"));
        assert_eq!(order.typed, None);
        assert!(journal.samples(UTT).unwrap().is_none());
        assert!(journal.history().unwrap().contains(&input));
        assert!(!all_text_in(&places.state.path().join("log")).contains("water the plants"));
    }
}

#[test]
fn a_typed_order_keeps_its_words() {
    let places = Places::new();
    let mut journal = places.open();
    let typed = Event::Typed {
        text: "water the plants".into(),
    };
    journal.append(&numbered(1, typed)).unwrap();
    let mut began = numbered(2, began(Began::Typed));
    began.cause = Some(1);
    journal.append(&began).unwrap();
    journal.keep(UTT).unwrap();
    drop(journal);

    let journal = places.open();
    let order = journal.order(UTT).unwrap();
    assert_eq!(order.typed.as_deref(), Some("water the plants"));
}

#[test]
fn text_from_before_the_newest_speech_does_not_count() {
    let places = Places::new();
    let mut journal = places.open();
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.attach(SEG, UTT).unwrap();
    let speech_ended = || Event::SpeechEnd {
        seg: SEG,
        from: 0,
        to: 1,
    };
    let speech_started = Event::SpeechStart {
        seg: SEG,
        sample: 0,
    };
    let whole = |seq, asked, text: &str| {
        let event = Event::TextWhole {
            utt: UTT,
            text: text.into(),
        };
        Envelope {
            cause: Some(asked),
            ..numbered(seq, event)
        }
    };

    journal.append(&numbered(2, speech_ended())).unwrap();
    journal.append(&whole(3, 2, "water")).unwrap();
    assert_eq!(journal.order(UTT).unwrap().whole.as_deref(), Some("water"));

    journal.append(&numbered(4, speech_started)).unwrap();
    journal.attach(SEG, UTT).unwrap();
    journal.append(&whole(5, 2, "water")).unwrap();
    assert_eq!(journal.order(UTT).unwrap().whole, None);
    journal.append(&numbered(6, speech_ended())).unwrap();

    journal.append(&whole(7, 6, "water the plants")).unwrap();
    assert_eq!(
        journal.order(UTT).unwrap().whole.as_deref(),
        Some("water the plants")
    );

    let reopened = Event::UttReopened { utt: UTT };
    journal.append(&numbered(8, reopened)).unwrap();
    journal.append(&whole(9, 6, "water the plants")).unwrap();
    assert_eq!(journal.order(UTT).unwrap().whole, None);
}

#[test]
fn an_order_goes_on_in_memory_when_the_log_cannot_be_written() {
    let places = Places::new();
    let mut journal = places.open();
    fs::remove_dir(places.state.path().join("log")).unwrap();

    assert!(journal.append(&numbered(1, began(Began::Key))).is_err());
    journal.record(UTT, &[5; 1000]).unwrap();
    let recording = journal.recording(UTT).unwrap().unwrap();
    assert_eq!(samples_in(&recording), [5; 1000]);

    assert!(journal.history().is_err());
    assert_eq!(journal.orders().next().unwrap().utt, UTT);
}

#[test]
fn keeping_an_order_moves_all_of_it_and_the_recording_goes_on() {
    let places = Places::new();
    let mut journal = places.open();
    journal
        .append(&numbered(1, began(Began::Window(Window::Short))))
        .unwrap();
    journal.record(UTT, &[1; 1000]).unwrap();
    journal.keep(UTT).unwrap();
    journal.record(UTT, &[2; 1000]).unwrap();

    let recording = journal.recording(UTT).unwrap().unwrap();
    assert!(recording.starts_with(places.state.path()));
    assert_eq!(samples_in(&recording), [[1; 1000], [2; 1000]].concat());
    assert_eq!(
        fs::read_dir(places.runtime.path().join("undecided"))
            .unwrap()
            .count(),
        0
    );

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(journal.folder(UTT).unwrap()), 0o700);
    assert_eq!(mode(&recording), 0o600);
    assert_eq!(
        mode(&journal.folder(UTT).unwrap().join("order.json")),
        0o600
    );
}

#[test]
fn an_order_that_was_not_sent_outlives_every_clean_up() {
    let places = Places::new();
    let mut journal = places.open();
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.keep(UTT).unwrap();
    let kept = Rest::Kept(gruve_events::KeptWhy::NotSent(Problem::Usage));
    journal
        .append(&numbered(
            2,
            Event::UttRest {
                utt: UTT,
                rest: kept,
            },
        ))
        .unwrap();

    let much_later = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(24 * 365);
    assert_eq!(journal.tidy(much_later).unwrap(), Default::default());
    assert_eq!(places.open().history().unwrap().len(), 2);
}

/// Reads the samples the header announces, as any player would.
fn samples_in(recording: &Path) -> Vec<i16> {
    let content = fs::read(recording).unwrap();
    let data_bytes = u32::from_le_bytes(content[40..44].try_into().unwrap()) as usize;
    content[44..44 + data_bytes]
        .as_chunks()
        .0
        .iter()
        .map(|sample| i16::from_le_bytes(*sample))
        .collect()
}

const CRASH_FOLDER: &str = "GRUVE_JOURNAL_CRASH_FOLDER";
const TENTH: usize = SAMPLE_RATE as usize / 10;

/// Not a test of its own: the next one starts it as a second process and kills it.
#[test]
fn record_until_killed() {
    let Ok(folder) = std::env::var(CRASH_FOLDER) else {
        return;
    };
    let folder = Path::new(&folder);
    let mut journal = Journal::open(&folder.join("state"), &folder.join("runtime")).unwrap();
    journal.append(&numbered(1, began(Began::Key))).unwrap();
    journal.keep(UTT).unwrap();
    loop {
        journal.record(UTT, &[9; TENTH]).unwrap();
        eprintln!("recorded");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_crash_loses_at_most_one_second() {
    let folder = tempfile::tempdir().unwrap();
    let mut recorder = Command::new(std::env::current_exe().unwrap())
        .args(["record_until_killed", "--exact", "--nocapture"])
        .env(CRASH_FOLDER, folder.path())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let recorded = BufReader::new(recorder.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .filter(|line| line == "recorded")
        .take(48)
        .count();
    recorder.kill().unwrap();
    recorder.wait().unwrap();

    let mut journal =
        Journal::open(&folder.path().join("state"), &folder.path().join("runtime")).unwrap();
    let saved = samples_in(&journal.recording(UTT).unwrap().unwrap()).len();
    assert!(
        saved + SAMPLE_RATE as usize >= recorded * TENTH,
        "{saved} samples saved"
    );
    assert_eq!(journal.order(UTT).unwrap().rest, None);
}
