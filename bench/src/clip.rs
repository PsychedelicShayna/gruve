//! The benchmark's microphone and keyboard: small programs the engine starts instead of the real ones.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use crate::Result;

pub const RATE: usize = 16_000;
pub const SOCKET: &str = "GRUVE_BENCH_SOCKET";
pub const CLIP: &str = "GRUVE_BENCH_CLIP";

/// Samples of a 16 kHz mono 16-bit WAV file, as bytes.
pub fn pcm(wav: &[u8]) -> Result<&[u8]> {
    if wav.get(..4) != Some(b"RIFF") || wav.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".into());
    }
    let mut rest = &wav[12..];
    while let Some((head, tail)) = rest.split_at_checked(8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if &head[..4] == b"fmt " && tail.get(..16).is_none_or(|f| {
            f[..4] != [1, 0, 1, 0] || f[4..8] != (RATE as u32).to_le_bytes() || f[14..16] != [16, 0]
        }) {
            return Err("clip must be 16 kHz mono 16-bit PCM".into());
        }
        if &head[..4] == b"data" {
            return tail.get(..size).ok_or_else(|| "truncated WAV data".into());
        }
        rest = tail.get(size + size % 2..).unwrap_or_default();
    }
    Err("WAV file has no data".into())
}

fn tell(message: &str) -> Result<()> {
    let mut socket = UnixStream::connect(env::var(SOCKET)?)?;
    socket.write_all(message.as_bytes())?;
    Ok(())
}

/// Stand in for `pw-record`: the clip at the speed it was spoken, then quiet until stopped.
pub fn microphone() -> Result<()> {
    let start = Instant::now();
    tell("mic-open")?;
    let wav = fs::read(env::var(CLIP)?)?;
    let mut out = std::io::stdout().lock();
    let step = RATE / 50 * 2;
    let mut due = Duration::ZERO;
    let mut play = |chunk: &[u8]| -> Result<()> {
        due += Duration::from_secs_f64(chunk.len() as f64 / (RATE * 2) as f64);
        thread::sleep(due.saturating_sub(start.elapsed()));
        out.write_all(chunk)?;
        out.flush()?;
        Ok(())
    };
    for chunk in pcm(&wav)?.chunks(step) {
        play(chunk)?;
    }
    tell("mic-done")?;
    loop {
        play(&vec![0; step])?;
    }
}

/// Stand in for the program that types or pastes the text.
pub fn keyboard() -> Result<()> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    tell(&format!("text {text}"))
}

pub fn seconds(clip: &Path) -> Result<f64> {
    Ok(pcm(&fs::read(clip)?)?.len() as f64 / (RATE * 2) as f64)
}
