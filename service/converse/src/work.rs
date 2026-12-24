//! The jobs that the assistant gives away. There are no workers yet, so only jobs that consist of
//! exact steps are done: GRUVE presses the keys itself.

use std::collections::{HashMap, VecDeque};
use std::fs;

use gruve_events::{Event, Outcome, Step, UttId, WorkerId};
use gruve_steps::{Ended, Hands, OpenDesk};
use tokio::sync::mpsc;

use crate::clock::Clock;
use crate::complain::complain;
use crate::handle::{Arrived, Input};

pub const NO_WORKERS: &str = "There are no workers yet. Nothing was done. GRUVE can only do exact steps, with an empty task.";
const NO_DESKTOP: &str = "GRUVE has no desktop here to press keys on. Nothing was done.";

pub struct Work {
    /// Nothing where there is no desktop.
    hands: Option<Hands>,
    /// The events that led to the jobs of each worker, oldest first. Its jobs end in this order.
    begun: HashMap<WorkerId, VecDeque<u64>>,
}

fn fail(worker: WorkerId, why: &str) -> Event {
    Event::WorkerDone {
        worker,
        outcome: Outcome::Failed,
        report: why.to_owned(),
        aloud: None,
    }
}

/// Nobody can look at them yet, and they can show anything that was on the screen.
fn delete_pictures(ended: &Ended) -> &'static str {
    for picture in &ended.pictures {
        if let Err(why) = fs::remove_file(&picture.png) {
            complain("deleting a picture", why);
        }
    }
    match ended.pictures.is_empty() {
        true => "",
        false => " There is no worker yet who could look at the picture, so nobody has seen it.",
    }
}

impl Work {
    pub fn new(
        desktop: Option<OpenDesk>,
        inputs: mpsc::WeakUnboundedSender<Arrived>,
        clock: Clock,
    ) -> Work {
        let tell = move |ended| {
            if let Some(inputs) = inputs.upgrade() {
                let at_ms = clock.now_ms();
                let input = Input::Worked(ended);
                // If this fails, the conversation has ended.
                let _ = inputs.send(Arrived { input, at_ms });
            }
        };
        Work {
            hands: desktop.map(|open| Hands::new(open, tell)),
            begun: HashMap::new(),
        }
    }

    /// An order begins. Its steps are meant for the window that is in front now.
    pub fn note_window(&mut self, order: UttId) {
        if let Some(hands) = &mut self.hands {
            hands.note_window(order);
        }
    }

    /// Returns the end of the job if it is known at once. Otherwise it arrives as an input.
    pub fn begin(
        &mut self,
        worker: WorkerId,
        order: UttId,
        task: &str,
        steps: Vec<Step>,
        cause: u64,
    ) -> Option<Event> {
        // The steps only prepare the task. Without somebody to do it, they would be for nothing.
        if !task.trim().is_empty() || steps.is_empty() {
            return Some(fail(worker, NO_WORKERS));
        }
        let Some(hands) = &mut self.hands else {
            return Some(fail(worker, NO_DESKTOP));
        };
        hands.begin(worker, order, steps);
        self.begun.entry(worker).or_default().push_back(cause);
        None
    }

    pub fn stop(&mut self, worker: WorkerId) {
        if let Some(hands) = &mut self.hands {
            hands.stop(worker);
        }
    }

    pub fn stop_all(&mut self) {
        if let Some(hands) = &mut self.hands {
            hands.stop_all();
        }
    }

    /// Returns what the machine has to know, with the event that led to the job.
    pub fn note_end(&mut self, ended: Ended) -> Option<(Event, u64)> {
        let about_pictures = delete_pictures(&ended);
        let begun = self.begun.get_mut(&ended.worker)?;
        let cause = begun.pop_front()?;
        if begun.is_empty() {
            self.begun.remove(&ended.worker);
        }
        let event = Event::WorkerDone {
            worker: ended.worker,
            outcome: ended.outcome,
            report: ended.report + about_pictures,
            aloud: None,
        };
        Some((event, cause))
    }

    pub fn is_busy(&self) -> bool {
        !self.begun.is_empty()
    }
}
