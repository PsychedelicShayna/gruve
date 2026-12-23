//! Plays the decision service on a local port: writes down what it is asked, and gives the
//! answers it was told to give.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

pub enum Reply {
    Json(Value),
    Refusal(u16, String),
    /// The question is read and never answered.
    Silence,
    /// The answer breaks off, and so does the connection.
    HalfAnAnswer,
}

#[derive(Default)]
struct Notes {
    replies: VecDeque<Reply>,
    requests: Vec<Value>,
    keys: Vec<String>,
    connections: usize,
}

#[derive(Clone, Default)]
pub struct StandIn {
    notes: Arc<Mutex<Notes>>,
    asked: Arc<Notify>,
    hung_up: Arc<Notify>,
}

async fn read_request(from: &mut BufReader<TcpStream>) -> Option<(String, Value)> {
    let mut length = 0;
    let mut key = String::new();
    let mut line = String::new();

    loop {
        line.clear();
        if from.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            if line == "\r\n" {
                break;
            }
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap(),
            "authorization" => key = value.to_owned(),
            _ => {}
        }
    }

    let mut body = vec![0; length];
    from.read_exact(&mut body).await.ok()?;
    Some((key, serde_json::from_slice(&body).unwrap()))
}

impl StandIn {
    /// Starts it, and returns its address.
    pub async fn start(replies: impl IntoIterator<Item = Reply>) -> (Self, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/decisions", listener.local_addr().unwrap());
        let stand_in = Self::default();
        stand_in.notes.lock().unwrap().replies = replies.into_iter().collect();

        let serving = stand_in.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                serving.notes.lock().unwrap().connections += 1;
                tokio::spawn(serving.clone().serve(stream));
            }
        });
        (stand_in, url)
    }

    async fn serve(self, stream: TcpStream) {
        let mut stream = BufReader::new(stream);

        while let Some((key, request)) = read_request(&mut stream).await {
            let reply = {
                let mut notes = self.notes.lock().unwrap();
                notes.requests.push(request);
                notes.keys.push(key);
                notes
                    .replies
                    .pop_front()
                    .expect("one more question than expected")
            };
            self.asked.notify_one();

            let (status, body) = match reply {
                Reply::HalfAnAnswer => {
                    let half = b"HTTP/1.1 200 OK\r\ncontent-length: 90\r\n\r\n{\"answers\":";
                    stream.write_all(half).await.unwrap();
                    break;
                }
                Reply::Json(body) => (200, body.to_string()),
                Reply::Refusal(status, body) => (status, body),
                Reply::Silence => {
                    // Returns when the other side hangs up.
                    let _ = stream.read_u8().await;
                    break;
                }
            };
            let head = format!(
                "HTTP/1.1 {status} Stand-in\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all((head + &body).as_bytes()).await.unwrap();
        }
        self.hung_up.notify_one();
    }

    pub async fn wait_until_asked(&self) {
        self.asked.notified().await;
    }

    pub async fn wait_until_hung_up(&self) {
        self.hung_up.notified().await;
    }

    pub fn requests(&self) -> Vec<Value> {
        self.notes.lock().unwrap().requests.clone()
    }

    pub fn keys(&self) -> Vec<String> {
        self.notes.lock().unwrap().keys.clone()
    }

    pub fn connections(&self) -> usize {
        self.notes.lock().unwrap().connections
    }
}
