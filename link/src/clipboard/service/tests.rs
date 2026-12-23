use super::*;
use crate::{
    Token,
    phones::{Registry, Scope},
};
use std::sync::{Arc, mpsc};

fn owner() -> (Registry, Permit) {
    let registry = Registry::legacy();
    let t = Token::new(b"fixture").unwrap();
    let permit = registry.authorize(Scope::Audio, &t.0, &t).unwrap();
    (registry, permit)
}

struct Fake<C, P>(C, P);
impl<C, P> Backend for Fake<C, P>
where
    C: FnMut(&str) -> Result<(), Failed> + Send,
    P: FnMut(PasteMethod, Option<&str>) -> Result<(), Failed> + Send,
{
    fn copy(&mut self, text: &str) -> Result<(), Failed> {
        self.0(text)
    }
    fn paste(&mut self, method: PasteMethod, text: Option<&str>) -> Result<(), Failed> {
        self.1(method, text)
    }
}

fn make(
    copy: impl FnMut(&str) -> Result<(), Failed> + Send + 'static,
    paste: impl FnMut(PasteMethod, Option<&str>) -> Result<(), Failed> + Send + 'static,
) -> Service {
    Service::new(PasteMethod::CtrlShiftV, Fake(copy, paste)).unwrap()
}
fn req(method: PasteMethod, text: &str) -> Request {
    Request {
        method,
        text: text.into(),
    }
}

#[test]
fn default_chord_clipboard_only_and_status_after_copy() {
    let (_r, p) = owner();
    let (tx, rx) = mpsc::channel();
    let service = make(
        |s| if s == "fail" { Err(Failed) } else { Ok(()) },
        move |m, t| {
            assert!(t.is_none());
            tx.send(m).unwrap();
            if m == PasteMethod::PlainP {
                Err(Failed)
            } else {
                Ok(())
            }
        },
    );
    for (method, text, expected) in [
        (PasteMethod::Default, "fail", Reply::SetFailed),
        (PasteMethod::Default, "", Reply::Success),
        (PasteMethod::PlainP, "x", Reply::PasteFailed),
        (PasteMethod::ClipboardOnly, "x", Reply::Success),
        (PasteMethod::Type, &"x".repeat(4097), Reply::PasteFailed),
    ] {
        assert_eq!(service.apply(&p, req(method, text)), expected);
    }
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [PasteMethod::CtrlShiftV, PasteMethod::PlainP]
    );
}

#[test]
fn revocation_before_copy_and_after_copy_have_distinct_statuses() {
    let (r, p) = owner();
    let mut registry = Some(r);
    let service = make(
        move |_| {
            drop(registry.take());
            Ok(())
        },
        |_, _| panic!("paste after revoke"),
    );
    assert_eq!(
        service.apply(&p, req(PasteMethod::CtrlV, "x")),
        Reply::PasteFailed
    );
    assert_eq!(
        service.apply(&p, req(PasteMethod::CtrlV, "x")),
        Reply::Rejected(Rejection::Auth)
    );
}

#[test]
fn release_does_not_wait_for_copy_and_queued_copy_rechecks_ownership() {
    let (_r, p) = owner();
    let (other, q) = owner();
    let (copied, started) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let service = make(
        move |_| {
            copied.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
            Ok(())
        },
        |_, _| Ok(()),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| service.apply(&p, req(PasteMethod::CtrlV, "one")));
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(service.try_input(|| ()).is_none());
        let second = scope.spawn(|| service.apply(&q, req(PasteMethod::CtrlV, "two")));
        service.release_input(|| drop(other));
        resume.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Reply::Success);
        assert_eq!(second.join().unwrap(), Reply::Rejected(Rejection::Auth));
        assert!(started.try_recv().is_err());
    });
}

#[test]
fn a_waiting_release_runs_before_another_unicode_group() {
    let (_r, p) = owner();
    let (started, wait) = mpsc::channel();
    let (resume, blocked) = mpsc::channel();
    let order = Arc::new(Mutex::new(Vec::new()));
    let trace = Arc::clone(&order);
    let service = make(
        |_| Ok(()),
        move |method, text| {
            assert_eq!(method, PasteMethod::Type);
            let len = text.unwrap().chars().count();
            trace.lock().unwrap().push(len);
            if len == 32 {
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            Ok(())
        },
    );
    std::thread::scope(|scope| {
        let typing = scope.spawn(|| service.apply(&p, req(PasteMethod::Type, &"🌊".repeat(33))));
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        scope.spawn(|| service.release_input(|| order.lock().unwrap().push(0)));
        let end = Instant::now() + Duration::from_secs(2);
        while service.keys.queue.lock().unwrap().releases == 0 {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        resume.send(()).unwrap();
        assert_eq!(typing.join().unwrap(), Reply::Success);
    });
    assert_eq!(*order.lock().unwrap(), [32, 0, 1]);
}

#[test]
fn revocation_during_typing_prevents_the_next_group() {
    let (r, p) = owner();
    let mut registry = Some(r);
    let service = make(
        |_| Ok(()),
        move |_, part| {
            assert_eq!(part.unwrap().len(), 32);
            drop(registry.take().unwrap());
            Ok(())
        },
    );
    assert_eq!(
        service.apply(&p, req(PasteMethod::Type, &"x".repeat(4096))),
        Reply::PasteFailed
    );
}
