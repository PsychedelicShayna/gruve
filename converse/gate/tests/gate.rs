//! Programs that go through the gate, to servers on this PC. The tests never leave it.

use gruve_gate::{Gate, Target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A server that repeats what it got, and tells its port.
async fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut program, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut got = [0; 4096];
                while let Ok(length @ 1..) = program.read(&mut got).await {
                    program.write_all(&got[..length]).await.unwrap();
                }
            });
        }
    });
    port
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
async fn a_plain_request_arrives_with_its_body() {
    let port = serve().await;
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
        "POST /ask HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 4\r\n\
         Connection: close\r\n\r\nbody"
    );
    assert_eq!(got, expected);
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
