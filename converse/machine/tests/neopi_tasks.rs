//! NeoPi can yield while a native agent works and resume without another voice order.
mod player;
use gruve_events::{CallId, Command, Cue, Effect, Event, Problem, PromptId, Report, State, Tool};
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
fn bare_interrupt_leaves_independent_jobs_able_to_report() {
    let mut player = yielded();
    let actions = player.play_event(
        10,
        None,
        Event::User {
            command: Command::CutIn,
        },
    );
    assert!(!actions.iter().any(|e| matches!(e, Effect::StopAgent)));
    assert!(finish(&mut player));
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

fn report(player: &mut Player, at: u64, call: &str, state: State) -> Vec<Effect> {
    let report = Report {
        state,
        note: format!("{call}."),
    };
    let call = CallId(call.into());
    let tool = Tool::Report(report);
    player.play_event(at, None, Event::ToolCall { call, tool })
}

fn is_heard(effects: &[Effect], state: State) -> bool {
    let is_admitted = |it: &Effect| matches!(it, Effect::AnswerTool { error: false, .. });
    let is_played = |it: &Effect| matches!(it, Effect::Cue { cue, .. } if *cue == Cue::Say(state));
    effects.iter().any(is_admitted) && effects.iter().any(is_played)
}

fn end_turn(player: &mut Player, at: u64, pending: bool) {
    // NeoPi tells both in one frame, and the listener tells this one first.
    player.play_event(at, None, Event::AgentBackground { pending });
    let text = String::new();
    player.play_event(at, None, Event::TurnEnded { text, error: None });
}

/// Another question, answered while the helper still works.
fn ask_and_answer(player: &mut Player) {
    let text = "What time is it?".to_owned();
    let effects = player.play_event(100, None, Event::Typed { text });
    let asked = effects.iter().find_map(|effect| match effect {
        Effect::AskJudge { ask, .. } => Some(*ask),
        _ => None,
    });
    let ask = asked.expect("typed words are judged first");
    let problem = Problem::Timeout;
    let effects = player.play_event(100, None, Event::JudgeFailed { ask, problem });
    let sent = effects.iter().find_map(|effect| match effect {
        Effect::Prompt { prompt, .. } => Some(*prompt),
        _ => None,
    });
    let prompt: PromptId = sent.expect("the question goes out while the helper works");
    player.play_event(101, None, Event::PromptAccepted { prompt });
    player.play_event(102, None, Event::TurnStarted);
    assert!(is_heard(
        &report(player, 103, "answered", State::Complete),
        State::Complete
    ));
    end_turn(player, 104, true);
    let done = Event::PromptDone {
        prompt,
        error: None,
        aborted: false,
    };
    player.play_event(105, None, done);
}

#[test]
fn a_helper_is_heard_after_a_question_was_answered_meanwhile() {
    let mut player = yielded();
    ask_and_answer(&mut player);
    // Two helpers finish one after the other, and each is heard.
    for (at, call, pending) in [(200, "first", true), (300, "second", false)] {
        player.play_event(at, None, Event::TurnStarted);
        let effects = report(&mut player, at + 1, call, State::Complete);
        assert!(is_heard(&effects, State::Complete), "{call}: {effects:?}");
        end_turn(&mut player, at + 2, pending);
    }
    assert!(!player.snapshot().run_open);
}

#[test]
fn a_helper_that_outlives_a_stop_is_heard_once_a_new_turn_awaits_it() {
    let mut player = yielded();
    let command = Command::Stop;
    player.play_event(10, None, Event::User { command });
    // Until then it belongs to what was stopped.
    player.play_event(11, None, Event::TurnStarted);
    let refused = report(&mut player, 12, "stale", State::Complete);
    assert!(!is_heard(&refused, State::Complete));
    end_turn(&mut player, 13, true);

    ask_and_answer(&mut player);
    player.play_event(200, None, Event::TurnStarted);
    let effects = report(&mut player, 201, "late", State::Complete);
    assert!(is_heard(&effects, State::Complete), "{effects:?}");
}
