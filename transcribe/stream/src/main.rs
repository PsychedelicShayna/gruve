mod capture;
use anyhow::{Context, Result, ensure};
use capture::{Capture, Span};
use clap::{Parser, ValueEnum};
use gruve_dictation::{DictationEvent, SegId, SegmentState};
use gruve_live::{Provider, Rejected};
use std::{
    fs::File,
    io::{self, Write},
    os::unix::fs::FileExt,
    path::PathBuf,
    process::Command,
    time::Duration,
};
use tokio::{
    io::{AsyncWriteExt, duplex},
    sync::mpsc,
    time::Instant,
};

#[derive(Clone, Copy, ValueEnum)]
enum Engine {
    Soniox,
    Assemblyai,
}

#[derive(Parser)]
#[command(about = "GRUVE live English dictation. Press Ctrl+C to finish.")]
struct Args {
    /// Stream a 16 kHz mono PCM16 recording at real speed.
    #[arg(long, required_unless_present = "mic", conflicts_with = "mic")]
    wav: Option<PathBuf>,
    /// Capture the default PipeWire microphone.
    #[arg(long)]
    mic: bool,
    #[arg(long, value_enum, default_value = "soniox")]
    provider: Engine,
    /// Write replaceable GRUVE dictation events as JSON lines instead of final text.
    #[arg(long)]
    events: bool,
}

fn key(name: &str) -> Result<String> {
    // Use the same ownership, permission and encoding checks as batch dictation.
    let output = Command::new("python3")
        .args(["-B", "-P", "-c",
        "import sys; from gruve.core.signin.keys import load_key; sys.stdout.write(load_key(sys.argv[1]))", name])
        .output().context("start the GRUVE sign-in reader")?;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "cannot read GRUVE {name} sign-in (set PYTHONPATH to core/python)"
    );
    String::from_utf8(output.stdout).map_err(|_| anyhow::anyhow!("invalid sign-in"))
}

fn archive() -> Result<File> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .context("set HOME or XDG_STATE_HOME")?
        .join("gruve/stream");
    std::fs::create_dir_all(&state)?;
    let (file, path) = tempfile::Builder::new()
        .prefix("capture-")
        .suffix(".pcm")
        .tempfile_in(state)?
        .keep()?;
    eprintln!("Recording file: {}", path.display());
    Ok(file)
}

fn emit(event: DictationEvent) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &event)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

// Follow the committed file length only. A closed watch still contains the
// last frame, even when Stop happened during connection setup.
async fn pump(file: &File, span: &Span, mut pipe: tokio::io::DuplexStream) -> Result<()> {
    let mut end = span.end.clone();
    let mut cursor = span.from;
    let mut buf = [0; 3200];
    let start = Instant::now();
    loop {
        let limit = *end.borrow_and_update();
        while cursor < limit {
            let n = ((limit - cursor) * 2).min(buf.len() as u64) as usize;
            file.read_exact_at(&mut buf[..n], cursor * 2)?;
            pipe.write_all(&buf[..n]).await?;
            cursor += n as u64 / 2;
            // Allow a short connection backlog, pace longer replays at 1.2x.
            let due = Duration::from_secs_f64((cursor - span.from) as f64 / 19200.0)
                .saturating_sub(Duration::from_secs(2));
            if start.elapsed() < due {
                tokio::time::sleep_until(start + due).await;
            }
        }
        if end.changed().await.is_err() {
            break;
        }
    }
    Ok(())
}

async fn recognize(
    file: File,
    mut spans: mpsc::UnboundedReceiver<Span>,
    provider: Provider,
    key: &str,
    events: bool,
) -> Result<String> {
    let mut pieces = Vec::new();
    while let Some(span) = spans.recv().await {
        let id = SegId(pieces.len() as u64 + 1);
        let update = |state, text: &str| -> Result<()> {
            if events {
                emit(DictationEvent::Segment {
                    id,
                    from: span.from,
                    to: *span.end.borrow(),
                    state,
                    text: text.to_owned(),
                })?;
            }
            Ok(())
        };
        update(SegmentState::Listening, "")?;
        let mut attempt = 0;
        loop {
            let (writer, reader) = duplex(32000);
            let mut output = Ok(());
            let stream = provider.transcribe(key, reader, |text| {
                if output.is_ok() {
                    output = update(SegmentState::Listening, text);
                }
            });
            let result = tokio::try_join!(stream, pump(&file, &span, writer));
            output?;
            match result {
                Ok((text, ())) => {
                    update(SegmentState::Text, &text)?;
                    pieces.push(text);
                    break;
                }
                Err(err) => {
                    let refusal = err.downcast_ref::<Rejected>();
                    let permanent = refusal.is_some_and(|r| {
                        !r.rate_limited && matches!(r.code, Some(400..=499 | 1008))
                    });
                    if attempt == 2 || permanent {
                        update(SegmentState::Pending, "")?;
                        return Err(err);
                    }
                    attempt += 1;
                    eprintln!("Reconnecting for span {} (retry {attempt})", id.0);
                    tokio::time::sleep(Duration::from_millis(250 * attempt)).await;
                }
            }
        }
    }
    Ok(pieces
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

#[tokio::main(worker_threads = 1)]
async fn main() -> Result<()> {
    let args = Args::parse();
    let (provider, name) = match args.provider {
        Engine::Soniox => (Provider::Soniox, "soniox"),
        Engine::Assemblyai => (Provider::AssemblyAi, "assemblyai"),
    };
    let key = key(name)?;
    let file = archive()?;
    let (tx, rx) = mpsc::unbounded_channel();
    let capture = Capture::new(file.try_clone()?, tx);
    // Keep capture off the output thread. A slow reader must not stall the recorder.
    let recording = tokio::spawn(async move { capture.record(args.wav.as_deref()).await });
    let text = recognize(file, rx, provider, &key, args.events).await;
    if text.is_err() && !recording.is_finished() {
        eprintln!("Transcription failed. Audio is still recording to disk. Press Ctrl+C to stop.");
    }
    let stopped = recording.await?;
    if args.events {
        emit(DictationEvent::Done)?;
    }
    let stopped = stopped?;
    let text = text?;
    if !args.events {
        println!("{text}");
    }
    eprintln!("Stop to final: {} ms", stopped.elapsed().as_millis());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::AsyncReadExt, sync::watch};

    #[test]
    fn microphone_requires_an_explicit_choice() {
        assert!(Args::try_parse_from(["gruve-stream"]).is_err());
        assert!(Args::try_parse_from(["gruve-stream", "--mic", "--wav", "speech.wav"]).is_err());
        assert!(Args::try_parse_from(["gruve-stream", "--mic"]).unwrap().mic);
    }

    #[tokio::test]
    async fn replay_retains_the_last_short_frame_even_if_stop_preceded_connect() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[1; 12]).unwrap();
        file.write_all(&[2; 6402]).unwrap();
        file.write_all(&[3; 500]).unwrap();
        let (tx, end) = watch::channel(6);
        let span = Span { from: 6, end };
        tx.send_replace(3207);
        drop(tx);
        for _ in 0..2 {
            let (writer, mut reader) = duplex(1024);
            let mut bytes = Vec::new();
            let (sent, received) =
                tokio::join!(pump(&file, &span, writer), reader.read_to_end(&mut bytes));
            sent.unwrap();
            assert_eq!(received.unwrap(), 6402);
            assert_eq!(bytes, vec![2; 6402]);
        }
    }
}
