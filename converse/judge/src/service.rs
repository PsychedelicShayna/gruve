//! Sends questions to the decision service and reads the probabilities it answers with.
//!
//! One connection stays open, because opening one takes longer than an answer. It speaks HTTP/2
//! where the service does. There, a question that is dropped halfway is withdrawn and the
//! connection stays.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gruve_events::Problem;
use reqwest::{Client, Response, StatusCode, redirect, retry};
use serde::Serialize;
use serde_json::{Value, value::RawValue};

use crate::Key;

/// How long an answer may take, with a new connection if one is needed.
const LIMIT: Duration = Duration::from_millis(1_500);

#[derive(Serialize)]
struct Request<'a, State> {
    model: &'a str,
    state: &'a State,
    questions: &'a RawValue,
}

fn open_client() -> reqwest::Result<Client> {
    Client::builder()
        .timeout(LIMIT)
        .pool_max_idle_per_host(1)
        // Until the service closes it.
        .pool_idle_timeout(None)
        .retry(retry::never())
        // Words go to the configured address and nowhere else.
        .redirect(redirect::Policy::none())
        .build()
}

/// A number from 0 to 1 under exactly this name, or nothing.
fn find_probability(reply: &Value, name: &str) -> Option<f64> {
    let noul = reply.get("answers")?.get(name)?.get("noul")?.as_f64()?;
    (0.0..=1.0).contains(&noul).then_some(noul)
}

fn name_refusal(status: StatusCode) -> Problem {
    match status.as_u16() {
        401 | 403 => Problem::SignIn,
        402 => Problem::Usage,
        408 | 429 | 500.. => Problem::Network,
        _ => Problem::Unknown,
    }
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
    service: Service,
    client: Mutex<Client>,
}

impl Connection {
    pub fn new(service: Service) -> Result<Self, Problem> {
        let client = open_client().map_err(|_| Problem::Unknown)?;
        Ok(Self {
            service,
            client: Mutex::new(client),
        })
    }

    fn client(&self) -> Client {
        let client = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        client.clone()
    }

    /// After a change of network, a connection can look open and lead nowhere.
    fn replace_client(&self) {
        if let Ok(client) = open_client() {
            *self.client.lock().unwrap_or_else(PoisonError::into_inner) = client;
        }
    }

    async fn send<State: Serialize>(
        &self,
        state: &State,
        questions: &RawValue,
    ) -> Result<Response, reqwest::Error> {
        let request = Request {
            model: &self.service.model,
            state,
            questions,
        };
        self.client()
            .post(&self.service.url)
            .bearer_auth(self.service.key.reveal())
            .json(&request)
            .send()
            .await
    }

    /// The connection failed or was too slow, so the next question gets a new one.
    fn give_up_connection(&self, error: &reqwest::Error) -> Problem {
        if error.is_builder() {
            // Nothing was sent, because the address or the key cannot be used.
            return Problem::Unknown;
        }

        self.replace_client();
        if error.is_timeout() {
            Problem::Timeout
        } else {
            Problem::Network
        }
    }

    /// Asks once. The errors name a kind of problem only, because the service may repeat the
    /// question in its own message.
    pub async fn ask<const COUNT: usize>(
        &self,
        state: &impl Serialize,
        questions: &RawValue,
        names: [&str; COUNT],
    ) -> Result<[f64; COUNT], Problem> {
        let response = self
            .send(state, questions)
            .await
            .map_err(|error| self.give_up_connection(&error))?;
        if response.status() != StatusCode::OK {
            return Err(name_refusal(response.status()));
        }
        let body = response
            .bytes()
            .await
            .map_err(|error| self.give_up_connection(&error))?;
        let reply: Value = serde_json::from_slice(&body).map_err(|_| Problem::Unknown)?;

        let mut probabilities = [0.0; COUNT];
        for (probability, name) in probabilities.iter_mut().zip(names) {
            *probability = find_probability(&reply, name).ok_or(Problem::Unknown)?;
        }
        Ok(probabilities)
    }
}
