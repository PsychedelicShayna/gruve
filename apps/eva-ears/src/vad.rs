use std::{path::Path, time::Duration};

use anyhow::Result;
use firered_vad::{SpeechSegment, VadOptions};

use crate::{
    config::VadConfig,
    traits::{Vad as VadTrait, VadEvent},
};

pub struct FireRedVad {
    inner: firered_vad::Vad,
    pushed_samples: u64,
    timeline_offset: u64,
}

impl FireRedVad {
    pub fn new(models_dir: &Path, config: &VadConfig) -> Result<Self> {
        let vad_model = models_dir.join("vad/fireredvad_stream_vad_with_cache.onnx");
        let cmvn = models_dir.join("vad/cmvn.ark");
        let options = VadOptions::new()
            .with_speech_threshold(config.speech_threshold)
            .with_min_speech_duration(frames(config.min_speech_frames))
            .with_min_silence_duration(frames(config.min_silence_frames))
            .with_pad_start(frames(config.pad_start_frames))
            .with_max_speech_duration(frames(config.max_speech_frames));
        Ok(Self {
            inner: firered_vad::Vad::from_file_with_cmvn(vad_model, cmvn, options)?,
            pushed_samples: 0,
            timeline_offset: 0,
        })
    }

    pub fn set_next_input_start(&mut self, start_sample: u64) {
        self.timeline_offset = start_sample.saturating_sub(self.pushed_samples);
    }

    pub fn reset(&mut self) {
        self.inner.reset();
        self.pushed_samples = 0;
        self.timeline_offset = 0;
    }
}

impl VadTrait for FireRedVad {
    fn push(&mut self, pcm: &[i16]) -> Result<Vec<VadEvent>> {
        let samples = int16_to_f32(pcm);
        let mut events = Vec::new();
        let first_segment = self.inner.push_samples(&samples)?;
        self.pushed_samples += pcm.len() as u64;
        for frame in self.inner.recent_frames() {
            if frame.is_speech_start() {
                if let Some(start) = frame.speech_start_frame() {
                    events.push(VadEvent::SpeechStart {
                        start_sample: ((start + 1) * 160) + self.timeline_offset,
                        end_sample: ((frame.frame_index() + 1) * 160) + self.timeline_offset,
                    });
                }
            }
        }
        if let Some(segment) = first_segment {
            events.push(segment_to_event(segment, self.timeline_offset));
        }
        while let Some(segment) = self.inner.push_samples(&[])? {
            events.push(segment_to_event(segment, self.timeline_offset));
        }
        Ok(events)
    }

    fn flush(&mut self) -> Result<Option<VadEvent>> {
        Ok(self
            .inner
            .finish()?
            .map(|segment| segment_to_event(segment, self.timeline_offset)))
    }
}

pub fn int16_to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| s as f32 / 32_768.0).collect()
}

fn frames(count: u32) -> Duration {
    Duration::from_millis(count as u64 * 10)
}

fn segment_to_event(segment: SpeechSegment, offset: u64) -> VadEvent {
    VadEvent::SpeechEnd {
        start_sample: segment.start_sample() + offset,
        end_sample: segment.end_sample() + offset,
    }
}
