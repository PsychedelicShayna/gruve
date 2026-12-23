//! Parakeet, the recogniser of the listener. It is a library, so its model stays in the memory of
//! the one program that uses it.

use std::{
    path::Path,
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, anyhow};
use parakeet_rs::{ExecutionConfig, ParakeetUnified};
use serde::Deserialize;

/// Whatever the settings say. Parakeet holds two models, and each gets this many threads.
const MOST_THREADS: usize = 4;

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

/// Loading takes seconds, so it starts with the session, while the first phrase is still being
/// spoken. The first transcription waits for whatever is left of it.
pub struct Parakeet {
    loading: Option<JoinHandle<Result<ParakeetUnified>>>,
    inner: Option<ParakeetUnified>,
}

impl Parakeet {
    pub fn start_loading(models_dir: &Path, config: &AsrConfig) -> Result<Self> {
        let model_dir = models_dir.join("parakeet");
        // Zero would mean a thread for every core.
        let intra = config.intra_threads.clamp(1, MOST_THREADS);
        let inter = config.inter_threads.clamp(1, MOST_THREADS);
        eprintln!(
            "loading Parakeet from {}",
            model_dir.display()
        );
        let loading = thread::Builder::new()
            .name("load-parakeet".into())
            .spawn(move || {
                let exec = ExecutionConfig::new()
                    .with_intra_threads(intra)
                    .with_inter_threads(inter)
                    // Threads that wait for work sleep. By default they spin.
                    .with_custom_configure(|session| Ok(session.with_intra_op_spinning(false)?));
                Ok(ParakeetUnified::from_pretrained(&model_dir, Some(exec))?)
            })
            .context("starting the thread that loads Parakeet")?;
        Ok(Self {
            loading: Some(loading),
            inner: None,
        })
    }

    /// `pcm` is mono at 16 kHz.
    pub fn transcribe(&mut self, pcm: &[i16]) -> Result<String> {
        let samples = pcm.iter().map(|&s| s as f32 / 32_768.0).collect();
        Ok(self.get()?.transcribe_audio(samples, 16_000, 1)?)
    }

    fn get(&mut self) -> Result<&mut ParakeetUnified> {
        if let Some(loading) = self.loading.take() {
            let model = loading
                .join()
                .map_err(|_| anyhow!("loading Parakeet panicked"))?;
            self.inner = Some(model.context("loading Parakeet")?);
        }
        self.inner.as_mut().context("Parakeet did not load")
    }
}

impl Drop for Parakeet {
    /// Exiting while ONNX Runtime still loads on another thread could crash, so wait for it.
    fn drop(&mut self) {
        if let Some(loading) = self.loading.take() {
            let _ = loading.join();
        }
    }
}
