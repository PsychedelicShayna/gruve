//! What each cue tells, in a few words.

use gruve_events::{Cue, State};

/// Describes a cue the way `gruve-sound learn` does.
pub fn meaning(cue: Cue) -> &'static str {
    match cue {
        Cue::Listening => "go ahead, I am listening",
        Cue::Transcribing => "recording closed, recognising it",
        Cue::Transcribed => "the text is there, cleaning it up",
        Cue::Sent => "delivered",
        Cue::Closed => "no longer listening",
        Cue::Kept => "heard and kept, but not sent",
        Cue::Working => "still busy",
        Cue::Raw => "clean-up failed, going on with the raw text",
        Cue::ErrorTranscribe => "error: could not be turned into text",
        Cue::ErrorSend => "error: did not arrive",
        Cue::ErrorAction => "error: something GRUVE was doing failed",
        Cue::ErrorEngine => "error: microphone or engine gone",
        Cue::Say(State::Received) => "order understood",
        Cue::Say(State::Progress) => "one step done, going on",
        Cue::Say(State::Yes) => "yes",
        Cue::Say(State::No) => "no",
        Cue::Say(State::Holding) => "done, I have it. What now?",
        Cue::Say(State::NeedsInput) => "I need you",
        Cue::Say(State::Unclear) => "I did not understand",
        Cue::Say(State::Declined) => "no, I will not do that",
        Cue::Say(State::Failed) => "I tried and could not",
        Cue::Say(State::Cancelled) => "stopped",
        Cue::Say(State::Complete) => "all done, nothing left",
        Cue::Attention => "call me when you are ready",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_cues_mean_the_same() {
        let mut meanings = Cue::ALL.map(meaning).to_vec();
        meanings.sort_unstable();
        meanings.dedup();
        assert_eq!(meanings.len(), Cue::ALL.len());
    }
}
