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
use crate::stages::Stage;

/// Stand-in delays dominate, so the budget holds across machines to within this much.
const SLACK_MS: f64 = 60.0;
const SLACK: f64 = 0.05;

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub machine: BTreeMap<String, String>,
    pub uplink_mbit: u32,
    pub samples: Vec<Sample>,
}

/// The most a scenario may cost. It only ever goes down.
#[derive(Serialize, Deserialize)]
struct Limit {
    overhead_ms: f64,
    connections_after_stop: usize,
    bytes_sent: usize,
}

type Budget = BTreeMap<String, Limit>;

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

fn average(group: &[&Sample], value: impl Fn(&Sample) -> f64) -> (f64, f64) {
    mean(&group.iter().map(|s| value(s)).collect::<Vec<_>>())
}

impl Report {
    pub fn read(path: &str) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(path).map_err(|e| format!("{path}: {e}"))?)?)
    }

    fn groups(&self) -> BTreeMap<(&str, &str), Vec<&Sample>> {
        let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for sample in &self.samples {
            groups.entry((sample.scenario.as_str(), sample.variant.as_str())).or_default().push(sample);
        }
        groups
    }

    pub fn table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Milliseconds, mean of the samples.\n");
        let _ = write!(out, "| scenario | variant | n | stop to text | without recognition |");
        for stage in &Stage::ALL[1..] {
            let _ = write!(out, " {} |", stage.name());
        }
        let _ = writeln!(out, " connections | requests | KB sent | start to mic, cold / warm |");
        let _ = writeln!(out, "|{}", "---|".repeat(5 + Stage::ALL.len() - 1 + 4));
        for ((scenario, variant), group) in self.groups() {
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
        self.differences(&mut out);
        out
    }

    /// Variants taken in the same run share conditions sample by sample, so compare them in pairs.
    fn differences(&self, out: &mut String) {
        let groups = self.groups();
        let Some(base) = self.samples.iter().map(|s| s.variant.as_str()).min_by_key(|v| (*v != "base", *v)) else { return };
        let mut title = false;
        for ((scenario, variant), group) in &groups {
            let Some(before) = groups.get(&(*scenario, base)).filter(|_| *variant != base) else { continue };
            let pairs: Vec<f64> = group.iter().filter_map(|s| {
                let twin = before.iter().find(|b| b.index == s.index)?;
                Some(s.overhead_ms() - twin.overhead_ms())
            }).collect();
            if !title {
                let _ = writeln!(out, "\nChange from {base}, without recognition, paired by sample, with the 95% interval:\n");
                title = true;
            }
            let (change, spread) = mean(&pairs);
            let _ = writeln!(out, "- {scenario}, {variant}: {change:+.0} ± {spread:.0} ms");
        }
    }

    fn limits(&self, variant: Option<&str>) -> Result<Budget> {
        let mut budget = Budget::new();
        for ((scenario, name), group) in self.groups() {
            if variant.is_some_and(|v| v != name) {
                continue;
            }
            let mut indices: Vec<_> = group.iter().map(|s| s.index).collect();
            indices.sort();
            if !indices.into_iter().eq(0..SAMPLES) || group.iter().filter(|s| s.cold).count() != LANES {
                return Err(format!("{scenario}: the budget needs {SAMPLES} samples from {LANES} lanes").into());
            }
            let limit = Limit {
                overhead_ms: average(&group, Sample::overhead_ms).0.round(),
                connections_after_stop: group.iter().map(|s| s.connections_after_stop).max().unwrap_or(0),
                bytes_sent: group.iter().map(|s| s.bytes_sent).max().unwrap_or(0),
            };
            if budget.insert(scenario.to_owned(), limit).is_some() {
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
            let allowed = limit.overhead_ms + SLACK_MS.max(limit.overhead_ms * SLACK);
            if now.overhead_ms > allowed {
                slips.push(format!("{scenario}: {:.0} ms without recognition; the budget is {:.0} and allows {allowed:.0}",
                                   now.overhead_ms, limit.overhead_ms));
            }
            if now.connections_after_stop > limit.connections_after_stop {
                slips.push(format!("{scenario}: {} connections after stop; the budget is {}",
                                   now.connections_after_stop, limit.connections_after_stop));
            }
            if now.bytes_sent > limit.bytes_sent {
                slips.push(format!("{scenario}: {} bytes sent; the budget is {}", now.bytes_sent, limit.bytes_sent));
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
            let limit = budget.entry(scenario).or_insert(Limit { ..now });
            limit.overhead_ms = limit.overhead_ms.min(now.overhead_ms);
            limit.connections_after_stop = limit.connections_after_stop.min(now.connections_after_stop);
            limit.bytes_sent = limit.bytes_sent.min(now.bytes_sent);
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
        Report { machine: BTreeMap::new(), uplink_mbit: 40, samples: (0..SAMPLES).map(|index| Sample { index, cold: index < LANES, ..sample.clone() }).collect() }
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
}
