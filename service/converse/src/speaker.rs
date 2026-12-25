//! Plays the sounds of a conversation and reads aloud, and tells what of it has been heard.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Context;
use gruve_aloud::{Mouth, Voice};
use gruve_events::{Cue, Event, Problem, SpeechId, State};
use gruve_sound::{Heard, Output, Pack, Played, SAMPLE_RATE, Sound, Tape};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::clock::Clock;
use crate::complain::complain;

/// An open stream keeps the audio device awake.
const CLOSE_AFTER: Duration = Duration::from_secs(60);
/// How soon a lost speaker is noticed while a sound still has to be heard.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// The longest time without the end of any sound while one has to be heard. A device needs a
/// moment to wake up, and no sound lasts longer than two seconds.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// How long the end of the service waits for a voice that is still thinking.
const LONGEST_END: Duration = Duration::from_secs(1);
const CHECK_VOICE_EVERY: Duration = Duration::from_millis(5);
/// How much a tape records at a time.
const TAPE_STEP: Duration = Duration::from_millis(20);

/// A sound that was heard to its end, and the event that asked for it.
pub struct HeardCue {
    pub cue: Cue,
    pub asked_by: u64,
    /// Its first and last sample, in milliseconds of the system's monotonic clock.
    pub start_ms: u64,
    pub end_ms: u64,
}

/// What became of a sound, or of a text that is read aloud.
pub enum Outcome {
    Heard(HeardCue),
    /// The speaker went away before its end.
    Lost {
        cue: Cue,
        asked_by: u64,
    },
    /// How far the voice is.
    Voice(Told),
}

/// One of the events `voice.*`, and the one that asked for the speech.
pub struct Told {
    pub event: Event,
    pub asked_by: u64,
}

enum Report {
    Cue(HeardCue),
    Voice(Told),
}

/// A voice takes a moment to start, so it stays when the speaker is closed.
#[derive(Clone)]
struct LentVoice {
    rate: u32,
    voice: Arc<Mutex<Box<dyn Voice>>>,
}

impl Voice for LentVoice {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn say(&mut self, sentence: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
        let mut voice = self.voice.lock().unwrap_or_else(PoisonError::into_inner);
        voice.say(sentence, sink)
    }
}

struct Open {
    sound: Arc<Sound>,
    /// Only if there is a voice.
    mouth: Option<Mouth>,
    /// Moves the tape on, if there is one.
    tape_runner: Option<AbortHandle>,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(runner) = &self.tape_runner {
            runner.abort();
        }
    }
}

pub struct Speaker {
    pack: Pack,
    /// Records in memory instead of playing aloud.
    tape: Option<Tape>,
    voice: Option<LentVoice>,
    open: Option<Open>,
    last_used: Instant,
    checked: Instant,
    reports: UnboundedSender<Report>,
    heard: UnboundedReceiver<Report>,
    /// What is read aloud now, and the event that asked for it.
    speaking: Option<(SpeechId, u64)>,
    /// Sounds that have to be heard, each with the event that asked for it.
    awaited: Vec<(Cue, u64)>,
    /// When the first of these was asked for, or the last sound ended.
    moved_on: Instant,
    /// Known, and not told yet.
    outcomes: VecDeque<Outcome>,
}

/// These are true for a moment only, and the sound crate leaves them out when they are late.
fn may_go_unheard(cue: Cue) -> bool {
    matches!(
        cue,
        Cue::Transcribing | Cue::Transcribed | Cue::Working | Cue::Say(State::Progress)
    )
}

/// The end of a speech is reported as well, but the mouth tells more about it.
fn find_cue(played: Played) -> Option<HeardCue> {
    match played.what {
        Heard::Cue { cue, asked_by } => Some(HeardCue {
            cue,
            asked_by,
            start_ms: played.start.as_millis() as u64,
            end_ms: played.end.as_millis() as u64,
        }),
        Heard::Speech(_) => None,
    }
}

/// Lets time pass on the tape as it passes everywhere else.
async fn run_tape(tape: Tape, played: Receiver<Played>, reports: UnboundedSender<Report>) {
    let clock = Clock::start();
    let seconds = tape.samples().len() as f64 / f64::from(SAMPLE_RATE);
    let mut length = Duration::from_secs_f64(seconds);
    while !reports.is_closed() {
        sleep(TAPE_STEP).await;
        tape.advance(TAPE_STEP);
        length += TAPE_STEP;
        // The tape counts from its beginning.
        let began_ms = clock.now_ms().saturating_sub(length.as_millis() as u64);
        for mut report in played.try_iter().filter_map(find_cue) {
            report.start_ms += began_ms;
            report.end_ms += began_ms;
            let _ = reports.send(Report::Cue(report));
        }
    }
}

impl Speaker {
    fn new(pack: Pack, tape: Option<Tape>) -> Speaker {
        let (reports, heard) = mpsc::unbounded_channel();
        Speaker {
            pack,
            tape,
            voice: None,
            open: None,
            last_used: Instant::now(),
            checked: Instant::now(),
            reports,
            heard,
            speaking: None,
            awaited: Vec::new(),
            moved_on: Instant::now(),
            outcomes: VecDeque::new(),
        }
    }

    /// The speaker of this computer. It is opened for the first sound.
    pub fn aloud(pack: Pack) -> Speaker {
        Speaker::new(pack, None)
    }

    /// Nothing is played aloud.
    pub fn on_tape(pack: Pack, tape: Tape) -> Speaker {
        Speaker::new(pack, Some(tape))
    }

    /// Without a voice, nothing can be read aloud.
    pub fn with_voice(self, voice: Box<dyn Voice>) -> Speaker {
        let voice = LentVoice {
            rate: voice.rate(),
            voice: Arc::new(Mutex::new(voice)),
        };
        Speaker {
            voice: Some(voice),
            ..self
        }
    }

    fn make_mouth(&self, sound: &Arc<Sound>) -> Option<Mouth> {
        let voice = Box::new(self.voice.clone()?);
        let reports = self.reports.clone();
        let tell = move |asked_by, event| {
            // If this fails, the conversation has ended.
            let _ = reports.send(Report::Voice(Told { event, asked_by }));
        };
        Some(Mouth::new(Arc::clone(sound), None, voice, tell))
    }

    fn open(&self) -> anyhow::Result<Open> {
        let reports = self.reports.clone();
        match &self.tape {
            Some(tape) => {
                let sound = Sound::open(&self.pack, Output::Memory(tape.clone()))?;
                let sound = Arc::new(sound);
                let runner = tokio::spawn(run_tape(tape.clone(), sound.events(), reports));
                Ok(Open {
                    mouth: self.make_mouth(&sound),
                    sound,
                    tape_runner: Some(runner.abort_handle()),
                })
            }
            None => {
                let sound = Arc::new(Sound::open(&self.pack, Output::Speaker)?);
                let played = sound.events();
                std::thread::Builder::new()
                    .name("sounds-heard".into())
                    .spawn(move || {
                        let mut heard = played.iter().filter_map(find_cue);
                        heard.try_for_each(|report| reports.send(Report::Cue(report)))
                    })?;
                Ok(Open {
                    mouth: self.make_mouth(&sound),
                    sound,
                    tape_runner: None,
                })
            }
        }
    }

    fn note_report(&mut self, report: Report) {
        match report {
            Report::Cue(played) => self.note_heard(played),
            Report::Voice(told) => self.note_told(told),
        }
    }

    fn note_told(&mut self, told: Told) {
        self.moved_on = Instant::now();
        let is_over = match told.event {
            Event::VoiceEnded { speech } | Event::VoiceFailed { speech, .. } => Some(speech),
            _ => None,
        };
        if is_over.is_some_and(|speech| self.is_reading(speech)) {
            self.end_speech();
        }
        self.outcomes.push_back(Outcome::Voice(told));
    }

    fn is_reading(&self, speech: SpeechId) -> bool {
        self.speaking.is_some_and(|(current, _)| current == speech)
    }

    fn end_speech(&mut self) {
        self.speaking = None;
        self.last_used = Instant::now();
    }

    fn note_heard(&mut self, played: HeardCue) {
        self.moved_on = Instant::now();
        let is_it = |awaited: &(Cue, u64)| *awaited == (played.cue, played.asked_by);
        let place = self.awaited.iter().position(is_it);
        if let Some(place) = place {
            self.awaited.remove(place);
        }
        // Otherwise it was given up already, and a second outcome would contradict that.
        if place.is_some() || may_go_unheard(played.cue) {
            self.outcomes.push_back(Outcome::Heard(played));
        }
    }

    fn note_all_heard(&mut self) {
        while let Ok(report) = self.heard.try_recv() {
            self.note_report(report);
        }
    }

    fn wait_for(&mut self, cue: Cue, asked_by: u64) {
        if self.awaited.is_empty() {
            self.moved_on = Instant::now();
        }
        self.awaited.push((cue, asked_by));
    }

    fn may_close(&self) -> bool {
        self.open.is_some() && self.speaking.is_none()
    }

    /// What was not heard by now never will be.
    fn close(&mut self) {
        self.open = None;
        self.note_all_heard();
        let lost = self.awaited.drain(..);
        self.outcomes
            .extend(lost.map(|(cue, asked_by)| Outcome::Lost { cue, asked_by }));
        // The mouth went with the speaker and tells nothing any more.
        if let Some((speech, asked_by)) = self.speaking.take() {
            let problem = Problem::Voice;
            let event = Event::VoiceFailed { speech, problem };
            self.outcomes
                .push_back(Outcome::Voice(Told { event, asked_by }));
        }
    }

    fn close_if_lost(&mut self) {
        // The conversation may have been too busy to look, while the sounds went on.
        self.note_all_heard();
        let is_gone = self.open.as_ref().is_some_and(|open| !open.sound.is_open());
        let is_stalled = !self.awaited.is_empty() && self.moved_on.elapsed() >= STALL_LIMIT;
        if is_gone || is_stalled {
            self.close();
        }
    }

    fn find_open(&mut self) -> anyhow::Result<&mut Open> {
        self.last_used = Instant::now();
        self.close_if_lost();
        let open = match self.open.take() {
            Some(open) => open,
            None => self.open()?,
        };
        Ok(self.open.insert(open))
    }

    /// `asked_by` is the event for which the machine wants it. An error means that nobody will
    /// hear it.
    pub fn play(&mut self, cue: Cue, trim_db: i8, asked_by: u64) -> anyhow::Result<()> {
        self.find_open()?.sound.cue(cue, trim_db, asked_by);
        if !may_go_unheard(cue) {
            self.wait_for(cue, asked_by);
        }
        Ok(())
    }

    /// Reads a text aloud, beginning with sentence `from`, counted from 1. What was read before ends.
    /// An error means that nobody will hear it.
    pub fn speak(
        &mut self,
        speech: SpeechId,
        text: &str,
        with_local: bool,
        from: u16,
        asked_by: u64,
    ) -> anyhow::Result<()> {
        let mouth = self.find_open()?.mouth.as_mut();
        let mouth = mouth.context("none is set up")?;
        mouth.speak(asked_by, speech, text, with_local, from);
        self.speaking = Some((speech, asked_by));
        Ok(())
    }

    /// Fades this speech out. Nothing more is told about it.
    pub fn silence(&mut self, speech: SpeechId) {
        if !self.is_reading(speech) {
            return;
        }
        if let Some(mouth) = self.open.as_mut().and_then(|open| open.mouth.as_mut()) {
            mouth.stop();
        }
        self.end_speech();
    }

    /// Silences every sound that plays or waits, and plays the one for "stopped". What was cut off is
    /// not missed. A speech has to be silenced by its number, or it counts as failed.
    pub fn stop(&mut self, asked_by: u64) -> anyhow::Result<()> {
        self.note_all_heard();
        self.awaited.clear();
        self.outcomes
            .retain(|outcome| matches!(outcome, Outcome::Heard(_)));
        self.find_open()?.sound.stop(asked_by);
        self.wait_for(Cue::Say(State::Cancelled), asked_by);
        Ok(())
    }

    /// The end of the service. Waits for whoever still uses the voice, because its program ends only when
    /// nobody has it any more.
    pub async fn end(&mut self) {
        self.speaking = None;
        if let Some(open) = &mut self.open {
            open.mouth = None;
        }
        // The speech fades out, and only somebody who still plays it can do that.
        if let Some(voice) = self.voice.take() {
            let is_free = async {
                while Arc::strong_count(&voice.voice) > 1 {
                    sleep(CHECK_VOICE_EVERY).await;
                }
            };
            if timeout(LONGEST_END, is_free).await.is_err() {
                complain("the voice", "It did not end in time.");
            }
        }
        self.open = None;
    }

    /// Whether something is still to be heard, or to be told about it.
    pub fn is_anything_awaited(&self) -> bool {
        !self.awaited.is_empty() || !self.outcomes.is_empty() || self.speaking.is_some()
    }

    /// The next thing that happened to a sound or a speech. May be dropped halfway.
    pub async fn next(&mut self) -> Outcome {
        loop {
            self.note_all_heard();
            if let Some(outcome) = self.outcomes.pop_front() {
                return outcome;
            }
            tokio::select! {
                Some(report) = self.heard.recv() => self.note_report(report),
                () = sleep_until(self.last_used + CLOSE_AFTER), if self.may_close() => {
                    self.close();
                }
                () = sleep_until(self.checked + CHECK_EVERY), if !self.awaited.is_empty() => {
                    self.checked = Instant::now();
                    self.close_if_lost();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn begin() -> (Speaker, Tape) {
        let tape = Tape::default();
        (Speaker::on_tape(Pack::built_in(), tape.clone()), tape)
    }

    #[tokio::test(start_paused = true)]
    async fn a_tape_that_was_opened_again_runs_as_fast_as_before() {
        let (mut speaker, tape) = begin();
        for asked_by in 1..=3 {
            speaker.play(Cue::Sent, 0, asked_by).unwrap();
            let idle = async {
                loop {
                    speaker.next().await;
                }
            };
            let _: Result<(), _> = timeout(CLOSE_AFTER * 2, idle).await;
            assert!(speaker.open.is_none());
        }

        speaker.play(Cue::Sent, 0, 4).unwrap();
        let before = tape.samples().len();
        sleep(Duration::from_secs(2)).await;
        let seconds = (tape.samples().len() - before) as f64 / f64::from(gruve_sound::SAMPLE_RATE);
        assert!((1.9..2.1).contains(&seconds), "{seconds} s");
    }

    /// From now on, the device takes no more samples.
    fn stall(speaker: &Speaker) {
        let open = speaker.open.as_ref().unwrap();
        open.tape_runner.as_ref().unwrap().abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_sound_that_never_ends_is_lost_whatever_else_is_asked_for() {
        let (mut speaker, _) = begin();
        let question = Cue::Say(State::NeedsInput);
        speaker.play(question, 0, 2).unwrap();
        stall(&speaker);
        for asked_by in 3..=5 {
            assert!(timeout(STALL_LIMIT / 4, speaker.next()).await.is_err());
            speaker.play(Cue::Working, 0, asked_by).unwrap();
        }

        assert!(speaker.is_anything_awaited());
        let outcome = timeout(STALL_LIMIT / 2, speaker.next()).await;
        let Ok(Outcome::Lost { cue, asked_by }) = outcome else {
            panic!("nobody can have heard it");
        };
        assert!(!speaker.is_anything_awaited());
        assert_eq!((cue, asked_by), (question, 2));
        assert!(timeout(CLOSE_AFTER, speaker.next()).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn sounds_that_go_on_unwatched_are_no_stall() {
        const SOUNDS: u64 = 30;
        let (mut speaker, _) = begin();
        for asked_by in 1..=SOUNDS {
            speaker
                .play(Cue::Say(State::Complete), 0, asked_by)
                .unwrap();
        }
        sleep(STALL_LIMIT + CHECK_EVERY).await;
        assert!((1..SOUNDS as usize).contains(&speaker.heard.len()));

        speaker.play(Cue::Say(State::Yes), 0, SOUNDS + 1).unwrap();
        for expected in 1..=SOUNDS + 1 {
            let outcome = speaker.next().await;
            assert!(
                matches!(outcome, Outcome::Heard(HeardCue { asked_by, .. }) if asked_by == expected)
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_sound_has_one_outcome_even_if_the_speaker_is_lost_right_after_it() {
        let (mut speaker, _) = begin();
        speaker.play(Cue::Sent, 0, 1).unwrap();
        speaker.play(Cue::Say(State::Yes), 0, 2).unwrap();
        // The first one ends, and nobody looks.
        while speaker.heard.is_empty() {
            sleep(TAPE_STEP).await;
        }
        speaker.close();

        assert!(matches!(
            speaker.next().await,
            Outcome::Heard(HeardCue { asked_by: 1, .. })
        ));
        assert!(matches!(
            speaker.next().await,
            Outcome::Lost { asked_by: 2, .. }
        ));
        assert!(timeout(CLOSE_AFTER, speaker.next()).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn what_was_stopped_is_not_missed() {
        let (mut speaker, _) = begin();
        speaker.play(Cue::Say(State::NeedsInput), 0, 1).unwrap();
        speaker.stop(2).unwrap();

        let Outcome::Heard(played) = speaker.next().await else {
            panic!("it plays");
        };
        assert_eq!(played.cue, Cue::Say(State::Cancelled));
        assert!(!speaker.is_anything_awaited());
        assert!(timeout(CLOSE_AFTER * 2, speaker.next()).await.is_err());
    }

    /// It thinks about the first sentence until nobody wants to hear it any more.
    struct Slow;

    impl Voice for Slow {
        fn rate(&self) -> u32 {
            24_000
        }

        fn say(&mut self, _: &str, sink: &mut dyn FnMut(&[f32]) -> bool) -> Result<(), Problem> {
            while sink(&[]) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        }
    }

    fn begin_reading() -> Speaker {
        let mut speaker = begin().0.with_voice(Box::new(Slow));
        speaker.speak(SpeechId(4), "Yes.", false, 1, 9).unwrap();
        speaker
    }

    #[tokio::test(start_paused = true)]
    async fn a_speech_fails_once_if_the_speaker_is_lost() {
        let mut speaker = begin_reading();
        speaker.close();

        assert!(speaker.is_anything_awaited());
        let Outcome::Voice(Told { event, asked_by }) = speaker.next().await else {
            panic!("no sound was asked for");
        };
        let (speech, problem) = (SpeechId(4), Problem::Voice);
        assert_eq!(event, Event::VoiceFailed { speech, problem });
        assert_eq!(asked_by, 9);
        assert!(!speaker.is_anything_awaited());
        assert!(timeout(CLOSE_AFTER, speaker.next()).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn the_speaker_stays_open_while_something_is_read() {
        let mut speaker = begin_reading();
        assert!(timeout(CLOSE_AFTER * 2, speaker.next()).await.is_err());
        assert!(speaker.open.is_some());

        // This one is over already.
        speaker.silence(SpeechId(3));
        assert!(speaker.is_anything_awaited());
        speaker.silence(SpeechId(4));
        assert!(!speaker.is_anything_awaited());
        assert!(timeout(CLOSE_AFTER * 2, speaker.next()).await.is_err());
        assert!(speaker.open.is_none());
    }
}
