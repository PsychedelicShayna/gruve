//! Programs that go through the gate, to servers on this PC. The tests never leave it.

use std::process::Command;

use gruve_gate::{Gate, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, pause};

/// Returns the port of a server that repeats what it got, behind a head of its own if there is one,
/// and never hangs up.
async fn serve_with(head: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut program, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                program.write_all(head.as_bytes()).await.unwrap();
                let mut got = [0; 4096];
                while let Ok(length @ 1..) = program.read(&mut got).await {
                    program.write_all(&got[..length]).await.unwrap();
                }
                // It never hangs up.
                std::future::pending::<()>().await;
            });
        }
    });
    port
}

async fn serve() -> u16 {
    serve_with("").await
}

fn local(port: u16) -> Target {
    Target {
        host: "127.0.0.1".to_owned(),
        port,
    }
}

async fn send(gate: &Gate, request: &str) -> TcpStream {
    let mut program = TcpStream::connect(gate.address()).await.unwrap();
    program.write_all(request.as_bytes()).await.unwrap();
    program
}

/// The whole answer to a request that is refused.
async fn hear_refusal(gate: &Gate, request: &str) -> String {
    let mut answer = String::new();
    let mut program = send(gate, request).await;
    program.read_to_string(&mut answer).await.unwrap();
    answer
}

async fn hear(program: &mut TcpStream) -> String {
    let mut got = [0; 4096];
    let length = program.read(&mut got).await.unwrap();
    String::from_utf8(got[..length].to_vec()).unwrap()
}

#[tokio::test]
async fn nothing_at_home_can_be_reached() {
    let port = serve().await;
    let gate = Gate::open(None).await.unwrap();
    for host in [
        "127.0.0.1",
        "localhost",
        "[::1]",
        "0.0.0.0",
        "[::ffff:127.0.0.1]",
        "192.168.1.1",
    ] {
        for request in [
            format!("CONNECT {host}:{port} HTTP/1.1\r\n\r\n"),
            format!("GET http://{host}:{port}/ HTTP/1.1\r\n\r\n"),
        ] {
            let answer = hear_refusal(&gate, &request).await;
            assert!(answer.starts_with("HTTP/1.1 403 "), "{request}{answer}");
            assert!(
                answer.ends_with(" is not on the public Internet"),
                "{answer}"
            );
        }
    }
}

#[tokio::test]
async fn only_the_admitted_address_is_an_exception() {
    let (model, other) = (serve().await, serve().await);
    let gate = Gate::open(Some(local(model))).await.unwrap();

    let mut program = send(
        &gate,
        &format!("CONNECT 127.0.0.1:{model} HTTP/1.1\r\n\r\n"),
    )
    .await;
    assert_eq!(hear(&mut program).await, "HTTP/1.1 200 OK\r\n\r\n");
    program.write_all(b"hello").await.unwrap();
    assert_eq!(hear(&mut program).await, "hello");

    let request = format!("GET http://127.0.0.1:{other}/ HTTP/1.1\r\n\r\n");
    let answer = hear_refusal(&gate, &request).await;
    assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
}

#[tokio::test]
async fn a_plain_request_arrives_with_its_body_and_is_answered_once() {
    let head = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r\n";
    let port = serve_with(head).await;
    let gate = Gate::open(Some(local(port))).await.unwrap();
    let request = format!(
        "POST http://127.0.0.1:{port}/ask HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nbody"
    );
    let mut program = send(&gate, &request).await;

    let mut got = String::new();
    while !got.ends_with("body") {
        got += &hear(&mut program).await;
    }
    let expected = format!(
        "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\
         POST /ask HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 4\r\n\
         Connection: close\r\n\r\nbody"
    );
    assert_eq!(got, expected);
}

/// Reads until the gate hangs up, and tells how long that took.
async fn wait_for_end(program: &mut TcpStream) -> u64 {
    let began = Instant::now();
    let mut rest = Vec::new();
    let _ = program.read_to_end(&mut rest).await;
    began.elapsed().as_secs()
}

#[tokio::test]
async fn nothing_stays_open_that_nobody_uses() {
    let port = serve().await;
    let gate = Gate::open(Some(local(port))).await.unwrap();
    let ask = format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n");
    let (mut quiet, mut done) = (send(&gate, &ask).await, send(&gate, &ask).await);
    hear(&mut quiet).await;
    hear(&mut done).await;

    // From here on the clock runs ahead whenever nothing happens.
    pause();
    done.shutdown().await.unwrap();
    let seconds = wait_for_end(&mut done).await;
    assert!((30..=60).contains(&seconds), "{seconds}");
    let seconds = seconds + wait_for_end(&mut quiet).await;
    assert!((15 * 60..=16 * 60).contains(&seconds), "{seconds}");
}

#[tokio::test]
async fn nonsense_is_refused() {
    let gate = Gate::open(None).await.unwrap();
    let answer = hear_refusal(&gate, "GET / HTTP/1.1\r\n\r\n").await;
    assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
}

#[tokio::test]
async fn a_closed_gate_ends_what_goes_through_it() {
    let port = serve().await;
    let gate = Gate::open(Some(local(port))).await.unwrap();
    let mut program = send(&gate, &format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n")).await;
    hear(&mut program).await;

    let address = gate.address();
    drop(gate);
    let mut rest = Vec::new();
    // It ends in one way or another.
    let _ = program.read_to_end(&mut rest).await;
    assert!(rest.is_empty());
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn a_server_that_is_down_is_not_called_closed() {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    let gate = Gate::open(Some(local(port))).await.unwrap();
    let request = format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\n\r\n");
    let answer = hear_refusal(&gate, &request).await;
    assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");

    let port = serve_with("SSH-2.0-OpenSSH\r\n\r\n").await;
    let gate = Gate::open(Some(local(port))).await.unwrap();
    let request = format!("GET http://127.0.0.1:{port}/ HTTP/1.1\r\n\r\n");
    let answer = hear(&mut send(&gate, &request).await).await;
    assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");
}

/// `unshare -rn` makes such a place. Its own address has to be up: `ip link set lo up`.
#[tokio::test]
#[ignore = "needs a place without any network"]
async fn an_address_that_nobody_can_reach_from_here_is_not_called_closed() {
    let gate = Gate::open(None).await.unwrap();
    for address in ["9.9.9.9:443", "[2620:fe::fe]:443"] {
        let answer = hear_refusal(&gate, &format!("CONNECT {address} HTTP/1.1\r\n\r\n")).await;
        assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");
        assert!(answer.contains("There is no way to"), "{answer}");
    }
}

/// What a shell prints that is shut in with the gate.
async fn run_enclosed(script: &str, admitted: Option<Target>) -> String {
    let mut program = Command::new("bash");
    program.args(["-c", script]);
    program.env("NO_PROXY", "localhost").env("no_proxy", "*");
    program.env("http_proxy", "http://elsewhere:1");
    let _gate = Gate::enclose(&mut program, admitted).unwrap();
    let output = tokio::task::spawn_blocking(move || program.output().unwrap()).await;
    let output = output.unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn an_enclosed_program_knows_only_the_gate() {
    let output = run_enclosed("env | grep -i _proxy= | sort -f; id -u", None).await;
    let mut lines: Vec<_> = output.lines().collect();
    let user = Command::new("id").arg("-u").output().unwrap().stdout;
    let user = String::from_utf8(user).unwrap();
    assert_eq!(lines.pop(), Some(user.trim()));

    let names = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].map(|it| (it, "http://127.0.0.1:3128"));
    let names = names.into_iter().chain([("NO_PROXY", "nobody.invalid")]);
    let mut wanted: Vec<_> = names
        .flat_map(|(name, value)| {
            [name.to_owned(), name.to_lowercase()].map(|it| format!("{it}={value}"))
        })
        .collect();
    lines.sort_unstable();
    wanted.sort_unstable();
    assert_eq!(lines, wanted);
}

#[tokio::test]
async fn an_enclosed_program_has_no_way_around_the_gate() {
    let port = serve().await;
    let direct =
        format!("(exec 3<>/dev/tcp/127.0.0.1/{port}) 2>/dev/null && echo there || echo no way");
    let count = "tail -n +3 /proc/net/dev | wc -l; tail -n +2 /proc/net/route | wc -l";
    let output = run_enclosed(&format!("{direct}; {count}"), Some(local(port))).await;
    assert_eq!(output, "no way\n1\n0\n");
    let outside = std::fs::read_to_string("/proc/net/dev").unwrap();
    assert!(outside.contains("lo:"));

    let ask = |port| {
        format!(
            "exec 3<>/dev/tcp/127.0.0.1/3128; \
             printf 'GET http://127.0.0.1:{port}/ HTTP/1.1\\r\\n\\r\\n' >&3; head -1 <&3"
        )
    };
    let answer = run_enclosed(&ask(port), None).await;
    assert_eq!(answer, "HTTP/1.1 403 Forbidden\r\n");
    let port = serve_with("HTTP/1.1 200 OK\r\n\r\n").await;
    let answer = run_enclosed(&ask(port), Some(local(port))).await;
    assert_eq!(answer, "HTTP/1.1 200 OK\r\n");
}
