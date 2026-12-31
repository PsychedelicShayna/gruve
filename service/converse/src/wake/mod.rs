//! Decide locally which complete words are for the assistant. Idle speech stays
//! behind this boundary, including while a result is in flight or a key is pressed.

pub(crate) mod check;
mod controls;
mod engage;
pub(crate) use controls::Controls;
pub(crate) use engage::Verdict;
mod glance;
mod knock;
mod reading;
mod recovery;
mod sequence;
#[cfg(test)]
mod tests;
mod words;
pub(crate) use words::route;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gruve_events::{
    AskId, Began, Command, Cue, EarState, Ending, Event, SegId, State, Window, Witness,
};
use gruve_session::Screen;
use gruve_steps::WindowAtStart;

use crate::timers::Moment;
pub(crate) use glance::Image;
use knock::Knock;
use sequence::Mode;

const SAMPLE_MS: u64 = 16;
const CALL_MS: u64 = 10_000;
const LONG_MS: u64 = 30_000;
const TAIL_MS: u64 = 500;
const MAX_TRANSCRIPT: usize = 32_768;

#[derive(Clone, Copy)]
struct Reply {
    kind: Window,
    until: u64,
}

impl Reply {
    fn new(kind: Window, now: u64) -> Self {
        let duration = match kind {
            Window::Short => 10_000,
            // One answer, or call by name again. Do not leave the room open indefinitely.
            Window::Long => LONG_MS,
        };
        Self {
            kind,
            until: now + duration,
        }
    }
}

struct Piece {
    /// Capture route at onset, including its connection generation.
    input: Option<u64>,
    /// Some when desktop playback overlapped any part of this piece.
    phone: Option<u64>,
    from: u64,
    end: Option<u64>,
    began_ms: u64,
    blocked: bool,
    interrupt_only: bool,
    checked: bool,
    heard_name: bool,
    reply: Option<Window>,
    target: Option<WindowAtStart>,
    visual_probe: bool,
    glance: Option<glance::Glance>,
}

pub struct Order {
    pub began: Began,
    pub from: u64,
    pub target: Option<WindowAtStart>,
    pub image: Option<Image>,
    pub text: String,
    /// Byte boundaries before each addition, including any joining space.
    parts: Vec<usize>,
    changed: bool,
    due: u64,
}

#[derive(Default)]
pub struct HandsFree {
    pub enabled: bool,
    pub controls: Controls,
    pub phone: Option<u64>,
    pending_phone: Option<u64>,
    pub start: Option<crate::dictation::Start>,
    pub start_live: bool,
    pub in_call: bool,
    starting: bool,
    context: engage::Context,
    reading: reading::Reading,
    pub cut_in: bool,
    /// Only true after the listener has actually read from the source.
    pub ready: bool,
    pub loading: bool,
    pub display: Option<String>,
    pub meter_active: Arc<AtomicBool>,
    screen: Screen,
    decoder_failed: bool,
    pub dictating: bool,
    pub playing: Option<bool>,
    pub speaking: bool,
    echo_stop: bool,
    echo_route: bool,
    echo_dictation: bool,
    interrupt: bool,
    yield_voice: bool,
    quiet_after: u64,
    busy: bool,
    holding_result: bool,
    knock: Option<Knock>,
    pieces: BTreeMap<SegId, Piece>,
    pending: Option<Order>,
    sequence: Option<Mode>,
    notice: Option<&'static str>,
    feedback: Option<Cue>,
    gap: Option<recovery::Gap>,
    reply: Option<Reply>,
    after_voice: Option<Window>,
    cue: bool,
    final_wake: Option<Event>,
}

impl HandsFree {
    pub fn paused(&self) -> bool {
        self.enabled && self.screen != Screen::Available
    }

    /// Cancel both sides of the lock boundary, including recognition that
    /// might come back after the microphone has reopened.
    pub fn screen(&mut self, screen: Screen, now: u64) {
        self.meter_active.store(
            screen == Screen::Available && !self.dictating,
            Ordering::Release,
        );
        if screen == self.screen {
            return;
        }
        self.screen = screen;
        self.cancel();
        self.clear_gap();
        self.quiet_after = now + TAIL_MS;
    }

    fn cancel(&mut self) {
        self.start_live = false;
        self.withdraw_review();
        self.pending_phone = None;
        self.context.forget_pending();
        self.cut_in = false;
        self.start = None;
        self.starting = false;
        self.pending = None;
        self.knock = None;
        self.interrupt = false;
        self.yield_voice = false;
        self.sequence = None;
        self.notice = None;
        self.reply = None;
        self.after_voice = None;
        self.cue = false;
        self.final_wake = None;
        // The local recogniser can still owe a final transcript. Keep its
        // identity until then so that it cannot enter a later manual turn.
        for piece in self.pieces.values_mut() {
            piece.blocked = true;
            piece.interrupt_only = false;
            piece.heard_name = false;
            piece.target = None;
            piece.glance = None;
        }
    }

    pub fn acknowledged(&self) -> bool {
        self.pending.is_some() || self.pieces.values().any(|p| p.heard_name && !p.blocked)
    }

    /// Quarantine recognition on both sides of a call, including a final
    /// transcript that arrives after we have given back the microphone.
    pub fn call(&mut self, active: bool, now: u64) {
        self.in_call = active;
        self.cancel();
        self.reading.expected = None;
        self.quiet_after = now + TAIL_MS;
    }

    pub fn can_call(&self) -> bool {
        self.enabled
            && !self.paused()
            && !self.dictating
            && !self.starting
            && self.pending.is_none()
            && self.sequence.is_none()
            && !self.speaking
    }

    /// A sequence already requires a spoken end marker. A normal order
    /// needs a separate, named resumption after any gap in recognition.
    fn missed_piece(&mut self, now: u64, reason: &'static str, heard_name: bool) {
        if self.sequence.is_none() && (heard_name || self.acknowledged()) {
            self.interrupted(now, reason);
            return;
        }
        let held = self
            .pending
            .take()
            .filter(|order| self.sequence.is_some() && !order.text.is_empty());
        self.cancel();
        if let Some(mut order) = held {
            order.image = None;
            order.changed = true;
            order.due = now + sequence::PAUSE_MS;
            self.pending = Some(order);
            self.sequence = Some(Mode::Together);
            self.feedback = Some(Cue::Kept);
            self.notice =
                Some("Kept the earlier steps. Repeat the last part, then say “end sequence”.");
        }
    }

    pub fn decoder_loaded(&mut self, success: bool) {
        self.loading = false;
        self.decoder_failed = !success;
        if !success {
            self.cancel();
        }
    }

    pub fn listener_ready(&self) -> bool {
        self.ready && !self.loading && !self.decoder_failed && !self.paused() && !self.in_call
    }

    fn phone_playback(&self) -> Option<u64> {
        self.phone
            .filter(|_| self.controls.phone_during_playback && self.playing == Some(true))
    }

    fn blocked(&self, ms: u64) -> bool {
        !self.listener_ready()
            || self.starting
            || self.dictating
            || self.speaking
            || self.playing != Some(false) && self.phone_playback().is_none()
            || ms < self.quiet_after
    }

    fn clear(&self, piece: &Piece, now: u64, witness: Witness) -> bool {
        !piece.blocked && !self.blocked(now) && piece.end.is_some() && self.verified(piece, witness)
    }

    fn verified(&self, piece: &Piece, witness: Witness) -> bool {
        match piece.phone {
            Some(route) => self.phone == Some(route) && witness != Witness::Echo,
            None => self.playing == Some(false) && witness == Witness::Clear,
        }
    }

    /// Events emitted by the machine are observed too. In particular its voice
    /// is excluded from the PC audio monitor, and must be accounted for here.
    pub fn observe(&mut self, event: &Event, at: Moment) {
        if !self.enabled {
            return;
        }
        let now = at.mono_ms;
        self.note_context(event, at);
        match event {
            Event::MicDown { .. } => {
                self.reading.expected = None;
                self.ready = false;
                self.missed_piece(now, "Microphone disconnected. Request not sent.", false);
            }
            Event::PcAudio { playing } => {
                self.playing = Some(*playing);
                if let Some(route) = self.phone_playback()
                    && self.pending.as_ref().is_none_or(|order| {
                        matches!(order.began, Began::Wake(_)) && self.pending_phone == Some(route)
                    })
                {
                    // A player can begin halfway through a phrase. Keep the
                    // same verified input, but revoke all unnamed replies.
                    // Only a final, explicit name can open the next order.
                    self.reply = None;
                    self.after_voice = None;
                    for piece in self.pieces.values_mut() {
                        piece.reply = None;
                        if piece.input == Some(route) {
                            piece.phone = Some(route);
                        } else {
                            piece.blocked = true;
                            piece.interrupt_only = false;
                            piece.heard_name = false;
                        }
                    }
                } else if *playing {
                    self.missed_piece(
                        now,
                        "Playback interrupted listening. Request not sent.",
                        false,
                    );
                } else if self.ready {
                    // A player's quiet tail may end while a phone wake is
                    // still decoding. Preserve other guards (lock, speech,
                    // dictation) without invalidating that named input.
                    if !self.controls.phone_during_playback || self.phone.is_none() {
                        self.quiet_after = now + TAIL_MS;
                    }
                    if self.has_draft() {
                        self.notice = Some("Playback ended. Earlier words are still unsent.");
                    }
                }
            }
            Event::Dictation { active } => {
                self.dictating = *active;
                self.meter_active.store(
                    self.screen == Screen::Available && !self.dictating,
                    Ordering::Release,
                );
                self.cancel();
                self.clear_gap();
                self.quiet_after = now + TAIL_MS;
            }
            Event::VoiceAudible { audible } => {
                self.speaking = *audible;
                if *audible {
                    let reply = self.reply.map(|r| r.kind).or(self.after_voice);
                    // A response already queued before the order can start late.
                    // Preserve confirmed words as a draft, never send them on silence.
                    let keep_sequence = self.sequence == Some(Mode::Each) && self.pending.is_none();
                    let stop = self.pending.as_ref().is_some_and(|o| o.text == "Stop.");
                    if stop {
                        self.cancel();
                        self.interrupt = true;
                    } else {
                        if self.pending.is_some() {
                            self.sequence = Some(Mode::Together);
                        }
                        self.missed_piece(
                            now,
                            "Voice playback interrupted listening. Request not sent.",
                            false,
                        );
                    }
                    if keep_sequence {
                        self.sequence = Some(Mode::Each);
                        self.after_voice = Some(Window::Long);
                    } else if self.pending.is_none() {
                        self.after_voice = Some(reply.unwrap_or(Window::Short));
                    }
                } else {
                    self.quiet_after =
                        if self.controls.contextual_replies && self.after_voice.is_some() {
                            now
                        } else {
                            now + TAIL_MS
                        };
                    if let Some(kind) = self.after_voice.take()
                        && self.playing == Some(false)
                    {
                        self.reply = Some(Reply::new(kind, self.quiet_after));
                    }
                }
            }
            Event::Typed { .. }
            | Event::KeyTalk { down: true }
            | Event::User {
                command: Command::Stop | Command::Fresh,
            }
            | Event::UttEnded {
                ending: Ending::Command(_),
                ..
            } => {
                self.cancel();
                self.clear_gap();
            }
            Event::RunOpen { open } => self.busy = *open,
            Event::Held { report } => {
                self.holding_result = report.as_ref().is_some_and(|r| r.state == State::Holding);
            }
            _ => {}
        }
    }

    /// An early name is just a cue. Until final recognition, the piece
    /// might still be unrelated speech. Keep a pending notification intact.
    pub fn hold_spoken_reply(&self) -> bool {
        self.enabled
            && (self.in_call
                || self.pending.is_some()
                || self.knock.is_some()
                || self.pieces.values().any(|piece| {
                    !piece.blocked && (self.sequence.is_some() || piece.reply != Some(Window::Long))
                }))
    }

    /// Called only after the machine has accepted the actual tool call.
    pub fn reported(&mut self, state: State, at: Moment) {
        if !self.enabled || self.dictating || self.paused() || self.in_call {
            return;
        }
        let now = at.mono_ms;
        let kind = match state {
            State::Holding | State::NeedsInput | State::Unclear => Window::Long,
            // A quick check like “Do you have it?” leaves the result
            // in hand. The next instruction can still be free-form.
            State::Yes | State::No if self.holding_result => Window::Long,
            State::Complete | State::Yes | State::No | State::Declined | State::Failed => {
                Window::Short
            }
            State::Cancelled => {
                self.cancel();
                return;
            }
            State::Received | State::Progress => return,
        };
        let kind = if self.sequence == Some(Mode::Each) {
            Window::Long
        } else {
            kind
        };
        if self.speaking {
            self.after_voice = Some(kind);
        } else if self.pending.is_none() && self.playing == Some(false) {
            if self.hold_spoken_reply() {
                self.reply = None;
                self.knock.get_or_insert_with(|| Knock::new(now));
            } else {
                self.reply = Some(Reply::new(kind, now));
            }
        }
    }

    pub fn deferring_report(&self, state: State) -> bool {
        self.knock.is_some()
            && !matches!(state, State::Received | State::Progress | State::Cancelled)
    }

    pub fn take_attention(&mut self, now: u64) -> bool {
        let talking = self.pieces.values().any(|p| !p.blocked);
        Knock::tick(&mut self.knock, now, talking)
    }

    pub fn description(&self, ear: EarState) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let name = self
            .controls
            .assistant
            .first()
            .map_or("Computer", String::as_str);
        let text = match ear {
            _ if self.screen == Screen::Locked => {
                "Microphone paused while the desktop is locked or inactive."
            }
            _ if self.screen == Screen::Unavailable => {
                "Microphone paused. The desktop lock monitor is unavailable. Restart Number One after login."
            }
            EarState::Off => "Waiting for the local listener.",
            _ if self.dictating => "Dictating. Assistant wake names are paused.",
            _ if self.starting => "Starting dictation. Wait for the recording cue.",
            _ if self.review_open() => "Pasted. Say “submit” as your next words to send.",
            _ if self.speaking => {
                return Some(format!(
                    "Speaking. Say “{name}, interrupt” to take the floor."
                ));
            }
            _ if !self.ready => "Waiting for microphone audio.",
            _ if self.loading => "Loading local speech recognition.",
            _ if self.decoder_failed => {
                "Local speech recognition failed to load. Restart the listener."
            }
            _ if self.playing.is_none() => "Wake words paused until playback can be checked.",
            _ if self.phone_playback().is_some() && self.pending.is_some() => {
                "Listening to your phone for the rest of the order."
            }
            _ if self.phone_playback().is_some() => {
                "Phone mic · playback active. Start each request with a wake phrase."
            }
            _ if self.playing == Some(true) && self.has_draft() => {
                return Some(format!(
                    "Playback interrupted the request. Pause audio, then say “{name}, resume draft”."
                ));
            }
            _ if self.playing == Some(true) => "Wake words paused during playback.",
            _ if self.sequence == Some(Mode::Together) => Mode::Together.status(),
            _ if self.sequence == Some(Mode::Each) => Mode::Each.status(),
            EarState::Asleep if self.has_draft() => {
                return Some(format!(
                    "Not sent. Say “{name}, resume draft” or give a new order."
                ));
            }
            EarState::Asleep if self.busy => {
                return Some(format!(
                    "Working. Say “{name}, steer…” or “{name}, interrupt”."
                ));
            }
            EarState::Asleep => return Some(self.controls.label()),
            EarState::OpenShort | EarState::OpenLong if self.controls.contextual_replies => {
                "Listening. Reply naturally without a wake name."
            }
            EarState::OpenShort => "Listening for a short follow-up such as “explain”.",
            EarState::OpenLong => "Listening for your answer.",
            EarState::Knocking => "A result is ready. Waiting for a pause.",
            EarState::Knocked => return Some(format!("A result is ready. Say “{name}”.")),
            EarState::Capturing if self.context.scoring() => "Heard you. Checking your reply.",
            _ => "Listening for your order.",
        };
        Some(text.to_owned())
    }

    pub fn showing(&self) -> Option<(EarState, Option<u64>)> {
        if self.paused() {
            return None;
        }
        if let Some(pending) = &self.pending {
            // The deadline is for silence. A second segment may still be
            // arriving or waiting for its final local recognition.
            let active = self.pieces.values().any(|p| !p.blocked);
            if self.context.scoring() {
                return Some((EarState::Capturing, None));
            }
            if self.context.waiting() && !active {
                return Some((EarState::OpenLong, Some(pending.due)));
            }
            return Some((EarState::Capturing, (!active).then_some(pending.due)));
        }
        if self.pieces.values().any(|p| {
            p.heard_name || self.controls.contextual_replies && p.reply.is_some() && !p.blocked
        }) {
            return Some((EarState::Capturing, None));
        }
        if let Some(knock) = &self.knock {
            return Some(knock.showing());
        }
        self.reply.map(|reply| {
            let ear = match reply.kind {
                Window::Short => EarState::OpenShort,
                Window::Long => EarState::OpenLong,
            };
            (ear, Some(reply.until))
        })
    }

    /// Reserve high request numbers for short local probes. The ordinary
    /// transcription queue starts at one and counts up. Limit the extra work
    /// to one pass per piece. In an explicit sequence the name is already
    /// known, so that pass can instead prepare a requested screen corner.
    pub fn prefix(&mut self, seg: SegId, sample: u64) -> Option<(u64, u64)> {
        let piece = self.pieces.get_mut(&seg)?;
        let cutting_in = self.controls.contextual_replies && piece.interrupt_only;
        if (piece.blocked && !cutting_in) || piece.checked || piece.end.is_some() {
            return None;
        }
        let visual = self.display.is_some()
            && self.sequence == Some(Mode::Each)
            && (self.pending.as_ref().is_some_and(|o| o.text.is_empty())
                || self.pending.is_none() && piece.reply == Some(Window::Long));
        if !visual && (self.pending.is_some() || piece.reply.is_some()) {
            return None;
        }
        let duration = if visual {
            2_450
        } else if cutting_in {
            1_550
        } else {
            850
        };
        if sample < piece.from + duration * SAMPLE_MS {
            return None;
        }
        piece.visual_probe = visual;
        piece.checked = true;
        Some((u64::MAX - seg.0, piece.from))
    }

    /// A partial match can start a cue and an animation. It can never authorise
    /// the order, even if it sounded complete. The final text must match again.
    pub fn preview(
        &mut self,
        request: u64,
        text: &str,
        at: Moment,
        quiet: impl FnOnce(u64) -> bool,
    ) -> Option<Event> {
        let seg = SegId(u64::MAX - request);
        if self.controls.contextual_replies
            && !self.echo_route
            && self.speaking
            && let Some(piece) = self
                .pieces
                .get(&seg)
                .filter(|p| p.interrupt_only && p.checked)
        {
            if !quiet(piece.from) {
                return None;
            }
            // A provisional cut-in may quiet the loudspeaker. Only a clear,
            // final transcript can stop work or deliver a replacement order.
            let rest = self
                .controls
                .address(text, false)
                .map_or(text, |(_, rest)| rest);
            if words::route(rest).is_some_and(|(route, _)| route == "interrupt" || route == "steer")
            {
                self.yield_voice = true;
            }
            return None;
        }
        if self.blocked(at.mono_ms) {
            return None;
        }
        let piece = self.pieces.get_mut(&seg)?;
        if !piece.checked || piece.blocked || piece.heard_name || !quiet(piece.from) {
            return None;
        }
        if piece.visual_probe {
            if self.sequence != Some(Mode::Each)
                || piece.end.is_some()
                || piece.glance.is_some()
                || at.mono_ms > piece.began_ms + 4_500
            {
                return None;
            }
            piece.glance = Some(glance::Glance::start(
                self.display.as_deref()?,
                piece.target.as_ref()?,
                text,
            )?);
            return Some(Event::Notice {
                text: "Checking the requested screen corner locally.".into(),
                hint: None,
                problem: None,
            });
        }
        let (phrase, _) = self.controls.address(text, false)?;
        if self.pending.is_some() || at.mono_ms > piece.began_ms + 2_700 {
            return None;
        }
        piece.heard_name = true;
        self.cue = true;
        Some(Self::wake_event(seg, phrase, piece.from))
    }

    fn wake_event(seg: SegId, phrase: gruve_events::Phrase, onset: u64) -> Event {
        Event::WakeHeard {
            seg,
            phrase,
            onset,
            before: vec![],
            after: vec![],
            quiet_ms: 0,
            witness: Witness::Clear,
            closed: false,
        }
    }

    /// A short name can finish before an early recognition pass runs. The
    /// live panel still needs a fresh onset after its privacy screen closed.
    pub fn take_wake_event(&mut self) -> Option<Event> {
        self.final_wake.take()
    }

    pub fn show_level(&self, seg: SegId) -> bool {
        self.pieces.get(&seg).is_some_and(|piece| {
            !piece.blocked
                && (piece.heard_name
                    || self.pending.is_some()
                    || piece.reply == Some(Window::Long)
                    || self.controls.contextual_replies && piece.reply.is_some())
        })
    }

    pub fn take_cue(&mut self) -> bool {
        std::mem::take(&mut self.cue)
    }

    pub fn take_notice(&mut self) -> Option<&'static str> {
        self.notice.take()
    }

    pub fn recovery_hint(&self) -> Option<String> {
        self.has_draft().then(|| {
            format!(
                "{}, resume draft",
                self.controls
                    .assistant
                    .first()
                    .map_or("Computer", String::as_str)
            )
        })
    }

    /// Only a requested sequence or explicit draft resumption shows unsent words.
    pub fn take_draft(&mut self) -> Option<Event> {
        let order = self.pending.as_mut()?;
        (self.sequence == Some(Mode::Together) && std::mem::take(&mut order.changed)).then(|| {
            Event::OrderDraft {
                from: order.from,
                text: order.text.clone(),
            }
        })
    }

    /// Exclude commands that the assistant is reading aloud.
    pub fn reading(&mut self, text: &str) {
        let text = words::plain(text);
        self.echo_dictation = self
            .controls
            .dictate
            .as_ref()
            .is_some_and(|name| text.contains(name));
        self.echo_route = ["number one", "number 1", "no 1", "computer"]
            .iter()
            .any(|name| {
                text.match_indices(name).any(|(at, found)| {
                    let after = text[at + found.len()..].trim_start();
                    words::route(after).is_some() || text[..at].trim_end().ends_with("interrupt")
                })
            });
        self.echo_stop = ["number one", "number 1", "no 1", "computer"]
            .iter()
            .any(|name| {
                text.match_indices(name).any(|(at, found)| {
                    let before = text[..at].trim_end();
                    let rest = text[at + found.len()..].trim_start();
                    ["stop", "please stop", "cancel"]
                        .iter()
                        .any(|cmd| rest.starts_with(cmd))
                        || ["stop", "cancel", "stop talking", "stop speaking"]
                            .iter()
                            .any(|cmd| before.ends_with(cmd))
                })
            });
        if self.controls.contextual_replies {
            self.echo_route |= text
                .split_whitespace()
                .any(|w| matches!(w, "interrupt" | "steer" | "queue" | "cue" | "q"));
            self.echo_stop |= text
                .split_whitespace()
                .any(|w| matches!(w, "stop" | "cancel" | "hush"));
        }
    }

    pub fn take_interrupt(&mut self) -> bool {
        std::mem::take(&mut self.interrupt)
    }

    pub fn take_yield_voice(&mut self) -> bool {
        std::mem::take(&mut self.yield_voice)
    }

    /// Returns true if this piece belongs to the private, hands-free path.
    /// A piece is assigned once at onset. Manual talk has its own recording.
    pub fn listen(
        &mut self,
        event: &Event,
        asleep: bool,
        at: Moment,
        look: impl FnOnce() -> Option<WindowAtStart>,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        match event {
            Event::SpeechStart { seg, sample } if asleep => {
                let blocked = self.blocked(at.mono_ms);
                let phone = self.phone_playback();
                let interrupt_only = self.speaking
                    && !self.paused()
                    && self.listener_ready()
                    && !self.dictating
                    && (self.playing == Some(false) || phone.is_some());
                let reply = self
                    .reply
                    .filter(|r| r.until > at.mono_ms && phone.is_none())
                    .map(|r| r.kind);
                self.pieces.insert(
                    *seg,
                    Piece {
                        input: self.phone,
                        phone,
                        from: *sample,
                        end: None,
                        began_ms: at.mono_ms,
                        blocked,
                        interrupt_only,
                        checked: false,
                        heard_name: false,
                        reply,
                        target: if !blocked || interrupt_only {
                            look()
                        } else {
                            None
                        },
                        visual_probe: false,
                        glance: None,
                    },
                );
            }
            Event::SpeechLevel { seg, .. } => return self.pieces.contains_key(seg),
            Event::SpeechEnd { seg, to, .. } => {
                let Some(piece) = self.pieces.get_mut(seg) else {
                    return false;
                };
                piece.end = Some(*to);
            }
            Event::TextSegment {
                seg,
                text,
                witness,
                last,
                ..
            } => {
                if !*last {
                    return self.pieces.contains_key(seg);
                }
                let Some(piece) = self.pieces.remove(seg) else {
                    return false;
                };
                if self.review_words(&piece, text, *witness, at) {
                    return true;
                }
                // Speech can finish while the final words are being decoded.
                // Admission was fixed at onset and is revoked by cancel().
                if piece.interrupt_only
                    && !self.paused()
                    && asleep
                    && piece.end.is_some()
                    && self.verified(&piece, *witness)
                    && !self.dictating
                {
                    if !self.echo_dictation && self.controls.starts_dictation(text) {
                        self.start_dictation(*seg, piece.target, at.mono_ms);
                        self.yield_voice = self.speaking;
                        return true;
                    }
                    let called = self.controls.address(text, false);
                    if called.is_none()
                        && (!self.controls.contextual_replies || piece.phone.is_some())
                    {
                        return true;
                    }
                    let order = called.map_or(text.as_str(), |(_, order)| order);
                    let plain = words::plain(order);
                    if self.controls.contextual_replies
                        && !self.echo_route
                        && matches!(plain.as_str(), "interrupt" | "please interrupt")
                    {
                        self.spoken_floor(&piece, at.mono_ms);
                        self.cut_in = true;
                        return true;
                    }
                    if self.controls.contextual_replies
                        && !self.echo_stop
                        && matches!(plain.as_str(), "hush" | "stop talking" | "stop speaking")
                    {
                        self.spoken_floor(&piece, at.mono_ms);
                        self.yield_voice = true;
                        return true;
                    }
                    if called.is_none() {
                        if !self.echo_route
                            && words::route(order)
                                .is_some_and(|(r, t)| r == "interrupt" && !t.is_empty())
                        {
                            let mut piece = piece;
                            piece.reply = Some(Window::Long);
                            self.after_voice = None;
                            self.accept(piece, text, at);
                            self.yield_voice = self.speaking;
                        }
                        return true;
                    }
                    if !self.echo_stop
                        && matches!(
                            plain.as_str(),
                            "stop" | "please stop" | "stop talking" | "stop speaking" | "cancel"
                        )
                    {
                        self.interrupt = true;
                    } else if !self.echo_route && words::route(order).is_some() {
                        if matches!(plain.as_str(), "interrupt" | "please interrupt") {
                            self.interrupt = true;
                        } else {
                            self.after_voice = None;
                            self.accept(piece, text, at);
                            self.yield_voice = self.speaking;
                        }
                    }
                    return true;
                }
                if asleep && self.clear(&piece, at.mono_ms, *witness) {
                    if self.can_call() && self.controls.starts_live(text) {
                        self.start_live = true;
                        return true;
                    }
                    if self.pending.is_none()
                        && self.sequence.is_none()
                        && self.controls.starts_dictation(text)
                    {
                        self.start_dictation(*seg, piece.target, at.mono_ms);
                        return true;
                    }
                    if piece.phone.is_some()
                        && self.controls.address(text, false).is_none()
                        && (self.pending.is_none() || self.pending_phone != piece.phone)
                    {
                        return true;
                    }
                    if !piece.heard_name
                        && self.pending.is_none()
                        && let Some((phrase, _)) =
                            self.controls.address(text, piece.reply.is_some())
                    {
                        self.final_wake = Some(Self::wake_event(*seg, phrase, piece.from));
                    }
                    let provisional = piece.heard_name;
                    self.accept(piece, text, at);
                    if provisional && self.pending.is_none() && self.notice.is_none() {
                        self.notice = Some("Wake name not confirmed. Nothing sent.");
                        self.feedback = Some(Cue::Closed);
                    }
                } else if !piece.blocked && asleep && !self.blocked(at.mono_ms) {
                    self.missed_piece(
                        at.mono_ms,
                        "Unclear audio. Request not sent.",
                        piece.heard_name,
                    );
                }
            }
            Event::TextFailed { seg, .. } => {
                self.withdraw_review();
                let Some(piece) = self.pieces.remove(seg) else {
                    return false;
                };
                if !piece.blocked {
                    self.missed_piece(
                        at.mono_ms,
                        "Recognition failed. Request not sent.",
                        piece.heard_name,
                    );
                }
            }
            _ => return false,
        }
        true
    }

    fn accept(&mut self, piece: Piece, text: &str, at: Moment) {
        let call = self.controls.address(text, piece.reply.is_some());
        if call.is_some() {
            self.knock = None;
        }
        let order = call.map_or(text.trim(), |(_, rest)| rest);
        let words = words::plain(order);
        if words.is_empty() && call.is_none() {
            return;
        }
        let cancel = matches!(
            words.as_str(),
            "stop"
                | "please stop"
                | "stop talking"
                | "stop speaking"
                | "cancel"
                | "cancel that"
                | "never mind"
                | "go to sleep"
        );
        let interrupt = matches!(words.as_str(), "interrupt" | "please interrupt");
        let engaged = call.is_some() || piece.reply.is_some() || self.pending.is_some();
        if self.controls.contextual_replies {
            if interrupt && (engaged || self.busy) {
                self.spoken_floor(&piece, at.mono_ms);
                self.cut_in = true;
                return;
            }
            if engaged && matches!(words.as_str(), "hush" | "stop speaking" | "stop talking") {
                self.spoken_floor(&piece, at.mono_ms);
                self.yield_voice = true;
                return;
            }
            if engaged && engage::wants_time(&words) {
                if self.pending.is_none() && piece.phone.is_some() {
                    self.spoken_floor(&piece, at.mono_ms);
                } else {
                    self.extend(at.mono_ms);
                }
                return;
            }
            if call.is_some() && self.nudge(&words, at.mono_ms) {
                return;
            }
            if call.is_some() && self.context.waiting() {
                self.context.forget_pending();
                self.pending = None;
            }
            if !engaged && self.busy && !interrupt {
                return;
            }
        }
        if (cancel || interrupt)
            && (call.is_some() || self.busy || self.pending.is_some() || piece.reply.is_some())
        {
            self.cancel();
            self.clear_gap();
            self.pending = Some(Order {
                began: call.map_or(Began::Window(Window::Short), |(name, _)| Began::Wake(name)),
                from: piece.from,
                target: piece.target,
                image: None,
                text: "Stop.".to_owned(),
                parts: Vec::new(),
                changed: false,
                due: at.mono_ms,
            });
            return;
        }
        if call.is_some() && self.pending.is_none() && self.draft_control(&words, at.mono_ms) {
            return;
        }
        if let Some(order) = &self.pending {
            if order.text == "Stop." {
                return;
            }
            if order.began == Began::Window(Window::Short) && call.is_some() {
                // A new address starts a new request with its own window target.
                self.pending = None;
                self.context.forget_pending();
            }
        }
        if self.pending.is_none() {
            let began = match (call, piece.reply) {
                (Some((phrase, _)), _) => Began::Wake(phrase),
                (None, Some(Window::Long)) => Began::Window(Window::Long),
                (None, Some(Window::Short))
                    if self.controls.contextual_replies || words::follow_up(&words) =>
                {
                    Began::Window(Window::Short)
                }
                _ => return,
            };
            self.reply = None;
            self.pending_phone = piece.input;
            self.pending = Some(Order {
                began,
                from: piece.from,
                target: piece.target,
                image: None,
                text: String::new(),
                parts: Vec::new(),
                changed: false,
                due: at.mono_ms + CALL_MS,
            });
            self.cue = !piece.heard_name
                && self.sequence.is_none()
                && (!self.controls.contextual_replies || call.is_some());
        } else if self.sequence == Some(Mode::Each)
            && let Some(pending) = self.pending.as_mut()
            && pending.text.is_empty()
        {
            // The instruction to begin a sequence is not the first step.
            pending.from = piece.from;
            pending.target = piece.target;
        }
        let pending = self.pending.as_mut().unwrap();
        if self.sequence.is_some()
            && matches!(
                words.strip_prefix("please ").unwrap_or(&words),
                "scratch that"
                    | "scratch the last part"
                    | "drop the last instruction"
                    | "drop the last part"
                    | "remove the last part"
            )
        {
            // Never attempt to undo a step which has already run.
            self.notice = Some(if let Some(boundary) = pending.parts.pop() {
                pending.text.truncate(boundary);
                pending.image = None;
                pending.changed = true;
                self.sequence = Some(Mode::Together);
                "Removed the last unsent part. Still collecting until you say “end sequence”."
            } else {
                "Nothing waiting to be removed."
            });
            pending.due = at.mono_ms + sequence::PAUSE_MS;
            return;
        }
        // "End sequence" can sound like "and sequence". Accept this only
        // as a way to close an empty window, never to submit held work.
        let close_empty =
            self.sequence == Some(Mode::Each) && pending.text.is_empty() && words == "and sequence";
        if close_empty || self.sequence.is_some() && sequence::finish(&words) {
            self.sequence = None;
            self.reply = None;
            pending.due = at.mono_ms;
            self.notice = Some(if pending.text.is_empty() {
                "Sequence ended."
            } else {
                "Sending the instructions."
            });
            return;
        }
        let mut order = order;
        if pending.text.is_empty()
            && let Some((mode, rest)) = sequence::begin(order)
        {
            self.sequence = Some(mode);
            pending.due = at.mono_ms + sequence::PAUSE_MS;
            self.notice = Some(mode.status());
            order = rest;
        }
        if order.is_empty() {
            return;
        }
        if pending.text.len() + order.len() > MAX_TRANSCRIPT {
            self.interrupted(at.mono_ms, "Request too long. Nothing sent.");
            return;
        }
        if self.sequence.is_some() {
            pending.parts.push(pending.text.len());
            pending.changed = true;
        }
        if !pending.text.is_empty() {
            pending.text.push(' ');
        }
        pending.image = None;
        pending.text.push_str(order);
        if self.sequence.is_none()
            && words::route(&pending.text).is_some_and(|(_, rest)| rest.is_empty())
        {
            pending.due = at.mono_ms + CALL_MS;
            self.notice = Some("Listening for the rest of your instruction.");
            return;
        }
        let words = words::plain(&pending.text);
        // The detector can split a single reply at a pause. A permitted opening
        // must not admit unrelated speech before the silence timer fires.
        if self.controls.contextual_replies && self.sequence.is_none() {
            if matches!(pending.began, Began::Window(_)) {
                self.context.need();
            } else {
                self.context.forget_pending();
            }
        } else if pending.began == Began::Window(Window::Short) && !words::follow_up(&words) {
            self.cancel();
            return;
        }
        if self.sequence == Some(Mode::Each) && !sequence::independent(&words) {
            // Keep a fragment open for its target. For a complete but dependent
            // step, wait for the rest of the sequence and send it as a unit.
            if words::silence_ms(&words) < 3_500 {
                self.sequence = Some(Mode::Together);
                self.notice = Some(Mode::Together.status());
            }
            pending.due = at.mono_ms + sequence::PAUSE_MS;
            return;
        }
        if self.sequence == Some(Mode::Together) {
            pending.due = at.mono_ms + sequence::PAUSE_MS;
            return;
        }
        if self.sequence == Some(Mode::Each) {
            pending.image = piece
                .glance
                .and_then(|candidate| candidate.confirm(&pending.text));
            if glance::request(&pending.text, true).is_some() {
                self.notice = Some(if pending.image.is_some() {
                    "Including the requested screen corner with this step."
                } else {
                    "No screen preview was ready. Sending words only."
                });
            }
        }
        let silence = at.sample.saturating_sub(piece.end.unwrap_or(at.sample)) / SAMPLE_MS;
        pending.due = at.mono_ms + words::silence_ms(&words).saturating_sub(silence);
    }

    /// The listener splits continuous speech at 20 seconds. Retire missing
    /// replies in both maps so even a much later answer remains private.
    pub fn expire(&mut self, now: u64) -> Vec<SegId> {
        self.context.expire(now);
        self.expire_gap(now);
        let mut stale = Vec::new();
        let mut interrupted = false;
        let mut heard_name = false;
        self.pieces.retain(|seg, piece| {
            if piece.began_ms + 35_000 >= now {
                return true;
            }
            stale.push(*seg);
            interrupted |= !piece.blocked;
            heard_name |= piece.heard_name && !piece.blocked;
            false
        });
        if interrupted {
            self.withdraw_review();
            self.missed_piece(now, "Recognition timed out. Request not sent.", heard_name);
        }
        stale
    }

    pub fn ready_order(&mut self, now: u64, in_speech: bool) -> Option<Order> {
        if !in_speech
            && self.pieces.is_empty()
            && self.reply.take_if(|reply| reply.until <= now).is_some()
            && self.pending.is_none()
        {
            self.sequence = None;
        }
        if self.pending.is_some()
            && self.pending_phone.is_some()
            && self.pending_phone != self.phone
        {
            self.missed_piece(now, "Phone input changed. Request not sent.", true);
            return None;
        }
        // A long playback pause must not hold private words indefinitely.
        if self.playing == Some(true)
            && self.phone_playback().is_none()
            && self.pending.as_ref().is_some_and(|order| order.due <= now)
        {
            self.cancel();
            self.notice = Some("Sequence timed out. Nothing pending was sent.");
            self.feedback = Some(Cue::Closed);
        }
        if in_speech || self.pieces.values().any(|p| !p.blocked) || self.blocked(now) {
            return None;
        }
        if self.check_expiry(now) {
            return None;
        }
        let order = self.pending.take_if(|order| order.due <= now)?;
        self.pending_phone = None;
        if let Some(mode) = self.sequence {
            if mode == Mode::Together || !sequence::independent(&words::plain(&order.text)) {
                self.cancel();
                self.notice = Some("Sequence timed out. Nothing pending was sent.");
                self.feedback = Some(Cue::Closed);
                return None;
            }
            self.reply = Some(Reply::new(Window::Long, now));
        }
        if order.text.is_empty()
            || words::route(&order.text).is_some_and(|(_, rest)| rest.is_empty())
        {
            if self.notice != Some("Sequence ended.") {
                self.notice = Some("Listening ended without an instruction. Nothing sent.");
                self.feedback = Some(Cue::Closed);
            }
            None
        } else {
            Some(order)
        }
    }
}

/// A local decision for already addressed or manually started input. The
/// machine separately enforces its minimum silence and notices new speech.
/// Zero and one are decisions, not estimates from a language model.
pub fn local_decision(ask: AskId, text: &str, silence_ms: u32) -> Event {
    let plain = words::plain(text);
    let spoken = plain.strip_prefix("please ").unwrap_or(&plain);
    let read_aloud = spoken.starts_with("read ")
        && (spoken.ends_with(" aloud") || spoken.ends_with(" out loud"));
    let explain = read_aloud
        || [
            "explain",
            "elaborate",
            "tell me",
            "read aloud",
            "read it",
            "say that again",
            "what did you do",
            "what happened",
            "what went wrong",
            "why",
            "how so",
            "how did",
        ]
        .iter()
        .any(|start| {
            spoken == *start
                || spoken
                    .strip_prefix(start)
                    .is_some_and(|s| s.starts_with(' '))
        });
    let pause = words::silence_ms(&plain);
    let complete = !plain.is_empty() && (pause <= 1_200 || u64::from(silence_ms) >= pause);
    Event::JudgeAnswer {
        ask,
        complete: if complete { 1.0 } else { 0.0 },
        for_us: 1.0,
        needs_speech: if explain { 1.0 } else { 0.5 },
    }
}
