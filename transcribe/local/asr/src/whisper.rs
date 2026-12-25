use std::ffi::c_void;
use std::path::Path;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::windows::{append, Stop};

unsafe extern "C" fn should_stop(stop: *mut c_void) -> bool {
    (*stop.cast::<Stop>())()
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

    /// None if `stop` became true before the text was complete.
    pub(crate) fn decode(&self, window: &[f32], stop: Stop) -> Result<Option<String>, ()> {
        let mut samples = window.to_vec();
        if samples.len() < 16_000 {
            samples.resize(16_000, 0.0);
        }
        // Keep context across whisper.cpp's own windows, never across recordings.
        let mut state = self.context.create_state().map_err(|_| ())?;
        let mut params = self.params.clone();
        // SAFETY: `stop` outlives this call to `full`, the only user of `params`.
        // The crate's safe setter is not used because it hands the callback a
        // pointer of the wrong type.
        unsafe {
            params.set_abort_callback(Some(should_stop));
            params.set_abort_callback_user_data(std::ptr::from_ref(&stop).cast_mut().cast());
        }
        let decoded = state.full(params, &samples);
        if stop() {
            return Ok(None);
        }
        decoded.map_err(|_| ())?;
        let mut text = String::new();
        for segment in state.as_iter() {
            append(&mut text, segment.to_str().map_err(|_| ())?);
        }
        Ok(Some(text))
    }
}
