use std::path::Path;

use anyhow::Result;
use ort::{session::Session, value::TensorRef};

use crate::{
    config::{AedConfig, VadConfig},
    traits::{Aed as AedTrait, Label},
    vad::int16_to_f32,
};

pub struct FireRedAed {
    enabled: bool,
    min_speech_prob: f32,
    session: Session,
    feature_vad: firered_vad::Vad,
}

impl FireRedAed {
    pub fn new(models_dir: &Path, aed: &AedConfig, vad: &VadConfig) -> Result<Self> {
        let vad_model = models_dir.join("vad/fireredvad_stream_vad_with_cache.onnx");
        let aed_model = models_dir.join("vad/fireredvad_aed.onnx");
        let cmvn = models_dir.join("vad/cmvn.ark");
        let options = firered_vad::VadOptions::new()
            .with_speech_threshold(vad.speech_threshold)
            .with_min_speech_duration(std::time::Duration::from_millis(
                vad.min_speech_frames as u64 * 10,
            ))
            .with_min_silence_duration(std::time::Duration::from_millis(
                vad.min_silence_frames as u64 * 10,
            ))
            .with_pad_start(std::time::Duration::from_millis(
                vad.pad_start_frames as u64 * 10,
            ))
            .with_max_speech_duration(std::time::Duration::from_millis(
                vad.max_speech_frames as u64 * 10,
            ));
        let session = Session::builder()?.commit_from_file(aed_model)?;
        let feature_vad = firered_vad::Vad::from_file_with_cmvn(vad_model, cmvn, options)?;
        Ok(Self {
            enabled: aed.enabled,
            min_speech_prob: aed.min_speech_prob,
            session,
            feature_vad,
        })
    }
}

impl AedTrait for FireRedAed {
    fn classify(&mut self, pcm: &[i16]) -> Result<Label> {
        if !self.enabled {
            return Ok(Label::Speech);
        }
        let samples = int16_to_f32(pcm);
        let features = self.feature_vad._debug_extract_mel_features(&samples);
        let frames = features.len() / 80;
        if frames == 0 {
            return Ok(Label::Noise);
        }

        let outputs = self.session.run(ort::inputs![
            "feat" => TensorRef::from_array_view(([1usize, frames, 80usize], features.as_slice()))?
        ])?;
        let (_, probs) = outputs["probs"].try_extract_tensor::<f32>()?;
        let classes = probs.len() / 3;
        if classes == 0 {
            return Ok(Label::Noise);
        }

        let mut avg = [0.0f32; 3];
        for row in probs.as_chunks::<3>().0 {
            avg[0] += row[0];
            avg[1] += row[1];
            avg[2] += row[2];
        }
        for value in &mut avg {
            *value /= classes as f32;
        }
        if std::env::var_os("GRUVE_LISTENER_DEBUG").is_some() {
            eprintln!(
                "gruve-listen: AED speech={:.4} music={:.4} noise={:.4}",
                avg[0], avg[1], avg[2]
            );
        }

        if avg[0] >= self.min_speech_prob && avg[0] >= avg[1] && avg[0] >= avg[2] {
            return Ok(Label::Speech);
        }

        let (idx, _) = avg
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or((2, &0.0));
        Ok(match idx {
            0 => Label::Speech,
            1 => Label::Music,
            _ => Label::Noise,
        })
    }
}
