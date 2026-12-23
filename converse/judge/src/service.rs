//! Sends questions to the decision service and reads the probabilities it answers with.
//!
//! One connection stays open, because opening one takes longer than an answer. It speaks HTTP/2
//! where the service does. There, a question that is dropped halfway is withdrawn and the
//! connection stays.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gruve_events::Problem;
use reqwest::{Client, StatusCode, redirect, retry};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::Key;

/// How long an answer may take, with a new connection if one is needed.
const LIMIT: Duration = Duration::from_millis(1_500);

#[derive(Serialize)]
struct Request<'a, State> {
    model: &'a str,
    state: &'a State,
    questions: &'a RawValue,
}

#[derive(Deserialize)]
struct Reply {
    answers: HashMap<String, Answer>,
}

#[derive(Deserialize)]
struct Answer {
    noul: f32,
}

fn open_client() -> Client {
    Client::builder()
        .timeout(LIMIT)
        .pool_max_idle_per_host(1)
        // Until the service closes it.
        .pool_idle_timeout(None)
        .retry(retry::never())
        // Words go to the configured address and nowhere else.
        .redirect(redirect::Policy::none())
        .build()
        .expect("the client has no settings that can fail")
}

fn name_refusal(status: StatusCode) -> Problem {
    match status.as_u16() {
        401 | 403 => Problem::SignIn,
        402 => Problem::Usage,
        408 | 429 | 500.. => Problem::Network,
        _ => Problem::Unknown,
    }
}

fn name_failure(error: &reqwest::Error) -> Problem {
    match error {
        error if error.is_timeout() => Problem::Timeout,
        error if error.is_decode() => Problem::Unknown,
        _ => Problem::Network,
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
    pub fn new(service: Service) -> Self {
        Self {
            service,
            client: Mutex::new(open_client()),
        }
    }

    fn client(&self) -> Client {
        let client = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        client.clone()
    }

    /// After a change of network, a connection can look open and lead nowhere.
    fn replace_client(&self) {
        *self.client.lock().unwrap_or_else(PoisonError::into_inner) = open_client();
    }

    async fn send<State: Serialize>(
        &self,
        state: &State,
        questions: &RawValue,
    ) -> Result<Reply, reqwest::Error> {
        let request = Request {
            model: &self.service.model,
            state,
            questions,
        };
        let response = self
            .client()
            .post(&self.service.url)
            .bearer_auth(self.service.key.reveal())
            .json(&request)
            .send()
            .await?;
        response.error_for_status()?.json().await
    }

    /// Asks once. The errors name a kind of problem only, because the service may repeat the
    /// question in its own message.
    pub async fn ask<const COUNT: usize>(
        &self,
        state: &impl Serialize,
        questions: &RawValue,
        names: [&str; COUNT],
    ) -> Result<[f32; COUNT], Problem> {
        let reply = match self.send(state, questions).await {
            Ok(reply) => reply,
            Err(error) => {
                if let Some(status) = error.status() {
                    return Err(name_refusal(status));
                }
                let problem = name_failure(&error);
                if matches!(problem, Problem::Timeout | Problem::Network) {
                    self.replace_client();
                }
                return Err(problem);
            }
        };

        let mut probabilities = [0.0; COUNT];
        for (probability, name) in probabilities.iter_mut().zip(names) {
            *probability = reply
                .answers
                .get(name)
                .map(|answer| answer.noul)
                .filter(|noul| (0.0..=1.0).contains(noul))
                .ok_or(Problem::Unknown)?;
        }
        Ok(probabilities)
    }
}
