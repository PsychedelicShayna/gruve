//! Every time limit and threshold of the conversation.

use std::time::Duration;

/// The defaults are starting values, except where a comment says why they are fixed.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Silence after an end phrase, in case the phrase was only the middle of a sentence.
    pub end_phrase: Duration,
    /// Silence without anything else that says whether it is over.
    pub no_words: Duration,
    /// The judge ends nothing before this much silence. The same holds for commands.
    pub judge_pause: Duration,
    /// The judge is asked once more after this much silence.
    pub judge_again: Duration,
    /// Longer speech is kept and not sent.
    pub utt_long: Duration,
    /// Even longer speech is not recorded any more.
    pub utt_max: Duration,
    /// After its end, an utterance can still be continued for this long.
    pub tail: Duration,
    /// The text of one segment.
    pub segment: Duration,
    /// All text that is missing after the end.
    pub settle: Duration,
    /// The end of the last word, if the key was pressed before it. The listener cuts speech long
    /// before that, so after this time something is broken.
    pub last_word: Duration,
    /// All missing text from the local recogniser, which has the last try.
    pub settle_locally: Duration,
    /// The better text of the whole utterance, when the segments already have one.
    pub whole: Duration,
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
    /// The voice begins to speak.
    pub first_audio: Duration,
    /// The voice goes on. It tells so every second.
    pub voice_stall: Duration,
    /// What this PC played can still be heard for this long, because of buffers and echoes.
    pub sound_lingers: Duration,
    /// Samples come from the microphone in pieces, so the newest one that is known can be this old.
    pub sample_lag: Duration,
    /// Nobody can speak about something that happened less than this before. This is longer than the
    /// lag, so it also covers what is not known about the place of an event in the recording.
    pub reaction: Duration,
    /// The beginning of speech is usually noticed within this time. If it took longer, nobody knows
    /// what came before it.
    pub speech_noticed: Duration,
    /// The first soft sign that work goes on.
    pub tick: Duration,
    /// Every further one.
    pub tick_again: Duration,
    /// Work counts as going on for this long after its last sign of life.
    pub active: Duration,
    /// The assistant's provider asks for a longer wait than this: give up instead.
    pub long_retry: Duration,
    /// Exact desk steps need an order that is not older than this.
    pub order_lives: Duration,
    /// A finished worker can be given more work for this long.
    pub worker_rests: Duration,
    pub running_workers: usize,
    /// From this probability on, the words are complete.
    pub complete: f32,
    /// Texts that differ in no more than this share of their words count as judged alike.
    pub same_words: f32,
    /// From this probability on, an order asks for spoken words.
    pub words_required: f32,
    /// Up to this probability, it does not.
    pub words_not_needed: f32,
}

impl Default for Limits {
    fn default() -> Limits {
        const MINUTE: u64 = 60;

        Limits {
            end_phrase: Duration::from_millis(1200),
            no_words: Duration::from_secs(4),
            judge_pause: Duration::from_millis(1200),
            judge_again: Duration::from_secs(3),
            utt_long: Duration::from_secs(10 * MINUTE),
            utt_max: Duration::from_secs(60 * MINUTE),
            tail: Duration::from_secs(3),
            segment: Duration::from_secs(8),
            settle: Duration::from_secs(8),
            last_word: Duration::from_secs(MINUTE),
            settle_locally: Duration::from_secs(10),
            whole: Duration::from_secs(2),
            check: Duration::from_secs(4),
            accept: Duration::from_secs(5),
            accept_again: Duration::from_secs(25),
            first: Duration::from_secs(20),
            start: Duration::from_secs(60),
            silent: Duration::from_secs(90),
            probe: Duration::from_secs(5),
            new_session: Duration::from_secs(5),
            first_audio: Duration::from_secs(5),
            voice_stall: Duration::from_secs(3),
            sound_lingers: Duration::from_millis(200),
            sample_lag: Duration::from_millis(100),
            reaction: Duration::from_millis(200),
            speech_noticed: Duration::from_secs(5),
            tick: Duration::from_secs(20),
            tick_again: Duration::from_secs(60),
            active: Duration::from_secs(90),
            long_retry: Duration::from_secs(10),
            order_lives: Duration::from_secs(10 * MINUTE),
            worker_rests: Duration::from_secs(30 * MINUTE),
            running_workers: 4,
            complete: 0.99,
            same_words: 0.10,
            words_required: 0.70,
            words_not_needed: 0.30,
        }
    }
}
