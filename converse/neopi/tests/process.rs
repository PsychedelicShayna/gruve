//! What needs a real process, with a small script in place of NeoPi.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gruve_neopi::{Conversation, Launch, NeoPi};
use tokio::time::timeout;

fn launch(scene: &str, conversation: Option<Conversation>) -> Launch {
    Launch {
        program: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stand-in.sh"),
        model: Some(scene.to_owned()),
        thinking: "low".to_owned(),
        instructions: "Direct.".to_owned(),
        working_folder: PathBuf::from("/"),
        conversation,
    }
}

async fn last_words(launch: &Launch) -> String {
    let mut neopi = NeoPi::launch(launch).unwrap();
    let why = neopi.next_frame().await.unwrap_err().to_string();
    // Asking again gives the same answer.
    assert_eq!(neopi.next_frame().await.unwrap_err().to_string(), why);
    why
}

#[tokio::test]
async fn a_conversation_held_by_another_process_is_named() {
    let why = last_words(&launch("locked", None)).await;
    assert_eq!(why, "another NeoPi, process 4242, holds this conversation");

    let why = last_words(&launch("held", None)).await;
    assert_eq!(why, "another NeoPi holds this conversation");
}

#[tokio::test]
async fn an_end_without_last_words_is_still_named() {
    assert_eq!(
        last_words(&launch("silent", None)).await,
        "the output ended"
    );
}

#[tokio::test]
async fn a_broken_output_stays_broken() {
    let mut neopi = NeoPi::launch(&launch("broken", None)).unwrap();
    assert_eq!(neopi.next_frame().await.unwrap()["type"], "ready");

    // The process goes on, so its last words never come. Somebody who gives up again and again
    // still learns the reason in the end.
    let mut times_given_up = 0;
    let why = loop {
        match timeout(Duration::from_millis(300), neopi.next_frame()).await {
            Ok(frame) => break format!("{:#}", frame.unwrap_err()),
            Err(_) => times_given_up += 1,
        }
        assert!(times_given_up < 10, "it waits anew each time");
    };
    assert!(times_given_up > 0);
    assert!(why.contains("a chunk without a name"), "{why}");
}

#[tokio::test]
async fn it_is_gone_when_it_has_ended() {
    let mut neopi = NeoPi::launch(&launch("patient", None)).unwrap();
    let ready = neopi.next_frame().await.unwrap();
    let process = Path::new("/proc").join(ready["pid"].to_string());
    assert!(process.exists());

    neopi.end().await.unwrap();
    assert!(!process.exists());
}

#[tokio::test]
async fn complaints_do_not_stop_it() {
    let mut neopi = NeoPi::launch(&launch("talkative", None)).unwrap();
    let frame = timeout(Duration::from_secs(20), neopi.next_frame()).await;
    assert_eq!(frame.unwrap().unwrap()["type"], "ready");
}

#[tokio::test]
async fn it_has_only_our_tools_and_does_not_outlive_us() {
    let arguments = last_words(&launch("arguments", None)).await;
    for needed in [
        "--exit-with-parent",
        "--no-extensions",
        "number-one.js",
        "--no-session",
        "--approval-mode yolo",
    ] {
        assert!(arguments.contains(needed), "{needed}: {arguments}");
    }
}

#[tokio::test]
async fn it_gets_settings_of_its_own() {
    assert_eq!(
        last_words(&launch("settings", None)).await,
        "PI_AUTO_QA=0\nretry:\n  maxRetries: 2\nmemory:\n  backend: 'off'\nautolearn:\n  \
         enabled: false\nspeechgen:\n  enabled: false\ndev:\n  autoqa: false\ntools:\n  xdev: false\nbash:\n  enabled: true\n  autoBackground:\n    enabled: false"
    );
}

#[tokio::test]
async fn it_goes_on_with_the_noted_conversation() {
    let folder = tempfile::tempdir().unwrap();
    let conversation = Conversation::in_folder(folder.path().join("session")).unwrap();
    let launch = launch("arguments", Some(conversation.clone()));

    let arguments = last_words(&launch).await;
    assert!(arguments.contains("--new-session"), "{arguments}");

    let file = folder.path().join("first.jsonl");
    std::fs::write(
        folder.path().join("session/current"),
        file.to_str().unwrap(),
    )
    .unwrap();
    let arguments = last_words(&launch).await;
    assert!(
        arguments.contains("--new-session"),
        "the noted file is gone: {arguments}"
    );

    std::fs::write(&file, "").unwrap();
    let arguments = last_words(&launch).await;
    assert!(
        arguments.contains(&format!("--session {}", file.display())),
        "{arguments}"
    );
}

#[test]
fn a_note_that_cannot_be_read_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let conversation = Conversation::in_folder(folder.path()).unwrap();
    let note = folder.path().join("current");
    std::fs::write(&note, [0xff]).unwrap();

    let why = NeoPi::launch(&launch("arguments", Some(conversation))).err();
    assert_eq!(
        why.unwrap().to_string(),
        format!("reading {}", note.display())
    );
}

#[test]
fn a_relative_folder_means_one_place() {
    let conversation = Conversation::in_folder("target/relative-session").unwrap();
    let launch = format!("{conversation:?}");
    assert!(launch.contains(env!("CARGO_MANIFEST_DIR")), "{launch}");
}

#[tokio::test]
async fn a_missing_program_is_an_error() {
    let launch = Launch {
        program: PathBuf::from("/nowhere/npi"),
        ..launch("", None)
    };
    let why = NeoPi::launch(&launch).err().unwrap().to_string();
    assert_eq!(why, "starting /nowhere/npi");
}

#[tokio::test]
async fn a_missing_folder_is_not_blamed_on_the_program() {
    let launch = Launch {
        working_folder: PathBuf::from("/nowhere"),
        ..launch("", None)
    };
    let why = NeoPi::launch(&launch).err().unwrap().to_string();
    assert_eq!(why, "there is no folder /nowhere");
}
