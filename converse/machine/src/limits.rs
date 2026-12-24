//! Every time limit and threshold of the conversation.

use std::time::Duration;

/// The defaults are starting values, except where a comment says why they are fixed.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Cleaning up and judging a finished utterance.
    pub check: Duration,
    /// The assistant admits a prompt. A slow answer is not a failure yet.
    pub accept: Duration,
    /// How much longer it may take after that.
    pub accept_again: Duration,
    /// From an admitted prompt to the first sign of a turn.
    pub first: Duration,
    /// The assistant's program starts.
    pub start: Duration,
    /// No sign of life during a turn.
    pub silent: Duration,
    /// The assistant's program answers when it is asked whether it still lives.
    pub probe: Duration,
    /// A fresh conversation opens.
    pub new_session: Duration,
    /// The first soft sign that work goes on.
    pub tick: Duration,
    /// Every further one.
    pub tick_again: Duration,
    /// Work counts as going on for this long after its last sign of life.
    pub active: Duration,
    /// Speech begins.
    pub first_audio: Duration,
    /// Speech continues. The voice shows progress every second.
    pub voice_stall: Duration,
    /// The assistant's provider asks for a longer wait than this: give up instead.
    pub long_retry: Duration,
    /// Exact desk steps need an order that is not older than this.
    pub order_lives: Duration,
    /// A finished worker can be given more work for this long.
    pub worker_rests: Duration,
    pub running_workers: usize,
    /// From this probability on, an order asks for spoken words.
    pub words_required: f32,
    /// Up to this probability, it does not.
    pub words_not_needed: f32,
}

impl Default for Limits {
    fn default() -> Limits {
        const MINUTE: u64 = 60;

        Limits {
            check: Duration::from_secs(4),
            accept: Duration::from_secs(5),
            accept_again: Duration::from_secs(25),
            first: Duration::from_secs(20),
            start: Duration::from_secs(60),
            silent: Duration::from_secs(90),
            probe: Duration::from_secs(5),
            new_session: Duration::from_secs(5),
            tick: Duration::from_secs(20),
            tick_again: Duration::from_secs(60),
            active: Duration::from_secs(90),
            first_audio: Duration::from_secs(5),
            voice_stall: Duration::from_secs(3),
            long_retry: Duration::from_secs(10),
            order_lives: Duration::from_secs(10 * MINUTE),
            worker_rests: Duration::from_secs(30 * MINUTE),
            running_workers: 4,
            words_required: 0.70,
            words_not_needed: 0.30,
        }
    }
}
