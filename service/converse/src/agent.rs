//! The assistant's program, as the machine needs it.
//!
//! The machine expects things that NeoPi does not promise. Nothing of a stopped turn may arrive
//! once the next prompt is under way. A program that is replaced must not report its end. One that
//! no longer does what it is told has to count as gone. And why a program ended is worth a
//! sentence, which only its error output knows.

use std::collections::{HashSet, VecDeque};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gruve_events::{CallId, Event, Problem, PromptId, Prompting};
use gruve_neopi::{Assistant, Delivery, Heard};
use gruve_orders::{Surroundings, WindowThen, render};
use gruve_steps::WindowAtStart;
use tokio::sync::Notify;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, WeakUnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

use crate::clock::Clock;
use crate::complain::complain;
use crate::handle::{Arrived, Input};

/// NeoPi ends a stopped turn within about a second. Until then the next prompt waits, so this is
/// less than the machine waits for its acceptance.
const STOP_LIMIT: Duration = Duration::from_secs(10);
/// A command is short, so NeoPi takes it at once.
const WRITE_LIMIT: Duration = Duration::from_secs(5);
/// A program that takes no more commands is usually gone, and its output says so in a moment.
const LAST_WORDS_LIMIT: Duration = Duration::from_secs(1);
/// NeoPi writes the result of a prompt right behind the end of its turn.
const RESULT_LIMIT: Duration = Duration::from_secs(1);
/// A program that was killed is gone in a moment, unless the system itself is stuck.
const END_LIMIT: Duration = Duration::from_secs(5);

/// The most characters of the program's own explanation that are shown.
const EXPLANATION_LIMIT: usize = 300;

/// What a tool call of a stopped turn gets for an answer.
const STOPPED: &str = "This turn was stopped. End your turn.";

type Launching = Pin<Box<dyn Future<Output = anyhow::Result<Assistant>> + Send>>;

/// Starts the program. The number is that of the event that led to it.
pub type Launcher = Box<dyn Fn(u64) -> Launching + Send + Sync>;

/// Something to do for the program. `cause` is the event that led to it.
pub enum Errand {
    Prompt {
        prompt: PromptId,
        body: Box<Prompting>,
        capture_gap: bool,
        data_mark: String,
        target: Option<WindowAtStart>,
        image: Option<crate::wake::Image>,
        cause: u64,
    },
    AbortRetry,
    Probe {
        cause: u64,
    },
    Compact {
        cause: u64,
    },
    NewSession {
        cause: u64,
    },
    Answer {
        call: CallId,
        text: String,
        error: bool,
    },
    Stop,
}

impl Errand {
    fn begins_something_new(&self) -> bool {
        matches!(
            self,
            Errand::Prompt { .. } | Errand::NewSession { .. } | Errand::Compact { .. }
        )
    }
}

enum News {
    Heard(Heard),
    /// Nothing is left of the turns that were stopped so far.
    HasStopped,
}

/// Something that a program told. [`Agent::admit`] says whether it still counts.
pub struct Report {
    news: News,
    /// Which program it was, counted from the first.
    program: u32,
    /// How many stops were complete at that time.
    stops: u32,
}

/// What NeoPi still has to end after a stop.
#[derive(Default)]
struct Unfinished {
    prompts: HashSet<PromptId>,
    /// Those of them that NeoPi has accepted.
    accepted: HashSet<PromptId>,
    is_turn_open: bool,
}

impl Unfinished {
    fn follow(&mut self, event: &Event) {
        match event {
            Event::PromptAccepted { prompt } => {
                self.accepted.insert(*prompt);
            }
            Event::TurnStarted => self.is_turn_open = true,
            Event::TurnEnded { .. } => self.is_turn_open = false,
            Event::PromptRefused { prompt, .. } | Event::PromptDone { prompt, .. } => {
                self.prompts.remove(prompt);
                self.accepted.remove(prompt);
            }
            _ => {}
        }
    }

    fn is_empty(&self) -> bool {
        self.prompts.is_empty() && !self.is_turn_open
    }
}

/// Only a separate word at the start of the actual order controls dispatch.
/// A model's proposed transcript repair can never turn a request into an abort.
fn delivery_prefix(text: &str) -> Option<(Delivery, &str)> {
    let (directive, body) = crate::wake::route(text)?;
    if body.is_empty() {
        return None;
    }
    let delivery = match directive {
        "queue" => Delivery::AfterTurn,
        "steer" => Delivery::Interrupt,
        "interrupt" => Delivery::AbortAndPrompt,
        _ => return None,
    };
    Some((delivery, body))
}

fn route(body: &mut Prompting) -> Delivery {
    let Prompting::Order(order) = body else {
        return Delivery::AfterTurn;
    };
    let Some((delivery, text)) = delivery_prefix(&order.raw) else {
        return Delivery::Interrupt;
    };
    order.raw = text.to_owned();
    // If a correction removed or changed the dispatch word, keep the person's
    // original payload rather than interpreting the directive a second time.
    order.cleaned = order.cleaned.as_deref().and_then(|cleaned| {
        let (mode, payload) = delivery_prefix(cleaned)?;
        (mode == delivery).then(|| payload.to_owned())
    });
    delivery
}

#[cfg(test)]
#[test]
fn delivery_words_must_start_an_order_and_leave_a_request() {
    for raw in [
        "Q: what changed",
        "queue, what changed",
        "Cue — what changed",
        "Please queue what changed",
    ] {
        assert_eq!(
            delivery_prefix(raw),
            Some((Delivery::AfterTurn, "what changed"))
        );
    }
    assert_eq!(
        delivery_prefix("Steer: stop soon"),
        Some((Delivery::Interrupt, "stop soon"))
    );
    assert_eq!(
        delivery_prefix("Interrupt. Stop!"),
        Some((Delivery::AbortAndPrompt, "Stop!"))
    );
    for text in [
        "interrupt",
        "interruptions happen",
        "please do not queue this",
        "queue: ",
        "Q&A time",
    ] {
        assert_eq!(delivery_prefix(text), None);
    }
}

async fn run_errand(
    assistant: &mut Assistant,
    errand: Errand,
    reporter: &Reporter,
) -> anyhow::Result<()> {
    match errand {
        Errand::Prompt {
            prompt,
            mut body,
            capture_gap,
            data_mark,
            target,
            image,
            cause,
        } => {
            let window = target
                .as_ref()
                .and_then(WindowAtStart::aim)
                .map(|aim| WindowThen {
                    xid: aim.window,
                    pid: aim.process,
                    title: aim.title.clone(),
                    program: if aim.program.is_empty() {
                        aim.class.clone()
                    } else {
                        aim.program.clone()
                    },
                });
            let surroundings = Surroundings {
                window,
                screen_corner: image.as_ref().map(|picture| picture.name),
                data_mark,
                ..Surroundings::default()
            };
            let delivery = route(&mut body);
            if gruve_orders::offers_window_step(&body, &surroundings) {
                // The hook starts before a model receipt. Record the chance of
                // a side effect before handing these bytes to the subprocess.
                reporter.tell(Heard {
                    event: Event::WindowStepOffered { prompt },
                    cause: Some(cause),
                });
            }
            let mut message = render(&body, &surroundings);
            if capture_gap && let Some(end) = message.find("\n\n") {
                message.insert_str(end, "\nprevious wake capture: interrupted locally, NOT SENT. It started no work. Check live jobs before reporting status. Do not infer an assignment from an earlier topic.");
            }
            assistant
                .prompt_with_image(
                    prompt,
                    &message,
                    delivery,
                    cause,
                    image.as_ref().map(|p| p.jpeg.as_slice()),
                )
                .await
        }
        Errand::AbortRetry => assistant.abort_retry().await,
        Errand::Probe { cause } => assistant.probe(cause).await,
        Errand::NewSession { cause } => assistant.new_session(cause).await,
        Errand::Compact { cause } => assistant.compact(cause).await,
        Errand::Answer { call, text, error } => assistant.answer(&call, &text, error).await,
        Errand::Stop => assistant.stop().await,
    }
}

async fn wait_until(moment: Option<Instant>) {
    match moment {
        Some(moment) => sleep_until(moment).await,
        None => std::future::pending().await,
    }
}

/// Prompts that were handed over and not written yet. Until then they can be withdrawn, wherever
/// they wait.
#[derive(Clone, Default)]
struct Unsent(Arc<Mutex<HashSet<PromptId>>>);

impl Unsent {
    fn add(&self, prompt: PromptId) {
        self.0.lock().unwrap().insert(prompt);
    }

    /// Returns whether it was still there.
    fn take(&self, prompt: PromptId) -> bool {
        self.0.lock().unwrap().remove(&prompt)
    }
}

/// The end of a turn that failed for no clear reason, and what came after it. The result of its
/// prompt may know more.
struct UnclearEnd {
    /// The turn may have worked on these. One that was accepted later cannot explain its end.
    prompts: HashSet<PromptId>,
    /// The first one is the end itself.
    heard: Vec<Heard>,
    until: Instant,
}

/// Puts what one program tells among everything else that arrives.
struct Reporter {
    /// Weak, because a conversation that nobody can reach any more has to end.
    inbox: WeakUnboundedSender<Arrived>,
    clock: Clock,
    program: u32,
    stops: u32,
}

impl Reporter {
    fn tell(&self, heard: Heard) {
        self.send(News::Heard(heard));
    }

    fn send(&self, news: News) {
        let Some(inbox) = self.inbox.upgrade() else {
            return;
        };
        let report = Report {
            news,
            program: self.program,
            stops: self.stops,
        };
        // If this fails, the conversation is over.
        let _ = inbox.send(Arrived {
            input: Input::Agent(report),
            at_ms: self.clock.now_ms(),
        });
    }

    fn tell_down(&self, cause: Option<u64>) {
        let event = Event::AgentDown {
            problem: Problem::Agent,
        };
        self.tell(Heard { event, cause });
    }

    /// Why the program ended, in its own words if it had any.
    fn explain(&self, why: &str, cause: Option<u64>) {
        let why: String = why.chars().take(EXPLANATION_LIMIT).collect();
        let event = Event::Notice {
            text: format!("The assistant's program ended: {why}"),
            hint: None,
            problem: Some(Problem::Agent),
        };
        self.tell(Heard { event, cause });
    }
}

/// Why a program is not attended to any longer.
enum End {
    /// It has told so itself.
    Gone,
    GivenUp(&'static str),
}

/// Looks after one program that runs.
struct Attendant {
    assistant: Assistant,
    reporter: Reporter,
    unfinished: Unfinished,
    stops_under_way: u32,
    stopped_by: Option<Instant>,
    /// What begins something new waits until the stopped turn has ended.
    held_back: VecDeque<Errand>,
    unsent: Unsent,
    unclear_end: Option<UnclearEnd>,
}

impl Attendant {
    fn new(assistant: Assistant, unsent: Unsent, reporter: Reporter) -> Attendant {
        Attendant {
            assistant,
            reporter,
            unfinished: Unfinished::default(),
            stops_under_way: 0,
            stopped_by: None,
            held_back: VecDeque::new(),
            unsent,
            unclear_end: None,
        }
    }

    fn tell_unclear_end(&mut self) {
        let unclear = self.unclear_end.take();
        for heard in unclear.into_iter().flat_map(|unclear| unclear.heard) {
            self.reporter.tell(heard);
        }
    }

    /// Passes on what the program told. If a turn failed, its end waits for the reason, and
    /// everything after it waits too, so that the order stays.
    fn pass_on(&mut self, heard: Heard) {
        let Some(unclear) = &mut self.unclear_end else {
            match &heard.event {
                Event::TurnEnded {
                    error: Some(Problem::Agent),
                    ..
                } if !self.unfinished.accepted.is_empty() => {
                    self.unclear_end = Some(UnclearEnd {
                        prompts: self.unfinished.accepted.clone(),
                        heard: vec![heard],
                        until: Instant::now() + RESULT_LIMIT,
                    });
                }
                _ => self.reporter.tell(heard),
            }
            return;
        };

        let mut is_clear = false;
        if let Event::PromptDone { prompt, error, .. } = &heard.event
            && unclear.prompts.remove(prompt)
        {
            if let Some(reason) = error
                && let Event::TurnEnded { error, .. } = &mut unclear.heard[0].event
            {
                *error = Some(*reason);
                is_clear = true;
            }
            is_clear |= unclear.prompts.is_empty();
        }
        unclear.heard.push(heard);
        if is_clear {
            self.tell_unclear_end();
        }
    }

    async fn hear_last_words(&mut self) -> End {
        let listening = async {
            while let Some(heard) = self.assistant.next().await {
                self.pass_on(heard);
            }
        };
        match timeout(LAST_WORDS_LIMIT, listening).await {
            Ok(()) => End::Gone,
            Err(_) => End::GivenUp("it takes no more commands."),
        }
    }

    /// After a command that was not written completely, no other may follow.
    async fn write(&mut self, errand: Errand) -> Result<(), End> {
        match timeout(
            WRITE_LIMIT,
            run_errand(&mut self.assistant, errand, &self.reporter),
        )
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(self.hear_last_words().await),
            Err(_) => Err(End::GivenUp("it takes no more commands.")),
        }
    }

    async fn obey(&mut self, errand: Errand) -> Result<(), End> {
        if self.stops_under_way > 0 && errand.begins_something_new() {
            self.held_back.push_back(errand);
            return Ok(());
        }
        match &errand {
            Errand::Prompt { prompt, target, .. } => {
                // A typed order can arrive before the X11 reply. Keep the prompt
                // withdrawable and the audio loop free while waiting for that one look.
                while target.as_ref().is_some_and(WindowAtStart::pending) {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                if !self.unsent.take(*prompt) {
                    return Ok(());
                }
                self.unfinished.prompts.insert(*prompt);
            }
            Errand::Stop => {
                self.stops_under_way += 1;
                self.stopped_by = Some(Instant::now() + STOP_LIMIT);
                // A prompt that was not sent yet is stopped by never sending it.
                self.held_back.retain(|errand| {
                    !matches!(errand, Errand::Prompt { .. } | Errand::Compact { .. })
                });
            }
            _ => {}
        }
        self.write(errand).await
    }

    async fn hear(&mut self, heard: Heard) -> Result<(), End> {
        self.unfinished.follow(&heard.event);
        let is_start = heard.event == Event::TurnStarted;
        self.pass_on(heard);

        // NeoPi had not begun with the prompt when it was told to stop.
        if is_start && self.stops_under_way > 0 {
            self.write(Errand::Stop).await?;
        }
        Ok(())
    }

    /// Goes on with what was held back, once nothing of the stopped turn is left.
    async fn go_on_after_stop(&mut self) -> Result<(), End> {
        if self.stops_under_way == 0 || !self.unfinished.is_empty() {
            return Ok(());
        }
        self.reporter.stops += self.stops_under_way;
        self.stops_under_way = 0;
        self.stopped_by = None;
        self.reporter.send(News::HasStopped);
        for errand in std::mem::take(&mut self.held_back) {
            self.obey(errand).await?;
        }
        Ok(())
    }

    async fn attend(&mut self, mut errands: UnboundedReceiver<Errand>) -> Result<Infallible, End> {
        loop {
            let unclear_until = self.unclear_end.as_ref().map(|unclear| unclear.until);
            tokio::select! {
                Some(errand) = errands.recv() => self.obey(errand).await?,
                heard = self.assistant.next() => match heard {
                    Some(heard) => self.hear(heard).await?,
                    None => return Err(End::Gone),
                },
                () = wait_until(unclear_until) => self.tell_unclear_end(),
                () = wait_until(self.stopped_by) => {
                    return Err(End::GivenUp("it did not stop when it was told to."));
                }
            }
            self.go_on_after_stop().await?;
        }
    }
}

/// Returns once the program is gone, because it holds the session that the next one goes on with.
async fn end_assistant(assistant: Assistant) {
    // If this fails, the next one may be refused, and this line says why.
    let about = "ending the assistant's program";
    match timeout(END_LIMIT, assistant.end()).await {
        Ok(Ok(())) => {}
        Ok(Err(why)) => complain(about, format!("{why:#}")),
        Err(_) => complain(about, "it is still there"),
    }
}

/// Runs one program from its start to its end. Once it is replaced, nothing more is told of it.
async fn run_program(
    launching: Launching,
    cause: u64,
    errands: UnboundedReceiver<Errand>,
    unsent: Unsent,
    reporter: Reporter,
    replaced: &Notify,
) {
    let launched = tokio::select! {
        biased;
        () = replaced.notified() => return,
        launched = launching => launched,
    };
    let assistant = match launched {
        Ok(assistant) => assistant,
        Err(why) => {
            reporter.tell_down(Some(cause));
            reporter.explain(&format!("{why:#}"), Some(cause));
            return;
        }
    };

    let mut attendant = Attendant::new(assistant, unsent, reporter);
    let end = tokio::select! {
        biased;
        () = replaced.notified() => return end_assistant(attendant.assistant).await,
        Err(end) = attendant.attend(errands) => end,
    };
    attendant.tell_unclear_end();
    let Attendant {
        assistant,
        reporter,
        ..
    } = attendant;
    match end {
        End::Gone => {
            reporter.explain(assistant.why_it_ended().unwrap_or_default(), None);
            end_assistant(assistant).await;
        }
        End::GivenUp(why) => {
            end_assistant(assistant).await;
            reporter.tell_down(None);
            reporter.explain(why, None);
        }
    }
}

struct Program {
    errands: UnboundedSender<Errand>,
    unsent: Unsent,
    replaced: Arc<Notify>,
    /// Owns the program, so both end together.
    task: JoinHandle<()>,
}

impl Program {
    /// Returns once nothing of it is left.
    async fn end(mut self) {
        self.replaced.notify_one();
        // It fails only if it panicked, and then nothing is left of it either.
        let _ = (&mut self.task).await;
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn belongs_to_a_turn(event: &Event) -> bool {
    matches!(
        event,
        Event::PromptAccepted { .. }
            | Event::PromptRefused { .. }
            | Event::PromptDone { .. }
            | Event::TurnStarted
            | Event::AgentBackground { .. }
            | Event::TurnEnded { .. }
            | Event::AgentRetry { .. }
            | Event::ShellStarted { .. }
            | Event::ShellEnded { .. }
            | Event::WindowStepOffered { .. }
            | Event::ReportSeen { .. }
            | Event::ToolCall { .. }
    )
}

pub struct Agent {
    launcher: Arc<Launcher>,
    inbox: WeakUnboundedSender<Arrived>,
    clock: Clock,
    program: Option<Program>,
    /// Started before an order arrived. The first start request can join the
    /// handshake, so two programs never contend for the same session.
    warming: bool,
    /// How many were started.
    programs: u32,
    /// How often this one was told to stop.
    stops: u32,
    /// How many of those it has done.
    stops_done: u32,
    /// Its end has been heard, or none was started yet.
    is_down: bool,
}

impl Agent {
    /// What the program tells arrives in `inbox`.
    pub fn new(launcher: Launcher, inbox: WeakUnboundedSender<Arrived>, clock: Clock) -> Agent {
        Agent {
            launcher: Arc::new(launcher),
            inbox,
            clock,
            program: None,
            warming: false,
            programs: 0,
            stops: 0,
            stops_done: 0,
            is_down: true,
        }
    }

    /// In hands-free mode the listener and harness can start together. This
    /// makes no model request. A failed handshake is retried on the first order.
    pub fn prepare(&mut self, cause: u64) {
        if self.program.is_none() {
            self.start(cause);
            self.warming = true;
        }
    }

    /// Invalidate replies now. The next launch joins this task before opening
    /// the same conversation, even if the old process is slow to exit.
    pub fn retire(&mut self) {
        self.programs += 1;
        self.warming = false;
        self.is_down = true;
        if let Some(program) = &self.program {
            program.replaced.notify_one();
        }
    }

    /// Adopt an early launch or replace the old program.
    pub fn start(&mut self, cause: u64) {
        if std::mem::take(&mut self.warming) {
            return;
        }
        self.programs += 1;
        self.stops = 0;
        self.stops_done = 0;
        self.is_down = false;
        let reporter = Reporter {
            inbox: self.inbox.clone(),
            clock: self.clock,
            program: self.programs,
            stops: 0,
        };

        let (errands, its_errands) = mpsc::unbounded_channel();
        let unsent = Unsent::default();
        let its_unsent = unsent.clone();
        let replaced = Arc::new(Notify::new());
        let is_replaced = Arc::clone(&replaced);
        let launcher = Arc::clone(&self.launcher);
        let previous = self.program.take();
        let task = tokio::spawn(async move {
            // It holds the session that this one goes on with.
            if let Some(previous) = previous {
                previous.end().await;
            }
            run_program(
                launcher(cause),
                cause,
                its_errands,
                its_unsent,
                reporter,
                &is_replaced,
            )
            .await;
        });
        self.program = Some(Program {
            errands,
            unsent,
            replaced,
            task,
        });
    }

    /// Without a program nothing happens. The machine waits for each answer only so long.
    pub fn send(&mut self, errand: Errand) {
        if let Errand::Stop = errand {
            self.stops += 1;
        }
        if let Some(program) = &self.program {
            if let Errand::Prompt { prompt, .. } = &errand {
                program.unsent.add(*prompt);
            }
            let _ = program.errands.send(errand);
        }
    }

    /// Takes a prompt back, for example because it waited behind a stop and the person thought
    /// better of it. One that NeoPi has already stays there.
    pub fn withdraw(&mut self, prompt: PromptId) {
        if let Some(program) = &self.program {
            program.unsent.take(prompt);
        }
    }

    /// Whether it was told to stop, and has neither done so nor been given up.
    pub fn is_stopping(&self) -> bool {
        !self.is_down && self.stops_done < self.stops
    }

    /// Returns what was heard if it still counts. Ask only when everything that came before it
    /// is done, because that may have stopped the turn or replaced the program.
    pub fn admit(&mut self, report: Report) -> Option<Heard> {
        if report.program != self.programs {
            return None;
        }
        let heard = match report.news {
            News::Heard(heard) => heard,
            News::HasStopped => {
                self.stops_done = report.stops;
                return None;
            }
        };
        if matches!(heard.event, Event::AgentUp | Event::AgentDown { .. }) {
            self.warming = false;
        }
        self.is_down |= matches!(heard.event, Event::AgentDown { .. });
        if report.stops == self.stops || !belongs_to_a_turn(&heard.event) {
            return Some(heard);
        }

        // NeoPi would wait for the answer, and the turn would never end.
        if let Event::ToolCall { call, .. } = heard.event {
            self.send(Errand::Answer {
                call,
                text: STOPPED.to_owned(),
                error: true,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};

    use gruve_neopi::Launch;

    use super::*;

    /// Counts as a program that runs for as long as it exists.
    struct Presence(Arc<AtomicU32>);

    impl Drop for Presence {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }

    #[tokio::test]
    async fn a_program_starts_when_the_one_before_it_is_gone() {
        let running = Arc::new(AtomicU32::new(0));
        let (starts, mut started) = mpsc::unbounded_channel();
        let launcher: Launcher = Box::new({
            let running = Arc::clone(&running);
            move |_| {
                let others = running.fetch_add(1, Ordering::Relaxed);
                starts.send(others).unwrap();
                let presence = Presence(Arc::clone(&running));
                Box::pin(async move {
                    let _presence = presence;
                    std::future::pending().await
                })
            }
        });

        let (inbox, _arrived) = mpsc::unbounded_channel();
        let mut agent = Agent::new(launcher, inbox.downgrade(), Clock::start());
        for cause in 1..=3 {
            agent.start(cause);
            assert_eq!(started.recv().await, Some(0));
        }
    }

    #[tokio::test]
    async fn a_program_is_really_gone_before_the_next_one_starts() {
        const PROGRAMS: u64 = 5;
        let folder = tempfile::tempdir().unwrap();
        let launch = Launch {
            program: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/waiting-neopi.sh"),
            model: None,
            thinking: "low".to_owned(),
            instructions: "Direct.".to_owned(),
            working_folder: folder.path().to_owned(),
            conversation: None,
        };
        let note = folder.path().join("program");
        let is_there = move || {
            let program = std::fs::read_to_string(&note).unwrap();
            Path::new("/proc").join(program.trim()).exists()
        };
        let (starts, mut started) = mpsc::unbounded_channel();
        let launcher: Launcher = Box::new(move |cause| {
            // Here, because a killed program is gone before the next one could notice it.
            starts.send(cause > 1 && is_there()).unwrap();
            let launch = launch.clone();
            Box::pin(async move { Assistant::launch(&launch, cause).await })
        });

        let (inbox, mut arrived) = mpsc::unbounded_channel();
        let mut agent = Agent::new(launcher, inbox.downgrade(), Clock::start());
        for cause in 1..=PROGRAMS {
            agent.start(cause);
            assert_eq!(started.recv().await, Some(false), "start {cause}");
            let Input::Agent(report) = arrived.recv().await.unwrap().input else {
                panic!("nobody else tells anything");
            };
            let heard = agent.admit(report).unwrap();
            assert_eq!((heard.event, heard.cause), (Event::AgentUp, Some(cause)));
        }
    }
}
