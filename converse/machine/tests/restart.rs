//! GRUVE can be killed after any event. What was asked for must not get lost, and nothing may
//! happen that nobody asked for.

mod player;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use gruve_events::{
    Command, Effect, Envelope, Event, KeptWhy, Outcome, Rest, Tool, UttId, VERSION, WorkerId,
};
use gruve_machine::{Limits, Machine};
use player::Player;

const TRACES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/converse/traces");

fn find_rests(journal: &[Envelope]) -> BTreeMap<UttId, Option<Rest>> {
    let mut rests = BTreeMap::new();
    for envelope in journal {
        match &envelope.event {
            Event::UttBegan { utt, .. } | Event::UttStage { utt, .. } => {
                rests.insert(*utt, None);
            }
            Event::UttRest { utt, rest } => {
                rests.insert(*utt, Some(*rest));
            }
            _ => {}
        }
    }
    rests
}

/// What existed when GRUVE was killed: the journal, the orders whose recording or text is there, and
/// the workers that were busy, if that is known.
struct Killed<'a> {
    place: String,
    journal: &'a [Envelope],
    orders: Vec<UttId>,
    busy: Option<&'a BTreeSet<WorkerId>>,
}

/// GRUVE can also be killed while the journal is being written, between what one step published.
fn kill_after_every_event(check: impl Fn(&Killed)) {
    let mut count = 0;
    for entry in fs::read_dir(TRACES).unwrap() {
        let path = entry.unwrap().path();
        let player = Player::play(&fs::read_to_string(&path).unwrap());
        for length in 0..=player.journal.len() {
            // The folder is made before anybody learns of the order, and goes after its end.
            let known = player.known.range(length..).next();
            let before = player.known.range(..length).next_back();
            let folders = [known, before].into_iter().flatten().map(|(_, (it, _))| it);
            let orders: BTreeSet<_> = folders.flatten().copied().collect();
            check(&Killed {
                place: format!("{} after {length} events", path.display()),
                journal: &player.journal[..length],
                orders: orders.into_iter().collect(),
                busy: player.known.get(&length).map(|(_, busy)| busy),
            });
            count += 1;
        }
    }
    assert!(count > 10_000, "only {count} restarts were tried");
}

impl Killed<'_> {
    fn restart(&self) -> (Machine, Vec<Effect>) {
        Machine::restore(self.journal, &self.orders, Limits::default())
    }
}

#[test]
fn every_order_comes_to_rest_and_nothing_is_sent() {
    kill_after_every_event(|killed| {
        let place = &killed.place;
        let before = find_rests(killed.journal);
        let (machine, effects) = killed.restart();

        let mut after = before.clone();
        let mut cues = 0;
        for effect in &effects {
            match effect {
                Effect::Emit(Event::UttRest { utt, rest }) => {
                    let is_open = before[utt].is_none();
                    let is_gone = *rest == Rest::Dropped && !killed.orders.contains(utt);
                    assert!(is_open || is_gone, "{place}: {utt:?} rests twice");
                    after.insert(*utt, Some(*rest));
                }
                Effect::Cue { .. } => cues += 1,
                Effect::Emit(_) => {}
                other => panic!("{place}: {other:?}"),
            }
        }

        assert!(cues <= 1, "{place}: {cues} sounds");
        assert!(after.values().all(Option::is_some), "{place}: {after:?}");
        let is_kept = |rest: &Option<Rest>| matches!(rest, Some(Rest::Kept(_)));
        let snapshot = machine.snapshot();
        let kept: BTreeSet<_> = snapshot.kept.iter().map(|order| order.utt).collect();
        let expected: BTreeSet<_> = after
            .keys()
            .filter(|utt| is_kept(&after[utt]))
            .copied()
            .collect();
        assert_eq!(kept, expected, "{place}");
        assert!(snapshot.utterances.is_empty(), "{place}");
        assert!(!snapshot.run_open, "{place}");
    });
}

/// Workers that the journal cannot be sure about. It does not say whether the assistant could stop
/// one, or that a "stop" also meant one of an earlier conversation if it was only understood late.
/// They count as lost until their last word.
fn find_doubtful_workers(journal: &[Envelope]) -> BTreeSet<WorkerId> {
    let mut doubtful = BTreeSet::new();
    let mut known = BTreeSet::new();
    for envelope in journal {
        match &envelope.event {
            Event::ToolCall {
                tool:
                    Tool::Delegate {
                        worker: Some(worker),
                        stop: true,
                        ..
                    },
                ..
            } => {
                doubtful.insert(*worker);
            }
            Event::WorkerBegan { worker, .. } => {
                known.insert(*worker);
            }
            Event::NewSessionWanted => doubtful.extend(&known),
            _ => {}
        }
    }
    doubtful
}

#[test]
fn every_busy_worker_is_lost_and_no_other() {
    kill_after_every_event(|killed| {
        // In the middle of a step nobody knows which workers are busy.
        let Some(busy) = killed.busy else {
            return;
        };
        let (_, effects) = killed.restart();
        let lost = effects.iter().filter_map(|effect| match effect {
            Effect::Emit(Event::WorkerDone {
                worker,
                outcome: Outcome::Failed,
                ..
            }) => Some(*worker),
            _ => None,
        });
        let lost: BTreeSet<_> = lost.collect();
        let place = &killed.place;
        assert!(lost.is_superset(busy), "{place}: {busy:?} {lost:?}");
        let extra: BTreeSet<_> = lost.difference(busy).copied().collect();
        let doubtful = find_doubtful_workers(killed.journal);
        assert!(extra.is_subset(&doubtful), "{place}: {extra:?}");
    });
}

fn step(machine: &mut Machine, seq: u64, event: Event) -> Vec<Effect> {
    machine.step(&Envelope {
        v: VERSION,
        seq,
        mono_ms: 0,
        audio: 0,
        cause: None,
        event,
    })
}

#[test]
fn a_second_restart_changes_nothing_more() {
    kill_after_every_event(|killed| {
        let place = &killed.place;
        let (machine, effects) = killed.restart();
        let mut longer = killed.journal.to_vec();
        for effect in effects {
            if let Effect::Emit(event) = effect {
                let seq = longer.len() as u64 + 1;
                longer.push(Envelope {
                    v: VERSION,
                    seq,
                    mono_ms: 0,
                    audio: 0,
                    cause: None,
                    event,
                });
            }
        }

        let (again, effects) = Machine::restore(&longer, &killed.orders, Limits::default());
        assert!(effects.is_empty(), "{place}: {effects:?}");
        assert_eq!(again.snapshot().kept, machine.snapshot().kept, "{place}");
        assert_eq!(again.snapshot().held, machine.snapshot().held, "{place}");
    });
}

#[test]
fn what_was_interrupted_goes_out_on_request() {
    kill_after_every_event(|killed| {
        let place = &killed.place;
        let (mut machine, _) = killed.restart();
        let interrupted = machine.snapshot().kept.pop();
        let Some(order) = interrupted.filter(|order| order.why == KeptWhy::Restarted) else {
            return;
        };

        let command = Command::TryAgain;
        let seq = killed.journal.len() as u64 + 10;
        let effects = step(&mut machine, seq, Event::User { command });
        let goes_on = |effect: &Effect| match effect {
            Effect::StartAgent => true,
            Effect::TranscribeWhole { utt, .. } => *utt == order.utt,
            _ => false,
        };
        assert!(effects.iter().any(goes_on), "{place}: {effects:?}");
    });
}
