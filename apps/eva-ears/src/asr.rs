use std::path::{Path, PathBuf};

use anyhow::Result;
use parakeet_rs::{ExecutionConfig, ParakeetUnified};

use crate::{config::AsrConfig, traits::Asr as AsrTrait, vad::int16_to_f32};

pub struct LazyParakeet {
    model_dir: PathBuf,
    config: AsrConfig,
    inner: Option<ParakeetUnified>,
}

impl LazyParakeet {
    pub fn new(models_dir: &Path, config: &AsrConfig) -> Self {
        Self {
            model_dir: models_dir.join("parakeet"),
            config: config.clone(),
            inner: None,
        }
    }

    fn get(&mut self) -> Result<&mut ParakeetUnified> {
        if self.inner.is_none() {
            eprintln!(
                "eva-ears: loading Parakeet ASR from {}",
                self.model_dir.display()
            );
            let exec = ExecutionConfig::new()
                .with_intra_threads(self.config.intra_threads)
                .with_inter_threads(self.config.inter_threads);
            self.inner = Some(ParakeetUnified::from_pretrained(
                &self.model_dir,
                Some(exec),
            )?);
        }
        Ok(self.inner.as_mut().expect("ASR was just loaded"))
    }
}

impl AsrTrait for LazyParakeet {
    fn transcribe(&mut self, pcm: &[i16]) -> Result<String> {
        let samples = int16_to_f32(pcm);
        Ok(self.get()?.transcribe_audio(samples, 16_000, 1)?)
    }
}
