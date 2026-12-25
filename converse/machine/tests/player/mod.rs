//! Plays a trace on a virtual clock, where ten minutes take no time.
//!
//! A trace is a file of JSON lines. The first says what it is `about`. Every other line is an
//! `event` with the time at which it arrives, or `until`, which only lets time pass. An event may
//! name its `cause`, the number of the event it answers, counted from 1. The player
//! adds what the machine did: the table `rows` it went through, its `effects`, and a line for
//! each timer that `fires`.

// Every test file is a program of its own and uses only some of this.
#![allow(dead_code)]

use gruve_events::{Clock, Effect, Envelope, Event, Snapshot, Timer, UttId, VERSION};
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
    seq: u64,
    /// When each of them came.
    times: Vec<u64>,
    timers: Vec<RunningTimer>,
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
        Player {
            machine: Machine::new(Limits::default()),
            seq: 0,
            times: Vec::new(),
            timers: Vec::new(),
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

    fn feed(&mut self, at_ms: u64, input: &str, cause: Option<u64>, event: Event) -> Vec<Effect> {
        self.seq += 1;
        self.times.push(at_ms);
        self.now_ms = self.now_ms.max(at_ms);
        match &event {
            Event::SpeechStart { sample, .. } => self.unnoticed.retain(|it| it != sample),
            // Nobody will notice it any more.
            Event::MicDown { .. } => self.unnoticed.retain(|it| *it > at_ms * SAMPLES_PER_MS),
            _ => {}
        }
        let effects = self.machine.step(&Envelope {
            v: VERSION,
            seq: self.seq,
            mono_ms: at_ms,
            audio: self.find_sample(at_ms),
            cause,
            event,
        });
        self.follow_timers(at_ms, &effects);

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
        self.seq
    }

    /// The rows of the last event.
    pub fn list_last_rows(&self) -> Vec<&'static str> {
        self.machine.rows().to_vec()
    }

    /// How many of them had come at this moment.
    #[allow(dead_code)]
    pub fn count_events_until(&self, at_ms: u64) -> u64 {
        self.times.partition_point(|it| *it <= at_ms) as u64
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
        let mut player = Player::new();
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
