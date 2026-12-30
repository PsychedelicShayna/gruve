//! Read 16 kHz mono signed little-endian PCM. The caller gives each capture
//! its own private working directory and owns files after a Pending update.
use gruve_dictation::{DictationEvent, SegId, SegmentState};
use gruve_voice::{Earshot, FRAME_SIZE, SAMPLE_RATE, VoiceDetector};
use std::collections::VecDeque;
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const FRAME: u64 = FRAME_SIZE as u64;
const RATE: u64 = SAMPLE_RATE as u64;
const LEAD: usize = 20; // 320 ms including the first positive frame
const OVERLAP: usize = 150; // 2.4 s
const PAUSE: u64 = 8 * FRAME;
const REST: u64 = 20 * FRAME;
const QUIET_STEP: u64 = 12 * FRAME; // 192 ms, so the eighth report is 1536 ms
const QUIET_OFTEN: u64 = 2 * RATE;
const QUIET_SELDOM: u64 = RATE;

struct Limits {
    soft: u64,
    hard: u64,
}

impl Limits {
    fn seconds(soft: u64, hard: u64) -> Result<Self> {
        if !(1..=hard).contains(&soft) || !(5..=30).contains(&hard) {
            return Err("require 1 <= soft <= hard and 5 <= hard <= 30 seconds".into());
        }
        Ok(Self {
            soft: soft * RATE,
            hard: hard * RATE / FRAME * FRAME,
        })
    }

    fn cut(&self, length: u64, quiet: u64) -> bool {
        length >= self.hard || quiet >= REST || (length >= self.soft && quiet >= PAUSE)
    }
}

struct Recording {
    from: u64,
    wav: hound::WavWriter<BufWriter<File>>,
}

impl Recording {
    fn open(dir: &Path, id: u64, from: u64) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(format!("{id}.wav")))?;
        let wav = hound::WavWriter::new(
            BufWriter::new(file),
            hound::WavSpec {
                channels: 1,
                sample_rate: SAMPLE_RATE as u32,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        Ok(Self { from, wav })
    }

    fn append(&mut self, frame: &[i16]) -> Result<()> {
        for &sample in frame {
            self.wav.write_sample(sample)?;
        }
        Ok(())
    }
}

/// Measured silence for a spoken stop, in samples since the last positive
/// frame. It counts only frames read here. Audio that a capture gate
/// withheld, or that has not arrived yet, never adds to it.
#[derive(Default)]
struct Quiet {
    told: Option<u64>,
}

impl Quiet {
    /// Milliseconds to report after this frame, if any. A positive frame
    /// reports zero once, even an isolated one that opens no recording.
    fn after(&mut self, speech: bool, quiet: u64) -> Option<u64> {
        let due = match self.told {
            _ if speech => 0,
            None | Some(0) => QUIET_STEP,
            Some(told) if told < QUIET_OFTEN => told + QUIET_STEP,
            Some(told) => told + QUIET_SELDOM,
        };
        if quiet < due || (speech && self.told == Some(0)) {
            return None;
        }
        self.told = Some(quiet);
        Some(quiet * 1000 / RATE)
    }
}

fn update(id: u64, from: u64, to: u64, state: SegmentState) -> Result<()> {
    let event = DictationEvent::Segment {
        id: SegId(id),
        from,
        to,
        state,
        text: String::new(),
    };
    writeln!(io::stdout().lock(), "{}", serde_json::to_string(&event)?)?;
    Ok(())
}

fn record(
    dir: &Path,
    mut input: impl Read,
    mut detector: impl VoiceDetector,
    limits: Limits,
    mut report: Option<Quiet>,
) -> Result<()> {
    let mut history = VecDeque::<[i16; FRAME_SIZE]>::with_capacity(OVERLAP);
    let mut active: Option<Recording> = None;
    let (mut id, mut to, mut voiced, mut next_update) = (0, 0, 0, 0);
    let mut overlap = false;
    let mut onset = 0u8;
    loop {
        let mut bytes = [0; FRAME_SIZE * 2];
        let mut count = 0;
        while count < bytes.len() {
            let n = input.read(&mut bytes[count..])?;
            if n == 0 {
                break;
            }
            count += n;
        }
        if count % 2 != 0 {
            return Err("incomplete PCM sample".into());
        }
        let end = count < bytes.len();
        let frame = std::array::from_fn(|i| i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
        let speech = count > 0 && detector.is_speech(&frame);
        // An isolated positive frame need not be speech. A forced cut
        // already has a confirmed onset, so its continuation opens at once.
        onset = if speech { onset.saturating_add(1) } else { 0 };
        if active.is_none() && speech && (overlap || onset >= 2) {
            id += 1;
            let keep = if overlap { OVERLAP } else { LEAD };
            let skip = history.len().saturating_sub(keep);
            let mut rec = Recording::open(dir, id, to - (history.len() - skip) as u64 * FRAME)?;
            for prior in history.iter().skip(skip) {
                rec.append(prior)?;
            }
            active = Some(rec);
            next_update = to;
        }
        to += count as u64 / 2;
        if speech {
            voiced = to;
        }
        // Before the segment update, so a listener drops its candidate first.
        if count > 0
            && let Some(ms) = report.as_mut().and_then(|it| it.after(speech, to - voiced))
        {
            writeln!(io::stdout().lock(), r#"{{"type":"quiet","ms":{ms}}}"#)?;
        }
        if history.len() == OVERLAP {
            history.pop_front();
        }
        history.push_back(frame);
        let quiet = to - voiced;
        if quiet >= REST {
            overlap = false;
        }
        if let Some(mut rec) = active.take() {
            rec.append(&frame[..count / 2])?;
            if speech && to >= next_update {
                rec.wav.flush()?;
                update(id, rec.from, to, SegmentState::Listening)?;
                next_update = to + 6 * FRAME;
            }
            if end || limits.cut(to - rec.from, quiet) {
                let from = rec.from;
                // AssemblyAI requires 160 ms even for a short final fragment.
                for _ in to - from..RATE * 160 / 1000 {
                    rec.wav.write_sample(0i16)?;
                }
                rec.wav.finalize()?;
                update(id, from, to, SegmentState::Pending)?;
                overlap = quiet < PAUSE;
                if !overlap {
                    // Keep only quiet frames for the next onset. They
                    // can include a consonant that the detector missed.
                    let keep = LEAD.min((quiet / FRAME) as usize);
                    history.drain(..history.len().saturating_sub(keep));
                }
            } else {
                active = Some(rec);
            }
        }
        if end {
            return Ok(());
        }
    }
}

// The level detector has no learned speech model. It supplies the pause
// boundaries when the caller wants level-based segmentation only.
struct Level(i64);

impl Level {
    fn new(db: i32) -> Result<Self> {
        if !(-80..=-10).contains(&db) {
            return Err("level must be -80 to -10 dBFS".into());
        }
        let amplitude = 32768.0 * 10_f64.powf(db as f64 / 20.0);
        Ok(Self((amplitude * amplitude * FRAME as f64).ceil() as i64))
    }
}

impl VoiceDetector for Level {
    fn is_speech(&mut self, frame: &[i16; FRAME_SIZE]) -> bool {
        frame.iter().map(|&x| i64::from(x).pow(2)).sum::<i64>() >= self.0
    }
}

// The two Python capture paths use 32 ms frames. Feed both halves in
// order even if the first is speech, since Earshot carries state.
fn detect(
    mut source: impl Read,
    mut output: impl Write,
    mut detector: impl VoiceDetector + Default,
) -> Result<()> {
    let mut pcm = [0; 4 * FRAME_SIZE];
    let mut header = [0];
    loop {
        if source.read(&mut header)? == 0 {
            return Ok(());
        }
        match header[0] {
            0 => {}
            1 => detector = Default::default(),
            _ => return Err("invalid detector command".into()),
        }
        source.read_exact(&mut pcm)?;
        let mut speech = false;
        for half in pcm.chunks_exact(2 * FRAME_SIZE) {
            let frame = std::array::from_fn(|i| i16::from_le_bytes([half[2 * i], half[2 * i + 1]]));
            speech |= detector.is_speech(&frame);
        }
        output.write_all(&[u8::from(speech)])?;
        output.flush()?;
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("--features") => {
            println!("detect-v1 level-db quiet");
            return Ok(());
        }
        Some("--detect-v1") => {
            return detect(io::stdin().lock(), io::stdout().lock(), Earshot::default());
        }
        _ => {}
    }
    let (mut report, mut db) = (None, None);
    let soft = loop {
        let word = args.next().ok_or("missing soft limit")?;
        match word.as_str() {
            "--quiet" if report.is_none() => report = Some(Quiet::default()),
            "--level-db" if db.is_none() => {
                db = Some(args.next().ok_or("missing level")?.parse()?);
            }
            _ => break word.parse()?,
        }
    };
    let hard = args.next().ok_or("missing hard limit")?.parse()?;
    if args.next().is_some() {
        return Err("unexpected cutter arguments".into());
    }
    let limits = Limits::seconds(soft, hard)?;
    let dir = Path::new(".");
    let input = io::stdin().lock();
    match db {
        None => record(dir, input, Earshot::default(), limits, report),
        Some(db) => record(dir, input, Level::new(db)?, limits, report),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Scripted;
    impl VoiceDetector for Scripted {
        fn is_speech(&mut self, frame: &[i16; FRAME_SIZE]) -> bool {
            frame[0] != 0
        }
    }

    #[test]
    fn level_uses_rms_and_wide_accumulators() -> Result<()> {
        let mut level = Level::new(-40)?;
        assert!(!level.is_speech(&[327; FRAME_SIZE]));
        assert!(level.is_speech(&[328; FRAME_SIZE]));
        assert!(level.is_speech(&[i16::MIN; FRAME_SIZE]));
        assert!(Level::new(0).is_err());
        Ok(())
    }

    #[test]
    fn either_half_can_mark_the_whole_frame() -> Result<()> {
        let mut frames = [0_u8; 12 * FRAME_SIZE + 3];
        frames[1] = 1;
        frames[4 * FRAME_SIZE + 1] = 1; // reset
        frames[10 * FRAME_SIZE + 3] = 1;
        let mut result = Vec::new();
        detect(frames.as_slice(), &mut result, Scripted)?;
        assert_eq!(result, [1, 0, 1]);
        assert!(detect(&frames[..100], &mut result, Scripted).is_err());
        Ok(())
    }

    #[test]
    fn isolated_noise_then_continuous_speech_and_a_short_pause() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("gruve-segments-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let limits = Limits::seconds(1, 5)?;
        let hard = limits.hard as usize;
        let mut input = vec![1i16; FRAME_SIZE];
        input.extend(vec![0; 50 * FRAME_SIZE]);
        input.extend((0..hard + 70 * FRAME_SIZE).map(|i| (i / FRAME_SIZE + 1) as i16));
        input.extend(vec![0; 8 * FRAME_SIZE]);
        input.extend(vec![2; 6 * FRAME_SIZE + 17]);
        let bytes = input
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        record(&dir, bytes.as_slice(), Scripted, limits, None)?;
        let read = |id| -> Result<Vec<i16>> {
            Ok(hound::WavReader::open(dir.join(format!("{id}.wav")))?
                .into_samples()
                .collect::<std::result::Result<_, _>>()?)
        };
        let one = read(1)?;
        let two = read(2)?;
        let three = read(3)?;
        assert_eq!(one.len(), hard);
        assert_eq!(&one[hard - 150 * FRAME_SIZE..], &two[..150 * FRAME_SIZE]);
        assert_eq!(&three[..8 * FRAME_SIZE], vec![0; 8 * FRAME_SIZE]);
        assert_eq!(&three[8 * FRAME_SIZE..], vec![2; 6 * FRAME_SIZE + 17]);
        assert!(!dir.join("4.wav").exists());
        for id in 1..=3 {
            std::fs::remove_file(dir.join(format!("{id}.wav")))?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn quiet_counts_frames_from_the_last_positive_one_and_restarts_on_any() {
        let mut quiet = Quiet::default();
        let mut silence = 0u64;
        let mut hear = |speech: bool, frames: u64| {
            let mut told = Vec::<u64>::new();
            for _ in 0..frames {
                silence = if speech { 0 } else { silence + FRAME };
                told.extend(quiet.after(speech, silence));
            }
            told
        };
        // Continuous speech reports its onset once.
        assert_eq!(hear(true, 40), [0]);
        // The first report at or beyond 1500 ms is the eighth.
        assert_eq!(hear(false, 95), [192, 384, 576, 768, 960, 1152, 1344]);
        assert_eq!(hear(false, 1), [1536]);
        // A single positive frame withdraws it, and counting starts over.
        assert_eq!(hear(true, 1), [0]);
        assert!(hear(false, 11).is_empty());
        assert_eq!(hear(false, 1), [192]);
        // Past two seconds one report a second shows the stream is alive.
        let later = hear(false, 500);
        assert_eq!(later[..7], [384, 576, 768, 960, 1152, 1344, 1536]);
        assert_eq!(
            later[7..],
            [1728, 1920, 2112, 3120, 4128, 5136, 6144, 7152, 8160]
        );
        // Silence from the very start is reported too, and never as zero.
        let mut fresh = Quiet::default();
        assert_eq!(fresh.after(false, QUIET_STEP - FRAME), None);
        assert_eq!(fresh.after(false, QUIET_STEP), Some(192));
    }

    #[test]
    fn soft_waits_for_a_pause_and_hard_never_waits() {
        let limits = Limits::seconds(8, 15).unwrap();
        assert!(!limits.cut(7 * RATE, PAUSE));
        assert!(limits.cut(7 * RATE, REST));
        assert!(!limits.cut(8 * RATE, PAUSE - 1));
        assert!(limits.cut(8 * RATE, PAUSE));
        assert!(!limits.cut(limits.hard - FRAME, 0));
        assert!(limits.cut(limits.hard, 0));
        assert!(limits.hard <= 15 * RATE);
        for (soft, hard) in [(0, 5), (6, 5), (2, 4), (8, 31), (u64::MAX, u64::MAX)] {
            assert!(Limits::seconds(soft, hard).is_err());
        }
    }
}
