use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::{cli::RunArgs, paths};

pub const DEFAULT_CONFIG_TOML: &str = include_str!("../eva-ears.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub models_dir: Option<PathBuf>,
    pub capture: CaptureConfig,
    pub ring: RingConfig,
    pub gate: GateConfig,
    pub vad: VadConfig,
    pub aed: AedConfig,
    pub asr: AsrConfig,
    pub output: OutputConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            models_dir: None,
            capture: CaptureConfig::default(),
            ring: RingConfig::default(),
            gate: GateConfig::default(),
            vad: VadConfig::default(),
            aed: AedConfig::default(),
            asr: AsrConfig::default(),
            output: OutputConfig::default(),
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let Some(path) = path.map(Path::to_path_buf).or_else(|| {
            let default_path = paths::default_config_path();
            default_path.is_file().then_some(default_path)
        }) else {
            return Ok(Self::default());
        };
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("reading config {}", path.display()))?;
        toml::from_str(&raw).with_context(|| format!("parsing config {}", path.display()))
    }

    pub fn with_cli(mut self, args: &RunArgs) -> Self {
        if let Some(models_dir) = &args.models_dir {
            self.models_dir = Some(models_dir.clone());
        }
        self
    }

    pub fn resolve_models_dir(&self) -> PathBuf {
        std::env::var_os("EVA_MODELS_DIR")
            .map(|path| paths::expand_path(&path.to_string_lossy()))
            .or_else(|| {
                self.models_dir
                    .as_ref()
                    .map(|path| paths::expand_path(&path.display().to_string()))
            })
            .unwrap_or_else(paths::default_models_dir)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub device: String,
    pub sample_rate: u32,
    pub chunk_ms: u32,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            device: "default".to_string(),
            sample_rate: 16_000,
            chunk_ms: 32,
        }
    }
}

impl CaptureConfig {
    pub fn chunk_samples(&self) -> usize {
        ((self.sample_rate as u64 * self.chunk_ms as u64) / 1_000).max(1) as usize
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RingConfig {
    pub seconds: u32,
}

impl Default for RingConfig {
    fn default() -> Self {
        Self { seconds: 30 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GateConfig {
    pub enabled: bool,
    pub min_rms: f32,
    pub min_rms_delta: f32,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_rms: 120.0,
            min_rms_delta: 450.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct VadConfig {
    pub speech_threshold: f32,
    pub min_speech_frames: u32,
    pub min_silence_frames: u32,
    pub pad_start_frames: u32,
    pub pad_end_frames: u32,
    pub max_speech_frames: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            speech_threshold: 0.4,
            min_speech_frames: 8,
            min_silence_frames: 100,
            pad_start_frames: 5,
            pad_end_frames: 30,
            max_speech_frames: 2_000,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AedConfig {
    pub enabled: bool,
    pub min_speech_prob: f32,
}

impl Default for AedConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_speech_prob: 0.5,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AsrConfig {
    pub intra_threads: usize,
    pub inter_threads: usize,
}

impl Default for AsrConfig {
    fn default() -> Self {
        Self {
            intra_threads: 2,
            inter_threads: 1,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub sink: String,
    pub format: String,
    pub emit_nonspeech: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            sink: paths::default_output_sink(),
            format: "jsonl".to_string(),
            emit_nonspeech: false,
        }
    }
}
