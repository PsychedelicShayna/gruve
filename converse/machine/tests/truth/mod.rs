//! What really happens on the assistant's side.
//!
//! The machine only sees messages, and some of them get lost. So it can only say what may be.
//! Here the dice decide what is so: whether a prompt arrived, and for which order the assistant
//! does something. What the machine allows and says has to agree with that, although it cannot
//! know it.

use std::collections::{BTreeMap, BTreeSet};

use gruve_events::{
    AskId, Effect, Event, News, Problem, PromptId, Prompting, Rest, UttId, WorkerId,
};

/// Exact steps need an order that is not older than this.
const ORDER_LIVES_MS: u64 = 10 * 60 * 1000;

/// The numbers of prompts can begin anew after a restart. Those from before are moved up here.
const BEFORE_A_RESTART: u64 = 1_000_000;

/// A broken rule.
pub type Broken = &'static str;

#[derive(Debug)]
struct Sent {
    arrives: bool,
    /// The attempts to send an order that somebody who reads it can have in mind.
    about: Vec<PromptId>,
    /// It is also about something that the assistant did for no order.
    is_for_nobody: bool,
    /// Prompts of which nobody could tell whether the assistant had them, when it did something
    /// that this is about.
    doubts: BTreeSet<PromptId>,
    /// It says that somebody ended without a report, but not who.
    is_reminder: bool,
    /// A turn has begun with it.
    is_begun: bool,
    is_accepted: bool,
    is_refused: bool,
    /// Its result has come.
    is_reported: bool,
    /// The assistant said how things stand while it had this in mind.
    is_told: bool,
    is_over: bool,
    /// Over, but the turn that read it still goes on.
    is_remembered: bool,
    /// The running turn began with it.
    is_taken_in: bool,
    /// That was before anybody confirmed it.
    is_begun_early: bool,
    /// It ended with a turn that had begun with it before anybody confirmed it. So nobody can
    /// tell that it is over until its result comes.
    is_lost: bool,
    /// It failed, or stopping the assistant ended it. What it still answers is about that.
    is_settled: bool,
    /// The assistant has read it in the middle of a turn, so it gets no turn of its own.
    is_read: bool,
}

impl Sent {
    fn is_in_mind(&self) -> bool {
        self.arrives && (!self.is_over || self.is_remembered)
    }

    fn end(&mut self, is_remembered: bool) {
        self.is_over = true;
        self.is_remembered = is_remembered;
    }
}

#[derive(Debug)]
struct Job {
    worker: WorkerId,
    /// The event that gave it.
    seq: u64,
    owner: Option<PromptId>,
    /// Everything that the assistant had in mind when it gave the job. The result reminds the
    /// assistant of all of it.
    given_with: Vec<PromptId>,
    is_for_nobody: bool,
    doubts: BTreeSet<PromptId>,
}

#[derive(Debug, Default)]
struct KnownWorker {
    /// Whom its latest job was really for.
    last_owner: Option<PromptId>,
    is_from_before: bool,
}

/// What a result was about. It covers the jobs that were given until then.
#[derive(Clone, Debug, Default)]
struct Found {
    may_be_for: Vec<PromptId>,
    is_for_nobody: bool,
    doubts: BTreeSet<PromptId>,
}

/// What the assistant is told about a speech.
#[derive(Debug)]
struct SpeechNews {
    has_failed: bool,
    found: Found,
    carried_by: Option<PromptId>,
}

#[derive(Debug)]
struct Asked {
    worker: Option<WorkerId>,
    /// Whom the step is really for.
    owner: Option<PromptId>,
    /// Whom somebody who only knows the worker can take it to be for.
    found: Found,
}

#[derive(Default)]
pub struct Truth {
    orders: BTreeMap<PromptId, UttId>,
    renewed_ms: BTreeMap<PromptId, u64>,
    taken_back: BTreeSet<PromptId>,
    /// Somebody stopped these, perhaps too late to matter.
    aborted: BTreeSet<PromptId>,
    /// The assistant had these before anybody confirmed it, so nobody can tell which turn was
    /// theirs.
    unplaced: BTreeSet<PromptId>,
    /// Their turn followed one that began before its confirmation, and whose result had not come.
    /// So their own turn can be taken for that one.
    shifted: BTreeSet<PromptId>,
    /// Those of them that are over, and whose own result has not come.
    silent: BTreeSet<PromptId>,
    worked: BTreeSet<PromptId>,
    /// Read in the middle of a turn, and the next turn began before their result came. The machine
    /// relies on the opposite order, so it takes that turn for theirs.
    overtaken: BTreeSet<PromptId>,
    sent: BTreeMap<PromptId, Sent>,
    accepted: Vec<PromptId>,
    is_turn_running: bool,
    /// A turn was announced that nobody had asked for. It can be taken for that of the next one.
    is_adrift: bool,
    /// Stopped while the running turn had them in mind.
    stopped_in_turn: Vec<PromptId>,
    /// What has ended since the assistant last reported how something stands.
    just_ended: Vec<PromptId>,
    jobs: Vec<Job>,
    workers: BTreeMap<WorkerId, KnownWorker>,
    /// By what the report says.
    found: BTreeMap<String, Found>,
    asks: BTreeMap<AskId, Asked>,
    /// Whom the tool call of this moment is for.
    intent: Option<PromptId>,
    /// What each text that was to be read was about, and whether the assistant wants to know when it
    /// was heard.
    texts: Vec<(Found, bool)>,
    speech_news: Vec<SpeechNews>,
    restarts: u64,
}

/// The question that a text is about. Every question of the test asks for something else.
fn read_ask(what: &str) -> Option<AskId> {
    what.rsplit(' ').next()?.parse().ok().map(AskId)
}

fn demand(holds: bool, rule: Broken) -> Result<(), Broken> {
    match holds {
        true => Ok(()),
        false => Err(rule),
    }
}

impl Truth {
    // What may happen

    pub fn arrives(&self, prompt: PromptId) -> bool {
        self.sent.get(&prompt).is_some_and(|sent| sent.arrives)
    }

    /// The oldest prompt that is neither confirmed nor refused yet.
    pub fn find_unanswered(&self) -> Option<PromptId> {
        let mut sent = self.sent.iter();
        let unanswered = sent.find(|(_, sent)| !sent.is_accepted && !sent.is_refused);
        unanswered.map(|(prompt, _)| *prompt)
    }

    pub fn is_accepted(&self, prompt: PromptId) -> bool {
        self.sent.get(&prompt).is_some_and(|sent| sent.is_accepted)
    }

    /// Only a turn that has read it can carry it out.
    pub fn can_be_done(&self, prompt: PromptId) -> bool {
        let sent = self.sent.get(&prompt);
        sent.is_none_or(|sent| sent.is_over || (sent.is_accepted && self.is_turn_running))
    }

    pub fn is_turn_running(&self) -> bool {
        self.is_turn_running
    }

    /// An order that was read in the middle of a turn is reported as done before the next begins.
    pub fn find_overdue(&self) -> Option<PromptId> {
        self.sent
            .iter()
            .find(|(_, sent)| sent.is_read && !sent.is_over)
            .map(|(prompt, _)| *prompt)
    }

    /// Whom the assistant can be doing something for.
    pub fn list_intents(&self) -> Vec<PromptId> {
        self.sent
            .values()
            .filter(|sent| sent.is_in_mind())
            .flat_map(|sent| sent.about.iter().copied())
            .collect()
    }

    /// Whom the assistant itself can ask for. It knows what was taken back, and only asks for that
    /// if there can be nothing else.
    pub fn list_askers(&self) -> Vec<Option<PromptId>> {
        let intents = self.list_intents();
        let is_live = |prompt: &&PromptId| !self.taken_back.contains(prompt);
        let live: Vec<_> = intents.iter().filter(is_live).copied().map(Some).collect();
        let is_unclear = self.is_anything_unclear() || self.may_anything_have_arrived();
        match live.is_empty() {
            true if is_unclear => vec![None],
            true => intents.into_iter().map(Some).collect(),
            false => live,
        }
    }

    /// A doubt only lasts until the answer to that prompt is there.
    fn is_anything_unclear(&self) -> bool {
        let mut sent = self.sent.values().filter(|sent| sent.is_in_mind());
        sent.any(|sent| {
            sent.is_for_nobody || sent.doubts.iter().any(|prompt| self.is_doubt_left(prompt))
        })
    }

    /// Nobody can know whether something arrived before it is confirmed or refused, and whether it
    /// is over before its result comes if another turn can be taken for its own.
    fn is_in_doubt(&self, prompt: &PromptId) -> bool {
        let sent = &self.sent[prompt];
        let is_unknown = !sent.is_accepted && !sent.is_refused && !sent.is_settled;
        let is_open = is_unknown || sent.is_lost || self.silent.contains(prompt);
        let mut about = sent.about.iter();
        is_open && about.any(|prompt| !self.taken_back.contains(prompt))
    }

    /// Stopping the assistant answers no question about the time before.
    fn is_doubt_left(&self, prompt: &PromptId) -> bool {
        let sent = &self.sent[prompt];
        let is_placed = !self.unplaced.contains(prompt) && !self.shifted.contains(prompt);
        let is_clear = sent.is_refused || sent.is_reported || (sent.is_accepted && is_placed);
        let mut about = sent.about.iter();
        !is_clear && about.any(|prompt| !self.taken_back.contains(prompt))
    }

    fn may_anything_have_arrived(&self) -> bool {
        self.sent.keys().any(|prompt| self.is_in_doubt(prompt))
    }

    /// What somebody can take a step of this moment to be about.
    fn find_what_is_in_mind(&self) -> Found {
        let in_mind = self.sent.values().filter(|sent| sent.is_in_mind());
        let unknown = self.sent.keys().filter(|prompt| self.is_in_doubt(prompt));
        let inherited = in_mind.clone().flat_map(|sent| &sent.doubts);
        let mut may_be_for = self.list_intents();
        // Then whatever the turn still does is for what was stopped.
        if may_be_for.is_empty() {
            may_be_for.clone_from(&self.stopped_in_turn);
        }
        Found {
            may_be_for,
            is_for_nobody: in_mind.clone().any(|sent| sent.is_for_nobody),
            doubts: unknown.chain(inherited).copied().collect(),
        }
    }

    /// Whom a step of the worker can be for.
    pub fn list_owners(&self, worker: WorkerId) -> Vec<Option<PromptId>> {
        self.jobs
            .iter()
            .filter(|job| job.worker == worker)
            .map(|job| job.owner)
            .collect()
    }

    // What happens

    pub fn intend(&mut self, intent: Option<PromptId>) {
        self.intent = intent;
        let Some(sent) = intent.and_then(|prompt| self.sent.get_mut(&prompt)) else {
            return;
        };
        sent.is_read |= self.is_turn_running && !sent.is_taken_in;
    }

    /// What the jobs of a worker up to this one are about.
    fn find_jobs(&self, worker: WorkerId, until: u64) -> Found {
        let jobs = self.jobs.iter();
        let jobs = jobs.filter(|job| job.worker == worker && job.seq <= until);
        Found {
            may_be_for: jobs
                .clone()
                .flat_map(|job| job.given_with.clone())
                .collect(),
            is_for_nobody: jobs.clone().any(|job| job.is_for_nobody),
            doubts: jobs.flat_map(|job| job.doubts.clone()).collect(),
        }
    }

    pub fn note_ask(&mut self, ask: AskId, worker: Option<WorkerId>, owner: Option<PromptId>) {
        if self.asks.contains_key(&ask) {
            return;
        }
        let found = match worker {
            Some(worker) => self.find_jobs(worker, u64::MAX),
            None => self.find_what_is_in_mind(),
        };
        let asked = Asked {
            worker,
            owner,
            found,
        };
        self.asks.insert(ask, asked);
        // Who asks for a step has begun with the order.
        if worker.is_none() {
            self.intend(owner);
            self.note_work();
        }
    }

    /// Whom a reminder can be about.
    fn list_unreported(&self) -> Vec<PromptId> {
        let ended = self.just_ended.iter().map(|prompt| &self.sent[prompt]);
        ended.flat_map(|sent| sent.about.clone()).collect()
    }

    fn note_overtaken(&mut self) {
        let sent = self.sent.iter();
        let overtaken = sent.filter(|(_, sent)| sent.is_read && !sent.is_reported);
        self.overtaken.extend(overtaken.map(|(prompt, _)| *prompt));
    }

    fn begin_turn(&mut self) {
        if self.is_turn_running || !self.sent.values().any(Sent::is_in_mind) {
            return;
        }
        self.note_overtaken();
        self.is_turn_running = true;
        // They are taken in the order in which they were accepted.
        let waiting = self
            .sent
            .iter()
            .filter(|(_, sent)| sent.arrives && !sent.is_over);
        let place = |prompt: &PromptId| self.accepted.iter().position(|it| it == prompt);
        let first = waiting
            .min_by_key(|(prompt, _)| place(prompt).unwrap_or(usize::MAX))
            .map(|(prompt, _)| *prompt);
        let is_shifted = std::mem::take(&mut self.is_adrift)
            || !self.silent.is_empty()
            || self.sent.values().any(|sent| sent.is_lost);
        if is_shifted {
            self.shifted.extend(first);
        }
        // Who reads a reminder thinks of everything that has ended until then.
        let ended = self.list_unreported();
        for (prompt, sent) in &mut self.sent {
            sent.is_remembered = false;
            sent.is_taken_in = Some(*prompt) == first;
            sent.is_begun |= sent.is_taken_in;
            sent.is_begun_early |= sent.is_taken_in && !sent.is_accepted;
            if sent.is_reminder && !sent.is_over {
                sent.about.extend(&ended);
            }
        }
    }

    fn end_turn(&mut self, has_failed: bool) {
        if !self.is_turn_running {
            return;
        }
        self.is_turn_running = false;
        self.stopped_in_turn.clear();
        for (prompt, sent) in &mut self.sent {
            sent.is_remembered = false;
            if sent.is_taken_in && !sent.is_over {
                sent.end(false);
                sent.is_settled = has_failed;
                if self.shifted.contains(prompt) {
                    self.silent.insert(*prompt);
                }
                // What failed asks for nothing until it is sent again.
                if !has_failed && !sent.is_told {
                    self.just_ended.push(*prompt);
                }
                sent.is_lost = !sent.is_accepted || sent.is_begun_early;
                if sent.is_lost {
                    self.unplaced.insert(*prompt);
                }
            }
        }
    }

    /// The assistant is stopped, or its program died. Nothing that was sent goes on.
    fn end_everything(&mut self) {
        self.is_turn_running = false;
        self.silent.clear();
        self.is_adrift = false;
        self.stopped_in_turn.clear();
        for sent in self.sent.values_mut() {
            sent.end(false);
            sent.is_lost = false;
            sent.is_settled = true;
        }
    }

    /// GRUVE was restarted, and the assistant with it. What it had in mind is gone, but not what it
    /// has done.
    pub fn restart(&mut self) {
        let is_known = |it: &PromptId| it.0 >= BEFORE_A_RESTART;
        let shift = |it: PromptId| match is_known(&it) {
            true => it,
            false => PromptId(it.0 + BEFORE_A_RESTART * (self.restarts + 1)),
        };
        let orders = std::mem::take(&mut self.orders).into_iter();
        let worked = std::mem::take(&mut self.worked).into_iter();
        let overtaken = std::mem::take(&mut self.overtaken).into_iter();
        *self = Truth {
            orders: orders.map(|(prompt, utt)| (shift(prompt), utt)).collect(),
            worked: worked.map(shift).collect(),
            overtaken: overtaken.map(shift).collect(),
            restarts: self.restarts + 1,
            ..Truth::default()
        };
    }

    fn is_newest_attempt(&self, prompt: PromptId) -> bool {
        let order = self.orders.get(&prompt);
        let orders = self.orders.range(..PromptId(BEFORE_A_RESTART));
        let newest = orders.rev().find(|(_, utt)| Some(*utt) == order);
        newest.is_some_and(|(newest, _)| *newest == prompt)
    }

    /// What an event means, before the machine has seen it.
    pub fn follow_event(&mut self, now_ms: u64, cause: Option<u64>, event: &Event) {
        match event {
            Event::PromptAccepted { prompt } => {
                self.renewed_ms.insert(*prompt, now_ms);
                if let Some(sent) = self.sent.get_mut(prompt) {
                    // Only now anybody can tell that a turn has read it.
                    if !sent.is_accepted && sent.is_over && !sent.is_settled && !sent.is_told {
                        self.just_ended.push(*prompt);
                    }
                    sent.is_accepted = true;
                    if !self.accepted.contains(prompt) {
                        self.accepted.push(*prompt);
                    }
                }
            }
            Event::PromptRefused { prompt, .. } => {
                if let Some(sent) = self.sent.get_mut(prompt) {
                    sent.is_refused = true;
                }
            }
            Event::PromptDone {
                prompt, aborted, ..
            } => {
                if *aborted {
                    self.aborted.insert(*prompt);
                    // Whoever stopped it needs no reminder.
                    self.just_ended.retain(|ended| ended != prompt);
                    let sent = self.sent.get(prompt).filter(|_| self.is_turn_running);
                    if sent.is_some_and(Sent::is_in_mind) && self.orders.contains_key(prompt) {
                        self.stopped_in_turn.push(*prompt);
                    }
                }
                self.silent.remove(prompt);
                let is_newest = self.is_newest_attempt(*prompt);
                let is_running = self.is_turn_running;
                let Some(sent) = self.sent.get_mut(prompt).filter(|sent| !sent.is_reported) else {
                    return;
                };
                sent.is_reported = true;
                sent.is_lost = false;
                let is_stopped = *aborted && is_newest && !sent.is_settled;
                if !sent.is_over {
                    sent.end(is_running && !aborted);
                    if !sent.is_told && !aborted {
                        self.just_ended.push(*prompt);
                    }
                }
                if let Some(order) = self.orders.get(prompt).filter(|_| is_stopped) {
                    self.take_back(*order);
                }
            }
            Event::TurnStarted => {
                self.note_overtaken();
                self.begin_turn();
                self.is_adrift |= !self.is_turn_running;
            }
            Event::ToolCall { .. } => self.begin_turn(),
            Event::TurnEnded { error, .. } => self.end_turn(error.is_some()),
            Event::AgentDown { .. } => self.end_everything(),
            Event::WorkerDone { worker, report, .. } => {
                let is_known = |job: &Job| job.worker == *worker && Some(job.seq) == cause;
                if self.jobs.iter().any(is_known) {
                    let found = self.find_jobs(*worker, cause.unwrap_or(u64::MAX));
                    self.found.insert(report.clone(), found);
                    self.jobs
                        .retain(|job| job.worker != *worker || Some(job.seq) > cause);
                }
            }
            _ => {}
        }
    }

    /// The assistant wants to say something.
    pub fn note_text(&mut self, is_end_told: bool) {
        self.texts.push((self.find_what_is_in_mind(), is_end_told));
    }

    /// These texts were heard, or shown because the voices failed.
    pub fn note_speech_over(&mut self, texts: &[usize], has_failed: bool) {
        let mut found = Found::default();
        for text in texts {
            let (about, is_end_told) = &self.texts[*text];
            if !has_failed && !is_end_told {
                return;
            }
            found.may_be_for.extend(&about.may_be_for);
            found.is_for_nobody |= about.is_for_nobody;
            found.doubts.extend(&about.doubts);
        }
        self.speech_news.push(SpeechNews {
            has_failed,
            found,
            carried_by: None,
        });
    }

    /// News that did not arrive, or that nobody has surely read, is told again.
    fn take_speech_news(&mut self, prompt: PromptId, news: &[News]) -> Vec<Found> {
        let mut found = Vec::new();
        for (wanted, has_failed) in [(News::SpeechFinished, false), (News::SpeechFailed, true)] {
            let count = news.iter().filter(|it| **it == wanted).count();
            let is_read = |it: &SpeechNews| {
                let sent = it.carried_by.map(|it| &self.sent[&it]);
                sent.is_some_and(|it| it.is_begun && it.is_accepted && !it.is_begun_early)
            };
            let told = self.speech_news.iter_mut().rev();
            let mut told: Vec<_> = told.filter(|it| it.has_failed == has_failed).collect();
            told.sort_by_key(|it| is_read(it));
            for told in told.into_iter().take(count) {
                told.carried_by = Some(prompt);
                found.push(told.found.clone());
            }
        }
        found
    }

    /// What the news is about.
    fn find_owners(&self, news: &News) -> Found {
        let ask = match news {
            News::Worker {
                report,
                from_before: false,
                ..
            } => return self.found.get(report).cloned().unwrap_or_default(),
            News::Asked { ask, .. } => Some(*ask),
            News::Refused { what, .. } => read_ask(what),
            News::Unreported => {
                return Found {
                    may_be_for: self.list_unreported(),
                    ..Found::default()
                };
            }
            _ => None,
        };
        let asked = ask.and_then(|ask| self.asks.get(&ask));
        asked.map(|asked| asked.found.clone()).unwrap_or_default()
    }

    pub fn send(&mut self, now_ms: u64, prompt: PromptId, body: &Prompting, arrives: bool) {
        let news = match body {
            Prompting::Order(facts) => {
                self.orders.insert(prompt, facts.utt);
                self.renewed_ms.insert(prompt, now_ms);
                &facts.news
            }
            Prompting::News(news) => news,
        };

        let is_order = self.orders.contains_key(&prompt);
        let mut about: Vec<_> = is_order.then_some(prompt).into_iter().collect();
        let is_speech = |it: &&News| matches!(it, News::SpeechFinished | News::SpeechFailed);
        let others = news.iter().filter(|it| !is_speech(it));
        let mut owners: Vec<_> = others.map(|item| self.find_owners(item)).collect();
        owners.extend(self.take_speech_news(prompt, news));
        let is_nobodys = |it: &Found| it.is_for_nobody || it.may_be_for.is_empty();
        let is_for_nobody = owners.iter().any(is_nobodys);
        let doubts = owners.iter().flat_map(|it| it.doubts.clone()).collect();
        about.extend(owners.into_iter().flat_map(|it| it.may_be_for));
        let is_reminder = news.contains(&News::Unreported);
        if is_reminder {
            // One that was never read is told again, but not the order that it came with.
            let unread = self.sent.iter();
            let unread = unread.filter(|(_, it)| it.is_reminder && !it.is_begun && !it.is_told);
            about.extend(unread.flat_map(|(own, it)| {
                let others = it.about.iter().filter(move |about| *about != own);
                others.copied()
            }));
        }
        self.sent.insert(
            prompt,
            Sent {
                arrives,
                about,
                is_for_nobody,
                doubts,
                is_reminder,
                is_begun: false,
                is_accepted: false,
                is_refused: false,
                is_reported: false,
                is_told: false,
                is_over: false,
                is_remembered: false,
                is_taken_in: false,
                is_begun_early: false,
                is_lost: false,
                is_settled: false,
                is_read: false,
            },
        );
    }

    fn take_back(&mut self, order: UttId) {
        let attempts = self.orders.iter().filter(|(_, utt)| **utt == order);
        self.taken_back.extend(attempts.map(|(prompt, _)| *prompt));
    }

    /// GRUVE took a report, so the person knows how it stands.
    pub fn note_report(&mut self) {
        self.just_ended.clear();
        for sent in self.sent.values_mut() {
            sent.is_told |= sent.is_in_mind() || sent.is_reminder;
        }
    }

    pub fn note_work(&mut self) {
        self.worked.extend(self.intent);
        let early = |sent: &Sent| !sent.is_accepted || sent.is_begun_early;
        let sent = self.sent.iter();
        let sent = sent.filter(|(_, sent)| sent.is_in_mind() && early(sent));
        self.unplaced.extend(sent.map(|(prompt, _)| *prompt));
    }

    pub fn leave_workers_behind(&mut self) {
        for known in self.workers.values_mut() {
            known.is_from_before = true;
        }
    }

    // What has to agree with it

    fn check_job(
        &mut self,
        now_ms: u64,
        order: UttId,
        has_exact_steps: bool,
    ) -> Result<(), Broken> {
        let is_live = |prompt: &PromptId| !self.taken_back.contains(prompt);
        let mut attempts = self.orders.iter().filter(|(_, utt)| **utt == order);
        demand(
            attempts.any(|(prompt, _)| is_live(prompt)),
            "work is given for an order that was taken back",
        )?;

        // The machine may send a reminder of an order that the assistant did report on, if that was
        // before its confirmation or its own turn. It does not say of which.
        let mut intents = self.find_what_is_in_mind().may_be_for;
        let mut sent = self.sent.values();
        if sent.any(|sent| sent.is_in_mind() && sent.is_reminder) {
            let ended = self.sent.iter();
            let ended = ended.filter(|(_, sent)| sent.is_over);
            let ended = ended.map(|(prompt, _)| *prompt);
            intents.extend(ended.filter(|prompt| self.orders.contains_key(prompt)));
        }
        if intents.is_empty() || self.is_anything_unclear() || self.may_anything_have_arrived() {
            return Ok(());
        }
        demand(
            intents.iter().any(is_live),
            "work is given although everything in mind was taken back",
        )?;
        let is_fresh = |prompt: &PromptId| now_ms - self.renewed_ms[prompt] <= ORDER_LIVES_MS;
        demand(
            !has_exact_steps || intents.iter().any(|it| is_live(it) && is_fresh(it)),
            "an old order allows exact steps",
        )
    }

    fn add_job(&mut self, worker: WorkerId, seq: u64) {
        // The assistant knows what was taken back. It gave this for something else that it has.
        let is_live = |prompt: &PromptId| !self.taken_back.contains(prompt);
        let owner = self
            .intent
            .filter(is_live)
            .or_else(|| self.list_intents().into_iter().rfind(is_live));
        let Found {
            may_be_for: given_with,
            is_for_nobody,
            doubts,
        } = self.find_what_is_in_mind();
        self.workers.entry(worker).or_default().last_owner = owner;
        self.jobs.push(Job {
            worker,
            seq,
            owner,
            is_for_nobody: is_for_nobody || given_with.is_empty(),
            given_with,
            doubts,
        });
        self.note_work();
    }

    fn check_order(&self, prompt: PromptId, body: &Prompting) -> Result<(), Broken> {
        let Prompting::Order(facts) = body else {
            return Ok(());
        };
        let has_worked = |utt: UttId| {
            let mut attempts = self.orders.iter().filter(|(_, order)| **order == utt);
            attempts.any(|(attempt, _)| {
                let is_known = self.worked.contains(attempt) && !self.overtaken.contains(attempt);
                *attempt != prompt && is_known
            })
        };
        demand(
            facts.resend || !has_worked(facts.utt),
            "an order that has been worked on is sent as if it was new",
        )?;
        demand(
            !facts.missing.iter().any(|utt| has_worked(*utt)),
            "an order that has been worked on is called missing",
        )
    }

    pub fn follow_effect(&mut self, now_ms: u64, seq: u64, effect: &Effect) -> Result<(), Broken> {
        match effect {
            Effect::Prompt { prompt, body } => self.check_order(*prompt, body)?,
            Effect::StopAgent | Effect::NewSession | Effect::StartAgent => self.end_everything(),
            // A program that stays silent is as good as dead.
            Effect::Emit(Event::Notice {
                problem: Some(Problem::Agent),
                ..
            }) => self.end_everything(),
            Effect::ReleaseDesk => {
                self.taken_back.extend(self.orders.keys());
                self.just_ended.clear();
            }
            Effect::StartWorker {
                worker,
                order,
                steps,
                ..
            } => {
                self.check_job(now_ms, *order, !steps.is_empty())?;
                self.add_job(*worker, seq);
            }
            Effect::TellWorker {
                worker,
                order,
                steps,
                ..
            } => {
                self.check_job(now_ms, *order, !steps.is_empty())?;
                let known = self.workers.get(worker).ok_or("nobody knows the worker")?;
                demand(
                    !known.is_from_before,
                    "a worker from before is given more work",
                )?;
                let owner = known.last_owner;
                let is_live = |owner| !self.taken_back.contains(&owner);
                demand(
                    owner.is_none_or(|owner| is_live(owner) || self.unplaced.contains(&owner)),
                    "a worker goes on for an order that was taken back",
                )?;
                self.add_job(*worker, seq);
            }
            Effect::StopWorker { worker } => self.jobs.retain(|job| job.worker != *worker),
            Effect::AnswerAsk { ask, allow: true } => {
                let owner = self.asks[ask].owner;
                demand(
                    owner.is_none_or(|owner| !self.taken_back.contains(&owner)),
                    "a step is allowed for an order that was taken back",
                )?;
                if let Some(owner) = owner {
                    self.renewed_ms.insert(owner, now_ms);
                }
            }
            Effect::Emit(Event::UttRest {
                utt,
                rest: Rest::Dropped,
            }) => self.take_back(*utt),
            // It asks for nothing until it is sent again.
            Effect::Emit(Event::UttRest {
                utt,
                rest: Rest::Kept(_),
            }) => {
                let orders = &self.orders;
                self.just_ended
                    .retain(|ended| orders.get(ended) != Some(utt));
            }
            _ => {}
        }
        Ok(())
    }

    /// GRUVE said "cancelled" about the order.
    pub fn check_cancelled(&self, order: UttId) -> Result<(), Broken> {
        let is_its_own = |prompt: &PromptId| {
            self.orders.get(prompt) == Some(&order) && !self.unplaced.contains(prompt)
        };
        demand(
            !self
                .jobs
                .iter()
                .any(|job| job.owner.as_ref().is_some_and(is_its_own)),
            "an order is cancelled while a worker is busy with it",
        )?;
        demand(
            !self
                .sent
                .iter()
                .any(|(prompt, sent)| is_its_own(prompt) && sent.is_in_mind()),
            "an order is cancelled that the assistant may still begin with",
        )
    }

    /// GRUVE said that a worker is busy with the order, or only that it may be.
    pub fn check_busy(&self, order: Option<UttId>, is_certain: bool) -> Result<(), Broken> {
        let is_its_own = |job: &Job| {
            let owner = job.owner.and_then(|owner| self.orders.get(&owner));
            owner.is_none() || order.is_none() || owner == order.as_ref()
        };
        let is_true = match is_certain {
            true => self.jobs.iter().any(is_its_own),
            false => !self.jobs.is_empty(),
        };
        demand(is_true, "GRUVE says that a worker is busy, and it is not")
    }

    pub fn check_complete(&self) -> Result<(), Broken> {
        let is_ours = |job: &Job| !self.workers[&job.worker].is_from_before;
        demand(
            !self.jobs.iter().any(is_ours),
            "complete is heard while a worker is running",
        )
    }

    pub fn check_open_asks(&self, open: impl Iterator<Item = AskId>) -> Result<(), Broken> {
        for ask in open {
            let Asked { worker, owner, .. } = self.asks[&ask];
            let is_live = |owner| !self.taken_back.contains(&owner);
            demand(
                owner.is_none_or(|owner| is_live(owner) || self.unplaced.contains(&owner)),
                "a question for an order that was taken back stays open",
            )?;
            demand(
                worker.is_none() || self.jobs.iter().any(|job| Some(job.worker) == worker),
                "a question stays open although nobody waits for it",
            )?;
        }
        Ok(())
    }

    /// Being careful must not mean refusing everything.
    pub fn check_refused_ask(&self, ask: AskId) -> Result<(), Broken> {
        // Whether these were stopped in time is not known.
        let mut aborted = self.aborted.iter();
        let is_unclear = |prompt| self.unplaced.contains(prompt) || self.shifted.contains(prompt);
        let asked = &self.asks[&ask];
        let is_clear = asked.owner.is_some()
            && asked.worker.is_some()
            && self.taken_back.is_empty()
            && !aborted.any(is_unclear);
        demand(!is_clear, "a question is refused for no reason")
    }

    /// Whether the assistant has the same order twice. Then nobody can tell which of the two a
    /// turn is for.
    fn has_come_twice(&self, order: UttId) -> bool {
        let attempts = self.accepted.iter();
        let attempts = attempts.filter(|prompt| self.orders.get(prompt) == Some(&order));
        attempts.count() > 1
    }

    pub fn check_refused_work(&self, answer: &str) -> Result<(), Broken> {
        let own = |(prompt, sent): (&PromptId, &Sent)| {
            let is_running = sent.is_in_mind() && sent.is_accepted && !sent.is_over;
            // Once something is stopped, an order whose turn is in doubt has to wait.
            let is_placed = !sent.is_begun_early && !self.shifted.contains(prompt);
            let is_clear = is_placed || (self.aborted.is_empty() && self.taken_back.is_empty());
            let order = self.orders.get(prompt);
            is_running
                && is_clear
                && order.is_some_and(|order| !self.has_come_twice(*order))
                && !self.taken_back.contains(prompt)
        };
        demand(
            !answer.starts_with("There is no order") || !self.sent.iter().any(own),
            "an order is told that nobody asks for it",
        )?;
        demand(
            !answer.contains("taken back")
                || !self.aborted.is_empty()
                || !self.taken_back.is_empty(),
            "an order is called taken back, and none was",
        )
    }
}
