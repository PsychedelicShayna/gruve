//! Names what went wrong with a request to the model, in terms a person can act on.

use gruve_events::Problem;
use serde_json::Value;

/// NeoPi writes this when it already knows that the provider would refuse.
const BLOCKED_BEFORE_SENDING: &str = "Usage preflight blocked:";

/// Providers have no common code for a used-up quota. These are the words they use.
const USAGE_HINTS: [&str; 9] = [
    "usage limit",
    "usage_limit",
    "quota",
    "credits",
    "billing",
    "insufficient balance",
    "prepaid balance",
    "spend limit",
    "spending cap",
];

/// The bit of a failed message's `errorId` that says that the same request may succeed later.
/// NeoPi's documentation does not explain the number; this is `Flag.Transient` in its
/// `packages/ai/src/error/flags.ts`. A test with the real program notices if it moves.
const TRANSIENT: i64 = 0x2_0000;

/// Whether the provider refuses because the person's quota is used up. `status` is the HTTP
/// status, which a retry does not tell.
pub fn is_usage_problem(status: Option<u64>, message: &str) -> bool {
    let words = message.to_lowercase();
    let has_hint = USAGE_HINTS.iter().any(|hint| words.contains(hint));

    match status {
        _ if message.starts_with(BLOCKED_BEFORE_SENDING) => true,
        Some(402) => true,
        Some(403 | 429) | None => has_hint,
        Some(_) => false,
    }
}

/// `is_transient` is NeoPi's own judgement that the same request may succeed later.
pub fn name_problem(status: Option<u64>, message: &str, is_transient: bool) -> Problem {
    if is_usage_problem(status, message) {
        return Problem::Usage;
    }

    match status {
        Some(401 | 403) => Problem::SignIn,
        None if message.contains("/login") => Problem::SignIn,
        Some(408 | 429 | 500..) => Problem::Network,
        _ if is_transient => Problem::Network,
        _ => Problem::Agent,
    }
}

/// The error of an assistant message, if it failed. It has to agree with the `prompt_result` that
/// follows.
pub fn name_message_problem(message: &Value) -> Option<Problem> {
    if message["stopReason"] != "error" {
        return None;
    }

    Some(name_problem(
        message["errorStatus"].as_u64(),
        message["errorMessage"].as_str().unwrap_or_default(),
        // It is a signed number, and its highest bit can be set.
        message["errorId"].as_i64().unwrap_or_default() & TRANSIENT != 0,
    ))
}

/// The error of a `prompt_result`.
pub fn name_prompt_problem(error: &Value) -> Problem {
    if error["code"] == "cost_cap" {
        return Problem::Usage;
    }

    name_problem(
        error["httpStatus"].as_u64(),
        error["message"].as_str().unwrap_or_default(),
        error["retryable"] == true,
    )
}
