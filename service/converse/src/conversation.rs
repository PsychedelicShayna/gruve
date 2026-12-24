//! The loop in the middle of a conversation.
//!
//! An event comes in, gets its number, is written to the journal and shown to everyone who
//! follows. Then the machine says what to do about it, and that is done here. Whatever comes of
//! it returns as another event.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read};
use std::sync::{Arc, OnceLock};

use gruve_events::{
    Command, Cue, Effect, Envelope, Event, Outcome, Problem, Prompting, Snapshot, SpeechId, State,
    Timer, WorkerId,
};
use gruve_journal::Journal;
use gruve_machine::{Limits, Machine};
use gruve_neopi::Delivery;
use gruve_orders::{Surroundings, render};
use gruve_sound::meaning;
use tokio::sync::mpsc;

use crate::agent::{Agent, Errand, Launcher};
use crate::clock::Clock;
use crate::complain::complain;
use crate::handle::{Arrived, Input, NotKept, Start};
use crate::speaker::{self, HeardCue, Speaker};
use crate::stream::Stream;
use crate::timers::{Moment, Timers};
use crate::{EarlierOrder, Handle, Status};

fn no_worker(worker: WorkerId) -> Event {
    Event::WorkerDone {
        worker,
        outcome: Outcome::Failed,
        report: "There are no workers yet".to_owned(),
        aloud: None,
    }
}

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

/// What the assistant reads, and how it reaches one that is busy.
fn write_prompt(body: &Prompting) -> io::Result<(String, Delivery)> {
    let surroundings = Surroundings {
        data_mark: make_data_mark()?,
        ..Surroundings::default()
    };
    let delivery = match body {
        Prompting::Order(_) => Delivery::Interrupt,
        Prompting::News(_) => Delivery::AfterTurn,
    };
    Ok((render(body, &surroundings), delivery))
}

fn gives_an_order(event: &Event) -> bool {
    matches!(
        event,
        Event::Typed { .. }
            | Event::KeptChosen { send: true, .. }
            | Event::User {
                command: Command::TryAgain
            }
    )
}

pub struct Conversation {
    machine: Machine,
    agent: Agent,
    speaker: Speaker,
    journal: Journal,
    stream: Stream,
    timers: Timers,
    clock: Clock,
    /// The newest microphone sample. It stays at 0 until there is a listener.
    sample: u64,
    inputs: mpsc::UnboundedReceiver<Arrived>,
    /// How things stood at the end, for a subscriber that was behind by then.
    end: Arc<OnceLock<Snapshot>>,
    /// Answers that were known at once, each with the event that asked.
    answers: VecDeque<(Event, u64)>,
    /// The person knows that what they last asked for is not on disk.
    is_disk_problem_told: bool,
    /// Not carried out before this start. They can only be listed.
    earlier: Vec<EarlierOrder>,
}

impl Conversation {
    /// The journal must be empty, because the numbers of events and orders begin at 1.
    pub fn new(
        journal: Journal,
        launcher: Launcher,
        speaker: Speaker,
        earlier: Vec<EarlierOrder>,
    ) -> (Conversation, Handle) {
        let (sender, inputs) = mpsc::unbounded_channel();
        let clock = Clock::start();
        let agent = Agent::new(launcher, sender.downgrade(), clock);
        let end = Arc::default();
        let handle = Handle::new(sender, clock, Arc::clone(&end));
        let conversation = Conversation {
            machine: Machine::new(Limits::default()),
            agent,
            speaker,
            journal,
            stream: Stream::new(),
            timers: Timers::default(),
            clock,
            sample: 0,
            inputs,
            end,
            answers: VecDeque::new(),
            is_disk_problem_told: false,
            earlier,
        };
        (conversation, handle)
    }

    fn now(&self) -> Moment {
        Moment {
            mono_ms: self.clock.now_ms(),
            sample: self.sample,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            // The machine only knows the numbers of the events that it was given.
            seq: self.stream.last_seq(),
            ..self.machine.snapshot()
        }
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
        self.check_audible(cue, played, cause);
    }

    fn stop_sounds(&mut self, cause: u64) {
        let stopped = self.speaker.stop(cause);
        self.check_audible(Cue::Say(State::Cancelled), stopped, cause);
    }

    /// Everybody learns of the event, the journal first.
    fn publish(&mut self, event: Event, cause: Option<u64>) -> Envelope {
        if gives_an_order(&event) {
            self.is_disk_problem_told = false;
        }

        let envelope = self.stream.number(event, cause, self.now());
        let saved = self.journal.append(&envelope);
        self.check_saved(saved, envelope.seq);
        self.stream.publish(&envelope);
        envelope
    }

    /// Does one thing that the machine asked for. `asked_by` is the event for which it did. A part
    /// of GRUVE that does not exist yet answers at once, because the machine would wait for it.
    fn carry_out(&mut self, effect: Effect, asked_by: &Envelope) {
        let cause = asked_by.seq;
        match effect {
            Effect::Emit(event) => {
                self.publish(event, Some(cause));
            }
            Effect::Set {
                timer,
                generation,
                clock,
                after,
            } => {
                // The machine counts from there too.
                let from = Moment {
                    mono_ms: asked_by.mono_ms,
                    sample: asked_by.audio,
                };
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

            Effect::AskJudge { ask, .. } => {
                let problem = Problem::Unknown;
                self.answer(Event::JudgeFailed { ask, problem }, cause);
            }
            Effect::StartWorker { worker, .. } | Effect::TellWorker { worker, .. } => {
                self.answer(no_worker(worker), cause);
            }
            Effect::Speak { speech, .. } => self.answer(no_voice(speech), cause),

            Effect::Cue { cue, trim_db } => self.play(cue, trim_db, cause),

            Effect::StartAgent => self.agent.start(cause),
            Effect::Prompt { prompt, body } => match write_prompt(&body) {
                Ok((message, delivery)) => self.agent.send(Errand::Prompt {
                    prompt,
                    message,
                    delivery,
                    cause,
                }),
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
            Effect::AnswerTool { call, text, error } => {
                self.agent.send(Errand::Answer { call, text, error });
            }

            // Orders are typed, so nothing has to be recognised or cleaned up.
            Effect::TranscribeSegment { .. }
            | Effect::TranscribeWhole { .. }
            | Effect::Shape { .. } => {}
            // These end or answer something that has never begun.
            Effect::CancelJudge { .. }
            | Effect::StopWorker { .. }
            | Effect::AnswerAsk { .. }
            | Effect::ReleaseDesk
            | Effect::PauseSpeech { .. }
            | Effect::StopSpeech { .. }
            | Effect::PauseMedia
            | Effect::ResumeMedia => {}
        }
    }

    fn answer(&mut self, event: Event, cause: u64) {
        self.answers.push_back((event, cause));
    }

    fn take_one(&mut self, event: Event, cause: Option<u64>) -> u64 {
        let envelope = self.publish(event, cause);
        let effects = self.machine.step(&envelope);
        // Only "stop" lets go of the desk, and it also silences what plays or waits.
        let is_stop = effects.contains(&Effect::ReleaseDesk);
        for effect in effects {
            match effect {
                Effect::Cue {
                    cue: Cue::Say(State::Cancelled),
                    ..
                } if is_stop => self.stop_sounds(envelope.seq),
                effect => self.carry_out(effect, &envelope),
            }
        }
        envelope.seq
    }

    /// Takes an event, and whatever follows from it at once. Returns its number.
    fn take(&mut self, event: Event, cause: Option<u64>) -> u64 {
        let seq = self.take_one(event, cause);
        while let Some((answer, cause)) = self.answers.pop_front() {
            self.take_one(answer, Some(cause));
        }
        seq
    }

    /// Whether anything more will happen by itself: the machine expects something, a sound was not
    /// heard yet, or the assistant's program has not stopped yet.
    fn is_waiting(&self) -> bool {
        self.timers.is_anything_awaited()
            || self.speaker.is_anything_awaited()
            || self.agent.is_stopping()
    }

    /// Returns whether the conversation goes on.
    fn take_input(&mut self, input: Input) -> bool {
        // Whoever asked may be gone by the time of the answer. Then nobody needs it.
        match input {
            Input::End => return false,
            Input::Event { event, number } => {
                let seq = self.take(event, None);
                let _ = number.send(seq);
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
            Input::Subscribe { after, start } => {
                let missed = after.map(|after| self.stream.find_missed(after));
                let _ = start.send(Start {
                    snapshot: self.snapshot(),
                    missed: missed.unwrap_or_default(),
                    live: self.stream.follow(),
                });
            }
            // Nobody starts it yet.
            Input::Listener(_) => {}
            Input::Status { status } => {
                let _ = status.send(Status {
                    snapshot: self.snapshot(),
                    is_waiting: self.is_waiting(),
                    is_disk_failing: self.is_disk_problem_told,
                    earlier: self.earlier.clone(),
                });
            }
        }
        true
    }

    /// Fires the timers that were due at that moment.
    fn fire_due_timers(&mut self, mono_ms: u64) {
        let sample = self.sample;
        while let Some((fired, cause)) = self.timers.take_due(Moment { mono_ms, sample }) {
            self.take(fired, Some(cause));
        }
    }

    /// Runs until somebody ends it, or until nobody has a handle any more.
    ///
    /// What people and the assistant's program say is taken in the order in which it came, and so
    /// are timers, however long the loop was busy.
    pub async fn run(mut self) {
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
                        speaker::Outcome::Heard(HeardCue { cue, asked_by, .. }) => {
                            self.take(Event::CuePlayed { cue }, Some(asked_by));
                        }
                        speaker::Outcome::Lost { cue, asked_by } => {
                            self.take(unheard(cue), Some(asked_by));
                        }
                    }
                }
                () = self.clock.wait_until(self.timers.find_next_due_ms()) => {
                    self.fire_due_timers(self.clock.now_ms());
                }
            }
        }
        let _ = self.end.set(self.snapshot());
    }
}

#[cfg(test)]
mod tests {
    use gruve_events::{Kind, UttId};
    use gruve_sound::{Pack, Tape};

    use super::*;

    /// The machine does not ask for these yet. Once it does, it waits for the answer.
    #[tokio::test]
    async fn work_and_a_voice_fail_at_once_while_they_do_not_exist() {
        let folder = tempfile::tempdir().unwrap();
        let (state, runtime) = (folder.path().join("state"), folder.path().join("run"));
        let journal = Journal::open(&state, &runtime).unwrap();
        let launcher = Box::new(|_| Box::pin(async { anyhow::bail!("there is no program") }) as _);
        let speaker = Speaker::on_tape(Pack::built_in(), Tape::default());
        let (mut conversation, _handle) = Conversation::new(journal, launcher, speaker, Vec::new());
        let asked_by = conversation.publish(Event::AgentAlive, None);

        let (worker, speech) = (WorkerId(1), SpeechId(1));
        let work = Effect::StartWorker {
            worker,
            kind: Kind::Scout,
            task: "Find the opening hours.".to_owned(),
            steps: Vec::new(),
            folder: None,
            order: UttId(1),
        };
        let speak = Effect::Speak {
            speech,
            text: "It opens at noon.".to_owned(),
            fallback: false,
            from: 0,
        };
        conversation.carry_out(work, &asked_by);
        conversation.carry_out(speak, &asked_by);

        let answers = [no_worker(worker), no_voice(speech)];
        assert_eq!(
            conversation.answers,
            answers.map(|answer| (answer, asked_by.seq))
        );
    }
}
