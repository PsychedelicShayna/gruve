mod sherpa;
mod whisper;

use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use hound::{SampleFormat, WavReader};
use serde_json::Value;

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
    Transcribe(PathBuf),
}

type Requests = Receiver<Result<Request, ()>>;

fn request(line: &str, online: bool, recording: bool) -> Result<Request, ()> {
    let msg: Value = serde_json::from_str(line).map_err(|_| ())?;
    let path = || msg["path"].as_str().filter(|p| !p.is_empty()).ok_or(());
    match (msg["command"].as_str(), online, recording) {
        (Some("begin"), true, false) => Ok(Request::Begin(File::open(path()?).map_err(|_| ())?)),
        (Some("finish"), true, true) => Ok(Request::Finish),
        (Some("transcribe"), false, false) => Ok(Request::Transcribe(path()?.into())),
        _ => Err(()),
    }
}

fn control(online: bool) -> Requests {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut recording = false;
        for line in io::stdin().lock().lines() {
            let req = line
                .map_err(|_| ())
                .and_then(|line| request(&line, online, recording));
            recording = matches!(req, Ok(Request::Begin(_)));
            if recording && reply("started", None).is_err() {
                return;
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

fn offline(rx: Requests, decode: impl Fn(Vec<f32>) -> Result<String, ()>) -> Result<(), ()> {
    reply("ready", None)?;
    for req in rx {
        let Request::Transcribe(path) = req? else {
            return Err(());
        };
        let pcm = samples(WavReader::open(path).map_err(|_| ())?)?;
        let text = decode(pcm)?;
        reply("done", Some(&text))?;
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
    let rx = control(opts.model == NEMOTRON);
    match opts.model.as_str() {
        NEMOTRON => online(rx, &opts.dir),
        PARAKEET => {
            let model = sherpa::Parakeet::load(&opts.dir)?;
            offline(rx, |pcm| model.transcribe(&pcm))
        }
        _ => {
            let model = whisper::Whisper::load(&opts.dir, &opts.model, &opts.language)?;
            offline(rx, |pcm| model.decode(pcm))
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
        let transcribe = r#"{"command":"transcribe","path":"a.wav"}"#;
        assert!(request(begin, true, false).is_ok());
        assert!(request(begin, true, true).is_err());
        assert!(request(begin, false, false).is_err());
        assert!(request(finish, true, false).is_err());
        assert!(request(finish, true, true).is_ok());
        assert!(request(transcribe, true, false).is_err());
        assert!(request(transcribe, false, false).is_ok());
        assert!(request(r#"{"command":"begin"}"#, true, false).is_err());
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
