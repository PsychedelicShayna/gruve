//! Takes everything out of an event that a person, a program or a model wrote.

use gruve_events::{Envelope, Event, Report, Tool};

/// The same event with every text emptied. What happened, when and to whom stays, so that a
/// restart still finds, for example, that a worker came back.
///
/// The steps of a job go as a whole, because single keys can spell a word too.
///
/// Every field is named, so that a new one in these events cannot be overlooked here. For all
/// other events, the test `no_word_reaches_the_log` finds a text that was forgotten.
pub fn without_words(envelope: &Envelope) -> Envelope {
    let mut envelope = envelope.clone();
    match &mut envelope.event {
        Event::MicUp { source: text }
        | Event::TurnEnded { text, error: _ }
        | Event::WorkerProgress {
            worker: _,
            line: text,
        }
        | Event::DeskAsk {
            ask: _,
            worker: _,
            what: text,
            serious: _,
        }
        | Event::DeskDone {
            ask: _,
            ok: _,
            why: text,
        }
        | Event::Typed { text }
        | Event::OrderDraft { text, .. }
        | Event::Addressed { text, .. } => text.clear(),
        Event::WorkerDone {
            worker: _,
            outcome: _,
            report,
            aloud,
        } => {
            report.clear();
            empty(aloud);
        }
        Event::Notice {
            text,
            hint,
            problem: _,
        } => {
            text.clear();
            empty(hint);
        }
        Event::Held {
            report: Some(report),
        } => empty_note(report),
        Event::ShellStarted { call } | Event::ShellEnded { call } => call.0.clear(),
        Event::ReportSeen { call, report } => {
            call.0.clear();
            empty_note(report);
        }
        Event::ToolCall { call, tool } => {
            call.0.clear();
            empty_tool(tool);
        }
        _ => {}
    }
    envelope
}

fn empty(text: &mut Option<String>) {
    if let Some(text) = text {
        text.clear();
    }
}

fn empty_note(report: &mut Report) {
    let Report { state: _, note } = report;
    note.clear();
}

fn empty_tool(tool: &mut Tool) {
    match tool {
        Tool::Report(report) => empty_note(report),
        Tool::Speak {
            text,
            worker: _,
            purpose: _,
        } => text.clear(),
        Tool::Delegate {
            task,
            kind: _,
            steps,
            worker: _,
            folder,
            stop: _,
        } => {
            task.clear();
            steps.clear();
            empty(folder);
        }
        Tool::Invalid { name, why } => {
            name.clear();
            why.clear();
        }
    }
}
