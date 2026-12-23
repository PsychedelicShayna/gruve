//! The benchmark's microphone, keyboard and player: small programs the engines start instead of the real ones.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use crate::{Result, profile};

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

/// A WAV header for sound whose length is not known yet, with the sizes xAI puts there.
pub fn endless_wav_header(rate: usize) -> [u8; 44] {
    let mut head = [0; 44];
    head[..20].copy_from_slice(b"RIFF\x23\0\0\x80WAVEfmt \x10\0\0\0");
    head[20..24].copy_from_slice(&[1, 0, 1, 0]);
    head[24..28].copy_from_slice(&(rate as u32).to_le_bytes());
    head[28..32].copy_from_slice(&(rate as u32 * 2).to_le_bytes());
    head[32..44].copy_from_slice(b"\x02\0\x10\0data\xff\xff\xff\x7f");
    head
}

fn tell(message: &str) -> Result<()> {
    let mut socket = UnixStream::connect(env::var(SOCKET)?)?;
    socket.write_all(message.as_bytes())?;
    Ok(())
}

/// Stand in for `pw-record`: the clip at the speed it was spoken, then nothing until stopped, so
/// every sample records the same audio however long the stop takes.
pub fn microphone() -> Result<()> {
    let start = Instant::now();
    tell("mic-open")?;
    let wav = fs::read(env::var(CLIP)?)?;
    let mut out = std::io::stdout().lock();
    let step = RATE / 50 * 2;
    let mut due = Duration::ZERO;
    for chunk in pcm(&wav)?.chunks(step) {
        due += Duration::from_secs_f64(chunk.len() as f64 / (RATE * 2) as f64);
        thread::sleep(due.saturating_sub(start.elapsed()));
        out.write_all(chunk)?;
        out.flush()?;
    }
    tell("mic-done")?;
    loop {
        thread::park();
    }
}

/// Stand in for the program that types or pastes the text.
pub fn keyboard() -> Result<()> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    tell(&format!("text {text}"))
}

/// Stand in for `mpv`: takes the sound as fast as it comes, and works out where a listener would
/// have heard silence because the next part was late.
pub fn player() -> Result<()> {
    let source = env::args().next_back().ok_or("nothing to play")?;
    let mut input: Box<dyn Read> = if source == "-" {
        Box::new(std::io::stdin())
    } else {
        let mut file = fs::File::open(source)?;
        file.read_exact(&mut [0; 44])?;
        Box::new(file)
    };
    let (mut sound, mut gaps, mut buffer) = (Vec::new(), Duration::ZERO, vec![0; 65536]);
    let mut runs_out: Option<Instant> = None;
    loop {
        let got = input.read(&mut buffer)?;
        if got == 0 {
            break;
        }
        let now = Instant::now();
        if runs_out.is_none() {
            tell("sound")?;
        }
        let from = runs_out.map_or(now, |end| end.max(now));
        gaps += runs_out.map_or(Duration::ZERO, |end| now.saturating_duration_since(end));
        runs_out = Some(from + Duration::from_secs_f64(got as f64 / (profile::VOICE_RATE * 2) as f64));
        sound.extend_from_slice(&buffer[..got]);
    }
    let text = profile::heard(&sound).unwrap_or_else(|| "damaged sound".into());
    tell(&format!("played {} {text}", gaps.as_secs_f64() * 1000.0))
}

/// Stand in for `gruve-voices`, which knows the selected text and owns local speech.
pub fn local_speech() -> Result<()> {
    match env::args().nth(1).as_deref() {
        Some("status") => println!("speaking=false\nqueue_depth=0"),
        Some("voices") => println!("bench\tneutral\tspeed=1.0\tinitial_silence=0\tlanguage=en\tlanguage_name=English\tdefault=true"),
        Some("selection") => print!("{}", fs::read_to_string(env::var(CLIP)?)?),
        _ => {}
    }
    Ok(())
}
