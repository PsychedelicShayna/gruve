//! The voice against engines written in shell, over the real protocol.

use super::*;

/// Answers each line with one sample made of the line's first four letters, and ends on the word "die".
const ENGINE: &str = r#"echo READY; while read -r line; do
    [ "$line" = die ] && exit 1
    printf '\004\000\000\000%.4s\000\000\000\000' "$line"
done"#;

/// Begins like that, up to the end of the warm-up, and goes on with something else.
fn warm(then: &str) -> String {
    format!(r"echo READY; read -r hello; printf '\000\000\000\000'; {then}")
}

fn start(script: &str) -> (Voice, Arc<Ear>, Arc<Hub>) {
    let hub = Arc::new(Hub::open(None).unwrap());
    let voice = Voice::start(hub.clone(), vec!["sh".into(), "-c".into(), script.into()]);
    let ear = Arc::new(Ear::default());
    voice.stand_by(&ear);
    (voice, ear, hub)
}

fn sentence(text: &str) -> Sentence {
    Sentence { line: "l".into(), from: 0, to: text.len(), text: text.into() }
}

async fn next(ear: &Ear) -> Sound {
    timeout(Duration::from_secs(10), ear.next()).await.expect("nothing was heard")
}

/// Lets one sample be played. What has not been heard yet would be said again elsewhere.
async fn play() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}

/// Expects a whole sentence from the engine above.
async fn hear(ear: &Ear, text: &str) {
    assert_eq!(next(ear).await, Sound::Begins(sentence(text)));
    assert_eq!(next(ear).await, Sound::Samples(text.as_bytes()[..4].to_vec().into()));
    assert_eq!(next(ear).await, Sound::Ends);
}

#[tokio::test]
async fn sentences_are_heard_in_order_and_the_warm_up_is_not() {
    let (voice, ear, _hub) = start(ENGINE);
    voice.say(sentence("First one."));
    voice.say(sentence("Second one."));
    assert_eq!(next(&ear).await, Sound::Comes);
    hear(&ear, "First one.").await;
    hear(&ear, "Second one.").await;
    assert_eq!(next(&ear).await, Sound::Silent);
}

#[tokio::test]
async fn hushing_drops_the_rest_of_what_was_said() {
    let slow = r#"while read -r line; do
        printf '\004\000\000\000%.4s' "$line"; sleep 0.3; printf '\004\000\000\000late\000\000\000\000'; done"#;
    let (voice, ear, _hub) = start(&warm(slow));
    voice.say(sentence("First one."));
    voice.say(sentence("Never said."));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("First one.")));
    assert_eq!(next(&ear).await, Sound::Samples((&b"Firs"[..]).into()));
    voice.hush();
    voice.say(sentence("New words."));
    assert_eq!(next(&ear).await, Sound::Hush);
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("New words.")));
    assert_eq!(next(&ear).await, Sound::Samples((&b"New "[..]).into()));
}

#[tokio::test]
async fn silence_does_not_wait_behind_sound_that_nobody_took() {
    // A long answer in frames of 64 KiB, and a viewport that takes none of it.
    let long = r"while read -r line; do i=0; while [ $i -lt 100 ]; do
        printf '\000\000\001\000'; head -c 65536 /dev/zero; i=$((i+1)); done; printf '\000\000\000\000'; done";
    let (voice, ear, _hub) = start(&warm(long));
    voice.say(sentence("Very long."));
    tokio::time::sleep(Duration::from_millis(300)).await;
    voice.hush();
    assert_eq!(next(&ear).await, Sound::Hush);
    voice.say(sentence("Short."));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("Short.")));
    // It only got as much as may wait, and it gets the rest once it takes some.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut frames = 0;
    while next(&ear).await != Sound::Ends {
        frames += 1;
    }
    assert_eq!(frames, 100);
}

#[tokio::test]
async fn the_voice_moves_to_another_viewport_when_it_is_used_and_not_in_the_middle_of_words() {
    let (voice, one, _hub) = start(ENGINE);
    let two = Arc::new(Ear::default());
    voice.stand_by(&two);
    voice.say(sentence("Over here."));
    // Someone looks at the other one meanwhile.
    voice.listen(&two, false);
    assert_eq!(next(&one).await, Sound::Comes);
    hear(&one, "Over here.").await;
    assert_eq!(next(&one).await, Sound::Silent);
    play().await;
    voice.listen(&two, true);
    assert_eq!(next(&one).await, Sound::Hush);
    voice.say(sentence("Now here."));
    assert_eq!(next(&two).await, Sound::Comes);
    hear(&two, "Now here.").await;
    assert_eq!(next(&two).await, Sound::Silent);
    drop(two);
    voice.say(sentence("Back again."));
    assert_eq!(next(&one).await, Sound::Comes);
    hear(&one, "Back again.").await;
}

#[tokio::test]
async fn an_engine_that_dies_is_reported_and_started_again() {
    let (voice, ear, hub) = start(ENGINE);
    let mut viewport = hub.watch().1;
    voice.say(sentence("die"));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("die")));
    assert_eq!(next(&ear).await, Sound::Ends);
    assert_eq!(next(&ear).await, Sound::Silent);
    assert!(viewport.recv().await.unwrap().contains("The voice stopped"));
    voice.say(sentence("Hello again."));
    assert_eq!(next(&ear).await, Sound::Comes);
    hear(&ear, "Hello again.").await;
}

#[tokio::test]
async fn an_engine_that_hangs_or_talks_nonsense_is_replaced() {
    let cases = [
        (warm("exec sleep 60"), "did not answer any more"),
        (warm(r"read -r line; printf '\004\000\000\000ab'; exec sleep 60"), "did not answer any more"),
        (warm(r"read -r line; printf '\003\000\000\000abc'; exec sleep 60"), "a frame of 3 bytes"),
        ("exec sleep 60".into(), "it took too long"),
        ("echo hi".into(), "did not say that it is ready"),
        ("exit 3".into(), "did not say that it is ready"),
    ];
    let tries = cases.map(|(script, problem)| {
        tokio::spawn(async move {
            let (voice, ear, hub) = start(&script);
            let mut viewport = hub.watch().1;
            // Longer than what fits into a pipe, so that writing hangs as well.
            voice.say(sentence(&"long ".repeat(50_000)));
            let told = timeout(Duration::from_secs(6), viewport.recv()).await.expect(problem).unwrap();
            assert!(told.contains(problem), "{told}");
            // Everything that was announced has an end.
            while next(&ear).await != Sound::Silent {}
            // Being told to be silent never takes long, whatever the engine does.
            voice.say(sentence("More."));
            voice.hush();
            while timeout(Duration::from_millis(100), ear.next()).await.expect("silence") != Sound::Hush {}
        })
    });
    for tried in tries {
        tried.await.unwrap();
    }
}

#[tokio::test]
async fn new_words_get_a_new_engine_if_the_old_one_hangs_in_words_nobody_wants() {
    let flag = std::env::temp_dir().join(format!("gruve-canvas-hung-{}", std::process::id()));
    let _ = std::fs::remove_file(&flag);
    // The first engine hangs in its first sentence, the second one works.
    let script =
        format!("if [ -e {0} ]; then {ENGINE}; else touch {0}; {1}; fi", flag.display(), warm("exec sleep 60"));
    let (voice, ear, hub) = start(&script);
    let mut viewport = hub.watch().1;
    voice.say(sentence("Never heard."));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("Never heard.")));
    voice.hush();
    voice.say(sentence("New words."));
    assert_eq!(next(&ear).await, Sound::Hush);
    assert_eq!(next(&ear).await, Sound::Comes);
    hear(&ear, "New words.").await;
    assert!(viewport.try_recv().is_err());
    std::fs::remove_file(flag).unwrap();
}

#[tokio::test]
async fn an_engine_that_never_comes_to_an_end_keeps_nobody_waiting() {
    let endless = r"while :; do printf '\004\000\000\000abcd'; sleep 0.05; done";
    let flag = std::env::temp_dir().join(format!("gruve-canvas-endless-{}", std::process::id()));
    let _ = std::fs::remove_file(&flag);
    let script = format!("if [ -e {0} ]; then {ENGINE}; else touch {0}; {1}; fi", flag.display(), warm(endless));
    let (voice, ear, _hub) = start(&script);
    voice.say(sentence("Never ends."));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("Never ends.")));
    next(&ear).await;
    voice.hush();
    voice.say(sentence("New words."));
    while next(&ear).await != Sound::Hush {}
    assert_eq!(next(&ear).await, Sound::Comes);
    hear(&ear, "New words.").await;
    std::fs::remove_file(flag).unwrap();

    // Also if somebody still wants to hear it, or if it is only the warm-up.
    for script in [warm(endless), format!("echo READY; {endless}")] {
        let (voice, ear, hub) = start(&script);
        let mut viewport = hub.watch().1;
        voice.say(sentence("Never ends."));
        let told = timeout(Duration::from_secs(6), viewport.recv()).await.unwrap().unwrap();
        assert!(told.contains("did not come to an end"), "{told}");
        while next(&ear).await != Sound::Silent {}
    }
}

#[tokio::test]
async fn another_viewport_goes_on_in_the_middle_of_a_sentence() {
    let slow = r#"while read -r line; do
        printf '\004\000\000\000%.4s' "$line"; sleep 0.4; printf '\004\000\000\000rest\000\000\000\000'; done"#;
    for leaves in [true, false] {
        let (voice, one, _hub) = start(&warm(slow));
        let two = Arc::new(Ear::default());
        voice.stand_by(&two);
        voice.say(sentence("Over here."));
        assert_eq!(next(&one).await, Sound::Comes);
        assert_eq!(next(&one).await, Sound::Begins(sentence("Over here.")));
        assert_eq!(next(&one).await, Sound::Samples((&b"Over"[..]).into()));
        play().await;
        // Whoever waits for an answer gets it, wherever the voice goes.
        voice.answer(&one, true);
        if leaves {
            voice.leave(&one);
        } else {
            voice.listen(&two, true);
        }
        assert_eq!(next(&two).await, Sound::Comes);
        assert_eq!(next(&two).await, Sound::Begins(sentence("Over here.")));
        assert_eq!(next(&two).await, Sound::Samples((&b"rest"[..]).into()));
        assert_eq!(next(&two).await, Sound::Ends);
        assert_eq!(next(&two).await, Sound::Silent);
        assert_eq!(next(&one).await, Sound::Answer { goes_on: true });
    }
}

#[tokio::test]
async fn a_failure_from_before_does_not_end_what_is_new() {
    let flag = std::env::temp_dir().join(format!("gruve-canvas-late-{}", std::process::id()));
    let _ = std::fs::remove_file(&flag);
    let dies = warm("read -r line; sleep 0.2; exit 1");
    let script = format!("if [ -e {0} ]; then {ENGINE}; else touch {0}; {dies}; fi", flag.display());
    let (voice, ear, _hub) = start(&script);
    voice.say(sentence("Old."));
    assert_eq!(next(&ear).await, Sound::Comes);
    assert_eq!(next(&ear).await, Sound::Begins(sentence("Old.")));
    // This thread does not let the speaker run, so that it finds both at once.
    std::thread::sleep(Duration::from_millis(400));
    voice.hush();
    voice.say(sentence("New round."));
    assert_eq!(next(&ear).await, Sound::Hush);
    assert_eq!(next(&ear).await, Sound::Comes);
    hear(&ear, "New round.").await;
    std::fs::remove_file(flag).unwrap();
}
