//! Runs the whole listener on a known recording, with stand-ins for the microphone and for
//! Parakeet. The speech detector is the real one.

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    thread::JoinHandle,
};

use anyhow::anyhow;
use gruve_events::Envelope;

use super::*;

const PIECE: usize = 512;

struct Lines(Sender<Envelope>);

impl Write for Lines {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let sent = self.0.send(serde_json::from_slice(line)?);
        sent.map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Running {
    events: Receiver<Envelope>,
    signals: SignalsState,
    sender: Sender<Input>,
    current: CurrentRecording,
    listener: JoinHandle<Result<()>>,
}

/// Starts a listener on `open_source`. It ends with the source unless `controlled`.
fn listen(
    controlled: bool,
    open_source: impl FnMut(&SignalsState) -> Result<Source> + Send + 'static,
    recognise: impl FnMut(&[i16]) -> Result<String> + Send + 'static,
) -> Running {
    let (lines, events) = mpsc::channel();
    let (publisher, writing) = Publisher::start(Lines(lines), || false).unwrap();
    let (recogniser, recognising) = recogniser::start(Arc::clone(&publisher), recognise).unwrap();
    let signals = SignalsState::default();
    let stop = signals.clone();
    let (parts, started) = mpsc::channel();
    let listener = thread::spawn(move || {
        let mut listener = Listener::new(
            "stand-in".into(),
            Box::new(open_source),
            stop,
            SpeechDetector::load_from(&detector_folder()).unwrap(),
            recogniser,
            publisher,
        );
        parts
            .send((listener.sender.clone(), Arc::clone(&listener.current)))
            .unwrap();
        if !controlled {
            listener.open_microphone().unwrap();
        }
        let result = listener.run(!controlled);
        drop(listener);
        recognising.join().unwrap();
        result.and(writing.finish())
    });
    let (sender, current) = started.recv().unwrap();
    Running {
        events,
        signals,
        sender,
        current,
        listener,
    }
}

fn detector_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/firered-vad/models")
}

fn known_recording() -> Vec<i16> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/known/jfk.wav");
    let samples = hound::WavReader::open(path).unwrap().into_samples();
    samples.map(|sample| sample.unwrap()).collect()
}

fn pieces(pcm: &[i16]) -> Vec<Chunk> {
    let piece = |pcm: &[i16]| Chunk {
        pcm: pcm.to_vec(),
        muted: false,
    };
    pcm.chunks(PIECE).map(piece).collect()
}

/// Every `speech.end`, as segment, start and end.
fn ends(events: &[Envelope]) -> Vec<(u64, u64, u64)> {
    let end = |envelope: &Envelope| match envelope.event {
        Event::SpeechEnd { seg, from, to } => Some((seg.0, from, to)),
        _ => None,
    };
    events.iter().filter_map(end).collect()
}

#[test]
fn publishes_speech_and_its_text() {
    let mut answers = vec![
        Err(anyhow!("broken")),
        Ok(String::new()),
        Ok("words".into()),
    ];
    let running = listen(
        false,
        |_| Ok(Box::new(pieces(&known_recording()).into_iter())),
        move |_| answers.pop().unwrap(),
    );
    running.listener.join().unwrap().unwrap();
    let events: Vec<Envelope> = running.events.iter().collect();

    assert!(matches!(events[0].event, Event::MicUp { .. }));
    let ends = ends(&events);
    assert_eq!(ends.len(), 3, "{ends:?}");
    let of = |number: u64| {
        events
            .iter()
            .find(|envelope| envelope.seq == number)
            .unwrap()
    };
    let mut texts = Vec::new();
    let mut last_level = None;
    for envelope in &events {
        let cause = envelope.cause.map(|number| &of(number).event);
        match &envelope.event {
            Event::SpeechStart { seg, sample } => {
                assert_eq!(*sample, ends[seg.0 as usize - 1].1);
                last_level = None;
            }
            Event::SpeechLevel { sample, prob, .. } => {
                if let Some(last_level) = last_level {
                    assert_eq!(*sample, last_level + 1_600);
                }
                assert!((0.0..=1.0).contains(prob));
                assert!(matches!(cause, Some(Event::SpeechStart { .. })));
                last_level = Some(*sample);
            }
            Event::SpeechEnd { to, .. } => {
                assert!(*to <= envelope.audio);
                assert!(matches!(cause, Some(Event::SpeechStart { .. })));
            }
            Event::TextSegment {
                seg, text, last, ..
            } => {
                assert!(last);
                assert!(matches!(cause, Some(Event::SpeechEnd { seg: ended, .. }) if ended == seg));
                texts.push((seg.0, text.as_str()));
            }
            Event::TextFailed { seg, problem } => {
                assert_eq!(*problem, Problem::Recognition);
                texts.push((seg.0, "failed"));
            }
            _ => {}
        }
    }
    assert_eq!(texts, [(1, "words"), (2, ""), (3, "failed")]);
}

#[test]
fn listening_goes_on_while_text_is_awaited() {
    let (recognised, wait) = mpsc::channel();
    let running = listen(
        false,
        |_| Ok(Box::new(pieces(&known_recording()).into_iter())),
        move |_| Ok(wait.recv()?),
    );
    let mut events = Vec::new();
    while ends(&events).len() < 3 {
        events.push(
            running
                .events
                .recv_timeout(Duration::from_secs(20))
                .unwrap(),
        );
    }
    let is_text = |envelope: &Envelope| matches!(envelope.event, Event::TextSegment { .. });
    assert!(!events.iter().any(is_text));
    for _ in 0..3 {
        recognised.send("words".to_string()).unwrap();
    }
    running.listener.join().unwrap().unwrap();
    assert_eq!(running.events.iter().filter(is_text).count(), 3);
}

#[test]
fn speech_that_a_stuck_recogniser_cannot_take_fails_and_listening_goes_on() {
    let (let_go, wait) = mpsc::channel::<()>();
    let running = listen(
        false,
        |_| Ok(Box::new(pieces(&known_recording().repeat(12)).into_iter())),
        move |_| {
            let _ = wait.recv();
            Ok("words".into())
        },
    );
    let mut events = Vec::new();
    // It ends with the source, but still waits for the texts.
    let is_down = |envelope: &Envelope| matches!(envelope.event, Event::MicDown { .. });
    while !events.last().is_some_and(is_down) {
        let next = running.events.recv_timeout(Duration::from_secs(20));
        events.push(next.unwrap());
    }
    let failed: Vec<&Envelope> = events
        .iter()
        .filter(|envelope| matches!(envelope.event, Event::TextFailed { .. }))
        .collect();
    // One is with the recogniser and 16 wait.
    let ends = ends(&events).len();
    assert!(ends > 17, "{ends}");
    assert_eq!(failed.len(), ends - 17);
    for envelope in failed {
        let is_cause = |other: &&Envelope| Some(other.seq) == envelope.cause;
        let cause = events.iter().find(is_cause).unwrap();
        assert!(matches!(cause.event, Event::SpeechEnd { .. }));
    }
    drop(let_go);
    running.listener.join().unwrap().unwrap();
    assert_eq!(running.events.iter().count(), 17);
}

#[test]
fn a_silent_line_counts_as_lost_until_audio_returns() {
    let (microphone, audio) = mpsc::channel();
    let mut audio = Some(audio);
    let (recognised, speech) = mpsc::channel();
    let running = listen(
        true,
        move |_| Ok(Box::new(audio.take().unwrap().into_iter())),
        move |pcm| {
            recognised.send(pcm.to_vec())?;
            Ok("words".into())
        },
    );
    let (opened, answer) = mpsc::channel();
    running
        .sender
        .send(Input::Turn(Switch::Open, opened))
        .unwrap();
    answer.recv().unwrap().unwrap();
    // It stops in the middle of the first sentence.
    let recording = known_recording();
    for piece in pieces(&recording[..16_000]) {
        microphone.send(piece).unwrap();
    }
    let mut events = Vec::new();
    let is_down = |envelope: &Envelope| matches!(envelope.event, Event::MicDown { .. });
    while !events.last().is_some_and(is_down) {
        events.push(running.events.recv_timeout(Duration::from_secs(5)).unwrap());
    }
    let first = ends(&events);
    assert_eq!(first.len(), 1, "speech stayed open");
    let (_, from, to) = first[0];
    assert_eq!(to, 16_000);
    assert_eq!(speech.recv().unwrap(), recording[from as usize..16_000]);
    assert_eq!(events.last().unwrap().audio, 16_000);

    for piece in pieces(&recording[16_000..48_000]) {
        microphone.send(piece).unwrap();
    }
    drop(microphone);
    let after: Vec<Envelope> =
        std::iter::from_fn(|| running.events.recv_timeout(Duration::from_secs(1)).ok()).collect();
    assert!(
        after
            .iter()
            .any(|envelope| matches!(envelope.event, Event::MicUp { .. }))
    );
    // Losing the recorder itself is reported at once.
    assert_eq!(after.iter().filter(|envelope| is_down(envelope)).count(), 1);
    assert!(ends(&after)[0].1 >= first[0].2);
    running.signals.stop();
    running.listener.join().unwrap().unwrap();
}

/// Gives one piece and hangs. When it is ended it hands over the piece it was filling.
fn stalling_recorder(signals: &SignalsState) -> Result<Source> {
    let signals = signals.clone();
    let last_piece = std::iter::once_with(move || {
        while !signals.should_stop() {
            thread::sleep(Duration::from_millis(10));
        }
        pieces(&[0; 100]).remove(0)
    });
    Ok(Box::new(pieces(&[0; PIECE]).into_iter().chain(last_piece)))
}

fn turn(running: &Running, switch: Switch) {
    let (done, answer) = mpsc::channel();
    running.sender.send(Input::Turn(switch, done)).unwrap();
    answer.recv().unwrap().unwrap();
}

fn next_event(running: &Running) -> Event {
    let next = running.events.recv_timeout(Duration::from_secs(5));
    next.unwrap().event
}

#[test]
fn opening_a_lost_microphone_starts_it_again() {
    let running = listen(true, stalling_recorder, |_| Ok("words".into()));
    for _ in 0..2 {
        turn(&running, Switch::Open);
        assert!(matches!(next_event(&running), Event::MicUp { .. }));
        assert!(matches!(next_event(&running), Event::MicDown { .. }));
    }
    running.signals.stop();
    running.listener.join().unwrap().unwrap();
}

#[test]
fn closing_a_lost_microphone_does_not_bring_it_back() {
    let running = listen(true, stalling_recorder, |_| Ok("words".into()));
    turn(&running, Switch::Open);
    assert!(matches!(next_event(&running), Event::MicUp { .. }));
    assert!(matches!(next_event(&running), Event::MicDown { .. }));
    turn(&running, Switch::Close);
    running.signals.stop();
    running.listener.join().unwrap().unwrap();
    assert_eq!(running.events.iter().count(), 0);
}

#[test]
fn a_stalled_recorder_is_ended_when_nobody_reads_the_events() {
    let (ended, recorder) = mpsc::channel::<()>();
    let mut ended = Some(ended);
    let open_source = move |signals: &SignalsState| {
        let ended = ended.take();
        let source = stalling_recorder(signals)?;
        // Dropped together with the recorder.
        Ok(Box::new(source.inspect(move |_| assert!(ended.is_some()))) as Source)
    };
    let running = listen(true, open_source, |_| Ok("words".into()));
    turn(&running, Switch::Open);
    drop(running.events);
    assert!(running.listener.join().unwrap().is_err());
    let after_the_end = recorder.recv_timeout(Duration::from_millis(100));
    assert_eq!(after_the_end, Err(RecvTimeoutError::Disconnected));
}

/// Asks again and again, which must not give the recorder more time.
fn a_recorder_that_cannot_be_ended_ends_the_listener(when: Switch) {
    let open_source = |_: &SignalsState| {
        let held_by_the_driver = std::iter::from_fn(|| {
            loop {
                thread::park();
            }
        });
        let first = pieces(&[0; PIECE]).into_iter();
        Ok(Box::new(first.chain(held_by_the_driver)) as Source)
    };
    let running = listen(true, open_source, |_| Ok("words".into()));
    turn(&running, Switch::Open);
    assert!(matches!(next_event(&running), Event::MicUp { .. }));
    assert!(matches!(next_event(&running), Event::MicDown { .. }));
    let started = Instant::now();
    while !running.listener.is_finished() {
        let _ = running.sender.send(Input::Turn(when, mpsc::channel().0));
        assert!(started.elapsed() < Duration::from_secs(12));
        thread::sleep(Duration::from_millis(500));
    }
    assert!(running.listener.join().unwrap().is_err());
}

#[test]
fn a_recorder_that_does_not_end_when_closed_ends_the_listener() {
    a_recorder_that_cannot_be_ended_ends_the_listener(Switch::Close);
}

#[test]
fn a_recorder_that_does_not_end_when_reopened_ends_the_listener() {
    a_recorder_that_cannot_be_ended_ends_the_listener(Switch::Open);
}

fn ask(socket: &Path, request: &str) -> (String, BufReader<UnixStream>) {
    let mut connection = UnixStream::connect(socket).unwrap();
    writeln!(connection, "{request}").unwrap();
    let mut answer = String::new();
    let mut connection = BufReader::new(connection);
    connection.read_line(&mut answer).unwrap();
    (answer.trim().to_owned(), connection)
}

fn read_samples(mut connection: BufReader<UnixStream>) -> Vec<i16> {
    let mut bytes = Vec::new();
    connection.read_to_end(&mut bytes).unwrap();
    let sample = |pair: &[u8; 2]| i16::from_le_bytes([pair[0], pair[1]]);
    bytes.as_chunks::<2>().0.iter().map(sample).collect()
}

#[test]
fn another_program_controls_the_microphone_and_reads_what_it_hears() {
    let folder = std::env::temp_dir().join(format!("gruve-listen-control-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("control.sock");
    // Like a recorder: it goes on in silence until it is stopped.
    let open_source = |signals: &SignalsState| {
        let signals = signals.clone();
        let silence = std::iter::repeat_with(|| Chunk {
            pcm: vec![0; PIECE],
            muted: false,
        });
        let pace = silence.inspect(|_| thread::sleep(Duration::from_millis(10)));
        let until_stopped = pace.take_while(move |_| !signals.should_stop());
        Ok(Box::new(pieces(&known_recording()).into_iter().chain(until_stopped)) as Source)
    };
    let running = listen(true, open_source, |_| Ok("words".into()));
    control::serve(
        &socket,
        running.sender.clone(),
        Arc::clone(&running.current),
        detector_folder(),
    )
    .unwrap();

    let closed = ask(&socket, r#"{"samples":{"from":0}}"#).0;
    assert_eq!(closed, r#"{"error":"the microphone is closed"}"#);
    assert!(
        ask(&socket, r#"{"microphone":"loud"}"#)
            .0
            .starts_with(r#"{"error":"#)
    );
    assert_eq!(ask(&socket, r#"{"microphone":"open"}"#).0, r#""done""#);
    let mut events = Vec::new();
    while ends(&events).is_empty() {
        events.push(
            running
                .events
                .recv_timeout(Duration::from_secs(20))
                .unwrap(),
        );
    }
    let (_, from, to) = ends(&events)[0];
    let request = format!(r#"{{"samples":{{"from":{from},"to":{to}}}}}"#);
    let (answer, segment) = ask(&socket, &request);
    assert_eq!(answer, format!(r#"{{"samples_from":{from}}}"#));
    assert_eq!(
        read_samples(segment),
        known_recording()[from as usize..to as usize]
    );

    let (_, stretch) = ask(&socket, &format!(r#"{{"samples":{{"from":{from}}}}}"#));
    let stretch = thread::spawn(|| read_samples(stretch));
    assert_eq!(ask(&socket, r#"{"microphone":"close"}"#).0, r#""done""#);
    events.extend(running.events.try_iter());
    let closed_at = events.last().unwrap().audio;
    let heard = stretch.join().unwrap();
    assert!(from + heard.len() as u64 >= closed_at);
    assert!(
        !events
            .iter()
            .any(|envelope| matches!(envelope.event, Event::MicDown { .. }))
    );

    // Positions go on, and nothing from before is left.
    ask(&socket, r#"{"microphone":"open"}"#);
    // The text of the last speech may still come first.
    let up = loop {
        let next = running.events.recv_timeout(Duration::from_secs(5)).unwrap();
        if matches!(next.event, Event::MicUp { .. }) {
            break next;
        }
    };
    assert!(up.audio > closed_at);
    assert!(ask(&socket, &request).0.contains("is gone"));

    running.signals.stop();
    running.listener.join().unwrap().unwrap();
    std::fs::remove_file(&socket).unwrap();
    std::fs::remove_dir(&folder).unwrap();
}

fn wait_until(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_reader_that_stops_reading_lets_go_of_the_recording() {
    let folder = std::env::temp_dir().join(format!("gruve-listen-stuck-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("control.sock");
    let recording = Arc::new(Recording::starting_at(0));
    // More than the socket holds.
    recording.push(&vec![0; 15 * 16_000]);
    let held = Arc::downgrade(&recording);
    let current: CurrentRecording = Arc::new(Mutex::new(Some(recording)));
    control::serve(
        &socket,
        mpsc::channel().0,
        Arc::clone(&current),
        PathBuf::new(),
    )
    .unwrap();
    let (_, _reader) = ask(&socket, r#"{"samples":{"from":0}}"#);
    let closed = current.lock().unwrap().take().unwrap();
    closed.end();
    drop(closed);
    wait_until(|| held.upgrade().is_none());
    std::fs::remove_file(&socket).unwrap();
    std::fs::remove_dir(&folder).unwrap();
}

#[test]
fn a_reader_that_leaves_lets_go_of_a_stalled_recording() {
    let folder = std::env::temp_dir().join(format!("gruve-listen-left-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("control.sock");
    let recording = Arc::new(Recording::starting_at(0));
    recording.push(&[7; PIECE]);
    let current: CurrentRecording = Arc::new(Mutex::new(Some(Arc::clone(&recording))));
    control::serve(&socket, mpsc::channel().0, current, PathBuf::new()).unwrap();
    let (_, mut reader) = ask(&socket, r#"{"samples":{"from":0}}"#);
    reader.read_exact(&mut [0; 2 * PIECE]).unwrap();
    // It waits through a silence of the recorder.
    thread::sleep(Duration::from_millis(1_500));
    recording.push(&[8; PIECE]);
    reader.read_exact(&mut [0; 2 * PIECE]).unwrap();
    assert_eq!(Arc::strong_count(&recording), 3);
    drop(reader);
    // The test and `current` still hold it.
    wait_until(|| Arc::strong_count(&recording) == 2);
    std::fs::remove_file(&socket).unwrap();
    std::fs::remove_dir(&folder).unwrap();
}

/// Sends the recording over a connection that is used again and again.
fn have_recognised(connection: &mut BufReader<UnixStream>, pcm: &[i16]) -> String {
    let request = format!(r#"{{"recognise":{{"samples":{}}}}}"#, pcm.len());
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    writeln!(connection.get_mut(), "{request}").unwrap();
    connection.get_mut().write_all(&bytes).unwrap();
    let mut answer = String::new();
    connection.read_line(&mut answer).unwrap();
    answer.trim().to_owned()
}

#[test]
fn another_program_has_recordings_recognised() {
    let folder = std::env::temp_dir().join(format!("gruve-listen-text-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("control.sock");
    let (recognised, heard) = mpsc::channel::<Vec<i16>>();
    let running = listen(true, stalling_recorder, move |pcm| {
        recognised.send(pcm.to_vec())?;
        match pcm {
            [i16::MIN, ..] => Err(anyhow!("broken")),
            pcm if pcm.iter().all(|sample| *sample == 0) => Ok(String::new()),
            _ => Ok("words".into()),
        }
    });
    control::serve(
        &socket,
        running.sender.clone(),
        Arc::clone(&running.current),
        detector_folder(),
    )
    .unwrap();
    let mut connection = BufReader::new(UnixStream::connect(&socket).unwrap());

    // The microphone is closed all the while.
    let sentence = known_recording();
    assert_eq!(
        have_recognised(&mut connection, &sentence),
        r#"{"text":"words"}"#
    );
    assert_eq!(heard.try_iter().collect::<Vec<_>>().concat(), sentence);
    assert_eq!(
        have_recognised(&mut connection, &[0; 16_000]),
        r#"{"text":""}"#
    );
    assert_eq!(
        have_recognised(&mut connection, &[i16::MIN; 16_000]),
        r#"{"error":"broken"}"#
    );
    heard.try_iter().for_each(drop);

    // A second is the least that the recogniser gets.
    have_recognised(&mut connection, &[5; 800]);
    assert_eq!(
        heard.recv().unwrap(),
        [vec![5; 800], vec![0; 15_200]].concat()
    );

    // Longer than speech can get, so it is cut where nobody speaks, as seldom as possible.
    let long = [sentence.as_slice(), &[0; 5 * 16_000], &sentence].concat();
    assert_eq!(
        have_recognised(&mut connection, &long),
        r#"{"text":"words words"}"#
    );
    let pieces: Vec<Vec<i16>> = heard.try_iter().collect();
    assert_eq!(pieces.len(), 2);
    let samples: usize = pieces.iter().map(Vec::len).sum();
    assert!(samples > long.len() * 9 / 10, "{samples}");
    assert!(pieces.iter().all(|piece| piece.len() <= 21 * 16_000));

    // The rest of a recording that is too long is not taken for the next request.
    let too_long = ask(&socket, r#"{"recognise":{"samples":57600001}}"#);
    assert!(too_long.0.contains("more than"));
    assert!(read_samples(too_long.1).is_empty());

    running.signals.stop();
    running.listener.join().unwrap().unwrap();
    std::fs::remove_file(&socket).unwrap();
    std::fs::remove_dir(&folder).unwrap();
}

/// A listener with a control connection, whose recogniser waits before each answer until it is let
/// go on. It tells how many samples it was given.
struct Held {
    running: Running,
    folder: PathBuf,
    given: Receiver<usize>,
    go_on: Sender<()>,
}

impl Held {
    fn start(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let (giving, given) = mpsc::channel();
        let (go_on, waiting) = mpsc::channel();
        let running = listen(true, stalling_recorder, move |pcm| {
            giving.send(pcm.len())?;
            waiting.recv()?;
            Ok("words".into())
        });
        control::serve(
            &folder.join("control.sock"),
            running.sender.clone(),
            Arc::clone(&running.current),
            detector_folder(),
        )
        .unwrap();
        Self {
            running,
            folder,
            given,
            go_on,
        }
    }

    fn send(&self, samples: usize, sent: &[u8]) -> UnixStream {
        let mut connection = UnixStream::connect(self.folder.join("control.sock")).unwrap();
        writeln!(connection, r#"{{"recognise":{{"samples":{samples}}}}}"#).unwrap();
        connection.write_all(sent).unwrap();
        connection
    }

    fn next_given(&self) -> usize {
        self.given.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn finish(self) {
        drop(self.go_on);
        self.running.signals.stop();
        self.running.listener.join().unwrap().unwrap();
        std::fs::remove_file(self.folder.join("control.sock")).unwrap();
        std::fs::remove_dir(&self.folder).unwrap();
    }
}

#[test]
fn live_speech_goes_before_waiting_recordings() {
    let (publisher, writing) = Publisher::start(io::sink(), || false).unwrap();
    let (giving, given) = mpsc::channel();
    let (go_on, waiting) = mpsc::channel::<()>();
    let (recogniser, recognising) = recogniser::start(Arc::clone(&publisher), move |pcm| {
        giving.send(pcm.len())?;
        waiting.recv()?;
        Ok(String::new())
    })
    .unwrap();
    let leave_piece = || {
        recogniser.leave_piece(Piece {
            pcm: vec![0; 1],
            answer: mpsc::channel().0,
            is_wanted: Box::new(|| true),
        })
    };
    leave_piece().unwrap();
    assert_eq!(given.recv().unwrap(), 1);
    // One is being recognised, and as many wait as can.
    let waiting_pieces = std::iter::repeat_with(leave_piece).take_while(Result::is_ok);
    assert_eq!(waiting_pieces.count(), 16);
    for number in 1..=3 {
        let speech = Speech {
            seg: SegId(number),
            pcm: vec![0; 2],
            ended_by: 0,
        };
        assert!(recogniser.leave_speech(speech).is_ok());
    }
    drop(recogniser);
    drop(go_on);
    let order: Vec<usize> = given.iter().collect();
    assert_eq!(order[..3], [2; 3]);
    assert_eq!(order[3..], [1; 16]);
    recognising.join().unwrap();
    drop(publisher);
    writing.finish().unwrap();
}

#[test]
fn nothing_is_recognised_for_a_program_that_left() {
    let held = Held::start("gruve-listen-gone");
    let sentence = known_recording();
    let long = [sentence.as_slice(), &[0; 10 * 16_000], &sentence].concat();
    let bytes: Vec<u8> = long
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let leaving = held.send(long.len(), &bytes);
    let first = held.next_given();
    assert!(first > 0 && first < long.len());

    // This one waits, and leaves before its turn.
    let waiting = held.send(16_003, &[0; 32_006]);
    drop((leaving, waiting));
    // This one has only said that nothing more will come.
    let staying = held.send(16_005, &[0; 32_010]);
    staying.shutdown(std::net::Shutdown::Write).unwrap();
    held.go_on.send(()).unwrap();
    assert_eq!(held.next_given(), 16_005);
    held.go_on.send(()).unwrap();
    let mut answer = String::new();
    BufReader::new(staying).read_line(&mut answer).unwrap();
    assert_eq!(answer.trim(), r#"{"text":"words"}"#);
    held.finish();
}

#[test]
fn nobody_searches_a_recording_for_a_program_that_left() {
    let asked = std::cell::Cell::new(0);
    let is_wanted = || {
        asked.set(asked.get() + 1);
        asked.get() < 3
    };
    let found = speech_detector::find_speech(&detector_folder(), &known_recording(), is_wanted);
    assert!(found.is_err());
    assert_eq!(asked.get(), 3);
}

#[test]
fn a_recording_that_does_not_arrive_is_an_error() {
    let held = Held::start("gruve-listen-part");
    let stalled = held.send(2, &[0; 2]);
    let ended = held.send(2, &[0; 2]);
    ended.shutdown(std::net::Shutdown::Write).unwrap();
    for (connection, problem) in [(ended, "ended early"), (stalled, "stopped arriving")] {
        let mut answer = String::new();
        // To the end: the connection closes.
        BufReader::new(connection)
            .read_to_string(&mut answer)
            .unwrap();
        assert!(answer.starts_with(r#"{"error":"#), "{answer}");
        assert!(answer.contains(problem), "{answer}");
    }
    held.finish();
}

#[test]
fn speech_without_a_pause_is_cut_as_live_speech_is() {
    let held = Held::start("gruve-listen-unbroken");
    let speech = &known_recording()[16_000..37_000];
    let unbroken: Vec<i16> = speech.iter().copied().cycle().take(360_000).collect();
    let pcm = [&[0; 8_000], unbroken.as_slice()].concat();
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let _connection = held.send(pcm.len(), &bytes);
    let mut given = Vec::new();
    while given.iter().sum::<usize>() < 355_000 {
        given.push(held.next_given());
        held.go_on.send(()).unwrap();
    }
    assert!(given.len() > 1);
    assert!(given.iter().all(|piece| *piece <= 21 * 16_000), "{given:?}");
    held.finish();
}
