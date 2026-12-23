//! One serialized VPCL transaction per desktop, using a synchronous adapter.
use super::{PasteMethod, Rejection, Reply, Request};
use crate::phones::Permit;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const TYPE_LIMIT: usize = 4096;
const TYPE_BUDGET: Duration = Duration::from_secs(30);

/// Sanitized failure. Never expose platform diagnostics or user text.
#[derive(Debug, PartialEq, Eq)]
pub struct Failed;

/// Bound copy to ten seconds and each completed chord or group to two.
/// Return only after key-up and modifier restoration. Text is data only.
pub trait Backend: Send {
    fn copy(&mut self, text: &str) -> Result<(), Failed>;
    /// Chords have no text. Type receives at most 32 Unicode scalar values.
    fn paste(&mut self, method: PasteMethod, text: Option<&str>) -> Result<(), Failed>;
}

pub struct Service {
    default: PasteMethod,
    transaction: Mutex<Box<dyn Backend>>,
    keys: Priority,
}

impl Service {
    /// The default must be concrete. Share this service across sources
    /// targeting the same desktop, including any input adapter interlock.
    pub fn new(default: PasteMethod, backend: impl Backend + 'static) -> Option<Self> {
        if default == PasteMethod::Default {
            return None;
        }
        Some(Self {
            default,
            transaction: Mutex::new(Box::new(backend)),
            keys: Priority::default(),
        })
    }

    /// Run one bounded input command if the clipboard is free. Return None
    /// on contention. Never call back into Service from any adapter method.
    pub fn try_input<R>(&self, command: impl FnOnce() -> R) -> Option<R> {
        let _transaction = self.transaction.try_lock().ok()?;
        let _keys = self.keys.try_claim()?;
        Some(command())
    }

    /// End a session with release-only cleanup. Never waits for a copy
    /// or the full typing operation, only an already executing key group
    /// and other release commands. The host must bound these callbacks.
    pub fn release_input<R>(&self, release: impl FnOnce() -> R) -> R {
        let _keys = self.keys.claim(true);
        release()
    }

    pub(crate) fn apply(&self, permit: &Permit, request: Request) -> Reply {
        let method = match request.method {
            PasteMethod::Default => self.default,
            other => other,
        };
        let Ok(mut backend) = self.transaction.lock() else {
            return Reply::SetFailed;
        };
        if !permit.is_valid() {
            return Reply::Rejected(Rejection::Auth);
        }
        if backend.copy(&request.text).is_err() {
            return Reply::SetFailed;
        }
        if method == PasteMethod::ClipboardOnly {
            return Reply::Success;
        }

        // Once copy succeeded, a denied or failed paste is status 6, even
        // if the permit was withdrawn while a group was being dispatched.
        let deadline = Instant::now() + TYPE_BUDGET;
        let mut emit = |part| {
            let _keys = self.keys.claim(false);
            if !permit.is_valid() || Instant::now() >= deadline {
                return Err(Failed);
            }
            backend.paste(method, part)
        };
        if method != PasteMethod::Type {
            if emit(None).is_err() {
                return Reply::PasteFailed;
            }
        } else {
            let mut tail = request.text.as_str();
            if tail.len() > TYPE_LIMIT || !permit.is_valid() {
                return Reply::PasteFailed;
            }
            while !tail.is_empty() {
                let end = tail.char_indices().nth(32).map_or(tail.len(), |(i, _)| i);
                if emit(Some(&tail[..end])).is_err() {
                    return Reply::PasteFailed;
                }
                tail = &tail[end..];
            }
        }
        Reply::Success
    }
}

// A plain mutex can let the typing thread reacquire the lock for every
// chunk ahead of a queued release. Register releases before waiting.
#[derive(Default)]
struct Priority {
    queue: Mutex<Queue>,
    wake: Condvar,
}
#[derive(Default)]
struct Queue {
    active: bool,
    releases: usize,
}
struct Command<'a>(&'a Priority);

impl Priority {
    fn try_claim(&self) -> Option<Command<'_>> {
        let mut state = self.queue.try_lock().ok()?;
        if state.active || state.releases != 0 {
            return None;
        }
        state.active = true;
        Some(Command(self))
    }

    fn claim(&self, release: bool) -> Command<'_> {
        let mut state = self.queue.lock().unwrap();
        if release {
            state.releases += 1;
        }
        while state.active || (!release && state.releases != 0) {
            state = self.wake.wait(state).unwrap();
        }
        if release {
            state.releases -= 1;
        }
        state.active = true;
        Command(self)
    }
}
impl Drop for Command<'_> {
    fn drop(&mut self) {
        self.0.queue.lock().unwrap().active = false;
        self.0.wake.notify_all();
    }
}

#[cfg(test)]
mod tests;
