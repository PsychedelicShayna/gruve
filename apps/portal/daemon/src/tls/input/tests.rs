use super::*;
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

#[derive(Default)]
struct Trace {
    events: Vec<String>,
    released: Vec<(u16, u8)>,
    buttons: Vec<u8>,
    closed: usize,
}
struct Fake {
    log: Rc<RefCell<Trace>>,
    panic_at: usize,
    fail_at: usize,
}
impl Sink for Fake {
    fn dispatch(&mut self, event: Event<'_>) -> Result<(), SinkError> {
        let verb = |operation| match operation {
            Operation::Press => "press",
            Operation::Release => "release",
            Operation::Tap => "tap",
        };
        let name = match event {
            Event::Button { button, operation } => format!("{} button {button}", verb(operation)),
            Event::Key {
                id,
                modifiers,
                operation,
            } => format!("{} key {id} {modifiers}", verb(operation)),
            Event::Move { x, y } => format!("move {x} {y}"),
            Event::Text(text) => format!("text {text}"),
            Event::Action(_) => "action".into(),
        };
        let mut log = self.log.borrow_mut();
        log.events.push(name);
        if self.panic_at == log.events.len() {
            panic!("synthetic adapter crash");
        }
        if self.fail_at == log.events.len() {
            return Err(SinkError::Failed);
        }
        Ok(())
    }
    fn release(&mut self, holds: &Holds) -> Result<(), SinkError> {
        let mut log = self.log.borrow_mut();
        log.released.extend(holds.keys());
        log.buttons.extend(holds.buttons());
        log.closed += 1;
        Ok(())
    }
    fn allows_action(&self, name: &str) -> bool {
        name == "allowed"
    }
}

fn session(panic_at: usize, fail_at: usize) -> (Session, Rc<RefCell<Trace>>) {
    let log = Rc::default();
    let sink = Box::new(Fake {
        log: Rc::clone(&log),
        panic_at,
        fail_at,
    });
    (
        Session {
            sink,
            holds: Holds::default(),
            closed: false,
        },
        log,
    )
}

fn key(key: u16, modifiers: u8, action: u8) -> Request {
    Request::Key {
        key,
        modifiers,
        action,
    }
}
fn button(button: u8, action: u8) -> Request {
    Request::Button { button, action }
}

#[test]
fn panic_and_error_release_uncertain_and_prior_holds_once() {
    for crash in [true, false] {
        let (mut session, log) = if crash { session(3, 0) } else { session(0, 3) };
        let result = catch_unwind(AssertUnwindSafe(move || {
            session.handle(key(1, 5, 1), || true)?;
            session.handle(button(1, 1), || true)?;
            session.handle(button(2, 2), || true)
        }));
        if crash {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap(), Err(Reject::Sink(SinkError::Failed)));
        }
        let trace = log.borrow();
        assert_eq!(trace.closed, 1);
        assert_eq!(trace.released, [(1, 5)]);
        assert_eq!(trace.buttons, [1, 2]);
    }
}

#[test]
fn release_preserves_original_modifiers_and_taps_keep_hold() {
    let (mut s, log) = session(0, 0);
    for event in [
        key(184, 15, 1),
        key(184, 1, 1),
        key(184, 3, 0),
        key(184, 0, 2),
        key(184, 0, 2),
        button(3, 0),
        button(3, 1),
        button(3, 1),
        button(3, 0),
    ] {
        s.handle(event, || true).unwrap();
    }
    s.close().unwrap();
    drop(s);
    let trace = log.borrow();
    assert_eq!(
        trace.events,
        [
            "press key 184 15",
            "tap key 184 3",
            "release key 184 15",
            "press button 3",
            "release button 3"
        ]
    );
    assert!(trace.released.is_empty() && trace.buttons.is_empty());
    assert_eq!(trace.closed, 1);
}

#[test]
fn validate_logical_events_before_dispatch() {
    let (mut s, log) = session(0, 0);
    for event in [
        key(0, 0, 0),
        key(185, 0, 0),
        key(1, 16, 0),
        key(1, 0, 3),
        button(0, 0),
        button(8, 2),
        button(4, 1),
        button(3, 3),
        Request::Move { x: 2049, y: 0 },
        Request::Move { x: 0, y: -2049 },
        Request::Open,
    ] {
        assert!(matches!(s.handle(event, || true), Err(Reject::Invalid(_))));
    }
    assert_eq!(
        s.handle(Request::Action("other".into()), || true),
        Err(Reject::UnknownAction)
    );
    assert_eq!(s.handle(button(1, 1), || false), Err(Reject::Revoked));
    for event in [
        button(7, 2),
        Request::Move { x: -2048, y: 2048 },
        Request::Action("allowed".into()),
        button(2, 1),
    ] {
        s.handle(event, || true).unwrap();
    }
    assert!(matches!(
        s.handle(button(2, 2), || true),
        Err(Reject::Invalid(_))
    ));
    drop(s);
    let trace = log.borrow();
    assert_eq!(
        trace.events,
        [
            "tap button 7",
            "move -2048 2048",
            "action",
            "press button 2"
        ]
    );
    assert_eq!(trace.buttons, [2]);
}

#[test]
fn text_is_bounded_by_scalar_count_and_revoked_at_a_release_barrier() {
    let (mut s, log) = session(0, 0);
    let text = || Request::Text("1é🌊2世界".into());
    let result = s.handle(text(), || log.borrow().events.is_empty());
    assert_eq!(result, Err(Reject::Revoked));
    s.handle(text(), || true).unwrap();
    s.handle(key(1, 0, 1), || true).unwrap();
    assert_eq!(
        s.handle(text(), || true),
        Err(Reject::Sink(SinkError::Failed))
    );
    assert_eq!(
        log.borrow().events,
        ["text 1é🌊2", "text 1é🌊2", "text 世界", "press key 1 0"]
    );
}

#[test]
fn uncertain_tap_merges_original_and_transient_modifiers_for_cleanup() {
    let (mut session, log) = session(0, 2);
    session.handle(key(9, 1, 1), || true).unwrap();
    assert_eq!(
        session.handle(key(9, 4, 0), || true),
        Err(Reject::Sink(SinkError::Failed))
    );
    drop(session);
    let trace = log.borrow();
    assert_eq!(trace.events, ["press key 9 1", "tap key 9 4"]);
    assert_eq!(trace.released, [(9, 5)]);
    assert_eq!(trace.closed, 1);
}
