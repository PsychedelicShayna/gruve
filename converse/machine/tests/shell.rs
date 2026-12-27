//! A silent shell is different from a stalled provider, even when the turn fails.

mod player;

use gruve_events::{CallId, Effect, Event, KeptWhy, Problem};
use player::Player;

fn running() -> Player {
    Player::play(
        r#"{"at":0,"event":{"type":"typed","text":"Make one entry."}}
{"at":1,"event":{"type":"judge.failed","ask":1,"problem":"timeout"}}
{"at":2,"event":{"type":"agent.up"}}
{"at":3,"event":{"type":"prompt.accepted","prompt":1}}
{"at":4,"event":{"type":"turn.started"}}
{"at":5,"event":{"type":"tool.call","call":"r","tool":{"report":{"state":"received","note":"On it."}}}}
{"at":6,"event":{"type":"shell.started","call":"a"}}"#,
    )
}

#[test]
fn a_failed_turn_after_bash_is_never_safe_to_repeat_blindly() {
    for finished in [false, true] {
        let mut p = running();
        if finished {
            p.play_event(
                7,
                None,
                Event::ShellEnded {
                    call: CallId("a".into()),
                },
            );
        }
        p.play_event(
            8,
            None,
            Event::TurnEnded {
                text: String::new(),
                error: Some(Problem::Timeout),
            },
        );
        assert_eq!(
            p.snapshot().kept[0].why,
            KeptWhy::MayHaveRun(Problem::Timeout)
        );
    }
}

#[test]
fn a_lost_turn_after_a_window_hook_may_already_have_acted() {
    let p = Player::play(
        r#"{"at":0,"event":{"type":"typed","text":"Full screen this window."}}
{"at":1,"event":{"type":"judge.failed","ask":1,"problem":"timeout"}}
{"at":2,"event":{"type":"agent.up"}}
{"at":3,"event":{"type":"window.step.offered","prompt":1}}
{"at":4,"event":{"type":"prompt.accepted","prompt":1}}
{"at":5,"event":{"type":"turn.started"}}
{"at":6,"event":{"type":"turn.ended","text":"","error":"timeout"}}"#,
    );
    assert_eq!(
        p.snapshot().kept[0].why,
        KeptWhy::MayHaveRun(Problem::Timeout)
    );
}

fn answer_probes(p: &mut Player, until: u64) -> usize {
    let mut probes = 0;
    while let Some((at, effects)) = p.fire_next(until) {
        if effects.contains(&Effect::ProbeAgent) {
            probes += 1;
            p.play_event(at + 1, Some(p.count_events()), Event::AgentAlive);
        }
    }
    probes
}

#[test]
fn a_quiet_command_can_take_minutes_but_an_orphaned_start_expires() {
    let mut p = running();
    p.play_event(
        7,
        None,
        Event::ShellStarted {
            call: CallId("b".into()),
        },
    );
    p.play_event(
        8,
        None,
        Event::ShellEnded {
            call: CallId("a".into()),
        },
    );
    assert!(answer_probes(&mut p, 610_000) >= 6);
    assert!(p.snapshot().kept.is_empty());
    answer_probes(&mut p, 2_000_000);
    assert!(matches!(p.snapshot().kept[0].why, KeptWhy::MayHaveRun(_)));
}

#[test]
fn an_unresponsive_process_is_still_stopped() {
    let mut p = running();
    while p.fire_next(100_000).is_some() {}
    assert!(!p.snapshot().kept.is_empty());
}
