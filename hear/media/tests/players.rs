//! Pausing and resuming, with stand-ins for players on a bus of their own.

mod private_session;
mod stand_in;

use std::thread;
use std::time::Duration;

use private_session::{Program, Running, Session, wait_for};
use stand_in::{Manners, Player};

/// Long enough for anything that is going to happen at once.
const A_WHILE: Duration = Duration::from_millis(300);
/// How long a player may take to answer, and a little more.
const PATIENCE: Duration = Duration::from_millis(1200);

struct Scene {
    media: Program,
    _bus: Running,
    session: Session,
}

impl Scene {
    fn new() -> Scene {
        let session = Session::new();
        let bus = session.start_bus();
        let media = session.start_media();
        Scene {
            media,
            _bus: bus,
            session,
        }
    }

    fn player(&self, name: &str, state: &'static str, manners: Manners) -> Player {
        Player::start(&self.session.bus_address(), name, state, manners)
    }

    fn good_player(&self, name: &str) -> Player {
        self.player(name, "Playing", Manners::default())
    }
}

fn wait_for_state(player: &Player, state: &str) {
    wait_for(state, || player.state() == state);
}

#[test]
fn only_what_was_playing_is_paused_and_goes_on() {
    let scene = Scene::new();
    let playing = scene.good_player("one");
    let paused = scene.player("two", "Paused", Manners::default());
    let stopped = scene.player("three", "Stopped", Manners::default());

    scene.media.tell("pause");
    wait_for_state(&playing, "Paused");
    scene.media.tell("resume");
    wait_for_state(&playing, "Playing");

    thread::sleep(A_WHILE);
    assert_eq!(playing.calls(), ["Pause", "Play"]);
    assert!(paused.calls().is_empty());
    assert!(stopped.calls().is_empty());
}

#[test]
fn a_player_that_hangs_refuses_or_quits_holds_up_nobody() {
    let scene = Scene::new();
    let hangs = Manners {
        hangs: true,
        ..Manners::default()
    };
    let refuses = Manners {
        refuses: true,
        ..Manners::default()
    };
    let _hanging = scene.player("a-hanging", "Playing", hangs);
    let refusing = scene.player("b-refusing", "Playing", refuses);
    let quitting = scene.good_player("c-quitting");
    let good = scene.good_player("d-good");

    let start = std::time::Instant::now();
    scene.media.tell("pause");
    wait_for_state(&good, "Paused");
    wait_for_state(&quitting, "Paused");
    drop(quitting);
    scene.media.tell("resume");
    wait_for_state(&good, "Playing");
    // The one that hangs may take a second to answer. Nobody waited for that.
    assert!(start.elapsed() < Duration::from_millis(900));

    thread::sleep(PATIENCE);
    assert_eq!(refusing.calls(), ["Pause"]);
    scene.media.tell("pause");
    wait_for_state(&good, "Paused");
}

#[test]
fn a_player_that_the_person_has_touched_is_left_alone() {
    let scene = Scene::new();
    let untouched = scene.good_player("untouched");
    let touched = scene.good_player("touched");
    let stopped = scene.good_player("stopped");

    scene.media.tell("pause");
    for player in [&untouched, &touched, &stopped] {
        wait_for_state(player, "Paused");
    }
    thread::sleep(A_WHILE);
    // It ends as GRUVE left it, but the person has decided so.
    touched.touch("Playing");
    touched.touch("Paused");
    stopped.touch("Stopped");
    thread::sleep(A_WHILE);

    scene.media.tell("resume");
    wait_for_state(&untouched, "Playing");
    thread::sleep(A_WHILE);
    assert_eq!(touched.calls(), ["Pause"]);
    assert_eq!(stopped.calls(), ["Pause"]);
}

#[test]
fn a_player_that_the_person_plays_during_a_conversation_is_not_paused_again() {
    let scene = Scene::new();
    let touched = scene.good_player("touched");

    scene.media.tell("pause");
    wait_for_state(&touched, "Paused");
    thread::sleep(A_WHILE);
    touched.touch("Playing");
    thread::sleep(A_WHILE);
    let started_later = scene.good_player("later");
    scene.media.tell("pause");
    wait_for_state(&started_later, "Paused");
    thread::sleep(A_WHILE);
    assert_eq!(touched.calls(), ["Pause"]);

    // The next conversation starts afresh.
    scene.media.tell("resume");
    wait_for_state(&started_later, "Playing");
    assert_eq!(touched.calls(), ["Pause"]);
    scene.media.tell("pause");
    wait_for_state(&touched, "Paused");
}

#[test]
fn a_player_that_ignored_the_pause_belongs_to_the_person() {
    let scene = Scene::new();
    let ignores = Manners {
        ignores: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", ignores);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    thread::sleep(PATIENCE);
    player.touch("Paused");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.calls(), ["Pause"]);
}

#[test]
fn a_player_that_paused_late_goes_on_only_if_it_still_answers() {
    let scene = Scene::new();
    let turns_deaf = Manners {
        turns_deaf: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", turns_deaf);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    thread::sleep(PATIENCE);
    player.touch("Paused");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.calls(), ["Pause"]);
}

#[test]
fn a_player_gets_one_order_at_a_time() {
    let scene = Scene::new();
    let is_literal = Manners {
        is_literal: true,
        delay: Duration::from_millis(200),
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", is_literal);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    wait_for_state(&player, "Paused");
    wait_for_state(&player, "Playing");
    // A second order to play would now be on its way, and undo this.
    player.touch("Paused");
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Paused");
    assert_eq!(player.calls(), ["Pause", "Play"]);

    player.touch("Playing");
    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    scene.media.tell("pause");
    wait_for_state(&player, "Playing");
    wait_for_state(&player, "Paused");
    assert_eq!(player.calls(), ["Pause", "Play", "Pause", "Play", "Pause"]);
}

#[test]
fn a_missing_answer_to_an_old_order_does_not_undo_a_new_one() {
    let scene = Scene::new();
    let curt = Manners {
        is_curt: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", curt);

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    scene.media.tell("resume");
    wait_for_state(&player, "Playing");
    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    thread::sleep(PATIENCE);
    scene.media.tell("resume");
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_freezes_when_it_should_pause_goes_on_when_it_wakes() {
    let scene = Scene::new();
    let freezes = Manners {
        freeze: Duration::from_millis(2500),
        delay: Duration::from_millis(100),
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", freezes);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    wait_for("order to go on", || player.calls() == ["Pause", "Play"]);
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Playing");
}

#[test]
fn a_player_that_paused_late_can_be_taken_over_too() {
    let scene = Scene::new();
    let is_late = Manners {
        freeze: Duration::from_millis(1500),
        acts_first: true,
        ..Manners::default()
    };
    let touched = scene.player("touched", "Playing", is_late);
    let untouched = scene.player("untouched", "Playing", is_late);

    scene.media.tell("pause");
    wait_for_state(&touched, "Paused");
    wait_for_state(&untouched, "Paused");
    thread::sleep(A_WHILE);
    touched.touch("Playing");
    touched.touch("Paused");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    wait_for_state(&untouched, "Playing");
    thread::sleep(A_WHILE);
    assert_eq!(touched.calls(), ["Pause"]);
}

#[test]
fn repeated_orders_do_no_harm() {
    let scene = Scene::new();
    let player = scene.good_player("one");

    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert!(player.calls().is_empty());

    scene.media.tell("pause");
    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    scene.media.tell("pause");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    wait_for_state(&player, "Playing");

    player.touch("Paused");
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Paused");
}

#[test]
fn orders_that_overtake_a_slow_player_end_as_the_last_one_says() {
    let scene = Scene::new();
    let slow = Manners {
        delay: Duration::from_millis(100),
        ..Manners::default()
    };
    let player = scene.player("slow", "Playing", slow);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Playing");

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    thread::sleep(A_WHILE);
    scene.media.tell("resume");
    scene.media.tell("pause");
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Paused");
    scene.media.tell("resume");
    wait_for_state(&player, "Playing");
}

/// Players with every mix of habits that a working player may have.
fn all_kinds() -> impl Iterator<Item = Manners> {
    (0..24).map(|number| Manners {
        is_literal: number & 1 != 0,
        is_curt: number & 2 != 0,
        delay: Duration::from_millis(if number & 4 != 0 { 150 } else { 0 }),
        is_silent: number / 8 == 1,
        tells_late: number / 8 == 2,
        ..Manners::default()
    })
}

#[test]
fn every_kind_of_player_ends_as_the_last_order_says() {
    // Fast enough that the slow ones have not carried out one order when the next one comes.
    let gap = Duration::from_millis(60);
    let check = |orders: &[&str], end: &str| {
        let scene = Scene::new();
        let start = |(number, manners)| scene.player(&format!("p{number}"), "Playing", manners);
        let players: Vec<Player> = all_kinds().enumerate().map(start).collect();
        for order in orders {
            scene.media.tell(order);
            thread::sleep(gap);
        }
        // The silent ones are asked only after a second, twice at most.
        thread::sleep(2 * PATIENCE + A_WHILE);
        for (player, manners) in players.iter().zip(all_kinds()) {
            let calls = player.calls();
            assert_eq!(player.state(), end, "{orders:?} {calls:?} {manners:?}");
            let is_repeated = calls.windows(2).any(|two| two[0] == two[1]);
            assert!(!is_repeated, "{orders:?} {calls:?} {manners:?}");
        }
    };
    thread::scope(|scope| {
        scope.spawn(|| check(&["pause", "resume"], "Playing"));
        scope.spawn(|| check(&["pause", "resume", "pause"], "Paused"));
        scope.spawn(|| check(&["pause", "resume", "pause", "resume"], "Playing"));
    });
}

#[test]
fn a_player_that_does_not_tell_its_state_is_asked() {
    let scene = Scene::new();
    let silent = Manners {
        is_silent: true,
        ..Manners::default()
    };
    let untouched = scene.player("untouched", "Playing", silent);
    let stopped = scene.player("stopped", "Playing", silent);
    let stopped_later = scene.player("stopped-later", "Playing", silent);

    scene.media.tell("pause");
    for player in [&untouched, &stopped, &stopped_later] {
        wait_for_state(player, "Paused");
    }
    stopped.touch("Stopped");
    thread::sleep(PATIENCE);
    stopped_later.touch("Stopped");

    scene.media.tell("resume");
    wait_for_state(&untouched, "Playing");
    thread::sleep(A_WHILE);
    assert_eq!(stopped.calls(), ["Pause"]);
    assert_eq!(stopped_later.calls(), ["Pause"]);
}

#[test]
fn a_player_that_tells_its_state_while_it_is_asked_goes_on() {
    let scene = Scene::new();
    let tells_late = Manners {
        tells_late: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", tells_late);

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    scene.media.tell("resume");
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_tells_its_state_instead_of_answering_goes_on() {
    let tells_instead = Manners {
        tells_instead: true,
        ..Manners::default()
    };
    // In a longer conversation it was already asked once whether it paused.
    for conversation in [Duration::ZERO, PATIENCE] {
        let scene = Scene::new();
        let player = scene.player("one", "Playing", tells_instead);

        scene.media.tell("pause");
        wait_for_state(&player, "Paused");
        thread::sleep(conversation);
        scene.media.tell("resume");
        wait_for_state(&player, "Playing");
    }

    // Here it is asked before it has paused, and answers only for that moment.
    let scene = Scene::new();
    let is_slow = Manners {
        delay: Duration::from_millis(200),
        ..tells_instead
    };
    let player = scene.player("one", "Playing", is_slow);
    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    wait_for_state(&player, "Paused");
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_fails_once_to_tell_its_state_goes_on() {
    let scene = Scene::new();
    let stumbles = Manners {
        stumbles: true,
        delay: Duration::from_millis(200),
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", stumbles);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    wait_for_state(&player, "Paused");
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_was_asked_twice_can_still_be_stopped_in_silence() {
    let scene = Scene::new();
    let tells_late = Manners {
        tells_late: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", tells_late);

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    scene.media.tell("pause");
    thread::sleep(A_WHILE);
    player.touch("Stopped");
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.state(), "Stopped");
    assert_eq!(player.calls(), ["Pause"]);
}

#[test]
fn a_silent_player_that_the_person_plays_is_not_paused_again() {
    let scene = Scene::new();
    let silent = Manners {
        is_silent: true,
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", silent);

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    thread::sleep(PATIENCE);
    player.touch("Playing");
    scene.media.tell("pause");
    thread::sleep(A_WHILE);
    assert_eq!(player.calls(), ["Pause"]);

    // It is the person's now, even if they pause it again.
    player.touch("Paused");
    scene.media.tell("resume");
    thread::sleep(A_WHILE);
    assert_eq!(player.calls(), ["Pause"]);
}

#[test]
fn a_player_that_takes_too_long_to_say_that_it_plays_is_not_paused() {
    let scene = Scene::new();
    let ponders = Manners {
        ponders: Duration::from_millis(1500),
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", ponders);

    scene.media.tell("pause");
    thread::sleep(ponders.ponders + A_WHILE);
    assert!(player.calls().is_empty());
}

#[test]
fn the_program_that_stands_for_the_last_player_is_never_told_anything() {
    let scene = Scene::new();
    let playerctld = scene.good_player("playerctld");
    let player = scene.good_player("one");

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    thread::sleep(A_WHILE);
    assert!(playerctld.calls().is_empty());
}

#[test]
fn the_last_order_is_carried_out_before_the_end() {
    let scene = Scene::new();
    let player = scene.good_player("one");

    scene.media.tell("pause");
    wait_for_state(&player, "Paused");
    scene.media.tell("resume");
    assert!(scene.media.end() < Duration::from_secs(2));
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_has_yet_to_pause_goes_on_before_the_end() {
    let scene = Scene::new();
    let slow = Manners {
        is_literal: true,
        delay: Duration::from_millis(200),
        ..Manners::default()
    };
    let player = scene.player("slow", "Playing", slow);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    assert!(scene.media.end() < Duration::from_secs(2));
    wait_for_state(&player, "Paused");
    wait_for_state(&player, "Playing");
}

#[test]
fn a_player_that_hangs_delays_the_end_by_a_second_at_most() {
    let scene = Scene::new();
    let freezes = Manners {
        freeze: Duration::from_secs(4),
        ..Manners::default()
    };
    let player = scene.player("one", "Playing", freezes);

    scene.media.tell("pause");
    wait_for("call", || player.calls() == ["Pause"]);
    scene.media.tell("resume");
    assert!(scene.media.end() < Duration::from_millis(1500));
}

#[test]
fn a_bus_that_is_missing_or_restarts_is_found_again() {
    let session = Session::new();
    let media = session.start_media();
    media.tell("pause");
    thread::sleep(A_WHILE);

    let bus = session.start_bus();
    let player = Player::start(&session.bus_address(), "one", "Playing", Manners::default());
    media.tell("pause");
    wait_for_state(&player, "Paused");
    drop(player);
    drop(bus);
    std::fs::remove_file(session.path("bus")).unwrap();
    thread::sleep(A_WHILE);

    let _bus = session.start_bus();
    let player = Player::start(&session.bus_address(), "one", "Playing", Manners::default());
    media.tell("pause");
    wait_for_state(&player, "Paused");
}
