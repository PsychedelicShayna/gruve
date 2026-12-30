//! The machine: what all its parts share, and the way each event takes to the right part.

use std::time::Duration;

use gruve_events::{
    AskId, Began, CallId, Clock, Command, Cue, Effect, Envelope, Event, KeptOrder, OpenAsk,
    OpenUtterance, Problem, PromptId, Report, RunningWorker, Snapshot, SpeechId, Timer, Tool,
    UttId, WorkerId,
};

use crate::asks::Asks;
use crate::attempts::Attempts;
use crate::capture::{SAMPLES_PER_MS, Spoken};
use crate::ear::Ear;
use crate::limits::Limits;
use crate::moments::Moments;
use crate::mouth::Mouth;
use crate::run::Run;
use crate::timers::Timers;
use crate::turn::Turn;
use crate::utterance::Utterances;
use crate::workers::Worker;

/// The numbers given out last. A number is never given out twice.
#[derive(Debug, Default)]
pub(crate) struct Numbers {
    utterance: u64,
    ask: u64,
    prompt: u64,
    worker: u32,
    speech: u32,
}

impl Numbers {
    pub(crate) fn next_utterance(&mut self) -> UttId {
        self.utterance += 1;
        UttId(self.utterance)
    }

    pub(crate) fn next_ask(&mut self) -> AskId {
        self.ask += 1;
        AskId(self.ask)
    }

    pub(crate) fn next_prompt(&mut self) -> PromptId {
        self.prompt += 1;
        PromptId(self.prompt)
    }

    pub(crate) fn next_worker(&mut self) -> WorkerId {
        self.worker += 1;
        WorkerId(self.worker)
    }

    pub(crate) fn next_speech(&mut self) -> SpeechId {
        self.speech += 1;
        SpeechId(self.speech)
    }

    // After a restart

    pub(crate) fn continue_after_utterance(&mut self, utt: UttId) {
        self.utterance = self.utterance.max(utt.0);
    }

    /// No number that this event names is used again.
    pub(crate) fn continue_after(&mut self, event: &Event) {
        match event {
            Event::UttBegan { utt, .. } => self.continue_after_utterance(*utt),
            Event::JudgeAnswer { ask, .. } | Event::JudgeFailed { ask, .. } => {
                self.ask = self.ask.max(ask.0);
            }
            Event::PromptAccepted { prompt }
            | Event::PromptRefused { prompt, .. }
            | Event::WindowStepOffered { prompt }
            | Event::PromptDone { prompt, .. } => self.prompt = self.prompt.max(prompt.0),
            Event::WorkerBegan { worker, .. } => self.worker = self.worker.max(worker.0),
            Event::VoiceFirst { speech }
            | Event::VoiceSentence { speech, .. }
            | Event::VoiceEnded { speech }
            | Event::VoiceFailed { speech, .. } => self.speech = self.speech.max(speech.0),
            _ => {}
        }
    }
}

/// What waits for speech or silence counts samples. A slow recogniser cannot make a pause longer.
fn choose_clock(timer: Timer) -> Clock {
    match timer {
        Timer::EndPhrase
        | Timer::JudgePause
        | Timer::JudgeAgain
        | Timer::NoWords
        | Timer::UttLong
        | Timer::UttMax
        | Timer::Heard(_)
        | Timer::Tail => Clock::Audio,
        _ => Clock::Mono,
    }
}

#[derive(Debug)]
pub struct Machine {
    pub(crate) limits: Limits,
    pub(crate) numbers: Numbers,
    pub(crate) timers: Timers,

    /// Place and time of the event that is being handled.
    pub(crate) seq: u64,
    pub(crate) now_ms: u64,
    pub(crate) sample: u64,
    /// The event that it answers, if it answers one.
    pub(crate) cause: Option<u64>,

    pub(crate) ear: Ear,
    pub(crate) utterances: Utterances,
    pub(crate) moments: Moments,
    pub(crate) turn: Turn,
    pub(crate) run: Run,
    pub(crate) mouth: Mouth,
    pub(crate) attempts: Attempts,
    pub(crate) workers: Vec<Worker>,
    pub(crate) asks: Asks,
    /// The last report that waits for the person.
    pub(crate) held: Option<Report>,
    /// An order has been sent since, so the next answer may let go of what is held.
    pub(crate) held_is_answered: bool,
    /// The event with which the assistant last asked something, or said that it holds something.
    pub(crate) held_seq: u64,
    /// Why the last bad sound was played, if it came from GRUVE and not from the assistant.
    pub(crate) last_bad: Option<Problem>,

    effects: Vec<Effect>,
    rows: Vec<&'static str>,
}

impl Machine {
    pub fn new(limits: Limits) -> Machine {
        Machine {
            limits,
            numbers: Numbers::default(),
            timers: Timers::default(),
            seq: 0,
            now_ms: 0,
            sample: 0,
            cause: None,
            ear: Ear::default(),
            utterances: Utterances::default(),
            moments: Moments::default(),
            turn: Turn::default(),
            run: Run::default(),
            mouth: Mouth::default(),
            attempts: Attempts::default(),
            workers: Vec::new(),
            asks: Asks::default(),
            held: None,
            held_is_answered: false,
            held_seq: 0,
            last_bad: None,
            effects: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// The table rows that the last step carried out. A trace names them, so it cannot claim
    /// to cover a row that it never reaches.
    pub fn rows(&self) -> &[&'static str] {
        &self.rows
    }

    pub(crate) fn row(&mut self, name: &'static str) {
        self.rows.push(name);
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn act(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    pub(crate) fn emit(&mut self, event: Event) {
        self.act(Effect::Emit(event));
    }

    pub(crate) fn play_trimmed(&mut self, cue: Cue, trim_db: i8) {
        self.run.played_ms = self.now_ms;
        self.act(Effect::Cue { cue, trim_db });
    }

    pub(crate) fn play(&mut self, cue: Cue) {
        self.play_trimmed(cue, 0);
    }

    pub(crate) fn notify(&mut self, text: impl Into<String>) {
        self.emit(Event::Notice {
            text: text.into(),
            hint: None,
            problem: None,
        });
    }

    /// `hint` is what to say next.
    pub(crate) fn notify_with_hint(&mut self, text: &str, hint: &str) {
        self.emit(Event::Notice {
            text: text.to_owned(),
            hint: Some(hint.to_owned()),
            problem: None,
        });
    }

    /// Plays an error sound, and says in plain words what happened.
    pub(crate) fn complain(
        &mut self,
        cue: Cue,
        problem: Problem,
        text: String,
        hint: Option<&str>,
    ) {
        self.last_bad = Some(problem);
        self.play(cue);
        self.emit(Event::Notice {
            text,
            hint: hint.map(str::to_owned),
            problem: Some(problem),
        });
    }

    pub(crate) fn start_timer(&mut self, timer: Timer, after: Duration) {
        let clock = choose_clock(timer);
        let until = self.sample + after.as_millis() as u64 * SAMPLES_PER_MS;
        let until = (clock == Clock::Audio).then_some(until);
        let generation = self.timers.start(timer, until);
        self.act(Effect::Set {
            timer,
            generation,
            clock,
            after,
        });
    }

    pub(crate) fn clear_timer(&mut self, timer: Timer) {
        if self.timers.stop(timer) {
            self.act(Effect::Clear { timer });
        }
    }

    pub(crate) fn has_passed(&self, limit: Duration, since_ms: u64) -> bool {
        u128::from(self.now_ms.saturating_sub(since_ms)) > limit.as_millis()
    }

    /// The same question asked again is a newer one, and a restart has to know that too.
    pub(crate) fn hold(&mut self, report: Option<Report>) {
        self.held_is_answered = false;
        if report.is_some() {
            self.held_seq = self.seq;
        }
        if report.is_some() || self.held != report {
            self.held = report.clone();
            self.emit(Event::Held { report });
        }
    }

    /// Carries out a command. The others come later, with what they belong to.
    pub(crate) fn obey(&mut self, command: Command) {
        match command {
            Command::Stop => self.stop_everything(),
            Command::CutIn => self.interrupt_foreground(),
            Command::YieldVoice => self.forget_speech(),
            Command::UnsentStatus { resumable } => {
                let answer = if resumable {
                    "That request was interrupted before I could send it. Use your wake phrase and say “resume draft” to continue."
                } else {
                    "That request was interrupted before I could send it. Please repeat it with a wake name."
                };
                self.notify(answer);
                self.say_local_status(answer);
            }
            Command::Compact => self.compact(),
            Command::NeverMind => self.never_mind(),
            Command::TryAgain => self.try_again(),
            Command::Fresh => {
                self.start_fresh_conversation();
                self.confirm_fresh_conversation();
            }
            Command::Approve => self.answer_newest_ask(true),
            Command::Refuse => self.answer_newest_ask(false),
            _ => {}
        }
    }

    fn timer_fired(&mut self, timer: Timer, generation: u32) {
        let Some(until) = self.timers.take_fired(timer, generation) else {
            return;
        };
        self.note_heard_until(until.unwrap_or_default());

        match timer {
            Timer::EndPhrase | Timer::JudgePause | Timer::JudgeAgain | Timer::NoWords => {
                self.silence_lasted()
            }
            Timer::UttLong => self.speech_is_long(),
            Timer::UttMax => self.speech_is_too_long(),
            Timer::Segment(seg) => self.segment_failed(seg, Problem::Recognition),
            Timer::Heard(utt) => self.last_words_are_known(utt),
            Timer::Settle(utt) => self.settling_took_too_long(utt),
            Timer::Whole(utt) => self.whole_took_too_long(utt),
            Timer::Check(utt) => self.checking_took_too_long(utt),
            Timer::Accept(prompt) => self.prompt_was_not_accepted_in_time(prompt),
            Timer::First(_) => self.turn_did_not_start(),
            Timer::Start => self.agent_did_not_start(Problem::Timeout),
            Timer::Silent => self.turn_went_silent(),
            Timer::Tick => self.tick(),
            Timer::NewSession => self.fresh_conversation_failed(),
            Timer::Compact => self.compact_timed_out(),
            Timer::FirstAudio(speech) | Timer::VoiceStall(speech) => {
                self.voice_failed(speech, Problem::Timeout)
            }
            _ => {}
        }
    }

    fn tool_called(&mut self, call: &CallId, tool: &Tool, quiet: bool) {
        if !self.admit_call(call) {
            return;
        }

        match tool {
            Tool::Report(report) => self.report(call, report, quiet),
            Tool::Speak {
                text,
                worker,
                purpose,
            } => self.speak(call, text, *worker, *purpose, quiet),
            Tool::Delegate { .. } => self.delegate(call, tool),
            Tool::Invalid { why, .. } => {
                self.row("T13");
                self.answer(call, why, true);
            }
        }
    }

    fn take(&mut self, event: &Event, quiet: bool) {
        match event {
            Event::Typed { text } => self.transcript(Began::Typed, self.sample, text),
            Event::Addressed {
                began: began @ (Began::Wake(_) | Began::Window(_)),
                from,
                text,
            } => self.transcript(*began, *from, text),
            Event::User { command } => {
                // A key for it is no answer to anything.
                let is_retry = *command == Command::TryAgain;
                if is_retry || self.is_command_now(*command, false) {
                    self.obey(*command);
                } else if matches!(command, Command::Approve | Command::Refuse) {
                    self.explain_missing_name();
                }
            }
            Event::KeptChosen { utt, send } => self.choose_kept(*utt, *send),
            Event::TimerFired { timer, generation } => self.timer_fired(*timer, *generation),

            Event::MicUp { .. } => self.microphone_is_up(),
            Event::MicDown { why } => self.microphone_is_down(*why),
            Event::KeyTalk { down: true } => self.talk_key_pressed(),
            Event::PcAudio { playing } => self.pc_audio_changed(*playing),
            Event::Dictation { active } => self.dictation_changed(*active),
            Event::SpeechStart { seg, sample } => self.speech_started(*seg, *sample),
            Event::SpeechEnd { seg, to, .. } => self.speech_ended(*seg, *to),

            Event::TextSegment {
                seg,
                rev,
                text,
                last,
                witness,
            } => self.segment_recognised(*seg, *rev, text, *last, *witness),
            Event::TextFailed { seg, problem } => self.segment_failed(*seg, *problem),
            Event::TextWhole { utt, text } => self.whole_recognised(*utt, text),
            Event::TextWholeFailed { utt, problem } => self.whole_failed(*utt, *problem),
            Event::Shaped { utt, text } => self.shaped(*utt, text),
            Event::ShapeFailed { utt, problem } => self.shaping_failed(*utt, *problem),

            Event::JudgeAnswer {
                ask,
                complete,
                needs_speech,
                ..
            } => self.judge_answered(*ask, Some(*complete), Some(*needs_speech)),
            Event::JudgeFailed { ask, .. } => self.judge_answered(*ask, None, None),

            Event::AgentUp => self.agent_is_up(),
            Event::AgentDown { problem } => self.agent_is_down(*problem),
            Event::PromptAccepted { prompt } => self.prompt_accepted(*prompt),
            Event::PromptRefused { prompt, problem } => {
                self.prompt_refused(*prompt, *problem);
                self.begin_nothing_with(*prompt);
            }
            Event::PromptDone {
                prompt,
                error,
                aborted,
            } => self.prompt_done(*prompt, *error, *aborted),
            Event::TurnStarted => self.turn_started(),
            Event::AgentBackground { pending } => {
                // A late frame must not bring back a turn the user has stopped.
                if !pending || self.turn.agent == crate::turn::AgentState::Running {
                    self.turn.background = *pending;
                }
            }
            Event::TurnEnded { text, error } => self.turn_ended(text, *error),
            Event::AgentRetry { delay_ms, usage } => self.agent_retries(*delay_ms, *usage),
            Event::AgentAlive => self.agent_is_alive(),
            Event::WindowStepOffered { prompt } => {
                if let Some(sent) = self.find_prompt(*prompt) {
                    sent.window_step_offered = true;
                }
            }
            Event::ShellStarted { call } => self.shell_started(call),
            Event::ShellEnded { call } => self.shell_ended(call),
            Event::NewSessionDone { ok } => self.fresh_conversation_done(*ok),
            Event::CompactDone { result } => self.compact_done(*result),
            Event::ReportSeen { call, report } => self.report_seen(call, report),
            Event::ToolCall { call, tool } => self.tool_called(call, tool, quiet),

            Event::WorkerProgress { worker, line } => self.worker_progressed(*worker, line),
            Event::WorkerDone {
                worker,
                outcome,
                report,
                aloud,
            } => self.worker_done(*worker, *outcome, report, aloud.as_deref()),
            Event::DeskAsk {
                ask,
                worker,
                what,
                serious,
            } => self.desk_asked(*ask, *worker, what, *serious),
            Event::DeskAskGone { ask } => self.desk_ask_gone(*ask),
            Event::DeskDone { ask, ok, why } => self.desk_done(*ask, *ok, why),

            Event::VoiceFirst { speech } => self.voice_began(*speech),
            Event::VoiceSentence { speech, index, of } => self.voice_goes_on(*speech, *index, *of),
            Event::VoiceEnded { speech } => self.voice_ended(*speech),
            Event::VoiceFailed { speech, problem } => self.voice_failed(*speech, *problem),

            // Wake phrases come later. What the machine publishes itself changes nothing
            // here.
            _ => {}
        }
    }

    /// Takes one event and returns what to do about it, in this order.
    pub fn step(&mut self, envelope: &Envelope) -> Vec<Effect> {
        self.step_with_quiet(envelope, false)
    }

    /// The service can defer a new spoken reply without publishing ambient
    /// speech, its timing or its contents as a conversation input.
    pub fn step_with_quiet(&mut self, envelope: &Envelope, quiet: bool) -> Vec<Effect> {
        self.seq = envelope.seq;
        self.now_ms = envelope.mono_ms;
        self.sample = envelope.audio;
        self.cause = envelope.cause;
        self.rows.clear();
        self.note_when_it_came();

        self.take(&envelope.event, quiet);
        self.note_newest_ask();
        self.end_interrupted_speech();
        self.send_what_is_ready();
        self.let_voice_follow();
        self.tell_what_is_done();
        self.fall_asleep_when_done();
        self.resume_media_when_done();
        self.close_run_that_nobody_can_answer();
        self.note_what_commands_mean();
        self.publish_voice();
        self.publish_that_results_are_told();

        self.take_effects()
    }

    /// What a new subscriber needs to draw everything at once.
    pub fn snapshot(&self) -> Snapshot {
        let utterances = self.utterances.open.iter().map(|open| OpenUtterance {
            utt: open.utt,
            began: open.began,
            stage: open.stage,
            segments: open
                .spoken
                .as_ref()
                .map_or_else(Vec::new, Spoken::list_texts),
        });
        let kept = self.utterances.kept.iter().map(|kept| KeptOrder {
            utt: kept.utterance.utt,
            why: kept.why,
            text: kept.utterance.text(),
        });
        let asks = self.asks.open.iter().map(|ask| OpenAsk {
            ask: ask.ask,
            what: ask.what.clone(),
            serious: ask.serious,
        });
        let workers = self
            .workers
            .iter()
            .filter(|worker| worker.is_running())
            .map(|worker| RunningWorker {
                worker: worker.id,
                kind: worker.kind,
                line: worker.line.clone(),
            });

        Snapshot {
            seq: self.seq,
            live_audio: None,
            live_captions: Vec::new(),
            ear: self.ear_state(),
            window_until_ms: None,
            utterances: utterances.collect(),
            parked: Vec::new(),
            kept: kept.collect(),
            held: self.held.clone(),
            asks: asks.collect(),
            workers: workers.collect(),
            run_open: self.run.open,
            speaking: self.describe_speech(),
            last_bad: self.last_bad,
        }
    }
}
