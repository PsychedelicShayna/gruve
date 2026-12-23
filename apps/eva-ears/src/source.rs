use std::{
    io::Read,
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

use anyhow::{Context, Result, bail};

use crate::config::CaptureConfig;

pub fn open(spec: &str, capture: &CaptureConfig) -> Result<Box<dyn Iterator<Item = Vec<i16>>>> {
    if let Some(path) = spec.strip_prefix("file:") {
        return Ok(Box::new(FileSource::open(
            path,
            capture.sample_rate,
            capture.chunk_samples(),
        )?));
    }
    if spec == "stdin" {
        return Ok(Box::new(StdinSource::open(capture.chunk_samples())?));
    }
    if spec == "mic" {
        return Ok(Box::new(MicSource::open(capture)?));
    }
    bail!("unknown --source {spec:?}; expected mic, stdin, or file:PATH")
}

struct FileSource {
    pcm: Vec<i16>,
    pos: usize,
    chunk_samples: usize,
}

impl FileSource {
    fn open(path: impl AsRef<Path>, target_rate: u32, chunk_samples: usize) -> Result<Self> {
        let path = path.as_ref();
        let mut reader = hound::WavReader::open(path)
            .with_context(|| format!("opening wav {}", path.display()))?;
        let spec = reader.spec();
        let channels = spec.channels.max(1) as usize;
        let mut interleaved = Vec::<f32>::new();

        match spec.sample_format {
            hound::SampleFormat::Float => {
                for sample in reader.samples::<f32>() {
                    interleaved.push(sample?);
                }
            }
            hound::SampleFormat::Int if spec.bits_per_sample <= 16 => {
                for sample in reader.samples::<i16>() {
                    interleaved.push(sample? as f32 / 32_768.0);
                }
            }
            hound::SampleFormat::Int => {
                let scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
                for sample in reader.samples::<i32>() {
                    interleaved.push(sample? as f32 / scale);
                }
            }
        }

        let mut mono = Vec::with_capacity(interleaved.len() / channels);
        for frame in interleaved.chunks(channels) {
            mono.push(frame.iter().sum::<f32>() / frame.len() as f32);
        }
        let mono = resample_linear(&mono, spec.sample_rate, target_rate);
        let pcm = mono.into_iter().map(float_to_i16).collect::<Vec<_>>();

        Ok(Self {
            pcm,
            pos: 0,
            chunk_samples,
        })
    }
}

impl Iterator for FileSource {
    type Item = Vec<i16>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.pcm.len() {
            return None;
        }
        let end = (self.pos + self.chunk_samples).min(self.pcm.len());
        let chunk = self.pcm[self.pos..end].to_vec();
        self.pos = end;
        Some(chunk)
    }
}

struct StdinSource {
    pcm: Vec<i16>,
    pos: usize,
    chunk_samples: usize,
}

impl StdinSource {
    fn open(chunk_samples: usize) -> Result<Self> {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes)?;
        let pcm = bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        Ok(Self {
            pcm,
            pos: 0,
            chunk_samples,
        })
    }
}

impl Iterator for StdinSource {
    type Item = Vec<i16>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.pcm.len() {
            return None;
        }
        let end = (self.pos + self.chunk_samples).min(self.pcm.len());
        let chunk = self.pcm[self.pos..end].to_vec();
        self.pos = end;
        Some(chunk)
    }
}

struct MicSource {
    child: Child,
    stdout: ChildStdout,
    chunk_bytes: usize,
}

impl MicSource {
    fn open(capture: &CaptureConfig) -> Result<Self> {
        let mut child = Command::new("arecord")
            .args([
                "-q",
                "-D",
                capture.device.as_str(),
                "-f",
                "S16_LE",
                "-r",
                &capture.sample_rate.to_string(),
                "-c",
                "1",
                "-t",
                "raw",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("starting arecord for microphone capture")?;
        let stdout = child
            .stdout
            .take()
            .context("arecord stdout was not piped")?;
        Ok(Self {
            child,
            stdout,
            chunk_bytes: capture.chunk_samples() * 2,
        })
    }
}

impl Iterator for MicSource {
    type Item = Vec<i16>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut bytes = vec![0u8; self.chunk_bytes];
        let mut got = 0usize;
        while got < bytes.len() {
            match self.stdout.read(&mut bytes[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(err) => {
                    eprintln!("eva-ears: microphone read failed: {err}");
                    return None;
                }
            }
        }
        bytes.truncate(got - (got % 2));
        if bytes.is_empty() {
            return None;
        }
        Some(
            bytes
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect(),
        )
    }
}

impl Drop for MicSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == to_rate {
        return input.to_vec();
    }
    let out_len = ((input.len() as u64 * to_rate as u64) / from_rate as u64).max(1) as usize;
    let ratio = from_rate as f64 / to_rate as f64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let left = pos.floor() as usize;
        let right = (left + 1).min(input.len() - 1);
        let frac = (pos - left as f64) as f32;
        out.push(input[left] * (1.0 - frac) + input[right] * frac);
    }
    out
}

fn float_to_i16(sample: f32) -> i16 {
    let sample = sample.clamp(-1.0, 1.0);
    if sample < 0.0 {
        (sample * 32_768.0).round() as i16
    } else {
        (sample * 32_767.0).round() as i16
    }
}
