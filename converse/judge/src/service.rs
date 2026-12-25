//! The decision service, and the probabilities that it answers with.

use std::time::Duration;

use gruve_events::Problem;
use gruve_openrouter::Key;
use serde::Serialize;
use serde_json::{Value, value::RawValue};

const LIMIT: Duration = Duration::from_millis(1_500);

#[derive(Serialize)]
struct Request<'a, State> {
    model: &'a str,
    state: &'a State,
    questions: &'a RawValue,
}

/// A number from 0 to 1 under exactly this name, or nothing.
fn find_probability(reply: &Value, name: &str) -> Option<f64> {
    let noul = reply.get("answers")?.get(name)?.get("noul")?.as_f64()?;
    (0.0..=1.0).contains(&noul).then_some(noul)
}

/// Where the questions go.
#[derive(Clone)]
pub struct Service {
    pub url: String,
    /// Always one fixed version, because thresholds belong to a version.
    pub model: String,
    pub key: Key,
}

impl Service {
    /// The service and the model for which the thresholds were measured.
    pub fn new(key: Key) -> Self {
        Self {
            url: "https://openrouter.ai/api/v1/decisions".to_owned(),
            model: "typesafe/jev-1.16".to_owned(),
            key,
        }
    }
}

pub struct Connection {
    model: String,
    service: gruve_openrouter::Connection,
}

impl Connection {
    pub fn new(service: Service) -> Result<Self, Problem> {
        let Service { url, model, key } = service;
        let service = gruve_openrouter::Connection::open(url, key, LIMIT)?;
        Ok(Self { model, service })
    }

    /// Asks once.
    pub async fn ask<const COUNT: usize>(
        &self,
        state: &impl Serialize,
        questions: &RawValue,
        names: [&str; COUNT],
    ) -> Result<[f64; COUNT], Problem> {
        let request = Request {
            model: &self.model,
            state,
            questions,
        };
        let reply = self.service.ask(&request).await?;

        let mut probabilities = [0.0; COUNT];
        for (probability, name) in probabilities.iter_mut().zip(names) {
            *probability = find_probability(&reply, name).ok_or(Problem::Unknown)?;
        }
        Ok(probabilities)
    }
}
