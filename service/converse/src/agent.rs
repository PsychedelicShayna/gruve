//! The assistant's program, as the machine needs it.
//!
//! The machine expects three things that NeoPi does not promise. Nothing of a stopped turn may
//! arrive once the next prompt is under way. A program that is replaced must not report its
//! end. And why a program ended is worth a sentence, which only its error output knows.

use std::collections::{HashSet, VecDeque};
use std::pin::Pin;

use gruve_events::{CallId, Event, Problem, PromptId};
use gruve_neopi::{Assistant, Delivery, Heard};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;

use crate::clock::Clock;
use crate::complain::complain;

/// The most characters of the program's own explanation that are shown.
const EXPLANATION_LIMIT: usize = 300;

type Launching = Pin<Box<dyn Future<Output = anyhow::Result<Assistant>> + Send>>;

/// Starts the program. The number is that of the event that led to it.
pub type Launcher = Box<dyn Fn(u64) -> Launching + Send>;

/// Something to do for the program. `cause` is the event that led to it.
pub enum Errand {
    Prompt {
        prompt: PromptId,
        message: String,
        delivery: Delivery,
        cause: u64,
    },
    AbortRetry,
    Probe {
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
        matches!(self, Errand::Prompt { .. } | Errand::NewSession { .. })
    }
}

pub struct Report {
    pub heard: Heard,
    pub at_ms: u64,
    /// How many stops were complete at that time.
    stops: u32,
}

/// What NeoPi still has to end after a stop.
#[derive(Default)]
struct Unfinished {
    prompts: HashSet<PromptId>,
    is_turn_open: bool,
}

impl Unfinished {
    fn follow(&mut self, event: &Event) {
        match event {
            Event::TurnStarted => self.is_turn_open = true,
            Event::TurnEnded { .. } => self.is_turn_open = false,
            Event::PromptRefused { prompt, .. } | Event::PromptDone { prompt, .. } => {
                self.prompts.remove(prompt);
            }
            _ => {}
        }
    }

    fn is_empty(&self) -> bool {
        self.prompts.is_empty() && !self.is_turn_open
    }
}

async fn run_errand(assistant: &mut Assistant, errand: Errand) {
    let sent = match errand {
        Errand::Prompt {
            prompt,
            message,
            delivery,
            cause,
        } => assistant.prompt(prompt, &message, delivery, cause).await,
        Errand::AbortRetry => assistant.abort_retry().await,
        Errand::Probe { cause } => assistant.probe(cause).await,
        Errand::NewSession { cause } => assistant.new_session(cause).await,
        Errand::Answer { call, text, error } => assistant.answer(&call, &text, error).await,
        Errand::Stop => assistant.stop().await,
    };
    if let Err(why) = sent {
        // The program is gone. Its end is reported when its output closes.
        complain("the assistant", format!("{why:#}"));
    }
}

/// Why the program ended, in its own words.
fn explain(why: &str, cause: Option<u64>) -> Heard {
    let why: String = why.chars().take(EXPLANATION_LIMIT).collect();
    Heard {
        event: Event::Notice {
            text: format!("The assistant's program ended: {why}"),
            hint: None,
            problem: Some(Problem::Agent),
        },
        cause,
    }
}

/// Runs one program from its start to its end.
async fn attend(
    launching: Launching,
    cause: u64,
    mut errands: UnboundedReceiver<Errand>,
    reports: UnboundedSender<Report>,
    clock: Clock,
) {
    let mut stops = 0;
    // If nobody listens any more, this task is about to be ended.
    let report = |heard, stops| {
        let at_ms = clock.now_ms();
        let _ = reports.send(Report {
            heard,
            at_ms,
            stops,
        });
    };

    let mut assistant = match launching.await {
        Ok(assistant) => assistant,
        Err(why) => {
            let down = Event::AgentDown {
                problem: Problem::Agent,
            };
            report(
                Heard {
                    event: down,
                    cause: Some(cause),
                },
                stops,
            );
            report(explain(&format!("{why:#}"), Some(cause)), stops);
            return;
        }
    };

    let mut unfinished = Unfinished::default();
    let mut stops_under_way = 0;
    let mut held_back = VecDeque::new();
    loop {
        tokio::select! {
            Some(errand) = errands.recv() => {
                if stops_under_way > 0 && errand.begins_something_new() {
                    held_back.push_back(errand);
                    continue;
                }
                match &errand {
                    Errand::Prompt { prompt, .. } => {
                        unfinished.prompts.insert(*prompt);
                    }
                    Errand::Stop => {
                        stops_under_way += 1;
                        // A prompt that was not sent yet is stopped by never sending it.
                        held_back.retain(|errand| !matches!(errand, Errand::Prompt { .. }));
                    }
                    _ => {}
                }
                run_errand(&mut assistant, errand).await;
            }
            heard = assistant.next() => {
                let Some(heard) = heard else {
                    let why = assistant.why_it_ended().unwrap_or_default();
                    report(explain(why, None), stops);
                    return;
                };
                unfinished.follow(&heard.event);
                report(heard, stops);
            }
        }

        if stops_under_way > 0 && unfinished.is_empty() {
            stops += stops_under_way;
            stops_under_way = 0;
            for errand in held_back.drain(..) {
                if let Errand::Prompt { prompt, .. } = &errand {
                    unfinished.prompts.insert(*prompt);
                }
                run_errand(&mut assistant, errand).await;
            }
        }
    }
}

struct Program {
    errands: UnboundedSender<Errand>,
    reports: UnboundedReceiver<Report>,
    task: AbortHandle,
}

impl Drop for Program {
    /// Ends the program as well, because the task owns it.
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
            | Event::TurnEnded { .. }
            | Event::AgentRetry { .. }
            | Event::ReportSeen { .. }
            | Event::ToolCall { .. }
    )
}

pub struct Agent {
    launcher: Launcher,
    clock: Clock,
    program: Option<Program>,
    /// How often this program was told to stop.
    stops: u32,
}

impl Agent {
    pub fn new(launcher: Launcher, clock: Clock) -> Agent {
        Agent {
            launcher,
            clock,
            program: None,
            stops: 0,
        }
    }

    /// Replaces a program that still runs. Nothing more is heard of that one.
    pub fn start(&mut self, cause: u64) {
        let (errands, its_errands) = mpsc::unbounded_channel();
        let (its_reports, reports) = mpsc::unbounded_channel();
        self.program = None;
        self.stops = 0;

        let task = attend(
            (self.launcher)(cause),
            cause,
            its_errands,
            its_reports,
            self.clock,
        );
        self.program = Some(Program {
            errands,
            reports,
            task: tokio::spawn(task).abort_handle(),
        });
    }

    /// Without a program nothing happens. The machine waits for each answer only so long.
    pub fn send(&mut self, errand: Errand) {
        if let Errand::Stop = errand {
            self.stops += 1;
        }
        if let Some(program) = &self.program {
            let _ = program.errands.send(errand);
        }
    }

    /// The next thing that the program reports. May be dropped halfway.
    pub async fn next(&mut self) -> Report {
        loop {
            let Some(program) = &mut self.program else {
                return std::future::pending().await;
            };
            match program.reports.recv().await {
                Some(report)
                    if report.stops < self.stops && belongs_to_a_turn(&report.heard.event) => {}
                Some(report) => return report,
                None => self.program = None,
            }
        }
    }
}
