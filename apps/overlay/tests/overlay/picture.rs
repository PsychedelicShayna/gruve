//! Plays the example streams, and small invented scenes, and checks what would be seen.

use crate::player::{COLUMNS, Player, SEED, rows};
use gruve_events::{Envelope, Event, Line, SegId, VERSION, Witness};
use gruve_overlay::{Frame, GREY, Glyph, VISIBLE_ROWS, frame};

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

fn event(mono_ms: u64, event: Event) -> Line {
    Line::Event(Envelope {
        v: VERSION,
        seq: mono_ms,
        mono_ms,
        audio: mono_ms * 16,
        cause: None,
        event,
    })
}

/// One piece of speech during a dictation, from 1000 ms on, and then its texts.
fn speech(ms: u64, texts: &[(u64, u32, &str, Witness)]) -> Player {
    let seg = SegId(1);
    let sample = 0;
    let mut lines = vec![
        event(1000, Event::Dictation { active: true }),
        event(1000, Event::SpeechStart { seg, sample }),
    ];

    for passed in (100..=ms).step_by(100) {
        let prob = 0.9;
        lines.push(event(
            1000 + passed,
            Event::SpeechLevel { seg, sample, prob },
        ));
    }
    let (from, to) = (0, ms * 16);
    lines.push(event(1000 + ms, Event::SpeechEnd { seg, from, to }));

    for (at, rev, text, witness) in texts {
        let text = Event::TextSegment {
            seg,
            rev: *rev,
            text: (*text).to_owned(),
            last: true,
            witness: *witness,
        };
        lines.push(event(*at, text));
    }

    Player::over(lines)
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

#[test]
fn the_underline_is_never_ahead_of_the_words() {
    for name in STREAMS {
        let mut player = Player::open(name);
        let mut was_underlined = false;

        while player.advance(FRAME_MS) {
            let frame = player.frame();
            let underlined = frame
                .glyphs
                .iter()
                .filter(|glyph| glyph.underline > 0.0)
                .map(reading_position)
                .fold(-1.0, f32::max);
            let unknown = frame
                .glyphs
                .iter()
                .filter(|glyph| is_unknown(glyph))
                .map(reading_position)
                .fold(f32::MAX, f32::min);

            was_underlined |= underlined >= 0.0;
            assert!(underlined < unknown, "{name} at {}", player.now);
        }
        assert!(was_underlined, "{name}");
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
                assert!((0.0..COLUMNS as f32).contains(&glyph.column), "{name}");
                assert!((-1.0..VISIBLE_ROWS as f32).contains(&glyph.row), "{name}");
                assert!((0.0..=1.0).contains(&glyph.ink.opacity), "{name}");
            }
        }
    }
}

/// The window sleeps until this moment, so a wrong answer would freeze the picture.
#[test]
fn nothing_changes_before_the_announced_moment() {
    for name in STREAMS {
        let mut player = Player::open(name);

        while player.advance(FRAME_MS) {
            let next = player.view.next_change(player.now);
            let later = player.now + FRAME_MS;
            if next.is_none_or(|next| next > later) {
                let now = player.frame();
                assert_eq!(now, frame(&player.view, later, SEED), "{name} at {later}");
            }
        }
    }
}

#[test]
fn a_correction_moves_the_words_without_a_jump() {
    let mut player = speech(
        2000,
        &[
            (3000, 1, "Water the ferns. In the hallway", Witness::Clear),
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
            (3000, 2, "seven ferns", Witness::Clear),
            (4500, 1, "seven firs", Witness::Clear),
        ],
    );
    player.advance_to(6000);

    assert_eq!(text_of(&player.frame()), "seven ferns");
}

#[test]
fn a_repeated_text_does_not_disturb_the_reveal() {
    let text = "Water the ferns in the hallway";
    let mut once = speech(2000, &[(2800, 1, text, Witness::Clear)]);
    let mut twice = speech(
        2000,
        &[
            (2800, 1, text, Witness::Clear),
            (3050, 2, text, Witness::Clear),
        ],
    );

    once.advance_to(2800);
    twice.advance_to(2800);
    while once.now < 5000 {
        once.advance(FRAME_MS);
        twice.advance(FRAME_MS);
        assert_eq!(once.frame(), twice.frame(), "at {}", once.now);
    }
}

#[test]
fn a_sound_without_a_text_goes_after_a_while() {
    let mut player = speech(100, &[]);
    player.advance_to(9099);
    assert!(!player.frame().glyphs.is_empty());

    player.advance_to(9400);
    assert!(player.frame().glyphs.is_empty());
}

#[test]
fn the_text_of_a_later_piece_ends_the_wait_for_an_earlier_one() {
    let (sample, from, to) = (0, 0, 0);
    let (cough, words) = (SegId(1), SegId(2));
    let text = Event::TextSegment {
        seg: words,
        rev: 1,
        text: "good morning".to_owned(),
        last: true,
        witness: Witness::Clear,
    };
    let mut player = Player::over([
        event(1000, Event::Dictation { active: true }),
        event(1000, Event::SpeechStart { seg: cough, sample }),
        event(
            1100,
            Event::SpeechEnd {
                seg: cough,
                from,
                to,
            },
        ),
        event(1400, Event::SpeechStart { seg: words, sample }),
        event(
            1900,
            Event::SpeechEnd {
                seg: words,
                from,
                to,
            },
        ),
        event(2600, text),
    ]);

    player.advance_to(2599);
    assert!(player.frame().glyphs.iter().all(is_unknown));
    player.advance_to(3250);
    assert_eq!(text_of(&player.frame()), "good morning");
    assert_eq!(player.frame().glyphs[0].column, 0.0);
}

#[test]
fn noise_and_echo_fade_away() {
    for (text, witness) in [("", Witness::Clear), ("and now the weather", Witness::Echo)] {
        let mut player = speech(1000, &[(2750, 1, text, witness)]);
        player.advance_to(2749);
        assert!(!player.frame().glyphs.is_empty());

        player.advance_to(3050);
        assert!(player.frame().glyphs.is_empty(), "{text:?}");
    }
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
