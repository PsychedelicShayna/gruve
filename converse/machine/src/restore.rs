//! What is left of a conversation after GRUVE was restarted.
//!
//! Only what the machine itself had published counts, so nothing is decided a second time.
//! Nothing is sent either: an order that was under way is kept, and the person decides.

use gruve_events::{
    Began, Command, Cue, Effect, Ending, Envelope, Event, KeptWhy, News, Outcome, Problem, Rest,
    SegId, Stage, Tool, UttId, Witness, WorkerId,
};

use crate::attempts::Origin;
use crate::capture::{KnownPiece, Spoken};
use crate::notices::TRY_AGAIN;
use crate::phrases::{Meaning, understand};
use crate::restart::Fresh;
use crate::turn::Untold;
use crate::utterance::{Kept, Utterance};
use crate::workers::Worker;
use crate::{Limits, Machine};

/// What the journal says about the end of a worker that died with GRUVE.
const LOST: &str = "It was lost when GRUVE restarted.";

/// A stretch of speech, as far as it is not published with the utterance.
struct Speech {
    seg: SegId,
    seq: u64,
    has_ended: bool,
    is_over_sound: bool,
    /// Who said it, by the newest final text.
    witness: Option<(u32, Witness)>,
}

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

    speeches: Vec<Speech>,
    is_pc_playing: bool,
    is_voice_playing: bool,
    /// The utterances that this PC may have spoken into.
    over_sound: Vec<UttId>,
}

impl Reading {
    /// This PC can be heard now, and whoever speaks may be drowned by it.
    fn note_sound(&mut self) {
        for speech in self.speeches.iter_mut().filter(|it| !it.has_ended) {
            speech.is_over_sound = true;
        }
    }

    fn find_speech(&mut self, seg: SegId) -> Option<&mut Speech> {
        self.speeches.iter_mut().find(|it| it.seg == seg)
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
                    // Whoever hears this order is not talked over any more.
                    reading.is_voice_playing = false;
                }
            }
            Event::UttText { utt, seg, text } => {
                let piece = reading.find_speech(*seg).map(|it| KnownPiece {
                    seg: *seg,
                    text: text.clone(),
                    began_seq: it.seq,
                    witness: it.witness.map_or(Witness::Unknown, |(_, witness)| witness),
                    is_over_sound: it.is_over_sound,
                });
                // Nobody knows any more who said it.
                let piece = piece.unwrap_or_else(|| KnownPiece {
                    seg: *seg,
                    text: text.clone(),
                    began_seq: envelope.seq,
                    witness: Witness::Unknown,
                    is_over_sound: true,
                });
                if let Some(spoken) = self.find_spoken(*utt) {
                    spoken.remember_piece(piece);
                }
            }
            Event::UttStage { utt, stage } => self.remember_stage(*utt, *stage, asked_by),
            Event::UttRest { utt, rest } => self.remember_rest(*utt, *rest, asked_by),
            Event::RunOpen { open } => {
                self.run.open = *open;
                if !open {
                    // While a worker of this conversation runs, only "stop" can end the work.
                    self.remember_stopped_workers(reading, |is_from_before| !is_from_before);
                }
            }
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
        match event {
            Event::PcAudio { playing } => reading.is_pc_playing = *playing,
            Event::VoiceFirst { .. } => reading.is_voice_playing = true,
            Event::VoiceEnded { .. } | Event::VoiceFailed { .. } => {
                reading.is_voice_playing = false;
            }
            Event::SpeechStart { seg, .. } => reading.speeches.push(Speech {
                seg: *seg,
                seq: self.seq,
                has_ended: false,
                is_over_sound: false,
                witness: None,
            }),
            Event::SpeechEnd { seg, .. } => {
                if let Some(speech) = reading.find_speech(*seg) {
                    speech.has_ended = true;
                }
            }
            Event::TextSegment {
                seg, rev, witness, ..
            } => {
                if let Some(speech) = reading.find_speech(*seg) {
                    let newest = speech.witness.filter(|(known, _)| known > rev);
                    speech.witness = newest.or(Some((*rev, *witness)));
                }
            }
            _ => {}
        }
        if reading.is_pc_playing || reading.is_voice_playing {
            reading.note_sound();
        }

        // Also a piece that has no text, because the whole recording can have words from it.
        let is_warned = reading.speeches.iter().any(|it| {
            let is_doubtful = it.witness.is_some_and(|(_, by)| by != Witness::Clear);
            it.is_over_sound || is_doubtful
        });
        if is_warned && let Some(utt) = self.find_newest_speaker() {
            if !reading.over_sound.contains(&utt) {
                reading.over_sound.push(utt);
            }
        }
        if self.find_newest_speaker().is_none() {
            reading.speeches.retain(|it| !it.has_ended);
        }
    }

    /// The utterance that is being recorded, or that may still go on.
    fn find_newest_speaker(&self) -> Option<UttId> {
        let mut open = self.utterances.open.iter();
        let is_spoken = |it: &&Utterance| it.spoken.is_some() && !may_have_arrived(it);
        open.rfind(is_spoken).map(|it| it.utt)
    }

    fn remember_fresh_conversation(&mut self, reading: &mut Reading) {
        self.turn.fresh = Fresh::Wanted;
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
        if let Some(kept) = self.utterances.take_kept(utt) {
            self.utterances.open.push(Utterance {
                resend: kept.utterance.resend || kept.may_have_run(),
                ordered_seq: asked_by,
                ..kept.utterance
            });
        }
        if let Some(utterance) = self.utterances.find_open(utt) {
            utterance.stage = stage;
        }
    }

    fn remember_rest(&mut self, utt: UttId, rest: Rest, asked_by: u64) {
        let kept = self.utterances.take_kept(utt).map(|kept| kept.utterance);
        let Some(mut utterance) = self.utterances.take_open(utt).or(kept) else {
            return;
        };
        if let Rest::Kept(why) = rest {
            if why == KeptWhy::Restarted {
                utterance.resend |= may_have_arrived(&utterance);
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
        let is_any_kept = self.keep_orders(orders, &reading.over_sound);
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
    fn keep_orders(&mut self, orders: &[UttId], over_sound: &[UttId]) -> bool {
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
                utterance.resend |= may_have_arrived(&utterance);
                let kept = Kept::new(utterance, why, self.seq);
                self.utterances.kept.push(kept);
            }
        }

        for kept in &mut self.utterances.kept {
            let utt = kept.utterance.utt;
            if let Some(spoken) = &mut kept.utterance.spoken {
                spoken.expect_unknown_words(utt, over_sound.contains(&utt));
            }
        }
        is_any_kept
    }
}
