//! The loop in the middle of a conversation.
//!
//! An event comes in, gets its number, is written to the journal and shown to everyone who
//! follows. Then the machine says what to do about it, and that is done here. Whatever comes of
//! it returns as another event.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use gruve_events::{
    Began, Command, Cue, EarState, Effect, Envelope, Event, Problem, Prompting, Rest, Snapshot,
    SpeechId, State, Timer, Tool, UttId,
};
use gruve_journal::Journal;
use gruve_machine::{Limits, Machine};
use gruve_session::Screen;
use gruve_sound::meaning;
use tokio::sync::mpsc;

use crate::agent::{Agent, Errand, Launcher};
use crate::clock::Clock;
use crate::complain::complain;
use crate::earlier_life::recall;
use crate::handle::{Arrived, Input, NotKept, Start};
use crate::hearing::{Caused, Hearing};
use crate::listener::{self, Listener, ListenerLauncher};
use crate::live::{self, Live, LiveCommand, Phase};
use crate::players::{self, Players};
use crate::recordings::Saved;
use crate::repairs::{Repairer, Repairs};
use crate::speaker::{self, HeardCue, Speaker, Told};
use crate::stream::Stream;
use crate::timers::{Moment, Timers};
use crate::wake::HandsFree;
use crate::work::{Helpers, NewJob, Work, list_orders};
use crate::{EarlierOrder, Handle, Status};
use gruve_steps::WindowAtStart;

mod switching;
pub use switching::Change;

fn no_voice(speech: SpeechId) -> Event {
    Event::VoiceFailed {
        speech,
        problem: Problem::Voice,
    }
}

fn unheard(cue: Cue) -> Event {
    Event::Notice {
        text: format!("You could not hear this sound: {}.", meaning(cue)),
        hint: None,
        problem: None,
    }
}

/// Marks what a worker wrote, so it must be new and impossible to guess for each prompt.
fn make_data_mark() -> io::Result<String> {
    let mut random = [0; 4];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(format!("{:08x}", u32::from_le_bytes(random)))
}

fn gives_an_order(event: &Event) -> bool {
    matches!(
        event,
        Event::Typed { .. }
            | Event::Addressed { .. }
            | Event::KeyTalk { down: true }
            | Event::KeptChosen { send: true, .. }
            | Event::User {
                command: Command::TryAgain
            }
    )
}

/// Whether the machine needs a recording, independent of local wake detection.
fn needs_microphone(state: EarState) -> bool {
    !matches!(state, EarState::Off | EarState::Asleep)
}

pub struct Conversation {
    machine: Machine,
    /// What it wants done about a restart, before anything else happens.
    first_effects: Vec<Effect>,
    agent: Agent,
    listener: Listener,
    hearing: Hearing,
    wake: HandsFree,
    live: Option<Live>,
    original: Option<WindowAtStart>,
    next_image: Option<crate::wake::Image>,
    images: HashMap<UttId, crate::wake::Image>,
    shown: Option<(EarState, Option<u64>)>,
    repairs: Repairs,
    work: Work,
    /// The listener's program runs.
    is_listener_ready: bool,
    /// The person knows that it does not.
    is_listener_problem_told: bool,
    speaker: Speaker,
    players: Option<Box<dyn Players>>,
    /// The speaker yielded to a voice correction. Resuming media now would
    /// invalidate the very utterance that interrupted it.
    resume_after_capture: bool,
    journal: Journal,
    stream: Stream,
    timers: Timers,
    clock: Clock,
    inputs: mpsc::UnboundedReceiver<Arrived>,
    return_to: mpsc::WeakUnboundedSender<Arrived>,
    recorder: PathBuf,
    pub(crate) phone: Option<gruve_media::PhoneRoute>,
    /// How things stood at the end, for a subscriber that was behind by then.
    end: Arc<OnceLock<Snapshot>>,
    /// Answers that were known at once, each with the event that asked.
    answers: VecDeque<(Event, u64)>,
    /// The person knows that what they last asked for is not on disk.
    is_disk_problem_told: bool,
    /// Not carried out before this start. They can only be listed.
    earlier: Vec<EarlierOrder>,
    /// Which conversations there are, and which one is open. A test may have none.
    conversations: Option<crate::Conversations>,
    /// Number One's session folder. It takes the wish for an older session.
    sessions: Option<gruve_neopi::Conversation>,
    /// The change that is being asked of the machine right now: a conversation's number, or a
    /// new one.
    opening: Option<Option<u32>>,
    /// The same, for a change that waits until nothing is under way.
    scheduled: Option<Option<u32>>,
    /// Epsilon's NeoPi has not answered a change of session yet.
    epsilon_changing: bool,
    /// Epsilon could not follow into the open conversation. Asking again would fail again.
    epsilon_stuck: bool,
}

fn find_moment(envelope: &Envelope) -> Moment {
    Moment {
        mono_ms: envelope.mono_ms,
        sample: envelope.audio,
    }
}

impl Conversation {
    /// Goes on with the conversation that the journal knows, if there is one.
    pub fn new(
        mut journal: Journal,
        launcher: Launcher,
        listener: ListenerLauncher,
        repairer: Option<Repairer>,
        mut helpers: Helpers,
        speaker: Speaker,
        earlier: Vec<EarlierOrder>,
    ) -> io::Result<(Conversation, Handle)> {
        let (sender, inputs) = mpsc::unbounded_channel();
        let clock = Clock::start();
        let (history, orders) = recall(&journal, clock.now_ms())?;
        let last_seq = history.last().map_or(0, |last| last.seq);
        let (machine, first_effects) = Machine::restore(&history, &orders, Limits::default());
        let mut recordings = HashMap::new();
        for order in machine.snapshot().kept {
            if let Some(samples) = journal.samples(order.utt)? {
                let known = journal.order(order.utt);
                let earlier = known.map_or(0, |it| it.earlier_samples);
                recordings.insert(order.utt, Saved { samples, earlier });
            }
        }
        let agent = Agent::new(launcher, sender.downgrade(), clock);
        let listener = Listener::new(listener, sender.downgrade(), clock);
        let repairs = Repairs::new(repairer, sender.downgrade(), clock);
        let players = players::begin(helpers.players.take(), sender.downgrade(), clock);
        let work = Work::new(helpers, sender.downgrade(), clock);
        let end = Arc::default();
        let return_to = sender.downgrade();
        let handle = Handle::new(sender, clock, Arc::clone(&end));
        let conversation = Conversation {
            machine,
            first_effects,
            agent,
            listener,
            hearing: Hearing::restore(&history, recordings, |seg| journal.owner_of(seg)),
            repairs,
            wake: HandsFree::default(),
            live: None,
            original: None,
            next_image: None,
            images: HashMap::new(),
            shown: None,
            work,
            is_listener_ready: false,
            is_listener_problem_told: false,
            speaker,
            players,
            resume_after_capture: false,
            journal,
            stream: Stream::new(last_seq),
            timers: Timers::default(),
            clock,
            inputs,
            return_to,
            recorder: PathBuf::new(),
            phone: None,
            end,
            answers: VecDeque::new(),
            is_disk_problem_told: false,
            earlier,
            conversations: None,
            sessions: None,
            opening: None,
            scheduled: None,
            epsilon_changing: false,
            epsilon_stuck: false,
        };
        Ok((conversation, handle))
    }

    /// Opt in before running the service. A manual installation remains push-to-talk.
    pub fn set_wake_words(&mut self, enabled: bool) {
        self.wake.enabled = enabled;
    }

    pub(crate) fn controls(&mut self, settings: crate::wake::Controls, recorder: PathBuf) {
        self.wake.controls = settings;
        self.recorder = recorder;
    }

    pub(crate) fn prepare_live(&mut self, settings: live::Settings, launch: gruve_neopi::Launch) {
        self.live = Some(Live::new(
            settings,
            launch,
            self.return_to.clone(),
            self.clock,
        ));
    }

    fn live_indicator(&self) -> Option<gruve_events::LiveIndicator> {
        let live = self
            .live
            .as_ref()
            .filter(|live| live.status.phase.active())?;
        Some(gruve_events::LiveIndicator {
            label: live.status.describe(),
            monitor: live.status.monitor.clone(),
            listening: matches!(
                live.status.phase,
                Phase::Listening | Phase::Speaking | Phase::Working
            ),
        })
    }

    fn call(&mut self, command: LiveCommand) -> Result<(), &'static str> {
        if command == LiveCommand::Start
            && (!self.wake.can_call() || self.machine.snapshot().ear != EarState::Asleep)
        {
            return Err(
                "Finish dictation or the current voice request and unlock the desktop first.",
            );
        }
        let live = self
            .live
            .as_mut()
            .ok_or("GPT Live isn't configured for this operator.")?;
        let previous = live.status.phase;
        live.control(command)?;
        self.show_call(previous);
        Ok(())
    }

    fn live_changed(&mut self, update: live::Update) {
        if let live::Update::Session(changed) = update {
            return self.epsilon_changed(changed);
        }
        self.live_changed_without_session(update);
        // It may be free now to follow into the open conversation.
        self.follow_with_epsilon();
    }

    fn live_changed_without_session(&mut self, update: live::Update) {
        if let Some(live) = &mut self.live {
            let previous = live.status.phase;
            let silent = live.status.speech_muted;
            if let Some(caption) = live.update(update) {
                if !self.wake.paused() && !self.wake.dictating {
                    self.show_live(
                        Event::LiveCaption {
                            caption: Some(caption),
                        },
                        self.now(),
                    );
                }
                return;
            }
            // A new phase shows the indicator anyway.
            let changed = live.status.speech_muted != silent && live.status.phase == previous;
            if changed && self.wake.in_call {
                let indicator = self.live_indicator();
                self.show_live(Event::LiveAudio { indicator }, self.now());
            }
            self.show_call(previous);
        }
    }

    fn mute_speech(&mut self, muted: bool, reply: live::Reply) {
        let refusal = match &self.live {
            _ if self.wake.paused() => "Unlock the desktop to use Live controls.",
            None => "Live is not configured.",
            Some(live) => return live.speech(muted, reply),
        };
        let _ = reply.send(Err(refusal));
    }

    fn configure_live(&mut self, change: live::Control) -> Result<serde_json::Value, &'static str> {
        if self.wake.paused() {
            return Err("Unlock the desktop to use Live controls.");
        }
        let live = self.live.as_mut().ok_or("Live is not configured.")?;
        let prior = live.status.preview;
        let display = matches!(change, live::Control::Display { .. });
        let reply = live.configure(change)?;
        if display && self.wake.in_call {
            let clear = prior && !live.status.preview;
            let now = self.now();
            if clear {
                self.show_live(Event::LiveCaption { caption: None }, now);
            }
            self.show_live(
                Event::LiveAudio {
                    indicator: self.live_indicator(),
                },
                now,
            );
        }
        Ok(reply)
    }

    fn show_call(&mut self, previous: Phase) {
        let Some(live) = &self.live else { return };
        let phase = live.status.phase;
        if phase == previous {
            return;
        }
        let problem = live.status.problem.clone();
        let now = self.now();
        if phase == Phase::Ending || !phase.active() && previous.active() {
            if let Some(live) = &mut self.live {
                live.captions.clear();
            }
            self.show_live(Event::LiveCaption { caption: None }, now);
        }
        if self.wake.in_call != phase.active() {
            self.wake.call(phase.active(), now.mono_ms);
            // Leave the decoder warm, but make NeoPi the only audio consumer
            // for the call. Do not re-open a locked desktop on a late receipt.
            self.listener.open(
                !phase.active()
                    && !self.wake.paused()
                    && self.is_listener_ready
                    && self.machine.snapshot().ear != EarState::Off,
            );
        }
        if previous.active() || phase.active() {
            self.show_live(
                Event::LiveAudio {
                    indicator: self.live_indicator(),
                },
                now,
            );
        }
        let cue = match (previous, phase) {
            (_, Phase::Connecting) => Some(Cue::Working),
            (Phase::Connecting, Phase::Listening) => Some(Cue::Listening),
            (Phase::Ending, Phase::Ready) => Some(Cue::Closed),
            (_, Phase::Failed | Phase::Offline) => Some(Cue::ErrorAction),
            _ => None,
        };
        if !self.wake.paused() && !self.wake.dictating {
            if let Some(cue) = cue {
                self.play(cue, 0, self.stream.last_seq());
            }
            if let Some(why) = problem.filter(|_| !phase.active()) {
                self.show_live(
                    Event::Notice {
                        text: format!("GPT Live · {why}"),
                        hint: None,
                        problem: Some(Problem::Voice),
                    },
                    now,
                );
            } else if phase == Phase::Ready && previous == Phase::Ending {
                self.show_live(
                    Event::Notice {
                        text: "GPT Live ended · Backend still available".into(),
                        hint: None,
                        problem: None,
                    },
                    now,
                );
            }
        }
    }

    pub(crate) fn set_desktop(
        &mut self,
        display: Option<String>,
        meter_active: Arc<std::sync::atomic::AtomicBool>,
    ) {
        self.wake.display = display;
        self.wake.meter_active = meter_active;
    }

    pub(crate) fn set_screen(&mut self, screen: Screen) {
        let paused = self.wake.paused();
        self.wake.screen(screen, self.clock.now_ms());
        if paused == self.wake.paused() {
            return;
        }
        if self.wake.paused() {
            if let Some(live) = &mut self.live {
                live.forget();
            }
            let _ = self.call(LiveCommand::Stop);
            self.images.clear();
            self.listener.open(false);
            // Typed work can continue through an outage of the microphone.
            // Cancellation follows the work, independently of listener health.
            if self.is_waiting()
                || self.snapshot().run_open
                || needs_microphone(self.machine.snapshot().ear)
            {
                self.take(
                    Event::User {
                        command: Command::Stop,
                    },
                    None,
                );
            }
        } else if !self.wake.in_call
            && self.is_listener_ready
            && self.machine.snapshot().ear != EarState::Off
        {
            self.listener.open(true);
        }
    }

    fn now(&self) -> Moment {
        Moment {
            mono_ms: self.clock.now_ms(),
            sample: self.hearing.newest_sample(),
        }
    }

    fn snapshot(&self) -> Snapshot {
        let mut snapshot = self.machine.snapshot();
        snapshot.live_audio = self.live_indicator();
        snapshot.seq = self.stream.last_seq();
        if snapshot.ear == EarState::Asleep
            && let Some((state, until)) = self.wake.showing()
        {
            snapshot.ear = state;
            snapshot.window_until_ms = until;
        }
        snapshot
    }

    /// Everything goes on when the disk is full, but once per order the person hears of it.
    fn check_saved(&mut self, saved: io::Result<()>, cause: u64) {
        let Err(why) = saved else { return };
        if self.is_disk_problem_told {
            return;
        }

        self.is_disk_problem_told = true;
        complain("the journal", why);
        let notice = Event::Notice {
            text: "The disk did not take it. Everything goes on, but it is not saved.".to_owned(),
            hint: None,
            problem: Some(Problem::Disk),
        };
        self.answers.push_back((notice, cause));
        self.play(Cue::ErrorEngine, 0, cause);
    }

    /// Without a speaker, words take the place of the sound.
    fn check_audible(&mut self, cue: Cue, played: anyhow::Result<()>, cause: u64) {
        let Err(why) = played else { return };
        complain("the speaker", format!("{why:#}"));
        self.answers.push_back((unheard(cue), cause));
    }

    fn play(&mut self, cue: Cue, trim_db: i8, cause: u64) {
        let played = self.speaker.play(cue, trim_db, cause);
        if played.is_ok() {
            let now_ms = self.clock.now_ms();
            self.hearing.own_sounds.ask(cue, cause, now_ms);
        }
        self.check_audible(cue, played, cause);
    }

    /// The voice can be needed again and again, so its failure is an answer and no notice. The machine
    /// shows the words in place of it.
    fn speak(&mut self, speech: SpeechId, text: &str, with_local: bool, from: u16, cause: u64) {
        if self.wake.enabled {
            self.wake.reading(text);
            self.wake.remember("assistant", text, self.clock.now_ms());
        }
        let begun = self.speaker.speak(speech, text, with_local, from, cause);
        if let Err(why) = begun {
            complain("the voice", format!("{why:#}"));
            self.answer(no_voice(speech), cause);
        }
    }

    fn stop_sounds(&mut self, cause: u64) {
        let cue = Cue::Say(State::Cancelled);
        let stopped = self.speaker.stop(cause);
        if stopped.is_ok() {
            let now_ms = self.clock.now_ms();
            self.hearing.own_sounds.ask(cue, cause, now_ms);
        }
        self.check_audible(cue, stopped, cause);
    }

    /// Everybody learns of the event, the journal first.
    fn publish(&mut self, event: Event, cause: Option<u64>, at: Moment) -> Envelope {
        if gives_an_order(&event) {
            self.is_disk_problem_told = false;
        }

        self.wake.observe(&event, at);
        self.follow_conversations(&event);
        let envelope = self.stream.number(event, cause, at);
        let saved = self.journal.append(&envelope);
        self.check_saved(saved, envelope.seq);
        self.stream.publish(&envelope);
        envelope
    }

    /// Opens and closes the microphone, and records what belongs to an utterance.
    fn follow_utterances(&mut self, event: &Event, cause: u64, at: Moment) {
        if let Event::UttRest { utt, .. } = event {
            self.repairs.stop(*utt);
            self.images.remove(utt);
        }
        if let Event::UttBegan { utt, began, .. } = event {
            if matches!(began, Began::Wake(_) | Began::Window(_)) {
                self.work.remember(*utt, self.original.take());
                if let Some(image) = self.next_image.take() {
                    self.images.insert(*utt, image);
                }
            } else {
                self.work.note_window(*utt);
            }
        }
        match event {
            Event::Ear { state, .. } => {
                let is_wanted = needs_microphone(*state);
                let waiting = self.wake.enabled && *state == EarState::Asleep;
                self.listener
                    .open(!self.wake.in_call && !self.wake.paused() && (is_wanted || waiting));
                self.shown = None;
                if !is_wanted {
                    self.hearing.recordings.stop();
                }
            }
            Event::UttBegan { utt, began, from } if !began.has_transcript() => {
                let samples = self.hearing.recordings.begin(*utt, *from, at.sample);
                self.save_samples(*utt, &samples, cause);
            }
            Event::UttEnded { utt, .. } => {
                self.hearing.recordings.note_ended(*utt, at.sample);
            }
            Event::UttReopened { utt } => self.hearing.recordings.note_reopened(*utt),
            // One that is kept can be tried again.
            Event::UttRest { utt, rest } if !matches!(rest, Rest::Kept(_)) => {
                for request in self.hearing.forget(*utt) {
                    self.listener.give_up(request);
                }
            }
            _ => {}
        }
    }

    fn save_samples(&mut self, utt: UttId, samples: &[i16], cause: u64) {
        let saved = self.journal.record(utt, samples);
        self.check_saved(saved, cause);
    }

    fn answer_all(&mut self, answers: impl IntoIterator<Item = Caused>) {
        self.answers.extend(answers);
    }

    /// Does one thing that the machine asked for. `cause` is the event for which it did. A part
    /// of GRUVE that does not exist yet answers at once, because the machine would wait for it.
    /// The machine counts its timers from the moment of that event.
    fn carry_out(&mut self, effect: Effect, cause: u64, from: Moment) {
        match effect {
            Effect::Emit(event) => {
                // It came with that event. After a restart, nobody could tell which of the times
                // the machine went by.
                self.publish(event.clone(), Some(cause), from);
                self.follow_utterances(&event, cause, from);
            }
            Effect::Set {
                timer,
                generation,
                clock,
                after,
            } => {
                self.timers
                    .set(timer, generation, clock, after, from, cause);
            }
            Effect::Clear { timer } => {
                self.timers.clear(timer);
                // Once nobody waits for the acceptance, the prompt is not wanted either.
                if let Timer::Accept(prompt) = timer {
                    self.agent.withdraw(prompt);
                }
            }
            Effect::KeepAudio { utt } => {
                let saved = self.journal.keep(utt);
                self.check_saved(saved, cause);
            }
            Effect::DropAudio { utt } => {
                let saved = self.journal.forget(utt);
                self.check_saved(saved, cause);
            }

            Effect::AskJudge {
                ask,
                text,
                silence_ms,
                ..
            } if self.wake.enabled => {
                self.answer(crate::wake::local_decision(ask, &text, silence_ms), cause);
            }
            Effect::AskJudge { ask, .. } => {
                let problem = Problem::Unknown;
                self.answer(Event::JudgeFailed { ask, problem }, cause);
            }
            Effect::StartWorker {
                worker,
                kind,
                task,
                steps,
                order,
                others,
                folder: _,
            } => {
                let job = NewJob {
                    orders: list_orders(order, others),
                    task,
                    steps,
                    cause,
                };
                let ended = self.work.start(worker, kind, job);
                self.answer_all(ended);
            }
            Effect::TellWorker {
                worker,
                task,
                steps,
                order,
                others,
            } => {
                let job = NewJob {
                    orders: list_orders(order, others),
                    task,
                    steps,
                    cause,
                };
                let ended = self.work.begin(worker, job);
                self.answer_all(ended);
            }
            Effect::StopWorker { worker } => self.work.stop(worker),
            Effect::ReleaseDesk => self.work.stop_steps(),
            Effect::Speak {
                speech,
                text,
                fallback,
                from,
            } => self.speak(speech, &text, fallback, from, cause),
            Effect::PauseSpeech { speech } | Effect::StopSpeech { speech } => {
                self.speaker.silence(speech)
            }

            // It would sound just where somebody adds a short word to their order, and whatever lies
            // within a sound of GRUVE is not heard.
            Effect::Cue {
                cue: Cue::Transcribing | Cue::Transcribed,
                ..
            } if self.machine.snapshot().ear == EarState::Capturing => {}
            Effect::Cue {
                cue: Cue::Say(state),
                ..
            } if self.wake.deferring_report(state) => {}
            Effect::Cue { cue, trim_db } => self.play(cue, trim_db, cause),

            Effect::StartAgent => self.agent.start(cause),
            Effect::Prompt { prompt, body } => match make_data_mark() {
                Ok(data_mark) => {
                    let (target, image) = match &body {
                        Prompting::Order(order) => {
                            (self.work.target(order.utt), self.images.remove(&order.utt))
                        }
                        Prompting::News(_) => (None, None),
                    };
                    let capture_gap = matches!(body, Prompting::Order(_))
                        && self.wake.take_gap_for_prompt(from.mono_ms);
                    self.agent.send(Errand::Prompt {
                        prompt,
                        body: Box::new(body),
                        capture_gap,
                        data_mark,
                        target,
                        image,
                        cause,
                    });
                }
                Err(why) => {
                    complain("no random numbers", why);
                    let problem = Problem::Unknown;
                    self.answer(Event::PromptRefused { prompt, problem }, cause);
                }
            },
            Effect::StopAgent => self.agent.send(Errand::Stop),
            Effect::AbortRetry => self.agent.send(Errand::AbortRetry),
            Effect::ProbeAgent => self.agent.send(Errand::Probe { cause }),
            Effect::NewSession => self.agent.send(Errand::NewSession { cause }),
            Effect::Compact { request } => self.agent.send(Errand::Compact { cause: request }),
            Effect::CancelCompact => self.agent.retire(),
            Effect::AnswerTool { call, text, error } => {
                self.agent.send(Errand::Answer { call, text, error });
            }

            // The only recogniser so far is on this computer.
            Effect::TranscribeSegment { utt, seg, local: _ } => {
                let saved = self.journal.attach(seg, utt);
                self.check_saved(saved, cause);
                let failed = self.hearing.ask_piece(utt, seg, cause);
                self.answer_all(failed);
            }
            Effect::TranscribeWhole { utt, local: _ } => {
                let (outdated, failed) = self.hearing.ask_whole(utt, cause);
                for request in outdated {
                    self.listener.give_up(request);
                }
                self.answer_all(failed);
            }
            Effect::Shape { utt, raw } => {
                let known = self.repairs.begin(utt, raw, cause);
                self.answer_all(known.map(|event| (event, cause)));
            }
            Effect::ResumeMedia if self.wake.acknowledged() => {
                self.resume_after_capture = true;
            }
            Effect::PauseMedia | Effect::ResumeMedia => {
                self.resume_after_capture = false;
                if let Some(players) = &self.players {
                    players.carry_out(&effect);
                }
            }
            // These end or answer something that has never begun.
            Effect::CancelJudge { .. } | Effect::AnswerAsk { .. } => {}
        }
    }

    fn answer(&mut self, event: Event, cause: u64) {
        self.answers.push_back((event, cause));
    }

    fn take_one(&mut self, event: Event, cause: Option<u64>) -> u64 {
        let envelope = self.publish(event, cause, self.now());
        let quiet = self.wake.hold_spoken_reply();
        let effects = self.machine.step_with_quiet(&envelope, quiet);
        let from = find_moment(&envelope);
        // Streamed tool arguments can be rejected or never executed. Only an
        // accepted call may open a reply window or reserve a notification.
        if let Event::ToolCall { call, tool } = &envelope.event
            && effects.iter().any(|effect| {
                matches!(effect,
                Effect::AnswerTool { call: answered, error: false, .. } if answered == call)
            })
        {
            match tool {
                Tool::Report(report) => {
                    if !matches!(report.state, State::Received | State::Progress) {
                        self.wake.remember("assistant", &report.note, from.mono_ms);
                    }
                    self.wake.reported(report.state, from)
                }
                Tool::Speak { .. } if quiet => self.wake.reported(State::Holding, from),
                _ => {}
            }
        }
        // Only "stop" lets go of the desk, and it also silences what plays or waits.
        let is_stop = effects.contains(&Effect::ReleaseDesk);
        for effect in effects {
            match effect {
                Effect::Cue {
                    cue: Cue::Say(State::Cancelled),
                    ..
                } if is_stop => self.stop_sounds(envelope.seq),
                effect => self.carry_out(effect, envelope.seq, from),
            }
        }
        self.attach_speech(envelope.seq);
        envelope.seq
    }

    /// If GRUVE dies before somebody has finished a sentence, the journal has to know that it had
    /// begun. Otherwise the order would seem complete without it.
    fn attach_speech(&mut self, cause: u64) {
        let going_on = self.hearing.find_going_on();
        let Some(seg) = going_on.filter(|it| self.journal.owner_of(*it).is_none()) else {
            return;
        };
        if let Some(utt) = self.machine.find_speaker_of(seg) {
            let saved = self.journal.attach(seg, utt);
            self.check_saved(saved, cause);
        }
    }

    /// No event asked for this, so what everybody learns of it has no cause.
    fn follow_restart(&mut self) {
        let from = self.now();
        for effect in std::mem::take(&mut self.first_effects) {
            let cause = self.stream.last_seq();
            match effect {
                Effect::Emit(event) => {
                    self.publish(event.clone(), None, from);
                    self.follow_utterances(&event, cause, from);
                }
                effect => self.carry_out(effect, cause, from),
            }
        }
        self.take_answers();
    }

    /// Takes an event, and whatever follows from it at once. Returns its number.
    fn take(&mut self, event: Event, cause: Option<u64>) -> u64 {
        let seq = self.take_one(event, cause);
        self.take_answers();
        seq
    }

    fn take_answers(&mut self) {
        while let Some((answer, cause)) = self.answers.pop_front() {
            self.take_one(answer, Some(cause));
        }
    }

    /// Takes what was heard, one after the other.
    fn take_heard(&mut self, heard: Vec<Event>) {
        self.wake.phone = self
            .phone
            .as_ref()
            .and_then(gruve_media::PhoneRoute::generation);
        for (utt, samples) in self.hearing.take_earlier() {
            let saved = self.journal.record_before(utt, &samples);
            self.check_saved(saved, self.stream.last_seq());
        }
        for event in heard {
            if self.wake.enabled {
                let asleep = self.machine.snapshot().ear == EarState::Asleep;
                let at = self.now();
                if self.wake.listen(&event, asleep, at, || self.work.look()) {
                    if let Event::SpeechLevel { seg, sample, .. } = event {
                        if let Some((request, from)) = self.wake.prefix(seg, sample)
                            && self.hearing.quiet_since(from)
                            && let Some(samples) = self.hearing.recordings.prefix(from, sample)
                        {
                            self.listener.recognise(request, samples);
                        }
                        if self.wake.show_level(seg) {
                            self.show_live(event, at);
                        }
                        continue;
                    }
                    if let Event::TextSegment {
                        seg, last: true, ..
                    }
                    | Event::TextFailed { seg, .. } = event
                    {
                        self.hearing.discard(seg);
                    }
                    continue;
                }
            }
            let cause = self.hearing.find_cause(&event);
            // Its effects can already ask about this event.
            let seq = self.take(event.clone(), cause);
            self.hearing.note_told(&event, seq);
        }
    }

    /// Provisional cues, volume and explicitly held drafts go to the live
    /// display only. Never feed them to the machine or the journal.
    fn show_live(&mut self, event: Event, at: Moment) {
        let envelope = self.stream.number(event, None, at);
        self.stream.publish(&envelope);
    }

    fn service_wake(&mut self) {
        if !self.wake.enabled || self.machine.snapshot().ear != EarState::Asleep {
            return;
        }
        let now = self.now();
        if std::mem::take(&mut self.wake.start_live)
            && let Err(why) = self.call(LiveCommand::Start)
        {
            self.show_live(
                Event::Notice {
                    text: why.into(),
                    hint: None,
                    problem: Some(Problem::Voice),
                },
                now,
            );
            self.play(Cue::ErrorAction, 0, self.stream.last_seq());
        }
        self.wake.phone = self
            .phone
            .as_ref()
            .and_then(gruve_media::PhoneRoute::generation);
        for seg in self.wake.expire(now.mono_ms) {
            self.hearing.discard(seg);
        }
        if let Some(review) = self
            .wake
            .review_command(now, self.hearing.find_going_on().is_some())
        {
            let (socket, sender, clock) =
                (self.recorder.clone(), self.return_to.clone(), self.clock);
            tokio::spawn(async move {
                let submit = review.submit;
                let ok = review.finish(&socket).await;
                if submit && let Some(sender) = sender.upgrade() {
                    let _ = sender.send(Arrived {
                        at_ms: clock.now_ms(),
                        input: Input::Submitted(ok),
                    });
                }
            });
        }
        if let Some(start) = self.wake.start.take() {
            let (socket, sender, clock) =
                (self.recorder.clone(), self.return_to.clone(), self.clock);
            tokio::spawn(async move {
                let ok = start.request(&socket).await;
                if let Some(sender) = sender.upgrade() {
                    let _ = sender.send(Arrived {
                        at_ms: clock.now_ms(),
                        input: Input::DictationStarted(ok),
                    });
                }
            });
        }
        if let Some(question) = self.wake.inquiry(now.mono_ms) {
            let (socket, sender, clock) =
                (self.recorder.clone(), self.return_to.clone(), self.clock);
            tokio::spawn(async move {
                let verdict = question.ask(&socket).await;
                if let Some(sender) = sender.upgrade() {
                    let _ = sender.send(Arrived {
                        at_ms: clock.now_ms(),
                        input: Input::Judged(question.revision, verdict),
                    });
                }
            });
        }
        if std::mem::take(&mut self.wake.cut_in) {
            self.take(
                Event::User {
                    command: Command::CutIn,
                },
                None,
            );
        }
        if self.wake.take_interrupt() {
            self.take(
                Event::User {
                    command: Command::Stop,
                },
                None,
            );
        }
        if self.wake.take_yield_voice() {
            self.take(
                Event::User {
                    command: Command::YieldVoice,
                },
                None,
            );
        }
        if let Some(event) = self.wake.take_wake_event() {
            self.show_live(event, now);
        }
        if self.wake.take_cue() {
            self.play(Cue::Listening, 0, self.stream.last_seq());
        }
        if self.wake.take_attention(now.mono_ms) {
            self.play(Cue::Attention, 0, self.stream.last_seq());
        }
        if let Some(order) = self
            .wake
            .ready_order(now.mono_ms, self.hearing.find_going_on().is_some())
        {
            if let Some(command) = self.wake.local_status(&order.text, now.mono_ms) {
                self.take(Event::User { command }, None);
            } else {
                self.original = order.target;
                self.next_image = order.image;
                self.take(
                    Event::Addressed {
                        began: order.began,
                        text: order.text,
                        from: order.from,
                    },
                    None,
                );
                self.original = None;
                self.next_image = None;
            }
        }
        if let Some(draft) = self.wake.take_draft() {
            self.show_live(draft, now);
        }
        if let Some(text) = self.wake.take_notice() {
            self.publish(
                Event::Notice {
                    text: text.into(),
                    hint: self.wake.recovery_hint(),
                    problem: None,
                },
                None,
                now,
            );
        }
        if let Some(cue) = self.wake.take_feedback() {
            self.play(cue, 0, self.stream.last_seq());
        }
        let showing = self.wake.showing();
        if self.shown != showing {
            self.shown = showing;
            let (state, until_ms) = showing.unwrap_or((EarState::Asleep, None));
            self.publish(Event::Ear { state, until_ms }, None, now);
        }
    }

    fn take_caused(&mut self, answers: impl IntoIterator<Item = Caused>) {
        for (event, cause) in answers {
            self.take(event, Some(cause));
        }
    }

    /// Hands the recogniser what it was asked for, as soon as the sound is there.
    fn send_requests(&mut self) {
        let (ready, failed) = self.hearing.take_ready();
        for (request, samples) in ready {
            self.listener.recognise(request, samples);
        }
        self.take_caused(failed);
    }

    /// The microphone can be opened. Whether there is one shows only then.
    fn announce_microphone(&mut self) {
        let source = "microphone".to_owned();
        self.take(Event::MicUp { source }, None);
    }

    fn take_report(&mut self, report: listener::Report) {
        let now_ms = self.clock.now_ms();
        match report {
            listener::Report::Ready => {
                self.is_listener_ready = true;
                self.is_listener_problem_told = false;
                self.hearing.begin_program();
                self.announce_microphone();
                if self.wake.enabled {
                    self.agent.prepare(self.stream.last_seq());
                    // Load the local decoder without sending anybody's words.
                    self.wake.loading = true;
                    self.listener.recognise(u64::MAX, vec![0; 16_000]);
                }
            }
            listener::Report::Event(envelope) => {
                let is_lost = matches!(envelope.event, Event::MicDown { .. });
                if matches!(envelope.event, Event::MicUp { .. }) {
                    self.wake.ready = true;
                }
                let heard = self.hearing.follow(&envelope, now_ms);
                self.take_heard(heard);
                if is_lost {
                    // The next try may go better.
                    self.announce_microphone();
                }
            }
            listener::Report::Samples(from, samples) => {
                let (utterances, samples) = self.hearing.add_samples(from, &samples);
                let cause = self.stream.last_seq();
                for utt in utterances {
                    self.save_samples(utt, &samples, cause);
                    self.take_answers();
                }
                let heard = self.hearing.settle(now_ms);
                self.take_heard(heard);
                self.fire_due_timers(now_ms);
            }
            listener::Report::Text(u64::MAX, text) => self.wake.decoder_loaded(text.is_some()),
            listener::Report::Text(request, text) if request > u64::MAX / 2 => {
                let at = self.now();
                if let Some(text) = text
                    && let Some(event) = self
                        .wake
                        .preview(request, &text, at, |from| self.hearing.quiet_since(from))
                {
                    self.show_live(event, at);
                }
            }
            listener::Report::Text(request, text) => {
                let answer = self.hearing.note_answer(request, text);
                self.take_caused(answer);
            }
            listener::Report::Gone(why) => self.lose_listener(why, now_ms),
        }
    }

    fn lose_listener(&mut self, why: String, now_ms: u64) {
        let problem = Problem::NoMicrophone;
        let mut lost = None;
        if self.is_listener_ready {
            self.is_listener_ready = false;
            let heard = self.hearing.release_all(now_ms);
            self.take_heard(heard);
            lost = Some(self.take(Event::MicDown { why: problem }, None));
        }
        let failed = self.hearing.lose_program();
        self.take_caused(failed);

        if !self.is_listener_problem_told {
            self.is_listener_problem_told = true;
            let notice = Event::Notice {
                text: format!("GRUVE cannot hear you, because its listener does not run: {why}"),
                hint: None,
                problem: Some(problem),
            };
            self.take(notice, lost);
        }
    }

    /// Whether anything more will happen by itself: the machine expects something, a sound was not
    /// heard yet, keys are being pressed, or the assistant's program has not stopped yet.
    fn is_waiting(&self) -> bool {
        self.timers.is_anything_awaited()
            || self.speaker.is_anything_awaited()
            || self.agent.is_stopping()
            || self.work.is_busy()
    }

    /// Returns whether the conversation goes on.
    fn take_input(&mut self, input: Input) -> bool {
        // Whoever asked may be gone by the time of the answer. Then nobody needs it.
        match input {
            Input::End => return false,
            Input::Live { command, accepted } => {
                let _ = accepted.send(self.call(command));
            }
            Input::LiveChanged(update) => self.live_changed(update),
            Input::LiveControl(live::Control::Speech { muted }, reply) => {
                self.mute_speech(muted, reply);
            }
            Input::LiveControl(change, reply) => {
                let _ = reply.send(self.configure_live(change));
            }
            Input::WatchLive(reply) => {
                let _ = reply.send(self.live.as_ref().map(Live::follow));
            }
            Input::Screen(screen) => self.set_screen(screen),
            Input::DictationStarted(ok) => self.wake.start_result(ok),
            Input::Review(id) => self.wake.offered(id, self.now()),
            Input::Submitted(ok) => self.wake.submitted(ok),
            Input::Judged(id, verdict) => self.wake.decide(id, verdict, self.clock.now_ms()),
            Input::Event { event, number } => {
                if self.wake.in_call {
                    match event {
                        Event::User {
                            command: Command::YieldVoice,
                        } => {
                            let result =
                                self.call(LiveCommand::Stop).map(|_| self.stream.last_seq());
                            let _ = number.send(result);
                            return true;
                        }
                        Event::Dictation { active: true } => {
                            let _ = self.call(LiveCommand::Stop);
                        }
                        Event::KeyTalk { down: true } => {
                            let _ = number.send(Err("End GPT Live before talking to Number One."));
                            return true;
                        }
                        _ => {}
                    }
                }
                if self.wake.paused() && matches!(event, Event::KeyTalk { down: true }) {
                    let _ = number.send(Err(
                        "The microphone is paused. Check the desktop lock and Number One status.",
                    ));
                    return true;
                }
                match event {
                    Event::User {
                        command: Command::YieldVoice,
                    } if self.wake.enabled => {
                        self.wake.give_floor(self.clock.now_ms());
                    }
                    Event::Dictation { active: true } => {
                        self.wake.observe(&event, self.now());
                        let heard = self.hearing.begin_dictation(self.clock.now_ms());
                        self.take_heard(heard);
                    }
                    Event::Dictation { active: false } => self.hearing.end_dictation(),
                    _ => {}
                }
                let seq = self.take(event, None);
                let _ = number.send(Ok(seq));
            }
            Input::Choose { utt, send, number } => {
                let is_kept = self.snapshot().kept.iter().any(|order| order.utt == utt);
                let chosen = is_kept
                    .then(|| self.take(Event::KeptChosen { utt, send }, None))
                    .ok_or(NotKept(utt));
                let _ = number.send(chosen);
            }
            Input::Agent(report) => {
                if let Some(heard) = self.agent.admit(report) {
                    self.take(heard.event, heard.cause);
                }
            }
            Input::Listener(report) => self.take_report(report),
            Input::Repaired { event, cause } => {
                self.take(event, Some(cause));
            }
            Input::Worked(ended) => {
                let ended = self.work.note_steps(ended);
                self.take_caused(ended);
            }
            Input::Scouted(scouted) => {
                let news = self.work.note_news(scouted);
                self.take_caused(news);
            }
            Input::PcAudio { playing } => {
                self.wake.phone = self
                    .phone
                    .as_ref()
                    .and_then(gruve_media::PhoneRoute::generation);
                self.hearing.note_pc_audio(playing);
                self.take(Event::PcAudio { playing }, None);
            }
            Input::Subscribe {
                after,
                preview,
                start,
            } => {
                let missed = after.map(|after| self.stream.find_missed(after));
                let mut snapshot = self.snapshot();
                if preview
                    && self.wake.in_call
                    && !self.wake.paused()
                    && !self.wake.dictating
                    && let Some(live) = &self.live
                {
                    snapshot.live_captions = live.captions.snapshot();
                }
                let _ = start.send(Start {
                    snapshot,
                    missed: missed.unwrap_or_default(),
                    live: self.stream.follow(preview),
                });
            }
            Input::Conversations(reply) => {
                let _ = reply.send(self.list_conversations());
            }
            Input::ChangeConversation(change, reply) => {
                let _ = reply.send(self.change_conversation(change));
            }
            Input::Status { status } => {
                let conversation = self
                    .name_open_conversation()
                    .map(|(id, title)| crate::status::OpenConversation { id, title });
                let _ = status.send(Status {
                    conversation,
                    snapshot: self.snapshot(),
                    live: self.live.as_ref().map(|live| live.status.clone()),
                    is_waiting: self.is_waiting(),
                    listener_ready: self.wake.listener_ready(),
                    wake_paused: self.wake.paused(),
                    hush_key: self.wake.controls.hush_key,
                    contextual_replies: self.wake.controls.contextual_replies,
                    assistant_names: self.wake.controls.assistant.clone(),
                    dictation_name: self.wake.controls.dictate.clone(),
                    voice_submit: self.wake.controls.submit,
                    phone_during_playback: self.wake.controls.phone_during_playback,
                    verified_phone: self
                        .phone
                        .as_ref()
                        .is_some_and(|phone| phone.generation().is_some()),
                    listening: self
                        .live_indicator()
                        .map(|call| call.label)
                        .or_else(|| self.wake.description(self.snapshot().ear)),
                    is_disk_failing: self.is_disk_problem_told,
                    earlier: self.earlier.clone(),
                });
            }
        }
        self.send_requests();
        true
    }

    /// Fires the timers that were due at that moment.
    fn fire_due_timers(&mut self, mono_ms: u64) {
        let sample = self.hearing.told_until();
        while let Some((fired, cause)) = self.timers.take_due(Moment { mono_ms, sample }) {
            self.take(fired, Some(cause));
        }
        self.send_requests();
    }

    /// Runs until somebody ends it, or until nobody has a handle any more.
    ///
    /// What people and the assistant's program say is taken in the order in which it came, and so
    /// are timers, however long the loop was busy.
    pub async fn run(mut self) {
        self.follow_restart();
        self.listener.start();
        loop {
            tokio::select! {
                biased;
                arrived = self.inputs.recv() => {
                    let Some(Arrived { input, at_ms }) = arrived else { break };
                    self.fire_due_timers(at_ms);
                    if !self.take_input(input) {
                        break;
                    }
                }
                sound = self.speaker.next() => {
                    self.fire_due_timers(self.clock.now_ms());
                    match sound {
                        speaker::Outcome::Heard(heard) => {
                            let HeardCue { cue, asked_by, start_ms, end_ms } = heard;
                            self.hearing.note_cue_heard(cue, asked_by, start_ms, end_ms);
                            self.take(Event::CuePlayed { cue }, Some(asked_by));
                        }
                        speaker::Outcome::Voice(Told { event, asked_by }) => {
                            self.take(event, Some(asked_by));
                        }
                        speaker::Outcome::Lost { cue, asked_by } => {
                            self.hearing.own_sounds.end(cue, asked_by);
                            self.take(unheard(cue), Some(asked_by));
                        }
                    }
                }
                () = self.clock.wait_until(self.timers.find_next_due_ms()) => {
                    self.fire_due_timers(self.clock.now_ms());
                }
            }
            self.service_wake();
            self.open_what_waits();
            if self.resume_after_capture && !self.wake.acknowledged() {
                self.resume_after_capture = false;
                if let Some(players) = &self.players {
                    players.carry_out(&Effect::ResumeMedia);
                }
            }
        }
        if let Some(players) = &self.players {
            players.carry_out(&Effect::ResumeMedia);
        }
        tokio::join!(self.speaker.end(), self.work.end(), async {
            if let Some(live) = self.live.take() {
                live.close().await;
            }
        });
        // Waits until they are told, a second at most.
        self.players = None;
        while let Ok(Arrived { input, .. }) = self.inputs.try_recv() {
            if let Input::Worked(ended) = input {
                self.work.note_steps(ended);
            }
        }
        let _ = self.end.set(self.snapshot());
    }
}

#[cfg(test)]
mod tests {
    use gruve_events::{Kind, Outcome, UttId, WorkerId};
    use gruve_sound::{Pack, Tape};

    use super::*;

    fn begin(folder: &tempfile::TempDir) -> Conversation {
        let (state, runtime) = (folder.path().join("state"), folder.path().join("run"));
        let journal = Journal::open(&state, &runtime).unwrap();
        let launcher = Box::new(|_| Box::pin(async { anyhow::bail!("there is no program") }) as _);
        let listener = Box::new(|| Box::pin(async { anyhow::bail!("there is none") }) as _);
        let speaker = Speaker::on_tape(Pack::built_in(), Tape::default());
        let helpers = Helpers::default();
        let begun = Conversation::new(
            journal,
            launcher,
            listener,
            None,
            helpers,
            speaker,
            Vec::new(),
        );
        begun.unwrap().0
    }

    /// After a restart, only the journal tells when the machine did something.
    #[tokio::test(start_paused = true)]
    async fn what_a_step_publishes_has_the_time_of_the_step() {
        let folder = tempfile::tempdir().unwrap();
        let mut conversation = begin(&folder);
        let moment = Moment {
            mono_ms: conversation.now().mono_ms,
            sample: 1_600,
        };
        let asked_by = conversation.publish(Event::AgentAlive, None, moment);

        tokio::time::advance(std::time::Duration::from_millis(40)).await;
        let notice = unheard(Cue::Listening);
        conversation.carry_out(
            Effect::Emit(notice.clone()),
            asked_by.seq,
            find_moment(&asked_by),
        );

        let history = conversation.journal.history().unwrap();
        let published = history.last().unwrap();
        assert_eq!(published.event, notice);
        let time = (published.mono_ms, published.audio);
        assert_eq!(time, (asked_by.mono_ms, asked_by.audio));
        assert_eq!(asked_by.audio, 1_600);
    }

    /// The machine does not ask for these yet. Once it does, it waits for the answer.
    #[tokio::test]
    async fn work_and_a_voice_fail_at_once_while_they_do_not_exist() {
        let folder = tempfile::tempdir().unwrap();
        let mut conversation = begin(&folder);
        let now = conversation.now();
        let asked_by = conversation.publish(Event::AgentAlive, None, now);

        let (worker, speech) = (WorkerId(1), SpeechId(1));
        let work = Effect::StartWorker {
            worker,
            kind: Kind::Scout,
            task: "Find the opening hours.".to_owned(),
            steps: Vec::new(),
            folder: None,
            order: UttId(1),
            others: Vec::new(),
        };
        let speak = Effect::Speak {
            speech,
            text: "It opens at noon.".to_owned(),
            fallback: false,
            from: 0,
        };
        conversation.carry_out(work, asked_by.seq, now);
        conversation.carry_out(speak, asked_by.seq, now);

        let no_work = Event::WorkerDone {
            worker,
            outcome: Outcome::Failed,
            report: crate::work::NO_SCOUTS.to_owned(),
            aloud: None,
        };
        let answers = [no_work, no_voice(speech)];
        assert_eq!(
            conversation.answers,
            answers.map(|answer| (answer, asked_by.seq))
        );
    }
}
