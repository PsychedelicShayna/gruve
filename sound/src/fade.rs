//! A short fade to silence, so that stopping a sound does not click.

pub struct Fade {
    gain: f32,
    step: f32,
}

impl Fade {
    /// `length` counts samples.
    pub fn over(length: u64) -> Fade {
        Fade {
            gain: 1.0,
            step: 1.0 / length as f32,
        }
    }

    /// Makes sure that silence is reached within this many samples.
    pub fn hurry(&mut self, length: u64) {
        self.step = self.step.max(1.0 / length as f32);
    }

    pub fn next_gain(&mut self) -> f32 {
        let next = self.gain - self.step;
        // Half a step, because the sum of many steps is not exact.
        self.gain = if next < self.step / 2.0 { 0.0 } else { next };
        self.gain
    }

    pub fn is_over(&self) -> bool {
        self.gain == 0.0
    }
}
