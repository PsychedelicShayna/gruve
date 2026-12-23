mod capture;
use anyhow::{Context, Result, ensure};
use capture::{Capture, Span};
use clap::{Parser, ValueEnum};
use gruve_dictation::{DictationEvent, SegId, SegmentState};
use gruve_live::{Provider, Rejected};
use std::{
    cell::Cell,
    fs::File,
    io::{self, Write},
    os::unix::fs::FileExt,
    path::PathBuf,
    process::Command,
    time::Duration,
};
use tokio::{
    io::{AsyncWriteExt, duplex},
    sync::{mpsc, watch},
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
        "cannot read GRUVE {name} sign-in. Set PYTHONPATH to core/python and run python3 -m gruve.core.signin.keys {name}"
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

fn backoff(attempt: usize, waited_for_limit: &mut bool, err: &anyhow::Error) -> Option<Duration> {
    if let Some(r) = err.downcast_ref::<Rejected>() {
        if r.rate_limited {
            return (!std::mem::replace(waited_for_limit, true)).then_some(Duration::from_secs(60));
        }
        if matches!(r.code, Some(400..=407 | 409..=499 | 1008)) {
            return None;
        }
    }
    [250, 1000, 2000, 4000, 8000, 15000, 30000]
        .get(attempt)
        .copied()
        .map(Duration::from_millis)
}

async fn transcribe(
    file: &File,
    span: &Span,
    provider: Provider,
    key: &str,
    draft: &watch::Sender<String>,
) -> Result<String> {
    let mut attempt = 0;
    let mut waited_for_limit = false;
    loop {
        let (writer, reader) = duplex(32000);
        let stream = provider.transcribe(key, reader, |text| {
            draft.send_replace(text.to_owned());
        });
        match tokio::try_join!(stream, pump(file, span, writer)) {
            Ok((text, ())) => return Ok(text),
            Err(err) => {
                draft.send_replace(String::new());
                let Some(delay) = backoff(attempt, &mut waited_for_limit, &err) else {
                    return Err(err);
                };
                attempt += 1;
                eprintln!("Reconnecting in {} ms (retry {attempt})", delay.as_millis());
                tokio::time::sleep(delay).await;
            }
        }
    }
}

fn event(span: &Span, id: SegId, text: String, done: bool) -> DictationEvent {
    // Copy the offset before writing. A blocked overlay must never hold a
    // read lock on the recorder's progress.
    let state = if done {
        SegmentState::Text
    } else if span.end.has_changed().is_err() {
        SegmentState::Pending
    } else {
        SegmentState::Listening
    };
    let to = *span.end.borrow();
    DictationEvent::Segment {
        id,
        from: span.from,
        to,
        state,
        text,
    }
}

// A pipe cannot see the producer's exit status. Leave the unconfirmed
// range pending on cancellation or failure so Done never submits partial text.
fn finish(outstanding: &Cell<(SegId, u64)>, file: &File, success: bool) -> Result<()> {
    if !success {
        let (id, from) = outstanding.get();
        emit(DictationEvent::Segment {
            id,
            from,
            to: file.metadata()?.len() / 2,
            state: SegmentState::Pending,
            text: String::new(),
        })?;
    }
    emit(DictationEvent::Done)
}

async fn recognize(
    file: &File,
    outstanding: &Cell<(SegId, u64)>,
    mut spans: mpsc::UnboundedReceiver<Span>,
    provider: Provider,
    key: &str,
    events: bool,
) -> Result<String> {
    let mut pieces = Vec::new();
    while let Some(span) = spans.recv().await {
        let id = SegId(pieces.len() as u64 + 1);
        outstanding.set((id, span.from));
        let (draft, mut previews) = watch::channel(String::new());
        let request = transcribe(file, &span, provider, key, &draft);
        tokio::pin!(request);
        let mut end = span.end.clone();
        let closed = async { while end.changed().await.is_ok() {} };
        tokio::pin!(closed);
        let mut pending = false;
        if events {
            emit(event(&span, id, String::new(), false))?;
        }
        let result = loop {
            tokio::select! {
                result=&mut request=>break result,
                _=&mut closed, if events && !pending=>pending=true,
                _=previews.changed(), if events=>{}
            }
            let text = previews.borrow_and_update().clone();
            emit(event(&span, id, text, false))?;
        };
        if events {
            let text = result.as_ref().cloned().unwrap_or_default();
            emit(event(&span, id, text, result.is_ok()))?;
        }
        pieces.push(result?);
        outstanding.set((SegId(id.0 + 1), *span.end.borrow()));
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
    let mut recording = tokio::spawn(async move { capture.record(args.wav.as_deref()).await });
    let outstanding = Cell::new((SegId(1), 0));
    let request = recognize(&file, &outstanding, rx, provider, &key, args.events);
    tokio::pin!(request);
    let (stopped, text) = tokio::select! {
        done=&mut recording=>{
            let stopped=done?;
            let text=tokio::select! {
                text=&mut request=>text,
                _=tokio::signal::ctrl_c()=>{
                    if args.events {finish(&outstanding,&file,false)?;}
                    eprintln!("Transcription cancelled. Recording retained.");
                    std::process::exit(130);
                }
            };
            (stopped,text)
        }
        result=&mut request=>{
            if result.is_err() && !recording.is_finished(){
                eprintln!("Transcription failed. Audio is still recording to disk. Press Ctrl+C to stop.");
            }
            (recording.await?,result)
        }
    };
    if args.events {
        finish(&outstanding, &file, stopped.is_ok() && text.is_ok())?;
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

    #[test]
    fn a_closed_span_stays_pending_during_replay() {
        let (tx, end) = watch::channel(12);
        let span = Span { from: 1, end };
        let draft = event(&span, SegId(1), "draft".into(), false);
        tx.send_replace(42);
        drop(tx);
        assert!(matches!(
            draft,
            DictationEvent::Segment {
                state: SegmentState::Listening,
                to: 12,
                ..
            }
        ));
        assert!(matches!(
            event(&span, SegId(1), String::new(), false),
            DictationEvent::Segment {
                state: SegmentState::Pending,
                to: 42,
                ..
            }
        ));
        assert!(matches!(
            event(&span, SegId(1), "done".into(), true),
            DictationEvent::Segment {
                state: SegmentState::Text,
                to: 42,
                ..
            }
        ));
    }

    #[test]
    fn a_timeout_can_recover_but_an_invalid_key_cannot() {
        let error = |code| {
            anyhow::Error::new(Rejected {
                code: Some(code),
                rate_limited: code == 429,
            })
        };
        let mut waited = false;
        assert!(backoff(0, &mut waited, &anyhow::anyhow!("dropped")).is_some());
        assert_eq!(
            backoff(1, &mut waited, &error(429)),
            Some(Duration::from_secs(60))
        );
        assert!(backoff(2, &mut waited, &error(429)).is_none());
        assert!(backoff(0, &mut waited, &error(401)).is_none());
        assert!(backoff(4, &mut waited, &error(408)).is_some());
        assert!(backoff(7, &mut waited, &error(408)).is_none());
    }
}
