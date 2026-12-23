mod early;
mod sherpa;
mod whisper;
mod windows;

use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use hound::{SampleFormat, WavReader};
use serde_json::{json, Value};

use early::{key, Early, Guess, Segment};
use windows::{transcribe, Splits, Stop, WINDOW};

const NEMOTRON: &str = "nemotron-streaming-en-0.6b";
const PARAKEET: &str = "parakeet-tdt-0.6b-v3";

struct Options {
    model: String,
    dir: PathBuf,
    language: String,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, ()> {
    let (mut model, mut root, mut language) = (None, None, None);
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--model" => &mut model,
            "--root" => &mut root,
            "--language" => &mut language,
            _ => return Err(()),
        };
        if slot.replace(args.next().ok_or(())?).is_some() {
            return Err(());
        }
    }
    let model = model.ok_or(())?;
    let language = language.ok_or(())?;
    match model.as_str() {
        NEMOTRON if matches!(language.as_str(), "en" | "auto") => (),
        PARAKEET | "whisper-base" | "whisper-large-v3-turbo" | "whisper-small" => (),
        _ => return Err(()),
    }
    if !matches!(language.as_str(), "en" | "es" | "de" | "auto") {
        return Err(());
    }
    let dir = PathBuf::from(root.ok_or(())?).join(&model);
    Ok(Options {
        model,
        dir,
        language,
    })
}

// The control thread may acknowledge an open descriptor during model loading.
// Hold the stdout lock across each complete record, including its newline.
fn reply(state: &str, text: Option<&str>) -> Result<(), ()> {
    let mut out = io::stdout().lock();
    write!(out, "{{\"state\":\"{state}\"").map_err(|_| ())?;
    if let Some(text) = text {
        out.write_all(b",\"text\":").map_err(|_| ())?;
        serde_json::to_writer(&mut out, text.trim()).map_err(|_| ())?;
    }
    out.write_all(b"}\n").and_then(|_| out.flush()).map_err(|_| ())
}

enum Request {
    Begin(File),
    Finish,
    /// The recording would be this audio if it ended now. Needs no answer.
    /// Empty once there is a newer guess, which also covers all complete windows.
    Prepare(Arc<Mutex<Option<Guess>>>),
    /// Speech went on, so the last guess was wrong.
    Abandon,
    Transcribe(Vec<f32>, Splits),
}

type Requests = Receiver<Result<Request, ()>>;

fn request(line: &str, online: bool, recording: bool) -> Result<Request, ()> {
    let msg: Value = serde_json::from_str(line).map_err(|_| ())?;
    let path = || msg["path"].as_str().filter(|p| !p.is_empty()).ok_or(());
    match (msg["command"].as_str(), online, recording) {
        (Some("begin"), true, false) => Ok(Request::Begin(File::open(path()?).map_err(|_| ())?)),
        (Some("finish"), true, true) => Ok(Request::Finish),
        (Some("transcribe"), false, false) => {
            let wav = WavReader::open(path()?).map_err(|_| ())?;
            Ok(Request::Transcribe(samples(wav)?, splits(&msg)?))
        }
        // Only a head start: the capture may already be gone, and that is no error.
        (Some("prepare"), false, false) => Ok(File::open(path()?)
            .map_err(|_| ())
            .and_then(|raw| guess(&raw, &msg))
            .map_or(Request::Abandon, |guess| Request::Prepare(Arc::new(Mutex::new(Some(guess)))))),
        (Some("abandon"), false, false) => Ok(Request::Abandon),
        _ => Err(()),
    }
}

fn splits(msg: &Value) -> Result<Splits, ()> {
    let pauses = msg["pauses"].as_array().into_iter().flatten();
    Ok(Splits {
        pauses: pauses.map(|at| at.as_u64().map(|at| at as usize).ok_or(())).collect::<Result<_, _>>()?,
        each: msg["each"].as_bool().unwrap_or(false),
    })
}

/// Reads the given parts of a raw recording that is still growing.
fn guess(raw: &File, msg: &Value) -> Result<Guess, ()> {
    let available = raw.metadata().map_err(|_| ())?.len() / 2;
    let (mut pcm, mut spans) = (Vec::new(), Vec::new());
    for range in msg["spans"].as_array().ok_or(())? {
        let start = range[0].as_u64().ok_or(())?;
        let end = range[1].as_u64().filter(|end| *end <= available).ok_or(())?;
        let len = end.checked_sub(start).ok_or(())?;
        spans.push(start..end);
        let mut bytes = vec![0; len as usize * 2];
        raw.read_exact_at(&mut bytes, start * 2).map_err(|_| ())?;
        pcm.extend(
            bytes
                .chunks_exact(2)
                .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0),
        );
    }
    let report = msg["report"].as_bool().unwrap_or(false);
    let splits = splits(msg)?;
    Ok(Guess { pcm, splits, spans, report })
}

fn report(segment: Segment) {
    let ms = |samples: u64| samples * 1000 / 16_000;
    let line = json!({
        "state": "segment",
        "start_ms": ms(segment.start),
        "end_ms": ms(segment.end),
        "text": segment.text.trim(),
        "final": segment.is_final,
        "failed": segment.failed,
    });
    // If nobody reads this, the reply to the recording itself will fail too.
    let _ = writeln!(io::stdout().lock(), "{line}");
}

/// Says which audio matters now, and drops a waiting guess that no longer does.
fn note(req: &Request, wanted: &AtomicU64, last: &mut Arc<Mutex<Option<Guess>>>) {
    match req {
        Request::Prepare(next) => {
            if let Some(guess) = &*next.lock().unwrap() {
                wanted.store(key(&guess.pcm), Ordering::Relaxed);
            }
            // Each guess holds the whole recording, so keep only one waiting.
            last.lock().unwrap().take();
            *last = next.clone();
        }
        Request::Transcribe(pcm, _) => {
            wanted.store(key(pcm), Ordering::Relaxed);
            // Trying a guess first would take time that the caller did not allow for.
            last.lock().unwrap().take();
        }
        Request::Abandon => wanted.store(0, Ordering::Relaxed),
        _ => (),
    }
}

fn control(online: bool, wanted: Arc<AtomicU64>) -> Requests {
    // Unbounded, so a request is seen while an outdated guess is being decoded.
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut recording = false;
        let mut last = Arc::new(Mutex::new(None));
        for line in io::stdin().lock().lines() {
            let req = line
                .map_err(|_| ())
                .and_then(|line| request(&line, online, recording));
            recording = matches!(req, Ok(Request::Begin(_)));
            if recording && reply("started", None).is_err() {
                return;
            }
            if let Ok(req) = &req {
                note(req, &wanted, &mut last);
            }
            let failed = req.is_err();
            if tx.send(req).is_err() || failed {
                return;
            }
        }
    });
    rx
}

fn samples<R: Read>(mut wav: WavReader<R>) -> Result<Vec<f32>, ()> {
    let spec = wav.spec();
    if spec.channels != 1
        || spec.sample_rate != 16_000
        || spec.bits_per_sample != 16
        || spec.sample_format != SampleFormat::Int
    {
        return Err(());
    }
    let mut pcm = Vec::with_capacity(wav.len() as usize);
    for sample in wav.samples::<i16>() {
        pcm.push(f32::from(sample.map_err(|_| ())?) / 32768.0);
    }
    Ok(pcm)
}

fn offline(
    rx: Requests,
    wanted: Arc<AtomicU64>,
    split: bool,
    decode: impl Fn(&[f32], Stop) -> Result<Option<String>, ()>,
) -> Result<(), ()> {
    reply("ready", None)?;
    let mut early = Early::new(wanted, Box::new(report));
    let may_split = |splits: &&Splits| split || splits.each;
    for req in rx {
        match req? {
            Request::Prepare(latest) => {
                let Some(guess) = latest.lock().unwrap().take() else {
                    continue;
                };
                // Whisper is less accurate on parts of a long recording. The whole of
                // it takes longer than most pauses, so don't try before the end.
                if !split && !guess.splits.each && guess.pcm.len() > WINDOW {
                    continue;
                }
                early.guess(&guess);
                // A failed guess costs nothing: the recording itself is decoded later.
                let _ = transcribe(&guess.pcm, Some(&guess.splits).filter(may_split), &mut early, &decode);
            }
            Request::Abandon => (),
            Request::Transcribe(pcm, splits) => {
                early.required();
                let text = transcribe(&pcm, Some(&splits).filter(may_split), &mut early, &decode)?.ok_or(())?;
                reply("done", Some(&text))?;
                early.clear();
            }
            Request::Begin(_) | Request::Finish => return Err(()),
        }
    }
    Ok(())
}

fn online(rx: Requests, dir: &Path) -> Result<(), ()> {
    let model = sherpa::Nemotron::load(dir)?;
    reply("ready", None)?;
    while let Ok(req) = rx.recv() {
        let Request::Begin(raw) = req? else {
            return Err(());
        };
        let mut session = model.begin(raw)?;
        loop {
            // Catch up immediately on audio recorded while the model was loading.
            let wait = if session.advance()? {
                Duration::ZERO
            } else {
                Duration::from_millis(160)
            };
            match rx.recv_timeout(wait) {
                Ok(Ok(Request::Finish)) => break,
                Ok(_) => return Err(()),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
        let text = session.finish()?;
        reply("done", Some(&text))?;
    }
    Ok(())
}

fn run() -> Result<(), ()> {
    let opts = options(std::env::args().skip(1))?;
    let wanted = Arc::new(AtomicU64::new(0));
    let rx = control(opts.model == NEMOTRON, wanted.clone());
    match opts.model.as_str() {
        NEMOTRON => online(rx, &opts.dir),
        PARAKEET => {
            let model = sherpa::Parakeet::load(&opts.dir)?;
            offline(rx, wanted, true, |window, _| model.decode(window).map(Some))
        }
        _ => {
            let model = whisper::Whisper::load(&opts.dir, &opts.model, &opts.language)?;
            offline(rx, wanted, false, |window, stop| model.decode(window, stop))
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(()) => {
            let _ = reply("error", None);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};
    use std::io::Cursor;

    #[test]
    fn only_catalog_models_and_supported_languages() {
        let parse = |key, lang| {
            options(
                ["--root", "/models", "--language", lang, "--model", key]
                    .into_iter()
                    .map(String::from),
            )
        };
        assert_eq!(
            parse("whisper-small", "de").unwrap().dir,
            Path::new("/models/whisper-small")
        );
        assert!(parse("../whisper-small", "en").is_err());
        assert!(parse(NEMOTRON, "de").is_err());
        assert!(parse(NEMOTRON, "auto").is_ok());
        assert!(parse(PARAKEET, "es").is_ok());
        assert!(parse("whisper-base", "fr").is_err());
    }

    #[test]
    fn command_order_and_model_are_checked_before_acknowledgement() {
        let begin = r#"{"command":"begin","path":"/dev/null"}"#;
        let finish = r#"{"command":"finish"}"#;
        let path = std::env::temp_dir().join(format!("gruve-asr-order-{}.wav", std::process::id()));
        std::fs::write(&path, wav(16_000)).unwrap();
        let transcribe = &json!({"command": "transcribe", "path": path}).to_string();
        assert!(request(begin, true, false).is_ok());
        assert!(request(begin, true, true).is_err());
        assert!(request(begin, false, false).is_err());
        assert!(request(finish, true, false).is_err());
        assert!(request(finish, true, true).is_ok());
        assert!(request(transcribe, true, false).is_err());
        assert!(request(transcribe, false, false).is_ok());
        std::fs::remove_file(path).unwrap();
        assert!(request(r#"{"command":"begin"}"#, true, false).is_err());
    }

    #[test]
    fn a_guess_joins_its_parts_and_is_dropped_if_the_audio_is_not_there() {
        let path = std::env::temp_dir().join(format!("gruve-asr-guess-{}.pcm", std::process::id()));
        let pcm: Vec<u8> = (0..10i16).flat_map(|n| (n * 1024).to_le_bytes()).collect();
        std::fs::write(&path, pcm).unwrap();
        let prepare = |spans: Value, path: &Path| {
            let line = json!({"command": "prepare", "path": path, "spans": spans, "pauses": [2], "each": true, "report": true});
            request(&line.to_string(), false, false).unwrap()
        };
        let Request::Prepare(guess) = prepare(json!([[1, 3], [8, 10]]), &path) else {
            panic!("expected a guess");
        };
        let guess = guess.lock().unwrap().take().unwrap();
        assert_eq!(guess.pcm, [1.0, 2.0, 8.0, 9.0].map(|n| n / 32.0));
        assert_eq!(guess.spans, [1..3, 8..10]);
        assert_eq!(guess.splits.pauses, [2]);
        assert!(guess.splits.each);
        assert!(guess.report);
        for spans in [json!([[8, 11]]), json!([[3, 1]]), json!(null), json!([["a", 1]])] {
            assert!(matches!(prepare(spans, &path), Request::Abandon));
        }
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(prepare(json!([[1, 3]]), &path), Request::Abandon));
    }

    #[test]
    fn a_waiting_guess_is_dropped_by_a_newer_one_and_by_the_recording() {
        let wanted = AtomicU64::new(0);
        let mut last = Arc::new(Mutex::new(None));
        let waiting = |pcm: &[f32]| {
            let guess = Guess { pcm: pcm.to_vec(), spans: vec![], splits: Splits::default(), report: false };
            Arc::new(Mutex::new(Some(guess)))
        };
        let (old, new) = (waiting(&[1.0]), waiting(&[1.0, 2.0]));
        note(&Request::Prepare(old.clone()), &wanted, &mut last);
        assert!(old.lock().unwrap().is_some());
        note(&Request::Prepare(new.clone()), &wanted, &mut last);
        assert!(old.lock().unwrap().is_none() && new.lock().unwrap().is_some());
        let recording = Request::Transcribe(vec![1.0, 2.0], Splits::default());
        note(&recording, &wanted, &mut last);
        assert!(new.lock().unwrap().is_none());
        assert_eq!(wanted.load(Ordering::Relaxed), key(&[1.0, 2.0]));
    }

    fn wav(rate: u32) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let spec = WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::new(&mut bytes, spec).unwrap();
        for value in [i16::MIN, 0, i16::MAX] {
            writer.write_sample(value).unwrap();
        }
        writer.finalize().unwrap();
        bytes.into_inner()
    }

    #[test]
    fn pcm_normalization_rejects_truncation_and_wrong_rate() {
        let read = |bytes| samples(WavReader::new(Cursor::new(bytes)).unwrap());
        let mut bytes = wav(16_000);
        assert_eq!(read(bytes.clone()).unwrap(), [-1.0, 0.0, 32767.0 / 32768.0]);
        bytes.pop();
        assert!(read(bytes).is_err());
        assert!(read(wav(48_000)).is_err());
    }
}
