//! A stand-in for the voices, and what has to be true about them: one speech at a time, nobody is
//! talked over, and whatever the assistant wanted to say is heard, shown, or not wanted any more.

use gruve_events::{Cue, Effect, Event, Problem, Purpose, Report, SpeechId, State, Tool};

pub type Broken = &'static str;

/// How many sentences every text here has.
const SENTENCES: u16 = 3;
pub const TEXT: &str = "One. Two. Three.";

struct Reading {
    speech: SpeechId,
    /// Which of all texts it is, counted from 0.
    number: usize,
    text: String,
    is_fallback: bool,
    /// It goes on from here if it is interrupted.
    sentence: u16,
    /// Its first word was heard, also before an interruption.
    is_heard: bool,
    /// The event by which it was surely heard, and the one with which it was paused.
    heard: Option<u64>,
    paused: Option<u64>,
    /// The event with which it was wanted first, also before an interruption or a failure.
    asked: u64,
    /// It may be heard at this moment. Nobody can rely on the report of its first word.
    is_playing: bool,
    is_paused: bool,
}

/// What the assistant wanted to say, and what became of it.
#[derive(Default)]
pub struct Voice {
    reading: Option<Reading>,
    /// The number of the event that is played now, if a test wants to know what is newer.
    pub now: u64,
    /// What the machine published last about whether it can be heard.
    is_audible: bool,
    waiting: Vec<(usize, String)>,
    /// How many texts there were.
    count: usize,
    /// Those with which the assistant asks something.
    questions: Vec<usize>,
    /// One of them could be heard before the last step or after it, whether or not it goes on.
    was_question_read: bool,
    /// The last step brought one of them.
    has_new: bool,
    /// Those that are over and that nobody has asked for yet. If the voices failed, all that were
    /// left are over together.
    over: Vec<Over>,
    /// The last text ended while somebody's words were awaited. The next one waits for them too.
    is_held: bool,
}

// The tests with a microphone only take part in the reading.
#[allow(dead_code)]
pub struct Over {
    pub texts: Vec<usize>,
    pub has_failed: bool,
}

/// Everything that one voice says about a speech, with the time from one to the next.
pub fn list_events(speech: SpeechId, from: u16, fails_at: Option<u16>) -> Vec<(u64, Event)> {
    let mut events = Vec::new();
    for index in from..=SENTENCES {
        if fails_at == Some(index) {
            let problem = Problem::Network;
            events.push((400, Event::VoiceFailed { speech, problem }));
            return events;
        }
        if index == from {
            events.push((300, Event::VoiceFirst { speech }));
        }
        let of = SENTENCES;
        events.push((700, Event::VoiceSentence { speech, index, of }));
    }
    events.push((900, Event::VoiceEnded { speech }));
    events
}

/// Whether this is told by a voice that has been silenced meanwhile.
pub fn is_told_of(event: &Event, speech: SpeechId) -> bool {
    match event {
        Event::VoiceFirst { speech: it }
        | Event::VoiceSentence { speech: it, .. }
        | Event::VoiceEnded { speech: it }
        | Event::VoiceFailed { speech: it, .. } => *it == speech,
        _ => false,
    }
}

fn has_cue(effects: &[Effect], wanted: State) -> bool {
    let is_wanted =
        |it: &Effect| matches!(it, Effect::Cue { cue: Cue::Say(state), .. } if *state == wanted);
    effects.iter().any(is_wanted)
}

impl Voice {
    // The tests without a microphone need not know it.
    #[allow(dead_code)]
    pub fn is_playing(&self) -> bool {
        self.reading.as_ref().is_some_and(|it| it.is_playing)
    }

    /// Whether what is read now can have been heard for the first time after this event. The report of
    /// its first word can be late.
    #[allow(dead_code)]
    pub fn can_be_newer_than(&self, seq: u64) -> bool {
        let is_before = |it: Option<u64>| it.is_some_and(|it| it <= seq);
        let mut reading = self.reading.iter();
        reading.any(|it| !is_before(it.heard) && !is_before(it.paused))
    }

    /// Whether what is read now can have been heard for the first time before this event.
    #[allow(dead_code)]
    pub fn can_be_older_than(&self, seq: u64) -> bool {
        self.reading.as_ref().is_some_and(|it| it.asked < seq)
    }

    pub fn is_quiet(&self) -> bool {
        self.reading.is_none() && self.waiting.is_empty()
    }

    #[allow(dead_code)]
    pub fn is_new_text_wanted(&self) -> bool {
        self.has_new
    }

    /// What is over since the last time.
    #[allow(dead_code)]
    pub fn take_over(&mut self) -> Vec<Over> {
        std::mem::take(&mut self.over)
    }

    /// Whether the person can have heard or seen something of a question since the last time that
    /// somebody asked for what is over.
    #[allow(dead_code)]
    pub fn take_question(&mut self) -> bool {
        let mut over = self.take_over().into_iter();
        let is_question = |it: &usize| self.questions.contains(it);
        let was_read = std::mem::take(&mut self.was_question_read);
        was_read || over.any(|it| it.texts.iter().any(is_question))
    }

    /// Before the machine has seen it.
    pub fn follow_event(&mut self, event: &Event) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        let is_paused = reading.is_paused;
        match event {
            Event::VoiceFirst { speech } if *speech == reading.speech => {
                reading.is_heard |= !is_paused;
            }
            // Both can have been on their way when somebody began to talk.
            Event::VoiceSentence { speech, index, .. } if *speech == reading.speech => {
                // Behind the first one, they have heard some of it before.
                reading.is_heard |= !is_paused || reading.sentence < *index;
                reading.sentence = reading.sentence.max(*index);
            }
            Event::VoiceEnded { speech } if *speech == reading.speech => {
                self.over.push(Over {
                    texts: vec![reading.number],
                    has_failed: false,
                });
                (self.is_held, self.reading) = (is_paused, None);
            }
            _ => {}
        }
        if let Some(reading) = &mut self.reading
            && reading.is_heard
        {
            // A report that comes during a pause is about the time before it.
            let latest = reading.paused.unwrap_or(self.now);
            reading.heard.get_or_insert(latest);
        }
    }

    /// `rows` are those of this step, and `is_listening` is whether somebody talks to GRUVE or
    /// dictates after it.
    pub fn follow_effects(
        &mut self,
        event: Option<&Event>,
        rows: &[&str],
        effects: &[Effect],
        is_listening: bool,
    ) -> Result<(), Broken> {
        self.has_new = false;
        self.note_wish(event, rows, effects);
        let is_by_key = matches!(event, Some(Event::KeyTalk { .. }));
        let mut stopped = None;
        self.was_question_read |= self.is_question_read();
        for effect in effects {
            match effect {
                Effect::PauseSpeech { speech } => {
                    let reading = self.reading.as_mut();
                    let reading = reading.filter(|it| it.speech == *speech && !it.is_paused);
                    let reading = reading.ok_or("nothing is read that could pause")?;
                    (reading.is_paused, reading.is_playing) = (true, false);
                    reading.paused = Some(self.now);
                }
                Effect::StopSpeech { speech } => {
                    let reading = self.reading.take_if(|it| it.speech == *speech);
                    stopped = Some(reading.ok_or("nothing is read that could stop")?);
                }
                Effect::Speak {
                    speech,
                    text,
                    fallback,
                    from,
                } => {
                    let begun = Reading {
                        speech: *speech,
                        number: 0,
                        text: text.clone(),
                        is_fallback: *fallback,
                        sentence: *from,
                        is_heard: false,
                        heard: None,
                        paused: None,
                        asked: self.now,
                        is_playing: true,
                        is_paused: false,
                    };
                    // The other voice goes on with this text, or the next one begins.
                    let failed = stopped.take_if(|_| *fallback);
                    if let Some(stopped) = stopped.take() {
                        self.check_stopped(&stopped, is_by_key, effects)?;
                    }
                    self.begin(begun, failed)?;
                }
                _ => {}
            }
        }
        // The whole matter is over.
        if rows.contains(&"M9") {
            self.waiting.clear();
        } else if let Some(stopped) = stopped {
            self.check_stopped(&stopped, is_by_key, effects)?;
        }

        self.was_question_read |= self.is_question_read();
        let is_playing = self.reading.as_ref().is_some_and(|it| it.is_playing);
        for effect in effects {
            if let Effect::Emit(Event::VoiceAudible { audible }) = effect {
                self.is_audible = *audible;
            }
        }
        if self.is_audible != is_playing {
            return Err("nobody learns whether the voice can be heard");
        }
        if self.reading.as_ref().is_some_and(|it| !it.is_paused) && is_listening {
            return Err("somebody is talked over");
        }
        let is_idle = self.reading.is_none() && !is_listening && !self.is_held;
        match is_idle && !self.waiting.is_empty() && rows.contains(&"M5") {
            true => Err("the next text is not read"),
            false => Ok(()),
        }
    }

    fn is_question_read(&self) -> bool {
        let mut reading = self.reading.iter();
        reading.any(|it| it.is_playing && self.questions.contains(&it.number))
    }

    fn note_wish(&mut self, event: Option<&Event>, rows: &[&str], effects: &[Effect]) {
        let Some(Event::ToolCall { tool, .. }) = event else {
            return;
        };
        let is_taken = |it: &Effect| matches!(it, Effect::AnswerTool { text, error: false, .. } if text.contains(", about "));
        match tool {
            Tool::Speak { text, purpose, .. } if effects.iter().any(is_taken) => {
                if *purpose == Purpose::Question {
                    self.questions.push(self.count);
                }
                self.wish(text);
            }
            // They wanted words, and the assistant only reports for the second time.
            Tool::Report(Report { note, state })
                if rows.contains(&"T19") && rows.contains(&"T9") =>
            {
                if *state == State::Holding {
                    self.questions.push(self.count);
                }
                self.wish(note);
            }
            _ => {}
        }
    }

    fn wish(&mut self, text: &str) {
        self.waiting.push((self.count, text.to_owned()));
        self.count += 1;
        self.has_new = true;
    }

    fn begin(&mut self, mut begun: Reading, failed: Option<Reading>) -> Result<(), Broken> {
        let before = match (self.reading.take(), failed) {
            (Some(paused), None) if paused.is_paused => {
                if begun.is_fallback != paused.is_fallback {
                    return Err("another voice goes on after a pause");
                }
                paused
            }
            (None, Some(failed)) => {
                if failed.is_fallback || !begun.is_fallback {
                    return Err("the voice that failed is tried again");
                }
                failed
            }
            (None, None) => {
                let is_next = self
                    .waiting
                    .first()
                    .is_some_and(|(_, it)| *it == begun.text);
                if !is_next || begun.is_fallback {
                    return Err("something is read that nobody wanted to say");
                }
                (begun.number, _) = self.waiting.remove(0);
                if begun.sentence != 1 {
                    return Err("a text does not begin with its first sentence");
                }
                self.reading = Some(begun);
                return Ok(());
            }
            _ => return Err("two speeches at once"),
        };
        if (&before.text, before.sentence) != (&begun.text, begun.sentence) {
            return Err("a text does not go on where it stopped");
        }
        (begun.number, begun.is_heard) = (before.number, before.is_heard);
        (begun.heard, begun.asked) = (before.heard, before.asked);
        self.reading = Some(begun);
        Ok(())
    }

    /// A text is over before its end. What waits behind it is only over if it is shown.
    fn check_stopped(
        &mut self,
        stopped: &Reading,
        is_by_key: bool,
        effects: &[Effect],
    ) -> Result<(), Broken> {
        let mut notices = effects.iter().filter_map(|it| match it {
            Effect::Emit(Event::Notice { text, .. }) => Some(text),
            _ => None,
        });
        let is_shown = notices.any(|it| {
            let waited = self.waiting.iter().map(|(_, text)| text);
            let mut texts = waited.chain([&stopped.text]);
            it.starts_with("The voice failed") && texts.all(|text| it.contains(text))
        });
        if is_shown {
            let waited = std::mem::take(&mut self.waiting).into_iter();
            let waited = waited.map(|(number, _)| number);
            self.over.push(Over {
                texts: waited.chain([stopped.number]).collect(),
                has_failed: true,
            });
        }
        let mut notices = effects.iter().filter_map(|it| match it {
            Effect::Emit(Event::Notice { text, .. }) => Some(text),
            _ => None,
        });
        let is_on_screen = is_by_key && notices.any(|it| it.contains(&stopped.text));
        let is_unwanted = has_cue(effects, State::Cancelled);
        let is_answered = (stopped.is_paused || is_by_key) && stopped.is_heard;
        match is_shown || is_on_screen || is_unwanted || is_answered {
            true => Ok(()),
            false => Err("an answer is dropped that nobody has heard"),
        }
    }
}
