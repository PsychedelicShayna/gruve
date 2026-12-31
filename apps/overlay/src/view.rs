//! What the overlay knows: everything it needs to draw any moment, built from the events.
//!
//! A change is planned when its event arrives. That includes what will happen later without
//! another event, such as a message that disappears after a while.

use gruve_events::{
    AskId, EarState, Envelope, Event, Line as StreamLine, Report, Rest, SegId, Snapshot, Stage,
    UttId, Witness,
};

use crate::{
    line::Line,
    motion::{GLIDE_MS, Motion, passed},
    status::{StatusLine, StatusRow, Tone, describe_sound, part_columns},
};

/// Speech that belongs to no utterance yet. A wake word may claim the last few pieces.
const UNCLAIMED_PIECES: usize = 8;

const NOTICE_MS: u64 = 8000;
const PARKED_MS: u64 = 6000;
/// Finished text stays this long after its last letter has settled.
const FINISHED_MS: u64 = 600;
const SOUND_NAME_MS: u64 = 1500;
/// Afterwards the sounds are familiar.
const NAMED_SOUNDS: u32 = 50;

/// A line with fewer letters has no room for a status line.
const FEWEST_COLUMNS: usize = 4;

const TEXT_FADES_MS: u64 = 140;
const PARKED_OPACITY: f32 = 0.5;

#[derive(Clone, Debug)]
struct Notice {
    status: StatusLine,
    until: u64,
}

/// A status line, or none, from one moment until the next one begins.
#[derive(Clone, Debug)]
pub(crate) struct PlannedStatus {
    pub begins: u64,
    /// The line before has gone by then.
    pub appears: u64,
    pub line: Option<StatusLine>,
}

impl PlannedStatus {
    /// How far it has appeared, if nothing replaces it.
    pub fn opacity_at(&self, now: u64) -> f32 {
        passed(now, self.appears, STATUS_FADES_MS)
    }
}

/// The meaning of the sound that was just heard.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SoundName {
    pub name: &'static str,
    pub since: u64,
    pub until: u64,
}

/// Everything the overlay knows about the conversation.
#[derive(Clone, Debug)]
pub struct View {
    pub(crate) line: Line,
    unclaimed: Line,
    /// Speech up to this piece belongs to earlier lines, or to none. Its late texts are ignored.
    left_behind: Option<SegId>,
    utt: Option<UttId>,
    /// A local wake can light the display well before it has accepted words.
    preview: bool,
    draft: bool,
    addressed: bool,
    custom_name: Option<String>,
    contextual: bool,
    hush_key: bool,
    phone_wake: bool,
    speaking: bool,
    stage: Option<Stage>,
    /// The number of the event with which the utterance went on after an ending.
    reopened_by: Option<u64>,
    is_parked: bool,
    dictating: bool,
    live_audio: Option<gruve_events::LiveIndicator>,
    pub(crate) captions: crate::captions::Captions,
    playing: bool,
    /// When the text goes, once that is known.
    text_until: Option<u64>,

    ear: EarState,
    window: Option<(u64, u64)>,
    held: Option<Report>,
    asks: Vec<(AskId, StatusLine)>,
    run_open: bool,
    notice: Option<Notice>,
    pub(crate) sound: Option<SoundName>,
    sounds_heard: u32,
    lines_begun: u32,

    // The plan of what is seen: the status lines, and the panel.
    statuses: Vec<PlannedStatus>,
    pub(crate) opacity: Motion,
    pub(crate) text_opacity: Motion,
    pub(crate) columns: Motion,
    /// 1 with room for text, 0 for the status line alone.
    pub(crate) text_room: Motion,
    pub(crate) status_rows: Motion,
}

impl View {
    /// A view with lines of this many letters, on which nothing has happened yet.
    pub fn new(columns: usize) -> View {
        let columns = columns.max(FEWEST_COLUMNS);
        View {
            line: Line::new(columns),
            unclaimed: Line::new(columns),
            left_behind: None,
            utt: None,
            preview: false,
            draft: false,
            addressed: false,
            custom_name: std::env::var("GRUVE_WAKE_LABEL")
                .ok()
                .filter(|name| !name.is_empty()),
            contextual: std::env::var("GRUVE_REPLY_WINDOW").is_ok_and(|mode| mode == "1"),
            hush_key: std::env::var("GRUVE_HUSH_KEY").is_ok_and(|mode| mode == "1"),
            phone_wake: std::env::var("GRUVE_PHONE_WAKE").is_ok_and(|mode| mode == "1"),
            speaking: false,
            stage: None,
            reopened_by: None,
            is_parked: false,
            dictating: false,
            live_audio: None,
            captions: crate::captions::Captions::new(columns),
            playing: false,
            text_until: None,
            ear: EarState::Asleep,
            window: None,
            held: None,
            asks: Vec::new(),
            run_open: false,
            notice: None,
            sound: None,
            sounds_heard: 0,
            lines_begun: 0,
            statuses: vec![PlannedStatus {
                begins: 0,
                appears: 0,
                line: None,
            }],
            opacity: Motion::resting(0.0),
            text_opacity: Motion::resting(0.0),
            columns: Motion::resting(columns as f32),
            text_room: Motion::resting(0.0),
            status_rows: Motion::resting(1.0),
        }
    }

    /// Takes in the next line of the stream. `now_ms` is on the clock of the stream.
    pub fn follow(&mut self, line: &StreamLine, now_ms: u64) {
        self.pass_time(now_ms);
        match line {
            StreamLine::Event(envelope) => self.take_in(envelope, now_ms),
            StreamLine::Snapshot { snapshot, .. } => self.start_over(snapshot, now_ms),
        }
        self.plan(now_ms);
    }

    /// Does what was planned for now. Call it before drawing a moment.
    pub fn pass_time(&mut self, now_ms: u64) {
        self.line.pass_time(now_ms);
    }

    /// How many lines have begun so far. With each, the picture goes to where the person is.
    pub fn lines_begun(&self) -> u32 {
        self.lines_begun
    }

    pub fn monitor(&self) -> Option<&str> {
        self.live_audio.as_ref()?.monitor.as_deref()
    }

    pub fn set_preview_width(&mut self, available: usize) {
        self.captions.set_columns(available.max(FEWEST_COLUMNS));
    }
    pub fn preview_width(&self) -> usize {
        self.captions.columns()
    }

    pub(crate) fn live_frame(&self, now: u64) -> Option<crate::Frame> {
        if self.live_audio.is_none() || self.captions.is_empty() {
            return None;
        }
        self.captions.frame(self.describe_situation(true, now)?)
    }

    /// When the picture changes next: `now_ms` while something moves, `None` if it stays as it
    /// is until another event.
    pub fn next_change(&self, now_ms: u64) -> Option<u64> {
        if self.live_audio.is_some() && !self.captions.is_empty() {
            return None;
        }
        let motions = [
            &self.opacity,
            &self.text_opacity,
            &self.columns,
            &self.text_room,
            &self.status_rows,
        ];
        let text = (self.text_opacity.at(now_ms) > 0.0)
            .then(|| self.line.next_change(now_ms))
            .flatten();

        motions
            .into_iter()
            .filter_map(|motion| motion.next_change(now_ms))
            .chain(text)
            .chain(self.next_status_change(now_ms))
            .chain(self.next_sound_change(now_ms))
            .min()
    }

    fn next_status_change(&self, now: u64) -> Option<u64> {
        let (_, present) = self.status_at(now);
        let is_changing = present.begins > 0 && now < present.appears + STATUS_FADES_MS;
        let is_closing = present
            .line
            .as_ref()
            .and_then(|line| line.closes)
            .is_some_and(|(_, end)| now < end);
        if is_changing || is_closing {
            return Some(now);
        }

        self.statuses
            .iter()
            .map(|status| status.begins)
            .find(|begins| *begins > now)
    }

    fn next_sound_change(&self, now: u64) -> Option<u64> {
        let sound = self.sound.filter(|sound| now < sound.until)?;
        let fades_from = sound.until - STATUS_FADES_MS;
        let stands = now >= sound.since + STATUS_FADES_MS && now < fades_from;
        Some(if stands { fades_from } else { now })
    }

    /// The status before the present one, and the present one.
    pub(crate) fn status_at(&self, now: u64) -> (Option<&PlannedStatus>, &PlannedStatus) {
        let index = self
            .statuses
            .iter()
            .rposition(|status| status.begins <= now)
            .unwrap_or(0);
        (self.statuses[..index].last(), &self.statuses[index])
    }

    fn is_collecting(&self) -> bool {
        self.dictating || self.stage == Some(Stage::Collecting)
    }

    fn line_of(&mut self, seg: SegId) -> Option<&mut Line> {
        if self.line.contains(seg) {
            return Some(&mut self.line);
        }
        if self.unclaimed.contains(seg) {
            return Some(&mut self.unclaimed);
        }
        if self.left_behind.is_some_and(|newest| seg <= newest) {
            return None;
        }

        Some(if self.is_collecting() {
            &mut self.line
        } else {
            &mut self.unclaimed
        })
    }

    /// Begins a line with what was heard since the audio sample `from`. A piece that still goes
    /// on moves along, even if it was in the line before.
    fn begin_line(&mut self, from: u64, now: u64) {
        let newest = self.line.newest().max(self.unclaimed.newest());
        self.left_behind = self.left_behind.max(newest);
        self.unclaimed.append(self.line.take_open(), now);

        let line = self.unclaimed.take_since(from, now);
        let before = std::mem::replace(&mut self.line, line);
        if self.text_opacity.at(now) > 0.0 {
            self.line.follow_after(before, now);
        }

        self.preview = false;
        self.draft = false;
        self.addressed = false;
        self.lines_begun += 1;
        self.is_parked = false;
        self.text_until = None;
        self.notice = None;
    }

    /// Lets the text go when everything in it has settled, and `after_ms` have passed.
    fn end_line(&mut self, after_ms: u64, now: u64) {
        let settled = self.line.words_settle_at().max(now);
        self.text_until.get_or_insert(settled + after_ms);
    }

    /// Whether a cleaned text is about everything that was said. It can be about the shorter
    /// text from before the utterance went on.
    fn is_current(&self, cleaned: &Envelope) -> bool {
        let is_older = self
            .reopened_by
            .is_some_and(|reopened| cleaned.cause.is_some_and(|cause| cause < reopened));
        self.stage != Some(Stage::Collecting) && !is_older
    }

    fn take_in(&mut self, envelope: &Envelope, now: u64) {
        match &envelope.event {
            Event::WakeHeard {
                seg,
                onset,
                closed: false,
                ..
            } if !self.dictating => {
                self.begin_line(*onset, now);
                self.preview = true;
                self.utt = None;
                self.stage = Some(Stage::Collecting);
                self.line.start(*seg, now);
            }
            Event::OrderDraft { from, text } | Event::Addressed { from, text, .. }
                if !self.dictating =>
            {
                if !self.preview {
                    self.begin_line(*from, now);
                }
                self.draft = matches!(envelope.event, Event::OrderDraft { .. });
                self.preview = self.draft;
                self.addressed = !self.draft;
                self.utt = None;
                self.stage = Some(Stage::Collecting);
                if self.line.newest().is_some() {
                    self.line.clean_up(text, now);
                } else {
                    self.line.write(SegId(0), 1, text, false, now);
                }
            }
            Event::SpeechStart { seg, .. } => {
                if let Some(line) = self.line_of(*seg) {
                    line.start(*seg, now);
                }
                self.unclaimed.keep_newest(UNCLAIMED_PIECES);
            }
            Event::SpeechLevel { seg, sample, prob } => {
                // A call followed by a pause, or a direct answer to a question,
                // can have a new piece before there is an utterance number.
                if !self.dictating
                    && !self.preview
                    && self.stage != Some(Stage::Collecting)
                    && matches!(self.ear, EarState::Capturing | EarState::OpenLong)
                    && !self.line.contains(*seg)
                {
                    self.begin_line(*sample, now);
                    self.preview = true;
                    self.utt = None;
                    self.stage = Some(Stage::Collecting);
                }
                if self.preview && !self.line.contains(*seg) {
                    self.line.presume_over(now);
                    self.line.start(*seg, now);
                }
                if let Some(line) = self.line_of(*seg) {
                    line.hear(*seg, *prob, now);
                }
            }
            Event::SpeechEnd { seg, to, .. } => {
                if let Some(line) = self.line_of(*seg) {
                    line.finish(*seg, *to, now);
                }
            }
            Event::TextSegment {
                seg,
                rev,
                text,
                witness,
                ..
            } => {
                let is_echo = *witness == Witness::Echo;
                if let Some(line) = self.line_of(*seg) {
                    line.write(*seg, *rev, text, is_echo, now);
                }
            }
            Event::TextFailed { seg, .. } => {
                if let Some(line) = self.line_of(*seg) {
                    line.give_up(*seg, now);
                }
            }
            Event::Shaped { utt, text } if self.utt == Some(*utt) && self.is_current(envelope) => {
                self.line.clean_up(text, now);
                self.left_behind = self.left_behind.max(self.line.newest());
            }
            Event::Dictation { active } => self.dictate(*active, now),
            Event::LiveAudio { indicator } => {
                self.sound = None;
                if self.live_audio.is_none() || indicator.is_none() {
                    self.captions.clear();
                }
                self.live_audio.clone_from(indicator);
            }
            Event::LiveCaption { caption } => {
                if let Some(turn) = caption {
                    if self.live_audio.is_some() {
                        self.captions.put(turn);
                    }
                } else {
                    self.captions.clear();
                }
            }
            Event::VoiceAudible { audible } => self.speaking = *audible,
            Event::PcAudio { playing } => self.playing = *playing,

            Event::UttBegan { utt, from, began } => {
                if !(self.addressed
                    && matches!(
                        began,
                        gruve_events::Began::Wake(_) | gruve_events::Began::Window(_)
                    ))
                {
                    self.begin_line(*from, now);
                }
                self.addressed = false;
                self.utt = Some(*utt);
                self.stage = Some(Stage::Collecting);
                self.reopened_by = None;
            }
            Event::UttReopened { utt } if self.utt == Some(*utt) => {
                let heard = std::mem::take(&mut self.unclaimed.pieces);
                self.line.append(heard, now);
                self.stage = Some(Stage::Collecting);
                self.reopened_by = Some(envelope.seq);
                self.text_until = None;
            }
            Event::UttStage { utt, stage } if self.utt == Some(*utt) => self.reach(*stage, now),
            Event::UttRest { utt, rest } => self.rest(*utt, *rest, now),

            Event::Ear { state, until_ms } => {
                if self.contextual && *state == EarState::Capturing {
                    self.notice = None;
                }
                if self.preview
                    && (matches!(state, EarState::Asleep | EarState::Off)
                        || self.contextual
                            && !self.draft
                            && matches!(state, EarState::OpenShort | EarState::OpenLong))
                {
                    self.preview = false;
                    self.draft = false;
                    self.stage = None;
                    self.line.give_up_unknown(now);
                    self.end_line(0, now);
                }
                self.ear = *state;
                self.window = until_ms.map(|until| (now, until));
            }
            Event::Held { report } => self.held = report.clone(),
            Event::RunOpen { open } => self.run_open = *open,
            Event::DeskAsk {
                ask, what, serious, ..
            } => self.asks.push((*ask, describe_ask(what, *serious))),
            Event::DeskAskGone { ask } | Event::DeskDone { ask, .. } => {
                self.asks.retain(|(open, _)| open != ask);
            }
            Event::Notice {
                text,
                hint,
                problem,
            } => {
                let tone = match problem {
                    Some(_) => Tone::Broken,
                    None => Tone::Calm,
                };
                let mut status = StatusLine::new(tone, text);
                status.hint = hint.as_ref().map(|hint| format!("say: {hint}"));
                let until = now + NOTICE_MS;
                self.notice = Some(Notice { status, until });
            }
            Event::CuePlayed { cue }
                if self.live_audio.is_none() && self.sounds_heard < NAMED_SOUNDS =>
            {
                self.sounds_heard += 1;
                self.sound = Some(SoundName {
                    name: describe_sound(*cue),
                    since: now,
                    until: now + SOUND_NAME_MS,
                });
            }
            _ => {}
        }
    }

    fn dictate(&mut self, active: bool, now: u64) {
        if active == self.dictating {
            return;
        }

        self.dictating = active;
        if active {
            // Only a piece that still goes on belongs to the dictation.
            self.line.presume_silent_over(now);
            self.unclaimed.presume_silent_over(now);
            self.begin_line(u64::MAX, now);
            self.utt = None;
            self.stage = None;
        } else {
            self.line.give_up_unknown(now);
            self.line.presume_over(now);
            self.end_line(FINISHED_MS, now);
        }
    }

    fn reach(&mut self, stage: Stage, now: u64) {
        self.stage = Some(stage);
        match stage {
            Stage::Collecting | Stage::Settling => {}
            Stage::Checking => self.line.give_up_unknown(now),
            Stage::Sending => {}
            Stage::Sent => self.end_line(FINISHED_MS, now),
        }
        if stage != Stage::Sent {
            self.text_until = None;
            self.is_parked = false;
        }
    }

    fn rest(&mut self, utt: UttId, rest: Rest, now: u64) {
        if let (Rest::Kept(_), Some(notice)) = (rest, &mut self.notice) {
            // It is saved, so the message is less bad than it sounds.
            notice.status.tone = Tone::Waiting;
        }
        if self.utt != Some(utt) {
            return;
        }

        self.stage = None;
        self.is_parked = rest == Rest::Parked;
        match rest {
            Rest::Done | Rest::Kept(_) => self.end_line(FINISHED_MS, now),
            Rest::Parked => self.end_line(PARKED_MS, now),
            Rest::Dropped | Rest::Empty => self.end_line(0, now),
        }
    }

    fn start_over(&mut self, snapshot: &Snapshot, now: u64) {
        let sounds_heard = self.sounds_heard;
        let width = self.captions.columns();
        *self = View::new(self.line.columns);
        self.set_preview_width(width);
        self.sounds_heard = sounds_heard;

        self.ear = snapshot.ear;
        self.live_audio.clone_from(&snapshot.live_audio);
        if self.live_audio.is_some() {
            for caption in snapshot
                .live_captions
                .iter()
                .rev()
                .take(crate::captions::ROWS)
                .rev()
            {
                self.captions.put(caption);
            }
        }
        self.window = snapshot.window_until_ms.map(|until| (now, until));
        self.held = snapshot.held.clone();
        self.run_open = snapshot.run_open;
        self.asks = snapshot
            .asks
            .iter()
            .map(|open| (open.ask, describe_ask(&open.what, open.serious)))
            .collect();

        let Some(newest) = snapshot.utterances.last() else {
            if let Some(parked) = snapshot.parked.last() {
                self.line.write(SegId(0), 0, &parked.text, false, now);
                self.line.settle();
                self.utt = Some(parked.utt);
                self.rest(parked.utt, Rest::Parked, now);
            }
            return;
        };
        for segment in &newest.segments {
            self.line
                .write(segment.seg, segment.rev, &segment.text, false, now);
        }
        self.line.settle();
        self.utt = Some(newest.utt);
        self.reach(newest.stage, now);
    }

    fn describe_situation(&self, has_text: bool, now: u64) -> Option<StatusLine> {
        if let Some(call) = &self.live_audio {
            let tone = if call.listening {
                Tone::Listening
            } else {
                Tone::Waiting
            };
            let mut line = StatusLine::new(tone, &call.label).with_hint(if self.hush_key {
                "Super+End hangs up"
            } else {
                "End call in the GRUVE menu"
            });
            line.is_outlined = call.listening;
            return Some(line);
        }
        if let Some((_, ask)) = self.asks.last() {
            return Some(ask.clone());
        }
        if self.speaking && self.contextual && self.playing && self.phone_wake && !self.dictating {
            let name = self.custom_name.as_deref().unwrap_or("your wake name");
            return Some(
                StatusLine::new(Tone::Calm, "speaking")
                    .with_hint(format!("On the phone, say “{name}, interrupt”")),
            );
        }
        if self.speaking && self.contextual && !self.dictating {
            return Some(
                StatusLine::new(Tone::Calm, "speaking").with_hint(if self.hush_key {
                    "Say “interrupt” or press Super+End to reply"
                } else {
                    "Say “interrupt” to reply"
                }),
            );
        }
        if let Some(notice) = self.notice.as_ref().filter(|notice| now < notice.until) {
            return Some(notice.status.clone());
        }
        if self.is_parked && has_text {
            let status = StatusLine::new(Tone::Waiting, "not sent");
            return Some(status.with_hint("say: that was for you"));
        }

        let note = self.held.as_ref().map_or("", |held| held.note.as_str());
        if self.draft {
            return Some(
                StatusLine::new(Tone::Waiting, "collecting instructions")
                    .with_hint("say “drop the last part” or “end sequence”"),
            );
        }
        match self.stage {
            Some(Stage::Collecting) if self.line.has_words() => return None,
            Some(Stage::Collecting) => {
                return Some(StatusLine::new(Tone::Listening, "listening"));
            }
            Some(Stage::Settling) => return Some(StatusLine::new(Tone::Calm, "recognising")),
            Some(Stage::Checking) => return Some(StatusLine::new(Tone::Calm, "tidying")),
            Some(Stage::Sending) => return Some(StatusLine::new(Tone::Calm, "sending")),
            Some(Stage::Sent) | None => {}
        }

        match self.ear {
            EarState::Capturing => Some(StatusLine::new(Tone::Listening, "listening")),
            EarState::Knocking => Some(StatusLine::new(Tone::Waiting, "waiting for a pause")),
            EarState::Knocked => {
                let instruction = self.custom_name.as_ref().map_or_else(
                    || "say “Number One” or “Computer”".to_owned(),
                    |name| format!("say “{name}”"),
                );
                let mut status = StatusLine::new(Tone::Waiting, instruction);
                status.hint = Some(note.to_owned()).filter(|note| !note.is_empty());
                Some(status)
            }
            EarState::OpenShort | EarState::OpenLong if self.contextual => {
                let mut status = StatusLine::new(Tone::Listening, "listening")
                    .with_hint("Reply naturally · no wake name needed");
                status.is_outlined = true;
                status.closes = self.window;
                Some(status)
            }
            EarState::OpenLong => {
                let mut status = StatusLine::new(Tone::Listening, "listening for your answer");
                status.hint = Some(if note.is_empty() {
                    "No wake name needed".to_owned()
                } else {
                    note.to_owned()
                });
                status.closes = self.window;
                status.is_outlined = true;
                Some(status)
            }
            EarState::OpenShort => {
                let mut status = StatusLine::new(Tone::Listening, "short replies only")
                    .with_hint("Say “explain” or start a new order with “Computer”");
                status.closes = self.window;
                Some(status)
            }
            _ if self.run_open && self.playing && self.phone_wake => Some(
                StatusLine::new(Tone::Calm, "working")
                    .with_hint("Playback active · use a wake phrase on the phone"),
            ),
            _ if self.run_open && self.playing => Some(
                StatusLine::new(Tone::Calm, "working")
                    .with_hint("Wake names paused during playback"),
            ),
            _ if self.run_open && self.ear == EarState::Asleep => {
                Some(StatusLine::new(Tone::Calm, "working").with_hint(
                    self.custom_name.as_ref().map_or_else(
                        || "Say “Computer, steer…” or “Computer, interrupt”".to_owned(),
                        |name| format!("Say “{name}, steer…” or “interrupt”"),
                    ),
                ))
            }
            _ if self.run_open || self.stage == Some(Stage::Sent) => {
                Some(StatusLine::new(Tone::Calm, "working"))
            }
            _ => None,
        }
    }

    fn has_text_at(&self, now: u64) -> bool {
        let ends = [self.text_until, self.line.gone_at()];
        ends.into_iter().flatten().all(|end| now < end)
    }

    /// Plans what will be seen from now on if no other event comes.
    fn plan(&mut self, now: u64) {
        let ends = [
            self.text_until,
            self.line.gone_at(),
            self.notice.as_ref().map(|notice| notice.until),
            self.sound.map(|sound| sound.until),
        ];
        let later = ends.into_iter().flatten().filter(|end| *end > now);
        let mut moments: Vec<u64> = later.chain([now]).collect();
        moments.sort_unstable();

        // A plan for later is replaced. Of the past, two lines may still be seen: the present
        // one, and the one that is fading.
        self.statuses.retain(|status| status.begins < now);
        let past = self.statuses.len().saturating_sub(2);
        self.statuses.drain(..past);

        for moment in moments {
            let has_text = self.has_text_at(moment);
            let status = self.describe_situation(has_text, moment);
            self.move_panel(now, has_text, status.as_ref(), moment);
            self.plan_status(status, moment);
        }
    }

    fn plan_status(&mut self, line: Option<StatusLine>, moment: u64) {
        let last = self.statuses.last_mut();
        // The one before goes first.
        let waits = match &last {
            Some(PlannedStatus { line: Some(_), .. }) => STATUS_FADES_MS,
            _ => 0,
        };

        match last {
            Some(last) if last.line == line => {}
            // Nobody has seen the last one yet. It would only flash.
            Some(last) if last.appears >= moment => last.line = line,
            _ => self.statuses.push(PlannedStatus {
                begins: moment,
                appears: moment + waits,
                line,
            }),
        }
    }

    fn move_panel(&mut self, now: u64, has_text: bool, status: Option<&StatusLine>, moment: u64) {
        let sound = self.sound.filter(|sound| moment < sound.until);
        let is_visible = has_text || status.is_some() || sound.is_some();
        self.opacity
            .go(now, f32::from(is_visible), moment, GLIDE_MS);
        if !is_visible {
            // It keeps its shape while it fades.
            self.text_opacity.go(now, 0.0, moment, GLIDE_MS);
            return;
        }

        // What is not seen yet takes its shape at once instead of growing into it.
        let was_visible = self.opacity.at(moment) > 0.0;
        let lasts = if was_visible { GLIDE_MS } else { 0 };
        let widest = self.line.columns as f32;
        let rows = status.map_or(Vec::new(), |status| status.rows(self.line.columns));
        let columns = if has_text {
            widest
        } else {
            let last = rows.last().map_or(0.0, StatusRow::columns);
            let sound = sound.map_or(0.0, |sound| part_columns(sound.name));
            rows.iter()
                .map(StatusRow::columns)
                .fold(last + sound, f32::max)
                .min(widest)
        };
        let text_opacity = match (has_text, self.is_parked) {
            (false, _) => 0.0,
            (true, true) => PARKED_OPACITY,
            (true, false) => 1.0,
        };

        // The panel closes behind the letters and opens before them, so that it never cuts any.
        let sizes = [
            (&mut self.columns, columns),
            (&mut self.text_room, f32::from(has_text)),
            (&mut self.status_rows, rows.len().max(1) as f32),
        ];
        for (size, wanted) in sizes {
            let closes = was_visible && wanted < size.at(moment);
            let waits = if closes { TEXT_FADES_MS } else { 0 };
            size.go(now, wanted, moment + waits, lasts);
        }
        let text_waits = if was_visible && has_text {
            TEXT_FADES_MS
        } else {
            0
        };
        self.text_opacity.go(
            now,
            text_opacity,
            moment + text_waits,
            lasts.min(TEXT_FADES_MS),
        );
    }
}

/// How long a status line takes to go, and then the next one to come.
pub(crate) const STATUS_FADES_MS: u64 = 120;

fn describe_ask(what: &str, serious: bool) -> StatusLine {
    let answer = if serious {
        "say: number one, do it"
    } else {
        "say: yes"
    };
    StatusLine::new(Tone::Waiting, what).with_hint(answer)
}
