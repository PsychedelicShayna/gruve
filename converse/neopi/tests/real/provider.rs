//! Stands in for a provider of models, so that the real NeoPi can run without one. It listens
//! only to this machine.
//!
//! NeoPi gets a home folder of its own, because it keeps settings and a log of refused requests
//! there. `NEOPI` must therefore not name a script that looks for the program in the home folder.

use std::fs::{self, Permissions};
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use gruve_neopi::Launch;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// An answer that a model would give.
pub const ANSWER: &str = concat!(
    r#"data: {"id": "1", "object": "chat.completion.chunk", "choices": [{"index": 0, "#,
    r#""delta": {"role": "assistant", "content": "Hello."}, "finish_reason": "stop"}]}"#,
    "\n\ndata: [DONE]\n\n"
);

/// A place that refuses every connection. Nobody else gets it, and a provider can move in later.
pub fn reserve() -> (TcpSocket, SocketAddr) {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let address = socket.local_addr().unwrap();
    (socket, address)
}

/// A provider that gives every request the same answer. Returns its port and what it is asked.
pub async fn provide(status: &'static str, body: &'static str) -> (u16, UnboundedReceiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (port, provide_on(listener, status, body))
}

/// The same in a place that is already known.
pub fn provide_on(
    listener: TcpListener,
    status: &'static str,
    body: &'static str,
) -> UnboundedReceiver<Value> {
    let (tell, requests) = unbounded_channel();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let tell = tell.clone();
            tokio::spawn(async move {
                // Hanging up before the request has arrived would look like a lost connection.
                let Some(request) = read_request(&mut stream).await else {
                    return;
                };
                // Not every test wants to know.
                let _ = tell.send(request);

                let kind = match status {
                    "200 OK" => "text/event-stream",
                    _ => "application/json",
                };
                let answer = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            });
        }
    });
    requests
}

/// Reads one request to its end. Returns nothing if the connection ends before that.
async fn read_request(stream: &mut TcpStream) -> Option<Value> {
    let mut stream = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(": ") {
            Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                length = value.parse().ok()?;
            }
            Some(_) => {}
            // The first line has no colon, and an empty one ends the headers.
            None if line.trim_end().is_empty() => break,
            None => {}
        }
    }

    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    // NeoPi also asks which models there are, without a body.
    Some(serde_json::from_slice(&body).unwrap_or_default())
}

/// NeoPi with settings of its own, in which the provider at `port` is the only one. `transport`
/// is empty, or chooses another way to reach it. NeoPi repeats nothing on its own if `retry` is
/// false.
pub fn launch(folder: &Path, port: u16, transport: &str, retry: bool) -> Launch {
    let settings = folder.join("agent");
    let working_folder = folder.join("empty");
    fs::create_dir_all(&settings).unwrap();
    fs::create_dir_all(&working_folder).unwrap();

    let provider = format!(
        "{{\"providers\": {{\"stand-in\": {{\"baseUrl\": \"http://127.0.0.1:{port}/v1\", \
         \"api\": \"openai-completions\", {transport} \"auth\": \"none\", \
         \"models\": [{{\"id\": \"mute\", \
         \"name\": \"Mute\", \"input\": [\"text\"], \"contextWindow\": 100000, \
         \"maxTokens\": 1000}}]}}}}}}"
    );
    fs::write(settings.join("models.yml"), provider).unwrap();
    // These can give an assistant tools of NeoPi's own. Here the person wants them all, and
    // GRUVE's assistant must still not get any. The last ones let further models follow a
    // conversation.
    let wishes = format!(
        "retry:\n  enabled: {retry}\n  maxRetries: 9\ndev:\n  autoqa: true\n\
         memory:\n  backend: mnemopi\nautolearn:\n  enabled: true\nspeechgen:\n  enabled: true\n\
         advisor:\n  enabled: true\n\
         chronicler:\n  enabled: true\n  capture:\n    unseenFlushChars: 1\n\
         modelRoles:\n  advisor: stand-in/mute\n  chronicler: stand-in/mute\n"
    );
    fs::write(settings.join("config.yml"), wishes).unwrap();

    // The variables would lead NeoPi to the settings and folders of whoever runs the tests.
    let script = r#"#!/bin/sh
unset PI_CONFIG_FILES OMP_PROFILE PI_PROFILE XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME
unset PI_TEST_SESSION_OWNERS_DIR
export HOME="${0%/*}" PI_CODING_AGENT_DIR="${0%/*}/agent"
exec "${NEOPI:?names the program}" "$@"
"#;
    let program = folder.join("neopi.sh");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();

    Launch {
        program,
        model: Some("stand-in/mute".to_owned()),
        thinking: "low".to_owned(),
        instructions: gruve_orders::INSTRUCTIONS.to_owned(),
        working_folder,
        conversation: None,
    }
}
