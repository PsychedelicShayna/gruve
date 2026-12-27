//! The jobs that the assistant gives away. A job can begin with exact steps, which GRUVE does itself,
//! and then have a task for a worker, which gets the pictures that the steps took. So far there is
//! one kind of worker, the scout.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::mem::take;
use std::time::Duration;

use gruve_desk::Picture;
use gruve_events::{Event, Kind, Outcome, Step, UttId, WorkerId};
use gruve_steps::{Ended, Hands, OpenDesk, WindowAtStart};
use gruve_workers::{Job as Task, News, Scout, Setup};
use tokio::sync::mpsc;

use crate::clock::Clock;
use crate::complain::complain;
use crate::handle::{Arrived, Input};
use crate::players::FollowPlayers;

pub const NO_SCOUTS: &str = "There are no scouts here. Nothing was done.";
const ONLY_SCOUTS: &str = "Only a `scout` can do a task so far. The other kinds can only do exact steps, with an empty task. Nothing was done.";
/// A model likes to describe the steps in the task as well. Doing them is quicker than asking again.
const ONLY_STEPS: &str =
    " Only the steps were done, and nobody did anything else that the `task` asks for.";
const NO_DESKTOP: &str = "GRUVE has no desktop here to press keys on. Nothing was done.";
const NOTHING_TO_DO: &str = "There was neither a task nor a step. Nothing was done.";
const NOBODY_LOOKED: &str = " It was only taken, and nobody has seen it.";

/// Encoding a picture takes a moment. If the display does not answer, nobody waits longer than this
/// for it. Pictures that it still leaves behind are deleted at the next start.
const LONGEST_END: Duration = Duration::from_secs(3);

/// A scout that works until it is dropped.
pub trait Worker: Send {
    fn give(&self, task: Task);
}

impl Worker for Scout {
    fn give(&self, task: Task) {
        Scout::give(self, task);
    }
}

/// How a scout tells its news.
pub type Tell = Box<dyn Fn(News) + Send + Sync>;
/// Starts a scout that tells its news to the given function.
pub type ScoutLauncher = Box<dyn Fn(Tell) -> Box<dyn Worker> + Send>;

pub fn launch_scouts(setup: Setup) -> ScoutLauncher {
    Box::new(move |tell| Box::new(Scout::new(setup.clone(), tell)))
}

/// What GRUVE finds on this PC. Nothing of it has to be there.
#[derive(Default)]
pub struct Helpers {
    pub desktop: Option<OpenDesk>,
    pub scouts: Option<ScoutLauncher>,
    pub players: Option<FollowPlayers>,
}

/// What a scout tells. After a stop, news of the one before can still arrive.
pub struct Scouted {
    worker: WorkerId,
    scout: u64,
    news: News,
}

enum Stage {
    /// Its steps are being done.
    Steps,
    /// Only the task is left. `done` is what there is to say about the steps.
    Task {
        done: String,
        pictures: Vec<Vec<u8>>,
    },
    WithScout {
        done: String,
    },
    Ended {
        outcome: Outcome,
        report: String,
    },
}

struct Job {
    /// The event that led to it.
    cause: u64,
    /// Empty if there are only steps.
    task: String,
    /// There was a task beside the steps, for a kind of worker that cannot do one yet.
    is_task_left_out: bool,
    stage: Stage,
}

/// Everything that one worker still has to do. The machine takes the end of a job for the end of all
/// jobs before it, so they end in their order.
struct Known {
    kind: Kind,
    /// The scout and its number.
    scout: Option<(u64, Box<dyn Worker>)>,
    jobs: VecDeque<Job>,
    is_stopped: bool,
}

pub struct Work {
    /// Nothing where there is no desktop.
    hands: Option<Hands>,
    scouts: Option<ScoutLauncher>,
    scouts_started: u64,
    workers: HashMap<WorkerId, Known>,
    inputs: mpsc::WeakUnboundedSender<Arrived>,
    clock: Clock,
}

type Caused = (Event, u64);

/// The pictures for the scout. Their files are deleted, because they can show anything that was on
/// the screen.
fn take_pictures(ended: Ended) -> Vec<Vec<u8>> {
    let read = |picture: Picture| {
        if let Err(why) = fs::remove_file(&picture.png) {
            complain("deleting a picture", why);
        }
        picture.jpeg
    };
    ended.pictures.into_iter().map(read).collect()
}

/// Gives it back if the conversation has ended.
fn send(inputs: &mpsc::WeakUnboundedSender<Arrived>, clock: Clock, input: Input) -> Option<Input> {
    let Some(inputs) = inputs.upgrade() else {
        return Some(input);
    };
    let at_ms = clock.now_ms();
    let sent = inputs.send(Arrived { input, at_ms });
    sent.err().map(|unsent| unsent.0.input)
}

/// The most likely one comes first.
pub fn list_orders(order: UttId, others: Vec<UttId>) -> Vec<UttId> {
    std::iter::once(order).chain(others).collect()
}

impl Work {
    pub fn new(helpers: Helpers, inputs: mpsc::WeakUnboundedSender<Arrived>, clock: Clock) -> Work {
        let to = inputs.clone();
        let tell = move |ended| {
            if let Some(Input::Worked(ended)) = send(&to, clock, Input::Worked(ended)) {
                take_pictures(ended);
            }
        };
        Work {
            hands: helpers.desktop.map(|open| Hands::new(open, tell)),
            scouts: helpers.scouts,
            scouts_started: 0,
            workers: HashMap::new(),
            inputs,
            clock,
        }
    }

    /// An order begins. Its steps are meant for the window that is in front now.
    pub fn note_window(&mut self, order: UttId) {
        if let Some(hands) = &mut self.hands {
            hands.note_window(order);
        }
    }

    pub fn look(&self) -> Option<WindowAtStart> {
        self.hands.as_ref().map(Hands::look)
    }

    pub fn remember(&mut self, order: UttId, target: Option<WindowAtStart>) {
        if let (Some(hands), Some(target)) = (&mut self.hands, target) {
            hands.remember(order, target);
        }
    }

    pub fn target(&self, order: UttId) -> Option<WindowAtStart> {
        self.hands.as_ref()?.target(order)
    }

    /// The first job of a worker.
    pub fn start(&mut self, worker: WorkerId, kind: Kind, job: NewJob) -> Vec<Caused> {
        let known = Known {
            kind,
            scout: None,
            jobs: VecDeque::new(),
            is_stopped: false,
        };
        self.workers.insert(worker, known);
        self.begin(worker, job)
    }

    /// One more. Steps are done at once, but a task waits for the ones before it.
    pub fn begin(&mut self, worker: WorkerId, job: NewJob) -> Vec<Caused> {
        let NewJob {
            orders,
            mut task,
            steps,
            cause,
        } = job;
        let Some(known) = self.workers.get_mut(&worker) else {
            return Vec::new();
        };
        let is_task_left_out =
            known.kind != Kind::Scout && !steps.is_empty() && !task.trim().is_empty();
        if is_task_left_out {
            task.clear();
        }
        let is_task = !task.trim().is_empty();
        let refuse = |why: &str| Stage::Ended {
            outcome: Outcome::Failed,
            report: why.to_owned(),
        };
        let stage = match &mut self.hands {
            _ if !is_task && steps.is_empty() => refuse(NOTHING_TO_DO),
            _ if is_task && known.kind != Kind::Scout => refuse(ONLY_SCOUTS),
            _ if is_task && self.scouts.is_none() => refuse(NO_SCOUTS),
            _ if steps.is_empty() => Stage::Task {
                done: String::new(),
                pictures: Vec::new(),
            },
            None => refuse(NO_DESKTOP),
            Some(hands) => {
                hands.begin(worker, &orders, steps);
                Stage::Steps
            }
        };
        known.jobs.push_back(Job {
            cause,
            task,
            is_task_left_out,
            stage,
        });
        self.go_on(worker)
    }

    /// Nobody waits for what it still says. Only the hands tell when they are done, so that nothing
    /// ends while a key may still be pressed.
    pub fn stop(&mut self, worker: WorkerId) {
        if let Some(hands) = &mut self.hands {
            hands.stop(worker);
        }
        if let Some(known) = self.workers.get_mut(&worker) {
            known.scout = None;
            known.jobs.retain(|it| matches!(it.stage, Stage::Steps));
            known.is_stopped = true;
        }
        self.forget_stopped(worker);
    }

    /// Lets go of every key. Whoever only reads goes on.
    pub fn stop_steps(&mut self) {
        if let Some(hands) = &mut self.hands {
            hands.stop_all();
        }
    }

    /// Switches everything off. Whatever was still to be told has arrived by then, so that its
    /// pictures can be deleted.
    pub async fn end(&mut self) {
        let workers: Vec<_> = self.workers.keys().copied().collect();
        for worker in workers {
            self.stop(worker);
        }
        let Some(hands) = self.hands.take() else {
            return;
        };
        let finish = move || hands.finish(LONGEST_END);
        if !matches!(tokio::task::spawn_blocking(finish).await, Ok(true)) {
            complain("switching off", "the desktop does not answer");
        }
    }

    /// Returns what the machine has to know, each with the event that led to the job.
    pub fn note_steps(&mut self, ended: Ended) -> Vec<Caused> {
        let (worker, outcome, report) = (ended.worker, ended.outcome, ended.report.clone());
        let pictures = take_pictures(ended);
        let Some(known) = self.workers.get_mut(&worker) else {
            return Vec::new();
        };
        let is_with_hands = |it: &&mut Job| matches!(it.stage, Stage::Steps);
        let Some(job) = known.jobs.iter_mut().find(is_with_hands) else {
            return Vec::new();
        };

        let left_out = if job.is_task_left_out { ONLY_STEPS } else { "" };
        job.stage = match (outcome, job.task.trim().is_empty()) {
            // The steps can end just before the hands hear of the stop.
            (Outcome::Finished, false) if !known.is_stopped => Stage::Task {
                done: report,
                pictures,
            },
            (Outcome::Finished, true) if !pictures.is_empty() => Stage::Ended {
                outcome,
                report: report + NOBODY_LOOKED + left_out,
            },
            (Outcome::Finished, true) => Stage::Ended {
                outcome,
                report: report + left_out,
            },
            (_, true) => Stage::Ended { outcome, report },
            (_, false) => Stage::Ended {
                outcome,
                report: report + " The task was not begun.",
            },
        };
        self.go_on(worker)
    }

    pub fn note_news(&mut self, scouted: Scouted) -> Vec<Caused> {
        let worker = scouted.worker;
        let Some(known) = self.workers.get_mut(&worker) else {
            return Vec::new();
        };
        if known.scout.as_ref().map(|(number, _)| *number) != Some(scouted.scout) {
            return Vec::new();
        }
        let is_with_scout = |it: &&mut Job| matches!(it.stage, Stage::WithScout { .. });
        let Some(job) = known.jobs.iter_mut().find(is_with_scout) else {
            return Vec::new();
        };
        match scouted.news {
            News::Progress(line) => vec![(Event::WorkerProgress { worker, line }, job.cause)],
            News::Ended { outcome, report } => {
                if let Stage::WithScout { done } = &job.stage {
                    let report = format!("{done}\n\n{report}").trim_start().to_owned();
                    job.stage = Stage::Ended { outcome, report };
                }
                self.go_on(worker)
            }
        }
    }

    pub fn is_busy(&self) -> bool {
        self.workers.values().any(|it| !it.jobs.is_empty())
    }

    /// Gives the scout every task whose turn it is, and tells which jobs have ended.
    fn go_on(&mut self, worker: WorkerId) -> Vec<Caused> {
        let Some(known) = self.workers.get_mut(&worker) else {
            return Vec::new();
        };
        for job in &mut known.jobs {
            let (done, pictures) = match &mut job.stage {
                Stage::Steps => break,
                Stage::Task { done, pictures } => (take(done), take(pictures)),
                Stage::WithScout { .. } | Stage::Ended { .. } => continue,
            };
            job.stage = Stage::WithScout { done };
            if known.scout.is_none()
                && let Some(launch) = &self.scouts
            {
                self.scouts_started += 1;
                let scout = self.scouts_started;
                let (inputs, clock) = (self.inputs.clone(), self.clock);
                let tell = move |news| {
                    let scouted = Scouted {
                        worker,
                        scout,
                        news,
                    };
                    send(&inputs, clock, Input::Scouted(scouted));
                };
                known.scout = Some((scout, launch(Box::new(tell))));
            }
            if let Some((_, scout)) = &known.scout {
                let task = job.task.clone();
                scout.give(Task { task, pictures });
            }
        }

        let mut ended = Vec::new();
        while let Some(job) = known
            .jobs
            .pop_front_if(|it| matches!(it.stage, Stage::Ended { .. }))
        {
            if let Stage::Ended { outcome, report } = job.stage {
                let event = Event::WorkerDone {
                    worker,
                    outcome,
                    report,
                    aloud: None,
                };
                ended.push((event, job.cause));
            }
        }
        self.forget_stopped(worker);
        ended
    }

    /// Every other worker can be given more work.
    fn forget_stopped(&mut self, worker: WorkerId) {
        let is_over = |it: &Known| it.is_stopped && it.jobs.is_empty();
        if self.workers.get(&worker).is_some_and(is_over) {
            self.workers.remove(&worker);
        }
    }
}

pub struct NewJob {
    /// The steps are meant for the window that was in front when this began. If they can be for
    /// several, all of those have to agree.
    pub orders: Vec<UttId>,
    pub task: String,
    pub steps: Vec<Step>,
    pub cause: u64,
}

#[cfg(test)]
mod tests;
