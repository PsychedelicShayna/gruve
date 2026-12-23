use anyhow::{Context, Result, ensure};
use gruve_voice::{Earshot, FRAME_SIZE, SAMPLE_RATE, VoiceDetector};
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use std::os::unix::process::ExitStatusExt;
use std::{fs::File, io::Write, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch},
    time::{Instant, sleep_until, timeout},
};

const RATE: u64 = SAMPLE_RATE as u64;
const LEAD: u64 = RATE * 3 / 4;
const HANGOVER: u64 = RATE * 2;

pub struct Span {
    pub from: u64,
    pub end: watch::Receiver<u64>,
}

// Only offsets travel through memory. The pre-roll ring indexes the last 750 ms
// in the same file that retains older samples for replay.
#[derive(Default)]
struct Gate {
    position: u64,
    last_voice: u64,
    last_closed: u64,
    active: Option<watch::Sender<u64>>,
}

impl Gate {
    fn advance(&mut self, count: u64, speech: bool, spans: &mpsc::UnboundedSender<Span>) {
        let start = self.position;
        self.position += count;
        if speech {
            self.last_voice = self.position;
            if self.active.is_none() {
                let from = start.saturating_sub(LEAD).max(self.last_closed);
                let (sender, end) = watch::channel(self.position);
                let _ = spans.send(Span { from, end });
                self.active = Some(sender);
            }
        }
        if let Some(active) = &self.active {
            active.send_replace(self.position);
            if self.position - self.last_voice >= HANGOVER {
                self.active = None;
                self.last_closed = self.position;
            }
        }
    }
}

pub struct Capture {
    file: File,
    spans: mpsc::UnboundedSender<Span>,
    detector: Earshot,
    gate: Gate,
}

impl Capture {
    pub fn new(file: File, spans: mpsc::UnboundedSender<Span>) -> Self {
        Self {
            file,
            spans,
            detector: Earshot::default(),
            gate: Gate::default(),
        }
    }

    fn frame(&mut self, bytes: &[u8]) -> Result<()> {
        self.file.write_all(bytes)?;
        ensure!(bytes.len().is_multiple_of(2), "partial microphone sample");
        let mut frame = [0i16; FRAME_SIZE];
        for (sample, pair) in frame.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *sample = i16::from_le_bytes(*pair);
        }
        let speech = self.detector.is_speech(&frame);
        self.gate
            .advance(bytes.len() as u64 / 2, speech, &self.spans);
        Ok(())
    }

    pub async fn record(mut self, wav: Option<&Path>) -> Result<Instant> {
        let mut stop = signal(SignalKind::interrupt())?;
        let mut buf = [0; FRAME_SIZE * 2];
        if let Some(path) = wav {
            let mut input = hound::WavReader::open(path)?;
            let spec = input.spec();
            ensure!(
                spec.channels == 1
                    && spec.sample_rate == SAMPLE_RATE as u32
                    && spec.bits_per_sample == 16
                    && spec.sample_format == hound::SampleFormat::Int,
                "expected 16 kHz mono 16-bit PCM WAV"
            );
            let started = Instant::now();
            let mut samples = input.samples::<i16>();
            loop {
                let mut used = 0;
                for sample in samples.by_ref().take(FRAME_SIZE) {
                    buf[used..used + 2].copy_from_slice(&sample?.to_le_bytes());
                    used += 2;
                }
                if used == 0 {
                    break;
                }
                let elapsed = Duration::from_secs_f64(
                    (self.gate.position + used as u64 / 2) as f64 / RATE as f64,
                );
                tokio::select! {
                    _=stop.recv()=>break,
                    _=sleep_until(started+elapsed)=>self.frame(&buf[..used])?,
                }
            }
            return Ok(Instant::now());
        }
        let mut child = Command::new("pw-record")
            .args([
                "--raw",
                "--rate",
                "16000",
                "--channels",
                "1",
                "--format",
                "s16",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .context("start pw-record")?;
        let mut pipe = child.stdout.take().unwrap();
        eprintln!("Recording. Press Ctrl+C to finish.");
        let mut stopped = None;
        let mut used = 0;
        loop {
            let deadline = stopped.unwrap_or_else(Instant::now) + Duration::from_secs(3);
            let read = tokio::select! {
                biased;
                _ = sleep_until(deadline), if stopped.is_some() => anyhow::bail!("recorder did not stop"),
                _=stop.recv(), if stopped.is_none()=>{
                    stopped=Some(Instant::now());
                    // It has an id only until it was waited for, so this is still our recorder.
                    if let Some(pid)=child.id() {
                        kill(one_process(pid)?,Signal::SIGINT)?;
                    }
                    continue
                },
                result=pipe.read(&mut buf[used..])=>result?,
            };
            used += read;
            if used == buf.len() || read == 0 && used > 0 {
                self.frame(&buf[..used])?;
                used = 0;
            }
            if read == 0 {
                break;
            }
        }
        let status = timeout(Duration::from_secs(3), child.wait()).await??;
        ensure!(
            stopped.is_some()
                && self.gate.position > 0
                && (matches!(status.code(), Some(0 | 1 | 130))
                    || status.signal() == Some(Signal::SIGINT as i32)),
            "recorder exited unexpectedly ({status})"
        );
        Ok(stopped.unwrap())
    }
}

/// To the system, 0, 1 and negative numbers mean many processes, up to all of this user's.
fn one_process(pid: u32) -> Result<Pid> {
    let pid = i32::try_from(pid)?;
    ensure!(pid > 1, "not the number of a process that we started: {pid}");
    Ok(Pid::from_raw(pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_number_that_means_many_processes_is_refused() {
        for pid in [0, 1, u32::MAX, 1 << 31] {
            assert!(one_process(pid).is_err(), "{pid}");
        }
        assert_eq!(one_process(2).unwrap(), Pid::from_raw(2));
    }
    #[test]
    fn idle_is_free_and_onsets_have_nonoverlapping_history() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut g = Gate::default();
        g.advance(RATE * 60, false, &tx);
        assert!(rx.try_recv().is_err());
        g.advance(256, true, &tx);
        let a = rx.try_recv().unwrap();
        assert_eq!(a.from, RATE * 60 - LEAD);
        g.advance(HANGOVER, false, &tx);
        assert!(a.end.has_changed().is_err());
        g.advance(256, true, &tx);
        assert_eq!(rx.try_recv().unwrap().from, *a.end.borrow());
    }
}
