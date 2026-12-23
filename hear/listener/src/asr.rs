use std::{
    path::Path,
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, anyhow};
use parakeet_rs::{ExecutionConfig, ParakeetUnified};

use crate::{config::AsrConfig, traits::Asr as AsrTrait, vad::int16_to_f32};

/// Loading takes seconds, so it starts with the session, while the first phrase is still being
/// spoken. The first transcription waits for whatever is left of it.
pub struct Parakeet {
    loading: Option<JoinHandle<Result<ParakeetUnified>>>,
    inner: Option<ParakeetUnified>,
}

impl Parakeet {
    pub fn start_loading(models_dir: &Path, config: &AsrConfig) -> Result<Self> {
        let model_dir = models_dir.join("parakeet");
        let (intra, inter) = (config.intra_threads, config.inter_threads);
        eprintln!(
            "gruve-listen: loading Parakeet ASR from {}",
            model_dir.display()
        );
        let loading = thread::Builder::new()
            .name("load-parakeet".into())
            .spawn(move || {
                let exec = ExecutionConfig::new()
                    .with_intra_threads(intra)
                    .with_inter_threads(inter);
                Ok(ParakeetUnified::from_pretrained(&model_dir, Some(exec))?)
            })
            .context("starting the thread that loads Parakeet")?;
        Ok(Self {
            loading: Some(loading),
            inner: None,
        })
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

impl AsrTrait for Parakeet {
    fn transcribe(&mut self, pcm: &[i16]) -> Result<String> {
        let samples = int16_to_f32(pcm);
        Ok(self.get()?.transcribe_audio(samples, 16_000, 1)?)
    }
}
