//! Telling whether the computer plays sound, on a PipeWire that leads nowhere.

mod private_session;

use std::fs;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::Duration;

use private_session::{Program, Running, Session, wait_for};

const PLAYING: &str = "PcAudio { playing: true }";
const SILENT: &str = "PcAudio { playing: false }";
/// Longer than the gap between two songs that does not count as silence.
const A_WHILE: Duration = Duration::from_millis(900);

/// Starts a program that plays a long file, with these properties for its stream.
fn play(session: &Session, properties: &str) -> Running {
    let file = session.path("sound.raw");
    fs::write(&file, vec![0; 48_000 * 2 * 30]).unwrap();
    let mut command = session.command("pw-cat");
    command
        .args(["--playback", "--raw", "--rate=48000", "--channels=1"])
        .args(["--format=s16", "--properties", properties])
        .arg(file);
    session.start(command)
}

#[track_caller]
fn expect(media: &Program, event: &str) {
    let heard = media.events.recv_timeout(Duration::from_secs(10));
    assert_eq!(heard.as_deref(), Ok(event));
}

#[track_caller]
fn expect_nothing(media: &Program) {
    let heard = media.events.recv_timeout(A_WHILE);
    assert_eq!(heard, Err(RecvTimeoutError::Timeout));
}

/// Whether PipeWire runs a stream of this name right now.
fn is_running(session: &Session, name: &str) -> bool {
    let output = session.command("pw-cli").args(["info", "all"]).output();
    let objects = String::from_utf8(output.unwrap().stdout).unwrap();
    objects.split("\tid: ").any(|object| {
        object.contains(&format!("node.name = \"{name}\"")) && object.contains("\"running\"")
    })
}

#[test]
fn another_program_counts_until_it_has_been_quiet_for_a_while() {
    let session = Session::new();
    let _pipewire = session.start_pipewire();
    let media = session.start_media();
    expect(&media, SILENT);

    let first = play(&session, "{ node.name = first }");
    expect(&media, PLAYING);
    let second = play(&session, "{ node.name = second }");
    wait_for("second", || is_running(&session, "second"));
    drop(first);
    expect_nothing(&media);

    drop(second);
    thread::sleep(Duration::from_millis(100));
    let next_song = play(&session, "{ node.name = third }");
    expect_nothing(&media);
    drop(next_song);
    expect(&media, SILENT);
}

/// Keep a single player running across changes in its audio.
fn browser(session: &Session, name: &str) -> (Running, Arc<AtomicBool>) {
    let mut command = session.command("pw-cat");
    command.args([
        "--playback",
        "--raw",
        "--rate=48000",
        "--channels=2",
        "--format=f32",
        "--latency=25ms",
        "--properties",
        &format!("{{ node.name = {name} }}"),
        "-",
    ]);
    let mut player = session.start(command);
    let mut stdin = player.0.stdin.take().unwrap();
    let audible = Arc::new(AtomicBool::new(true));
    let on = audible.clone();
    thread::spawn(move || {
        // A mono downmix could turn these samples into silence.
        let stereo = [0.125f32.to_le_bytes(), (-0.125f32).to_le_bytes()]
            .concat()
            .repeat(480);
        let zeros = vec![0; stereo.len()];
        while stdin
            .write_all(if on.load(Ordering::Acquire) {
                &stereo
            } else {
                &zeros
            })
            .is_ok()
        {}
    });
    (player, audible)
}

#[test]
fn a_browser_can_play_silence_while_another_player_is_still_audible() {
    let session = Session::new();
    let _pipewire = session.start_pipewire();
    let media = session.media_with_args(&["--check-silence"]);
    expect(&media, SILENT);
    let (_video, audible) = browser(&session, "paused-video");
    expect(&media, PLAYING);
    expect_nothing(&media);
    audible.store(false, Ordering::Release);
    expect(&media, SILENT);
    assert!(is_running(&session, "paused-video"));

    let (stereo, _) = browser(&session, "other-player");
    expect(&media, PLAYING);
    expect_nothing(&media);
    drop(stereo);
    expect(&media, SILENT);
    assert!(is_running(&session, "paused-video"));
    audible.store(true, Ordering::Release);
    expect(&media, PLAYING);
    expect_nothing(&media);
}

#[test]
fn a_stream_that_is_not_run_does_not_count() {
    let session = Session::new();
    let _pipewire = session.start_pipewire();
    let media = session.start_media();
    expect(&media, SILENT);

    let _waiting = play(&session, "{ node.name = waiting node.autoconnect = false }");
    expect_nothing(&media);
}

#[test]
fn gruves_own_stream_does_not_count_even_through_an_equalizer() {
    let session = Session::new();
    let _pipewire = session.start_pipewire();
    let media = session.start_media();
    expect(&media, SILENT);

    let own = play(&session, "{ node.name = gruve-sound }");
    wait_for("own stream", || is_running(&session, "gruve-sound"));
    expect_nothing(&media);
    drop(own);

    let mut command = session.command("pw-loopback");
    command
        .arg("--capture-props={ node.name = equalizer media.class = Audio/Sink }")
        .arg("--playback-props={ node.name = equalized }");
    let _equalizer = session.start(command);
    let _own = play(
        &session,
        "{ node.name = gruve-sound target.object = equalizer }",
    );
    wait_for("equalizer", || is_running(&session, "equalized"));
    expect_nothing(&media);
}

#[test]
fn a_pipewire_that_is_missing_or_restarts_is_found_again() {
    let session = Session::new();
    let media = session.start_media();
    // Something else may play the sound here, so it does not claim that there is none.
    expect_nothing(&media);

    let pipewire = session.start_pipewire();
    expect(&media, SILENT);
    let _player = play(&session, "{ node.name = first }");
    expect(&media, PLAYING);
    drop(pipewire);
    expect(&media, SILENT);

    let _pipewire = session.start_pipewire();
    let _player = play(&session, "{ node.name = second }");
    expect(&media, PLAYING);
}
