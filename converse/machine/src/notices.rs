//! The plain sentences that a person reads when something went wrong.

use gruve_events::Problem;

/// What to say to send it once more.
pub(crate) const TRY_AGAIN: &str = "try again";

/// The same if the assistant has asked something since, and the words could be an answer to that.
pub(crate) const SURE_TRY_AGAIN: &str = "number one, try again";

/// A "yes" that counts for every step.
pub(crate) const SURE_YES: &str = "number one, do it";

/// What happened, in words that need no knowledge of GRUVE.
pub(crate) fn describe(problem: Problem) -> &'static str {
    match problem {
        Problem::NoMicrophone => "The microphone is gone.",
        Problem::SignIn => {
            "The model provider does not accept the sign-in, or does not know the model."
        }
        Problem::Usage => "The model provider is out of usage.",
        Problem::Network => "The network did not carry it.",
        Problem::Recognition => "The words could not be recognised.",
        Problem::Agent => "The assistant's program stopped working.",
        Problem::Action => "An action on the desktop failed.",
        Problem::Voice => "The voice failed.",
        Problem::Disk => "The disk did not take it.",
        Problem::Timeout => "The assistant did not answer in time.",
        Problem::Unknown => "Something failed, and it did not say why.",
    }
}
