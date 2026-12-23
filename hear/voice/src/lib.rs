//! One detector per capture. Feed consecutive 16 ms frames of mono signed PCM,
//! including silence. The caller decides how much quiet ends a segment.

pub const SAMPLE_RATE: usize = 16_000;
pub const FRAME_SIZE: usize = 256;

pub trait VoiceDetector {
    fn is_speech(&mut self, frame: &[i16; FRAME_SIZE]) -> bool;
}

#[derive(Default)]
pub struct Earshot(earshot::Detector);

impl VoiceDetector for Earshot {
    fn is_speech(&mut self, frame: &[i16; FRAME_SIZE]) -> bool {
        self.0.predict(frame.as_slice()).is_voice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_input_stays_quiet() {
        let mut detector = Earshot::default();
        for _ in 0..500 {
            assert!(!detector.is_speech(&[0; FRAME_SIZE]));
        }
    }
}
