//! Glyph table and the expanded delivery row. Wide set is block-owned.

use std::borrow::Cow;
use std::ffi::OsStr;

use bnuuy_rustblocks::colors::{self, Color};
use bnuuy_rustblocks::pango::Span;
use bnuuy_rustblocks::text::{self, sanitize_ascii};
use bnuuy_rustblocks::widget::Row;

use crate::stt::{Intent, Phase};

pub const WIDE: &[char] = &['◯', '◉', '●', '→', '…'];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Glyph,
    Gap,
    Engine,
    Preset,
    Arrow,
    Method,
    Notice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Engine,
    Preset,
    Method,
}

pub struct Look {
    pub glyph: &'static str,
    pub color: Color,
    pub intent: Intent,
}

pub fn look(phase: Phase) -> Look {
    let intent = phase.intent();
    let (glyph, color) = match phase {
        Phase::Offline => ("◌", colors::FG_DIM),
        Phase::Idle => ("◯", colors::BLUE),
        Phase::IdleWarned => ("◯", colors::YELLOW),
        Phase::Starting => ("◉", colors::BLUE),
        Phase::Recording | Phase::Connected => ("●", colors::BLUE),
        Phase::Queued => ("◯", colors::AQUA),
        Phase::Transcribing | Phase::Delivering => ("●", colors::FG_DIM),
        Phase::Error => ("◯", colors::RED),
        Phase::Unknown => ("?", colors::ORANGE),
    };
    Look {
        glyph,
        color,
        intent,
    }
}

pub fn tts_look(activity: crate::tts::Activity) -> (&'static str, Color) {
    use crate::tts::Activity::*;
    match activity {
        Offline => ("◌", colors::FG_DIM),
        Unknown => ("?", colors::ORANGE),
        Idle => ("◯", colors::BLUE),
        IdleWarned => ("◯", colors::YELLOW),
        Queued => ("◉", colors::FG_DIM),
        Synthesizing => ("◉", colors::AQUA),
        Playing => ("●", colors::GREEN),
        Error => ("◯", colors::RED),
    }
}

pub fn build_tts_row(state: &crate::tts::State, open: bool) -> Row<Tag> {
    let (glyph, color) = tts_look(state.activity);
    let mut row = Row::new(WIDE);
    row.seg(Tag::Glyph).run(glyph, span(color));
    row.seg(Tag::Preset).run(" ", span(colors::FG)).run(state.provider.map_or("TTS", |p| p.name()), span(colors::FG));
    if open {
        if !state.voice.is_empty() {
            row.seg(Tag::Method).run(" · ", span(colors::FG_DIM)).run(&state.voice, span(colors::FG));
        }
        if !state.notice.is_empty() {
            let color = if state.notice == "local tts offline" {
                colors::ORANGE
            } else if state.activity == crate::tts::Activity::Error {
                colors::RED
            } else {
                colors::FG_DIM
            };
            row.seg(Tag::Notice).run(" ", span(color)).run(&truncate_cells(&state.notice, 40), span(color));
        }
    }
    row
}

pub fn span(color: Color) -> Span {
    Span::default().foreground(colors::hex(color))
}

pub fn engine_label(engine: &str) -> Cow<'static, str> {
    Cow::Borrowed(match engine {
        "" => "?",
        "assemblyai" => "AssemblyAI 3.7",
        "soniox" => "Soniox v6",
        "openai/gpt-transcribe" => "GPT Transcribe",
        "openai/gpt-4o-mini-transcribe" => "4o Mini STT",
        "openai/gpt-4o-transcribe" => "4o STT",
        "openai/whisper-1" => "Whisper API",
        "parakeet" => "Parakeet",
        "parakeet-classic" => "Parakeet phrases",
        "local/nemotron-streaming-en-0.6b" => "Nemotron EN",
        "local/parakeet-tdt-0.6b-v3" => "Parakeet v3",
        "local/whisper-base" => "Whisper Base",
        "local/whisper-large-v3-turbo" => "Whisper Turbo",
        "local/whisper-small" => "Whisper Small",
        "xai" => "Grok",
        "assemblyai/universal-2" => "Universal 2",
        "assemblyai/universal-3-pro" => "Universal 3 Pro",
        "assemblyai/universal-3-5-pro" => "Universal 3.5 Pro",
        "soniox/stt-async-v5" => "Soniox v5",
        "openai/gpt-4o-transcribe-diarize" => "4o Diarize",
        "segments-assemblyai" => "AssemblyAI 3.7 · Segmented",
        "segments-soniox" => "Soniox v6 · Segmented",
        "segmented/openai/gpt-transcribe" => "GPT Transcribe · Segmented",
        "segmented/openai/gpt-4o-mini-transcribe" => "4o Mini STT · Segmented",
        "segmented/openai/gpt-4o-transcribe" => "4o STT · Segmented",
        "segmented/openai/whisper-1" => "Whisper API · Segmented",
        "segmented/local/parakeet-tdt-0.6b-v3" => "Parakeet v3 · Segmented",
        "segmented/local/whisper-base" => "Whisper Base · Segmented",
        "segmented/local/whisper-large-v3-turbo" => "Whisper Turbo · Segmented",
        "segmented/local/whisper-small" => "Whisper Small · Segmented",
        "segments" => "Grok · Segmented",
        "segmented/assemblyai/universal-2" => "Universal 2 · Segmented",
        "segmented/assemblyai/universal-3-pro" => "Universal 3 Pro · Segmented",
        "segmented/assemblyai/universal-3-5-pro" => "Universal 3.5 Pro · Segmented",
        "segmented/soniox/stt-async-v5" => "Soniox v5 · Segmented",
        "segmented/openai/gpt-4o-transcribe-diarize" => "4o Diarize · Segmented",
        "streaming/soniox/stt-rt-v6" => "Soniox v6 · Streaming",
        "streaming/soniox/stt-rt-v5" => "Soniox v5 · Streaming",
        "streaming/assemblyai/assemblyai-stt-3-7-realtime" => "AssemblyAI 3.7 · Streaming",
        "streaming/assemblyai/assemblyai-stt-3-7-realtime-agent" => "AssemblyAI Agent · Streaming",
        "streaming/assemblyai/universal-3-6-pro" => "Universal 3.6 Pro · Streaming",
        "streaming/assemblyai/universal-3-5-pro" => "Universal 3.5 Pro · Streaming",
        "streaming/assemblyai/universal-streaming-english" => "Universal English · Streaming",
        "streaming/assemblyai/universal-streaming-multilingual" => "Universal Multi · Streaming",
        "streaming/xai/grok-voice-transcribe-2.0" => "Grok Voice 2 · Streaming",
        "streaming/openai/gpt-live-transcribe" => "OpenAI Realtime · Streaming",
        "streaming/openai/gpt-transcribe" => "GPT Transcribe · Streaming",
        "streaming/openai/gpt-4o-mini-transcribe" => "4o Mini STT · Streaming",
        "streaming/openai/gpt-4o-transcribe" => "4o STT · Streaming",
        "streaming/openai/whisper-1" => "Whisper API · Streaming",
        custom => return Cow::Owned(truncate_cells(&sanitize_ascii(custom), 16)),
    })
}

pub fn abbreviate_input(raw: &str) -> String {
    match raw {
        "ctrl-v" => "C".to_string(),
        "ctrl-shift-v" => "S".to_string(),
        "type" => "T".to_string(),
        other => sanitize_ascii(other),
    }
}

pub fn display_os(raw: &OsStr) -> String {
    sanitize_ascii(&raw.to_string_lossy())
}

/// Truncate to `max` cells. The ellipsis counts as 2.
pub fn truncate_cells(s: &str, max: usize) -> String {
    if text::cells(s, WIDE) <= max {
        return s.to_string();
    }
    let ellipsis = '…';
    let budget = max.saturating_sub(text::cell_width(ellipsis, WIDE));
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let width = text::cell_width(ch, WIDE);
        if used + width > budget {
            break;
        }
        out.push(ch);
        used += width;
    }
    out.push(ellipsis);
    out
}

pub enum NoticeKind {
    Error(String),
    Local(String),
    Pipeline(String),
}

pub fn build_row(
    phase: Phase,
    engine: &str,
    preset: &str,
    method: &str,
    side: Side,
    notice: Option<&NoticeKind>,
) -> Row<Tag> {
    let look = look(phase);
    let mut row = Row::new(WIDE);
    row.seg(Tag::Glyph).run(look.glyph, span(look.color));
    row.seg(Tag::Gap).run(" ", span(colors::FG_DIM));
    push_choice(&mut row, Tag::Engine, engine, side == Side::Engine);
    row.seg(Tag::Arrow).run(" → ", span(colors::FG_DIM));
    push_choice(&mut row, Tag::Preset, preset, side == Side::Preset);
    row.seg(Tag::Arrow).run(" → ", span(colors::FG_DIM));
    push_choice(&mut row, Tag::Method, method, side == Side::Method);
    if let Some(notice) = notice {
        let (text, color) = match notice {
            NoticeKind::Error(text) => (text, colors::RED),
            NoticeKind::Local(text) => (text, colors::ORANGE),
            NoticeKind::Pipeline(text) => (text, colors::FG_DIM),
        };
        let shown = truncate_cells(text, 40);
        row.seg(Tag::Notice)
            .run(" ", span(color))
            .run(&shown, span(color));
    }
    row
}

fn push_choice(row: &mut Row<Tag>, tag: Tag, name: &str, selected: bool) {
    if selected {
        row.seg(tag)
            .run("[", span(colors::AQUA))
            .run(name, span(colors::FG))
            .run("]", span(colors::AQUA));
    } else {
        row.seg(tag)
            .run(" ", span(colors::FG_DIM))
            .run(name, span(colors::FG_DIM))
            .run(" ", span(colors::FG_DIM));
    }
}

pub fn tag_name(tag: Tag) -> &'static str {
    match tag {
        Tag::Glyph => "Glyph",
        Tag::Gap => "Gap",
        Tag::Engine => "Engine",
        Tag::Preset => "Preset",
        Tag::Arrow => "Arrow",
        Tag::Method => "Method",
        Tag::Notice => "Notice",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_engine_labels_are_single_line_and_bounded() {
        assert_eq!(engine_label(""), "?");
        assert_eq!(engine_label("example-provider-extra"), "example-provid…");
        let label = engine_label("custom\n\tprovider");
        assert!(!label.contains(['\n', '\t']));
        assert!(text::cells(&label, WIDE) <= 16);
    }
}
