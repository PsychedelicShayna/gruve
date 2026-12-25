//! One connection stays open, because opening one takes longer than a short answer. It speaks
//! HTTP/2 where the service does. There, a question that is dropped halfway is withdrawn and the
//! connection stays.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gruve_events::Problem;
use reqwest::{Client, StatusCode, redirect, retry};
use serde::Serialize;
use serde_json::Value;

use crate::Key;

fn open_client(limit: Duration) -> reqwest::Result<Client> {
    Client::builder()
        .timeout(limit)
        .pool_max_idle_per_host(1)
        // Until the service closes it.
        .pool_idle_timeout(None)
        .retry(retry::never())
        // Words go to the configured address and nowhere else.
        .redirect(redirect::Policy::none())
        .build()
}

fn name_refusal(status: StatusCode) -> Problem {
    match status.as_u16() {
        401 | 403 => Problem::SignIn,
        402 => Problem::Usage,
        408 | 429 | 500.. => Problem::Network,
        _ => Problem::Unknown,
    }
}

pub struct Connection {
    url: String,
    key: Key,
    limit: Duration,
    client: Mutex<Client>,
}

impl Connection {
    /// `limit` is how long an answer may take, with a new connection if one is needed.
    pub fn open(url: String, key: Key, limit: Duration) -> Result<Self, Problem> {
        let client = open_client(limit).map_err(|_| Problem::Unknown)?;
        Ok(Self {
            url,
            key,
            limit,
            client: Mutex::new(client),
        })
    }

    fn client(&self) -> Client {
        let client = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        client.clone()
    }

    /// After a change of network, a connection can look open and lead nowhere.
    fn replace_client(&self) {
        if let Ok(client) = open_client(self.limit) {
            *self.client.lock().unwrap_or_else(PoisonError::into_inner) = client;
        }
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
    pub async fn ask(&self, request: &impl Serialize) -> Result<Value, Problem> {
        let response = self
            .client()
            .post(&self.url)
            .bearer_auth(self.key.reveal())
            .json(request)
            .send()
            .await
            .map_err(|error| self.give_up_connection(&error))?;
        if response.status() != StatusCode::OK {
            return Err(name_refusal(response.status()));
        }
        let body = response
            .bytes()
            .await
            .map_err(|error| self.give_up_connection(&error))?;
        serde_json::from_slice(&body).map_err(|_| Problem::Unknown)
    }
}
