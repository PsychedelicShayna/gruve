use anyhow::Result;
use serde::Serialize;

pub trait SampleSource: Iterator<Item = Vec<i16>> {}
impl<T> SampleSource for T where T: Iterator<Item = Vec<i16>> {}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum VadEvent {
    SpeechStart { start_sample: u64, end_sample: u64 },
    SpeechEnd { start_sample: u64, end_sample: u64 },
}

impl VadEvent {
    pub fn sample_range(&self) -> Option<(u64, u64)> {
        match *self {
            Self::SpeechEnd {
                start_sample,
                end_sample,
            } => Some((start_sample, end_sample)),
            Self::SpeechStart { .. } => None,
        }
    }
}

pub trait Vad {
    fn push(&mut self, pcm: &[i16]) -> Result<Vec<VadEvent>>;
    fn flush(&mut self) -> Result<Option<VadEvent>>;
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Label {
    Speech,
    Music,
    Noise,
}

impl Label {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Speech => "speech",
            Self::Music => "music",
            Self::Noise => "noise",
        }
    }
}

pub trait Aed {
    fn classify(&mut self, pcm: &[i16]) -> Result<Label>;
}

pub trait Asr {
    fn transcribe(&mut self, pcm: &[i16]) -> Result<String>;
}

#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub label: Label,
}

pub trait OutputSink {
    fn emit(&mut self, segment: &Segment) -> Result<()>;
}
