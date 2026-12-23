//! The voice against engines written in shell, over the real protocol.

use super::*;

/// Answers each line with one sample made of the line's first four letters, and ends on the word "die".
const ENGINE: &str = r#"echo READY; while read -r line; do
    [ "$line" = die ] && exit 1
    printf '\004\000\000\000%.4s\000\000\000\000' "$line"
done"#;

fn start(script: &str) -> (Voice, UnboundedSender<Sound>, UnboundedReceiver<Sound>, Arc<Hub>) {
    let hub = Arc::new(Hub::open(None).unwrap());
    let voice = Voice::start(hub.clone(), vec!["sh".into(), "-c".into(), script.into()]);
    let (ear, heard) = mpsc::unbounded_channel();
    voice.listen(&ear);
    (voice, ear, heard, hub)
}

fn sentence(text: &str) -> Sentence {
    Sentence { line: "l".into(), from: 0, to: text.len(), text: text.into() }
}

async fn next(heard: &mut UnboundedReceiver<Sound>) -> Sound {
    tokio::time::timeout(Duration::from_secs(10), heard.recv()).await.expect("nothing was heard").unwrap()
}

#[tokio::test]
async fn sentences_are_heard_in_order_and_the_warm_up_is_not() {
    let (voice, _ear, mut heard, _hub) = start(ENGINE);
    for text in ["First one.", "Second one."] {
        voice.say(sentence(text));
    }
    for text in ["First one.", "Second one."] {
        assert_eq!(next(&mut heard).await, Sound::Begins(sentence(text)));
        assert_eq!(next(&mut heard).await, Sound::Samples(text.as_bytes()[..4].into()));
        assert_eq!(next(&mut heard).await, Sound::Ends);
    }
}

#[tokio::test]
async fn hushing_drops_the_rest_of_what_was_said() {
    // After its warm-up, this one takes a moment for the second half of every sentence.
    let slow = r#"echo READY; read -r hello; printf '\000\000\000\000'
        while read -r line; do printf '\004\000\000\000%.4s' "$line"; sleep 0.3; printf '\004\000\000\000late\000\000\000\000'; done"#;
    let (voice, _ear, mut heard, _hub) = start(slow);
    voice.say(sentence("First one."));
    voice.say(sentence("Never said."));
    assert_eq!(next(&mut heard).await, Sound::Begins(sentence("First one.")));
    assert_eq!(next(&mut heard).await, Sound::Samples(b"Firs".into()));
    voice.hush();
    voice.say(sentence("New words."));
    assert_eq!(next(&mut heard).await, Sound::Hush);
    assert_eq!(next(&mut heard).await, Sound::Begins(sentence("New words.")));
    assert_eq!(next(&mut heard).await, Sound::Samples(b"New ".into()));
}

#[tokio::test]
async fn only_the_viewport_in_use_hears_the_voice() {
    let (voice, first, mut one, _hub) = start(ENGINE);
    let (second, mut two) = mpsc::unbounded_channel();
    voice.listen(&second);
    assert_eq!(next(&mut one).await, Sound::Hush);
    voice.say(sentence("Over here."));
    assert_eq!(next(&mut two).await, Sound::Begins(sentence("Over here.")));
    while next(&mut two).await != Sound::Ends {}
    drop(two);
    voice.say(sentence("Back again."));
    assert_eq!(next(&mut one).await, Sound::Begins(sentence("Back again.")));
    drop(first);
}

#[tokio::test]
async fn an_engine_that_dies_is_reported_and_started_again() {
    let (voice, _ear, mut heard, hub) = start(ENGINE);
    let mut viewport = hub.watch().1;
    voice.say(sentence("die"));
    assert_eq!(next(&mut heard).await, Sound::Begins(sentence("die")));
    assert_eq!(next(&mut heard).await, Sound::Ends);
    assert!(viewport.recv().await.unwrap().contains("The voice stopped"));
    voice.say(sentence("Hello again."));
    assert_eq!(next(&mut heard).await, Sound::Begins(sentence("Hello again.")));
}

#[tokio::test]
async fn an_engine_that_is_missing_or_speaks_something_else_is_a_problem_not_a_crash() {
    for (script, problem) in [("echo hi", "did not say that it is ready"), ("exit 3", "did not say that it is ready")] {
        let hub = Arc::new(Hub::open(None).unwrap());
        let mut viewport = hub.watch().1;
        let _voice = Voice::start(hub, vec!["sh".into(), "-c".into(), script.into()]);
        assert!(viewport.recv().await.unwrap().contains(problem));
    }
}
