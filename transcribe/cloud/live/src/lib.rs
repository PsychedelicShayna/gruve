//! One provider connection for one contiguous span of 16 kHz mono signed little-endian PCM.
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
    pub async fn transcribe(
        self,
        key: &str,
        audio: impl AsyncRead + Unpin,
        preview: impl FnMut(&str),
    ) -> Result<String> {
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
            let (socket, _) = client_async_tls(request, stream)
                .await
                .map_err(|_| anyhow!("{self:?} handshake failed"))?;
            Ok::<_, anyhow::Error>(socket)
        })
        .await??;
        self.run(socket, audio, preview).await
    }

    async fn run<S: AsyncRead + AsyncWrite + Unpin>(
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
            Ok::<_, anyhow::Error>(())
        };
        let receive = async {
            let mut transcript = Transcript::default();
            while let Some(message) = rx.next().await {
                match message.map_err(|_| anyhow!("stream disconnected"))? {
                    Message::Text(data) => {
                        let value: Value = serde_json::from_str(&data)?;
                        if transcript.update(self, value, &mut preview)? {
                            return Ok(transcript.text(self));
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            bail!("stream closed without confirmation")
        };
        tokio::pin!(receive);
        tokio::select! {
            biased;
            sent = upload => sent?,
            early = &mut receive => {
                early?;
                bail!("provider ended before all audio was sent")
            }
        }
        timeout(TIMEOUT, receive).await?
    }
}

#[derive(Default)]
struct Transcript {
    finalized: String,
    turns: BTreeMap<u64, String>,
}

impl Transcript {
    fn text(&self, provider: Provider) -> String {
        match provider {
            Provider::Soniox => self.finalized.trim().to_owned(),
            Provider::AssemblyAi => self
                .turns
                .values()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    fn update(
        &mut self,
        provider: Provider,
        data: Value,
        preview: &mut impl FnMut(&str),
    ) -> Result<bool> {
        ensure!(
            data["error_code"].is_null() && data["type"] != "Error",
            "{provider:?} rejected the stream"
        );
        match provider {
            Provider::Soniox => {
                if let Some(tokens) = data["tokens"].as_array() {
                    let mut draft = String::new();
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
                    preview(format!("{}{draft}", self.finalized).trim());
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
                    self.turns.insert(order, text.to_owned());
                    preview(&self.text(provider));
                }
                Ok(data["type"] == "Termination")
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
                json!({"finished":true}),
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
                    .update(Provider::AssemblyAi, data, &mut |_| {})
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
}
