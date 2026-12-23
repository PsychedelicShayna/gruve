#![cfg(target_os = "linux")]
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use voiceportald::input::{
    Event, Holds, Operation, Sink, SinkError,
    guard::{self, GuardClient},
};

#[derive(Default)]
struct Record {
    keys: Vec<(u16, u8)>,
    buttons: Vec<u8>,
    calls: usize,
    releases: usize,
}

struct Fake {
    log: Arc<Mutex<Record>>,
    fail_dispatch: bool,
    fail_release: bool,
}
impl Sink for Fake {
    fn dispatch(&mut self, event: Event<'_>) -> Result<(), SinkError> {
        self.log.lock().unwrap().calls += 1;
        match event {
            Event::Key {
                id: 1,
                modifiers: 3,
                operation: Operation::Press,
            }
            | Event::Button {
                button: 2,
                operation: Operation::Press,
            }
            | Event::Move { x: -5, y: 124 }
            | Event::Text("Σab🎤")
            | Event::Action("fixture") => (),
            _ => panic!("unexpected event"),
        }
        if self.fail_dispatch {
            Err(SinkError::Busy)
        } else {
            Ok(())
        }
    }
    fn release(&mut self, holds: &Holds) -> Result<(), SinkError> {
        let mut log = self.log.lock().unwrap();
        log.releases += 1;
        log.keys = holds.keys().collect();
        log.buttons = holds.buttons().collect();
        if self.fail_release {
            Err(SinkError::Failed)
        } else {
            Ok(())
        }
    }
    fn allows_action(&self, name: &str) -> bool {
        name == "fixture"
    }
}

fn press(client: &mut GuardClient) -> Result<(), SinkError> {
    client.dispatch(Event::Key {
        id: 1,
        modifiers: 3,
        operation: Operation::Press,
    })?;
    client.dispatch(Event::Button {
        button: 2,
        operation: Operation::Press,
    })
}

// The child receives only a private socket as stdin. Bypass all destructors
// after two acknowledged holds to model abrupt loss of the receiver.
#[test]
fn receiver_exit_without_cleanup() {
    if std::env::var_os("PORTAL_TEST_EXIT").is_none() {
        return;
    }
    let socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    let mut client = GuardClient::connect(socket, |_| false).unwrap();
    press(&mut client).unwrap();
    std::process::exit(23);
}

#[test]
fn abrupt_receiver_exit_releases_every_hold_once() {
    let (client, owner) = UnixStream::pair().unwrap();
    let log = Arc::new(Mutex::new(Record::default()));
    let fake = Fake {
        log: log.clone(),
        fail_dispatch: false,
        fail_release: false,
    };
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "receiver_exit_without_cleanup"])
        .env_clear()
        .env("PORTAL_TEST_EXIT", "1")
        .stdin(Stdio::from(OwnedFd::from(client)))
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let result = guard::serve(owner, Box::new(fake));
    assert_eq!(child.wait().unwrap().code(), Some(23));
    result.unwrap();
    let log = log.lock().unwrap();
    assert_eq!((log.calls, log.releases), (2, 1));
    assert_eq!(log.keys, [(1, 3)]);
    assert_eq!(log.buttons, [2]);
}

#[test]
fn close_waits_for_release_and_uncertain_operations_are_never_replayed() {
    for (fail_dispatch, fail_release) in [(false, false), (true, false), (false, true)] {
        let (client, owner) = UnixStream::pair().unwrap();
        let log = Arc::new(Mutex::new(Record::default()));
        let fake = Fake {
            log: log.clone(),
            fail_dispatch,
            fail_release,
        };
        let task = std::thread::spawn(move || guard::serve(owner, Box::new(fake)));
        let mut client = GuardClient::connect(client, |s| s == "fixture").unwrap();
        if fail_dispatch {
            assert_eq!(press(&mut client), Err(SinkError::Busy));
            assert_eq!(press(&mut client), Err(SinkError::Failed));
        } else {
            client.dispatch(Event::Move { x: -5, y: 124 }).unwrap();
            client.dispatch(Event::Text("Σab🎤")).unwrap();
            client.dispatch(Event::Action("fixture")).unwrap();
            press(&mut client).unwrap();
        }
        assert_eq!(client.release(&Holds::default()).is_err(), fail_release);
        assert_eq!(log.lock().unwrap().releases, 1);
        assert_eq!(task.join().unwrap().is_err(), fail_release);
        let log = log.lock().unwrap();
        assert_eq!(log.calls, if fail_dispatch { 1 } else { 5 });
        assert_eq!(log.keys, [(1, 3)]);
        assert_eq!(log.buttons.len(), usize::from(!fail_dispatch));
    }
}

#[test]
fn partial_command_cannot_skip_release() {
    let (client, owner) = UnixStream::pair().unwrap();
    let mut raw = client.try_clone().unwrap();
    let log = Arc::new(Mutex::new(Record::default()));
    let fake = Fake {
        log: log.clone(),
        fail_dispatch: false,
        fail_release: false,
    };
    let task = std::thread::spawn(move || guard::serve(owner, Box::new(fake)));
    let mut client = GuardClient::connect(client, |_| false).unwrap();
    press(&mut client).unwrap();
    raw.write_all(&[19, 4, 0]).unwrap();
    drop(client);
    drop(raw);
    assert!(task.join().unwrap().is_err());
    let log = log.lock().unwrap();
    assert_eq!((log.calls, log.releases), (2, 1));
    assert_eq!(log.keys, [(1, 3)]);
    assert_eq!(log.buttons, [2]);
}

#[test]
fn lost_press_acknowledgement_prevents_retry_and_requires_reconciliation() {
    let (client, mut owner) = UnixStream::pair().unwrap();
    let task = std::thread::spawn(move || {
        let mut hello = [0; 2];
        owner.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [20, 0]);
        owner.write_all(&[0]).unwrap();
        let mut packet = [0; 6];
        owner.read_exact(&mut packet).unwrap();
        assert_eq!(packet, [19, 4, 0, 1, 3, 1]);
        // No confirmation of the press or cleanup.
    });
    let mut client = GuardClient::connect(client, |_| false).unwrap();
    assert_eq!(press(&mut client), Err(SinkError::Failed));
    assert!(!client.healthy());
    assert_eq!(press(&mut client), Err(SinkError::Failed));
    assert_eq!(client.release(&Holds::default()), Err(SinkError::Failed));
    task.join().unwrap();
}

#[test]
fn a_failed_health_check_can_still_confirm_release() {
    struct Unhealthy(Fake);
    impl Sink for Unhealthy {
        fn healthy(&self) -> bool {
            self.0.log.lock().unwrap().calls == 0
        }
        fn dispatch(&mut self, e: Event<'_>) -> Result<(), SinkError> {
            self.0.dispatch(e)
        }
        fn release(&mut self, h: &Holds) -> Result<(), SinkError> {
            self.0.release(h)
        }
    }
    for fail_release in [false, true] {
        let (client, owner) = UnixStream::pair().unwrap();
        let log = Arc::new(Mutex::new(Record::default()));
        let sink = Unhealthy(Fake {
            log: log.clone(),
            fail_dispatch: false,
            fail_release,
        });
        let task = std::thread::spawn(move || guard::serve(owner, Box::new(sink)));
        let mut client = GuardClient::connect(client, |_| false).unwrap();
        assert_eq!(press(&mut client), Err(SinkError::Failed));
        assert_eq!(client.release(&Holds::default()).is_err(), fail_release);
        assert_eq!(task.join().unwrap().is_err(), fail_release);
        let log = log.lock().unwrap();
        assert_eq!((log.calls, log.releases), (1, 1));
        assert_eq!(log.keys, [(1, 3)]);
        assert!(log.buttons.is_empty());
    }
}
