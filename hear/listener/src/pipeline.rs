use std::{collections::VecDeque, path::PathBuf};

use anyhow::{Context, Result};
use gruve_parakeet::Parakeet;

use crate::{
    aed::FireRedAed,
    config::{Config, GateConfig},
    ring::RingBuffer,
    traits::{Aed, Label, OutputSink, Segment, Vad, VadEvent},
    vad::FireRedVad,
};

pub struct Pipeline {
    vad: FireRedVad,
    aed: FireRedAed,
    asr: Parakeet,
    output: Box<dyn OutputSink>,
    ring: RingBuffer,
    gate: GateConfig,
    idle_gate: IdleGate,
    vad_has_open_speech: bool,
    muted: bool,
    pad_end_samples: usize,
}

impl Pipeline {
    pub fn new(config: Config, models_dir: PathBuf, output: Box<dyn OutputSink>) -> Result<Self> {
        let ring_samples = config.ring.seconds as usize * config.capture.sample_rate as usize;
        let samples_per_frame = (config.capture.sample_rate as usize / 100).max(1);
        let pad_end_samples = config.vad.pad_end_frames as usize * samples_per_frame;
        let max_segment_samples = (config.vad.max_speech_frames as usize
            + config.vad.min_silence_frames as usize
            + config.vad.pad_start_frames as usize)
            * samples_per_frame;
        if max_segment_samples > ring_samples {
            eprintln!(
                "gruve-listen: warning: [vad] max_speech_frames + min_silence_frames + pad_start_frames \
                 ({:.1}s) exceeds [ring] seconds ({}s); overlong segments will be truncated to the \
                 newest ring audio instead of extracted losslessly",
                max_segment_samples as f64 / config.capture.sample_rate as f64,
                config.ring.seconds,
            );
        }
        let idle_gate = IdleGate::new(
            config.capture.sample_rate as usize,
            config.capture.chunk_samples(),
        );
        // First, so it loads while the others do.
        let asr = Parakeet::start_loading(&models_dir, &config.asr)?;
        Ok(Self {
            vad: FireRedVad::new(&models_dir, &config.vad).context("loading VAD")?,
            aed: FireRedAed::new(&models_dir, &config.aed, &config.vad).context("loading AED")?,
            asr,
            output,
            ring: RingBuffer::new(ring_samples.max(16_000)),
            gate: config.gate,
            idle_gate,
            vad_has_open_speech: false,
            muted: false,
            pad_end_samples,
        })
    }

    pub fn push(&mut self, pcm: &[i16], muted: bool) -> Result<()> {
        if muted {
            if !self.muted {
                self.idle_gate.clear();
                self.vad.reset();
                self.vad_has_open_speech = false;
                self.muted = true;
            }
            return Ok(());
        }
        if self.muted {
            self.idle_gate.clear();
            self.vad.reset();
            self.vad_has_open_speech = false;
            self.muted = false;
        }
        self.ring.push(pcm);
        let end_sample = self.ring.end_sample();
        let events = if !self.gate.enabled || self.vad_has_open_speech {
            self.idle_gate.clear();
            let start_sample = end_sample.saturating_sub(pcm.len() as u64);
            self.vad.set_next_input_start(start_sample);
            self.vad.push(pcm)?
        } else if self.idle_gate.observe(pcm, &self.gate) {
            let (start_sample, vad_pcm) = self.idle_gate.drain(end_sample);
            self.vad.set_next_input_start(start_sample);
            self.vad.push(&vad_pcm)?
        } else {
            return Ok(());
        };
        self.handle_events(events)
    }

    pub fn flush(&mut self) -> Result<()> {
        if let Some(event) = self.vad.flush()? {
            self.handle_events(vec![event])?;
        }
        Ok(())
    }

    fn handle_events(&mut self, events: Vec<VadEvent>) -> Result<()> {
        for event in events {
            match event {
                VadEvent::SpeechStart { .. } => {
                    self.vad_has_open_speech = true;
                    continue;
                }
                VadEvent::SpeechEnd { .. } => {
                    self.vad_has_open_speech = false;
                }
            }
            let Some((start, end)) = event.sample_range() else {
                continue;
            };
            if self.muted {
                continue;
            }
            // Clamp the requested span to the audio the ring still holds.
            // A segment that outlived the ring (e.g. a merged utterance longer
            // than [ring] seconds) is transcribed best-effort from the newest
            // retained audio instead of being dropped wholesale.
            let clamped_start = start.max(self.ring.start_sample());
            let clamped_end = end.min(self.ring.end_sample());
            if clamped_start != start || clamped_end != end {
                eprintln!(
                    "gruve-listen: segment {start}..{end} exceeds ring window; \
                     clamped to {clamped_start}..{clamped_end}"
                );
            }
            let (start, end) = (clamped_start, clamped_end);
            if end <= start {
                eprintln!("gruve-listen: dropped segment entirely outside ring window");
                continue;
            }
            let Some(pcm) = self.ring.slice(start, end) else {
                eprintln!(
                    "gruve-listen: dropped segment outside ring window ({start}..{end} samples)"
                );
                continue;
            };
            if self.gate.enabled
                && !has_live_envelope(&pcm, self.gate.min_rms, self.gate.min_rms_delta)
            {
                self.output.emit(&Segment {
                    text: String::new(),
                    start_ms: samples_to_ms(start),
                    end_ms: samples_to_ms(end),
                    label: Label::Noise,
                })?;
                continue;
            }
            let label = self.aed.classify(&pcm)?;
            if label != Label::Speech {
                self.output.emit(&Segment {
                    text: String::new(),
                    start_ms: samples_to_ms(start),
                    end_ms: samples_to_ms(end),
                    label,
                })?;
                continue;
            }
            let asr_pcm = trim_trailing_low_energy(&pcm, self.pad_end_samples);
            let text = self.asr.transcribe(asr_pcm)?.trim().to_string();
            if text.is_empty() {
                continue;
            }
            self.output.emit(&Segment {
                text,
                start_ms: samples_to_ms(start),
                end_ms: samples_to_ms(start + asr_pcm.len() as u64),
                label,
            })?;
        }
        Ok(())
    }
}

struct IdleGate {
    buffered: VecDeque<i16>,
    rms: VecDeque<f32>,
    max_buffer_samples: usize,
    max_rms_chunks: usize,
}

impl IdleGate {
    const PREROLL_MS: usize = 500;
    const ENVELOPE_MS: usize = 640;
    const MIN_HISTORY_CHUNKS: usize = 4;

    fn new(sample_rate: usize, chunk_samples: usize) -> Self {
        Self {
            buffered: VecDeque::new(),
            rms: VecDeque::new(),
            max_buffer_samples: (sample_rate * Self::PREROLL_MS / 1_000)
                .saturating_add(chunk_samples)
                .max(chunk_samples),
            max_rms_chunks: (sample_rate * Self::ENVELOPE_MS / 1_000)
                .checked_div(chunk_samples.max(1))
                .unwrap_or(1)
                .max(Self::MIN_HISTORY_CHUNKS),
        }
    }

    fn observe(&mut self, pcm: &[i16], gate: &GateConfig) -> bool {
        self.buffered.extend(pcm.iter().copied());
        while self.buffered.len() > self.max_buffer_samples {
            self.buffered.pop_front();
        }

        self.rms.push_back(rms(pcm));
        while self.rms.len() > self.max_rms_chunks {
            self.rms.pop_front();
        }

        if self.rms.len() < Self::MIN_HISTORY_CHUNKS {
            return false;
        }
        let mut values = self.rms.iter().copied().collect::<Vec<_>>();
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p10 = values[values.len() / 10];
        let p90 = values[(values.len() * 9 / 10).min(values.len() - 1)];
        let current = *self.rms.back().unwrap_or(&0.0);

        current >= gate.min_rms
            && (p90 - p10 >= gate.min_rms_delta || current - p10 >= gate.min_rms_delta)
    }

    fn drain(&mut self, end_sample: u64) -> (u64, Vec<i16>) {
        let len = self.buffered.len();
        let start_sample = end_sample.saturating_sub(len as u64);
        let pcm = self.buffered.drain(..).collect();
        self.rms.clear();
        (start_sample, pcm)
    }

    fn clear(&mut self) {
        self.buffered.clear();
        self.rms.clear();
    }
}

fn samples_to_ms(samples: u64) -> u64 {
    samples.saturating_mul(1_000) / 16_000
}

fn rms(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum = pcm
        .iter()
        .map(|&s| {
            let s = s as f32;
            s * s
        })
        .sum::<f32>();
    (sum / pcm.len() as f32).sqrt()
}

fn has_live_envelope(pcm: &[i16], min_rms: f32, min_rms_delta: f32) -> bool {
    const FRAME: usize = 400;
    const HOP: usize = 160;
    if pcm.len() < FRAME {
        return false;
    }
    let mut rms = Vec::new();
    let mut offset = 0usize;
    while offset + FRAME <= pcm.len() {
        let sum = pcm[offset..offset + FRAME]
            .iter()
            .map(|&s| {
                let s = s as f32;
                s * s
            })
            .sum::<f32>();
        rms.push((sum / FRAME as f32).sqrt());
        offset += HOP;
    }
    if rms.is_empty() {
        return false;
    }
    let mean = rms.iter().sum::<f32>() / rms.len() as f32;
    if mean < min_rms {
        return false;
    }
    rms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p10 = rms[rms.len() / 10];
    let p90 = rms[(rms.len() * 9 / 10).min(rms.len() - 1)];
    p90 - p10 >= min_rms_delta
}

/// Trim a long low-energy tail (mostly the VAD's min_silence run) off the
/// audio handed to ASR, but always keep `pad_end_samples` of audio past the
/// point where the low-energy run begins.
///
/// The pad matters because the "low energy" run is detected with a dynamic
/// threshold, so quiet-but-real speech — unvoiced final syllables like the
/// "-nt" of "agent" — is regularly counted as part of the tail. Without the
/// pad (and with the old extra 80 ms backoff into speech) those finals were
/// cut from the ASR input, which dropped short trailing words.
fn trim_trailing_low_energy(pcm: &[i16], pad_end_samples: usize) -> &[i16] {
    const FRAME: usize = 400;
    const HOP: usize = 160;
    const MIN_TAIL_FRAMES: usize = 90;
    const MAX_TRIM_FLOOR_RMS: f32 = 3_300.0;
    const LOW_RATIO: f32 = 0.35;

    let rms = frame_rms(pcm, FRAME, HOP);
    if rms.is_empty() {
        return pcm;
    }
    let (threshold, floor_rms) = low_energy_threshold(&rms, LOW_RATIO);
    if floor_rms > MAX_TRIM_FLOOR_RMS {
        return pcm;
    }
    let mut low_frames = 0usize;
    for value in rms.iter().rev() {
        if *value < threshold {
            low_frames += 1;
        } else {
            break;
        }
    }
    if low_frames < MIN_TAIL_FRAMES {
        return pcm;
    }

    let tail_start_frame = rms.len().saturating_sub(low_frames);
    let tail_start = tail_start_frame.saturating_mul(HOP);
    let trim_at = tail_start.saturating_add(pad_end_samples).min(pcm.len());
    if trim_at < pcm.len() {
        &pcm[..trim_at]
    } else {
        pcm
    }
}

fn frame_rms(pcm: &[i16], frame: usize, hop: usize) -> Vec<f32> {
    if pcm.len() < frame {
        return Vec::new();
    }
    let mut rms = Vec::new();
    let mut offset = 0usize;
    while offset + frame <= pcm.len() {
        let sum = pcm[offset..offset + frame]
            .iter()
            .map(|&s| {
                let s = s as f32;
                s * s
            })
            .sum::<f32>();
        rms.push((sum / frame as f32).sqrt());
        offset += hop;
    }
    rms
}

fn low_energy_threshold(rms: &[f32], ratio: f32) -> (f32, f32) {
    let mut sorted = rms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p10 = sorted[sorted.len() / 10];
    let p90 = sorted[(sorted.len() * 9 / 10).min(sorted.len() - 1)];
    (p10 + (p90 - p10) * ratio, p10)
}
