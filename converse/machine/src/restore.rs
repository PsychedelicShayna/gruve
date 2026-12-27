//! What is left of a conversation after GRUVE was restarted.
//!
//! What was decided is taken from what the machine itself had published, so nothing is decided a
//! second time. What was said is taken from the answers of the recogniser. Nothing is sent: an order
//! that was under way is kept, and the person decides.

use std::collections::BTreeMap;

use gruve_events::{
    Began, Command, Cue, EarState, Effect, Ending, Envelope, Event, KeptWhy, News, Outcome,
    Problem, Rest, SegId, Stage, Timer, Tool, UttId, Words, WorkerId,
};

use crate::attempts::Origin;
use crate::capture::{Asked, MissingEnd, Spoken};
use crate::ear::NewSpeech;
use crate::notices::TRY_AGAIN;
use crate::phrases::{Meaning, understand, wants_words};
use crate::restart::Fresh;
use crate::turn::Untold;
use crate::utterance::{Kept, Utterance, is_gone};
use crate::workers::Worker;
use crate::{Limits, Machine};

/// What the journal says about the end of a worker that died with GRUVE.
const LOST: &str = "It was lost when GRUVE restarted.";

/// What has to be known only while the journal is read.
#[derive(Default)]
struct Reading {
    /// The last input that arrived with its final text.
    typed: Option<String>,
    /// What workers brought back, as long as the assistant may not know it.
    untold: Vec<News>,
    /// The prompt that the assistant accepted last: the event that told it, and the event for which
    /// it was sent.
    accepted: Option<(u64, u64)>,
    /// Workers that the assistant wanted to stop. Whether the call was refused is not in the
    /// journal. Only the end of the worker tells it.
    unwanted: Vec<WorkerId>,
    /// The event for which the fresh conversation was wanted.
    fresh_since: Option<u64>,

    /// The utterance that new speech belongs to.
    speaker: Option<UttId>,
    /// Speech that is going on and belongs to no utterance yet.
    overheard: Option<NewSpeech>,
    last_words: Vec<LastWords>,
    /// The oldest first.
    untold_ends: BTreeMap<UttId, Vec<UntoldEnd>>,
    misheard: Vec<Misheard>,
    /// The newest sample at every event.
    samples: BTreeMap<u64, u64>,
    is_mic_up: bool,
    /// While somebody dictates, the sample with which that began. It ends what they said to GRUVE.
    dictated_from: Option<u64>,
    is_pc_playing: bool,
    is_voice_audible: bool,
    /// Speech that began before this sample may still be a sound of this PC that is over.
    sound_until: u64,
}

/// The key or a lost microphone ended an utterance, and nobody had told yet whether somebody still spoke.
struct LastWords {
    utt: UttId,
    /// The event with which the key was pressed.
    seq: u64,
    /// They began before this sample.
    until: u64,
    /// The key began the next one at this sample. Whatever begins later is a part of that.
    next_from: Option<u64>,
    /// GRUVE did not wait for them any longer. They still belong to no other utterance.
    is_given_up: bool,
}

impl LastWords {
    /// Whatever begins at this sample or later is no part of it.
    fn find_end(&self) -> u64 {
        self.next_from.unwrap_or(self.until).min(self.until)
    }
}

/// Up to which sample an answer about a whole recording is about words that nobody has told of, if
/// it was asked for at this event or later.
struct UntoldEnd {
    since_seq: u64,
    until: u64,
}

/// Words from before the key press were taken for a part of an utterance.
struct Misheard {
    utt: UttId,
    /// The events with which GRUVE learned of them, and that they were over too early. Whoever was
    /// asked for the whole recording in between has heard them too.
    from_seq: u64,
    until_seq: u64,
}

impl Reading {
    /// GRUVE died here. Whoever listens tells it anew what can be heard.
    fn listen_anew(&mut self) {
        self.dictated_from = None;
        self.is_pc_playing = false;
        self.is_voice_audible = false;
        self.sound_until = 0;
        self.overheard = None;
        self.speaker = None;
        self.last_words.clear();
    }

    /// Everything that began before the end of this utterance has been told.
    fn know_last_words_of(&mut self, utt: UttId) {
        if let Some(place) = self.last_words.iter().position(|it| it.utt == utt) {
            self.last_words.drain(..=place);
        }
    }

    /// Nobody waits any longer to be told of them. Returns whether anybody did, and which event ended
    /// the utterance.
    fn give_up_last_words_of(&mut self, utt: UttId) -> Option<u64> {
        let mut waiting = self.last_words.iter_mut().filter(|it| !it.is_given_up);
        let last_words = waiting.find(|it| it.utt == utt)?;
        last_words.is_given_up = true;
        Some(last_words.seq)
    }

    /// The recordings that the key has ended a moment ago, while what is heard now can still be in them.
    fn list_still_recorded(&self, sample: u64) -> Vec<UttId> {
        if !self.is_mic_up {
            return Vec::new();
        }
        let ended = self.last_words.iter();
        let ended = ended.filter(|it| sample < it.find_end());
        ended.map(|it| it.utt).collect()
    }

    /// The same as what the machine finds when it asks.
    fn find_untold_end(&self, utt: UttId, asked: u64) -> u64 {
        let ends = self.untold_ends.get(&utt);
        let end = ends.and_then(|it| it.iter().rfind(|it| it.since_seq <= asked));
        end.map_or(0, |it| it.until)
    }

    /// Whether the machine has forgotten that it asked for the whole recording with this event.
    fn is_forgotten(&self, utt: UttId, asked: u64) -> bool {
        let mut misheard = self.misheard.iter().filter(|it| it.utt == utt);
        misheard.any(|it| it.from_seq < asked && asked < it.until_seq)
    }

    /// Whether what is said now may be from this PC.
    fn is_over_sound(&self) -> bool {
        self.is_pc_playing || self.is_voice_audible
    }

    /// Only what workers brought back is worth telling after the matter itself is over.
    fn keep_results(&mut self) {
        let is_result = |news: &News| matches!(news, News::Worker { .. });
        self.untold.retain(is_result);
    }
}

/// Whether the assistant may have received the order.
fn may_have_arrived(utterance: &Utterance) -> bool {
    matches!(utterance.stage, Stage::Sending | Stage::Sent)
}

/// The same answers lead to the same text again. If they do not, it is recognised once more.
fn remember_final_text(utterance: &mut Utterance, seq: u64) {
    let spoken = utterance.spoken.as_ref().filter(|it| !it.is_final);
    if let Some(text) = spoken.and_then(Spoken::choose_text) {
        utterance.settle_on(&text, seq);
    }
}

/// GRUVE died while this order was under way.
fn interrupt(utterance: &mut Utterance, is_over_sound: bool, sample: u64) {
    utterance.resend |= may_have_arrived(utterance);
    let is_being_spoken = utterance.stage == Stage::Collecting;
    if let Some(spoken) = &mut utterance.spoken {
        spoken.cut_off(sample);
        if is_being_spoken {
            spoken.expect_unknown_words(utterance.utt, is_over_sound, sample);
        }
    }
}

impl Machine {
    /// Rebuilds the state from everything that the journal still knows, in order. `orders` are the
    /// utterances whose recording or text still exists. The journal can have missed the events of
    /// the last ones. The effects belong to no step, and come before the first one.
    pub fn restore(
        journal: &[Envelope],
        orders: &[UttId],
        limits: Limits,
    ) -> (Machine, Vec<Effect>) {
        let (mut machine, mut reading) = Machine::read(journal, orders, limits);
        machine.take_stock(orders, &mut reading);
        machine.note_what_commands_mean();
        let effects = machine.take_effects();
        (machine, effects)
    }

    /// The state before anything was made of the end of GRUVE.
    fn read(journal: &[Envelope], orders: &[UttId], limits: Limits) -> (Machine, Reading) {
        let mut machine = Machine::new(limits);
        let mut reading = Reading::default();

        for utt in orders {
            machine.numbers.continue_after_utterance(*utt);
        }
        for envelope in journal {
            machine.seq = envelope.seq;
            machine.now_ms = envelope.mono_ms;
            machine.sample = envelope.audio;
            machine.note_when_it_came();
            reading.samples.insert(envelope.seq, envelope.audio);
            machine.numbers.continue_after(&envelope.event);
            machine.remember(envelope, &mut reading);
            machine.remember_untold_ends(envelope, &mut reading);
        }
        (machine, reading)
    }

    /// Repeats what the event says that the machine did, without doing it again.
    fn remember(&mut self, envelope: &Envelope, reading: &mut Reading) {
        let asked_by = envelope.cause.unwrap_or(envelope.seq);
        self.remember_sound(&envelope.event, reading);
        self.remember_speech(envelope, reading);

        match &envelope.event {
            Event::Typed { text } | Event::Addressed { text, .. } => {
                reading.typed = Some(text.clone())
            }
            Event::User {
                command: Command::Stop,
            }
            | Event::UttEnded {
                ending: Ending::Command(Command::Stop),
                ..
            } => {
                reading.keep_results();
                self.remember_stopped_workers(reading, |_| true);
            }
            Event::NewSessionWanted => {
                reading.fresh_since = Some(asked_by);
                self.remember_fresh_conversation(reading);
            }
            Event::NewSessionDone { ok: true }
                if reading.fresh_since.is_some_and(|seq| seq <= asked_by) =>
            {
                self.turn.fresh = Fresh::NotWanted;
            }

            Event::UttBegan { utt, began, from } => {
                let typed = reading.typed.take().unwrap_or_default();
                self.remember_utterance(*utt, *began, *from, asked_by, &typed);
                self.remember_sound_at_beginning(*utt, reading);
                if !began.has_transcript() {
                    for ended in &mut reading.last_words {
                        ended.next_from.get_or_insert(self.sample);
                    }
                    self.remember_speaker(*utt, reading);
                }
            }
            Event::UttReopened { utt } => {
                if let Some(spoken) = self.find_spoken(*utt) {
                    spoken.take_back_end();
                }
                self.remember_speaker(*utt, reading);
            }
            Event::UttEnded {
                utt,
                ending: Ending::Key | Ending::MicLost,
            } => {
                let latest = self.count_latest_sample();
                reading.last_words.push(LastWords {
                    utt: *utt,
                    seq: asked_by,
                    until: reading.dictated_from.map_or(latest, |it| it.min(latest)),
                    next_from: None,
                    is_given_up: false,
                });
            }
            Event::TimerFired {
                timer: Timer::Heard(utt),
                ..
            } => {
                reading.know_last_words_of(*utt);
            }
            Event::TimerFired {
                timer: Timer::Settle(utt),
                ..
            } => {
                self.give_up_remembered_words(reading, *utt);
                let sample = self.sample;
                if let Some(spoken) = self.find_spoken(*utt) {
                    spoken.stop_waiting_for_ends(sample);
                }
            }
            Event::Shaped { utt, text } => {
                let is_awaited = |it: &Spoken| it.shaping == Some(asked_by);
                let utterance = self.utterances.find_open(*utt);
                let is_theirs = |it: &&mut Utterance| it.spoken.as_ref().is_some_and(is_awaited);
                if let Some(utterance) = utterance.filter(is_theirs) {
                    utterance.cleaned = Some(text.clone());
                }
            }
            Event::UttStage { utt, stage } => {
                self.remember_stage(*utt, *stage, asked_by);
                // An order brings along which ones before it did not arrive. News does not.
                let is_confirmed =
                    |(seq, _): &(u64, u64)| *stage == Stage::Sent && *seq == asked_by;
                if let Some((_, sent_seq)) = reading.accepted.filter(is_confirmed) {
                    for kept in &mut self.utterances.kept {
                        kept.is_mentioned |= kept.since_seq <= sent_seq;
                    }
                }
            }
            Event::UttRest { utt, rest } => self.remember_rest(*utt, *rest, asked_by, reading),
            Event::RunOpen { open } => {
                self.run.open = *open;
                if !open {
                    // While a worker of this conversation runs, only "stop" can end the work.
                    self.remember_stopped_workers(reading, |is_from_before| !is_from_before);
                }
            }
            // Only a restart has something to say without a cause.
            Event::Notice { .. } if envelope.cause.is_none() => reading.listen_anew(),
            Event::Held { report } => {
                self.held = report.clone();
                if report.is_some() {
                    self.held_seq = asked_by;
                }
            }

            Event::WorkerBegan { worker, kind, .. } => {
                self.remember_job(*worker, *kind, asked_by);
            }
            Event::ToolCall {
                tool:
                    Tool::Delegate {
                        worker: Some(id),
                        stop: true,
                        ..
                    },
                ..
            } => reading.unwanted.push(*id),
            Event::WorkerDone {
                worker: id,
                outcome: Outcome::Stopped,
                ..
            } if reading.unwanted.contains(id) => self.workers.retain(|worker| worker.id != *id),
            Event::WorkerDone {
                worker,
                outcome,
                report,
                aloud,
            } => {
                let news = match envelope.cause {
                    Some(job) => {
                        self.remember_result(*worker, job, *outcome, report, aloud.as_deref())
                    }
                    // Only a restart ends a worker without a job.
                    None => self.remember_lost_worker(*worker),
                };
                reading.untold.extend(news);
            }

            Event::PromptAccepted { .. } => {
                reading.accepted = Some((envelope.seq, asked_by));
                if reading.fresh_since.is_some_and(|seq| seq < asked_by) {
                    self.turn.fresh = Fresh::NotWanted;
                }
            }
            Event::ResultsTold => reading.untold.clear(),
            _ => {}
        }
    }

    /// What was asked for at this event already goes by them.
    fn remember_untold_ends(&self, envelope: &Envelope, reading: &mut Reading) {
        let since_seq = envelope.cause.unwrap_or(envelope.seq);
        let kept = self.utterances.kept.iter().map(|it| &it.utterance);
        let all = self.utterances.open.iter().chain(kept);
        let mut before = std::mem::take(&mut reading.untold_ends);
        for utt in all.filter(|it| it.spoken.is_some()).map(|it| it.utt) {
            let ended = reading.last_words.iter().find(|it| it.utt == utt);
            let until = ended.map_or(0, LastWords::find_end);
            let mut ends = before.remove(&utt).unwrap_or_default();
            if ends.last().map_or(0, |it| it.until) != until {
                ends.push(UntoldEnd { since_seq, until });
            }
            reading.untold_ends.insert(utt, ends);
        }
    }

    /// GRUVE did not wait for them any longer, and asked for the whole recording.
    fn give_up_remembered_words(&mut self, reading: &mut Reading, utt: UttId) {
        let known_until = self.find_spoken(utt).map(|it| it.known_until());
        let missing_end =
            known_until.and_then(|it| self.miss_last_words(reading, utt, it, self.seq));
        if let Some((spoken, missing_end)) = self.find_spoken(utt).zip(missing_end) {
            spoken.miss_end(missing_end);
        }
    }

    /// The same as when the machine stops waiting for them.
    fn miss_last_words(
        &self,
        reading: &mut Reading,
        utt: UttId,
        known_until: u64,
        since_seq: u64,
    ) -> Option<MissingEnd> {
        let last_seq = reading.give_up_last_words_of(utt)?;
        Some(MissingEnd {
            since_seq,
            last_seq,
            is_over_sound: reading.is_over_sound() || known_until < reading.sound_until,
        })
    }

    /// If nobody had noticed the last words yet when it came to rest, only an answer about the whole
    /// recording can complete it.
    fn note_missing_end(&self, utterance: &mut Utterance, reading: &mut Reading) {
        let (utt, seq) = (utterance.utt, self.seq + 1);
        if let Some(spoken) = &mut utterance.spoken {
            let missing_end = self.miss_last_words(reading, utt, spoken.known_until(), seq);
            spoken.missing_end = missing_end.or(spoken.missing_end);
        }
    }

    /// Whether this PC may have spoken into the words of the person.
    fn remember_sound(&mut self, event: &Event, reading: &mut Reading) {
        let was_over_sound = reading.is_over_sound();
        if was_over_sound {
            reading.sound_until = self.sample + self.count_lingering_samples();
        }
        match event {
            // It can only come up twice if GRUVE died in between.
            Event::MicUp { .. } if reading.is_mic_up => reading.listen_anew(),
            Event::MicUp { .. } => {
                reading.is_mic_up = true;
                for ended in &mut reading.last_words {
                    ended.until = ended.until.min(self.sample);
                }
            }
            Event::Dictation { active: true } => {
                let from = self.count_latest_sample();
                reading.dictated_from.get_or_insert(from);
            }
            Event::Dictation { active: false } => reading.dictated_from = None,
            Event::PcAudio { playing } => reading.is_pc_playing = *playing,
            Event::VoiceAudible { audible } => reading.is_voice_audible = *audible,
            _ => {}
        }
        if let Event::PcAudio { playing: true } | Event::VoiceAudible { audible: true } = event {
            if let Some(overheard) = &mut reading.overheard {
                overheard.is_over_sound = true;
            }
            let still_recorded = reading.list_still_recorded(self.sample);
            self.note_sound_over_speech(&still_recorded);
        }
    }

    /// What was said, and what the recogniser made of it.
    fn remember_speech(&mut self, envelope: &Envelope, reading: &mut Reading) {
        match &envelope.event {
            Event::Ear { state, .. } if *state != EarState::Capturing => reading.speaker = None,
            Event::MicDown { .. } => {
                reading.is_mic_up = false;
                reading.overheard = None;
                for utt in self
                    .utterances
                    .open
                    .iter()
                    .map(|it| it.utt)
                    .collect::<Vec<_>>()
                {
                    self.give_up_remembered_words(reading, utt);
                }
                for spoken in self
                    .utterances
                    .open
                    .iter_mut()
                    .filter_map(|it| it.spoken.as_mut())
                {
                    spoken.cut_off(self.sample);
                }
            }
            Event::SpeechStart { seg, sample } => {
                let (seq, noticed_seq) = self.find_place_of(*sample);
                let mut speech = NewSpeech {
                    seg: *seg,
                    seq,
                    told_seq: envelope.seq,
                    noticed_seq,
                    from: *sample,
                    // Every question is gone.
                    asked: None,
                    is_over_sound: reading.is_over_sound() || *sample < reading.sound_until,
                    // This only matters for taking back what was ordered, and that is over.
                    is_place_unclear: false,
                    // And this only for a "yes" to one of those questions.
                    may_be_dictated: false,
                };
                let is_theirs = |it: &LastWords| *sample < it.find_end();
                let place = reading.last_words.iter().position(is_theirs);
                // They can also belong to any one before that.
                let earlier = &reading.last_words[..place.unwrap_or(reading.last_words.len())];
                for ended in earlier.iter().filter(|it| *sample < it.until) {
                    if let Some(spoken) = self.utterances.find_unsent_speech(ended.utt) {
                        spoken.maybe_its_end.push(*seg);
                    }
                }
                if let Some(ended) = place.map(|it| &reading.last_words[it]) {
                    speech.noticed_seq = speech.noticed_seq.min(ended.seq);
                    return self.remember_last_words(ended.utt, speech);
                }
                match reading.speaker.and_then(|utt| self.find_spoken(utt)) {
                    Some(spoken) => spoken.add_segment(speech),
                    None => reading.overheard = Some(speech),
                }
            }
            Event::SpeechEnd { seg, to, .. } => {
                reading.overheard.take_if(|it| it.seg == *seg);
                if let Some(utt) = self.find_speaker_of(*seg) {
                    self.remember_end_of_words(utt, *seg, *to, reading);
                }
            }
            Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } => {
                if let Some(utt) = self.find_speaker_of(*seg) {
                    self.remember_answer(utt, envelope, reading);
                }
            }
            Event::TextWhole { utt, .. } | Event::TextWholeFailed { utt, .. } => {
                self.remember_answer(*utt, envelope, reading);
            }
            _ => {}
        }
    }

    /// They began before the key ended this utterance.
    fn remember_last_words(&mut self, utt: UttId, speech: NewSpeech) {
        let is_kept = self.utterances.is_kept(utt);
        if !is_kept && !self.can_reopen(utt) {
            return;
        }
        let spoken = self.utterances.find_unsent_speech(utt);
        if let Some(spoken) = spoken.filter(|it| !is_kept || it.is_end_unheard()) {
            spoken.add_segment(speech);
        }
    }

    fn remember_end_of_words(&mut self, utt: UttId, seg: SegId, to: u64, reading: &mut Reading) {
        // What was asked for then shows by its answers.
        let spoken = self.utterances.find_unsent_speech(utt);
        if let Some(from_seq) = spoken.and_then(|it| it.remember_end(seg, to)) {
            reading.misheard.push(Misheard {
                utt,
                from_seq,
                until_seq: self.seq,
            });
        }
    }

    fn remember_answer(&mut self, utt: UttId, envelope: &Envelope, reading: &Reading) {
        let Some(spoken) = self.utterances.find_unsent_speech(utt) else {
            return;
        };
        let (asked, sample) = (envelope.cause, self.sample);
        let counting = asked.filter(|it| !reading.is_forgotten(utt, *it));
        if let Some(seq) = counting {
            let asked = Asked {
                seq,
                ms: 0,
                sample: reading.samples.get(&seq).copied().unwrap_or(sample),
            };
            spoken.remember_request(asked, reading.find_untold_end(utt, seq));
        }
        match &envelope.event {
            Event::TextSegment {
                seg,
                rev,
                text,
                last,
                witness,
            } => match last {
                true => spoken.remember_text(*seg, *rev, text, *witness),
                false => spoken.remember_draft(*seg, *rev, text, *witness),
            },
            Event::TextWhole { text, .. } => {
                asked
                    .into_iter()
                    .for_each(|it| spoken.remember_whole(it, text, sample));
            }
            _ => {}
        }
    }

    /// Whoever speaks to this order is not talked over any more.
    fn remember_speaker(&mut self, utt: UttId, reading: &mut Reading) {
        reading.speaker = Some(utt);
        if let Some((spoken, speech)) = self.find_spoken(utt).zip(reading.overheard.take()) {
            spoken.add_segment(speech);
        }
    }

    fn remember_fresh_conversation(&mut self, reading: &mut Reading) {
        self.turn.fresh = Fresh::Wanted;
        // The idle ones went with that conversation. Nobody has to stop them once more.
        self.workers.retain(|it| it.is_running());
        self.leave_workers_behind();
        for kept in &mut self.utterances.kept {
            kept.is_mentioned = true;
        }
        reading.keep_results();
        for news in &mut reading.untold {
            if let News::Worker { from_before, .. } = news {
                *from_before = true;
            }
        }
    }

    // Orders

    fn remember_utterance(
        &mut self,
        utt: UttId,
        began: Began,
        from: u64,
        ordered_seq: u64,
        typed: &str,
    ) {
        let mut utterance = Utterance::new(utt, began, ordered_seq);
        if began.has_transcript() {
            utterance.raw = match understand(typed) {
                Meaning::FreshThen(first_order) => first_order.to_owned(),
                _ => typed.trim().to_owned(),
            };
        } else {
            utterance.stage = Stage::Collecting;
            utterance.spoken = Some(Spoken::new(from, self.sample, self.count_latest_sample()));
        }
        self.utterances.open.push(utterance);
    }

    fn remember_sound_at_beginning(&mut self, utt: UttId, reading: &Reading) {
        let is_over_sound = reading.is_over_sound() || self.sample < reading.sound_until;
        if let Some(spoken) = self.find_spoken(utt) {
            spoken.is_over_sound = is_over_sound;
        }
    }

    /// A kept order enters a stage when it goes out again.
    fn remember_stage(&mut self, utt: UttId, stage: Stage, asked_by: u64) {
        if let Some(kept) = self.utterances.take_kept(utt) {
            self.utterances.open.push(Utterance {
                resend: kept.may_have_run(),
                ordered_seq: asked_by,
                ..kept.utterance
            });
        }
        let Some(utterance) = self.utterances.find_open(utt) else {
            return;
        };
        utterance.stage = stage;
        match stage {
            Stage::Collecting | Stage::Settling => utterance.forget_text(),
            Stage::Checking => remember_final_text(utterance, asked_by),
            Stage::Sending => {
                let spoken = utterance.spoken.as_mut();
                spoken.into_iter().for_each(|it| it.opens_fresh = None);
            }
            Stage::Sent => {}
        }
    }

    fn remember_rest(&mut self, utt: UttId, rest: Rest, asked_by: u64, reading: &mut Reading) {
        let kept = self.utterances.take_kept(utt).map(|kept| kept.utterance);
        let was_kept = kept.is_some();
        let Some(mut utterance) = self.utterances.take_open(utt).or(kept) else {
            return;
        };
        if let Some(spoken) = &mut utterance.spoken {
            self.utterances.forget_noises(&spoken.list_noises());
            // Whatever comes back from cleaning up is too late.
            spoken.shaping = None;
        }
        // The last words of a kept one can still come, and then they belong to no other. If it is dropped
        // by hand, whoever goes on speaking may mean the next one.
        let is_over = match was_kept {
            true => rest == Rest::Dropped && reading.is_mic_up,
            false => is_gone(rest, utterance.stage),
        };
        if is_over {
            reading.last_words.retain(|it| it.utt != utt);
        }
        if let Rest::Kept(why) = rest {
            self.note_missing_end(&mut utterance, reading);
            if why == KeptWhy::Restarted {
                interrupt(&mut utterance, reading.is_over_sound(), self.sample);
            }
            utterance.kept_seq.get_or_insert(asked_by);
            let kept = Kept::new(utterance, why, asked_by);
            self.utterances.kept.push(kept);
        }
    }

    // Workers

    /// Nobody is told of their end by the assistant, but it learns it with the next order.
    fn remember_stopped_workers(&mut self, reading: &mut Reading, is_meant: impl Fn(bool) -> bool) {
        let is_stopped = |it: &Worker| it.is_running() && is_meant(it.is_from_before);
        let stopped = self.workers.iter().filter(|it| is_stopped(it));
        let news = stopped.map(|it| News::Worker {
            worker: it.id,
            outcome: Outcome::Stopped,
            report: String::new(),
            aloud: None,
            from_before: it.is_from_before,
        });
        reading.untold.extend(news);
        self.workers.retain(|it| !is_stopped(it));
    }

    fn remember_lost_worker(&mut self, id: WorkerId) -> Option<News> {
        let place = self.workers.iter().position(|worker| worker.id == id)?;
        self.workers.remove(place);
        Some(News::LostInRestart { worker: id })
    }

    /// The journal learns it too, so that nobody waits for them and the next restart knows.
    fn give_up_running_workers(&mut self, reading: &mut Reading) -> bool {
        let running = self.workers.iter().filter(|worker| worker.is_running());
        let lost: Vec<_> = running.map(|worker| worker.id).collect();
        self.workers.retain(|worker| !worker.is_running());
        // Their programs are gone, but what they left for reading aloud is still there.
        for worker in &mut self.workers {
            worker.is_from_before = true;
        }
        for worker in &lost {
            self.emit(Event::WorkerDone {
                worker: *worker,
                outcome: Outcome::Failed,
                report: LOST.to_owned(),
                aloud: None,
            });
            reading.untold.push(News::LostInRestart { worker: *worker });
        }
        !lost.is_empty()
    }

    // Taking stock

    /// Everything that was under way died with GRUVE.
    fn take_stock(&mut self, orders: &[UttId], reading: &mut Reading) {
        let has_lost_workers = self.give_up_running_workers(reading);
        let was_busy = self.run.open || self.utterances.any_open() || has_lost_workers;
        let is_any_kept = self.keep_orders(orders, reading);
        let untold = std::mem::take(&mut reading.untold).into_iter();
        self.turn.unsent_news = untold
            .map(|news| Untold {
                news,
                origin: Origin::default(),
                wakes: false,
                carried_by: None,
            })
            .collect();
        if reading.is_voice_audible {
            self.emit(Event::VoiceAudible { audible: false });
        }
        if !was_busy {
            return;
        }

        if self.run.open {
            self.run.open = false;
            self.emit(Event::RunOpen { open: false });
        }
        let (text, hint) = match is_any_kept {
            true => (
                "GRUVE was restarted. What was not done yet is kept.",
                Some(TRY_AGAIN),
            ),
            false => ("GRUVE was restarted in the middle of the work.", None),
        };
        self.complain(Cue::ErrorEngine, Problem::Unknown, text.to_owned(), hint);
    }

    /// Without its recording or text, an order cannot go out any more. Returns whether any order that
    /// was under way is kept.
    fn keep_orders(&mut self, orders: &[UttId], reading: &mut Reading) -> bool {
        let kept = std::mem::take(&mut self.utterances.kept);
        let (kept, gone): (Vec<_>, Vec<_>) = kept
            .into_iter()
            .partition(|kept| orders.contains(&kept.utterance.utt));
        self.utterances.kept = kept;
        for kept in gone {
            self.emit(Event::UttRest {
                utt: kept.utterance.utt,
                rest: Rest::Dropped,
            });
        }

        let mut is_any_kept = false;
        for mut utterance in std::mem::take(&mut self.utterances.open) {
            let utt = utterance.utt;
            let rest = match orders.contains(&utt) {
                true => Rest::Kept(KeptWhy::Restarted),
                false => Rest::Dropped,
            };
            self.emit(Event::UttRest { utt, rest });
            if let Rest::Kept(why) = rest {
                is_any_kept = true;
                self.note_missing_end(&mut utterance, reading);
                interrupt(&mut utterance, reading.is_over_sound(), self.sample);
                let kept = Kept::new(utterance, why, self.seq);
                self.utterances.kept.push(kept);
            }
        }

        for kept in &mut self.utterances.kept {
            if wants_words(&kept.utterance.raw) {
                kept.utterance.words = Words::Required;
            }
            if let Some(spoken) = &mut kept.utterance.spoken {
                spoken.give_up_awaited_text(self.sample);
            }
        }
        is_any_kept
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::player::Player;

    const TRACES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/converse/traces");

    /// What both must know about every recording that can still be sent.
    fn describe(machine: &Machine, steps: &[u64]) -> Vec<String> {
        let open = machine.utterances.open.iter();
        let kept = machine.utterances.kept.iter().map(|it| &it.utterance);
        let unsent = open.chain(kept).filter(|it| it.stage != Stage::Sent);
        let spoken = unsent.filter_map(|it| Some((it.utt, it.spoken.as_ref()?)));
        let facts = spoken.map(|(utt, it)| (utt, it.list_facts(steps)));
        let facts =
            facts.flat_map(|(utt, facts)| facts.into_iter().map(move |it| format!("{utt:?} {it}")));
        // Until there is a final text, anything can still be asked without a word in the journal.
        let open = machine.utterances.open.iter();
        let ready = open.filter(|it| matches!(it.stage, Stage::Checking | Stage::Sending));
        let spoken = ready.filter_map(|it| Some((it.utt, it.spoken.as_ref()?)));
        let texts = spoken.map(|(utt, it)| format!("{utt:?} {:?}", it.list_newest_texts()));
        facts.chain(texts).collect()
    }

    fn asks_for_everything(effect: &Effect) -> bool {
        matches!(effect, Effect::TranscribeWhole { .. })
    }

    /// The machine publishes only what it decides. The rest of what it knew about the words has to
    /// follow from the journal at any moment.
    #[test]
    fn the_journal_tells_what_the_machine_knew() {
        let mut count = 0;
        for entry in fs::read_dir(TRACES).unwrap() {
            let path = entry.unwrap().path();
            let trace = fs::read_to_string(&path).unwrap();
            // There, the machine that read the journal goes on, and says less than one that never
            // stopped.
            if trace.contains("\"restarts\":") {
                continue;
            }
            let Player { journal, asked, .. } = Player::play(&trace);
            let steps: Vec<_> = asked.keys().copied().collect();
            let mut machine = Machine::new(Limits::default());
            for (number, seq) in steps.iter().enumerate() {
                let envelope = &journal[*seq as usize - 1];
                let by = envelope.cause.and_then(|it| asked.get(&it));
                if matches!(envelope.event, Event::TextWhole { .. })
                    && by.is_some_and(|it| !it.iter().any(asks_for_everything))
                {
                    // Only a recording has an answer that nobody asked for. A journal is believed.
                    break;
                }
                machine.step(envelope);
                let next = steps.get(number + 1).map(|it| *it as usize - 1);
                let journal = &journal[..next.unwrap_or(journal.len())];
                let (read, reading) = Machine::read(journal, &[], Limits::default());

                let place = format!("{} after {} events", path.display(), journal.len());
                let asked = read.held_seq;
                let (known, read) = (describe(&machine, &steps), describe(&read, &steps));
                assert_eq!(read, known, "{place}");
                // What the assistant asked last decides whom "send it" is for.
                if machine.held.is_some() {
                    assert_eq!(asked, machine.held_seq, "{place}");
                }
                let last_words = reading.last_words.iter();
                let last_words =
                    last_words.map(|it| (it.utt, it.seq, it.until, it.next_from, it.is_given_up));
                assert_eq!(
                    last_words.collect::<Vec<_>>(),
                    machine.list_ended(),
                    "{place}"
                );
                count += 1;
            }
        }
        assert!(count > 1_000, "only {count} moments were compared");
    }
}
