use sherpa_onnx::{
    OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig, OnlineRecognizer,
    OnlineRecognizerConfig, OnlineStream, OnlineTransducerModelConfig,
};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::windows::{append, RATE};

const CHUNK: usize = RATE * 160 / 1000;
const PADDING: usize = RATE * 600 / 1000;

fn model_file(dir: &Path, name: &str) -> Result<String, ()> {
    dir.join(name).into_os_string().into_string().map_err(|_| ())
}

pub struct Parakeet(OfflineRecognizer);

impl Parakeet {
    pub fn load(dir: &Path) -> Result<Self, ()> {
        let mut config = OfflineRecognizerConfig::default();
        let model = &mut config.model_config;
        model.transducer = OfflineTransducerModelConfig {
            encoder: Some(model_file(dir, "encoder.int8.onnx")?),
            decoder: Some(model_file(dir, "decoder.int8.onnx")?),
            joiner: Some(model_file(dir, "joiner.int8.onnx")?),
        };
        model.tokens = Some(model_file(dir, "tokens.txt")?);
        model.model_type = Some("nemo_transducer".into());
        model.provider = Some("cpu".into());
        model.num_threads = 4;
        OfflineRecognizer::create(&config).map(Self).ok_or(())
    }

    pub fn decode(&self, window: &[f32]) -> Result<String, ()> {
        // Sherpa permits only one accept_waveform call per offline stream.
        let mut padded = Vec::with_capacity(window.len() + PADDING);
        padded.extend_from_slice(window);
        padded.resize(window.len() + PADDING, 0.0);
        let stream = self.0.create_stream();
        stream.accept_waveform(RATE as i32, &padded);
        self.0.decode(&stream);
        Ok(stream.get_result().ok_or(())?.text)
    }
}

pub struct Nemotron(OnlineRecognizer);

impl Nemotron {
    pub fn load(dir: &Path) -> Result<Self, ()> {
        let mut config = OnlineRecognizerConfig::default();
        let model = &mut config.model_config;
        model.transducer = OnlineTransducerModelConfig {
            encoder: Some(model_file(dir, "encoder.int8.onnx")?),
            decoder: Some(model_file(dir, "decoder.int8.onnx")?),
            joiner: Some(model_file(dir, "joiner.int8.onnx")?),
        };
        model.tokens = Some(model_file(dir, "tokens.txt")?);
        model.provider = Some("cpu".into());
        model.num_threads = 4;
        config.decoding_method = Some("greedy_search".into());
        config.enable_endpoint = true;
        OnlineRecognizer::create(&config).map(Self).ok_or(())
    }

    pub fn begin(&self, raw: File) -> Result<Session<'_>, ()> {
        Ok(Session {
            recognizer: &self.0,
            stream: self.0.create_stream(),
            raw,
            chunk: PcmChunk::new(),
            text: String::new(),
        })
    }
}

struct PcmChunk {
    bytes: [u8; CHUNK * 2],
    used: usize,
}

impl PcmChunk {
    fn new() -> Self {
        Self {
            bytes: [0; CHUNK * 2],
            used: 0,
        }
    }

    // EOF is temporary until finish. Keep even a lone low byte for the next read.
    fn fill(&mut self, raw: &mut impl Read) -> io::Result<bool> {
        while self.used < self.bytes.len() {
            match raw.read(&mut self.bytes[self.used..]) {
                Ok(0) => return Ok(false),
                Ok(n) => self.used += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    fn take(&mut self, out: &mut [f32; CHUNK]) -> usize {
        let count = self.used / 2;
        for (sample, pair) in out.iter_mut().zip(self.bytes[..self.used].chunks_exact(2)) {
            *sample = f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0;
        }
        self.used = 0;
        count
    }
}

pub struct Session<'a> {
    recognizer: &'a OnlineRecognizer,
    stream: OnlineStream,
    raw: File,
    chunk: PcmChunk,
    text: String,
}

impl Session<'_> {
    pub fn advance(&mut self) -> Result<bool, ()> {
        if !self.chunk.fill(&mut self.raw).map_err(|_| ())? {
            return Ok(false);
        }
        self.feed_chunk()?;
        Ok(true)
    }

    fn feed_chunk(&mut self) -> Result<(), ()> {
        let mut samples = [0.0; CHUNK];
        let n = self.chunk.take(&mut samples);
        if n != 0 {
            self.stream.accept_waveform(RATE as i32, &samples[..n]);
            self.decode_ready();
            if self.recognizer.is_endpoint(&self.stream) {
                self.commit()?;
                self.recognizer.reset(&self.stream);
            }
        }
        Ok(())
    }

    fn decode_ready(&self) {
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
    }

    fn commit(&mut self) -> Result<(), ()> {
        let result = self.recognizer.get_result(&self.stream).ok_or(())?;
        append(&mut self.text, &result.text);
        Ok(())
    }

    pub fn finish(mut self) -> Result<String, ()> {
        while self.advance()? {}
        self.feed_chunk()?;
        // Don't reset on endpoints during the flush: take the final result once.
        self.stream.accept_waveform(RATE as i32, &[0.0; PADDING]);
        self.stream.input_finished();
        self.decode_ready();
        self.commit()?;
        Ok(self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_sample_survives_temporary_eof_and_short_tail() {
        let mut chunk = PcmChunk::new();
        let mut samples = [0.0; CHUNK];
        assert!(!chunk.fill(&mut &[0x00][..]).unwrap());
        assert!(!chunk.fill(&mut &[][..]).unwrap());
        let mut rest = [0u8; CHUNK * 2 + 2];
        rest[0] = 0x80;
        rest[CHUNK * 2 - 1..].copy_from_slice(&[0x00, 0x40, 0xff]);
        let mut reader = &rest[..];
        assert!(chunk.fill(&mut reader).unwrap());
        assert_eq!(chunk.take(&mut samples), CHUNK);
        assert_eq!(samples[0], -1.0);
        assert!(!chunk.fill(&mut reader).unwrap());
        assert_eq!(chunk.take(&mut samples), 1);
        assert_eq!(samples[0], 0.5);
    }
}
