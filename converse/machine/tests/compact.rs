//! A compaction belongs to one request, even after a stop or timeout.
mod player;

use gruve_events::{Command, Compaction, Cue, Effect, Event, State};
use player::Player;

fn request(player: &mut Player, at: u64) -> u64 {
    let seq = player.count_events() + 1;
    let effects = player.play_event(
        at,
        None,
        Event::Typed {
            text: "Compact yourself".into(),
        },
    );
    // The player numbers input lines separately from emitted journal entries.
    assert!(
        effects.contains(&Effect::Compact {
            request: player.snapshot().seq
        }),
        "{effects:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::NewSession | Effect::Prompt { .. }))
    );
    seq
}

fn completed(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::Cue {
                cue: Cue::Say(State::Complete),
                ..
            }
        )
    })
}

fn done() -> Event {
    Event::CompactDone {
        result: Compaction::Summarised,
    }
}

#[test]
fn stop_before_launch_cannot_leave_an_rpc_behind() {
    for stopped in [true, false] {
        let mut player = Player::new();
        let effects = player.play_event(
            1,
            None,
            Event::Typed {
                text: "Compact yourself.".into(),
            },
        );
        assert!(effects.contains(&Effect::StartAgent));
        let rpc = Effect::Compact { request: 1 };
        assert!(!effects.contains(&rpc));
        if stopped {
            let stop = player.play_event(
                2,
                None,
                Event::User {
                    command: Command::Stop,
                },
            );
            assert!(stop.contains(&Effect::CancelCompact));
        }
        let ready = player.play_event(3, None, Event::AgentUp);
        assert_eq!(ready.contains(&rpc), !stopped);
        assert!(!player.play_event(4, None, Event::AgentUp).contains(&rpc));
    }
}

#[test]
fn stop_retires_an_inflight_summary_before_reusing_the_session() {
    let mut p = Player::new();
    p.play_event(1, None, Event::AgentUp);
    let old = request(&mut p, 2);
    let stopped = p.play_event(
        3,
        None,
        Event::User {
            command: Command::Stop,
        },
    );
    assert!(stopped.contains(&Effect::CancelCompact));
    let order = p.play_event(
        4,
        None,
        Event::Typed {
            text: "Explain".into(),
        },
    );
    assert!(order.contains(&Effect::StartAgent));
    assert!(
        !order
            .iter()
            .any(|e| matches!(e, Effect::Prompt { .. } | Effect::NewSession))
    );
    assert!(!completed(&p.play_event(5, Some(old), done())));
    let ready = p.play_event(6, None, Event::AgentUp);
    assert_eq!(
        ready
            .iter()
            .filter(|e| matches!(e, Effect::Prompt { .. }))
            .count(),
        1
    );
}

#[test]
fn old_success_cannot_complete_a_new_request() {
    let mut player = Player::new();
    player.play_event(1, None, Event::AgentUp);
    let old = request(&mut player, 2);
    player.play_event(
        3,
        None,
        Event::User {
            command: Command::Stop,
        },
    );
    player.play_event(4, None, Event::AgentUp);
    let new = request(&mut player, 4);
    assert!(!completed(&player.play_event(5, Some(old), done())));
    assert!(completed(&player.play_event(6, Some(new), done())));
    assert!(!completed(&player.play_event(7, Some(new), done())));
}

#[test]
fn a_lost_answer_has_a_limit_and_never_reports_success() {
    let mut player = Player::new();
    player.play_event(1, None, Event::AgentUp);
    let request = request(&mut player, 2);
    let mut timed_out = false;
    while let Some((_, effects)) = player.fire_next(181_000) {
        timed_out |= effects.iter().any(|e| {
            matches!(
                e,
                Effect::Cue {
                    cue: Cue::Say(State::Failed),
                    ..
                }
            )
        });
    }
    assert!(timed_out);
    assert!(!completed(&player.play_event(
        182_000,
        Some(request),
        done()
    )));
}

#[test]
fn a_new_order_waits_until_the_summary_is_complete() {
    let mut player = Player::new();
    player.play_event(1, None, Event::AgentUp);
    let request = request(&mut player, 2);
    let order = player.play_event(
        3,
        None,
        Event::Typed {
            text: "Explain".into(),
        },
    );
    let prompt = |e: &Effect| matches!(e, Effect::Prompt { .. });
    assert!(!order.iter().any(prompt));
    let released = player.play_event(5, Some(request), done());
    assert!(released.iter().any(prompt), "{released:?}");
}
