//! Plays a trace on a virtual clock, where ten minutes take no time.
//!
//! A trace is a file of JSON lines. The first says what it is `about`. Every other line is an
//! `event` with the time at which it arrives, or `until`, which only lets time pass. An event may
//! name its `cause`, the number of the event it answers, counted from 1. Where a line `restarts`,
//! GRUVE was killed, and a new machine reads the journal. That counts as an event. The player
//! adds what the machine did: the table `rows` it went through, its `effects`, and a line for
//! each timer that `fires`.

// Every test file is a program of its own and uses only some of this.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gruve_events::{
    Clock, Effect, Envelope, Event, Report, Snapshot, Timer, UttId, VERSION, WorkerId,
};
use gruve_machine::{Limits, Machine};
use serde_json::Value;

/// Samples of the microphone per millisecond.
const SAMPLES_PER_MS: u64 = 16;

struct RunningTimer {
    timer: Timer,
    generation: u32,
    due_ms: u64,
    /// The sample that it waits for, if it counts audio.
    until: Option<u64>,
}

pub struct Player {
    machine: Machine,
    limits: Limits,
    timers: Vec<RunningTimer>,
    /// Everything that came in and that the machine published, in one order.
    pub journal: Vec<Envelope>,
    /// Where each event of the trace stands in the journal. What the machine published stands
    /// between them.
    places: Vec<u64>,
    /// The orders whose recording or text still exists.
    pub folders: BTreeSet<UttId>,
    /// The same, and the workers that were busy, when the journal had this many entries.
    pub known: BTreeMap<usize, (BTreeSet<UttId>, BTreeSet<WorkerId>)>,
    /// What was held back when the journal had this many entries.
    pub held: BTreeMap<usize, Option<Report>>,
    /// What each step asked for, under the number of the event it was a step for.
    pub asked: BTreeMap<u64, Vec<Effect>>,
    now_ms: u64,
    /// The microphone brings its samples in pieces of this length.
    pub chunk_ms: u64,
    /// The first samples of speech that has begun and that nobody has noticed yet.
    pub unnoticed: Vec<u64>,
    /// The trace as it really went.
    pub lines: Vec<String>,
    pub rows: Vec<&'static str>,
}

/// The generation of a timer only matters to the service, and would change with every edit.
fn write_effect(effect: &Effect) -> String {
    let line = serde_json::to_string(effect).unwrap();
    match effect {
        Effect::Set { generation, .. } => {
            line.replace(&format!("\"generation\":{generation},"), "")
        }
        _ => line,
    }
}

impl Player {
    pub fn new() -> Player {
        Self::with_limits(Limits::default())
    }

    fn with_limits(limits: Limits) -> Player {
        Player {
            machine: Machine::new(limits.clone()),
            limits,
            timers: Vec::new(),
            journal: Vec::new(),
            places: Vec::new(),
            folders: BTreeSet::new(),
            known: BTreeMap::new(),
            held: BTreeMap::new(),
            asked: BTreeMap::new(),
            now_ms: 0,
            chunk_ms: 1,
            unnoticed: Vec::new(),
            lines: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// The newest sample that is known at this moment.
    pub fn find_sample(&self, at_ms: u64) -> u64 {
        at_ms / self.chunk_ms * self.chunk_ms * SAMPLES_PER_MS
    }

    fn follow_timers(&mut self, now_ms: u64, effects: &[Effect]) {
        for effect in effects {
            match effect {
                Effect::Set {
                    timer,
                    generation,
                    clock,
                    after,
                } => {
                    let after_ms = after.as_millis() as u64;
                    let until = self.find_sample(now_ms) + after_ms * SAMPLES_PER_MS;
                    let chunk = self.chunk_ms * SAMPLES_PER_MS;
                    let (due_ms, until) = match clock {
                        Clock::Audio => (until.div_ceil(chunk) * self.chunk_ms, Some(until)),
                        Clock::Mono => (now_ms + after_ms, None),
                    };
                    self.timers.retain(|running| running.timer != *timer);
                    self.timers.push(RunningTimer {
                        timer: *timer,
                        generation: *generation,
                        due_ms,
                        until,
                    });
                }
                Effect::Clear { timer } => self.timers.retain(|running| running.timer != *timer),
                _ => {}
            }
        }
    }

    /// The next entry of the journal.
    fn write_down(&mut self, at_ms: u64, cause: Option<u64>, event: Event) -> Envelope {
        let envelope = Envelope {
            v: VERSION,
            seq: self.journal.len() as u64 + 1,
            mono_ms: at_ms,
            audio: self.find_sample(at_ms),
            cause,
            event,
        };
        self.journal.push(envelope.clone());
        envelope
    }

    fn publish(&mut self, at_ms: u64, cause: Option<u64>, effects: &[Effect]) {
        for effect in effects {
            match effect {
                Effect::Emit(event) => {
                    self.write_down(at_ms, cause, event.clone());
                }
                Effect::KeepAudio { utt } => {
                    self.folders.insert(*utt);
                }
                Effect::DropAudio { utt } => {
                    self.folders.remove(utt);
                }
                _ => {}
            }
        }
        if let Some(seq) = cause {
            self.asked.insert(seq, effects.to_vec());
        }
        let snapshot = self.machine.snapshot();
        self.held.insert(self.journal.len(), snapshot.held);
        let busy = snapshot.workers.iter().map(|it| it.worker).collect();
        self.known
            .insert(self.journal.len(), (self.folders.clone(), busy));
    }

    /// Nobody will notice it any more.
    fn forget_unnoticed(&mut self, at_ms: u64) {
        self.unnoticed.retain(|it| *it > at_ms * SAMPLES_PER_MS);
    }

    /// The assistant always tells what it accepts. The recordings leave that out.
    fn find_accepted(&self, event: &Event) -> Option<u64> {
        let Event::PromptAccepted { prompt: accepted } = event else {
            return None;
        };
        let is_it = |effect: &Effect| match effect {
            Effect::Prompt { prompt, .. } => prompt == accepted,
            _ => false,
        };
        let mut asked = self.asked.iter().rev();
        let (seq, _) = asked.find(|(_, effects)| effects.iter().any(is_it))?;
        Some(*seq)
    }

    fn feed(&mut self, at_ms: u64, input: &str, cause: Option<u64>, event: Event) -> Vec<Effect> {
        self.now_ms = self.now_ms.max(at_ms);
        match &event {
            Event::SpeechStart { sample, .. } => self.unnoticed.retain(|it| it != sample),
            Event::MicDown { .. } => self.forget_unnoticed(at_ms),
            _ => {}
        }
        let find_place = |number: u64| self.places.get((number as usize).checked_sub(1)?).copied();
        let cause = cause.and_then(find_place);
        let cause = cause.or_else(|| self.find_accepted(&event));
        let envelope = self.write_down(at_ms, cause, event);
        self.places.push(envelope.seq);
        let effects = self.machine.step(&envelope);
        self.follow_timers(at_ms, &effects);
        self.publish(at_ms, Some(envelope.seq), &effects);

        let written: Vec<_> = effects.iter().map(write_effect).collect();
        self.lines.push(format!(
            "{{\"at\":{at_ms},{input},\"rows\":{},\"effects\":[{}]}}",
            serde_json::to_string(self.machine.rows()).unwrap(),
            written.join(",")
        ));
        self.rows.extend(self.machine.rows());
        effects
    }

    /// What a later answer to this moment has to name as its cause.
    pub fn count_events(&self) -> u64 {
        self.places.len() as u64
    }

    /// GRUVE is killed and starts again. What was not in the journal is gone, and so are the timers.
    pub fn restart(&mut self, at_ms: u64) -> Vec<Effect> {
        let orders: Vec<_> = self.folders.iter().copied().collect();
        let (machine, effects) = Machine::restore(&self.journal, &orders, self.limits.clone());
        self.machine = machine;
        self.timers.clear();
        self.places.push(self.journal.len() as u64);
        self.now_ms = self.now_ms.max(at_ms);
        self.forget_unnoticed(at_ms);

        self.publish(at_ms, None, &effects);
        let written: Vec<_> = effects.iter().map(write_effect).collect();
        self.lines.push(format!(
            "{{\"at\":{at_ms},\"restarts\":true,\"effects\":[{}]}}",
            written.join(",")
        ));
        effects
    }

    /// The rows of the last event.
    pub fn list_last_rows(&self) -> Vec<&'static str> {
        self.machine.rows().to_vec()
    }

    /// How many of them had come at this moment.
    #[allow(dead_code)]
    pub fn count_events_until(&self, at_ms: u64) -> u64 {
        let has_come = |place: &u64| self.journal[*place as usize - 1].mono_ms <= at_ms;
        self.places.partition_point(has_come) as u64
    }

    pub fn snapshot(&self) -> Snapshot {
        self.machine.snapshot()
    }

    pub fn is_timer_running(&self) -> bool {
        !self.timers.is_empty()
    }

    /// Whether somebody can still tell of words that began before the end of this recording.
    pub fn is_end_awaited(&self, utt: UttId) -> bool {
        self.timers.iter().any(|it| it.timer == Timer::Heard(utt))
    }

    /// Whether the settling of this recording ends by itself, even if no answer ever comes.
    pub fn is_settling_limited(&self, utt: UttId) -> bool {
        let limits = [Timer::Settle(utt), Timer::Whole(utt)];
        self.timers.iter().any(|it| limits.contains(&it.timer))
    }

    pub fn play_event(&mut self, at_ms: u64, cause: Option<u64>, event: Event) -> Vec<Effect> {
        let named_cause = cause.map(|number| format!("\"cause\":{number},"));
        let input = format!(
            "{}\"event\":{}",
            named_cause.unwrap_or_default(),
            serde_json::to_string(&event).unwrap()
        );
        self.feed(at_ms, &input, cause, event)
    }

    /// A timer that counts audio waits until everything before its moment has been noticed.
    fn is_held(&self, timer: &RunningTimer) -> bool {
        let is_before = |until: u64| self.unnoticed.iter().any(|began| *began < until);
        timer.until.is_some_and(is_before)
    }

    /// Fires the timer that is due first, and tells when.
    pub fn fire_next(&mut self, until_ms: u64) -> Option<(u64, Vec<Effect>)> {
        let place = (0..self.timers.len())
            .filter(|place| !self.is_held(&self.timers[*place]))
            .min_by_key(|place| self.timers[*place].due_ms)
            .filter(|place| self.timers[*place].due_ms <= until_ms)?;
        let RunningTimer {
            timer,
            generation,
            due_ms,
            ..
        } = self.timers.remove(place);
        let due_ms = due_ms.max(self.now_ms);

        let input = format!("\"fires\":{}", serde_json::to_string(&timer).unwrap());
        let event = Event::TimerFired { timer, generation };
        Some((due_ms, self.feed(due_ms, &input, None, event)))
    }

    fn let_time_pass(&mut self, until_ms: u64) {
        while self.fire_next(until_ms).is_some() {}
    }

    pub fn play(trace: &str) -> Player {
        // Keep the recording's clock settings: later numbered causes depend on when
        // its timers fired.
        let mut player = Player::with_limits(Limits {
            end_phrase: Duration::from_secs(2),
            no_words: Duration::from_secs(10),
            ..Limits::default()
        });
        let events = trace.lines().filter_map(|line| {
            let value: Value = serde_json::from_str(line).ok()?;
            serde_json::from_value(value.get("event")?.clone()).ok()
        });
        player.unnoticed = events
            .filter_map(|event| match event {
                Event::SpeechStart { sample, .. } => Some(sample),
                _ => None,
            })
            .collect();

        for line in trace.lines() {
            let value: Value =
                serde_json::from_str(line).unwrap_or_else(|why| panic!("{why}: {line}"));
            if value.get("fires").is_some() {
                continue;
            } else if let Some(until_ms) = value.get("until").and_then(Value::as_u64) {
                player.let_time_pass(until_ms);
                player.lines.push(line.to_owned());
            } else if value.get("restarts").is_some() {
                let at_ms = value["at"].as_u64().expect("a restart has a time");
                player.let_time_pass(at_ms);
                player.restart(at_ms);
            } else if let Some(event) = value.get("event") {
                let at_ms = value["at"].as_u64().expect("an event has a time");
                let event: Event = serde_json::from_value(event.clone())
                    .unwrap_or_else(|why| panic!("{why}: {line}"));
                let cause = value.get("cause").and_then(Value::as_u64);
                player.let_time_pass(at_ms);
                player.play_event(at_ms, cause, event);
            } else {
                assert!(
                    value.get("about").is_some(),
                    "not a line of a trace: {line}"
                );
                if let Some(chunk_ms) = value.get("chunk_ms").and_then(Value::as_u64) {
                    player.chunk_ms = chunk_ms;
                }
                player.lines.push(line.to_owned());
            }
        }

        player
    }
}
