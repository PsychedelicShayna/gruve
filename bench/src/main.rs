//! Times GRUVE's voice engines against local stand-ins for the cloud. See README.md.

mod clip;
mod driver;
mod lane;
mod link;
mod profile;
mod report;
mod speech;
mod stages;
mod stand_in;

use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::{env, fs, thread};

use serde::Serialize;
use serde::de::DeserializeOwned;

use lane::{Lane, Sample, Variant};
use profile::{SCENARIOS, SPEECH};
use report::Report;
use speech::SpeechLane;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

const USAGE: &str = "usage:
  gruve-bench dictation --variant NAME=CHECKOUT [--variant ...] --silero MODEL --out RESULT.json
                        [--python PYTHON] [--clips DIR] [--samples 12] [--lanes 6] [--only SCENARIO]
  gruve-bench speech    --variant NAME=CHECKOUT [--variant ...] --out RESULT.json
                        [--python PYTHON] [--clips DIR] [--samples 12] [--lanes 6] [--only SCENARIO]
                        [--sign-in OLD_DICTATION_CHECKOUT]
  gruve-bench show RESULT.json
  gruve-bench check RESULT.json --budget BUDGET.json [--variant NAME]
  gruve-bench tighten RESULT.json --budget BUDGET.json [--variant NAME]";

/// Values of `--name value` options; whatever is left is positional.
struct Options {
    named: Vec<(String, String)>,
    rest: Vec<String>,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>, known: &[&str]) -> Result<Self> {
        let (mut named, mut rest) = (Vec::new(), Vec::new());
        let mut args = args;
        while let Some(arg) = args.next() {
            match arg.strip_prefix("--") {
                Some(name) if known.contains(&name) => {
                    named.push((name.to_owned(), args.next().ok_or_else(|| format!("--{name} needs a value"))?));
                }
                Some(_) => return Err(format!("unknown option {arg}\n{USAGE}").into()),
                None => rest.push(arg),
            }
        }
        Ok(Self { named, rest })
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.named.iter().filter(move |(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn one(&self, name: &str) -> Result<&str> {
        self.named.iter().rfind(|(n, _)| n == name).map(|(_, v)| v.as_str()).ok_or_else(|| format!("--{name} is required\n{USAGE}").into())
    }
}

fn absolute(path: &str) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| format!("{path}: {e}").into())
}

/// What both kinds of run are told.
struct Common {
    variants: Vec<Variant>,
    clips: PathBuf,
    python: PathBuf,
    samples: usize,
    lanes: usize,
    only: Vec<String>,
}

impl Common {
    const OPTIONS: [&str; 7] = ["variant", "out", "python", "clips", "samples", "lanes", "only"];

    fn read(options: &Options) -> Result<Self> {
        let variants = options.all("variant").map(|v| {
            let (name, root) = v.split_once('=').ok_or("--variant takes NAME=DIR")?;
            Ok(Variant { name: name.into(), root: absolute(root)? })
        }).collect::<Result<Vec<_>>>()?;
        if variants.is_empty() {
            return Err(format!("--variant is required\n{USAGE}").into());
        }
        let samples: usize = options.one("samples").map_or(Ok(profile::SAMPLES), str::parse)?;
        let lanes: usize = options.one("lanes").map_or(Ok(profile::LANES), str::parse)?;
        if samples == 0 || lanes == 0 {
            return Err("--samples and --lanes must be at least 1".into());
        }
        let clips = absolute(options.one("clips").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/clips")))?;
        let mut python = PathBuf::from(options.one("python").unwrap_or("python3"));
        if python.components().count() > 1 {
            // Engines run from their own directory. Links stay, because a virtual environment is found by them.
            python = std::path::absolute(python)?;
        }
        Ok(Self { variants, clips, python, samples, lanes, only: options.all("only").map(Into::into).collect() })
    }

    fn wants(&self, scenario: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|o| o == scenario)
    }

    /// The samples of each lane.
    fn shares(&self) -> impl Iterator<Item = Vec<usize>> {
        (0..self.lanes.min(self.samples)).map(|first| (first..self.samples).step_by(self.lanes).collect())
    }

    fn report(&self, samples: Vec<Sample>, speech: Vec<speech::SpeechSample>, out: &str) -> Result<ExitCode> {
        let report = Report { machine: report::machine(&self.python), uplink_mbit: profile::UPLINK_MBIT, samples, speech };
        fs::write(out, serde_json::to_string_pretty(&report)? + "\n")?;
        print!("{}", report.table());
        Ok(ExitCode::SUCCESS)
    }
}

/// Run every lane at the same time, each as a process in a network of its own.
fn run_lanes<L: Serialize, S: DeserializeOwned + Send + 'static>(verb: &'static str, lanes: Vec<(&'static str, L)>) -> Result<Vec<S>> {
    if lanes.is_empty() {
        return Err("no scenario has that name".into());
    }
    let mut running = Vec::new();
    for (scenario, lane) in lanes {
        let lane = serde_json::to_string(&lane)?;
        running.push(thread::spawn(move || -> Result<Vec<S>> {
            let output = link::isolated(&env::current_exe()?).arg(verb).arg(&lane)
                .stdin(Stdio::null()).stderr(Stdio::inherit()).output()?;
            if !output.status.success() {
                return Err(format!("{scenario} did not finish").into());
            }
            Ok(serde_json::from_slice(&output.stdout)?)
        }));
    }
    // Wait for every lane before reporting a failure, so none is left running.
    let finished: Vec<_> = running.into_iter().map(|lane| lane.join()).collect();
    let mut results = Vec::new();
    for lane in finished {
        results.extend(lane.map_err(|_| "a lane panicked")??);
    }
    Ok(results)
}

fn dictation(args: impl Iterator<Item = String>) -> Result<ExitCode> {
    let options = Options::parse(args, &[&Common::OPTIONS[..], &["silero"]].concat())?;
    let common = Common::read(&options)?;
    let silero = absolute(options.one("silero")?)?;
    let out = options.one("out")?;
    let mut lanes = Vec::new();
    for (scenario, provider, clip) in SCENARIOS.into_iter().filter(|(s, ..)| common.wants(s)) {
        lanes.extend(common.shares().map(|samples| (scenario, Lane {
            scenario: scenario.into(), provider: provider.into(), clip: common.clips.join(format!("{clip}.wav")),
            variants: common.variants.clone(), silero: silero.clone(), python: common.python.clone(),
            samples, total: common.samples,
        })));
    }
    let mut results: Vec<Sample> = run_lanes("lane", lanes)?;
    results.sort_by(|a, b| (&a.scenario, &a.variant, a.index).cmp(&(&b.scenario, &b.variant, b.index)));
    common.report(results, Vec::new(), out)
}

fn speech(args: impl Iterator<Item = String>) -> Result<ExitCode> {
    let options = Options::parse(args, &[&Common::OPTIONS[..], &["sign-in"]].concat())?;
    let common = Common::read(&options)?;
    let sign_in = options.all("sign-in").last().map(absolute).transpose()?;
    let out = options.one("out")?;
    let mut lanes = Vec::new();
    for (scenario, text) in SPEECH.into_iter().filter(|(s, _)| common.wants(s)) {
        lanes.extend(common.shares().map(|samples| (scenario, SpeechLane {
            scenario: scenario.into(), text: common.clips.join(format!("{text}.txt")), variants: common.variants.clone(),
            sign_in: sign_in.clone(), python: common.python.clone(), samples,
        })));
    }
    let mut results: Vec<speech::SpeechSample> = run_lanes("speech-lane", lanes)?;
    results.sort_by(|a, b| (&a.scenario, &a.variant, a.index).cmp(&(&b.scenario, &b.variant, b.index)));
    common.report(Vec::new(), results, out)
}

fn run() -> Result<ExitCode> {
    let mut args = env::args();
    let name = args.next().unwrap_or_default();
    match Path::new(&name).file_name().and_then(|n| n.to_str()) {
        Some("pw-record") => return clip::microphone().map(|()| ExitCode::SUCCESS),
        Some("bench-keyboard") => return clip::keyboard().map(|()| ExitCode::SUCCESS),
        Some("mpv") => return clip::player().map(|()| ExitCode::SUCCESS),
        Some("gruve-voices") => return clip::local_speech().map(|()| ExitCode::SUCCESS),
        _ => {}
    }
    match args.next().as_deref() {
        Some("dictation") => dictation(args),
        Some("speech") => speech(args),
        Some("speech-lane") => {
            let lane: SpeechLane = serde_json::from_str(&args.next().ok_or(USAGE)?)?;
            println!("{}", serde_json::to_string(&lane.run()?)?);
            Ok(ExitCode::SUCCESS)
        }
        Some("lane") => {
            let lane: Lane = serde_json::from_str(&args.next().ok_or(USAGE)?)?;
            println!("{}", serde_json::to_string(&lane.run()?)?);
            Ok(ExitCode::SUCCESS)
        }
        Some("show") => {
            let options = Options::parse(args, &[])?;
            print!("{}", Report::read(options.rest.first().ok_or(USAGE)?)?.table());
            Ok(ExitCode::SUCCESS)
        }
        Some(verb @ ("check" | "tighten")) => {
            let options = Options::parse(args, &["budget", "variant"])?;
            let report = Report::read(options.rest.first().ok_or(USAGE)?)?;
            let budget = Path::new(options.one("budget")?);
            let variant = options.one("variant").ok();
            if verb == "tighten" {
                report.tighten(budget, variant)?;
                return Ok(ExitCode::SUCCESS);
            }
            let slips = report.check(budget, variant)?;
            for slip in &slips {
                eprintln!("SLOWER  {slip}");
            }
            println!("{}", if slips.is_empty() { "within budget" } else { "over budget" });
            Ok(if slips.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("gruve-bench: {error}");
        ExitCode::from(2)
    })
}
