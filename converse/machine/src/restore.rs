//! What is left of a conversation after GRUVE was restarted.
//!
//! What was decided is taken from what the machine itself had published, so nothing is decided a
//! second time. What was said is taken from the answers of the recogniser. Nothing is sent: an order
//! that was under way is kept, and the person decides.

use gruve_events::{
    Began, Command, Cue, EarState, Effect, Ending, Envelope, Event, KeptWhy, News, Outcome,
    Problem, Rest, Stage, Tool, UttId, Words, WorkerId,
};

use crate::attempts::Origin;
use crate::capture::Spoken;
use crate::ear::NewSpeech;
use crate::notices::TRY_AGAIN;
use crate::phrases::{Meaning, understand, wants_words};
use crate::restart::Fresh;
use crate::turn::Untold;
use crate::utterance::{Kept, Utterance};
use crate::workers::Worker;
use crate::{Limits, Machine};

/// What the journal says about the end of a worker that died with GRUVE.
const LOST: &str = "It was lost when GRUVE restarted.";

/// What has to be known only while the journal is read.
#[derive(Default)]
struct Reading {
    /// What was typed last, with the number of the event.
    typed: Option<(u64, String)>,
    /// What workers brought back, with the number of the event, as long as the assistant has not
    /// received it.
    untold: Vec<(u64, News)>,
    /// Workers that the assistant wanted to stop. Whether the call was refused is not in the
    /// journal. Only the end of the worker tells it.
    unwanted: Vec<WorkerId>,
    /// The event for which the fresh conversation was wanted.
    fresh_since: Option<u64>,

    /// The utterance that new speech belongs to.
    speaker: Option<UttId>,
    /// Speech that is going on and belongs to no utterance yet.
    overheard: Option<NewSpeech>,
    is_mic_up: bool,
    is_pc_playing: bool,
    /// When GRUVE's voice counts as silent if nothing more is heard of it. The journal does not say
    /// when it was stopped.
    voice_until_ms: Option<u64>,
}

impl Reading {
    /// GRUVE died here. Whoever listens tells it anew what can be heard.
    fn listen_anew(&mut self) {
        self.is_pc_playing = false;
        self.voice_until_ms = None;
        self.overheard = None;
        self.speaker = None;
    }

    /// Whether what is said now may be from this PC.
    fn is_over_sound(&self) -> bool {
        self.is_pc_playing || self.voice_until_ms.is_some()
    }

    /// The assistant knows what was told with a prompt that was sent for this event.
    fn note_told(&mut self, sent_seq: u64) {
        self.untold.retain(|(seq, _)| *seq > sent_seq);
    }

    /// Only what workers brought back is worth telling after the matter itself is over.
    fn keep_results(&mut self) {
        let is_result = |news: &News| matches!(news, News::Worker { .. });
        self.untold.retain(|(_, news)| is_result(news));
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
fn interrupt(utterance: &mut Utterance, is_over_sound: bool) {
    utterance.resend |= may_have_arrived(utterance);
    let is_being_spoken = utterance.stage == Stage::Collecting;
    if let Some(spoken) = &mut utterance.spoken {
        spoken.cut_off();
        spoken.give_up_awaited_text();
        if is_being_spoken {
            spoken.expect_unknown_words(utterance.utt, is_over_sound);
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
        let mut machine = Machine::new(limits);
        let mut reading = Reading::default();

        for utt in orders {
            machine.numbers.continue_after_utterance(*utt);
        }
        for envelope in journal {
            machine.seq = envelope.seq;
            machine.now_ms = envelope.mono_ms;
            machine.sample = envelope.audio;
            machine.numbers.continue_after(&envelope.event);
            machine.remember(envelope, &mut reading);
        }

        machine.take_stock(orders, &mut reading);
        machine.note_what_commands_mean();
        let effects = machine.take_effects();
        (machine, effects)
    }

    /// Repeats what the event says that the machine did, without doing it again.
    fn remember(&mut self, envelope: &Envelope, reading: &mut Reading) {
        let asked_by = envelope.cause.unwrap_or(envelope.seq);
        self.remember_sound(&envelope.event, reading);
        self.remember_speech(envelope, reading);

        match &envelope.event {
            Event::Typed { text } => reading.typed = Some((envelope.seq, text.clone())),
            Event::User {
                command: Command::Stop,
            }
            | Event::UttEnded {
                ending: Ending::Command(Command::Stop),
                ..
            } => {
                reading.keep_results();
                reading.voice_until_ms = None;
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
                let typed = reading.typed.take().filter(|(seq, _)| *seq == asked_by);
                self.remember_utterance(*utt, *began, *from, asked_by, typed);
                if *began != Began::Typed {
                    self.remember_speaker(*utt, reading);
                }
            }
            Event::UttReopened { utt } => self.remember_speaker(*utt, reading),
            Event::Shaped { utt, text } => {
                let is_awaited = |it: &Spoken| it.shaping == Some(asked_by);
                let utterance = self.utterances.find_open(*utt);
                let is_theirs = |it: &&mut Utterance| it.spoken.as_ref().is_some_and(is_awaited);
                if let Some(utterance) = utterance.filter(is_theirs) {
                    utterance.cleaned = Some(text.clone());
                }
            }
            Event::UttStage { utt, stage } => self.remember_stage(*utt, *stage, asked_by),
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
            Event::Held { report } => self.held = report.clone(),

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
                reading.untold.extend(news.map(|news| (self.seq, news)));
            }

            Event::PromptAccepted { .. } => {
                reading.note_told(asked_by);
                if reading.fresh_since.is_some_and(|seq| seq < asked_by) {
                    self.turn.fresh = Fresh::NotWanted;
                }
                for kept in &mut self.utterances.kept {
                    kept.is_mentioned |= kept.since_seq <= asked_by;
                }
            }
            _ => {}
        }
    }

    /// Whether this PC may have spoken into the words of the person.
    fn remember_sound(&mut self, event: &Event, reading: &mut Reading) {
        let stall_ms = self.limits.voice_stall.as_millis() as u64;
        reading.voice_until_ms = reading.voice_until_ms.filter(|it| self.now_ms < *it);
        match event {
            // It can only come up twice if GRUVE died in between.
            Event::MicUp { .. } if reading.is_mic_up => reading.listen_anew(),
            Event::MicUp { .. } => reading.is_mic_up = true,
            Event::PcAudio { playing } => reading.is_pc_playing = *playing,
            // It is silent while somebody speaks to GRUVE, and this was on its way before.
            Event::VoiceFirst { .. } if reading.speaker.is_none() => {
                reading.voice_until_ms = Some(self.now_ms + stall_ms);
            }
            Event::VoiceSentence { .. } if reading.voice_until_ms.is_some() => {
                reading.voice_until_ms = Some(self.now_ms + stall_ms);
            }
            Event::VoiceEnded { .. } | Event::VoiceFailed { .. } => {
                reading.voice_until_ms = None;
            }
            _ => {}
        }
        if reading.is_over_sound() {
            if let Some(overheard) = &mut reading.overheard {
                overheard.is_over_sound = true;
            }
            self.note_sound_over_speech();
        }
    }

    /// What was said, and what the recogniser made of it.
    fn remember_speech(&mut self, envelope: &Envelope, reading: &mut Reading) {
        match &envelope.event {
            Event::Ear { state, .. } if *state != EarState::Capturing => reading.speaker = None,
            Event::MicDown { .. } => {
                reading.is_mic_up = false;
                reading.overheard = None;
                for spoken in self
                    .utterances
                    .open
                    .iter_mut()
                    .filter_map(|it| it.spoken.as_mut())
                {
                    spoken.cut_off();
                }
            }
            Event::SpeechStart { seg, sample } => {
                let speech = NewSpeech {
                    seg: *seg,
                    seq: envelope.seq,
                    from: *sample,
                    // Every question is gone.
                    asked: None,
                    is_over_sound: reading.is_over_sound(),
                };
                match reading.speaker.and_then(|utt| self.find_spoken(utt)) {
                    Some(spoken) => spoken.remember_speech(speech),
                    None => reading.overheard = Some(speech),
                }
            }
            Event::SpeechEnd { seg, to, .. } => {
                reading.overheard.take_if(|it| it.seg == *seg);
                let speaker = self.find_speaker_of(*seg);
                if let Some(spoken) = speaker.and_then(|utt| self.find_spoken(utt)) {
                    spoken.remember_end(*seg, *to);
                    spoken.remember_request(envelope.seq);
                }
            }
            Event::TextSegment { seg, .. } | Event::TextFailed { seg, .. } => {
                if let Some(utt) = self.find_speaker_of(*seg) {
                    self.remember_answer(utt, envelope);
                }
            }
            Event::TextWhole { utt, .. } | Event::TextWholeFailed { utt, .. } => {
                self.remember_answer(*utt, envelope);
            }
            _ => {}
        }
    }

    fn remember_answer(&mut self, utt: UttId, envelope: &Envelope) {
        let Some(spoken) = self.utterances.find_unsent_speech(utt) else {
            return;
        };
        let asked = envelope.cause;
        asked.into_iter().for_each(|it| spoken.remember_request(it));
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
                    .for_each(|it| spoken.remember_whole(it, text));
            }
            _ => {}
        }
    }

    /// Whoever speaks to this order is not talked over any more.
    fn remember_speaker(&mut self, utt: UttId, reading: &mut Reading) {
        reading.speaker = Some(utt);
        reading.voice_until_ms = None;
        if let Some((spoken, speech)) = self.find_spoken(utt).zip(reading.overheard.take()) {
            spoken.remember_speech(speech);
        }
    }

    fn remember_fresh_conversation(&mut self, reading: &mut Reading) {
        self.turn.fresh = Fresh::Wanted;
        reading.voice_until_ms = None;
        self.leave_workers_behind();
        for kept in &mut self.utterances.kept {
            kept.is_mentioned = true;
        }
        reading.keep_results();
        for (_, news) in &mut reading.untold {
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
        typed: Option<(u64, String)>,
    ) {
        let mut utterance = Utterance::new(utt, began, ordered_seq);
        if began == Began::Typed {
            let text = typed.map(|(_, text)| text).unwrap_or_default();
            utterance.raw = match understand(&text) {
                Meaning::FreshThen(first_order) => first_order.to_owned(),
                _ => text.trim().to_owned(),
            };
        } else {
            utterance.stage = Stage::Collecting;
            utterance.spoken = Some(Spoken::new(from));
        }
        self.utterances.open.push(utterance);
    }

    /// A kept order enters a stage when it goes out again.
    fn remember_stage(&mut self, utt: UttId, stage: Stage, asked_by: u64) {
        if let Some(mut kept) = self.utterances.take_kept(utt) {
            if let Some(spoken) = kept
                .utterance
                .spoken
                .as_mut()
                .filter(|_| stage == Stage::Settling)
            {
                spoken.remember_request(asked_by);
            }
            self.utterances.open.push(Utterance {
                resend: kept.utterance.resend || kept.may_have_run(),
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

    fn remember_rest(&mut self, utt: UttId, rest: Rest, asked_by: u64, reading: &Reading) {
        let kept = self.utterances.take_kept(utt).map(|kept| kept.utterance);
        let Some(mut utterance) = self.utterances.take_open(utt).or(kept) else {
            return;
        };
        if let Some(spoken) = &mut utterance.spoken {
            // Whatever comes back from cleaning up is too late.
            spoken.shaping = None;
        }
        if let Rest::Kept(why) = rest {
            if why == KeptWhy::Restarted {
                interrupt(&mut utterance, reading.is_over_sound());
            }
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
        let news: Vec<_> = news.map(|news| (self.seq, news)).collect();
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
            let news = News::LostInRestart { worker: *worker };
            reading.untold.push((self.seq, news));
        }
        !lost.is_empty()
    }

    // Taking stock

    /// Everything that was under way died with GRUVE.
    fn take_stock(&mut self, orders: &[UttId], reading: &mut Reading) {
        let has_lost_workers = self.give_up_running_workers(reading);
        let was_busy = self.run.open || self.utterances.any_open() || has_lost_workers;
        let is_any_kept = self.keep_orders(orders, reading.is_over_sound());
        let untold = std::mem::take(&mut reading.untold).into_iter();
        self.turn.unsent_news = untold
            .map(|(_, news)| Untold {
                news,
                origin: Origin::default(),
                wakes: false,
                carried_by: None,
            })
            .collect();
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
    fn keep_orders(&mut self, orders: &[UttId], is_over_sound: bool) -> bool {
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
                interrupt(&mut utterance, is_over_sound);
                let kept = Kept::new(utterance, why, self.seq);
                self.utterances.kept.push(kept);
            }
        }

        for kept in &mut self.utterances.kept {
            if wants_words(&kept.utterance.raw) {
                kept.utterance.words = Words::Required;
            }
            if let Some(spoken) = &mut kept.utterance.spoken {
                spoken.give_up_awaited_text();
                spoken.shaping = None;
            }
        }
        is_any_kept
    }
}
