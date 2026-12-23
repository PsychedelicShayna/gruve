use std::path::Path;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub(crate) struct Whisper {
    context: WhisperContext,
    params: FullParams<'static, 'static>,
}

impl Whisper {
    pub(crate) fn load(model_dir: &Path, model: &str, language: &str) -> Result<Self, ()> {
        let filename = match model {
            "whisper-base" => "ggml-base.bin",
            "whisper-large-v3-turbo" => "ggml-large-v3-turbo.bin",
            "whisper-small" => "ggml-small.bin",
            _ => return Err(()),
        };
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(match language {
            "en" => Some("en"),
            "es" => Some("es"),
            "de" => Some("de"),
            "auto" => None,
            _ => return Err(()),
        });
        params.set_n_threads(4);
        params.set_translate(false);
        params.set_no_context(false);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);

        let mut options = WhisperContextParameters::default();
        options.use_gpu(false);
        let context = WhisperContext::new_with_params(model_dir.join(filename), options)
            .map_err(|_| ())?;
        Ok(Self { context, params })
    }

    pub(crate) fn decode(&self, mut samples: Vec<f32>) -> Result<String, ()> {
        if samples.len() < 16_000 {
            samples.resize(16_000, 0.0);
        }
        // Keep context across whisper.cpp's own windows, never across recordings.
        let mut state = self.context.create_state().map_err(|_| ())?;
        state.full(self.params.clone(), &samples).map_err(|_| ())?;
        let mut text = String::new();
        for segment in state.as_iter() {
            let part = segment.to_str().map_err(|_| ())?.trim();
            if !part.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
            }
        }
        Ok(text)
    }
}
