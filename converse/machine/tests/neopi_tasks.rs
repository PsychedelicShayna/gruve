//! NeoPi can yield while a native agent works and resume without another voice order.
mod player;
use gruve_events::{CallId, Command, Effect, Event, Report, State, Tool};
use player::Player;

fn yielded() -> Player {
    Player::play(
        r#"{"at":0,"event":{"type":"typed","text":"Read the notes."}}
{"at":1,"event":{"type":"judge.failed","ask":1,"problem":"timeout"}}
{"at":2,"event":{"type":"agent.up"}}
{"at":3,"event":{"type":"prompt.accepted","prompt":1}}
{"at":4,"event":{"type":"turn.started"}}
{"at":5,"event":{"type":"tool.call","call":"r","tool":{"report":{"state":"received","note":"On it."}}}}
{"at":6,"event":{"type":"agent.background","pending":true}}
{"at":7,"event":{"type":"turn.ended","text":"Waiting for the helper.","error":null}}
{"at":8,"event":{"type":"prompt.done","prompt":1,"error":null,"aborted":false}}"#,
    )
}

fn finish(p: &mut Player) -> bool {
    p.play_event(20, None, Event::TurnStarted);
    let effects = p.play_event(
        21,
        None,
        Event::ToolCall {
            call: CallId("done".into()),
            tool: Tool::Report(Report {
                state: State::Complete,
                note: "Read the notes.".into(),
            }),
        },
    );
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::AnswerTool { error: false, .. }))
}

#[test]
fn an_answer_from_the_native_agent_is_not_a_new_order() {
    let mut player = yielded();
    assert!(player.snapshot().run_open);
    assert!(finish(&mut player));
    player.play_event(22, None, Event::AgentBackground { pending: false });
    player.play_event(
        23,
        None,
        Event::TurnEnded {
            text: String::new(),
            error: None,
        },
    );
    assert!(!player.snapshot().run_open);
}

#[test]
fn late_work_cannot_reopen_a_stopped_or_replaced_session() {
    for command in [Command::Stop, Command::Fresh] {
        let mut player = yielded();
        player.play_event(10, None, Event::User { command });
        player.play_event(11, None, Event::AgentBackground { pending: true });
        assert!(!finish(&mut player));
    }
}
