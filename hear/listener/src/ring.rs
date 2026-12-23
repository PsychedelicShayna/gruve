use std::collections::VecDeque;

#[derive(Debug)]
pub struct RingBuffer {
    samples: VecDeque<i16>,
    start_sample: u64,
    capacity: usize,
}

impl RingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity),
            start_sample: 0,
            capacity,
        }
    }

    pub fn push(&mut self, pcm: &[i16]) {
        self.samples.extend(pcm.iter().copied());
        while self.samples.len() > self.capacity {
            self.samples.pop_front();
            self.start_sample += 1;
        }
    }

    pub fn slice(&self, start: u64, end: u64) -> Option<Vec<i16>> {
        if end <= start || start < self.start_sample || end > self.end_sample() {
            return None;
        }
        let offset = (start - self.start_sample) as usize;
        let len = (end - start) as usize;
        Some(
            self.samples
                .iter()
                .skip(offset)
                .take(len)
                .copied()
                .collect(),
        )
    }

    pub fn end_sample(&self) -> u64 {
        self.start_sample + self.samples.len() as u64
    }

    /// Oldest sample position still retained in the ring.
    pub fn start_sample(&self) -> u64 {
        self.start_sample
    }
}

#[cfg(test)]
mod tests {
    use super::RingBuffer;

    #[test]
    fn slices_retained_window() {
        let mut ring = RingBuffer::new(4);
        ring.push(&[1, 2, 3]);
        ring.push(&[4, 5, 6]);
        assert_eq!(ring.slice(2, 6), Some(vec![3, 4, 5, 6]));
        assert_eq!(ring.slice(1, 3), None);
    }
}
