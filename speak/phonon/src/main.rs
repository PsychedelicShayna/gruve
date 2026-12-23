use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use ptts::checkpoint::{Checkpoint, ResolveOptions};
use ptts::preprocess::Lang;
use ptts::synth::{DeviceKind, Quant};

const MAX_PCM_BYTES: usize = 16_384;
const OUTPUT_ERROR: &str = "audio output failed";

fn send(out: &mut impl Write, bytes: &[u8]) -> Result<(), &'static str> {
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(|_| OUTPUT_ERROR)
}

fn run() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().ok_or("expected a local model directory")?);
    if args.next().is_some() || !dir.is_dir() {
        return Err("expected a local model directory");
    }
    let checkpoint = Checkpoint::resolve(
        dir,
        ResolveOptions {
            quant: Quant::Q80,
            weights: None,
        },
    )
    .map_err(|_| "cannot resolve local checkpoint")?;
    let mut tts = checkpoint
        .builder(Lang::En)
        .device(DeviceKind::Cpu)
        .build()
        .map_err(|_| "cannot load local checkpoint")?;
    checkpoint.register_voices(&mut tts);
    if tts.default_voice().as_deref() != Some("default") || tts.sample_rate() != 24_000 {
        return Err("checkpoint requires a default voice and 24 kHz audio");
    }

    let mut out = io::stdout().lock();
    send(&mut out, b"READY\n")?;
    let mut input = io::stdin().lock();
    let mut line = String::new();
    let mut frame = [0u8; 4 + MAX_PCM_BYTES];
    loop {
        line.clear();
        if input.read_line(&mut line).map_err(|_| "input failed")? == 0 {
            return Ok(());
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let stream = match tts.stream(text) {
            Ok(stream) => stream,
            // Nothing to say, as in a line holding only an emoji or a dash.
            Err(ptts::Error::InvalidArgument(_)) => {
                send(&mut out, &0u32.to_le_bytes())?;
                continue;
            }
            Err(_) => return Err("cannot start synthesis"),
        };
        for chunk in stream {
            let pcm = chunk.map_err(|_| "synthesis failed")?;
            for samples in pcm.chunks(MAX_PCM_BYTES / 4) {
                let len = samples.len() * 4;
                frame[..4].copy_from_slice(&(len as u32).to_le_bytes());
                for (dst, sample) in frame[4..4 + len].chunks_exact_mut(4).zip(samples) {
                    dst.copy_from_slice(&sample.to_le_bytes());
                }
                send(&mut out, &frame[..4 + len])?;
            }
        }
        send(&mut out, &0u32.to_le_bytes())?;
    }
}

fn main() -> ExitCode {
    // Library errors and panic payloads can contain the text being spoken.
    std::panic::set_hook(Box::new(|_| eprintln!("gruve-phonon: internal error")));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("gruve-phonon: {reason}");
            ExitCode::FAILURE
        }
    }
}
