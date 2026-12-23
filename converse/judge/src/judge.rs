//! The questions, and what comes back for each.

use std::fmt;

use gruve_events::{AskId, Event, Problem};
use serde_json::value::RawValue;

use crate::service::Connection;
use crate::{DeskStep, Heard, Service};

const ABOUT_UTTERANCE: &str = include_str!("../questions/utterance.json");
const ABOUT_DESK_STEP: &str = include_str!("../questions/desk-step.json");
const AT_START_UP: &str = include_str!("../questions/start-up.json");

fn read_questions(text: &'static str) -> &'static RawValue {
    serde_json::from_str(text).expect("the questions are valid JSON")
}

/// A bounded preview around one dictation boundary. The recorder already
/// knows whether audio overlaps. No proposal means no change is available.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Dictation {
    pub earlier: String,
    pub later: String,
    pub current: String,
    pub proposed_join: Option<String>,
    pub proposed_correction: Option<String>,
}

/// A decision model that has shown that it answers in degrees.
pub struct Judge {
    connection: Connection,
}

impl Judge {
    /// Opens the connection and checks the model with a single question that has no knowable
    /// answer. A decision model says about 0.5. A chat model that only picks yes or no has to
    /// answer 0 or 1, and no threshold would mean anything for it.
    ///
    /// Without a network this fails, and can be tried again.
    pub async fn start(service: Service) -> Result<Self, Unusable> {
        let connection = Connection::new(service).map_err(Unusable::NoAnswer)?;
        let [coin] = connection
            .ask(&"", read_questions(AT_START_UP), ["coin"])
            .await
            .map_err(Unusable::NoAnswer)?;

        if coin == 0.0 || coin == 1.0 {
            return Err(Unusable::OnlyYesOrNo);
        }

        Ok(Self { connection })
    }

    /// Returns `judge.answer` or `judge.failed`. To withdraw the question, for example because
    /// more was said, drop the future.
    pub async fn ask(&self, ask: AskId, heard: &Heard) -> Event {
        let names = ["complete", "for_us", "needs_speech"];
        let answer = self
            .connection
            .ask(heard, read_questions(ABOUT_UTTERANCE), names)
            .await;

        match answer {
            Ok([complete, for_us, needs_speech]) => Event::JudgeAnswer {
                ask,
                complete: complete as f32,
                for_us: for_us as f32,
                needs_speech: needs_speech as f32,
            },
            Err(problem) => Event::JudgeFailed { ask, problem },
        }
    }

    /// Probabilities of a better join, a change of meaning, and a better
    /// earlier reading. The caller decides whether a proposal may replace text.
    pub async fn dictation(&self, pair: &Dictation) -> Result<[f64; 3], Problem> {
        let questions = read_questions(include_str!("../questions/dictation.json"));
        self.connection
            .ask(pair, questions, ["join", "context", "correct"])
            .await
    }

    /// How likely it is that the person asked for exactly this step.
    pub async fn was_asked_for(&self, step: &DeskStep) -> Result<f32, Problem> {
        let [asked_for] = self
            .connection
            .ask(step, read_questions(ABOUT_DESK_STEP), ["asked_for"])
            .await?;
        Ok(asked_for as f32)
    }
}

/// Why there is no judge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unusable {
    OnlyYesOrNo,
    NoAnswer(Problem),
}

impl fmt::Display for Unusable {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unusable::OnlyYesOrNo => {
                to.write_str("the judge model answers only 0 or 1, not with probabilities")
            }
            Unusable::NoAnswer(problem) => write!(to, "the judge did not answer: {problem:?}"),
        }
    }
}

impl std::error::Error for Unusable {}
