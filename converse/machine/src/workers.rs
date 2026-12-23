//! The workers that the assistant sends, and what they bring back.

use gruve_events::{
    Aloud, CallId, Effect, Kind, News, Outcome, Stage, Step, Tool, UttId, WorkerId,
};

use crate::Machine;
use crate::utterance::Kept;

/// How much of a text for reading aloud the assistant sees.
const BEGINNING: usize = 200;

/// Whose work a job is.
#[derive(Clone, Copy, Debug)]
struct Origin {
    /// The order it belongs to, if that is certain.
    order: Option<UttId>,
    /// That order was stopped or dropped, or may be the one that was.
    is_stopped: bool,
}

impl Origin {
    fn new(order: Option<UttId>) -> Origin {
        Origin {
            order,
            is_stopped: false,
        }
    }

    fn may_be(&self, order: UttId) -> bool {
        self.order.is_none_or(|known| known == order)
    }

    fn stop(&mut self, order: UttId, may_have_worked: bool) {
        self.is_stopped |= self.order == Some(order) || (may_have_worked && self.may_be(order));
    }
}

#[derive(Debug)]
struct Job {
    /// The event that gave it.
    seq: u64,
    origin: Origin,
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
    /// That of its latest job. More work for it in a turn without an order goes on with it.
    last_origin: Origin,
    /// When it last finished everything.
    finished_ms: u64,
    /// It was sent in an earlier conversation.
    pub(crate) is_from_before: bool,
    /// What it left for reading aloud.
    pub(crate) aloud: Option<String>,
}

impl Worker {
    pub(crate) fn is_running(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// The order it works for. It is not known while jobs for several orders overlap.
    pub(crate) fn find_order(&self) -> Option<UttId> {
        let order = self.jobs.first()?.origin.order?;
        self.jobs
            .iter()
            .all(|job| job.origin.order == Some(order))
            .then_some(order)
    }

    /// Whether any of its work is for the order, or may be.
    pub(crate) fn may_work_for(&self, order: UttId) -> bool {
        self.jobs.iter().any(|job| job.origin.may_be(order))
    }

    pub(crate) fn may_work_for_a_stopped_order(&self) -> bool {
        self.jobs.iter().any(|job| job.origin.is_stopped)
    }

    pub(crate) fn note_stopped(&mut self, order: UttId, may_have_worked: bool) {
        for job in &mut self.jobs {
            job.origin.stop(order, may_have_worked);
        }
        self.last_origin.stop(order, may_have_worked);
    }
}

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

    pub(crate) fn is_a_worker_running(&self) -> bool {
        self.find_running_worker().is_some()
    }

    fn find_worker(&mut self, id: WorkerId) -> Option<&mut Worker> {
        self.workers.iter_mut().find(|worker| worker.id == id)
    }

    fn forget_rested_workers(&mut self) {
        let now_ms = self.now_ms;
        let rests_ms = self.limits.worker_rests.as_millis() as u64;
        self.workers.retain(|worker| {
            worker.is_running() || now_ms.saturating_sub(worker.finished_ms) <= rests_ms
        });
    }

    /// A stopped worker is gone. It cannot be given more work, and what it still says is stale.
    fn stop_worker(&mut self, id: WorkerId) {
        self.workers.retain(|worker| worker.id != id);
        self.forget_asks_of(id);
        self.act(Effect::StopWorker { worker: id });
    }

    /// Checks a delegated job and hands it out. Returns what the assistant is told, or what is
    /// wrong with the job. `order` is the newest one. The work may belong to an earlier one, and
    /// then nobody counts on it.
    fn hand_out(
        &mut self,
        order: UttId,
        kind: Option<Kind>,
        worker: Option<WorkerId>,
        task: &str,
        steps: &[Step],
        folder: Option<&String>,
    ) -> Result<String, String> {
        let wakes_another = worker
            .and_then(|id| self.find_worker(id))
            .is_none_or(|worker| !worker.is_running());
        let running = self
            .workers
            .iter()
            .filter(|worker| worker.is_running())
            .count();
        if wakes_another && running >= self.limits.running_workers {
            return Err(format!(
                "{running} workers are running, and more are not allowed. Wait for one, or stop one."
            ));
        }

        let seq = self.seq;
        let certain = self.turn.find_certain_order();
        let is_about_an_order = self.turn.has_an_order();
        let task = task.to_owned();
        let steps = steps.to_vec();

        if let Some(id) = worker {
            let Some(known) = self.find_worker(id) else {
                return Err(format!("There is no worker {}.", worker_name(id)));
            };
            if known.is_from_before {
                return Err(format!(
                    "Worker {} belongs to the conversation before this one. Start a new worker.",
                    worker_name(id)
                ));
            }
            if is_about_an_order {
                known.last_origin = Origin::new(certain);
            }
            let origin = known.last_origin;
            if origin.is_stopped {
                return Err(format!(
                    "The order behind worker {} was taken back. End your turn.",
                    worker_name(id)
                ));
            }
            known.jobs.push(Job { seq, origin });
            self.act(Effect::TellWorker {
                worker: id,
                task,
                steps,
                order,
            });
            return Ok(format!(
                "Worker {} has your message. Its result arrives as a message. End your turn \
                 unless you have more to start.",
                worker_name(id)
            ));
        }

        let kind = kind.ok_or("Say which kind of worker this is for.")?;
        let id = self.numbers.next_worker();
        let origin = Origin::new(certain);
        self.workers.push(Worker {
            id,
            kind,
            line: String::new(),
            jobs: vec![Job { seq, origin }],
            last_origin: origin,
            finished_ms: 0,
            is_from_before: false,
            aloud: None,
        });
        self.act(Effect::StartWorker {
            worker: id,
            kind,
            task,
            steps,
            folder: folder.cloned(),
            order,
        });
        Ok(format!(
            "Worker {} started. Its result arrives as a message. End your turn unless you have \
             more to start.",
            worker_name(id)
        ))
    }

    /// The order that may use the desktop: not stopped, and not too old.
    fn find_live_order(&self) -> Option<UttId> {
        let order = self.turn.order.as_ref()?;
        let is_too_old = self.has_passed(self.limits.order_lives, order.renewed_ms);
        (!is_too_old).then_some(order.utt)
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

        let Some(order) = self.turn.order.as_ref().map(|order| order.utt) else {
            return Err("There is no order that asks for this. End your turn.".to_owned());
        };
        if !steps.is_empty() && self.find_live_order().is_none() {
            return Err(
                "The order is too old for exact steps. Report \"needs_input\" and ask.".to_owned(),
            );
        }
        self.hand_out(order, *kind, *worker, task, steps, folder.as_ref())
    }

    /// Whether work or speech comes before the person knows that their order was understood.
    pub(crate) fn refuses_unacknowledged(&mut self, call: &CallId) -> bool {
        let is_unacknowledged = self
            .turn
            .order
            .as_ref()
            .is_some_and(|order| !order.is_acknowledged);
        if !is_unacknowledged || !self.turn.began_with_current_order() {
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

    /// From now on nobody can say that the order did nothing. An order that is on its way may be
    /// the one that is worked on, because its acceptance can get lost.
    pub(crate) fn note_work(&mut self) {
        let prompts = &self.turn.prompts;
        let is_out = |utt| prompts.iter().any(|prompted| prompted.order == Some(utt));
        for open in &mut self.utterances.open {
            open.has_worked |= open.stage == Stage::Sent || is_out(open.utt);
        }
        // An order can fail, or be given up, while a turn still works on it.
        let current = self.turn.order.as_ref().map(|order| order.utt);
        for Kept { utterance, .. } in &mut self.utterances.kept {
            utterance.resend |= current == Some(utterance.utt) || is_out(utterance.utt);
        }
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

        worker.jobs.retain(|job| job.seq > finished);
        worker.finished_ms = now_ms;
        if let Some(aloud) = aloud {
            worker.aloud = Some(aloud.to_owned());
        }
        let from_before = worker.is_from_before;
        let is_finished = !worker.is_running();

        if is_finished {
            self.refuse_asks_of(id);
        }
        self.note_activity();
        self.tell(News::Worker {
            worker: id,
            outcome,
            report: report.to_owned(),
            aloud: aloud.map(describe_beginning),
            from_before,
        });
        self.workers
            .retain(|worker| worker.id != id || worker.is_running() || !from_before);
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
            self.turn.quiet_news.push(News::Worker {
                worker,
                outcome: Outcome::Stopped,
                report: String::new(),
                aloud: None,
                from_before,
            });
        }
    }

    /// A fresh conversation knows nothing of them, but nobody's work is thrown away.
    pub(crate) fn leave_workers_behind(&mut self) {
        self.workers.retain(Worker::is_running);
        for worker in &mut self.workers {
            worker.is_from_before = true;
        }
    }
}
