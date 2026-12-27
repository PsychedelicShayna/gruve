//! Two threads: one looks which window is in front when an order begins, and one carries out the
//! steps, job after job. A series can last a minute, and nobody else may wait for it.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use gruve_desk::{Aim, Desk, DeskStop, Picture};
use gruve_events::{Outcome, Step, UttId, WorkerId};

use crate::words::describe_end;

/// Connects to the desktop. Each thread does that for itself, and again after a failure.
pub type OpenDesk = Arc<dyn Fn() -> Result<Box<dyn Desk>, DeskStop> + Send + Sync>;

/// Work comes for the newest orders only.
const MOST_ORDERS: usize = 32;

/// Looking takes a few milliseconds. If it took longer than this, another window can be in front by
/// then, so what was seen does not count.
const LONGEST_LOOK: Duration = Duration::from_millis(200);

/// The window in front at one moment, as soon as somebody has looked.
#[derive(Clone)]
pub struct WindowAtStart {
    asked_at: Instant,
    /// Empty inside if nobody knows.
    window: Arc<OnceLock<Option<Aim>>>,
}

impl WindowAtStart {
    /// The original lookup is still in time. Never take a fresh look for an old order.
    pub fn pending(&self) -> bool {
        self.window.get().is_none() && self.asked_at.elapsed() < LONGEST_LOOK
    }

    pub fn aim(&self) -> Option<&Aim> {
        self.window.get()?.as_ref()
    }
}

/// How a job ended.
#[derive(Clone, Debug)]
pub struct Ended {
    pub worker: WorkerId,
    pub outcome: Outcome,
    /// One or two sentences for the assistant.
    pub report: String,
    /// Their files belong to whoever gets this. They can show anything that was on the screen.
    pub pictures: Vec<Picture>,
}

type Tell = dyn Fn(Ended) + Send + Sync;

struct Job {
    worker: WorkerId,
    steps: Vec<Step>,
    /// The orders that it may be for, the most likely one first, with the window of each.
    orders: Vec<(UttId, Option<WindowAtStart>)>,
    given_at: Instant,
    stop: Arc<AtomicBool>,
    /// Gone once it was used.
    tell: Option<Arc<Tell>>,
}

impl Job {
    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn find_newest_order(&self) -> Option<UttId> {
        self.orders.iter().map(|(order, _)| *order).max()
    }

    fn end(&mut self, outcome: Outcome, report: String, pictures: Vec<Picture>) {
        if let Some(tell) = self.tell.take() {
            tell(Ended {
                worker: self.worker,
                outcome,
                report,
                pictures,
            });
        }
    }
}

/// Whoever waits for a job learns of its end, also if the thread that does the work is gone.
impl Drop for Job {
    fn drop(&mut self) {
        let report = "The part of GRUVE that presses keys has failed. Some of it may be done.";
        self.end(Outcome::Failed, report.to_owned(), Vec::new());
    }
}

pub struct Hands {
    looks: Sender<WindowAtStart>,
    jobs: Sender<Job>,
    tell: Arc<Tell>,
    /// The window in front when each order began.
    seen: BTreeMap<UttId, WindowAtStart>,
    /// One for all jobs that a worker has got since it was last stopped.
    stops: HashMap<WorkerId, Arc<AtomicBool>>,
    /// Closed as soon as the thread that does the work has ended.
    end: Receiver<()>,
}

impl Hands {
    /// `tell` gets the end of every job, also of a stopped one. It comes from the thread that does
    /// the work, or from inside `begin` if that thread is gone. So it must return at once, must not
    /// wait for whoever calls `begin`, and must not panic. While the display does not answer, no job
    /// ends.
    pub fn new(open: OpenDesk, tell: impl Fn(Ended) + Send + Sync + 'static) -> Hands {
        let (looks, to_look) = channel();
        let (jobs, to_do) = channel();
        let (until_end, end) = channel::<()>();
        let open_to_look = Arc::clone(&open);
        thread::spawn(move || look_at_windows(&open_to_look, &to_look));
        thread::spawn(move || {
            let _until_end = until_end;
            work(&open, &to_do);
        });
        Hands {
            looks,
            jobs,
            tell: Arc::new(tell),
            seen: BTreeMap::new(),
            stops: HashMap::new(),
            end,
        }
    }

    /// An order begins. Whatever it wants done is meant for the window that is in front now, or that
    /// comes to the front before the display answers, which counts for 0.2 s.
    pub fn note_window(&mut self, order: UttId) {
        self.remember(order, self.look());
    }

    /// A spoken order may only be recognised as such after the person has moved on.
    pub fn look(&self) -> WindowAtStart {
        let seen = WindowAtStart {
            asked_at: Instant::now(),
            window: Arc::default(),
        };
        // If this fails, the thread has ended, and the job will find nothing.
        let _ = self.looks.send(seen.clone());
        seen
    }

    pub fn target(&self, order: UttId) -> Option<WindowAtStart> {
        self.seen.get(&order).cloned()
    }

    pub fn remember(&mut self, order: UttId, seen: WindowAtStart) {
        self.seen.insert(order, seen);
        while self.seen.len() > MOST_ORDERS {
            self.seen.pop_first();
        }
    }

    /// Returns at once. If nobody can tell for which of several orders this is, they are all named.
    /// Then it is only done if they began in the same window.
    pub fn begin(&mut self, worker: WorkerId, orders: &[UttId], steps: Vec<Step>) {
        let find_seen = |order: &UttId| (*order, self.seen.get(order).cloned());
        let job = Job {
            worker,
            steps,
            orders: orders.iter().map(find_seen).collect(),
            given_at: Instant::now(),
            stop: Arc::clone(self.stops.entry(worker).or_default()),
            tell: Some(Arc::clone(&self.tell)),
        };
        // If this fails, the job is dropped and says so.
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

    /// Ends everything and waits until every job has told its end, so that no picture is written
    /// afterwards. Returns whether that is so. A display that does not answer can keep it waiting.
    pub fn finish(mut self, longest: Duration) -> bool {
        self.stop_all();
        // Without a sender, the thread ends behind its last job.
        self.jobs = channel().0;
        self.end.recv_timeout(longest) == Err(RecvTimeoutError::Disconnected)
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

fn look_at_windows(open: &OpenDesk, looks: &Receiver<WindowAtStart>) {
    let mut desk = None;
    for seen in looks {
        let is_connected = desk.is_some();
        let mut aim = look(&mut desk, open);
        if aim.is_none() && is_connected {
            aim = look(&mut desk, open);
        }
        let is_in_time = seen.asked_at.elapsed() < LONGEST_LOOK;
        let _ = seen.window.set(aim.filter(|_| is_in_time));
    }
}

/// When the person last used the keyboard or the mouse during a series, and whose series it was.
struct TakenOver {
    at: Instant,
    order: Option<UttId>,
}

impl TakenOver {
    /// They want to do it themselves now. That goes for what waited already and for whatever else
    /// that order still leads to, but not for a newer one.
    fn forbids(&self, job: &Job) -> bool {
        job.given_at <= self.at || job.find_newest_order() <= self.order
    }
}

fn work(open: &OpenDesk, jobs: &Receiver<Job>) {
    let mut desk = None;
    let mut taken_over: Option<TakenOver> = None;
    for mut job in jobs {
        let done = match &taken_over {
            Some(it) if !job.is_stopped() && it.forbids(&job) => Err(decline(TAKEN_OVER)),
            _ => carry_out(&mut desk, open, &job),
        };
        if let Err(NotDone::Ended(DeskStop::PersonActed { .. })) = done {
            taken_over = Some(TakenOver {
                at: Instant::now(),
                order: job.find_newest_order(),
            });
        }
        let (outcome, report, pictures) = match done {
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
        job.end(outcome, report, pictures);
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

fn decline(why: &str) -> NotDone {
    NotDone::Declined(format!("{why} Nothing was done."))
}

const TAKEN_OVER: &str = "The person has used the keyboard or the mouse since they ordered this, so only a new order can do more.";

const STOPPED: NotDone = NotDone::Ended(DeskStop::Stopped { done: 0 });

/// The number of a closed window can be used again.
fn is_same_window(one: &Aim, other: &Aim) -> bool {
    one.window == other.window
        && one.process == other.process
        && one.program == other.program
        && one.class == other.class
}

/// The window that was in front when the order began. If it can be for several, they have to agree.
fn find_meant(job: &Job) -> Result<Aim, NotDone> {
    let mut windows = Vec::new();
    for (_, seen) in &job.orders {
        windows.push(wait_for_window(job, seen.as_ref())?);
    }
    let several = "This can be for more than one order, and they began in different windows.";
    let mut windows = windows.into_iter();
    let meant = windows.next().ok_or_else(|| decline(UNKNOWN))?;
    match windows.all(|it| is_same_window(&it, &meant)) {
        true => Ok(meant),
        false => Err(decline(&format!(
            "{several} Ask them to repeat the one for the window in front."
        ))),
    }
}

const UNKNOWN: &str = "GRUVE does not know which window was in front when the order began.";

fn wait_for_window(job: &Job, seen: Option<&WindowAtStart>) -> Result<Aim, NotDone> {
    let seen = seen.ok_or_else(|| decline(UNKNOWN))?;
    while seen.pending() {
        if job.is_stopped() {
            return Err(STOPPED);
        }
        thread::sleep(Duration::from_millis(5));
    }
    let window = seen.window.get().cloned().flatten();
    window.ok_or_else(|| decline(UNKNOWN))
}

/// Focus can change while a series waits.
fn check(desk: &dyn Desk, meant: &Aim, job: &Job) -> Result<Aim, NotDone> {
    let now = desk
        .aim()
        .filter(|now| is_same_window(now, meant))
        .ok_or_else(|| {
            decline("The window that was in front when the order began is not in front any more.")
        })?;
    if job.is_stopped() {
        return Err(STOPPED);
    }
    if (meant.asks_password || now.asks_password)
        && job
            .steps
            .iter()
            .any(|step| matches!(step, Step::Key { .. } | Step::Text { .. }) && !does_nothing(step))
    {
        return Err(decline(
            "The terminal may be waiting for a password. No keys or text were sent.",
        ));
    }
    Ok(now)
}

/// Whether nobody could notice that this step was done.
fn does_nothing(step: &Step) -> bool {
    match step {
        Step::Wait { .. } => true,
        Step::Key { times, .. } => *times == 0,
        Step::Scroll { lines } => *lines == 0,
        Step::Text { text } => text.is_empty(),
        Step::Picture | Step::Click { .. } => false,
    }
}

fn carry_out(
    desk: &mut Option<Box<dyn Desk>>,
    open: &OpenDesk,
    job: &Job,
) -> Result<Vec<Picture>, NotDone> {
    if job.is_stopped() {
        return Err(STOPPED);
    }
    let meant = find_meant(job)?;
    // It comes back only if it still works. A lost connection also finds no window.
    let mut desk_now = match desk.take() {
        Some(desk) => desk,
        None => open().map_err(|why| decline(&format!("It failed: {why}.")))?,
    };
    let mut now = check(&*desk_now, &meant, job)?;
    // Both parts together have to be possible, before anything is done.
    desk_now.check(&job.steps)?;

    // A wait can be long enough for the window to become something else.
    let waits = job.steps.iter().take_while(|it| does_nothing(it)).count();
    let (waits, others) = job.steps.split_at(waits);
    if !waits.is_empty() {
        desk_now.run(&now, waits, &job.stop)?;
        now = check(&*desk_now, &meant, job)?;
    }
    let pictures = match others.is_empty() {
        true => Vec::new(),
        false => desk_now.run(&now, others, &job.stop)?,
    };
    *desk = Some(desk_now);
    Ok(pictures)
}
