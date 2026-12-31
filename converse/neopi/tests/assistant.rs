//! What the assistant reports, and what it sends, against a scripted NeoPi.

mod common;

use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use common::{assistant, hear_all, neopi};
use gruve_events::{CallId, Event, Problem, PromptId, Report, State, Tool};
use gruve_neopi::{Assistant, Conversation, Delivery, Heard};
use serde_json::{Value, json};
use tokio::time::sleep;

const FIRST: PromptId = PromptId(7);
/// The number of the event that asked.
const CAUSE: u64 = 41;

fn done(prompt: PromptId, error: Option<Problem>, aborted: bool) -> Event {
    Event::PromptDone {
        prompt,
        error,
        aborted,
    }
}

fn heard(event: Event, cause: Option<u64>) -> Heard {
    Heard { event, cause }
}

fn accepted(id: &str) -> Value {
    json!({"id": id, "type": "response", "command": "prompt", "success": true, "data": {"userEntryId": "3f9a1c07"}})
}

fn result(id: &str, status: &str) -> Value {
    json!({"type": "prompt_result", "id": id, "agentInvoked": true, "status": status, "sessionSettled": true})
}

fn message(text: &str) -> Value {
    json!({"type": "message_end", "message": {
        "role": "assistant", "stopReason": "stop",
        "content": [{"type": "thinking", "thinking": "Hm."}, {"type": "text", "text": text}],
    }})
}

fn report_call(id: &str, call: &str, arguments: Value) -> Value {
    json!({
        "type": "host_tool_call", "id": id, "toolCallId": call,
        "toolName": "report", "arguments": arguments,
    })
}

fn agent_end(yielded: bool) -> Value {
    json!({"type": "agent_end", "messages": [], "isTerminal": yielded, "yielded": yielded})
}

fn ended(text: &str, error: Option<Problem>) -> Event {
    Event::TurnEnded {
        text: text.to_owned(),
        error,
    }
}

#[tokio::test(start_paused = true)]
async fn it_hands_over_the_tools_and_asks_for_short_updates() {
    let (neopi, mut script) = neopi();
    let (assistant, (tools, filter)) =
        tokio::join!(Assistant::start(neopi, None, CAUSE), script.greet());
    let up = heard(Event::AgentUp, Some(CAUSE));
    assert_eq!(assistant.unwrap().next().await, Some(up));

    let tools = tools["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| &tool["name"]).collect();
    assert_eq!(names, ["report", "speak", "delegate"]);
    assert!(tools.iter().all(|tool| tool["loadMode"] == "essential"));
    assert_eq!(filter["messageUpdates"], "delta");
}

#[tokio::test(start_paused = true)]
async fn a_refused_greeting_is_an_error() {
    let (neopi, mut script) = neopi();
    let refuse = async {
        script.say(json!({"type": "ready"})).await;
        script.hear().await;
        script
            .say(json!({"id": "negotiate_protocol", "type": "response", "success": false, "error": "Unsupported"}))
            .await;
    };
    let (assistant, ()) = tokio::join!(Assistant::start(neopi, None, CAUSE), refuse);
    let why = assistant.err().unwrap().to_string();
    assert_eq!(why, r#"NeoPi refused "negotiate_protocol": "Unsupported""#);
}

#[tokio::test(start_paused = true)]
async fn a_neopi_that_cannot_withdraw_prompts_is_refused() {
    let (neopi, mut script) = neopi();
    let greet = async {
        script.say(json!({"type": "ready"})).await;
        script.grant("negotiate_protocol", json!({})).await;
        let tools = script.grant("set_host_tools", json!({})).await;
        let mut state = json!({"dumpTools": tools["tools"]});
        state["dumpTools"]
            .as_array_mut()
            .unwrap()
            .extend([json!({"name":"bash"}), json!({"name":"read"})]);
        script.grant("get_state", state).await;
        script.grant("set_event_filter", json!({})).await;
    };
    let (assistant, ()) = tokio::join!(Assistant::start(neopi, None, CAUSE), greet);
    let why = assistant.err().unwrap().to_string();
    assert_eq!(
        why,
        "this NeoPi is too old: it has no abort_and_restore_queue"
    );
}

#[tokio::test(start_paused = true)]
async fn an_assistant_with_other_tools_is_refused() {
    let names =
        |names: &[&str]| -> Value { names.iter().map(|name| json!({"name": name})).collect() };
    let cases = [
        (
            json!({"dumpTools": names(&["report", "speak", "delegate", "bash", "read", "report_issue"])}),
            r#"the assistant should have the tools {"bash", "delegate", "read", "report", "speak"}, but NeoPi gives it {"bash", "delegate", "read", "report", "report_issue", "speak"}"#,
        ),
        (
            json!({"dumpTools": names(&["report", "speak", "delegate"])}),
            r#"the assistant should have the tools {"bash", "delegate", "read", "report", "speak"}, but NeoPi gives it {"delegate", "report", "speak"}"#,
        ),
        (
            json!({}),
            "this NeoPi does not say which tools the assistant has",
        ),
    ];
    for (state, expected) in cases {
        let (neopi, mut script) = neopi();
        let greet = async {
            script.take_tools().await;
            script.grant("get_state", state).await;
        };
        let (assistant, ()) = tokio::join!(Assistant::start(neopi, None, CAUSE), greet);
        assert_eq!(assistant.err().unwrap().to_string(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn an_explicit_interrupt_aborts_and_replaces_in_one_request() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt(FIRST, "Take this one.", Delivery::AbortAndPrompt, CAUSE)
        .await
        .unwrap();
    assert_eq!(
        script.hear().await,
        json!({
            "id": "prompt-7-41", "type": "abort_and_prompt", "message": "Take this one."
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_requested_corner_is_attached_only_to_the_matching_prompt() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt_with_image(
            FIRST,
            "What is here?",
            Delivery::Interrupt,
            CAUSE,
            Some(&[0xff, 0xd8, 0xff]),
        )
        .await
        .unwrap();
    assert_eq!(
        script.hear().await,
        json!({
            "id": "prompt-7-41", "type": "prompt", "message": "What is here?",
            "streamingBehavior": "steer",
            "images": [{"type":"image", "mimeType":"image/jpeg", "data":"/9j/"}]
        })
    );
    assistant
        .prompt(PromptId(8), "Next order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();
    assert!(script.hear().await.get("images").is_none());
}

#[tokio::test(start_paused = true)]
async fn an_order_interrupts_and_news_waits() {
    let (mut assistant, mut script) = assistant(None).await;

    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();
    let order = json!({"id": "prompt-7-41", "type": "prompt", "message": "An order.", "streamingBehavior": "steer"});
    assert_eq!(script.hear().await, order);

    assistant
        .prompt(PromptId(8), "News.", Delivery::AfterTurn, CAUSE)
        .await
        .unwrap();
    assert_eq!(script.hear().await["streamingBehavior"], "followUp");
}

#[tokio::test(start_paused = true)]
async fn a_turn_runs_from_its_start_to_its_result() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();

    script.say(accepted("prompt-7-41")).await;
    script.say(json!({"type": "agent_start"})).await;
    script.say(message("Looking.")).await;
    script
        .say(json!({"type": "message_end", "message": {
            "role": "toolResult", "content": [{"type": "text", "text": "Noted."}],
        }}))
        .await;
    script.say(message("Reported complete.")).await;
    script.say(agent_end(true)).await;
    script.say(result("prompt-7-41", "completed")).await;

    let expected = [
        Event::PromptAccepted { prompt: FIRST },
        Event::TurnStarted,
        ended("Reported complete.", None),
        done(FIRST, None, false),
    ];
    assert_eq!(hear_all(&mut assistant).await, expected);
}

#[tokio::test(start_paused = true)]
async fn a_turn_without_a_report_still_brings_its_text() {
    // The machine asks for the missing report; what it needs for that is here.
    let (mut assistant, mut script) = assistant(None).await;
    script.say(json!({"type": "agent_start"})).await;
    script.say(message("I found it.")).await;
    script.say(agent_end(true)).await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [Event::TurnStarted, ended("I found it.", None)]
    );
}

fn agent_end_awaiting_work() -> Value {
    let mut frame = agent_end(true);
    frame["awaitingAsyncWork"] = json!(true);
    frame
}

/// Stopping a paused run ends without a frame while its jobs may still wake it, and a new session
/// closes the run without one. So nothing between two turns says that GRUVE has to hear it again.
#[tokio::test(start_paused = true)]
async fn every_turn_that_awaits_work_says_so() {
    let (mut assistant, mut script) = assistant(None).await;
    for _ in 0..2 {
        script.say(json!({"type": "agent_start"})).await;
        script.say(agent_end_awaiting_work()).await;
        let expected = [
            Event::TurnStarted,
            Event::AgentBackground { pending: true },
            ended("", None),
        ];
        assert_eq!(hear_all(&mut assistant).await, expected);
    }

    // The work was cancelled, so the run ends without another turn.
    script.say(agent_end(true)).await;
    script.say(json!({"type": "session_settled"})).await;
    let expected = [Event::AgentBackground { pending: false }];
    assert_eq!(hear_all(&mut assistant).await, expected);
}

#[tokio::test(start_paused = true)]
async fn a_refused_prompt_is_reported_once() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();

    let error = "No API key found for example.\n\nUse /login, set an API key environment variable";
    script
        .say(json!({
            "id": "prompt-7-41", "type": "response", "command": "prompt",
            "success": false, "error": error,
        }))
        .await;
    // NeoPi reports an early failure in up to three ways.
    script.say(result("prompt-7-41", "error")).await;
    script.say(accepted("prompt-7-41")).await;

    let expected = [Event::PromptRefused {
        prompt: FIRST,
        problem: Problem::SignIn,
    }];
    assert_eq!(hear_all(&mut assistant).await, expected);
}

#[tokio::test(start_paused = true)]
async fn an_error_after_acceptance_ends_the_prompt_with_its_reason() {
    let cases = [
        (
            json!({"message": "Payment required", "httpStatus": 402, "retryable": false}),
            Problem::Usage,
        ),
        (
            json!({"message": "You have hit your usage limit", "httpStatus": 429, "retryable": false}),
            Problem::Usage,
        ),
        (
            json!({"message": "Usage preflight blocked: 5h window for x.", "retryable": false}),
            Problem::Usage,
        ),
        (
            json!({"message": "Cost cap", "code": "cost_cap", "retryable": false}),
            Problem::Usage,
        ),
        (
            json!({"message": "Too many requests", "httpStatus": 429, "retryable": true}),
            Problem::Network,
        ),
        (
            json!({"message": "Overloaded", "httpStatus": 529, "retryable": true}),
            Problem::Network,
        ),
        (
            json!({"message": "Unable to connect", "retryable": true}),
            Problem::Network,
        ),
        (
            json!({"message": "Invalid token", "httpStatus": 401, "retryable": false}),
            Problem::SignIn,
        ),
        (
            json!({"message": "Your monthly spend limit has been reached", "httpStatus": 403, "retryable": false}),
            Problem::Usage,
        ),
        (
            json!({"message": "Bad request", "httpStatus": 400, "retryable": false}),
            Problem::Agent,
        ),
    ];
    for (error, problem) in cases {
        let (mut assistant, mut script) = assistant(None).await;
        assistant
            .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
            .await
            .unwrap();
        script.say(accepted("prompt-7-41")).await;
        // The older form comes first and says less.
        script
            .say(json!({
                "id": "prompt-7-41", "type": "response", "command": "prompt",
                "success": false, "error": "failed",
            }))
            .await;
        let mut failure = result("prompt-7-41", "error");
        failure["error"] = error.clone();
        script.say(failure).await;

        let expected = [
            Event::PromptAccepted { prompt: FIRST },
            done(FIRST, Some(problem), false),
        ];
        assert_eq!(hear_all(&mut assistant).await, expected, "{error}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stopped_prompt_is_aborted_and_not_failed() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();
    script.hear().await;
    script.say(accepted("prompt-7-41")).await;

    assistant.stop().await.unwrap();
    assert_eq!(script.hear().await["type"], "abort_and_restore_queue");
    script.say(result("prompt-7-41", "aborted")).await;

    let expected = [
        Event::PromptAccepted { prompt: FIRST },
        done(FIRST, None, true),
    ];
    assert_eq!(hear_all(&mut assistant).await, expected);
}

#[tokio::test(start_paused = true)]
async fn a_report_is_seen_before_it_is_called() {
    let (mut assistant, mut script) = assistant(None).await;
    let arguments = json!({"state": "received", "note": "Looking for the article."});
    script.say(json!({
        "type": "message_update", "messageId": "msg-1", "message": {"role": "assistant"},
        "assistantMessageEvent": {"type": "toolcall_end", "contentIndex": 0,
            "toolCall": {"type": "toolCall", "id": "toolu_1", "name": "report", "arguments": arguments}},
    })).await;
    script.say(report_call("55", "toolu_1", arguments)).await;
    script.say(report_call("56", "toolu_2", json!({}))).await;

    let call = CallId("toolu_1".to_owned());
    let report = Report {
        state: State::Received,
        note: "Looking for the article.".to_owned(),
    };
    let events = hear_all(&mut assistant).await;
    assert_eq!(
        events[0],
        Event::ReportSeen {
            call: call.clone(),
            report: report.clone()
        }
    );
    assert_eq!(
        events[1],
        Event::ToolCall {
            call: call.clone(),
            tool: Tool::Report(report)
        }
    );
    assert!(matches!(
        &events[2],
        Event::ToolCall {
            tool: Tool::Invalid { .. },
            ..
        }
    ));

    // The answer goes to the name that NeoPi gave the call, which is another one.
    assistant.answer(&call, "Noted.", false).await.unwrap();
    let answer = script.hear().await;
    assert_eq!(
        (&answer["type"], &answer["id"]),
        (&json!("host_tool_result"), &json!("55"))
    );
    assert_eq!(answer["result"]["content"][0]["text"], "Noted.");
    assert_eq!(answer["isError"], false);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_call_gets_no_answer() {
    let (mut assistant, mut script) = assistant(None).await;
    script.say(report_call("55", "toolu_1", json!({}))).await;
    script
        .say(json!({"type": "host_tool_cancel", "id": "57", "targetId": "55"}))
        .await;
    hear_all(&mut assistant).await;

    assistant
        .answer(&CallId("toolu_1".to_owned()), "Noted.", false)
        .await
        .unwrap();
    assistant.probe(CAUSE).await.unwrap();
    assert_eq!(script.hear().await["type"], "get_state");
}

#[tokio::test(start_paused = true)]
async fn a_retry_goes_on_with_the_same_turn() {
    let (mut assistant, mut script) = assistant(None).await;
    let failure = |why: &str, status: u64| {
        json!({"type": "message_end", "message": {
            "role": "assistant", "content": [], "stopReason": "error", "errorMessage": why, "errorStatus": status,
        }})
    };
    let retry = |delay: f64, why: &str| {
        json!({
            "type": "auto_retry_start", "attempt": 1, "maxAttempts": 3,
            "delayMs": delay, "errorMessage": why,
        })
    };
    let failures = [
        // The machine gives up above ten seconds, so a fraction more must not get lost.
        (
            failure("Overloaded", 529),
            retry(10_000.2, "Overloaded"),
            10_001,
            false,
        ),
        (
            failure("You have hit your usage limit", 429),
            retry(3_600_000.0, "You have hit your usage limit"),
            3_600_000,
            true,
        ),
        // Only the status tells the reason.
        (
            failure("Payment required", 402),
            retry(2000.0, "Payment required"),
            2000,
            true,
        ),
        // Here the words mislead, and the status tells the reason.
        (
            failure("The billing service is overloaded", 500),
            retry(2000.0, "The billing service is overloaded"),
            2000,
            false,
        ),
        // Another account goes on at once.
        (
            failure("Payment required", 402),
            retry(0.0, "Payment required"),
            0,
            false,
        ),
    ];

    script.say(json!({"type": "agent_start"})).await;
    let mut expected = vec![Event::TurnStarted];
    for (failure, retry, delay_ms, usage) in failures {
        script.say(failure).await;
        script.say(agent_end(false)).await;
        script.say(retry).await;
        script.say(json!({"type": "agent_start"})).await;
        expected.push(Event::AgentRetry { delay_ms, usage });
    }
    script.say(message("Done.")).await;
    script.say(agent_end(true)).await;
    expected.push(ended("Done.", None));
    assert_eq!(hear_all(&mut assistant).await, expected);

    assistant.abort_retry().await.unwrap();
    assert_eq!(script.hear().await["type"], "abort_retry");
}

/// The turn ends before the prompt's result arrives, so its message has to tell the problem. The
/// numbers are what NeoPi 19.0.0 sent, except for the negative one, which its source allows.
#[tokio::test(start_paused = true)]
async fn a_failed_turn_says_why() {
    let cases = [
        // A lost connection has no status. Only NeoPi's own judgement tells what it is.
        ("ECONNRESET", None, 135_168, Problem::Network),
        ("Too large: timeout", None, -2_147_348_480, Problem::Network),
        ("JSON Parse error", None, 0, Problem::Agent),
        ("Unknown parameter", Some(400), 400, Problem::Agent),
        ("Payment required", Some(402), 528_384, Problem::Usage),
        ("Invalid API key", Some(401), 16_781_312, Problem::SignIn),
    ];
    for (why, status, id, problem) in cases {
        let (mut assistant, mut script) = assistant(None).await;
        script.say(json!({"type": "agent_start"})).await;
        script
            .say(json!({"type": "message_end", "message": {
                "role": "assistant", "content": [], "stopReason": "error",
                "errorMessage": why, "errorStatus": status, "errorId": id,
            }}))
            .await;
        script.say(agent_end(true)).await;
        assert_eq!(
            hear_all(&mut assistant).await,
            [Event::TurnStarted, ended("", Some(problem))],
            "{why}"
        );
    }
}

/// When a connection to a gateway fails, NeoPi 19.0.0 sends the message before it has judged it.
#[tokio::test(start_paused = true)]
async fn a_failure_can_be_judged_at_the_end_of_the_turn() {
    let (mut assistant, mut script) = assistant(None).await;
    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, CAUSE)
        .await
        .unwrap();
    script.say(accepted("prompt-7-41")).await;

    let mut message = json!({
        "role": "assistant", "content": [{"type": "text", "text": "The key is 1234."}],
        "stopReason": "error", "errorMessage": "Unable to connect.",
    });
    script.say(json!({"type": "agent_start"})).await;
    script
        .say(json!({"type": "message_end", "message": message}))
        .await;

    // Here a secret is still hidden.
    message["content"][0]["text"] = json!("The key is $$K$$.");
    message["errorId"] = json!(135_168);
    let mut end = agent_end(true);
    end["messages"] = json!([message, {"role": "toolResult"}]);
    script.say(end).await;
    let mut result = result("prompt-7-41", "error");
    result["error"] = json!({"message": "Unable to connect.", "retryable": true});
    script.say(result).await;

    let expected = [
        Event::PromptAccepted { prompt: FIRST },
        Event::TurnStarted,
        ended("The key is 1234.", Some(Problem::Network)),
        done(FIRST, Some(Problem::Network), false),
    ];
    assert_eq!(hear_all(&mut assistant).await, expected);
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_reaches_the_cost_cap_fails_for_usage() {
    for (level, error) in [("error", Some(Problem::Usage)), ("warning", None)] {
        let (mut assistant, mut script) = assistant(None).await;
        script.say(json!({"type": "agent_start"})).await;
        script
            .say(json!({
                "type": "notice", "level": level, "message": "Cost cap", "source": "cost-gate",
            }))
            .await;
        // NeoPi ends such a turn as if somebody had stopped it.
        script
            .say(json!({"type": "message_end", "message": {
                "role": "assistant", "content": [], "stopReason": "aborted",
            }}))
            .await;
        script.say(agent_end(true)).await;
        assert_eq!(
            hear_all(&mut assistant).await,
            [Event::TurnStarted, ended("", error)]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_session_is_done_once_its_file_is_noted() {
    let folder = tempfile::tempdir().unwrap();
    let conversation = Conversation::in_folder(folder.path()).unwrap();
    let (mut assistant, mut script) = assistant(Some(conversation.clone())).await;
    let second = folder.path().join("second.jsonl");
    std::fs::write(&second, "").unwrap();

    // A turn that the change of session cuts off.
    script.say(json!({"type": "agent_start"})).await;
    assistant.new_session(CAUSE).await.unwrap();
    script
        .grant("new_session", json!({"cancelled": false}))
        .await;
    assert_eq!(hear_all(&mut assistant).await, [Event::TurnStarted]);

    script
        .grant("get_state", json!({"sessionFile": second}))
        .await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [ended("", None), Event::NewSessionDone { ok: true }]
    );
    assert_eq!(conversation.find_current().unwrap(), Some(second.clone()));

    assistant.new_session(CAUSE).await.unwrap();
    script
        .grant("new_session", json!({"cancelled": true}))
        .await;
    script
        .grant("get_state", json!({"sessionFile": "/nowhere/third.jsonl"}))
        .await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [Event::NewSessionDone { ok: false }]
    );
    assert_eq!(conversation.find_current().unwrap(), Some(second));
}

#[tokio::test(start_paused = true)]
async fn an_older_session_is_opened_in_place_of_an_empty_one() {
    let folder = tempfile::tempdir().unwrap();
    let conversation = Conversation::in_folder(folder.path()).unwrap();
    let (mut assistant, mut script) = assistant(Some(conversation.clone())).await;
    let older = folder.path().join("older.jsonl");
    std::fs::write(&older, "").unwrap();

    conversation.open_next(Some(&older)).unwrap();
    assistant.new_session(CAUSE).await.unwrap();
    let command = script
        .grant("switch_session", json!({"cancelled": false}))
        .await;
    assert_eq!(command["sessionPath"], json!(older));
    // The scripted NeoPi names no model, so none is forced on the older session.
    assert_eq!(command.get("modelId"), None);
    script
        .grant("get_state", json!({"sessionFile": older}))
        .await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [Event::NewSessionDone { ok: true }]
    );
    assert_eq!(conversation.find_current().unwrap(), Some(older.clone()));
    assert_eq!(conversation.find_next(), None);

    // The wish is for one change only. The next one opens an empty session again.
    assistant.new_session(CAUSE).await.unwrap();
    script
        .grant("new_session", json!({"cancelled": true}))
        .await;
    script
        .grant("get_state", json!({"sessionFile": older}))
        .await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [Event::NewSessionDone { ok: false }]
    );
}

#[tokio::test(start_paused = true)]
async fn a_session_that_another_neopi_holds_leaves_the_conversation_as_it_was() {
    let folder = tempfile::tempdir().unwrap();
    let conversation = Conversation::in_folder(folder.path()).unwrap();
    let (mut assistant, mut script) = assistant(Some(conversation.clone())).await;
    let before = conversation.find_noted();
    let older = folder.path().join("older.jsonl");
    std::fs::write(&older, "").unwrap();

    conversation.open_next(Some(&older)).unwrap();
    assistant.new_session(CAUSE).await.unwrap();
    let command = script.hear().await;
    assert_eq!(command["type"], "switch_session");
    script
        .say(json!({
            "id": command["id"], "type": "response", "command": "switch_session",
            "success": false, "error": "Session is in use.", "code": "session_in_use",
        }))
        .await;
    script
        .grant("get_state", json!({"sessionFile": "/nowhere/first.jsonl"}))
        .await;

    let events = hear_all(&mut assistant).await;
    let [
        Event::Notice { text, .. },
        Event::NewSessionDone { ok: true },
    ] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert!(text.contains("open in another NeoPi"), "{text}");
    assert_eq!(conversation.find_noted(), before);
    assert_eq!(conversation.find_next(), None);

    // A file that is gone is no wish: NeoPi would begin an empty session under its name.
    conversation
        .open_next(Some(&folder.path().join("gone.jsonl")))
        .unwrap();
    assert_eq!(conversation.find_next(), None);
}

#[tokio::test(start_paused = true)]
async fn only_bash_execution_is_work_and_its_contents_stay_private() {
    let (mut assistant, mut script) = assistant(None).await;
    for tool in ["read", "report", "bash"] {
        for kind in ["tool_execution_start", "tool_execution_end"] {
            script
                .say(json!({"type": kind, "toolName": tool, "toolCallId": "abc",
                               "args": {"command": "private"}, "result": "private"}))
                .await;
        }
    }
    let call = CallId("abc".to_owned());
    assert_eq!(
        hear_all(&mut assistant).await,
        [
            Event::ShellStarted { call: call.clone() },
            Event::ShellEnded { call }
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn signs_of_life_come_at_most_once_a_second() {
    let (mut assistant, mut script) = assistant(None).await;
    let mut signs = 0;
    for _ in 0..30 {
        script.say(json!({"type": "tool_execution_start"})).await;
        while let Ok(event) = tokio::time::timeout(Duration::from_millis(1), assistant.next()).await
        {
            assert_eq!(event.unwrap(), heard(Event::AgentAlive, None));
            signs += 1;
        }
        sleep(Duration::from_millis(99)).await;
    }
    assert_eq!(signs, 3);
}

#[tokio::test(start_paused = true)]
async fn an_answer_names_the_event_that_asked() {
    let (mut assistant, mut script) = assistant(None).await;

    assistant
        .prompt(FIRST, "An order.", Delivery::Interrupt, 40)
        .await
        .unwrap();
    script.say(accepted("prompt-7-40")).await;
    script.say(json!({"type": "agent_start"})).await;
    let alive = heard(Event::AgentAlive, None);
    assert_eq!(assistant.next().await, Some(alive));
    let taken = heard(Event::PromptAccepted { prompt: FIRST }, Some(40));
    assert_eq!(assistant.next().await, Some(taken));
    assert_eq!(
        assistant.next().await,
        Some(heard(Event::TurnStarted, None))
    );
    script.hear().await;

    // No second has passed, and yet the answer to a probe is not left out.
    assistant.probe(CAUSE).await.unwrap();
    script.grant("get_state", json!({})).await;
    assert_eq!(
        assistant.next().await,
        Some(heard(Event::AgentAlive, Some(CAUSE)))
    );
}

/// The lines in which NeoPi sends an object that is too large for one.
fn in_chunks(frame: &Value, count: usize) -> Vec<Value> {
    let bytes = frame.to_string().into_bytes();
    let chunks = bytes.chunks(bytes.len().div_ceil(count));
    chunks
        .enumerate()
        .map(|(index, chunk)| {
            json!({
                "type": "rpc_chunk", "chunkId": "rpc-1", "index": index, "count": count,
                "byteLength": bytes.len(), "data": BASE64_STANDARD.encode(chunk),
            })
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_large_message_is_put_together() {
    let (mut assistant, mut script) = assistant(None).await;
    // Two bytes per letter, and an odd offset, so that a chunk ends inside one.
    let text = "é".repeat(700_000);
    script.say(json!({"type": "agent_start"})).await;
    for chunk in in_chunks(&message(&text), 6) {
        script.say(chunk).await;
        script
            .say_line("a library that writes where it should not")
            .await;
        script.say_line("42").await;
        script.say_bytes(b"\xff\xfe\n").await;
    }
    script.say(agent_end(true)).await;
    assert_eq!(
        hear_all(&mut assistant).await,
        [Event::TurnStarted, ended(&text, None)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_message_that_arrives_in_parts_is_whole() {
    let (mut assistant, mut script) = assistant(None).await;
    let line = format!("{}\n", json!({"type": "agent_start"}));
    let (first, second) = line.as_bytes().split_at(9);

    // The first read is given up in the middle of the line.
    script.say_bytes(first).await;
    assert_eq!(hear_all(&mut assistant).await, []);
    script.say_bytes(second).await;
    assert_eq!(hear_all(&mut assistant).await, [Event::TurnStarted]);
}

#[tokio::test(start_paused = true)]
async fn a_broken_run_of_chunks_ends_the_assistant() {
    let whole = in_chunks(&message("Hello."), 3);
    let changed = |index: usize, field: &str, value: Value| {
        let mut chunks = whole.clone();
        chunks[index][field] = value;
        chunks
    };
    let nameless = whole.iter().cloned().map(|mut chunk| {
        chunk["chunkId"] = json!("");
        chunk
    });
    let cases = [
        nameless.collect(),
        in_chunks(&message("Hello."), 1),
        vec![whole[0].clone(), whole[2].clone()],
        vec![whole[1].clone()],
        vec![whole[0].clone(), agent_end(true)],
        changed(1, "chunkId", json!("rpc-2")),
        changed(0, "chunkId", json!(null)),
        changed(0, "count", json!(0)),
        changed(1, "data", json!("?")),
        changed(0, "byteLength", json!(1_u64 << 40)),
    ];
    for frames in cases {
        let (mut assistant, mut script) = assistant(None).await;
        for frame in frames {
            script.say(frame).await;
        }
        let down = Event::AgentDown {
            problem: Problem::Agent,
        };
        assert_eq!(hear_all(&mut assistant).await, [down]);
    }
}

#[tokio::test(start_paused = true)]
async fn its_end_is_reported_once() {
    let (mut assistant, script) = assistant(None).await;
    script.end().await;
    let down = Event::AgentDown {
        problem: Problem::Agent,
    };
    assert_eq!(assistant.next().await, Some(heard(down, None)));
    assert_eq!(assistant.next().await, None);
    assert_eq!(assistant.why_it_ended(), Some("the output ended"));
}
