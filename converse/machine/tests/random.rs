//! Thousands of random conversations, in which answers are lost, doubled or late. No matter
//! what happens, the rules below and those in `truth` hold.
//!
//! A failure prints the conversation as a trace, shortest first. To play only that one again, or
//! to play more: `CONVERSATION=<number>` and `CONVERSATIONS=<count>`.

mod dice;
mod player;
mod truth;
mod voice;

use std::collections::{BTreeMap, BTreeSet};

use dice::{Dice, play_all};
use gruve_events::{
    AskId, CallId, Command, Cue, Effect, Event, Kind, Outcome, Problem, PromptId, Prompting,
    Purpose, Report, Rest, State, Step, Tool, UttId, WorkerId,
};
use player::Player;
use truth::{Broken, Truth};
use voice::Voice;

/// A conversation that has not come to rest after so many timers never will.
const PATIENCE: usize = 4_000;

/// What the parts around the machine were asked last, and so may still answer. A cause is the
/// number of the event for which the machine asked.
#[derive(Default)]
struct Asked {
    prompt: u64,
    judge: u64,
    /// Every job, with its cause.
    jobs: Vec<(u64, WorkerId)>,
    session_cause: u64,
    /// The usual answers, in the usual order. Without them hardly any conversation would get
    /// further than its first order.
    expected: Vec<(u64, Event)>,
}

impl Asked {
    fn expect(&mut self, cause: u64, events: impl IntoIterator<Item = Event>) {
        self.expected
            .extend(events.into_iter().map(|event| (cause, event)));
    }
}

struct Conversation {
    number: u64,
    /// Every prompt is confirmed or refused at once, as it usually is.
    is_punctual: bool,
    /// GRUVE is killed now and then, and starts again.
    has_restarts: bool,
    dice: Dice,
    player: Player,
    truth: Truth,
    voice: Voice,
    now_ms: u64,
    asked: Asked,
    calls: u64,
    last_call: Option<Event>,
    questions: u64,
    serious_questions: BTreeSet<AskId>,
    accepted: BTreeSet<PromptId>,
    /// The calls of the running turn.
    called: BTreeSet<String>,

    // What the machine has said and done so far
    rests: BTreeMap<UttId, Option<Rest>>,
    saved: BTreeSet<UttId>,
    dropped: BTreeSet<UttId>,
    /// Workers that the assistant wanted to stop. The journal does not say whether it could.
    unwanted: BTreeSet<WorkerId>,
    is_complete: bool,
}

impl Conversation {
    fn new(number: u64, is_punctual: bool) -> Conversation {
        Conversation {
            number,
            is_punctual,
            has_restarts: false,
            dice: Dice::new(number),
            player: Player::new(),
            truth: Truth::default(),
            voice: Voice::default(),
            now_ms: 0,
            asked: Asked::default(),
            calls: 0,
            last_call: None,
            questions: 0,
            serious_questions: BTreeSet::new(),
            accepted: BTreeSet::new(),
            called: BTreeSet::new(),
            rests: BTreeMap::new(),
            saved: BTreeSet::new(),
            dropped: BTreeSet::new(),
            unwanted: BTreeSet::new(),
            is_complete: false,
        }
    }

    fn demand(&self, holds: bool, rule: &str) {
        assert!(
            holds,
            "conversation {}: {rule}\n{}\n{{\"until\":{}}}",
            self.number,
            self.player.lines.join("\n"),
            self.now_ms
        );
    }

    fn demand_truth(&self, result: Result<(), Broken>) {
        self.demand(result.is_ok(), result.err().unwrap_or_default());
    }

    // What happens

    fn person_acts(&mut self) -> Event {
        let commands = [
            Command::Stop,
            Command::TryAgain,
            Command::Fresh,
            Command::NeverMind,
            Command::NeverMind,
            Command::Approve,
            Command::Refuse,
        ];
        let texts = [
            "do a thing",
            "do a thing",
            "do another thing",
            "stop",
            "try again",
            "never mind",
            "why",
            "fresh conversation",
            "fresh conversation and go",
            "yes",
            "no",
            "computer yes",
        ];
        let snapshot = self.player.snapshot();
        if !snapshot.kept.is_empty() && self.dice.one_in(4) {
            return Event::KeptChosen {
                utt: self.dice.pick(&snapshot.kept).utt,
                send: self.dice.one_in(2),
            };
        }
        if !snapshot.asks.is_empty() && self.dice.one_in(3) {
            let answers = [Command::Approve, Command::Approve, Command::Refuse];
            return Event::User {
                command: self.dice.pick(&answers),
            };
        }
        match self.dice.one_in(5) {
            true => Event::User {
                command: self.dice.pick(&commands),
            },
            false => Event::Typed {
                text: self.dice.pick(&texts).to_owned(),
            },
        }
    }

    fn judge_answers(&mut self) -> Event {
        let ask = AskId(self.asked.judge);
        match self.dice.one_in(6) {
            true => Event::JudgeFailed {
                ask,
                problem: Problem::Timeout,
            },
            false => Event::JudgeAnswer {
                ask,
                complete: 1.0,
                for_us: 1.0,
                needs_speech: self.dice.below(11) as f32 / 10.0,
            },
        }
    }

    fn assistant_calls(&mut self) -> Event {
        // Now and then the same call arrives twice.
        if let Some(call) = self.last_call.clone().filter(|_| self.dice.one_in(12)) {
            return call;
        }
        self.calls += 1;
        let state = self.dice.pick(&[
            State::Received,
            State::Received,
            State::Progress,
            State::Yes,
            State::Holding,
            State::NeedsInput,
            State::Declined,
            State::Failed,
            State::Cancelled,
            State::Complete,
            State::Complete,
        ]);
        let steps = match self.dice.one_in(3) {
            true => vec![Step::Picture],
            false => Vec::new(),
        };
        let recent = self.asked.jobs.iter().rev().take(2);
        let recent: Vec<_> = recent.map(|(_, worker)| *worker).collect();
        let known_worker = self
            .dice
            .maybe_pick(&recent)
            .filter(|_| self.dice.one_in(2));
        let tool = match self.dice.below(7) {
            0..=2 => Tool::Delegate {
                task: "look around".to_owned(),
                kind: Some(Kind::Scout),
                steps,
                worker: known_worker,
                folder: None,
                stop: known_worker.is_some() && self.dice.one_in(4),
            },
            3 => Tool::Speak {
                text: voice::TEXT.to_owned(),
                worker: None,
                purpose: self
                    .dice
                    .pick(&[Purpose::Answer, Purpose::Reading, Purpose::Question]),
            },
            _ => Tool::Report(Report {
                state,
                note: "so it is".to_owned(),
            }),
        };
        let call = Event::ToolCall {
            call: CallId(format!("call_{}", self.calls)),
            tool,
        };
        self.last_call = Some(call.clone());
        call
    }

    /// An answer about a prompt that fits what really became of it.
    fn assistant_answers_a_prompt(&mut self) -> Event {
        let prompt = PromptId(self.asked.prompt.saturating_sub(self.dice.below(3)));
        if !self.truth.arrives(prompt) {
            return Event::PromptRefused {
                prompt,
                problem: Problem::Network,
            };
        }
        if !self.truth.is_accepted(prompt) || self.dice.one_in(4) {
            return Event::PromptAccepted { prompt };
        }
        let is_well = !self.dice.one_in(3);
        let aborted = !is_well && self.dice.one_in(2);
        Event::PromptDone {
            prompt,
            error: (!is_well && !aborted).then_some(Problem::Usage),
            aborted,
        }
    }

    fn assistant_goes_on(&mut self) -> (u64, Event) {
        let event = match self.dice.below(16) {
            0 | 1 => Event::AgentUp,
            2 => Event::AgentAlive,
            3 if self.dice.one_in(2) => Event::AgentDown {
                problem: Problem::Agent,
            },
            3..=8 => self.assistant_answers_a_prompt(),
            9..=11 => Event::TurnStarted,
            12..=14 => Event::TurnEnded {
                text: "done".to_owned(),
                error: self.dice.one_in(4).then_some(Problem::Network),
            },
            _ => {
                let ok = !self.dice.one_in(3);
                return (self.asked.session_cause, Event::NewSessionDone { ok });
            }
        };
        (0, event)
    }

    fn work_goes_on(&mut self) -> Option<(u64, Event)> {
        if self.truth.is_turn_running() && self.dice.one_in(6) {
            return Some((0, self.ask_for(None)));
        }
        let recent: Vec<_> = self.asked.jobs.iter().rev().take(3).copied().collect();
        let (cause, worker) = self.dice.maybe_pick(&recent)?;
        Some(match self.dice.below(5) {
            0 | 1 => (cause, finish_job(worker, cause, Outcome::Finished)),
            2 => (
                0,
                Event::WorkerProgress {
                    worker,
                    line: "page 3".to_owned(),
                },
            ),
            _ => (0, self.ask_for(Some(worker))),
        })
    }

    /// A question of a worker, or of the assistant itself.
    fn ask_for(&mut self, worker: Option<WorkerId>) -> Event {
        self.questions += 1;
        let ask = AskId(self.questions);
        let serious = self.dice.one_in(2);
        if serious {
            self.serious_questions.insert(ask);
        }
        Event::DeskAsk {
            ask,
            worker,
            what: format!("click {}", ask.0),
            serious,
        }
    }

    fn question_goes_on(&mut self) -> Event {
        let ask = AskId(self.questions.saturating_sub(self.dice.below(2)));
        match self.dice.one_in(2) {
            true => Event::DeskAskGone { ask },
            false => Event::DeskDone {
                ask,
                ok: self.dice.one_in(2),
                why: "nothing moved".to_owned(),
            },
        }
    }

    /// Mostly the answer that is due, now and then a later one, or one that comes twice.
    fn answer_as_expected(&mut self) -> Option<(u64, Event)> {
        let count = self.asked.expected.len() as u64;
        if count == 0 {
            return None;
        }
        let place = match self.dice.one_in(5) {
            true => self.dice.below(count) as usize,
            false => 0,
        };
        match self.dice.one_in(10) {
            true => Some(self.asked.expected[place].clone()),
            false => Some(self.asked.expected.remove(place)),
        }
    }

    fn choose_event(&mut self) -> (u64, Event) {
        if !self.dice.one_in(3)
            && let Some(answer) = self.answer_as_expected()
        {
            return answer;
        }
        match self.dice.below(10) {
            0..=2 => (0, self.person_acts()),
            3 => (0, self.judge_answers()),
            4 | 5 => (0, self.assistant_calls()),
            6 | 7 => self.assistant_goes_on(),
            8 if self.questions > 0 && self.dice.one_in(2) => (0, self.question_goes_on()),
            _ => match self.work_goes_on() {
                Some(event) => event,
                None => (0, self.person_acts()),
            },
        }
    }

    /// What usually follows when this has happened.
    fn expect_after(&mut self, event: &Event) {
        match event {
            Event::PromptAccepted { prompt } => {
                let done = Event::PromptDone {
                    prompt: *prompt,
                    error: None,
                    aborted: self.dice.one_in(8),
                };
                self.asked.expect(0, [Event::TurnStarted, done]);
            }
            Event::DeskAsk { .. } if self.dice.one_in(2) => {
                let command = Command::Approve;
                self.asked.expect(0, [Event::User { command }]);
            }
            Event::TurnStarted => {
                let calls: Vec<_> = (0..self.dice.below(5))
                    .map(|_| self.assistant_calls())
                    .collect();
                let end = Event::TurnEnded {
                    text: "done".to_owned(),
                    error: self.dice.one_in(8).then_some(Problem::Network),
                };
                self.asked
                    .expected
                    .splice(0..0, calls.into_iter().chain([end]).map(|event| (0, event)));
            }
            _ => {}
        }
    }

    // What has to be true

    fn check_rest(&mut self, utt: UttId, rest: Rest) {
        let before = self.rests.insert(utt, Some(rest));
        self.demand(before.is_some(), "what never began comes to rest");
        let was_open = matches!(before, Some(None | Some(Rest::Kept(_))));
        self.demand(was_open, "an order comes to rest twice");
        let is_lost = matches!(rest, Rest::Kept(_)) && !self.saved.contains(&utt);
        self.demand(!is_lost, "an order is kept without a file");
    }

    fn check_effect(&mut self, cause: u64, effect: &Effect) {
        match effect {
            Effect::StartAgent => {
                // The new program can number its calls like the one before.
                self.calls = 0;
                self.last_call = None;
                self.asked.expect(0, [Event::AgentUp]);
            }
            Effect::NewSession => {
                self.asked.session_cause = cause;
                self.asked
                    .expect(cause, [Event::NewSessionDone { ok: true }]);
            }
            Effect::AskJudge { ask, .. } => {
                self.asked.judge = ask.0;
                let answer = self.judge_answers();
                self.asked.expect(0, [answer]);
            }
            Effect::StartWorker { worker, .. } | Effect::TellWorker { worker, .. } => {
                self.asked.jobs.push((cause, *worker));
                if self.dice.one_in(3) {
                    let question = self.ask_for(Some(*worker));
                    self.asked.expect(0, [question]);
                }
                let result = finish_job(*worker, cause, Outcome::Finished);
                self.asked.expect(cause, [result]);
            }
            Effect::StopWorker { worker } => {
                let jobs = self.asked.jobs.iter();
                let causes = jobs.filter(|(_, known)| known == worker);
                let causes: Vec<_> = causes.map(|(cause, _)| *cause).collect();
                for cause in causes {
                    let result = finish_job(*worker, cause, Outcome::Stopped);
                    self.asked.expect(cause, [result]);
                }
            }
            Effect::Prompt { prompt, body } => self.follow_prompt(*prompt, body),
            // What was on its way already still arrives.
            Effect::PauseSpeech { speech } | Effect::StopSpeech { speech }
                if !self.dice.one_in(8) =>
            {
                let is_told = |event: &Event| voice::is_told_of(event, *speech);
                self.asked.expected.retain(|(_, event)| !is_told(event));
            }
            Effect::Speak { speech, from, .. } => {
                // One voice in six says nothing at all.
                if !self.dice.one_in(6) {
                    let fails_at = self.dice.one_in(4).then(|| self.dice.below(4) as u16);
                    let events = voice::list_events(*speech, *from, fails_at).into_iter();
                    self.asked.expect(0, events.map(|(_, event)| event));
                }
            }

            Effect::KeepAudio { utt } => {
                self.saved.insert(*utt);
            }
            Effect::DropAudio { utt } => {
                let is_new = self.dropped.insert(*utt);
                self.demand(is_new, "a recording is dropped twice");
            }
            Effect::Cue {
                cue: Cue::Say(State::Complete),
                ..
            } => {
                self.demand(!self.is_complete, "one run is complete twice");
                self.is_complete = true;
                self.demand_truth(self.truth.check_complete());
                let is_asking = !self.player.snapshot().asks.is_empty();
                self.demand(!is_asking, "complete is heard while a question is open");
                self.demand(self.voice.is_quiet(), "complete is heard during a speech");
            }

            Effect::Emit(Event::UttBegan { utt, .. }) => {
                let before = self.rests.insert(*utt, None);
                self.demand(before.is_none(), "an order begins twice");
            }
            Effect::Emit(Event::UttStage { utt, .. }) => {
                let before = self.rests.insert(*utt, None);
                let was_open = matches!(before, Some(None | Some(Rest::Kept(_))));
                self.demand(was_open, "an order goes on after its end");
            }
            Effect::Emit(Event::UttRest { utt, rest }) => self.check_rest(*utt, *rest),
            Effect::Emit(Event::RunOpen { open: true }) => self.is_complete = false,
            _ => {}
        }
    }

    fn follow_prompt(&mut self, prompt: PromptId, body: &Prompting) {
        self.asked.prompt = prompt.0;
        let arrives = !self.dice.one_in(6);
        self.truth.send(self.now_ms, prompt, body, arrives);

        // One in eight answers gets lost.
        if !self.dice.one_in(8) {
            let problem = Problem::Network;
            self.asked.expect(
                0,
                [match arrives {
                    true => Event::PromptAccepted { prompt },
                    false => Event::PromptRefused { prompt, problem },
                }],
            );
        }
        if let Prompting::Order(order) = body {
            self.demand(!order.raw.trim().is_empty(), "an order has no words");
            let is_dropped = self.rests[&order.utt] == Some(Rest::Dropped);
            self.demand(!is_dropped, "a dropped order is sent");
        }
    }

    fn check_effects(&mut self, event: Option<&Event>, effects: &[Effect]) {
        let seq = self.player.count_events();
        let rows = self.player.list_last_rows();
        let result = self.voice.follow_effects(event, &rows, effects, false);
        self.demand_truth(result);
        if self.voice.is_new_text_wanted() {
            self.truth.note_text(event.is_some_and(is_reading));
        }
        for over in self.voice.take_over() {
            self.truth.note_speech_over(&over.texts, over.has_failed);
        }
        for effect in effects {
            let result = self.truth.follow_effect(self.now_ms, seq, effect);
            self.demand_truth(result);
            self.check_effect(seq, effect);
        }
        let asks = self.player.snapshot().asks;
        self.demand_truth(self.truth.check_open_asks(asks.iter().map(|ask| ask.ask)));
    }

    /// What GRUVE says about an order has to be so.
    fn check_words(&self, event: &Event, effects: &[Effect]) {
        let chosen = match event {
            Event::KeptChosen { utt, .. } => Some(*utt),
            _ => None,
        };
        let is_cancelled = effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Cue {
                    cue: Cue::Say(State::Cancelled),
                    ..
                }
            )
        });
        for effect in effects {
            match effect {
                Effect::Emit(Event::UttRest {
                    utt,
                    rest: Rest::Dropped,
                }) if is_cancelled => self.demand_truth(self.truth.check_cancelled(*utt)),
                Effect::Emit(Event::Notice { text, .. }) if text.starts_with("A worker") => {
                    let is_certain = text.contains(" is ");
                    self.demand_truth(self.truth.check_busy(chosen, is_certain));
                }
                Effect::AnswerTool { text, .. } => {
                    self.demand_truth(self.truth.check_refused_work(text));
                }
                _ => {}
            }
        }
    }

    fn check_answers(&mut self, event: &Event, effects: &[Effect]) {
        let is_bare_yes = matches!(event, Event::Typed { text } if text == "yes");
        for effect in effects {
            let Effect::AnswerAsk { ask, allow } = effect else {
                continue;
            };
            self.demand(
                !(is_bare_yes && *allow && self.serious_questions.contains(ask)),
                "a bare yes allows what cannot be undone",
            );
            let is_its_own = matches!(event, Event::DeskAsk { ask: asked, .. } if asked == ask);
            if is_its_own && !allow {
                self.demand_truth(self.truth.check_refused_ask(*ask));
            }
        }
    }

    /// An answer that comes twice changes nothing.
    fn check_repetition(&mut self, event: &Event, effects: &[Effect]) {
        match event {
            Event::PromptAccepted { prompt } if !self.accepted.insert(*prompt) => {
                self.demand(
                    effects.is_empty(),
                    "a repeated acceptance changes something",
                );
            }
            Event::ToolCall { call, .. } if self.called.contains(&call.0) => {
                let is_harmless = |effect: &Effect| matches!(effect, Effect::AnswerTool { .. });
                self.demand(
                    effects.iter().all(is_harmless),
                    "a repeated call does something",
                );
            }
            Event::ToolCall { call, .. } if !effects.iter().any(is_turned_away) => {
                self.called.insert(call.0.clone());
            }
            _ => {}
        }
    }

    fn check_end(&mut self) {
        let snapshot = self.player.snapshot();
        self.demand(!self.player.is_timer_running(), "a timer never ends");
        self.demand(snapshot.utterances.is_empty(), "an order never rests");
        let is_quiet = self.voice.is_quiet() && snapshot.speaking.is_none();
        self.demand(is_quiet, "a speech never ends");
        let is_every_rest_known = self.rests.values().all(Option::is_some);
        self.demand(is_every_rest_known, "nobody hears that an order rests");

        let is_waiting =
            snapshot.held.is_some() || !snapshot.asks.is_empty() || !snapshot.workers.is_empty();
        if snapshot.run_open && !is_waiting {
            // News that did not get through waits until the person asks for it.
            let command = Command::TryAgain;
            let effects = self
                .player
                .play_event(self.now_ms, None, Event::User { command });
            let goes_on = |effect: &Effect| {
                matches!(
                    effect,
                    Effect::StartAgent | Effect::NewSession | Effect::Prompt { .. }
                )
            };
            self.demand(effects.iter().any(goes_on), "a run never ends");
        }
    }

    // How it goes

    /// Keeps the assistant's side possible: an order that was read in the middle of a turn is
    /// reported as done before another turn begins.
    fn make_possible(&self, event: Event) -> Event {
        let begins_turn = matches!(event, Event::TurnStarted | Event::ToolCall { .. });
        match self.truth.find_overdue() {
            Some(prompt) if begins_turn && !self.truth.is_turn_running() => {
                match self.truth.is_accepted(prompt) {
                    true => Event::PromptDone {
                        prompt,
                        error: None,
                        aborted: false,
                    },
                    false => Event::PromptAccepted { prompt },
                }
            }
            _ => event,
        }
    }

    fn feed(&mut self, cause: u64, event: Event) {
        let event = self.make_possible(event);
        let cause = (cause > 0).then_some(cause);
        if matches!(event, Event::TurnStarted | Event::TurnEnded { .. })
            || !self.truth.is_turn_running()
        {
            self.called.clear();
        }

        let owner = match &event {
            Event::DeskAsk { ask, worker, .. } => {
                let owners = match worker {
                    Some(worker) => self.truth.list_owners(*worker),
                    None => self.truth.list_askers(),
                };
                Some((*ask, *worker, owners))
            }
            _ => None,
        };
        self.truth.follow_event(self.now_ms, cause, &event);
        if let Some((ask, worker, owners)) = owner {
            let owner = self.dice.maybe_pick(&owners).flatten();
            self.truth.note_ask(ask, worker, owner);
        }
        if matches!(event, Event::ToolCall { .. }) {
            let intents = self.truth.list_intents();
            let intent = self.dice.maybe_pick(&intents);
            self.truth.intend(intent);
        }

        if let Event::ToolCall {
            tool:
                Tool::Delegate {
                    worker: Some(worker),
                    stop: true,
                    ..
                },
            ..
        } = &event
        {
            self.unwanted.insert(*worker);
        }
        self.voice.follow_event(&event);
        let effects = self.player.play_event(self.now_ms, cause, event.clone());
        // Whoever hears the answer needs no report.
        if (is_report(&event) || is_speech(&event)) && effects.iter().any(is_taken) {
            self.truth.note_report();
        }
        self.check_effects(Some(&event), &effects);
        if is_fresh_wish(&event) {
            self.truth.leave_workers_behind();
        }
        if is_speech(&event) && effects.iter().any(is_taken) {
            self.truth.note_work();
        }
        self.check_words(&event, &effects);
        self.check_answers(&event, &effects);
        self.check_repetition(&event, &effects);
        self.expect_after(&event);
    }

    fn fire_until(&mut self, until_ms: u64) -> bool {
        let Some((at_ms, effects)) = self.player.fire_next(until_ms) else {
            return false;
        };
        self.now_ms = self.now_ms.max(at_ms);
        self.check_effects(None, &effects);
        true
    }

    /// Lets time pass. What a timer sends is confirmed before the next one can run out.
    fn wait_until(&mut self, until_ms: u64) {
        while self.fire_until(until_ms) {
            self.confirm_what_was_sent();
        }
        self.now_ms = self.now_ms.max(until_ms);
    }

    /// The next confirmation, while there is any to wait for.
    fn find_due_answer(&mut self) -> Option<Event> {
        let prompt = self.truth.find_unanswered().filter(|_| self.is_punctual)?;
        Some(match self.truth.arrives(prompt) {
            true => Event::PromptAccepted { prompt },
            false => Event::PromptRefused {
                prompt,
                problem: Problem::Network,
            },
        })
    }

    /// Something else can happen before the confirmation, but not for long.
    fn confirm_what_was_sent(&mut self) {
        while let Some(answer) = self.find_due_answer() {
            let until_ms = self.now_ms + self.dice.below(300);
            while self.fire_until(until_ms) {}
            self.now_ms = until_ms;
            if self.dice.one_in(3) {
                self.go_on();
            }
            if self.find_due_answer().as_ref() == Some(&answer) {
                self.feed(0, answer);
            }
        }
    }

    fn go_on(&mut self) {
        let (cause, mut event) = self.choose_event();
        if let Event::PromptDone {
            prompt,
            aborted: false,
            ..
        } = event
            && !self.truth.can_be_done(prompt)
        {
            event = Event::TurnStarted;
        }
        self.feed(cause, event);
    }

    /// Everything around the machine dies with it.
    fn restart(&mut self) {
        let workers = self.player.snapshot().workers;
        let busy: BTreeSet<_> = workers.iter().map(|worker| worker.worker).collect();
        self.truth.restart();
        self.voice = Voice::default();
        self.asked = Asked::default();
        self.accepted.clear();
        self.called.clear();

        let effects = self.player.restart(self.now_ms);
        for effect in &effects {
            let is_quiet = matches!(effect, Effect::Emit(_) | Effect::Cue { .. });
            self.demand(is_quiet, "a restart does something by itself");
            self.check_effect(0, effect);
        }
        let lost = effects.iter().filter_map(|effect| match effect {
            Effect::Emit(Event::WorkerDone { worker, .. }) => Some(*worker),
            _ => None,
        });
        let lost: BTreeSet<_> = lost.collect();
        self.demand(lost.is_superset(&busy), "a restart forgets a worker");
        let is_known = |worker| busy.contains(worker) || self.unwanted.contains(worker);
        self.demand(
            lost.iter().all(is_known),
            "a restart loses a worker that was done",
        );
        let snapshot = self.player.snapshot();
        let is_at_rest = snapshot.utterances.is_empty() && !snapshot.run_open;
        self.demand(is_at_rest, "work goes on by itself after a restart");
    }

    fn play(&mut self) {
        let text = "do a thing".to_owned();
        self.feed(0, Event::Typed { text });

        // The shortest conversations come first, because they are the easiest to read.
        let length = 12 + (self.number / 50).min(60);
        for _ in 0..length {
            if self.dice.one_in(6) {
                self.fire_until(u64::MAX);
                self.confirm_what_was_sent();
                continue;
            }
            if self.has_restarts && self.dice.one_in(20) {
                self.restart();
                continue;
            }
            let longest_ms = match self.dice.one_in(30) {
                true => 9 * 60 * 1000,
                false => 2_000,
            };
            let until_ms = self.now_ms + self.dice.below(longest_ms);
            self.wait_until(until_ms);
            self.go_on();
            self.confirm_what_was_sent();
        }

        for _ in 0..PATIENCE {
            if !self.fire_until(u64::MAX) {
                break;
            }
            self.confirm_what_was_sent();
        }
        self.check_end();
    }
}

/// Every report says something else, so that everybody can tell which job it is about.
fn finish_job(worker: WorkerId, job: u64, outcome: Outcome) -> Event {
    Event::WorkerDone {
        worker,
        outcome,
        report: format!("found {job}"),
        aloud: None,
    }
}

/// The call came after its turn had ended.
fn is_turned_away(effect: &Effect) -> bool {
    matches!(effect, Effect::AnswerTool { text, .. } if text.starts_with("This turn was stopped"))
}

fn is_speech(event: &Event) -> bool {
    matches!(
        event,
        Event::ToolCall {
            tool: Tool::Speak { .. },
            ..
        }
    )
}

/// The assistant wants to know when it was heard.
fn is_reading(event: &Event) -> bool {
    let purpose = Purpose::Reading;
    matches!(event, Event::ToolCall { tool: Tool::Speak { purpose: it, .. }, .. } if *it == purpose)
}

/// A report that says how something stands.
fn is_report(event: &Event) -> bool {
    let Event::ToolCall {
        tool: Tool::Report(report),
        ..
    } = event
    else {
        return false;
    };
    !matches!(report.state, State::Received | State::Progress)
}

fn is_taken(effect: &Effect) -> bool {
    matches!(effect, Effect::AnswerTool { error: false, .. })
}

fn is_fresh_wish(event: &Event) -> bool {
    match event {
        Event::Typed { text } => text.starts_with("fresh"),
        Event::User { command } => *command == Command::Fresh,
        _ => false,
    }
}

#[test]
fn no_conversation_breaks_a_rule() {
    play_all(|number| Conversation::new(number, false).play());
}

#[test]
fn no_conversation_with_restarts_breaks_a_rule() {
    play_all(|number| {
        let mut conversation = Conversation::new(number, false);
        conversation.has_restarts = true;
        conversation.play();
    });
}

#[test]
fn no_conversation_with_prompt_answers_breaks_a_rule() {
    play_all(|number| Conversation::new(number, true).play());
}
