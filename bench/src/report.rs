//! Results on disk, as a table, and against the budget.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::lane::Sample;
use crate::profile::{LANES, SAMPLES};
use crate::speech::SpeechSample;
use crate::stages::Stage;

/// Stand-in delays dominate, so the budget holds to within this much on an idle machine like the one it
/// was measured on. Speech starts more programs and is closer to the edge; see README.
const SLACK_MS: f64 = 60.0;
const SLACK: f64 = 0.05;

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub machine: BTreeMap<String, String>,
    pub uplink_mbit: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<Sample>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speech: Vec<SpeechSample>,
}

/// The most a scenario may cost, by name of the cost. It only ever goes down.
type Budget = BTreeMap<String, BTreeMap<String, i64>>;

/// What dictations and speech have in common.
struct Point<'a> {
    scenario: &'a str,
    variant: &'a str,
    index: usize,
    cold: bool,
    /// Names ending in `_ms` are limited with some slack, and by their mean; the others by their maximum.
    /// So is silence between parts, because one long gap is heard however smooth the other samples were.
    /// The first is the one variants are compared by.
    costs: Vec<(&'static str, f64)>,
}

pub fn machine(python: &Path) -> BTreeMap<String, String> {
    let cpu = fs::read_to_string("/proc/cpuinfo").unwrap_or_default().lines()
        .find_map(|l| Some(l.strip_prefix("model name")?.split_once(':')?.1.trim().to_owned()));
    let version = Command::new(python).arg("--version").output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    [("cpu", cpu), ("python", version)].into_iter()
        .map(|(k, v)| (k.to_owned(), v.unwrap_or_else(|| "unknown".into()))).collect()
}

/// Mean, and half the width of its 95% interval.
fn mean(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    if values.len() < 2 {
        return (mean, f64::NAN);
    }
    // Student's t for 1..=11 degrees of freedom, and a value close enough beyond that.
    const T: [f64; 11] = [12.71, 4.30, 3.18, 2.78, 2.57, 2.45, 2.36, 2.31, 2.26, 2.23, 2.20];
    let t = T.get(values.len() - 2).copied().unwrap_or(2.1);
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, t * (variance / n).sqrt())
}

fn average<T>(group: &[&T], value: impl Fn(&T) -> f64) -> (f64, f64) {
    mean(&group.iter().map(|s| value(s)).collect::<Vec<_>>())
}

type Groups<'a, T> = BTreeMap<(&'a str, &'a str), Vec<&'a T>>;

fn group<'a, T>(samples: &'a [T], name: impl Fn(&'a T) -> (&'a str, &'a str)) -> Groups<'a, T> {
    let mut groups = Groups::new();
    for sample in samples {
        groups.entry(name(sample)).or_default().push(sample);
    }
    groups
}

/// How a cost reads in a message.
fn wording(cost: &str) -> &str {
    match cost {
        "overhead_ms" => "ms without recognition",
        "sound_ms" => "ms to the first sound",
        "gaps_ms" => "ms of silence between parts",
        "connections_after_stop" => "connections after stop",
        "bytes_sent" => "bytes sent",
        "characters" => "characters sent",
        other => other,
    }
}

impl Report {
    pub fn read(path: &str) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(path).map_err(|e| format!("{path}: {e}"))?)?)
    }

    fn points(&self) -> Vec<Point<'_>> {
        let dictations = self.samples.iter().map(|s| Point {
            scenario: &s.scenario, variant: &s.variant, index: s.index, cold: s.cold,
            costs: vec![("overhead_ms", s.overhead_ms()), ("connections_after_stop", s.connections_after_stop as f64),
                        ("bytes_sent", s.bytes_sent as f64)],
        });
        let speech = self.speech.iter().map(|s| Point {
            scenario: &s.scenario, variant: &s.variant, index: s.index, cold: s.cold,
            costs: vec![("sound_ms", s.press_to_sound_ms), ("gaps_ms", s.gaps_ms), ("characters", s.characters as f64)],
        });
        dictations.chain(speech).collect()
    }

    pub fn table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Milliseconds, mean of the samples.\n");
        if !self.samples.is_empty() {
            self.dictation_table(&mut out);
        }
        if !self.speech.is_empty() {
            self.speech_table(&mut out);
        }
        self.differences(&mut out);
        out
    }

    fn speech_table(&self, out: &mut String) {
        let _ = writeln!(out, "| scenario | variant | n | press to first sound | worst silence between parts | requests | characters |");
        let _ = writeln!(out, "|{}", "---|".repeat(7));
        for ((scenario, variant), group) in group(&self.speech, |s| (&s.scenario, &s.variant)) {
            let _ = writeln!(out, "| {scenario} | {variant} | {} | **{:.0}** | {:.0} | {:.1} | {:.0} |", group.len(),
                             average(&group, |s| s.press_to_sound_ms).0, group.iter().map(|s| s.gaps_ms).fold(0.0, f64::max),
                             average(&group, |s| s.requests as f64).0, average(&group, |s| s.characters as f64).0);
        }
    }

    fn dictation_table(&self, out: &mut String) {
        let _ = write!(out, "| scenario | variant | n | stop to text | without recognition |");
        for stage in &Stage::ALL[1..] {
            let _ = write!(out, " {} |", stage.name());
        }
        let _ = writeln!(out, " connections | requests | KB sent | start to mic, cold / warm |");
        let _ = writeln!(out, "|{}", "---|".repeat(5 + Stage::ALL.len() - 1 + 4));
        for ((scenario, variant), group) in group(&self.samples, |s| (&s.scenario, &s.variant)) {
            let (total, _) = average(&group, |s| s.stop_to_text_ms);
            let (overhead, _) = average(&group, Sample::overhead_ms);
            let _ = write!(out, "| {scenario} | {variant} | {} | {total:.0} | **{overhead:.0}** |", group.len());
            for stage in &Stage::ALL[1..] {
                let _ = write!(out, " {:.0} |", average(&group, |s| s.stages[stage.name()]).0);
            }
            let mic = |cold| {
                let group: Vec<_> = group.iter().copied().filter(|s| s.cold == cold).collect();
                if group.is_empty() { "–".into() } else { format!("{:.0}", average(&group, |s| s.start_to_mic_ms).0) }
            };
            let _ = writeln!(out, " {:.1} | {:.1} | {:.0} | {} / {} |",
                             average(&group, |s| s.connections_after_stop as f64).0,
                             average(&group, |s| s.requests_after_stop as f64).0,
                             average(&group, |s| s.bytes_sent as f64).0 / 1000.0, mic(true), mic(false));
        }
    }

    /// Variants taken in the same run share conditions sample by sample, so compare them in pairs.
    fn differences(&self, out: &mut String) {
        let points = self.points();
        let groups = group(&points, |p| (p.scenario, p.variant));
        let Some(base) = points.iter().map(|p| p.variant).min_by_key(|v| (*v != "base", *v)) else { return };
        let mut title = false;
        for ((scenario, variant), group) in &groups {
            let Some(before) = groups.get(&(*scenario, base)).filter(|_| *variant != base) else { continue };
            let pairs: Vec<f64> = group.iter().filter_map(|p| {
                let twin = before.iter().find(|b| b.index == p.index)?;
                Some(p.costs[0].1 - twin.costs[0].1)
            }).collect();
            if !title {
                let _ = writeln!(out, "\nChange from {base}, {}, paired by sample, with the 95% interval:\n", wording(group[0].costs[0].0));
                title = true;
            }
            let (change, spread) = mean(&pairs);
            let _ = writeln!(out, "- {scenario}, {variant}: {change:+.0} ± {spread:.0} ms");
        }
    }

    fn limits(&self, variant: Option<&str>) -> Result<Budget> {
        let points = self.points();
        let mut budget = Budget::new();
        for ((scenario, name), group) in group(&points, |p| (p.scenario, p.variant)) {
            if variant.is_some_and(|v| v != name) {
                continue;
            }
            let mut indices: Vec<_> = group.iter().map(|p| p.index).collect();
            indices.sort();
            if !indices.into_iter().eq(0..SAMPLES) || group.iter().filter(|p| p.cold).count() != LANES {
                return Err(format!("{scenario}: the budget needs {SAMPLES} samples from {LANES} lanes").into());
            }
            let costs = group[0].costs.iter().enumerate().map(|(n, (name, _))| {
                let values: Vec<f64> = group.iter().map(|p| p.costs[n].1).collect();
                let value = if name.ends_with("_ms") && *name != "gaps_ms" { mean(&values).0 } else { values.into_iter().fold(0.0, f64::max) };
                (name.to_string(), value.round() as i64)
            });
            if budget.insert(scenario.to_owned(), costs.collect()).is_some() {
                return Err("the result holds several variants; choose one with --variant".into());
            }
        }
        if budget.is_empty() {
            return Err("the result has no such variant".into());
        }
        Ok(budget)
    }

    pub fn check(&self, budget: &Path, variant: Option<&str>) -> Result<Vec<String>> {
        let budget: Budget = serde_json::from_slice(&fs::read(budget)?)?;
        let actual = self.limits(variant)?;
        let mut slips = Vec::new();
        for (scenario, limit) in &budget {
            let Some(now) = actual.get(scenario) else {
                slips.push(format!("{scenario}: not measured"));
                continue;
            };
            for cost in now.keys().filter(|c| !limit.contains_key(*c)) {
                slips.push(format!("{scenario}: no limit for {}", wording(cost)));
            }
            for (cost, &limit) in limit {
                let Some(&now) = now.get(cost) else {
                    slips.push(format!("{scenario}: no {}", wording(cost)));
                    continue;
                };
                let slack = if cost.ends_with("_ms") { SLACK_MS.max(limit as f64 * SLACK) as i64 } else { 0 };
                if now > limit + slack {
                    slips.push(format!("{scenario}: {now} {}; the budget is {limit} and allows {}", wording(cost), limit + slack));
                }
            }
        }
        for scenario in actual.keys().filter(|s| !budget.contains_key(*s)) {
            slips.push(format!("{scenario}: not in the budget"));
        }
        Ok(slips)
    }

    /// Lower every limit this result beats, and add scenarios the budget does not know.
    pub fn tighten(&self, path: &Path, variant: Option<&str>) -> Result<()> {
        let mut budget: Budget = if path.exists() { serde_json::from_slice(&fs::read(path)?)? } else { Budget::new() };
        for (scenario, now) in self.limits(variant)? {
            let limits = budget.entry(scenario).or_default();
            for (cost, now) in now {
                let limit = limits.entry(cost).or_insert(now);
                *limit = now.min(*limit);
            }
        }
        fs::write(path, serde_json::to_string_pretty(&budget)? + "\n")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(overhead: f64, connections: usize, bytes: usize) -> Report {
        let stages = Stage::ALL.iter().map(|s| (s.name().to_owned(), if *s == Stage::Recognising { 500.0 } else { 0.0 }));
        let sample = Sample {
            scenario: "soniox/short".into(), variant: "head".into(), index: 0, cold: true,
            start_to_mic_ms: 100.0, stop_to_text_ms: 500.0 + overhead, stages: stages.collect(),
            connections_after_stop: connections, requests_after_stop: 4, bytes_sent: bytes,
        };
        Report { machine: BTreeMap::new(), uplink_mbit: 40, speech: Vec::new(), samples: (0..SAMPLES).map(|index| Sample { index, cold: index < LANES, ..sample.clone() }).collect() }
    }

    #[test]
    fn the_budget_only_goes_down_and_slips_are_reported() {
        let path = std::env::temp_dir().join(format!("gruve-bench-budget-{}.json", std::process::id()));
        report(2000.0, 4, 1000).tighten(&path, None).unwrap();
        report(1000.0, 5, 1000).tighten(&path, None).unwrap();
        let slips = |r: Report| r.check(&path, None).unwrap().len();
        let counts = [slips(report(1050.0, 4, 1000)), slips(report(1070.0, 4, 1000)),
                      slips(report(1000.0, 5, 1000)), slips(report(1000.0, 4, 1001))];
        let mut missing = report(1000.0, 4, 1000);
        missing.samples.iter_mut().for_each(|s| s.scenario = "soniox/other".into());
        let missing = slips(missing);
        let mut short = report(1000.0, 4, 1000);
        short.samples.pop();
        let short = short.check(&path, None);
        fs::remove_file(&path).unwrap();
        assert_eq!(counts, [0, 1, 1, 1]);
        assert_eq!(missing, 2, "a scenario without a measurement or without a limit is not a pass");
        assert!(short.is_err(), "fewer samples end recognition at other moments");
    }

    #[test]
    fn speech_has_a_budget_too() {
        let path = std::env::temp_dir().join(format!("gruve-bench-speech-budget-{}.json", std::process::id()));
        let report = |sound: f64, gaps_ms: f64, characters: usize| {
            let sample = SpeechSample { scenario: "speech/page".into(), variant: "head".into(), index: 0, cold: true,
                                        press_to_sound_ms: sound, gaps_ms, requests: 2, characters };
            Report { machine: BTreeMap::new(), uplink_mbit: 40, samples: Vec::new(),
                     speech: (0..SAMPLES).map(|index| SpeechSample { index, cold: index < LANES, ..sample.clone() }).collect() }
        };
        report(1000.0, 0.0, 100).tighten(&path, None).unwrap();
        let mut stall = report(1000.0, 0.0, 100);
        stall.speech[3].gaps_ms = 700.0;
        let stall = stall.check(&path, None).unwrap().len();
        let slips = [report(1050.0, 50.0, 100), report(1070.0, 0.0, 100), report(1000.0, 70.0, 100), report(1000.0, 0.0, 101)]
            .map(|r| r.check(&path, None).unwrap().len());
        fs::write(&path, r#"{"speech/page": {"characters": 100, "gaps_ms": 0}}"#).unwrap();
        let unlimited = report(1000.0, 0.0, 100).check(&path, None).unwrap().len();
        fs::remove_file(&path).unwrap();
        assert_eq!(slips, [0, 1, 1, 1]);
        assert_eq!(unlimited, 1, "a cost without a limit is not a pass");
        assert_eq!(stall, 1, "one late part is not averaged away");
    }
}
