use super::*;
use rcgen::generate_simple_self_signed;
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::Barrier;
use std::thread;

type Client = StreamOwned<ClientConnection, TcpStream>;

#[allow(deprecated)] // Only the disposable fixtures select the cached ring provider.
pub(super) fn identity() -> (Endpoint, Arc<ClientConfig>) {
    let cert = generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.cert.der().clone()).unwrap();
    let client =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    let endpoint = Endpoint::new(
        rustls::crypto::ring::default_provider(),
        vec![cert.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
    )
    .unwrap();
    (endpoint, Arc::new(client))
}

fn pair() -> (TcpStream, TcpStream) {
    let listener = loop {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        if !(47225..=47230).contains(&l.local_addr().unwrap().port()) {
            break l;
        }
    };
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    client
        .set_write_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    (client, listener.accept().unwrap().0)
}

fn connect(config: Arc<ClientConfig>, socket: TcpStream) -> Client {
    StreamOwned::new(
        ClientConnection::new(config, "localhost".try_into().unwrap()).unwrap(),
        socket,
    )
}

fn control_request(op: u8, field: &[u8], body: &[u8]) -> Vec<u8> {
    let mut header = vec![0; 44];
    header[..6].copy_from_slice(&[b'V', b'P', b'C', b'T', 1, op]);
    header[8..12].copy_from_slice(&(body.len() as u32).to_be_bytes());
    header[12..12 + field.len()].copy_from_slice(field);
    header.extend(body);
    header
}

#[test]
fn full_audio_table_returns_busy_without_credentials() {
    let (endpoint, cfg) = identity();
    let shared = Token::new(b"fixture").unwrap();
    let registry = Registry::legacy();
    let owner = registry
        .authorize(Scope::Audio, &shared.0, &shared)
        .unwrap();
    let sessions = Sessions::new(48000, 1).unwrap();
    for peer in 2..=9 {
        sessions
            .grant(
                Ipv4Addr::new(127, 0, 0, peer).into(),
                &owner,
                Instant::now(),
            )
            .unwrap();
    }
    let (socket, server) = pair();
    let mut client = connect(cfg, socket);
    thread::scope(|scope| {
        let task = scope.spawn(|| {
            endpoint.serve_control_with_audio(server, &registry, &shared, None, &sessions)
        });
        client
            .write_all(&control_request(2, b"fixture", &[]))
            .unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        assert_eq!(&response[..8], b"VPCR\x01\x02\x07\x00");
        assert!(&response[12..] == br#"{"message":"audio session unavailable"}"#);
        task.join().unwrap().unwrap();
    });
}

#[test]
fn control_checks_header_before_body_and_calls_only_enabled_health() {
    let (endpoint, cfg) = identity();
    let shared = Token::new(b"fixture").unwrap();
    let health = [0x12, 0x34, 3, 0, 1, 2, 3, 4];
    for (op, token, enabled, status) in [
        (1, "fixture", true, 0),
        (1, "wrong", true, 2),
        (1, "fixture", false, 3),
        (2, "fixture", true, 3),
        (16, "fixture", true, 6),
        (255, "wrong", true, 2),
        (255, "fixture", true, 6),
    ] {
        let (socket, server) = pair();
        let mut client = connect(Arc::clone(&cfg), socket);
        let mut request =
            control_request(op, token.as_bytes(), if op == 1 { &health } else { &[] });
        if status == 2 {
            request.truncate(44);
        }
        thread::scope(|scope| {
            let task = scope.spawn(|| {
                let report = |q: HealthQuery| {
                    assert_eq!(status, 0);
                    assert_eq!(q.port, 0x1234);
                    assert_eq!(q.sequence, Some(0x01020304));
                    assert!(q.levels && q.peer.ip().is_loopback());
                    Map::from_iter([("ok".into(), Value::Bool(true))])
                };
                endpoint
                    .serve_control(
                        server,
                        &Registry::legacy(),
                        &shared,
                        if enabled { Some(&report) } else { None },
                    )
                    .unwrap();
            });
            for part in request.chunks(7) {
                client.write_all(part).unwrap();
            }
            let mut response = Vec::new();
            client.read_to_end(&mut response).unwrap();
            assert_eq!(&response[..5], b"VPCR\x01");
            assert_eq!(&response[5..8], &[op, status, 0]);
            assert_eq!(
                u32::from_be_bytes(response[8..12].try_into().unwrap()) as usize,
                response.len() - 12
            );
            if status == 0 {
                assert_eq!(&response[12..], br#"{"ok":true}"#);
            } else {
                let expected = match (op, status) {
                    (1, 3) => "health disabled",
                    (2, 3) => "audio disabled",
                    (16, 6) => "input requires its separate listener",
                    _ => "health authentication/protocol rejected",
                };
                let obj: Value = serde_json::from_slice(&response[12..]).unwrap();
                assert_eq!(obj["message"], expected);
            }
            task.join().unwrap();
        });
    }
}

#[test]
fn clipboard_denies_before_body_without_side_effects() {
    let (endpoint, cfg) = identity();
    for (token, status) in [("fixture", 3), ("wrong", 2)] {
        let (socket, server) = pair();
        let mut client = connect(Arc::clone(&cfg), socket);
        let mut header = control_request(1, token.as_bytes(), b"x");
        header[..4].copy_from_slice(b"VPCL");
        thread::scope(|scope| {
            scope.spawn(|| {
                endpoint
                    .serve_control(
                        server,
                        &Registry::legacy(),
                        &Token::new(b"fixture").unwrap(),
                        None,
                    )
                    .unwrap()
            });
            client.write_all(&header[..44]).unwrap();
            let mut response = Vec::new();
            client.read_to_end(&mut response).unwrap();
            assert_eq!(response, [status]);
        });
    }
}

#[test]
fn failed_handshake_and_partial_probe_never_spend_an_offer() {
    let (endpoint, cfg) = identity();
    let offer = endpoint.offer().unwrap();
    for test in 0..3 {
        let (socket, server) = pair();
        thread::scope(|scope| {
            scope.spawn(|| {
                assert!(
                    offer
                        .serve(server, |_, _| panic!("unexpected issue"))
                        .is_err()
                )
            });
            match test {
                0 => {
                    let mut raw = socket;
                    raw.write_all(b"VPP1 invalid plain request").unwrap();
                }
                1 => {
                    let mut client = connect(identity().1, socket);
                    assert!(client.write_all(b"VPP1").is_err());
                }
                _ => {
                    let mut client = connect(Arc::clone(&cfg), socket);
                    client.write_all(b"VPP1").unwrap();
                }
            }
        });
        assert!(offer.accepting());
    }
}

fn redeem(offer: &Offer, cfg: Arc<ClientConfig>, receipt: bool, fail: bool) -> (String, Outcome) {
    let (socket, server) = pair();
    thread::scope(|scope| {
        let task = scope.spawn(|| {
            offer
                .serve(server, |local, remote| {
                    assert!(local.ip().is_loopback() && remote.ip().is_loopback());
                    (!fail).then(|| Credentials {
                        port: local.port().try_into().unwrap(),
                        token: "fixture".into(),
                        input: Some((remote.port().try_into().unwrap(), "ab".repeat(16))),
                    })
                })
                .unwrap()
        });
        let mut client = connect(cfg, socket);
        client.write_all(b"VPP1").unwrap();
        client.write_all(offer.code().as_bytes()).unwrap();
        let mut header = [0; 8];
        client.read_exact(&mut header).unwrap();
        assert_eq!(&header[..4], b"VPR1");
        let len = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
        assert!(len <= 4096);
        let mut data = vec![0; len];
        client.read_exact(&mut data).unwrap();
        let obj: Value = serde_json::from_slice(&data).unwrap();
        let status = obj["status"].as_str().unwrap();
        if status == "ok" {
            assert!(obj["input_port"].is_number() && obj["input_token"].is_string());
            if receipt {
                client.write_all(b"VPA1").unwrap();
            }
        } else {
            assert_eq!(obj.as_object().unwrap().len(), 1);
        }
        drop(client);
        (status.into(), task.join().unwrap())
    })
}

#[test]
fn claim_is_atomic_across_connections() {
    let (endpoint, cfg) = identity();
    let offer = endpoint.offer().unwrap();
    let start = Barrier::new(8);
    thread::scope(|scope| {
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    redeem(&offer, Arc::clone(&cfg), true, false)
                })
            })
            .collect();
        let mut successes = 0;
        for task in tasks {
            let (status, outcome) = task.join().unwrap();
            match (status.as_str(), outcome) {
                ("ok", Outcome::Confirmed) => successes += 1,
                ("used", Outcome::Rejected) => {}
                _ => panic!("unexpected redemption status"),
            }
        }
        assert_eq!(successes, 1);
    });
    assert!(!offer.accepting());
}

#[test]
fn uncertain_delivery_and_failed_issuance_spend_the_offer() {
    let (endpoint, cfg) = identity();
    for fail in [true, false] {
        let offer = endpoint.offer().unwrap();
        let (status, outcome) = redeem(&offer, Arc::clone(&cfg), false, fail);
        if fail {
            assert_eq!(status, "invalid");
            assert_eq!(outcome, Outcome::IssueFailed);
        } else {
            assert_eq!(status, "ok");
            assert_eq!(outcome, Outcome::Unconfirmed);
        }
        assert_eq!(redeem(&offer, Arc::clone(&cfg), true, false).0, "used");
    }
}

#[test]
fn a_revoked_permit_cannot_return_a_health_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    file.write_all(br#"{"version":1,"shared_enabled":true,"phones":[]}"#)
        .unwrap();
    let registry = Registry::open(file.path()).unwrap();
    let (endpoint, cfg) = identity();
    let (socket, server) = pair();
    let mut client = connect(cfg, socket);
    thread::scope(|scope| {
        scope.spawn(|| {
            let report = |_: HealthQuery| {
                std::fs::remove_file(file.path()).unwrap();
                assert!(registry.reload().is_err());
                Map::from_iter([("sentinel".into(), Value::Bool(true))])
            };
            endpoint
                .serve_control(
                    server,
                    &registry,
                    &Token::new(b"fixture").unwrap(),
                    Some(&report),
                )
                .unwrap()
        });
        client
            .write_all(&control_request(1, b"fixture", &[0; 8]))
            .unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        assert_eq!(response[6], Status::Auth as u8);
        assert_eq!(
            &response[12..],
            br#"{"message":"health authentication/protocol rejected"}"#
        );
    });
}

#[test]
fn deadline_applies_to_every_fragment_even_with_buffered_data() {
    let (mut client, socket) = pair();
    let mut io = Timed {
        socket,
        deadline: Instant::now() + Duration::from_secs(2),
    };
    client.write_all(b"ab").unwrap();
    io.read_exact(&mut [0]).unwrap();
    io.deadline = Instant::now();
    assert_eq!(
        io.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(io.write(b"x").unwrap_err().kind(), io::ErrorKind::TimedOut);
}

#[test]
fn registration_reconciles_lost_receipts_and_reports_storage_failures() {
    use crate::phones;
    let (endpoint, cfg) = identity();
    for (managed, ack, keys) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let listeners = ["127.0.0.1:12345".parse().unwrap()];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private/phones.json");
        phones::init(&path).unwrap();
        let registry = if managed {
            Registry::open(&path).unwrap()
        } else {
            Registry::legacy()
        };
        let offer = endpoint.offer().unwrap();
        let (socket, server) = pair();
        thread::scope(|scope| {
            let task = scope.spawn(|| {
                offer
                    .register(
                        server,
                        &Registration {
                            registry: &registry,
                            name: "",
                            audio_port: 1234.try_into().unwrap(),
                            shared_audio: "fixture",
                            input: keys.then_some(InputRoute {
                                listeners: &listeners,
                                allows: &|ip| ip.is_loopback(),
                                shared_token: "shared-input",
                            }),
                        },
                    )
                    .unwrap()
            });
            let mut client = connect(Arc::clone(&cfg), socket);
            client.write_all(b"VPP1").unwrap();
            client.write_all(offer.code().as_bytes()).unwrap();
            let mut header = [0; 8];
            client.read_exact(&mut header).unwrap();
            let len = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
            assert!(len <= 4096);
            let mut data = vec![0; len];
            client.read_exact(&mut data).unwrap();
            let obj: Value = serde_json::from_slice(&data).unwrap();
            let roster = phones::list(&path).unwrap();
            if managed {
                assert_eq!(roster.phones.len(), 1);
                assert!(obj["token"].is_string());
                assert_eq!(obj.get("input_token").is_some(), keys);
                if ack {
                    client.write_all(b"VPA1").unwrap();
                }
            } else {
                assert!(roster.phones.is_empty());
                assert!(obj == serde_json::json!({"status":"invalid"}));
            }
            drop(client);
            match task.join().unwrap() {
                Enrollment::Failed(_) if !managed => {}
                Enrollment::Confirmed { id, input } if ack => {
                    assert_eq!(input, keys);
                    assert_eq!(id, roster.phones[0].id)
                }
                Enrollment::Unconfirmed { id } if !ack => assert_eq!(id, roster.phones[0].id),
                _ => panic!("unexpected enrollment result"),
            }
            assert!(!offer.accepting());
        });
    }
}

mod input_connection;
