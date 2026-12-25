//! Plays the example streams, and small invented scenes, and checks what would be seen.

use crate::player::{COLUMNS, Player, SEED, rows};
use gruve_events::{Began, Envelope, Event, Line, Problem, SegId, Stage, UttId, VERSION, Witness};
use gruve_overlay::{Frame, GREY, Glyph, StatusRow, VISIBLE_ROWS, frame, part_columns};

const STREAMS: [&str; 4] = ["one-order", "hum-and-echo", "three-rows", "waiting"];
const FRAME_MS: u64 = 16;

fn is_unknown(glyph: &Glyph) -> bool {
    glyph.ink.color == GREY
}

/// Where a letter stands when the rows are read one after the other.
fn reading_position(glyph: &Glyph) -> f32 {
    glyph.row.round() * COLUMNS as f32 + glyph.column
}

fn text_of(frame: &Frame) -> String {
    rows(frame).join(" ").trim().to_owned()
}

/// An event whose number is its time.
fn event(mono_ms: u64, event: Event) -> Line {
    caused_by(None, mono_ms, event)
}

fn caused_by(cause: Option<u64>, mono_ms: u64, event: Event) -> Line {
    Line::Event(Envelope {
        v: VERSION,
        seq: mono_ms,
        mono_ms,
        audio: mono_ms * 16,
        cause,
        event,
    })
}

fn text(seg: u64, rev: u32, text: &str) -> Event {
    Event::TextSegment {
        seg: SegId(seg),
        rev,
        text: text.to_owned(),
        last: true,
        witness: Witness::Clear,
    }
}

/// A piece of speech ends when it has been quiet for this long.
const PAUSE_MS: u64 = 500;

/// Somebody speaks for `ms`, and is then quiet until the piece ends.
fn piece(seg: u64, begins: u64, ms: u64) -> Vec<Line> {
    let (seg, sample) = (SegId(seg), 0);
    let ends = ms + PAUSE_MS;
    let mut lines = vec![event(begins, Event::SpeechStart { seg, sample })];

    for passed in (100..=ends).step_by(100) {
        let prob = if passed <= ms { 0.9 } else { 0.1 };
        let level = Event::SpeechLevel { seg, sample, prob };
        lines.push(event(begins + passed, level));
    }

    let (from, to) = (begins * 16, (begins + ends) * 16);
    lines.push(event(begins + ends, Event::SpeechEnd { seg, from, to }));
    lines
}

/// Plays events in the order of their time.
fn play(mut lines: Vec<Line>) -> Player {
    lines.sort_by_key(|line| match line {
        Line::Event(envelope) => envelope.mono_ms,
        Line::Snapshot { .. } => 0,
    });
    Player::over(lines)
}

/// One piece of speech during a dictation, from 1000 ms on, and its texts. A text before the
/// end of the piece is not the last one.
fn speech(ms: u64, texts: &[(u64, u32, &str, Witness)]) -> Player {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, ms));

    lines.extend(texts.iter().map(|(at, rev, text, witness)| {
        let text = Event::TextSegment {
            seg: SegId(1),
            rev: *rev,
            text: (*text).to_owned(),
            last: *at >= 1000 + ms + PAUSE_MS,
            witness: *witness,
        };
        event(*at, text)
    }));

    play(lines)
}

#[test]
fn the_same_moment_always_gives_the_same_picture() {
    let mut player = Player::open("one-order");
    player.advance(5200);

    assert_eq!(player.frame(), player.frame());
    assert_ne!(player.frame(), frame(&player.view, player.now, SEED + 1));
}

#[test]
fn unknown_letters_grow_with_speech() {
    let mut player = speech(3000, &[]);
    player.advance_to(2000);
    let after_one_second = player.frame().glyphs.last().map_or(0.0, |last| last.column);
    player.advance_to(3000);
    let after_two_seconds = player.frame().glyphs.last().map_or(0.0, |last| last.column);

    let grown = after_two_seconds - after_one_second;
    assert!((12.0..=14.0).contains(&grown), "grew by {grown}");
}

#[test]
fn unknown_letters_stand_for_half_a_second() {
    let mut player = speech(1000, &[]);
    player.advance_to(2500);
    let before = text_of(&player.frame());
    player.advance_to(2999);
    assert_eq!(text_of(&player.frame()), before);
    player.advance_to(3000);
    assert_ne!(text_of(&player.frame()), before);
}

#[test]
fn letters_settle_from_left_to_right() {
    let text = "the lighthouse keeper paints the stairs";
    let mut player = speech(3000, &[(4750, 1, text, Witness::Clear)]);
    let mut known_before = 0;

    player.advance_to(4750);
    while player.now < 5650 {
        player.advance(FRAME_MS);
        let known = player
            .frame()
            .glyphs
            .iter()
            .filter(|glyph| glyph.letter != ' ')
            .take_while(|glyph| !is_unknown(glyph))
            .count();
        assert!(known >= known_before);
        known_before = known;
    }

    assert_eq!(text_of(&player.frame()), text);
}

/// The last underlined cell, if there is one. No unknown letter may stand before it.
#[track_caller]
fn check_underline(player: &Player) -> Option<f32> {
    let glyphs = player.frame().glyphs;
    let underlined = glyphs
        .iter()
        .filter(|glyph| glyph.underline > 0.0)
        .map(reading_position)
        .reduce(f32::max);
    let unknown = glyphs
        .iter()
        .filter(|glyph| is_unknown(glyph))
        .map(reading_position)
        .fold(f32::MAX, f32::min);

    assert!(underlined < Some(unknown), "at {}", player.now);
    underlined
}

#[test]
fn the_underline_is_never_ahead_of_the_words() {
    for name in STREAMS {
        let mut player = Player::open(name);
        let mut was_underlined = false;

        while player.advance(FRAME_MS) {
            was_underlined |= check_underline(&player).is_some();
        }
        assert!(was_underlined, "{name}");
    }
}

#[test]
fn the_underline_waits_when_a_text_grows_during_its_reveal() {
    let short = "the lighthouse keeper paints the stairs once a year";
    for long in [
        format!("{short} at least"),
        format!("{short}."),
        short.replace("keeper", "keepers"),
    ] {
        let mut player = speech(
            4000,
            &[
                (5250, 1, short, Witness::Clear),
                (5500, 2, &long, Witness::Clear),
            ],
        );
        player.advance_to(5250);
        while player.now < 7600 {
            player.advance(FRAME_MS);
            check_underline(&player);
        }
        assert_eq!(text_of(&player.frame()), long);
    }
}

/// Known letters never stand on unknown ones.
#[track_caller]
fn check_overlap(player: &Player) {
    let glyphs = player.frame().glyphs;
    for unknown in glyphs.iter().filter(|glyph| is_unknown(glyph)) {
        let is_free = |known: &&Glyph| {
            known.row != unknown.row || (known.column - unknown.column).abs() > 0.99
        };
        let mut known = glyphs.iter().filter(|glyph| !is_unknown(glyph));
        assert!(known.all(|known| is_free(&known)), "at {}", player.now);
    }
}

/// The beginning goes, so the last words fade out far away, or glide, while new ones are unknown.
#[test]
fn unknown_letters_wait_until_the_words_before_them_have_moved() {
    for (first, corrected_at) in [("please call Sam", 2500), ("um call Sam", 2600)] {
        let mut player = speech(
            1000,
            &[
                (2250, 1, first, Witness::Clear),
                (corrected_at, 2, "call Sam tomorrow", Witness::Clear),
            ],
        );

        player.advance_to(corrected_at);
        while player.now < 3500 {
            player.advance(FRAME_MS);
            check_underline(&player);
            check_overlap(&player);
        }
        assert_eq!(text_of(&player.frame()), "call Sam tomorrow");
    }
}

#[test]
fn everything_stays_inside_the_panel() {
    for name in STREAMS {
        let mut player = Player::open(name);

        while player.advance(FRAME_MS) {
            let frame = player.frame();
            assert!(frame.panel.rows <= VISIBLE_ROWS as f32);
            for glyph in &frame.glyphs {
                assert!((0.0..frame.panel.columns).contains(&glyph.column), "{name}");
                assert!((-1.0..VISIBLE_ROWS as f32).contains(&glyph.row), "{name}");
                assert!((0.0..=1.0).contains(&glyph.ink.opacity), "{name}");
            }
        }
    }
}

#[test]
fn the_name_of_a_sound_never_covers_the_status() {
    let mut were_together = false;
    for name in STREAMS {
        let mut player = Player::open(name);

        while player.advance(FRAME_MS) {
            let frame = player.frame();
            if let (Some(status), Some(sound)) = (&frame.status, &frame.sound)
                && sound.opacity > 0.0
            {
                let last_row = status.rows.last().map_or(0.0, StatusRow::columns);
                let width = last_row + part_columns(sound.name);
                // Half a letter of the gap between them may be missing.
                assert!(width <= frame.panel.columns + 0.5, "{name} {}", player.now);
                were_together = true;
            }
        }
    }
    assert!(were_together);
}

/// The window sleeps until this moment, so a wrong answer would freeze the picture.
#[track_caller]
fn check_announced_moments(mut player: Player) {
    while player.advance(FRAME_MS) {
        let next = player.view.next_change(player.now);
        let later = player.now + FRAME_MS;
        if next.is_none_or(|next| next > later) {
            let now = player.frame();
            assert_eq!(now, frame(&player.view, later, SEED), "at {later}");
        }
    }
}

#[test]
fn nothing_changes_before_the_announced_moment() {
    for name in STREAMS {
        check_announced_moments(Player::open(name));
    }
}

/// A question keeps the status line as it is, so that only the old letters move.
#[test]
fn the_letters_of_the_line_before_announce_that_they_fade() {
    let ask =
        r#"{"type":"desk.ask","ask":1,"worker":null,"what":"open “Letters”","serious":false}"#;
    let ask = serde_json::from_str(ask).expect("the event is in the format of the stream");
    let (first, second) = (UttId(1), UttId(2));
    let began = |utt, from| Event::UttBegan {
        utt,
        began: Began::Key,
        from,
    };
    let (seg, sample, prob) = (SegId(2), 5000 * 16, 0.1);
    let stage = Stage::Settling;

    let mut lines = vec![event(900, ask), event(950, began(first, 0))];
    lines.extend(piece(1, 1000, 1000));
    lines.extend([
        event(2750, text(1, 1, "good morning")),
        event(3000, Event::UttStage { utt: first, stage }),
        event(5000, Event::SpeechStart { seg, sample }),
        event(5010, began(second, sample)),
        event(5020, Event::SpeechLevel { seg, sample, prob }),
        event(5400, Event::RunOpen { open: false }),
    ]);
    check_announced_moments(play(lines));
}

#[test]
fn the_panel_does_not_jump_when_a_line_follows_a_longer_one() {
    let long = "please write to the lighthouse keeper and say that the stairs are dry";
    let began = |utt| Event::UttBegan {
        utt: UttId(utt),
        began: Began::Key,
        from: 5000 * 16,
    };
    let (utt, stage) = (UttId(1), Stage::Sending);
    let mut lines = vec![event(950, began(1)), event(2750, text(1, 1, long))];
    lines.extend(piece(1, 1000, 1000));
    lines.push(event(4500, Event::UttStage { utt, stage }));
    lines.push(event(5010, began(2)));
    lines.extend(piece(2, 5000, 1000));
    let mut player = play(lines);

    player.advance_to(4999);
    let mut before = player.frame().panel.rows;
    assert_eq!(before, 2.0);
    while player.now < 5500 {
        player.advance(FRAME_MS);
        let rows = player.frame().panel.rows;
        assert!((before - rows).abs() < 0.25, "{before} to {rows}");
        before = rows;
    }
    assert_eq!(before, 1.0);
}

#[test]
fn only_the_wrong_letter_of_a_word_changes() {
    let mut player = speech(
        1000,
        &[
            (2750, 1, "lamb", Witness::Clear),
            (6000, 2, "lamp", Witness::Clear),
        ],
    );
    player.advance_to(5999);
    let before = player.frame().glyphs;

    while player.now < 6400 {
        player.advance(FRAME_MS);
        for letter in &before[..3] {
            assert!(player.frame().glyphs.contains(letter), "at {}", player.now);
        }
    }
    assert_eq!(text_of(&player.frame()), "lamp");
}

#[test]
fn a_text_much_shorter_than_its_guess_is_in_view() {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, 18_000));
    lines.push(event(19_750, text(1, 1, "yes please")));
    // Somebody already speaks on when the text arrives.
    lines.extend(piece(2, 19_600, 1000));
    let mut player = play(lines);

    player.advance_to(19_749);
    assert!(player.view.next_change(player.now).is_some());
    player.advance_to(20_400);
    let first_row = rows(&player.frame()).swap_remove(0);
    assert!(first_row.starts_with("yes please "), "{first_row:?}");
}

#[test]
fn a_late_clean_up_does_not_take_what_was_said_since() {
    let utt = UttId(1);
    let began = Began::Key;
    let stage = |stage| Event::UttStage { utt, stage };
    let shaped = |text: &str| Event::Shaped {
        utt,
        text: text.to_owned(),
    };

    let mut lines = vec![event(
        950,
        Event::UttBegan {
            utt,
            began,
            from: 0,
        },
    )];
    lines.extend(piece(1, 1000, 1000));
    lines.extend([
        event(2750, text(1, 1, "um water the ferns")),
        event(3000, stage(Stage::Checking)),
        event(3500, Event::UttReopened { utt }),
        event(3510, stage(Stage::Collecting)),
        caused_by(Some(3000), 5400, shaped("Water the ferns.")),
        event(5450, text(2, 1, "and the moss")),
        event(6000, stage(Stage::Checking)),
        caused_by(Some(3000), 6500, shaped("Water the ferns.")),
        caused_by(Some(6000), 9000, shaped("Water the ferns and the moss.")),
    ]);
    lines.extend(piece(2, 3520, 1000));
    let mut player = play(lines);

    for now in [5440, 8999] {
        player.advance_to(now);
        let shown = text_of(&player.frame());
        assert!(shown.starts_with("um water the ferns"), "{shown} at {now}");
    }
    assert!(text_of(&player.frame()).ends_with("and the moss"));

    player.advance_to(9500);
    assert_eq!(text_of(&player.frame()), "Water the ferns and the moss.");
}

#[test]
fn a_new_subscriber_reads_everything_without_a_reveal() {
    let sentences = [
        "please write to the lighthouse keeper",
        "and say that the stairs are dry",
        "and that the lamp is clean",
        "and that tea is at four",
    ];
    let segments: Vec<String> = (1..)
        .zip(sentences)
        .map(|(seg, text)| format!(r#"{{"seg":{seg},"rev":3,"text":"{text}"}}"#))
        .collect();
    let line = include_str!("../../../../core/events/tests/examples/snapshot.jsonl");
    let mut line: serde_json::Value = serde_json::from_str(line.trim()).expect("it is valid");
    line["snapshot"]["utterances"][0]["segments"] =
        serde_json::from_str(&format!("[{}]", segments.join(","))).expect("they are valid");
    let line = serde_json::from_value(line).expect("it is a snapshot");
    let mut player = Player::over([]);

    player.view.follow(&line, 60_000);
    player.now = 60_400;
    let frame = player.frame();
    assert_eq!(text_of(&frame), sentences.join(" "));
    assert!(frame.glyphs.iter().all(|glyph| glyph.underline == 0.0));
}

#[test]
fn a_correction_moves_the_words_without_a_jump() {
    let mut player = speech(
        2000,
        &[
            (3250, 1, "Water the ferns. In the hallway", Witness::Clear),
            (6000, 2, "Water the ferns in the hallway", Witness::Clear),
        ],
    );
    let place_of_last = |player: &Player| {
        let glyphs = player.frame().glyphs;
        glyphs.last().map_or(0.0, |glyph| glyph.column)
    };

    player.advance_to(5999);
    let mut before = place_of_last(&player);
    assert_eq!(before, 30.0);
    while player.now < 6400 {
        player.advance(FRAME_MS);
        let here = place_of_last(&player);
        assert!(here <= before && before - here < 0.25, "{before} to {here}");
        before = here;
    }

    assert_eq!(before, 29.0);
    assert_eq!(text_of(&player.frame()), "Water the ferns in the hallway");
}

#[test]
fn an_older_text_that_comes_late_changes_nothing() {
    let mut player = speech(
        2000,
        &[
            (3250, 2, "seven ferns", Witness::Clear),
            (4500, 1, "seven firs", Witness::Clear),
        ],
    );
    player.advance_to(6000);

    assert_eq!(text_of(&player.frame()), "seven ferns");
}

#[test]
fn a_repeated_text_does_not_disturb_the_reveal() {
    let text = "Water the ferns in the hallway";
    let mut once = speech(2000, &[(3250, 1, text, Witness::Clear)]);
    let mut twice = speech(
        2000,
        &[
            (3250, 1, text, Witness::Clear),
            (3500, 2, text, Witness::Clear),
        ],
    );

    once.advance_to(3250);
    twice.advance_to(3250);
    while once.now < 5000 {
        once.advance(FRAME_MS);
        twice.advance(FRAME_MS);
        assert_eq!(once.frame(), twice.frame(), "at {}", once.now);
    }
}

#[test]
fn a_sound_without_a_text_goes_after_a_while() {
    let mut player = speech(100, &[]);
    player.advance_to(9599);
    assert!(!player.frame().glyphs.is_empty());

    player.advance_to(9900);
    assert!(player.frame().glyphs.is_empty());
}

#[test]
fn the_text_of_a_later_piece_ends_the_wait_for_an_earlier_one() {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    // A click, and words.
    lines.extend(piece(1, 1000, 100));
    lines.extend(piece(2, 1700, 300));
    lines.push(event(2600, text(2, 1, "good morning")));
    let mut player = play(lines);

    player.advance_to(2599);
    assert!(player.frame().glyphs.iter().all(is_unknown));
    player.advance_to(3250);
    assert_eq!(text_of(&player.frame()), "good morning");
    assert_eq!(player.frame().glyphs[0].column, 0.0);
}

#[test]
fn texts_can_come_in_any_order() {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, 1500));
    lines.extend(piece(2, 2900, 1000));
    lines.push(event(4500, text(2, 1, "and good night")));
    lines.push(event(5500, text(1, 1, "good morning")));
    let mut player = play(lines);

    player.advance_to(5499);
    let frame = player.frame();
    assert!(is_unknown(&frame.glyphs[0]) && text_of(&frame).ends_with("and good night"));
    player.advance_to(7000);
    assert_eq!(text_of(&player.frame()), "good morning and good night");
}

/// How many unknown letters can be seen. Spaces are none.
fn unknown_letters(player: &Player) -> usize {
    let glyphs = player.frame().glyphs;
    glyphs.iter().filter(|glyph| is_unknown(glyph)).count()
}

#[test]
fn a_waiting_piece_stays_while_the_words_after_it_change() {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, 1500));
    lines.extend(piece(2, 3100, 1000));
    lines.push(event(5000, text(2, 1, "and good night everybody")));
    lines.push(event(7000, text(2, 2, "and a good night everybody")));
    lines.push(event(9000, text(1, 1, "good morning")));
    let mut player = play(lines);

    player.advance_to(5900);
    while player.now < 9600 {
        player.advance(4);
        check_overlap(&player);
        // The first text settles from 9000 on, and until then nothing is missing.
        if player.now < 9050 {
            assert!(unknown_letters(&player) > 12, "at {}", player.now);
        }
    }
    player.advance_to(11_000);
    assert_eq!(
        text_of(&player.frame()),
        "good morning and a good night everybody"
    );
}

#[test]
fn a_short_word_waits_for_its_text() {
    let (seg, sample, prob) = (SegId(1), 0, 0.9);
    let (from, to) = (0, 0);
    // One program ends the piece after a pause, the other at the last sound.
    let at_once = vec![
        event(1000, Event::SpeechStart { seg, sample }),
        event(1100, Event::SpeechLevel { seg, sample, prob }),
        event(1200, Event::SpeechEnd { seg, from, to }),
    ];
    for short in [piece(1, 1000, 200), at_once] {
        let mut lines = vec![event(1000, Event::Dictation { active: true })];
        lines.extend(short);
        lines.extend(piece(2, 2100, 1000));
        lines.push(event(4000, text(2, 1, "and good night")));
        lines.push(event(6000, text(1, 1, "Yes.")));
        let mut player = play(lines);

        player.advance_to(5900);
        assert!(is_unknown(&player.frame().glyphs[0]));
        player.advance_to(7500);
        assert_eq!(text_of(&player.frame()), "Yes. and good night");
    }
}

#[test]
fn unknown_letters_after_the_words_go_without_a_last_text() {
    let problem = Problem::Recognition;
    for (failed, gone_by) in [(true, 5400), (false, 12_900)] {
        let mut lines = vec![event(1000, Event::Dictation { active: true })];
        lines.extend(piece(1, 1000, 3000));
        lines.push(event(2000, text(1, 1, "water the")));
        if failed {
            let seg = SegId(1);
            lines.push(event(5000, Event::TextFailed { seg, problem }));
        }
        let mut player = play(lines);

        player.advance_to(4990);
        assert!(unknown_letters(&player) > 12);
        assert!(text_of(&player.frame()).starts_with("water the "));
        while player.now < gone_by {
            player.advance(FRAME_MS);
        }
        assert_eq!(text_of(&player.frame()), "water the");
        assert_eq!(unknown_letters(&player), 0);
        player.advance_to(gone_by + 1000);
        assert_eq!(player.view.next_change(player.now), None);
    }
}

#[test]
fn unknown_letters_after_a_full_row_are_not_indented() {
    let full = format!("{} {}", "a".repeat(31), "b".repeat(32));
    assert_eq!(full.len(), COLUMNS);
    let mut player = speech(7000, &[(6000, 1, &full, Witness::Clear)]);

    player.advance_to(7900);
    let glyphs = player.frame().glyphs;
    let second_row = glyphs.iter().filter(|glyph| glyph.row.round() == 1.0);
    let first = second_row.map(|glyph| glyph.column).fold(9.0, f32::min);
    assert_eq!(first, 0.0);
}

#[test]
fn a_piece_that_failed_comes_back_only_with_a_text() {
    let (seg, problem) = (SegId(1), Problem::Recognition);
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, 3000));
    lines.push(event(2050, Event::TextFailed { seg, problem }));
    lines.push(event(5000, text(1, 1, "water the ferns")));
    let mut player = play(lines);

    player.advance_to(2400);
    while player.now < 4980 {
        player.advance(FRAME_MS);
        assert!(player.frame().glyphs.is_empty(), "at {}", player.now);
    }
    player.advance_to(6500);
    assert_eq!(text_of(&player.frame()), "water the ferns");
}

#[test]
fn an_open_piece_stays_in_its_dictation() {
    let (seg, sample) = (SegId(1), 0);
    // The next dictation begins at once, and a level may have been on its way.
    for (words, late_level) in [
        ("old words", None),
        ("old words", Some(0.0)),
        ("old words", Some(0.9)),
        ("", Some(0.0)),
        ("", Some(0.9)),
    ] {
        let prob = 0.9;
        let mut lines = vec![
            event(1000, Event::Dictation { active: true }),
            event(1000, Event::SpeechStart { seg, sample }),
            event(1900, Event::SpeechLevel { seg, sample, prob }),
            event(2000, Event::Dictation { active: false }),
            event(2200, Event::Dictation { active: true }),
            event(20_000, Event::AgentAlive),
        ];
        if !words.is_empty() {
            lines.push(event(1950, text(1, 1, words)));
        }
        if let Some(prob) = late_level {
            lines.push(event(2050, Event::SpeechLevel { seg, sample, prob }));
        }
        lines.extend(piece(2, 2300, 1000));
        lines.push(event(4000, text(2, 1, "new")));
        let mut player = play(lines);

        while player.now < 6000 {
            player.advance(FRAME_MS);
        }
        assert_eq!(text_of(&player.frame()), "new", "{words} {late_level:?}");
        assert_eq!(player.view.next_change(player.now), None);
    }
}

#[test]
fn a_failure_before_the_end_leaves_no_gap() {
    let (seg, sample, prob) = (SegId(1), 0, 0.9);
    let (from, to, problem) = (0, 0, Problem::Recognition);
    let mut lines = vec![
        event(1000, Event::Dictation { active: true }),
        event(1000, Event::SpeechStart { seg, sample }),
        event(1510, text(1, 1, "hi")),
        event(1950, Event::TextFailed { seg, problem }),
        event(2200, Event::SpeechEnd { seg, from, to }),
        event(3000, text(2, 1, "yes")),
        event(20_000, Event::AgentAlive),
    ];
    let level = |at| event(at, Event::SpeechLevel { seg, sample, prob });
    lines.extend((1100..2200).step_by(100).map(level));
    lines.extend(piece(2, 2300, 200));
    let mut player = play(lines);

    while player.now < 4500 {
        player.advance(FRAME_MS);
    }
    assert_eq!(text_of(&player.frame()), "hi yes");
    assert_eq!(player.view.next_change(player.now), None);
}

#[test]
fn a_level_after_the_delivery_does_not_open_the_next_dictation() {
    let (seg, sample, prob) = (SegId(1), 0, 0.9);
    let mut player = play(vec![
        event(1000, Event::Dictation { active: true }),
        event(1000, Event::SpeechStart { seg, sample }),
        event(1900, Event::SpeechLevel { seg, sample, prob }),
        event(2000, Event::Dictation { active: false }),
        event(2050, Event::SpeechLevel { seg, sample, prob }),
        event(9000, Event::Dictation { active: true }),
        event(20_000, Event::AgentAlive),
    ]);

    for later in [8900, 10_000, 19_000] {
        player.advance_to(later);
        assert_eq!(player.frame().panel.opacity, 0.0, "at {later}");
    }
}

#[test]
fn words_close_the_gap_of_a_piece_without_a_text() {
    let problem = Problem::Recognition;
    for (failed, gone_by) in [(true, 5850), (false, 11_350)] {
        let mut lines = vec![event(1000, Event::Dictation { active: true })];
        lines.extend(piece(1, 1000, 1500));
        lines.extend(piece(2, 2900, 1000));
        lines.push(event(4500, text(2, 1, "good night")));
        if failed {
            let seg = SegId(1);
            lines.push(event(5500, Event::TextFailed { seg, problem }));
        }
        let mut player = play(lines);

        player.advance_to(5499);
        assert!(is_unknown(&player.frame().glyphs[0]));
        while player.now < gone_by {
            player.advance(FRAME_MS);
        }
        let frame = player.frame();
        assert_eq!(text_of(&frame), "good night");
        assert_eq!(frame.glyphs[0].column, 0.0);
        assert_eq!(player.view.next_change(player.now), None);
    }
}

#[test]
fn a_level_after_the_end_changes_nothing() {
    let mut lines = vec![event(1000, Event::Dictation { active: true })];
    lines.extend(piece(1, 1000, 1000));
    if let Some(Line::Event(last)) = lines.last_mut()
        && let Event::SpeechEnd { to, .. } = &mut last.event
    {
        // Other programs may not count samples.
        *to = 0;
    }
    lines.push(event(2750, text(1, 1, "good morning")));
    let (seg, sample, prob) = (SegId(1), 0, 0.9);
    lines.push(event(3000, Event::SpeechLevel { seg, sample, prob }));
    lines.push(event(4000, Event::Dictation { active: false }));
    lines.push(event(4100, Event::Dictation { active: true }));
    lines.extend(piece(2, 4100, 1000));
    lines.push(event(5850, text(2, 1, "good night")));
    let mut player = play(lines);

    player.advance_to(3900);
    assert_eq!(text_of(&player.frame()), "good morning");
    player.advance_to(7500);
    assert_eq!(text_of(&player.frame()), "good night");
}

#[test]
fn noise_and_echo_fade_away() {
    for (text, witness) in [("", Witness::Clear), ("and now the weather", Witness::Echo)] {
        let mut player = speech(1000, &[(2750, 1, text, witness)]);
        player.advance_to(2749);
        assert!(!player.frame().glyphs.is_empty());

        player.advance_to(3050);
        assert!(player.frame().glyphs.is_empty(), "{text:?}");
        // An empty panel would say nothing.
        player.advance_to(3400);
        assert_eq!(player.frame().panel.opacity, 0.0, "{text:?}");
    }
}

/// A cough, a short pause that is not the end of the piece, and then the words.
#[test]
fn speech_after_a_noise_in_the_same_piece_is_seen() {
    let (seg, sample) = (SegId(1), 0);
    let mut lines = vec![
        event(1000, Event::Dictation { active: true }),
        event(1000, Event::SpeechStart { seg, sample }),
        event(1400, text(1, 1, "")),
    ];
    lines.extend((1100..4000).step_by(100).map(|at| {
        let prob = if (1200..1500).contains(&at) { 0.1 } else { 0.9 };
        event(at, Event::SpeechLevel { seg, sample, prob })
    }));
    lines.push(event(4700, text(1, 2, "good morning")));
    let mut player = play(lines);

    player.advance_to(3900);
    let frame = player.frame();
    let grown = frame.glyphs.last().map_or(0.0, |last| last.column);
    assert!((28.0..36.0).contains(&grown), "grew to {grown}");
    assert_eq!(frame.panel.opacity, 1.0);

    player.advance_to(5600);
    assert_eq!(text_of(&player.frame()), "good morning");
}

/// Its text comes when the next utterance has already begun without it.
#[test]
fn a_late_text_does_not_enter_the_next_utterance() {
    let utt = UttId(1);
    let began = Began::Key;
    let mut lines = piece(1, 1000, 500);
    lines.extend(piece(2, 2300, 1000));
    let from = 2300 * 16;
    lines.extend([
        event(2400, Event::UttBegan { utt, began, from }),
        event(2750, text(1, 1, "somebody else")),
        event(4550, text(2, 1, "good morning")),
        event(4700, text(1, 2, "somebody else")),
    ]);
    let mut player = play(lines);

    player.advance_to(4500);
    assert!(player.frame().glyphs.iter().all(is_unknown));
    player.advance_to(6000);
    assert_eq!(text_of(&player.frame()), "good morning");
}

#[test]
fn a_correction_after_the_clean_up_does_not_enter_the_next_utterance() {
    let began = |utt, from| Event::UttBegan {
        utt: UttId(utt),
        began: Began::Key,
        from,
    };
    let shaped = Event::Shaped {
        utt: UttId(1),
        text: "Good morning to everybody.".to_owned(),
    };
    let stage = |stage| Event::UttStage {
        utt: UttId(1),
        stage,
    };
    let mut lines = vec![event(950, began(1, 0))];
    lines.extend(piece(1, 1000, 500));
    lines.extend(piece(2, 2300, 500));
    lines.extend(piece(3, 6000, 1000));
    lines.extend([
        event(2250, text(1, 1, "good morning")),
        event(3550, text(2, 1, "to everybody")),
        event(4500, stage(Stage::Settling)),
        event(4600, shaped),
        event(4610, stage(Stage::Sending)),
        event(4700, text(1, 2, "could morning")),
        event(6050, began(2, 5900 * 16)),
        event(7750, text(3, 1, "good night")),
    ]);
    let mut player = play(lines);

    player.advance_to(9000);
    assert_eq!(text_of(&player.frame()), "good night");
}

#[test]
fn speech_that_goes_on_when_a_dictation_begins_is_seen() {
    let mut lines = piece(1, 1000, 1000);
    lines.push(event(1300, Event::Dictation { active: true }));
    lines.push(event(3250, text(1, 1, "good morning")));
    let mut player = play(lines);

    player.advance_to(2000);
    assert!(!player.frame().glyphs.is_empty());
    player.advance_to(4500);
    assert_eq!(text_of(&player.frame()), "good morning");
}

#[test]
fn a_dictation_takes_over_what_an_utterance_is_still_hearing() {
    let began = Event::UttBegan {
        utt: UttId(1),
        began: Began::Key,
        from: 1000 * 16,
    };
    let mut lines = piece(1, 1000, 2000);
    lines.push(event(1100, began));
    lines.push(event(1500, Event::Dictation { active: true }));
    lines.push(event(4250, text(1, 1, "good morning")));
    let mut player = play(lines);

    player.advance_to(2500);
    assert!(player.frame().glyphs.iter().any(is_unknown));
    player.advance_to(5500);
    assert_eq!(text_of(&player.frame()), "good morning");
}

#[test]
fn the_newest_rows_stay_in_view() {
    let mut player = Player::open("three-rows");
    let mut seen = String::new();

    while player.advance(FRAME_MS) {
        let frame = player.frame();
        if frame.panel.opacity == 1.0 {
            seen = text_of(&frame);
        }
    }

    assert!(!seen.contains("neighbours"));
    assert!(seen.ends_with("except brown."), "{seen}");
}

#[test]
fn speech_that_was_not_meant_for_gruve_is_dimmed() {
    let mut player = Player::open("waiting");
    let mut parked = None;

    while player.advance(FRAME_MS) {
        let frame = player.frame();
        let is_parked = frame
            .status
            .as_ref()
            .is_some_and(|status| status.line.text == "not sent" && status.opacity == 1.0);
        if is_parked && parked.is_none() && player.frame().glyphs[0].ink.opacity < 0.51 {
            parked = Some(frame);
        }
    }

    let parked = parked.expect("the example has parked speech");
    assert_eq!(text_of(&parked), "no, the blue one is in the attic");
}
