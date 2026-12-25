//! One English dictation provider connection for one contiguous span of 16 kHz mono signed little-endian PCM.
//! Previews replace each other. Only a clean provider acknowledgement commits the span.
use anyhow::{Result, anyhow, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite},
    net::TcpStream,
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, client_async_tls,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

const TIMEOUT: Duration = Duration::from_secs(10);
const CHUNK: usize = 3200; // 100 ms

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Soniox,
    AssemblyAi,
}

/// Safe to display. Never include provider-supplied descriptions or request headers.
#[derive(Debug)]
pub struct Rejected {
    pub code: Option<u64>,
    pub rate_limited: bool,
}
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "stream rejected (code {:?}, rate limited: {})",
            self.code, self.rate_limited
        )
    }
}
impl std::error::Error for Rejected {}

impl Provider {
    fn url(self) -> &'static str {
        match self {
            Self::Soniox => "wss://stt-rt.soniox.com/transcribe-websocket",
            Self::AssemblyAi => concat!(
                "wss://streaming.assemblyai.com/v3/ws?speech_model=assemblyai-stt-3-7-realtime",
                "&sample_rate=16000&encoding=pcm_s16le&language_codes=%5B%22en%22%5D"
            ),
        }
    }

    /// Read through EOF, then drain the final transcript. Discard previews on error.
    /// Pace long replays near real time to stay within the provider's backlog limit.
    /// Keep handshake tracing disabled: tungstenite traces the serialized request.
    pub async fn transcribe(
        self,
        key: &str,
        audio: impl AsyncRead + Unpin,
        preview: impl FnMut(&str),
    ) -> Result<String> {
        ensure!(
            !log::log_enabled!(target: "tungstenite::handshake::client", log::Level::Trace),
            "disable WebSocket handshake tracing"
        );
        let mut request = self.url().into_client_request()?;
        let auth = match self {
            Self::Soniox => format!("Bearer {key}"),
            Self::AssemblyAi => key.to_owned(),
        };
        let mut header = HeaderValue::from_str(&auth)?;
        header.set_sensitive(true);
        request.headers_mut().insert("Authorization", header);
        // One handshake, no redirects with credentials. Never expose a response body in errors.
        let host = request.uri().host().unwrap().to_owned();
        let socket = timeout(TIMEOUT, async {
            let stream = TcpStream::connect((host.as_str(), 443)).await?;
            stream.set_nodelay(true)?;
            let (socket, _) =
                client_async_tls(request, stream)
                    .await
                    .map_err(|error| match error {
                        tokio_tungstenite::tungstenite::Error::Http(response) => Rejected {
                            code: Some(response.status().as_u16().into()),
                            rate_limited: response.status().as_u16() == 429,
                        }
                        .into(),
                        _ => anyhow!("{self:?} handshake failed"),
                    })?;
            Ok::<_, anyhow::Error>(socket)
        })
        .await??;
        self.run(socket, audio, preview).await
    }

    async fn run<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        self,
        socket: WebSocketStream<S>,
        mut audio: impl AsyncRead + Unpin,
        mut preview: impl FnMut(&str),
    ) -> Result<String> {
        let (mut tx, mut rx) = socket.split();
        let upload = async {
            if self == Self::Soniox {
                let config = json!({
                    "model":"stt-rt-v6", "audio_format":"pcm_s16le", "sample_rate":16000,
                    "num_channels":1, "language_hints":["en"], "enable_endpoint_detection":false
                });
                timeout(TIMEOUT, tx.send(Message::text(config.to_string()))).await??;
            }
            let mut samples = 0u64;
            loop {
                let mut frame = vec![0; CHUNK];
                let mut used = 0;
                while used < CHUNK {
                    let n = audio.read(&mut frame[used..]).await?;
                    if n == 0 {
                        break;
                    }
                    used += n;
                }
                ensure!(used % 2 == 0, "truncated PCM sample");
                samples += (used / 2) as u64;
                if used > 0 {
                    // Pad a short last packet instead of throwing the end of a word away.
                    timeout(TIMEOUT, tx.send(Message::binary(frame))).await??;
                }
                if used < CHUNK {
                    break;
                }
            }
            // Give the recognizer acoustic context even when Stop lands on speech.
            // These zeros are sent immediately, never recorded or added to sample ranges.
            timeout(TIMEOUT, tx.send(Message::binary(vec![0; CHUNK * 2]))).await??;
            let controls = match self {
                Self::Soniox => [r#"{"type":"finalize"}"#, ""],
                Self::AssemblyAi => [r#"{"type":"ForceEndpoint"}"#, r#"{"type":"Terminate"}"#],
            };
            for control in controls {
                timeout(TIMEOUT, tx.send(Message::text(control))).await??;
            }
            Ok::<_, anyhow::Error>(samples)
        };
        tokio::pin!(upload);
        let mut sent = None;
        let mut transcript = Transcript::default();
        let mut deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let message = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline), if sent.is_some() => bail!("provider finalization stalled"),
                next = rx.next() => next,
                result = &mut upload, if sent.is_none() => {
                    sent=Some(result?);
                    deadline=tokio::time::Instant::now()+TIMEOUT;
                    continue;
                }
            };
            match message {
                Some(Ok(Message::Text(data))) => {
                    let value: Value = serde_json::from_str(&data)?;
                    let before = transcript.revision;
                    if transcript.update(self, &value, &mut preview)? {
                        ensure!(sent.is_some(), "provider ended before all audio was sent");
                        return Ok(transcript.text(self));
                    }
                    if let Some(samples) = sent
                        && transcript.covers(self, &value, samples)
                    {
                        // Both end controls have been flushed. Let the peer drain
                        // independently of submission, bounded even if it stalls.
                        tokio::spawn(async move {
                            let _ = timeout(TIMEOUT, async {
                                while let Some(Ok(message)) = rx.next().await {
                                    if message.is_close() {
                                        break;
                                    }
                                    if let Message::Text(text) = message
                                        && let Ok(end) = serde_json::from_str::<Value>(&text)
                                        && (end["finished"] == true || end["type"] == "Termination")
                                    {
                                        break;
                                    }
                                }
                            })
                            .await;
                        });
                        return Ok(transcript.text(self));
                    }
                    if transcript.revision != before {
                        deadline = tokio::time::Instant::now() + TIMEOUT;
                    }
                }
                Some(Ok(Message::Close(_))) | None => bail!("stream closed without confirmation"),
                Some(Err(_)) => bail!("stream disconnected"),
                _ => {}
            }
        }
    }
}

#[derive(PartialEq)]
struct Turn {
    text: String,
    ended: bool,
    formatted: bool,
}

#[derive(Default)]
struct Transcript {
    revision: u64,
    draft: String,
    finalized: String,
    turns: BTreeMap<u64, Turn>,
}

impl Transcript {
    fn text(&self, provider: Provider) -> String {
        match provider {
            Provider::Soniox => self.finalized.trim().to_owned(),
            Provider::AssemblyAi => self
                .turns
                .values()
                .map(|turn| turn.text.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    fn covers(&self, provider: Provider, data: &Value, samples: u64) -> bool {
        match provider {
            Provider::Soniox => {
                self.draft.is_empty()
                    && data["tokens"].as_array().is_some_and(|tokens| {
                        tokens
                            .iter()
                            .any(|token| token["text"] == "<fin>" && token["is_final"] == true)
                    })
            }
            // A delayed endpoint for an earlier turn can arrive after ForceEndpoint.
            // Require a final formatted turn covering the last real sample. Even a
            // short unaccounted tail falls back to Termination.
            Provider::AssemblyAi => {
                data["type"] == "Turn"
                    && data["end_of_turn"] == true
                    && data["turn_is_formatted"] == true
                    && data["turn_order"].as_u64() == self.turns.keys().next_back().copied()
                    && self.turns.values().all(|turn| turn.ended && turn.formatted)
                    && data["words"]
                        .as_array()
                        .and_then(|words| words.last())
                        .and_then(|word| word["end"].as_u64())
                        .is_some_and(|ms| ms >= samples.div_ceil(16))
            }
        }
    }

    fn update(
        &mut self,
        provider: Provider,
        data: &Value,
        preview: &mut impl FnMut(&str),
    ) -> Result<bool> {
        if !data["error_code"].is_null() || data["type"] == "Error" {
            let code = data["error_code"]
                .as_u64()
                .or_else(|| data["error_code"].as_str()?.parse().ok());
            return Err(Rejected {
                code,
                rate_limited: code == Some(429)
                    || data["error"]
                        .as_str()
                        .is_some_and(|s| s.contains("Too many concurrent sessions")),
            }
            .into());
        }
        match provider {
            Provider::Soniox => {
                if let Some(tokens) = data["tokens"].as_array() {
                    let mut draft = String::new();
                    let len = self.finalized.len();
                    for token in tokens {
                        let text = token["text"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing token"))?;
                        if matches!(text, "<fin>" | "<end>") {
                            continue;
                        }
                        match token["is_final"].as_bool() {
                            Some(true) => self.finalized.push_str(text),
                            Some(false) => draft.push_str(text),
                            None => bail!("token has no state"),
                        }
                    }
                    if self.finalized.len() != len || self.draft != draft {
                        self.revision += 1;
                        self.draft = draft;
                        preview(format!("{}{}", self.finalized, self.draft).trim());
                    }
                }
                Ok(data["finished"] == true)
            }
            Provider::AssemblyAi => {
                if data["type"] == "Turn" {
                    let order = data["turn_order"]
                        .as_u64()
                        .ok_or_else(|| anyhow!("missing turn order"))?;
                    let text = data["transcript"]
                        .as_str()
                        .ok_or_else(|| anyhow!("missing transcript"))?;
                    let turn = Turn {
                        text: text.to_owned(),
                        ended: data["end_of_turn"] == true,
                        formatted: data["turn_is_formatted"] == true,
                    };
                    if self.turns.get(&order) != Some(&turn) {
                        self.turns.insert(order, turn);
                        self.revision += 1;
                        preview(&self.text(provider));
                    }
                }
                let done = data["type"] == "Termination";
                ensure!(
                    !done || self.turns.values().all(|turn| turn.ended),
                    "unfinished AssemblyAI turn"
                );
                Ok(done)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;
    use tokio_tungstenite::tungstenite::protocol::Role;

    #[tokio::test]
    async fn stop_preserves_the_last_sample_and_drains_soniox() {
        let (a, b) = duplex(1024);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        let mut seen = Vec::new();
        let input = [42; CHUNK + 2];
        let send = Provider::Soniox.run(client, &input[..], |text| seen.push(text.to_owned()));
        let peer = async {
            assert!(server.next().await.unwrap().unwrap().is_text());
            let mut bytes = Vec::new();
            for _ in 0..3 {
                bytes.extend_from_slice(&server.next().await.unwrap().unwrap().into_data());
            }
            assert_eq!(&bytes[..input.len()], &input);
            assert!(bytes[input.len()..].iter().all(|b| *b == 0));
            assert!(bytes.len() >= input.len() + 6400);
            for expected in [r#"{"type":"finalize"}"#, ""] {
                assert_eq!(
                    server.next().await.unwrap().unwrap(),
                    Message::text(expected)
                );
            }
            for data in [
                json!({"tokens":[{"text":"We","is_final":true},{"text":" may","is_final":false}]}),
                json!({"tokens":[{"text":" made it.","is_final":true},{"text":"<fin>","is_final":true}]}),
            ] {
                server.send(Message::text(data.to_string())).await.unwrap();
            }
        };
        let (text, ()) = tokio::join!(send, peer);
        assert_eq!(text.unwrap(), "We made it.");
        assert_eq!(seen, ["We may", "We made it."]);
    }

    #[test]
    fn formatted_turn_replaces_the_draft_in_place() {
        let mut transcript = Transcript::default();
        for (n, text) in [(0, "wait"), (1, "Go."), (0, "Wait.")] {
            let data = json!({"type":"Turn","turn_order":n,"transcript":text});
            assert!(
                !transcript
                    .update(Provider::AssemblyAi, &data, &mut |_| {})
                    .unwrap()
            );
        }
        assert_eq!(transcript.text(Provider::AssemblyAi), "Wait. Go.");
    }

    #[tokio::test]
    async fn disconnected_is_never_success() {
        let (a, b) = duplex(1024);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        drop(b);
        assert!(
            Provider::AssemblyAi
                .run(client, &[0; CHUNK][..], |_| {})
                .await
                .is_err()
        );
    }

    #[test]
    fn partial_turn_is_not_a_commit() {
        let mut t = Transcript::default();
        t.update(
            Provider::AssemblyAi,
            &json!({"type":"Turn","turn_order":1,"transcript":"draft","end_of_turn":false}),
            &mut |_| {},
        )
        .unwrap();
        assert!(
            t.update(
                Provider::AssemblyAi,
                &json!({"type":"Termination"}),
                &mut |_| {}
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn prequeued_termination_is_not_an_acknowledgement() {
        let (a, b) = duplex(65536);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        server
            .send(Message::text(r#"{"type":"Termination"}"#))
            .await
            .unwrap();
        assert!(
            Provider::AssemblyAi
                .run(client, &[0; CHUNK][..], |_| {})
                .await
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn progress_extends_the_drain_deadline() {
        let (a, b) = duplex(65536);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        let peer = async {
            for data in [
                json!({"type":"Turn","turn_order":1,"end_of_turn":true,"transcript":"Done."}),
                json!({"type":"Termination"}),
            ] {
                tokio::time::sleep(Duration::from_secs(7)).await;
                server.send(Message::text(data.to_string())).await.unwrap();
            }
        };
        let (result, ()) = tokio::join!(
            Provider::AssemblyAi.run(client, &[0; CHUNK][..], |_| {}),
            peer
        );
        assert_eq!(result.unwrap(), "Done.");
    }

    #[tokio::test(start_paused = true)]
    async fn ignored_messages_do_not_extend_the_drain() {
        let (a, b) = duplex(65536);
        let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        let peer = async {
            for data in [r#"{"type":"Heartbeat"}"#, r#"{"type":"Termination"}"#] {
                tokio::time::sleep(Duration::from_secs(7)).await;
                let _ = server.send(Message::text(data)).await;
            }
        };
        let (result, ()) = tokio::join!(
            Provider::AssemblyAi.run(client, &[0; CHUNK][..], |_| {}),
            peer
        );
        assert!(result.unwrap_err().to_string().contains("stalled"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_formatted_turn_must_cover_every_real_sample_before_early_delivery() {
        for (end, formatted, early) in [(101, true, true), (100, true, false), (101, false, false)]
        {
            let (a, b) = duplex(65536);
            let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
            let mut server = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
            let audio = [1; CHUNK + 2];
            let send = async {
                let start = tokio::time::Instant::now();
                let text = Provider::AssemblyAi
                    .run(client, &audio[..], |_| {})
                    .await
                    .unwrap();
                assert_eq!(start.elapsed() < Duration::from_secs(1), early);
                assert_eq!(text, if early { "Done." } else { "Done. More." });
            };
            let peer = async {
                while server.next().await.unwrap().unwrap()
                    != Message::text(r#"{"type":"Terminate"}"#)
                {}
                let data = json!({"type":"Turn","turn_order":0,"end_of_turn":true,"turn_is_formatted":formatted,"transcript":"Done.","words":[{"end":end}]});
                server.send(Message::text(data.to_string())).await.unwrap();
                tokio::time::sleep(Duration::from_secs(2)).await;
                if !early {
                    let more = json!({"type":"Turn","turn_order":1,"end_of_turn":true,"transcript":"More."});
                    server.send(Message::text(more.to_string())).await.unwrap();
                }
                server
                    .send(Message::text(r#"{"type":"Termination"}"#))
                    .await
                    .unwrap();
            };
            tokio::join!(send, peer);
        }
    }

    #[test]
    fn earlier_turn_can_still_receive_a_formatting_revision() {
        let mut t = Transcript::default();
        let p = Provider::AssemblyAi;
        let first = json!({"type":"Turn","turn_order":0,"end_of_turn":true,"turn_is_formatted":false,"transcript":"hello"});
        let last = json!({"type":"Turn","turn_order":1,"end_of_turn":true,"turn_is_formatted":true,"transcript":"Bye.","words":[{"end":800}]});
        t.update(p, &first, &mut |_| {}).unwrap();
        t.update(p, &last, &mut |_| {}).unwrap();
        assert!(!t.covers(p, &last, 12800));
        let revision = json!({"type":"Turn","turn_order":0,"end_of_turn":true,"turn_is_formatted":true,"transcript":"Hello."});
        t.update(p, &revision, &mut |_| {}).unwrap();
        assert!(
            t.update(p, &json!({"type":"Termination"}), &mut |_| {})
                .unwrap()
        );
        assert_eq!(t.text(p), "Hello. Bye.");
    }
}
