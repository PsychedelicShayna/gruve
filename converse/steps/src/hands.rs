//! Two threads: one looks which window is in front when an order begins, and one carries out the
//! steps, job after job. A series can last a minute, and nobody else may wait for it.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use gruve_desk::{Aim, Desk, DeskStop, Picture};
use gruve_events::{Outcome, Step, UttId, WorkerId};

use crate::words::{describe_end, find_objection};

/// Connects to the desktop. Each thread does that for itself, and again after a failure.
pub type OpenDesk = Arc<dyn Fn() -> Result<Box<dyn Desk>, DeskStop> + Send + Sync>;

/// Work comes for the newest orders only.
const MOST_ORDERS: usize = 32;

/// Looking takes a few milliseconds. After this, the desktop does not answer.
const LONGEST_LOOK: Duration = Duration::from_secs(1);

/// The window in front at one moment, as soon as somebody has looked.
type Seen = Arc<OnceLock<Option<Aim>>>;

/// How a job ended.
#[derive(Clone, Debug)]
pub struct Ended {
    pub worker: WorkerId,
    pub outcome: Outcome,
    /// One sentence for the assistant.
    pub report: String,
    /// Their files belong to whoever gets this. They can show anything that was on the screen.
    pub pictures: Vec<Picture>,
}

struct Job {
    worker: WorkerId,
    steps: Vec<Step>,
    seen: Option<Seen>,
    stop: Arc<AtomicBool>,
}

pub struct Hands {
    looks: Sender<Seen>,
    jobs: Sender<Job>,
    /// The window in front when each order began.
    seen: BTreeMap<UttId, Seen>,
    /// One for all jobs that a worker has got since it was last stopped.
    stops: HashMap<WorkerId, Arc<AtomicBool>>,
}

impl Hands {
    /// `tell` gets the end of every job, also of a stopped one, on the thread that did it.
    pub fn new(open: OpenDesk, tell: impl Fn(Ended) + Send + 'static) -> Hands {
        let (looks, to_look) = channel();
        let (jobs, to_do) = channel();
        let open_to_look = Arc::clone(&open);
        thread::spawn(move || look_at_windows(&open_to_look, &to_look));
        thread::spawn(move || work(&open, &to_do, tell));
        Hands {
            looks,
            jobs,
            seen: BTreeMap::new(),
            stops: HashMap::new(),
        }
    }

    /// An order begins. Whatever it wants done is meant for the window that is in front now.
    pub fn note_window(&mut self, order: UttId) {
        let seen = Seen::default();
        // If this fails, the thread has ended, and the job will find nothing.
        let _ = self.looks.send(Arc::clone(&seen));
        self.seen.insert(order, seen);
        while self.seen.len() > MOST_ORDERS {
            self.seen.pop_first();
        }
    }

    /// Returns at once.
    pub fn begin(&mut self, worker: WorkerId, order: UttId, steps: Vec<Step>) {
        let job = Job {
            worker,
            steps,
            seen: self.seen.get(&order).cloned(),
            stop: Arc::clone(self.stops.entry(worker).or_default()),
        };
        let _ = self.jobs.send(job);
    }

    /// Ends what this worker does, and what still waits.
    pub fn stop(&mut self, worker: WorkerId) {
        if let Some(stop) = self.stops.remove(&worker) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn stop_all(&mut self) {
        for (_, stop) in self.stops.drain() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// The desk also finds nothing when its connection is lost, so it is opened anew for the next try.
fn look(desk: &mut Option<Box<dyn Desk>>, open: &OpenDesk) -> Option<Aim> {
    if desk.is_none() {
        *desk = open().ok();
    }
    let aim = desk.as_ref()?.aim();
    if aim.is_none() {
        *desk = None;
    }
    aim
}

fn look_at_windows(open: &OpenDesk, looks: &Receiver<Seen>) {
    let mut desk = None;
    for seen in looks {
        let is_connected = desk.is_some();
        let mut aim = look(&mut desk, open);
        if aim.is_none() && is_connected {
            aim = look(&mut desk, open);
        }
        let _ = seen.set(aim);
    }
}

fn work(open: &OpenDesk, jobs: &Receiver<Job>, tell: impl Fn(Ended)) {
    let mut desk = None;
    for job in jobs {
        let (outcome, report, pictures) = match carry_out(&mut desk, open, &job) {
            Ok(pictures) => {
                let (outcome, report) = describe_end(&job.steps, &Ok(()));
                (outcome, report, pictures)
            }
            Err(NotDone::Ended(stop)) => {
                if matches!(stop, DeskStop::Failed(_)) {
                    desk = None;
                }
                let (outcome, report) = describe_end::<()>(&job.steps, &Err(stop));
                (outcome, report, Vec::new())
            }
            Err(NotDone::Declined(why)) => (Outcome::Failed, why, Vec::new()),
        };
        tell(Ended {
            worker: job.worker,
            outcome,
            report,
            pictures,
        });
    }
}

enum NotDone {
    /// Nothing was done, and this says why.
    Declined(String),
    Ended(DeskStop),
}

impl From<DeskStop> for NotDone {
    fn from(stop: DeskStop) -> NotDone {
        NotDone::Ended(stop)
    }
}

/// The window that was in front when the order began.
fn wait_until_seen(seen: &Seen) -> Option<Aim> {
    let started = Instant::now();
    while seen.get().is_none() && started.elapsed() < LONGEST_LOOK {
        thread::sleep(Duration::from_millis(5));
    }
    seen.get().cloned().flatten()
}

fn carry_out(
    desk: &mut Option<Box<dyn Desk>>,
    open: &OpenDesk,
    job: &Job,
) -> Result<Vec<Picture>, NotDone> {
    let decline = |why: &str| NotDone::Declined(format!("{why} Nothing was done."));
    if job.stop.load(Ordering::Relaxed) {
        return Err(DeskStop::Stopped { done: 0 }.into());
    }
    let Some(meant) = job.seen.as_ref().and_then(wait_until_seen) else {
        return Err(decline(
            "GRUVE does not know which window was in front when the order began.",
        ));
    };

    let mut desk_now = match desk.take() {
        Some(desk) => desk,
        None => open()?,
    };
    // A closed window's number is used again, perhaps for another program. And a password prompt can
    // have appeared since the order began, so what counts is how the window is now.
    let now = desk_now.aim();
    let is_meant = |now: &Aim| now.window == meant.window && now.process == meant.process;
    let Some(now) = now.filter(is_meant) else {
        // The connection can be lost too, so it is not kept.
        return Err(decline(
            "The window that was in front when the order began is not in front any more.",
        ));
    };
    if let Some(why) = find_objection(&job.steps, &now) {
        *desk = Some(desk_now);
        return Err(NotDone::Declined(why));
    }
    let end = desk_now.run(&now, &job.steps, &job.stop);
    *desk = Some(desk_now);
    Ok(end?)
}
