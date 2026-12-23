//! Loads a sound pack: a folder with a `pack.toml` that gives cues their sounds.
//!
//! A pack may cover only some cues, and one bad entry never silences a cue. Whatever is
//! missing or broken comes from the pack it extends, and in the end from the built-in one.

use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use gruve_events::Cue;
use serde::Deserialize;

use crate::SAMPLE_RATE;
use crate::level::{decibels_to_gain, scale_to_peak, true_peak};
use crate::resample::{USUAL_RATES, resample};
use crate::score::{Part, parse_score};
use crate::voice::{Voice, render_score};

const BUILT_IN: &str = include_str!("../packs/default/pack.toml");
/// Quieter, and nobody would notice an error. Louder, and other sound has no room beside it.
const PEAK_RANGE_DBTP: RangeInclusive<f64> = -60.0..=-2.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackFile {
    format: u32,
    name: String,
    // A pack may state these two. Only the test that guards this repository reads them.
    #[serde(default, rename = "license")]
    _license: Option<String>,
    #[serde(default, rename = "publishable")]
    _publishable: bool,
    extends: Option<String>,
    /// The folder that sound files must lie in. Without it, the pack's own folder.
    root: Option<String>,
    #[serde(default)]
    cue: BTreeMap<String, toml::Value>,
}

/// One `[cue."…"]` table: notes, a file, or silence.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CueEntry {
    voice: Option<Voice>,
    notes: Option<String>,
    peak_dbtp: Option<f64>,
    file: Option<String>,
    trim_db: Option<f64>,
    #[serde(default)]
    silent: bool,
}

/// A sound for every cue, rendered and ready to play.
#[derive(Debug)]
pub struct Pack {
    name: String,
    sounds: HashMap<Cue, Arc<[f32]>>,
    complaints: Vec<String>,
}

impl Pack {
    /// The pack that comes with GRUVE.
    pub fn built_in() -> Pack {
        let file: PackFile = toml::from_str(BUILT_IN).expect("the built-in pack is tested");
        let nothing = Pack {
            name: String::new(),
            sounds: HashMap::new(),
            complaints: Vec::new(),
        };
        nothing.covered_by(file, Path::new(""))
    }

    /// Fails only if there is no usable `pack.toml`. See [`Pack::complaints`] for the rest.
    pub fn load(folder: &Path) -> Result<Pack> {
        load_unless_seen(folder, &mut Vec::new())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Mono samples at [`SAMPLE_RATE`]. Empty for a cue that is silent on purpose.
    pub fn sound(&self, cue: Cue) -> &Arc<[f32]> {
        &self.sounds[&cue]
    }

    /// What was missing or broken, one line each, for the log.
    pub fn complaints(&self) -> &[String] {
        &self.complaints
    }

    /// Lays the cues of `file` over this pack.
    fn covered_by(mut self, file: PackFile, folder: &Path) -> Pack {
        let root = match &file.root {
            Some(root) => folder.join(expand_home(root)),
            None => folder.to_owned(),
        };

        // A pack that extends another is expected to leave cues out.
        if file.extends.is_none() {
            let missing: Vec<&str> = Cue::ALL
                .iter()
                .map(|cue| cue.name())
                .filter(|name| !file.cue.contains_key(*name))
                .collect();
            if !missing.is_empty() {
                self.complain(&file.name, format!("no sound for {}", missing.join(", ")));
            }
        }

        for (cue_name, entry) in file.cue {
            match Cue::try_from(cue_name.clone()) {
                Ok(cue) => match render_entry(cue, entry, &root) {
                    Ok(samples) => {
                        self.sounds.insert(cue, samples.into());
                    }
                    Err(why) => self.complain(&file.name, format!("{cue_name}: {why:#}")),
                },
                Err(why) => self.complain(&file.name, why),
            }
        }

        self.name = file.name;
        self
    }

    fn complain(&mut self, pack_name: &str, what: String) {
        // Errors of the TOML reader span several lines.
        let one_line = what.split_whitespace().collect::<Vec<_>>().join(" ");
        self.complaints
            .push(format!("sound pack {pack_name:?}: {one_line}"));
    }
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(inside_home), Some(home)) => home.join(inside_home),
        _ => path.into(),
    }
}

fn longest_seconds(cue: Cue) -> u32 {
    match cue {
        Cue::Say(_) | Cue::Attention => 3,
        _ => 2,
    }
}

fn is_error(cue: Cue) -> bool {
    matches!(
        cue,
        Cue::ErrorTranscribe | Cue::ErrorSend | Cue::ErrorAction | Cue::ErrorEngine
    )
}

fn render_notes(cue: Cue, voice: Voice, notes: &str, peak_dbtp: f64) -> Result<Vec<f32>> {
    let score = parse_score(notes)?;
    let total_ms: u64 = score.iter().map(|part: &Part| u64::from(part.ms())).sum();
    let longest = longest_seconds(cue);
    ensure!(
        total_ms <= u64::from(longest) * 1000,
        "longer than {longest} s"
    );
    ensure!(
        PEAK_RANGE_DBTP.contains(&peak_dbtp),
        "peak_dbtp must lie in {PEAK_RANGE_DBTP:?}"
    );

    let mut samples = render_score(voice, &score);
    scale_to_peak(&mut samples, peak_dbtp);
    Ok(samples)
}

fn read_wav(path: &Path, longest: u32) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path)?;
    let format = reader.spec();
    ensure!(
        USUAL_RATES.contains(&format.sample_rate),
        "unusual sample rate"
    );
    ensure!(
        reader.duration() <= longest * format.sample_rate,
        "longer than {longest} s"
    );

    let interleaved = match format.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            let full_scale = 2f32.powi(i32::from(format.bits_per_sample) - 1);
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|sample| sample as f32 / full_scale))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    ensure!(
        interleaved.iter().all(|sample| sample.is_finite()),
        "contains invalid samples"
    );

    let channels = usize::from(format.channels);
    let mono: Vec<f32> = interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok(resample(&mono, format.sample_rate, SAMPLE_RATE))
}

fn render_file(cue: Cue, file: &str, trim_db: f64, root: &Path) -> Result<Vec<f32>> {
    let root = root
        .canonicalize()
        .with_context(|| format!("root {}", root.display()))?;
    let path = root
        .join(file)
        .canonicalize()
        .with_context(|| file.to_owned())?;
    ensure!(path.starts_with(&root), "{file} is outside of root");

    let gain = decibels_to_gain(trim_db);
    let samples: Vec<f32> = read_wav(&path, longest_seconds(cue))
        .with_context(|| file.to_owned())?
        .iter()
        .map(|sample| sample * gain)
        .collect();

    let peak = true_peak(&samples);
    ensure!(
        PEAK_RANGE_DBTP.contains(&peak),
        "{file} peaks at {peak:.1} dBTP; choose trim_db so that it lies in {PEAK_RANGE_DBTP:?}"
    );
    Ok(samples)
}

fn render_entry(cue: Cue, entry: toml::Value, root: &Path) -> Result<Vec<f32>> {
    match entry.try_into::<CueEntry>()? {
        CueEntry {
            silent: true,
            voice: None,
            notes: None,
            peak_dbtp: None,
            file: None,
            trim_db: None,
        } => {
            ensure!(!is_error(cue), "an error cannot be made silent");
            Ok(Vec::new())
        }
        CueEntry {
            silent: false,
            file: Some(file),
            trim_db,
            voice: None,
            notes: None,
            peak_dbtp: None,
        } => render_file(cue, &file, trim_db.unwrap_or(0.0), root),
        CueEntry {
            silent: false,
            voice: Some(voice),
            notes: Some(notes),
            peak_dbtp: Some(peak_dbtp),
            file: None,
            trim_db: None,
        } => render_notes(cue, voice, &notes, peak_dbtp),
        _ => {
            bail!("give voice, notes and peak_dbtp, or file and perhaps trim_db, or silent = true")
        }
    }
}

fn load_unless_seen(folder: &Path, seen: &mut Vec<PathBuf>) -> Result<Pack> {
    let folder = folder
        .canonicalize()
        .with_context(|| folder.display().to_string())?;
    ensure!(
        !seen.contains(&folder),
        "{} extends itself",
        folder.display()
    );
    seen.push(folder.clone());

    let path = folder.join("pack.toml");
    let text = std::fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let file: PackFile = toml::from_str(&text).with_context(|| path.display().to_string())?;
    ensure!(
        file.format == 1,
        "{}: format {} is unknown",
        path.display(),
        file.format
    );

    let base = match file.extends.as_deref() {
        None | Some("default") => Pack::built_in(),
        Some(other) => {
            load_unless_seen(&folder.join(expand_home(other)), seen).unwrap_or_else(|why| {
                let mut built_in = Pack::built_in();
                built_in.complain(&file.name, format!("extends: {why:#}"));
                built_in
            })
        }
    };
    Ok(base.covered_by(file, &folder))
}
