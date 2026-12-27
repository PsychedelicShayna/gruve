//! Decide locally which complete words are for the assistant. Idle speech stays
//! behind this boundary, including while a result is in flight or a key is pressed.

#[cfg(test)]
mod tests;
mod words;

use std::collections::BTreeMap;

use gruve_events::{Began, Command, EarState, Ending, Event, SegId, State, Window, Witness};
use gruve_steps::WindowAtStart;

use crate::timers::Moment;

const SAMPLE_MS: u64 = 16;
const CALL_MS: u64 = 10_000;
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
            Window::Long => 30_000,
        };
        Self {
            kind,
            until: now + duration,
        }
    }
}

struct Piece {
    from: u64,
    end: Option<u64>,
    began_ms: u64,
    blocked: bool,
    checked: bool,
    heard_name: bool,
    reply: Option<Window>,
    target: Option<WindowAtStart>,
}

pub struct Order {
    pub began: Began,
    pub from: u64,
    pub target: Option<WindowAtStart>,
    pub text: String,
    due: u64,
}

#[derive(Default)]
pub struct HandsFree {
    pub enabled: bool,
    /// Only true after the listener has actually read from the source.
    pub ready: bool,
    pub loading: bool,
    decoder_failed: bool,
    pub dictating: bool,
    pub playing: Option<bool>,
    pub speaking: bool,
    quiet_after: u64,
    busy: bool,
    pieces: BTreeMap<SegId, Piece>,
    pending: Option<Order>,
    reply: Option<Reply>,
    after_voice: Option<Window>,
    cue: bool,
}

impl HandsFree {
    fn cancel(&mut self) {
        self.pending = None;
        self.reply = None;
        self.after_voice = None;
        self.cue = false;
        // The local recogniser can still owe a final transcript. Keep its
        // identity until then so that it cannot enter a later manual turn.
        for piece in self.pieces.values_mut() {
            piece.blocked = true;
            piece.heard_name = false;
            piece.target = None;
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
        self.ready && !self.loading && !self.decoder_failed
    }

    fn blocked(&self, ms: u64) -> bool {
        !self.listener_ready()
            || self.dictating
            || self.speaking
            || self.playing != Some(false)
            || ms < self.quiet_after
    }

    /// Events emitted by the machine are observed too. In particular its voice
    /// is excluded from the PC audio monitor, and must be accounted for here.
    pub fn observe(&mut self, event: &Event, at: Moment) {
        if !self.enabled {
            return;
        }
        let now = at.mono_ms;
        match event {
            Event::MicDown { .. } => {
                self.ready = false;
                self.cancel();
            }
            Event::PcAudio { playing } => {
                self.playing = Some(*playing);
                if *playing {
                    self.cancel();
                } else if self.ready {
                    self.quiet_after = now + TAIL_MS;
                }
            }
            Event::Dictation { active } => {
                self.dictating = *active;
                self.cancel();
                self.quiet_after = now + TAIL_MS;
            }
            Event::VoiceAudible { audible } => {
                self.speaking = *audible;
                if *audible {
                    let reply = self.reply.map(|r| r.kind).or(self.after_voice);
                    self.cancel();
                    self.after_voice = Some(reply.unwrap_or(Window::Short));
                } else {
                    self.quiet_after = now + TAIL_MS;
                    if let Some(kind) = self.after_voice.take() {
                        self.reply = Some(Reply::new(kind, self.quiet_after));
                    }
                }
            }
            Event::Typed { .. }
            | Event::KeyTalk { down: true }
            | Event::User {
                command: Command::Stop,
            }
            | Event::UttEnded {
                ending: Ending::Command(_),
                ..
            } => self.cancel(),
            Event::RunOpen { open } => self.busy = *open,
            Event::ReportSeen { report, .. } if !self.dictating => {
                let kind = match report.state {
                    State::Holding | State::NeedsInput | State::Unclear => Window::Long,
                    State::Complete | State::Yes | State::No | State::Declined | State::Failed => {
                        Window::Short
                    }
                    State::Cancelled => {
                        self.cancel();
                        return;
                    }
                    State::Received | State::Progress => return,
                };
                if self.speaking {
                    self.after_voice = Some(kind);
                } else if self.pending.is_none() {
                    self.reply = Some(Reply::new(kind, now));
                }
            }
            _ => {}
        }
    }

    pub fn description(&self, ear: EarState) -> Option<&'static str> {
        if !self.enabled {
            return None;
        }
        Some(match ear {
            EarState::Off => "Waiting for the local listener.",
            _ if self.dictating => "Wake words paused during dictation.",
            _ if self.speaking => "Wake words paused while Number One is speaking.",
            _ if !self.ready => "Waiting for microphone audio.",
            _ if self.loading => "Loading local speech recognition.",
            _ if self.decoder_failed => {
                "Local speech recognition failed to load. Restart the listener."
            }
            _ if self.playing.is_none() => "Wake words paused until playback can be checked.",
            _ if self.playing == Some(true) => "Wake words paused during playback.",
            EarState::Asleep => "Listening locally for “Number One” or “Computer”.",
            EarState::OpenShort => "Listening for a short follow-up such as “explain”.",
            EarState::OpenLong => "Listening for your answer.",
            _ => "Listening for your order.",
        })
    }

    pub fn showing(&self) -> Option<(EarState, Option<u64>)> {
        if let Some(pending) = &self.pending {
            return Some((EarState::Capturing, Some(pending.due)));
        }
        if self.pieces.values().any(|p| p.heard_name) {
            return Some((EarState::Capturing, None));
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
    /// to one pass over the first second of a piece.
    pub fn prefix(&mut self, seg: SegId, sample: u64) -> Option<(u64, u64)> {
        let piece = self.pieces.get_mut(&seg)?;
        if piece.blocked
            || piece.checked
            || piece.end.is_some()
            || self.pending.is_some()
            || piece.reply.is_some()
            || sample < piece.from + 850 * SAMPLE_MS
        {
            return None;
        }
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
        let (phrase, _) = words::address(text)?;
        if self.blocked(at.mono_ms) || self.pending.is_some() {
            return None;
        }
        let piece = self.pieces.get_mut(&seg)?;
        if !piece.checked
            || piece.blocked
            || piece.heard_name
            || !quiet(piece.from)
            || at.mono_ms > piece.began_ms + 2_700
        {
            return None;
        }
        piece.heard_name = true;
        self.cue = true;
        Some(Event::WakeHeard {
            seg,
            phrase,
            onset: piece.from,
            before: vec![],
            after: vec![],
            quiet_ms: 0,
            witness: Witness::Clear,
            closed: false,
        })
    }

    pub fn show_level(&self, seg: SegId) -> bool {
        self.pieces.get(&seg).is_some_and(|piece| {
            !piece.blocked
                && (piece.heard_name || self.pending.is_some() || piece.reply == Some(Window::Long))
        })
    }

    pub fn take_cue(&mut self) -> bool {
        std::mem::take(&mut self.cue)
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
                let reply = self.reply.filter(|r| r.until > at.mono_ms).map(|r| r.kind);
                self.pieces.insert(
                    *seg,
                    Piece {
                        from: *sample,
                        end: None,
                        began_ms: at.mono_ms,
                        blocked,
                        checked: false,
                        heard_name: false,
                        reply,
                        target: if blocked { None } else { look() },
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
                if !piece.blocked && asleep && !self.blocked(at.mono_ms) {
                    if *witness == Witness::Clear && piece.end.is_some() {
                        self.accept(piece, text, at);
                    } else {
                        self.cancel();
                    }
                }
            }
            Event::TextFailed { seg, .. } => {
                let Some(piece) = self.pieces.remove(seg) else {
                    return false;
                };
                if !piece.blocked {
                    self.cancel();
                }
            }
            _ => return false,
        }
        true
    }

    fn accept(&mut self, piece: Piece, text: &str, at: Moment) {
        let call = words::address(text);
        let order = call.map_or(text.trim(), |(_, rest)| rest);
        let words = words::plain(order);
        if words.is_empty() && call.is_none() {
            return;
        }
        let cancel = matches!(
            words.as_str(),
            "stop" | "cancel" | "cancel that" | "never mind" | "go to sleep"
        );
        if cancel
            && (call.is_some() || self.busy || self.pending.is_some() || piece.reply.is_some())
        {
            self.cancel();
            self.pending = Some(Order {
                began: call.map_or(Began::Window(Window::Short), |(name, _)| Began::Wake(name)),
                from: piece.from,
                target: piece.target,
                text: "Stop.".to_owned(),
                due: at.mono_ms,
            });
            return;
        }
        if let Some(order) = &self.pending {
            if order.text == "Stop." {
                return;
            }
            if order.began == Began::Window(Window::Short) && call.is_some() {
                // A new address starts a new request with its own window target.
                self.pending = None;
            }
        }
        if self.pending.is_none() {
            let began = match (call, piece.reply) {
                (Some((phrase, _)), _) => Began::Wake(phrase),
                (None, Some(Window::Long)) => Began::Window(Window::Long),
                (None, Some(Window::Short)) if words::follow_up(&words) => {
                    Began::Window(Window::Short)
                }
                _ => return,
            };
            self.reply = None;
            self.pending = Some(Order {
                began,
                from: piece.from,
                target: piece.target,
                text: String::new(),
                due: at.mono_ms + CALL_MS,
            });
            self.cue = !piece.heard_name;
        }
        let pending = self.pending.as_mut().unwrap();
        if order.is_empty() {
            return;
        }
        if pending.text.len() + order.len() > MAX_TRANSCRIPT {
            self.cancel();
            return;
        }
        if !pending.text.is_empty() {
            pending.text.push(' ');
        }
        pending.text.push_str(order);
        // The detector can split a single reply at a pause. A permitted opening
        // must not admit unrelated speech before the silence timer fires.
        if pending.began == Began::Window(Window::Short)
            && !words::follow_up(&words::plain(&pending.text))
        {
            self.cancel();
            return;
        }
        let silence = at.sample.saturating_sub(piece.end.unwrap_or(at.sample)) / SAMPLE_MS;
        pending.due = at.mono_ms + words::silence_ms(&words).saturating_sub(silence);
    }

    /// The listener splits continuous speech at 20 seconds. Retire missing
    /// replies in both maps so even a much later answer remains private.
    pub fn expire(&mut self, now: u64) -> Vec<SegId> {
        let mut stale = Vec::new();
        let mut interrupted = false;
        self.pieces.retain(|seg, piece| {
            if piece.began_ms + 35_000 >= now {
                return true;
            }
            stale.push(*seg);
            interrupted |= !piece.blocked;
            false
        });
        if interrupted {
            self.cancel();
        }
        stale
    }

    pub fn ready_order(&mut self, now: u64, in_speech: bool) -> Option<Order> {
        self.reply.take_if(|reply| reply.until <= now);
        if in_speech || self.pieces.values().any(|p| !p.blocked) || self.blocked(now) {
            return None;
        }
        self.pending
            .take_if(|order| order.due <= now)
            .filter(|order| !order.text.is_empty())
    }
}
