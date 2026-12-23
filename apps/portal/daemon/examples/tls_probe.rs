//! Isolated Go/Kotlin interop fixture. Only pass disposable keys and tokens.
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use serde_json::json;
use std::io::{self, BufRead, IsTerminal, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use voiceportald::{
    Token,
    phones::Registry,
    tls::{Credentials, Endpoint, HealthQuery, InputRoute, Registration},
};

fn listener() -> io::Result<TcpListener> {
    loop {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        if !(47225..=47230).contains(&listener.local_addr()?.port()) {
            return Ok(listener);
        }
    }
}

fn serve(listener: TcpListener, handler: impl Fn(TcpStream) + Send + Sync + 'static) {
    let handler = Arc::new(handler);
    thread::spawn(move || {
        let mut workers = Vec::<thread::JoinHandle<()>>::new();
        for socket in listener.incoming().map_while(Result::ok) {
            workers.retain(|worker| !worker.is_finished());
            if workers.len() < 16 {
                let handler = Arc::clone(&handler);
                workers.push(thread::spawn(move || handler(socket)));
            }
        }
    });
}

fn field(hex: &str) -> Option<Vec<u8>> {
    if hex.len() > 64
        || hex.is_empty()
        || !hex.len().is_multiple_of(2)
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

fn health(_: HealthQuery) -> serde_json::Map<String, serde_json::Value> {
    json!({
        "daemon_version":"fixture","uptime_ms":0,
        "audio":{
            "source_name":"fixture","token_accepted":true,"udp":"listening",
            "receive_loop":"running","output":"ready","rate":48000,"channels":1,
            "window_ms":2000,"peer_matches":false,"sequence_seen":false,"accepted_recent":0,
            "last_packet_age_ms":null,"last_sequence":null,"received_total":"0",
            "written_total":"0","dropped_total":"0","no_consumer_frames":"0",
            "late_total":"0","rejected_total":"0","levels":null,"last_error":null
        },
        "clipboard":{"enabled":false,"last_error":null},
        "input":{"enabled":false,"backend":"disabled","actions":[],"last_error":null}
    })
    .as_object()
    .unwrap()
    .clone()
}

fn run() -> Option<()> {
    let [cert, key, path, rest @ ..] = &std::env::args_os().skip(1).collect::<Vec<_>>()[..] else {
        return None;
    };
    let managed = match rest {
        [flag] if flag == "--issue" => Some(true),
        [flag] if flag == "--issue-mic" => Some(false),
        _ => None,
    };
    let enabled = match rest {
        _ if managed.is_some() => true,
        [] => true,
        [flag] if flag == "--disabled" => false,
        _ => return None,
    };
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return None;
    }
    let mut lines = io::stdin().lock().lines();
    let line = lines.next()?.ok()?;
    let [audio, input, issued] = line
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .ok()?;
    let audio = field(audio)?;
    // Input uses a distinct token and has no endpoint in this fixture.
    if audio == field(input)? {
        return None;
    }
    let shared = Token::new(&audio)?;
    let audio = String::from_utf8(audio).ok()?;
    let input = String::from_utf8(field(input)?).ok()?;
    let issued = String::from_utf8(field(issued)?).ok()?;
    let registry = if path == "-" {
        Registry::legacy()
    } else {
        Registry::open(path).ok()?
    };
    let _watch = if path == "-" {
        None
    } else {
        Some(registry.watch().ok()?)
    };
    // The offline test environment has ring. Production supplies its own provider.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let endpoint = Endpoint::new(
        provider,
        vec![CertificateDer::from_pem_file(cert).ok()?],
        PrivateKeyDer::from_pem_file(key).ok()?,
    )
    .ok()?;
    let control = listener().ok()?;
    let port = control.local_addr().ok()?.port();
    let pairing = listener().ok()?;
    let pair_port = pairing.local_addr().ok()?.port();
    let offer = endpoint.offer().ok()?;
    let code = offer.code().to_owned();
    let roster = registry.clone();
    serve(control, move |socket| {
        let report: Option<&dyn Fn(_) -> _> = if enabled { Some(&health) } else { None };
        let _ = endpoint.serve_control(socket, &registry, &shared, report);
    });
    // Keep accepting after use or lockout so tests can inspect rejections.
    serve(pairing, move |socket| {
        if let Some(allow) = managed {
            let listeners = [(Ipv4Addr::LOCALHOST, 12345).into()];
            let _ = offer.register(
                socket,
                &Registration {
                    registry: &roster,
                    name: "",
                    audio_port: port.try_into().unwrap(),
                    shared_audio: &audio,
                    input: Some(InputRoute {
                        listeners: &listeners,
                        allows: &|ip| allow && ip.is_loopback(),
                        shared_token: &input,
                    }),
                },
            );
            return;
        }
        let _ = offer.serve(socket, |_, _| {
            Some(Credentials {
                port: port.try_into().ok()?,
                token: issued.clone(),
                input: None,
            })
        });
    });
    writeln!(io::stdout(), "ready {port} {pair_port} {code}").ok()?;
    io::stdout().flush().ok()?;
    let _ = lines.next();
    Some(())
}

fn main() {
    if run().is_none() {
        eprintln!("fixture initialization failed");
        std::process::exit(1)
    }
}
