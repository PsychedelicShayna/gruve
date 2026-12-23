use std::{
    io::Read,
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use crate::{config::CaptureConfig, signals::SignalsState};

pub struct Chunk {
    pub pcm: Vec<i16>,
    pub muted: bool,
}

pub type Source = Box<dyn Iterator<Item = Chunk> + Send>;

/// Stopping ends a recording, and everything recorded until then still comes out. A file or stdin
/// is only abandoned.
pub fn open(spec: &str, capture: &CaptureConfig, signals: &SignalsState) -> Result<Source> {
    if let Some(path) = spec.strip_prefix("file:") {
        let file = FileSource::open(path, capture.sample_rate, capture.chunk_samples())?;
        return Ok(Box::new(until_stopped(file, signals.clone())));
    }
    if spec == "stdin" {
        let stdin = StdinSource::open(capture.chunk_samples())?;
        return Ok(Box::new(until_stopped(stdin, signals.clone())));
    }
    if spec == "mic" {
        if std::env::var_os("GRUVE_TEST").is_some_and(|value| !value.is_empty()) {
            bail!("a test may not use the microphone");
        }
        return Ok(Box::new(MicSource::open(capture, signals)?));
    }
    bail!("unknown --source {spec:?}; expected mic, stdin, or file:PATH")
}

fn until_stopped(
    source: impl Iterator<Item = Vec<i16>>,
    signals: SignalsState,
) -> impl Iterator<Item = Chunk> {
    source.map_while(move |pcm| {
        (!signals.should_stop()).then(|| Chunk {
            pcm,
            muted: signals.is_muted(),
        })
    })
}

/// Gives out each piece when its last sample would have been spoken, as a microphone does.
pub fn at_speaking_pace(source: Source, sample_rate: u32) -> Source {
    let started = Instant::now();
    let mut samples = 0u64;
    Box::new(source.inspect(move |chunk| {
        samples += chunk.pcm.len() as u64;
        let due = started + Duration::from_micros(samples * 1_000_000 / u64::from(sample_rate));
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }))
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
            .as_chunks::<2>()
            .0
            .iter()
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

/// Reads the recorder on a thread of its own. The pipe holds about two seconds, and transcribing,
/// or loading the model for it, can take longer than that.
struct MicSource {
    recorder: Arc<Mutex<Child>>,
    recorded: Receiver<Chunk>,
    signals: SignalsState,
}

impl MicSource {
    fn open(capture: &CaptureConfig, signals: &SignalsState) -> Result<Self> {
        let mut command = Command::new("arecord");
        command.args([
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
        ]);
        Self::record(command, capture.chunk_samples() * 2, signals.clone())
            .context("starting arecord for microphone capture")
    }

    fn record(mut command: Command, chunk_bytes: usize, signals: SignalsState) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut stdout = child.stdout.take().context("stdout was not piped")?;
        let (send, recorded) = mpsc::channel();
        let mic = Self {
            recorder: Arc::new(Mutex::new(child)),
            recorded,
            signals: signals.clone(),
        };
        let recorder = Arc::clone(&mic.recorder);
        thread::Builder::new()
            .name("read-recorder".into())
            .spawn(move || {
                let mut stopped = false;
                while let Some(pcm) = read_chunk(&mut stdout, chunk_bytes) {
                    // The mute that counts is the one in force when the words were spoken.
                    let muted = signals.is_muted();
                    if send.send(Chunk { pcm, muted }).is_err() {
                        break;
                    }
                    if !stopped && signals.should_stop() {
                        stopped = true;
                        // End the recording, but keep reading: the pipe may still hold speech.
                        end(&recorder);
                    }
                }
            })?;
        Ok(mic)
    }
}

fn end(recorder: &Mutex<Child>) {
    let _ = recorder.lock().unwrap_or_else(|e| e.into_inner()).kill();
}

fn read_chunk(stdout: &mut ChildStdout, chunk_bytes: usize) -> Option<Vec<i16>> {
    let mut bytes = vec![0u8; chunk_bytes];
    let mut got = 0usize;
    while got < bytes.len() {
        match stdout.read(&mut bytes[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                eprintln!("gruve-listen: microphone read failed: {err}");
                break;
            }
        }
    }
    let pcm: Vec<i16> = bytes[..got]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    (!pcm.is_empty()).then_some(pcm)
}

impl Iterator for MicSource {
    type Item = Chunk;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.recorded.recv_timeout(Duration::from_millis(500)) {
                Ok(chunk) => return Some(chunk),
                Err(RecvTimeoutError::Disconnected) => return None,
                // A recorder that has stalled gives the reader no chunk to notice the stop after.
                Err(RecvTimeoutError::Timeout) if self.signals.should_stop() => end(&self.recorder),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

impl Drop for MicSource {
    fn drop(&mut self) {
        let mut recorder = self.recorder.lock().unwrap_or_else(|e| e.into_inner());
        let _ = recorder.kill();
        let _ = recorder.wait();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts up, one sample after another: first `burst` samples at once, then in real time or,
    /// if it stalls, nothing more. Creates the file `written` after the burst.
    fn recorder(burst: usize, stalls: bool, written: &Path) -> Command {
        let mut command = Command::new("python3");
        command.args([
            "-c",
            "import struct, sys, time\n\
             burst, stalls, written = int(sys.argv[1]), sys.argv[2] == 'true', sys.argv[3]\n\
             def put(start, count):\n\
             \x20   out.write(b''.join(struct.pack('<h', n % 30000) for n in range(start, start + count)))\n\
             \x20   out.flush()\n\
             out = sys.stdout.buffer\n\
             put(0, burst)\n\
             open(written, 'w').close()\n\
             if stalls:\n\
             \x20   time.sleep(30)\n\
             for n in range(1000):\n\
             \x20   put(burst + n * 512, 512)\n\
             \x20   time.sleep(0.032)\n",
            &burst.to_string(),
            &stalls.to_string(),
        ]);
        command.arg(written);
        command
    }

    #[test]
    fn stopping_keeps_everything_recorded_so_far() {
        let written =
            std::env::temp_dir().join(format!("gruve-listen-test-{}", std::process::id()));
        // More than the pipe can hold, with a part of a chunk at the end.
        let burst = 5 * 16_000 + 100;
        let signals = SignalsState::default();
        let mut mic =
            MicSource::record(recorder(burst, true, &written), 1024, signals.clone()).unwrap();
        // Fall behind, as while the model loads.
        let mut heard = mic.next().unwrap().pcm;
        let started = Instant::now();
        while !written.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the recorder had to wait for the reader"
            );
            thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(&written).unwrap();
        signals.stop();
        let stopped = Instant::now();
        heard.extend(mic.by_ref().flat_map(|chunk| chunk.pcm));
        assert_eq!(heard.len(), burst);
        assert!(
            heard
                .iter()
                .enumerate()
                .all(|(n, &s)| s as usize == n % 30_000),
            "samples are missing or out of order"
        );
        assert!(
            stopped.elapsed() < Duration::from_secs(15),
            "the stalled recorder was not ended"
        );
    }

    #[test]
    fn muting_applies_to_what_is_said_while_muted() {
        let signals = SignalsState::default();
        let written = Path::new("/dev/null");
        let mut mic =
            MicSource::record(recorder(16_000, false, written), 1024, signals.clone()).unwrap();
        mic.next().unwrap();
        // Nothing is taken from here on, so all of it is backlog by the time it is looked at.
        thread::sleep(Duration::from_millis(500));
        signals.set_muted(true);
        thread::sleep(Duration::from_millis(500));
        signals.set_muted(false);
        thread::sleep(Duration::from_millis(500));
        signals.stop();
        let muted: Vec<bool> = mic.by_ref().map(|chunk| chunk.muted).collect();
        assert!(!muted[0] && !muted[muted.len() - 1], "{muted:?}");
        assert!(muted.contains(&true), "{muted:?}");
    }
}
