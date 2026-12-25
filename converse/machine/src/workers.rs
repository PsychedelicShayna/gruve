//! The workers that the assistant sends, and what they bring back.

use gruve_events::{
    Aloud, CallId, Effect, Event, Kind, News, Outcome, PromptId, Step, Tool, UttId, WorkerId,
};

use crate::Machine;
use crate::attempts::Origin;
use crate::turn::Untold;

/// How much of a text for reading aloud the assistant sees.
const BEGINNING: usize = 200;

#[derive(Debug)]
struct Job {
    /// The event that gave it.
    seq: u64,
    origin: Origin,
}

/// What the assistant gives away.
struct Given<'a> {
    task: &'a str,
    steps: &'a [Step],
    order: UttId,
    /// The other orders that the steps may be for.
    others: Vec<UttId>,
}

#[derive(Debug)]
pub(crate) struct Worker {
    pub(crate) id: WorkerId,
    pub(crate) kind: Kind,
    /// Its latest progress.
    pub(crate) line: String,
    /// The work it has not finished. A result names the job it answers, so a result that
    /// crosses with more work does not end that work.
    jobs: Vec<Job>,
    /// That of its latest job.
    last_origin: Origin,
    /// When it last finished everything.
    finished_ms: u64,
    /// The last text that it left for reading aloud.
    pub(crate) aloud: Option<String>,
    /// It was sent in an earlier conversation.
    pub(crate) is_from_before: bool,
}

impl Worker {
    fn new(id: WorkerId, kind: Kind, job: Job) -> Worker {
        Worker {
            id,
            kind,
            line: String::new(),
            last_origin: job.origin.clone(),
            jobs: vec![job],
            finished_ms: 0,
            aloud: None,
            is_from_before: false,
        }
    }

    /// The result covers this job and all before it.
    fn finish(&mut self, seq: u64, now_ms: u64, aloud: Option<&str>) {
        self.jobs.retain(|job| job.seq > seq);
        self.finished_ms = now_ms;
        self.aloud = aloud.map(str::to_owned).or(self.aloud.take());
    }

    pub(crate) fn is_running(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// What it may be working for.
    pub(crate) fn find_origin(&self) -> Origin {
        self.find_origin_until(u64::MAX)
    }

    /// What the jobs up to this one may be for.
    fn find_origin_until(&self, seq: u64) -> Origin {
        let mut origin = Origin::default();
        for job in self.jobs.iter().filter(|job| job.seq <= seq) {
            origin.join(&job.origin);
        }
        origin
    }
}

/// Whether all of its work is for the order, or only may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct IsCertain(pub(crate) bool);

/// The name that the assistant uses for a worker.
pub(crate) fn worker_name(worker: WorkerId) -> String {
    format!("w{}", worker.0)
}

fn describe_beginning(aloud: &str) -> Aloud {
    Aloud {
        chars: aloud.chars().count() as u32,
        begins: aloud.chars().take(BEGINNING).collect(),
    }
}

impl Machine {
    /// A worker of this conversation that has not finished.
    pub(crate) fn find_running_worker(&self) -> Option<WorkerId> {
        self.workers
            .iter()
            .find(|worker| worker.is_running() && !worker.is_from_before)
            .map(|worker| worker.id)
    }

    pub(crate) fn list_running_origins(&self) -> impl Iterator<Item = Origin> {
        let running = self.workers.iter().filter(|it| it.is_running());
        running.map(Worker::find_origin)
    }

    pub(crate) fn is_a_worker_running(&self) -> bool {
        self.find_running_worker().is_some()
    }

    fn find_worker(&mut self, id: WorkerId) -> Option<&mut Worker> {
        self.workers.iter_mut().find(|worker| worker.id == id)
    }

    fn forget_rested_workers(&mut self) {
        let now_ms = self.now_ms;
        let rests_ms = self.limits.worker_rests.as_millis() as u64;
        self.dismiss_idle_workers(|it| now_ms.saturating_sub(it.finished_ms) > rests_ms);
    }

    /// Nobody can give them more work, so nothing has to be kept ready for that.
    fn dismiss_idle_workers(&mut self, is_over: impl Fn(&Worker) -> bool) {
        let idle = self.workers.iter().filter(|it| !it.is_running());
        let over: Vec<_> = idle.filter(|it| is_over(it)).map(|it| it.id).collect();
        for worker in over {
            self.stop_worker(worker);
        }
    }

    /// A stopped worker is gone. It cannot be given more work, and what it still says is stale.
    fn stop_worker(&mut self, id: WorkerId) {
        self.workers.retain(|worker| worker.id != id);
        self.forget_asks_of(id);
        self.act(Effect::StopWorker { worker: id });
    }

    /// Whether a worker of the assistant's may be busy with the order, and whether it surely is.
    pub(crate) fn find_work_for(&self, order: UttId) -> Option<IsCertain> {
        let mut origins = self
            .workers
            .iter()
            .flat_map(|worker| &worker.jobs)
            .map(|job| &job.origin)
            .filter(|origin| self.attempts.may_be_for(origin, order))
            .peekable();
        origins.peek()?;
        Some(IsCertain(
            origins.any(|origin| self.attempts.is_certainly_for(origin, order)),
        ))
    }

    /// The order was dropped or aborted, so nothing may be done in its name any more.
    pub(crate) fn take_permission_from(&mut self, order: UttId) {
        self.attempts.take_back(order);
        let attempts = &self.attempts;
        self.turn
            .order
            .take_if(|current| attempts.find_order(current.prompt) == Some(order));
        self.refuse_what_is_not_allowed();
    }

    /// The assistant never got the attempt, so nothing was meant for it.
    pub(crate) fn forget_attempt(&mut self, attempt: PromptId) {
        self.attempts.forget(attempt);
        self.refuse_what_is_not_allowed();
    }

    fn check_that_another_may_run(&self) -> Result<(), String> {
        let running = self.workers.iter().filter(|it| it.is_running()).count();
        if running < self.limits.running_workers {
            return Ok(());
        }
        Err(format!(
            "{running} workers are running, and more are not allowed. Wait for one, or stop one."
        ))
    }

    /// The journal has to know of a job before anybody begins with it. Otherwise nobody notices
    /// that it was lost when GRUVE restarts.
    fn announce_job(&mut self, worker: WorkerId, kind: Kind, order: UttId) {
        self.emit(Event::WorkerBegan {
            worker,
            kind,
            order,
        });
    }

    /// Gives a worker of this conversation more to do.
    fn tell_worker(&mut self, id: WorkerId, job: Job, given: Given<'_>) -> Result<String, String> {
        let name = worker_name(id);
        let Some(known) = self.workers.iter().position(|worker| worker.id == id) else {
            return Err(format!("There is no worker {name}."));
        };
        if self.workers[known].is_from_before {
            return Err(format!(
                "Worker {name} belongs to the conversation before this one. Start a new worker."
            ));
        }
        if self
            .attempts
            .is_any_taken_back(&self.workers[known].last_origin)
        {
            return Err(format!(
                "The order behind worker {name} may have been taken back. Start a new worker."
            ));
        }
        if !self.workers[known].is_running() {
            self.check_that_another_may_run()?;
        }

        self.workers[known].last_origin = job.origin.clone();
        self.workers[known].jobs.push(job);
        let kind = self.workers[known].kind;
        self.announce_job(id, kind, given.order);
        self.act(Effect::TellWorker {
            worker: id,
            task: given.task.to_owned(),
            steps: given.steps.to_vec(),
            order: given.order,
            others: given.others,
        });
        Ok(format!(
            "Worker {name} has your message. Its result arrives as a message. End your turn \
             unless you have more to start."
        ))
    }

    fn start_worker(
        &mut self,
        kind: Kind,
        job: Job,
        given: Given<'_>,
        folder: Option<&String>,
    ) -> Result<String, String> {
        self.check_that_another_may_run()?;

        let id = self.numbers.next_worker();
        self.workers.push(Worker::new(id, kind, job));
        self.announce_job(id, kind, given.order);
        self.act(Effect::StartWorker {
            worker: id,
            kind,
            task: given.task.to_owned(),
            steps: given.steps.to_vec(),
            folder: folder.cloned(),
            order: given.order,
            others: given.others,
        });
        Ok(format!(
            "Worker {} started. Its result arrives as a message. End your turn unless you have \
             more to start.",
            worker_name(id)
        ))
    }

    fn try_to_delegate(&mut self, tool: &Tool) -> Result<String, String> {
        let Tool::Delegate {
            task,
            kind,
            steps,
            worker,
            folder,
            stop,
        } = tool
        else {
            unreachable!("only delegated jobs come here");
        };

        self.forget_rested_workers();
        if *stop {
            let known = worker
                .and_then(|id| self.find_worker(id))
                .map(|known| known.id);
            let id = known.ok_or("No such worker is running.")?;
            self.stop_worker(id);
            return Ok(format!(
                "Worker {} is stopped. Tell them with report if they are waiting for its result.",
                worker_name(id)
            ));
        }

        let permission = self.attempts.keep_allowed(&self.turn.find_known_origin());
        let Some(order) = self.attempts.find_newest_order(&permission) else {
            return Err("There is no order that asks for this. End your turn.".to_owned());
        };
        let order_lives = self.limits.order_lives;
        if !steps.is_empty()
            && self
                .attempts
                .is_older_than(&permission, order_lives, self.now_ms)
        {
            return Err(
                "The order is too old for exact steps. Report \"needs_input\" and ask.".to_owned(),
            );
        }

        let job = Job {
            seq: self.seq,
            origin: self.attempts.keep_live(&self.turn.find_origin()),
        };
        let others = match steps.is_empty() {
            true => Vec::new(),
            false => self.attempts.list_other_orders(&job.origin, order),
        };
        let given = Given {
            task,
            steps,
            order,
            others,
        };
        match (worker, kind) {
            (Some(id), _) => self.tell_worker(*id, job, given),
            (None, Some(kind)) => self.start_worker(*kind, job, given, folder.as_ref()),
            (None, None) => Err("Say which kind of worker this is for.".to_owned()),
        }
    }

    /// Whether work comes before the person knows that their order was understood.
    pub(crate) fn refuses_unacknowledged(&mut self, call: &CallId) -> bool {
        let is_unacknowledged = self
            .turn
            .order
            .as_ref()
            .is_some_and(|order| !order.is_acknowledged);
        if !is_unacknowledged || !self.turn.has_an_order() {
            return false;
        }

        self.row("T10");
        self.answer(
            call,
            "Call report with \"received\" first, then repeat this call.",
            true,
        );
        true
    }

    pub(crate) fn delegate(&mut self, call: &CallId, tool: &Tool) {
        if self.refuses_unacknowledged(call) {
            return;
        }

        self.row("T11");
        match self.try_to_delegate(tool) {
            Ok(done) => {
                self.note_work();
                self.answer(call, done, false);
            }
            Err(reason) => self.answer(call, reason, true),
        }
    }

    pub(crate) fn worker_progressed(&mut self, id: WorkerId, line: &str) {
        if let Some(worker) = self.find_worker(id).filter(|worker| worker.is_running()) {
            worker.line = line.to_owned();
            self.note_activity();
        }
    }

    pub(crate) fn worker_done(
        &mut self,
        id: WorkerId,
        outcome: Outcome,
        report: &str,
        aloud: Option<&str>,
    ) {
        let (now_ms, cause) = (self.now_ms, self.cause);
        let Some(worker) = self.find_worker(id) else {
            return;
        };
        let Some(finished) = cause.filter(|seq| worker.jobs.iter().any(|job| job.seq == *seq))
        else {
            return;
        };

        // An earlier conversation says nothing about what this one may do.
        let mut origin = Origin::default();
        if !worker.is_from_before {
            origin = worker.find_origin_until(finished);
        }
        worker.finish(finished, now_ms, aloud);
        let from_before = worker.is_from_before;
        let is_finished = !worker.is_running();

        if is_finished {
            self.refuse_asks_of(id);
        }
        self.note_activity();
        let news = News::Worker {
            worker: id,
            outcome,
            report: report.to_owned(),
            aloud: aloud.map(describe_beginning),
            from_before,
        };
        self.tell(news, &origin);
        self.dismiss_idle_workers(|it| it.id == id && from_before);
    }

    /// The person stopped them. The assistant learns it with the next order and is not woken.
    pub(crate) fn stop_all_workers(&mut self) {
        let running: Vec<_> = self
            .workers
            .iter()
            .filter(|worker| worker.is_running())
            .map(|worker| (worker.id, worker.is_from_before))
            .collect();
        for (worker, from_before) in running {
            self.stop_worker(worker);
            let news = News::Worker {
                worker,
                outcome: Outcome::Stopped,
                report: String::new(),
                aloud: None,
                from_before,
            };
            self.turn.unsent_news.push(Untold {
                news,
                origin: Origin::default(),
                wakes: false,
                carried_by: None,
            });
        }
    }

    // After a restart

    pub(crate) fn remember_job(&mut self, id: WorkerId, kind: Kind, seq: u64) {
        let job = Job {
            seq,
            origin: Origin::default(),
        };
        if let Some(worker) = self.find_worker(id) {
            worker.jobs.push(job);
            return;
        }
        self.workers.push(Worker::new(id, kind, job));
    }

    /// Returns what the assistant has to learn about it. Nobody waits for a worker that is gone.
    pub(crate) fn remember_result(
        &mut self,
        id: WorkerId,
        finished: u64,
        outcome: Outcome,
        report: &str,
        aloud: Option<&str>,
    ) -> Option<News> {
        let now_ms = self.now_ms;
        let worker = self.find_worker(id)?;
        if !worker.jobs.iter().any(|job| job.seq == finished) {
            return None;
        }
        worker.finish(finished, now_ms, aloud);
        let from_before = worker.is_from_before;
        self.workers.retain(|worker| {
            let is_over = outcome == Outcome::Stopped || from_before && !worker.is_running();
            worker.id != id || !is_over
        });
        Some(News::Worker {
            worker: id,
            outcome,
            report: report.to_owned(),
            aloud: aloud.map(describe_beginning),
            from_before,
        })
    }

    /// A fresh conversation knows nothing of them, but nobody's work is thrown away.
    pub(crate) fn leave_workers_behind(&mut self) {
        self.dismiss_idle_workers(|_| true);
        for worker in &mut self.workers {
            worker.is_from_before = true;
        }
    }
}
