//! GRUVE can be killed after any event. What was asked for must not get lost, and nothing may
//! happen that nobody asked for.

mod player;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use gruve_events::{
    Command, Effect, Ending, Envelope, Event, KeptWhy, News, OrderFacts, Outcome, PromptId,
    Prompting, Rest, Tool, UttId, VERSION, WorkerId,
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
    player: &'a Player,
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
                player: &player,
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
            // A stop by hand means every one of them.
            Event::User {
                command: Command::Stop,
            } => doubtful.clear(),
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

/// Whoever deleted the recording or the text does not want the order any more.
#[test]
fn an_order_without_its_text_is_dropped() {
    kill_after_every_event(|killed| {
        let place = &killed.place;
        let open = find_rests(killed.journal)
            .into_iter()
            .filter(|(_, rest)| rest.is_none_or(|rest| matches!(rest, Rest::Kept(_))));
        let open: BTreeSet<_> = open.map(|(utt, _)| utt).collect();
        let (machine, effects) = Machine::restore(killed.journal, &[], Limits::default());
        let dropped = effects.iter().filter_map(|effect| match effect {
            Effect::Emit(Event::UttRest {
                utt,
                rest: Rest::Dropped,
            }) => Some(*utt),
            _ => None,
        });
        assert_eq!(dropped.collect::<BTreeSet<_>>(), open, "{place}");
        assert!(machine.snapshot().kept.is_empty(), "{place}");
    });
}

/// What the assistant received by now, with the number of the event for which it was sent.
fn list_received<'a>(killed: &'a Killed) -> Vec<(u64, u64, &'a Prompting)> {
    let mut received = Vec::new();
    for envelope in killed.journal {
        let Event::PromptAccepted { .. } = envelope.event else {
            continue;
        };
        let sent = envelope.cause.unwrap_or(envelope.seq);
        let asked = killed.player.asked.get(&sent).into_iter().flatten();
        received.extend(asked.filter_map(|effect| match effect {
            Effect::Prompt { body, .. } => Some((sent, envelope.seq, body)),
            _ => None,
        }));
    }
    received
}

fn is_stop(event: &Event) -> bool {
    let stop = Command::Stop;
    match event {
        Event::User { command } => *command == stop,
        Event::UttEnded { ending, .. } => *ending == Ending::Command(stop),
        _ => false,
    }
}

/// Something that a worker brought back, and how far the assistant got with it.
struct Result {
    worker: WorkerId,
    news: News,
    has_arrived: bool,
    is_done: bool,
}

/// What workers brought back, oldest first.
fn list_results(killed: &Killed) -> Vec<Result> {
    let player = killed.player;
    let mut began = BTreeMap::new();
    let mut finished = BTreeMap::new();
    let mut carried: BTreeMap<PromptId, Vec<News>> = BTreeMap::new();
    let mut results: Vec<Result> = Vec::new();
    for envelope in killed.journal {
        let mut found = Vec::new();
        match &envelope.event {
            Event::WorkerBegan { worker, .. } => {
                began.entry(*worker).or_insert(envelope.seq);
            }
            Event::WorkerDone { worker, .. } if envelope.cause.is_none() => {
                found.push((*worker, News::LostInRestart { worker: *worker }));
            }
            Event::WorkerDone {
                worker,
                outcome,
                report,
                ..
            } => {
                let (_, busy) = &player.known[&(envelope.seq as usize - 1)];
                // The same result can come twice.
                let is_new = finished.insert(*worker, envelope.cause) < Some(envelope.cause);
                if busy.contains(worker) && is_new {
                    found.push((*worker, describe_result(*worker, *outcome, report)));
                }
            }
            Event::PromptAccepted { prompt } => {
                for result in &mut results {
                    let told = carried.get(prompt);
                    result.has_arrived |= told.is_some_and(|it| it.contains(&result.news));
                }
            }
            Event::PromptDone {
                prompt,
                error: None,
                aborted: false,
            } => {
                for result in results.iter_mut().filter(|it| it.has_arrived) {
                    let told = carried.get(prompt);
                    result.is_done |= told.is_some_and(|it| it.contains(&result.news));
                }
            }
            _ => {}
        }
        // The person stopped these. If the assistant did it, it knows.
        let is_by_assistant = matches!(envelope.event, Event::ToolCall { .. });
        for effect in player.asked.get(&envelope.seq).into_iter().flatten() {
            match effect {
                Effect::StopWorker { worker } if !is_by_assistant => {
                    found.push((*worker, describe_result(*worker, Outcome::Stopped, "")));
                }
                Effect::Prompt { prompt, body } => {
                    let news = list_news(body).iter().map(simplify).collect();
                    carried.insert(*prompt, news);
                }
                _ => {}
            }
        }
        // Why something is gone does not matter any more after that.
        if is_stop(&envelope.event) || envelope.event == Event::NewSessionWanted {
            results.retain(|it| matches!(it.news, News::Worker { .. }));
        }
        results.extend(found.into_iter().map(|(worker, news)| Result {
            worker,
            news,
            has_arrived: false,
            is_done: false,
        }));
    }

    let fresh = killed
        .journal
        .iter()
        .rfind(|it| it.event == Event::NewSessionWanted);
    let fresh_seq = fresh.map_or(0, |it| it.seq);
    for result in &mut results {
        if let News::Worker { from_before, .. } = &mut result.news {
            *from_before = began[&result.worker] < fresh_seq;
        }
    }
    results
}

fn describe_result(worker: WorkerId, outcome: Outcome, report: &str) -> News {
    News::Worker {
        worker,
        outcome,
        report: report.to_owned(),
        aloud: None,
        from_before: false,
    }
}

fn list_news(body: &Prompting) -> &[News] {
    match body {
        Prompting::Order(facts) => &facts.news,
        Prompting::News(news) => news,
    }
}

/// Without what the test does not look at.
fn simplify(news: &News) -> News {
    let mut news = news.clone();
    if let News::Worker {
        aloud, from_before, ..
    } = &mut news
    {
        *aloud = None;
        *from_before = false;
    }
    news
}

/// Gives an order after the restart. Returns what the assistant learns with it, and whether a fresh
/// conversation was opened before.
fn give_next_order(killed: &Killed) -> (OrderFacts, bool) {
    let place = &killed.place;
    let (mut machine, _) = killed.restart();
    let mut seq = killed.journal.len() as u64 + 10;
    let text = "Something else.".to_owned();
    let mut waiting = vec![(seq, Event::Typed { text })];
    let mut is_fresh = false;
    while let Some((cause, event)) = waiting.pop() {
        seq += 1;
        let effects = machine.step(&Envelope {
            v: VERSION,
            seq,
            mono_ms: killed.journal.last().map_or(0, |it| it.mono_ms),
            audio: 0,
            cause: Some(cause),
            event,
        });
        for effect in effects {
            let answer = match effect {
                Effect::AskJudge { ask, .. } => Event::JudgeAnswer {
                    ask,
                    complete: 1.0,
                    for_us: 1.0,
                    needs_speech: 0.0,
                },
                Effect::StartAgent => Event::AgentUp,
                Effect::NewSession => {
                    is_fresh = true;
                    Event::NewSessionDone { ok: true }
                }
                Effect::Prompt {
                    body: Prompting::Order(facts),
                    ..
                } => return (facts, is_fresh),
                _ => continue,
            };
            waiting.push((seq, answer));
        }
    }
    panic!("{place}: the next order does not reach the assistant");
}

#[test]
fn the_next_order_tells_what_the_assistant_missed() {
    kill_after_every_event(|killed| {
        let place = &killed.place;
        let (facts, is_fresh) = give_next_order(killed);
        let is_new = !killed.orders.contains(&facts.utt);
        assert!(is_new, "{place}: {:?} is given twice", facts.utt);
        // In the middle of a step the journal knows less than the machine did.
        if killed.busy.is_none() {
            return;
        }

        let doubtful = find_doubtful_workers(killed.journal);
        let mut results = list_results(killed);
        results.retain(|it| !doubtful.contains(&it.worker));
        let busy = killed.busy.into_iter().flatten();
        results.extend(busy.filter(|it| !doubtful.contains(it)).map(|it| Result {
            worker: *it,
            news: News::LostInRestart { worker: *it },
            has_arrived: false,
            is_done: false,
        }));

        let told = facts.news.into_iter().map(|mut news| {
            if let News::Worker { aloud, .. } = &mut news {
                *aloud = None;
            }
            news
        });
        let told: Vec<_> = told.collect();
        for result in &results {
            let is_told = told.contains(&result.news);
            assert!(is_told || result.has_arrived, "{place}: {:?}", result.news);
        }
        let is_known = |news: &News| results.iter().any(|it| it.news == *news);
        let is_doubtful = |news: &News| match news {
            News::Worker { worker, .. } | News::LostInRestart { worker } => {
                doubtful.contains(worker)
            }
            _ => false,
        };
        let invented = told.iter().find(|it| !is_known(it) && !is_doubtful(it));
        assert_eq!(invented, None, "{place}");
        // It hears nothing a second time once it is done with everything.
        if results.iter().all(|it| it.is_done) {
            assert!(!told.iter().any(is_known), "{place}: {told:?}");
        }
        let expected = results.iter().map(|it| &it.news);
        let expected: Vec<_> = expected.filter(|it| told.contains(it)).collect();
        let in_order: Vec<_> = told.iter().filter(|it| is_known(it)).collect();
        assert_eq!(in_order, expected, "{place}");

        let wanted = killed
            .journal
            .iter()
            .rfind(|it| it.event == Event::NewSessionWanted);
        let is_wanted = wanted.is_some_and(|wanted| {
            let is_opened = |it: &Envelope| {
                it.event == Event::NewSessionDone { ok: true }
                    && it.cause.is_some_and(|seq| wanted.cause <= Some(seq))
            };
            let mut received = list_received(killed).into_iter();
            !killed.journal.iter().any(is_opened)
                && !received.any(|(sent, _, _)| wanted.cause < Some(sent))
        });
        assert_eq!(is_fresh, is_wanted, "{place}: a fresh conversation");
    });
}

#[test]
fn what_was_held_back_and_who_is_missing_is_still_known() {
    kill_after_every_event(|killed| {
        let Some(held) = killed.player.held.get(&killed.journal.len()) else {
            return;
        };
        let place = &killed.place;
        let (machine, _) = killed.restart();
        assert_eq!(&machine.snapshot().held, held, "{place}");

        let received = list_received(killed);
        let is_untold = |utt: &UttId| {
            let rests = |it: &&Envelope| match &it.event {
                Event::UttRest { utt: rested, .. } => rested == utt,
                _ => false,
            };
            let rested = killed.journal.iter().rfind(rests).map_or(0, |it| it.seq);
            let names = |body: &Prompting| match body {
                Prompting::Order(facts) => facts.missing.contains(utt),
                Prompting::News(_) => false,
            };
            let is_told = received
                .iter()
                .any(|(_, seq, body)| *seq > rested && names(body));
            let is_fresh = |it: &Envelope| it.event == Event::NewSessionWanted && it.seq > rested;
            !is_told && !killed.journal.iter().any(is_fresh)
        };
        let kept = machine.snapshot().kept;
        let missing = kept
            .iter()
            .filter(|order| matches!(order.why, KeptWhy::NotSent(_)));
        let missing: Vec<_> = missing.map(|order| order.utt).filter(is_untold).collect();
        let (facts, _) = give_next_order(killed);
        assert_eq!(facts.missing, missing, "{place}");
    });
}
