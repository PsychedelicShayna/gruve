use super::*;
use crate::input::ServiceState;
use crate::input::{Event, Holds, Service, Sink, SinkError};
use std::sync::mpsc;

struct HeldButton(mpsc::Sender<Vec<u8>>);
impl Sink for HeldButton {
    fn dispatch(&mut self, _: Event<'_>) -> Result<(), SinkError> {
        Ok(())
    }
    fn release(&mut self, holds: &Holds) -> Result<(), SinkError> {
        self.0.send(holds.buttons().collect()).unwrap();
        Ok(())
    }
}

fn check(c: &mut Client, op: u8, body: &[u8], expected: Status) {
    c.write_all(&control_request(op, b"test-only", body))
        .unwrap();
    let mut head = [0; 12];
    c.read_exact(&mut head).unwrap();
    assert_eq!(
        &head[..8],
        &[b'V', b'P', b'C', b'R', 1, op, expected as u8, 0]
    );
    let len = u32::from_be_bytes(head[8..].try_into().unwrap());
    assert!(len <= 16384);
    let mut bytes = vec![0; len as usize];
    c.read_exact(&mut bytes).unwrap();
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap().is_object());
}

#[test]
fn shutdown_revocation_or_disconnect_releases_before_another_open() {
    let (endpoint, cfg) = identity();
    for cause in ["stop", "revoke", "disconnect", "idle"] {
        let dir = tempfile::tempdir().unwrap();
        let mut file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        file.write_all(br#"{"version":1,"shared_enabled":true,"phones":[]}"#)
            .unwrap();
        let registry = Registry::open(file.path()).unwrap();
        let (tx, rx) = mpsc::channel();
        let service = Service::new(
            registry.clone(),
            Token::new(b"test-only").unwrap(),
            |addr| addr.ip().is_loopback(),
            move || Ok(Box::new(HeldButton(tx.clone()))),
        );
        let (socket, server) = pair();
        let mut c = connect(Arc::clone(&cfg), socket);
        thread::scope(|scope| {
            let task = scope.spawn(|| endpoint.serve_input(server, &service));
            check(&mut c, 16, &[], Status::Success);
            check(&mut c, 18, &[3, 1], Status::Success);
            assert_eq!(service.state(), ServiceState::Active);
            let (other, peer) = pair();
            let competing = scope.spawn(|| endpoint.serve_input(peer, &service));
            check(&mut connect(Arc::clone(&cfg), other), 16, &[], Status::Busy);
            competing.join().unwrap().unwrap();
            let limit = match cause {
                "stop" => {
                    service.stop();
                    Duration::from_secs(1)
                }
                "revoke" => {
                    c.write_all(&control_request(22, b"test-only", b"synthetic")[..44])
                        .unwrap();
                    std::fs::remove_file(file.path()).unwrap();
                    assert!(registry.reload().is_err());
                    Duration::from_secs(1)
                }
                "disconnect" => {
                    drop(c);
                    Duration::from_secs(1)
                }
                _ => Duration::from_secs(5),
            };
            assert_eq!(rx.recv_timeout(limit).unwrap(), [3]);
            let _ = task.join().unwrap();
            assert!(rx.try_recv().is_err());
            assert_eq!(
                service.state(),
                if cause == "stop" {
                    ServiceState::Stopped
                } else {
                    ServiceState::Ready
                }
            );
        });
    }
}

#[test]
fn deny_source_before_handshake_and_close_on_sink_failure() {
    let (endpoint, cfg) = identity();
    for allow in [false, true] {
        let service = Service::new(
            Registry::legacy(),
            Token::new(b"test-only").unwrap(),
            move |_| allow,
            || Err(SinkError::Failed),
        );
        let (mut socket, server) = pair();
        thread::scope(|scope| {
            let task = scope.spawn(|| endpoint.serve_input(server, &service));
            if allow {
                let mut c = connect(Arc::clone(&cfg), socket);
                check(&mut c, 16, &[], Status::OperationFailed);
                assert_eq!(c.read(&mut [0]).unwrap(), 0);
            } else {
                assert_eq!(socket.read(&mut [0]).unwrap(), 0);
            }
            task.join().unwrap().unwrap();
        });
    }
}

#[test]
fn lost_connection_stops_long_text_between_completed_groups() {
    struct Paused(mpsc::Sender<usize>, mpsc::Receiver<()>);
    impl Sink for Paused {
        fn dispatch(&mut self, event: Event<'_>) -> Result<(), SinkError> {
            let Event::Text(text) = event else {
                panic!("unexpected event")
            };
            self.0.send(text.chars().count()).unwrap();
            self.1.recv_timeout(Duration::from_secs(2)).unwrap();
            Ok(())
        }
        fn release(&mut self, _: &Holds) -> Result<(), SinkError> {
            Ok(())
        }
    }
    let (arrived, read) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let only = std::sync::Mutex::new(Some(Paused(arrived, wait)));
    let service = Service::new(
        Registry::legacy(),
        Token::new(b"test-only").unwrap(),
        |_| true,
        move || Ok(Box::new(only.lock().unwrap().take().unwrap())),
    );
    let (endpoint, cfg) = identity();
    let (socket, server) = pair();
    let mut client = connect(cfg, socket);
    thread::scope(|scope| {
        let worker = scope.spawn(|| endpoint.serve_input(server, &service));
        check(&mut client, 16, &[], Status::Success);
        client
            .write_all(&control_request(22, b"test-only", b"abcdefgh"))
            .unwrap();
        assert_eq!(read.recv_timeout(Duration::from_secs(2)).unwrap(), 4);
        client.sock.shutdown(std::net::Shutdown::Both).unwrap();
        release.send(()).unwrap();
        let _ = worker.join().unwrap();
        assert!(read.try_recv().is_err());
    });
}

#[test]
fn a_failed_release_denies_close_success_and_latches_admission_closed() {
    struct Fault(bool);
    impl Sink for Fault {
        fn dispatch(&mut self, _: Event<'_>) -> Result<(), SinkError> {
            if self.0 {
                panic!("synthetic dispatch panic");
            }
            Ok(())
        }
        fn release(&mut self, holds: &Holds) -> Result<(), SinkError> {
            assert_eq!(holds.buttons().collect::<Vec<_>>(), [1]);
            Err(SinkError::Failed)
        }
    }
    let (endpoint, cfg) = identity();
    for panic in [false, true] {
        let service = Service::new(
            Registry::legacy(),
            Token::new(b"test-only").unwrap(),
            |_| true,
            move || Ok(Box::new(Fault(panic))),
        );
        let (socket, server) = pair();
        let mut c = connect(Arc::clone(&cfg), socket);
        thread::scope(|scope| {
            let task = scope.spawn(|| endpoint.serve_input(server, &service));
            check(&mut c, 16, &[], Status::Success);
            if panic {
                c.write_all(&control_request(18, b"test-only", &[1, 1]))
                    .unwrap();
                assert!(task.join().is_err());
            } else {
                check(&mut c, 18, &[1, 1], Status::Success);
                check(&mut c, 21, &[], Status::OperationFailed);
                assert!(task.join().unwrap().is_err());
            }
        });
        assert_eq!(service.state(), ServiceState::ReleaseUnconfirmed);
        service.stop();
        assert_eq!(service.state(), ServiceState::ReleaseUnconfirmed);
        let (mut other, peer) = pair();
        endpoint.serve_input(peer, &service).unwrap();
        assert_eq!(other.read(&mut [0]).unwrap(), 0);
    }
}

#[test]
fn a_panicking_factory_cannot_reopen_the_service() {
    let (endpoint, cfg) = identity();
    let service = Service::new(
        Registry::legacy(),
        Token::new(b"test-only").unwrap(),
        |_| true,
        || panic!("synthetic factory failure"),
    );
    let (socket, server) = pair();
    let mut client = connect(cfg, socket);
    thread::scope(|scope| {
        let task = scope.spawn(|| endpoint.serve_input(server, &service));
        client
            .write_all(&control_request(16, b"test-only", &[]))
            .unwrap();
        assert!(task.join().is_err());
    });
    assert_eq!(service.state(), ServiceState::ReleaseUnconfirmed);
}

#[test]
fn a_pipelined_click_cannot_run_after_the_peer_disconnects() {
    struct Pause(mpsc::Sender<()>, mpsc::Receiver<()>);
    impl Sink for Pause {
        fn dispatch(&mut self, _: Event<'_>) -> Result<(), SinkError> {
            self.0.send(()).unwrap();
            self.1.recv_timeout(Duration::from_secs(2)).unwrap();
            Ok(())
        }
        fn release(&mut self, _: &Holds) -> Result<(), SinkError> {
            Ok(())
        }
    }
    let (sent, seen) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let sink = std::sync::Mutex::new(Some(Pause(sent, paused)));
    let service = Service::new(
        Registry::legacy(),
        Token::new(b"test-only").unwrap(),
        |_| true,
        move || Ok(Box::new(sink.lock().unwrap().take().unwrap())),
    );
    let (endpoint, cfg) = identity();
    let (socket, server) = pair();
    let mut client = connect(cfg, socket);
    thread::scope(|scope| {
        let worker = scope.spawn(|| endpoint.serve_input(server, &service));
        check(&mut client, 16, &[], Status::Success);
        let click = control_request(18, b"test-only", &[1, 2]);
        client.write_all(&click.repeat(2)).unwrap();
        seen.recv_timeout(Duration::from_secs(2)).unwrap();
        // Keep reading so the initial reply can still succeed. The next
        // frame already sits inside the same TLS application record.
        client.sock.shutdown(std::net::Shutdown::Write).unwrap();
        resume.send(()).unwrap();
        let _ = worker.join().unwrap();
        assert!(seen.try_recv().is_err());
    });
}
