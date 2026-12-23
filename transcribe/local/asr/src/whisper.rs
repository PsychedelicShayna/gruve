use std::ffi::c_void;
use std::path::Path;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::early::{key, Early};

unsafe extern "C" fn outdated(early: *mut c_void) -> bool {
    (*early.cast::<Early>()).outdated()
}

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

    /// None if the audio was a guess that turned out wrong.
    pub(crate) fn decode(&self, mut samples: Vec<f32>, early: &mut Early) -> Result<Option<String>, ()> {
        let audio = key(&samples);
        let recorded = samples.len();
        if let Some(text) = early.get(audio) {
            let text = text.to_owned();
            early.report(audio, 0..recorded, false);
            return Ok(Some(text));
        }
        if early.outdated() {
            return Ok(None);
        }
        if samples.len() < 16_000 {
            samples.resize(16_000, 0.0);
        }
        // Keep context across whisper.cpp's own windows, never across recordings.
        let mut state = self.context.create_state().map_err(|_| ())?;
        let mut params = self.params.clone();
        // SAFETY: `early` outlives this call to `full`, the only user of `params`,
        // and nothing changes it meanwhile. The crate's safe setter is not used
        // because it hands the callback a pointer of the wrong type.
        unsafe {
            params.set_abort_callback(Some(outdated));
            params.set_abort_callback_user_data(std::ptr::from_mut(early).cast());
        }
        let decoded = state.full(params, &samples);
        if early.outdated() {
            return Ok(None);
        }
        decoded.map_err(|_| ())?;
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
        early.keep(audio, &text);
        early.report(audio, 0..recorded, false);
        Ok(Some(text))
    }
}
