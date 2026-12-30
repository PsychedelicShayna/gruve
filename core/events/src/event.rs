//! Everything that can happen.

use serde::{Deserialize, Serialize};

use crate::{
    AskId, Began, CallId, Command, Cue, EarState, Ending, Kind, Outcome, Phrase, Problem, PromptId,
    Purpose, Refused, Report, Rest, SegId, SpeechId, Stage, Step, Timer, UttId, Witness, WorkerId,
};

/// What NeoPi reported about a request to shorten its current context.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compaction {
    Summarised,
    Unneeded,
    Failed,
}

/// Only the presentation status of a call. No transcription or provider data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveIndicator {
    pub label: String,
    pub listening: bool,
    /// Explicit choice for this call only. None always means primary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
}

/// The two sides of a realtime conversation count turns independently.
/// The operator can also write an answer before the presenter speaks it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveSource {
    User,
    Assistant,
    Backend,
}

/// The latest text *replaces* this speaker's turn, including on correction.
/// A final empty string withdraws the turn. Only opt-in displays see these.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LiveCaption {
    pub source: LiveSource,
    pub turn: u64,
    pub speaker: String,
    pub text: String,
    #[serde(rename = "final")]
    pub settled: bool,
}

/// A call of one of GRUVE's tools by the assistant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Report(Report),
    Speak {
        /// Empty when `worker` is given.
        text: String,
        /// Read the text that this worker left for reading aloud.
        worker: Option<WorkerId>,
        purpose: Purpose,
    },
    Delegate {
        task: String,
        kind: Option<Kind>,
        steps: Vec<Step>,
        worker: Option<WorkerId>,
        folder: Option<String>,
        stop: bool,
    },
    /// The arguments do not match the schema.
    Invalid {
        name: String,
        why: String,
    },
}

/// One thing that happened. Its wire name is `group.what`, or a single word.
///
/// `sample` counts 16 kHz mono samples since the microphone opened.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    // Hearing
    #[serde(rename = "mic.up")]
    MicUp { source: String },
    #[serde(rename = "mic.down")]
    MicDown { why: Problem },
    #[serde(rename = "speech.start")]
    SpeechStart { seg: SegId, sample: u64 },
    /// Live only, 10 per second. Never written to the journal. `prob` is from 0 to 1.
    #[serde(rename = "speech.level")]
    SpeechLevel { seg: SegId, sample: u64, prob: f32 },
    #[serde(rename = "speech.end")]
    SpeechEnd { seg: SegId, from: u64, to: u64 },
    /// Whether anything except GRUVE makes sound on this PC.
    #[serde(rename = "pc.audio")]
    PcAudio { playing: bool },
    /// Sent when the second listen confirms the phrase, and again with `closed` when its
    /// segment ends. `before` and `after` are the words around the phrase. `onset` is the first
    /// sample of the person's sentence, not of the phrase.
    #[serde(rename = "wake.heard")]
    WakeHeard {
        seg: SegId,
        phrase: Phrase,
        onset: u64,
        before: Vec<String>,
        after: Vec<String>,
        /// Silence before the sentence.
        quiet_ms: u32,
        witness: Witness,
        closed: bool,
    },
    /// The dictation service is recording or delivering.
    #[serde(rename = "dictation")]
    Dictation { active: bool },
    /// Display only. None releases the audio indicator. Never contains speech.
    #[serde(rename = "live.audio")]
    LiveAudio { indicator: Option<LiveIndicator> },
    /// Volatile display only. Clear all call text immediately on None.
    #[serde(rename = "live.caption")]
    LiveCaption { caption: Option<LiveCaption> },

    // Text
    /// A higher `rev` replaces a lower one.
    #[serde(rename = "text.segment")]
    TextSegment {
        seg: SegId,
        rev: u32,
        text: String,
        last: bool,
        witness: Witness,
    },
    #[serde(rename = "text.failed")]
    TextFailed { seg: SegId, problem: Problem },
    /// The whole utterance, recognised in one pass. The envelope's `cause` tells which pass.
    #[serde(rename = "text.whole")]
    TextWhole { utt: UttId, text: String },
    #[serde(rename = "text.whole_failed")]
    TextWholeFailed { utt: UttId, problem: Problem },

    // Judge and clean-up
    /// Three probabilities from 0 to 1.
    #[serde(rename = "judge.answer")]
    JudgeAnswer {
        ask: AskId,
        complete: f32,
        for_us: f32,
        needs_speech: f32,
    },
    #[serde(rename = "judge.failed")]
    JudgeFailed { ask: AskId, problem: Problem },
    #[serde(rename = "shaped")]
    Shaped { utt: UttId, text: String },
    #[serde(rename = "shape.failed")]
    ShapeFailed { utt: UttId, problem: Problem },

    // The assistant
    #[serde(rename = "agent.up")]
    AgentUp,
    #[serde(rename = "agent.down")]
    AgentDown { problem: Problem },
    #[serde(rename = "prompt.accepted")]
    PromptAccepted { prompt: PromptId },
    #[serde(rename = "prompt.refused")]
    PromptRefused { prompt: PromptId, problem: Problem },
    #[serde(rename = "prompt.done")]
    PromptDone {
        prompt: PromptId,
        error: Option<Problem>,
        aborted: bool,
    },
    #[serde(rename = "turn.started")]
    TurnStarted,
    /// A native NeoPi job can resume the foreground conversation without a new order.
    #[serde(rename = "agent.background")]
    AgentBackground { pending: bool },
    #[serde(rename = "turn.ended")]
    TurnEnded {
        text: String,
        error: Option<Problem>,
    },
    #[serde(rename = "agent.retry")]
    AgentRetry { delay_ms: u64, usage: bool },
    /// Any frame from the agent, at most one per second. The answer to `ProbeAgent` is always
    /// sent, with the event that asked as its `cause`. It shows that the process lives, but not
    /// that the turn makes progress.
    #[serde(rename = "agent.alive")]
    AgentAlive,
    /// NeoPi runs Bash directly. Keep only the call ID, never the command or its output.
    #[serde(rename = "shell.started")]
    ShellStarted { call: CallId },
    #[serde(rename = "shell.ended")]
    ShellEnded { call: CallId },
    /// The pre-turn hook can act before a tool or prompt acknowledgement.
    #[serde(rename = "window.step.offered")]
    WindowStepOffered { prompt: PromptId },
    #[serde(rename = "new_session.done")]
    NewSessionDone { ok: bool },
    #[serde(rename = "compact.done")]
    CompactDone { result: Compaction },
    /// A complete `report` call seen in the stream, before the agent runs it.
    #[serde(rename = "report.seen")]
    ReportSeen { call: CallId, report: Report },
    #[serde(rename = "tool.call")]
    ToolCall { call: CallId, tool: Tool },

    // Workers and desk
    /// The machine publishes this for every job it hands out, to a new worker or to one that goes
    /// on, before the effect that hands it out. After a restart, a job that no `worker.done` covers
    /// was lost, unless the worker was stopped. Both name as their `cause` the event that led to
    /// the job; for `worker.done` it is the last job that the result covers.
    #[serde(rename = "worker.began")]
    WorkerBegan {
        worker: WorkerId,
        kind: Kind,
        /// The newest order when the job was handed out, as in `StartWorker`.
        order: UttId,
    },
    #[serde(rename = "worker.progress")]
    WorkerProgress { worker: WorkerId, line: String },
    #[serde(rename = "worker.done")]
    WorkerDone {
        worker: WorkerId,
        outcome: Outcome,
        /// Uncut. Only the prompt shortens it, and says so.
        report: String,
        /// Text for the person's ears. The assistant learns only its length and beginning.
        aloud: Option<String>,
    },
    /// A step that needs the person's word. A `serious` step cannot be undone.
    #[serde(rename = "desk.ask")]
    DeskAsk {
        ask: AskId,
        worker: Option<WorkerId>,
        what: String,
        serious: bool,
    },
    #[serde(rename = "desk.ask_gone")]
    DeskAskGone { ask: AskId },
    #[serde(rename = "desk.done")]
    DeskDone { ask: AskId, ok: bool, why: String },

    /// The machine publishes this when somebody asks for a fresh conversation, before anything is
    /// done about it. Everything before it belongs to the earlier one. The next order may only go
    /// out once `new_session.done` has answered an effect that came with it or later.
    #[serde(rename = "new_session.wanted")]
    NewSessionWanted,

    // Speech and sound
    #[serde(rename = "voice.first")]
    VoiceFirst { speech: SpeechId },
    /// Sent when a sentence begins, and again every second while its sound advances, so that a
    /// long sentence does not look like a stalled voice. `index` counts from 1.
    #[serde(rename = "voice.sentence")]
    VoiceSentence {
        speech: SpeechId,
        index: u16,
        of: u16,
    },
    /// The last sample has left the mixer.
    #[serde(rename = "voice.ended")]
    VoiceEnded { speech: SpeechId },
    #[serde(rename = "voice.failed")]
    VoiceFailed { speech: SpeechId, problem: Problem },
    /// The cue has been heard to its end.
    #[serde(rename = "cue.played")]
    CuePlayed { cue: Cue },

    // The person, by command line, bar or key
    #[serde(rename = "user")]
    User { command: Command },
    /// The person chose what happens to one kept order: send it again, or drop it.
    #[serde(rename = "kept.chosen")]
    KeptChosen { utt: UttId, send: bool },
    #[serde(rename = "typed")]
    Typed { text: String },
    /// Unsent instructions for the live overlay. This is never an order.
    #[serde(rename = "order.draft")]
    OrderDraft { from: u64, text: String },
    /// Final local transcript after the wake phrase or in a reply window. No
    /// microphone samples or words from before the address go with it.
    #[serde(rename = "addressed")]
    Addressed {
        began: Began,
        from: u64,
        text: String,
    },
    #[serde(rename = "key.talk")]
    KeyTalk { down: bool },

    #[serde(rename = "timer.fired")]
    TimerFired { timer: Timer, generation: u32 },

    // Published by the machine for overlay, bar, journal and tests
    /// `until_ms` is the moment, on the clock of `mono_ms`, at which an open window closes if
    /// nobody speaks. It is absent while there is no such moment.
    #[serde(rename = "ear")]
    Ear {
        state: EarState,
        until_ms: Option<u64>,
    },
    #[serde(rename = "wake.refused")]
    WakeRefused { why: Refused },
    #[serde(rename = "utt.began")]
    UttBegan { utt: UttId, began: Began, from: u64 },
    #[serde(rename = "utt.text")]
    UttText {
        utt: UttId,
        seg: SegId,
        text: String,
    },
    #[serde(rename = "utt.ended")]
    UttEnded { utt: UttId, ending: Ending },
    #[serde(rename = "utt.reopened")]
    UttReopened { utt: UttId },
    #[serde(rename = "utt.stage")]
    UttStage { utt: UttId, stage: Stage },
    #[serde(rename = "utt.rest")]
    UttRest { utt: UttId, rest: Rest },
    #[serde(rename = "held")]
    Held { report: Option<Report> },
    #[serde(rename = "run.open")]
    RunOpen { open: bool },
    /// Whether GRUVE's own voice may be heard, by the microphone too. That is from when it is asked
    /// to speak, because the report of its first word can be late or lost, until it has ended or
    /// has to be silent. After a restart, the journal tells with it what was said over the voice.
    #[serde(rename = "voice.audible")]
    VoiceAudible { audible: bool },
    /// The assistant now knows everything that workers brought back. Whatever comes after this in
    /// the journal is told again after a restart.
    #[serde(rename = "results.told")]
    ResultsTold,
    /// A plain sentence for the overlay, and what to say next.
    #[serde(rename = "notice")]
    Notice {
        text: String,
        hint: Option<String>,
        problem: Option<Problem>,
    },
}
