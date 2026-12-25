//! Spoken orders whose mistakes are being repaired.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use gruve_events::{Event, UttId};
use gruve_spoken_order::Shaper;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::clock::Clock;
use crate::handle::{Arrived, Input};

type Repairing = Pin<Box<dyn Future<Output = Event> + Send>>;

/// Repairs the words of one order. It returns `shaped` or `shape.failed`, and stops when dropped.
pub type Repairer = Box<dyn Fn(UttId, String) -> Repairing + Send + Sync>;

pub fn repair_with(shaper: Shaper) -> Repairer {
    let shaper = Arc::new(shaper);
    Box::new(move |utt, raw| {
        let shaper = Arc::clone(&shaper);
        Box::pin(async move { shaper.shape(utt, &raw).await })
    })
}

pub struct Repairs {
    /// Without one, every order goes out as it was heard.
    repairer: Option<Repairer>,
    inputs: mpsc::WeakUnboundedSender<Arrived>,
    clock: Clock,
    running: HashMap<UttId, AbortHandle>,
}

impl Repairs {
    pub fn new(
        repairer: Option<Repairer>,
        inputs: mpsc::WeakUnboundedSender<Arrived>,
        clock: Clock,
    ) -> Self {
        Self {
            repairer,
            inputs,
            clock,
            running: HashMap::new(),
        }
    }

    /// Returns the answer if it is known at once. Otherwise it arrives as an input.
    pub fn begin(&mut self, utt: UttId, raw: String, cause: u64) -> Option<Event> {
        self.stop(utt);
        let Some(repairer) = &self.repairer else {
            return Some(Event::Shaped { utt, text: raw });
        };

        let repairing = repairer(utt, raw);
        let (inputs, clock) = (self.inputs.clone(), self.clock);
        let task = tokio::spawn(async move {
            let event = repairing.await;
            if let Some(inputs) = inputs.upgrade() {
                let input = Input::Repaired { event, cause };
                let at_ms = clock.now_ms();
                // If this fails, the conversation has ended.
                let _ = inputs.send(Arrived { input, at_ms });
            }
        });
        self.running.insert(utt, task.abort_handle());
        None
    }

    /// Nobody needs the answer any more.
    pub fn stop(&mut self, utt: UttId) {
        if let Some(task) = self.running.remove(&utt) {
            task.abort();
        }
    }
}

impl Drop for Repairs {
    fn drop(&mut self) {
        self.running.values().for_each(AbortHandle::abort);
    }
}
