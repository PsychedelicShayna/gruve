//! Speech: one text at a time, with a second voice in reserve.
//!
//! So far nobody can talk over it, because the ear is off.

use std::collections::VecDeque;

use gruve_events::{
    CallId, Cue, Effect, News, Problem, Purpose, Report, Speaking, SpeechId, State, Timer, Window,
    WorkerId,
};

use crate::Machine;
use crate::notices::describe;
use crate::workers::worker_name;

/// How many characters the voice speaks in a second, for a rough estimate.
const CHARS_PER_SECOND: usize = 15;

#[derive(Debug)]
struct Speech {
    speech: SpeechId,
    text: String,
    purpose: Purpose,
    /// Spoken by the local voice, after the first one failed.
    is_fallback: bool,
    is_playing: bool,
    /// The sentence that is being read, counted from 1.
    sentence: u16,
    of: u16,
}

#[derive(Debug, Default)]
pub(crate) struct Mouth {
    current: Option<Speech>,
    waiting: VecDeque<(String, Purpose)>,
}

impl Machine {
    /// Whether speech is being prepared or played.
    pub(crate) fn is_speaking(&self) -> bool {
        self.mouth.current.is_some()
    }

    pub(crate) fn speaking(&self) -> Option<Speaking> {
        self.mouth.current.as_ref().map(|current| Speaking {
            speech: current.speech,
            sentence: current.sentence,
            of: current.of,
        })
    }

    fn start_speaking(&mut self, text: String, purpose: Purpose, is_fallback: bool, from: u16) {
        let speech = self.numbers.next_speech();
        self.pause_media();
        self.act(Effect::Speak {
            speech,
            text: text.clone(),
            fallback: is_fallback,
            from,
        });
        self.start_timer(Timer::FirstAudio(speech), self.limits.first_audio);
        self.note_activity();
        self.mouth.current = Some(Speech {
            speech,
            text,
            purpose,
            is_fallback,
            is_playing: false,
            sentence: from,
            of: 0,
        });
    }

    /// Speaks now, or after what is being spoken.
    pub(crate) fn say(&mut self, text: &str, purpose: Purpose) {
        self.row("M1");
        if let Some(order) = &mut self.turn.order {
            order.is_spoken = true;
        }

        if self.is_speaking() {
            self.mouth.waiting.push_back((text.to_owned(), purpose));
        } else {
            self.start_speaking(text.to_owned(), purpose, false, 1);
        }
    }

    /// The assistant's own words, or the text that a worker left for reading aloud.
    fn find_words(&self, text: &str, worker: Option<WorkerId>) -> Result<String, String> {
        let Some(id) = worker else {
            return Ok(text.to_owned());
        };
        self.workers
            .iter()
            .find(|worker| worker.id == id)
            .and_then(|worker| worker.aloud.clone())
            .ok_or_else(|| {
                let name = worker_name(id);
                format!("Worker {name} has left no text for reading aloud.")
            })
    }

    pub(crate) fn speak(
        &mut self,
        call: &CallId,
        text: &str,
        worker: Option<WorkerId>,
        purpose: Purpose,
    ) {
        if self.refuses_unacknowledged(call) {
            return;
        }

        self.row("T12");
        let words = match self.find_words(text, worker) {
            Ok(words) => words,
            Err(reason) => return self.answer(call, reason, true),
        };
        let seconds = words.chars().count().div_ceil(CHARS_PER_SECOND);
        let afterwards = match purpose {
            Purpose::Reading => "You will be told when it has ended.",
            Purpose::Answer | Purpose::Question => {
                "Their reply, if any, arrives as your next message."
            }
        };

        self.note_work();
        self.say(&words, purpose);
        self.answer(
            call,
            format!("Speaking, about {seconds} seconds. End your turn. {afterwards}"),
            false,
        );
    }

    fn find_current(&mut self, speech: SpeechId) -> Option<&mut Speech> {
        self.mouth
            .current
            .as_mut()
            .filter(|current| current.speech == speech)
    }

    pub(crate) fn voice_began(&mut self, speech: SpeechId) {
        let Some(current) = self.find_current(speech).filter(|it| !it.is_playing) else {
            return;
        };
        current.is_playing = true;

        self.row("M3");
        self.note_activity();
        self.clear_timer(Timer::FirstAudio(speech));
        self.start_timer(Timer::VoiceStall(speech), self.limits.voice_stall);
    }

    pub(crate) fn voice_progressed(&mut self, speech: SpeechId, sentence: u16, of: u16) {
        self.voice_began(speech);
        if let Some(current) = self.find_current(speech) {
            current.sentence = sentence;
            current.of = of;
            self.note_activity();
            self.start_timer(Timer::VoiceStall(speech), self.limits.voice_stall);
        }
    }

    fn take_current(&mut self, speech: SpeechId) -> Option<Speech> {
        self.find_current(speech)?;
        self.clear_timer(Timer::FirstAudio(speech));
        self.clear_timer(Timer::VoiceStall(speech));
        self.mouth.current.take()
    }

    pub(crate) fn voice_ended(&mut self, speech: SpeechId) {
        let Some(ended) = self.take_current(speech) else {
            return;
        };

        self.row("M5");
        self.run.played_ms = self.now_ms;
        self.note_activity();
        match ended.purpose {
            Purpose::Reading => self.tell(News::SpeechFinished),
            Purpose::Question => self.hold(Some(Report {
                state: State::NeedsInput,
                note: ended.text,
            })),
            Purpose::Answer => {}
        }

        if let Some((text, purpose)) = self.mouth.waiting.pop_front() {
            self.start_speaking(text, purpose, false, 1);
        } else if ended.purpose != Purpose::Reading {
            let window = match self.held {
                Some(_) => Window::Long,
                None => Window::Short,
            };
            self.open_window(window, None);
        }
    }

    /// The local voice goes on where the first one stopped. If that fails too, the words are
    /// shown instead.
    pub(crate) fn voice_failed(&mut self, speech: SpeechId, problem: Problem) {
        let Some(failed) = self.take_current(speech) else {
            return;
        };

        self.row("M4");
        self.act(Effect::StopSpeech { speech });
        if !failed.is_fallback {
            self.start_speaking(failed.text, failed.purpose, true, failed.sentence);
            return;
        }

        let unspoken: Vec<_> = std::iter::once(failed.text)
            .chain(self.mouth.waiting.drain(..).map(|(text, _)| text))
            .collect();
        let text = format!(
            "{} These were the words: {}",
            describe(Problem::Voice),
            unspoken.join("\n")
        );
        // Whether it gave up or took too long, for the person it is the voice.
        let problem = match problem {
            Problem::Timeout => Problem::Voice,
            other => other,
        };
        self.complain(Cue::ErrorAction, problem, text, None);
        self.tell(News::SpeechFailed);
    }

    pub(crate) fn stop_speaking(&mut self) {
        self.mouth.waiting.clear();
        let speech = self.mouth.current.as_ref().map(|current| current.speech);
        if let Some(speech) = speech {
            self.row("M9");
            self.take_current(speech);
            self.act(Effect::StopSpeech { speech });
        }
    }
}
