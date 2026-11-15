
use serde_json::{Value, json};

pub type Ticks = Vec<[u64; 2]>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub cores: Ticks,
    pub own: u64,
}

pub struct Sampler {
    first: Reading,
}

impl Sampler {
    pub fn start() -> Option<Self> {
        Some(Self { first: read()? })
    }
    pub fn usage(self) -> Option<Value> {
        Some(json!(percentages(&self.first, &read()?)))
    }
}

pub fn percentages(before: &Reading, after: &Reading) -> Vec<f64> {
    let cores = before.cores.len().max(1) as f64;
    let own = after.own.saturating_sub(before.own) as f64 / cores;
    before
        .cores
        .iter()
        .zip(&after.cores)
        .map(|(before, after)| {
            let total = after[1].saturating_sub(before[1]);
            let busy = after[0].saturating_sub(before[0]).min(total);
            if total == 0 {
                0.0
            } else {
                (busy as f64 - own).max(0.0) * 100.0 / total as f64
            }
        })
        .collect()
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_proc_stat(body: &str) -> Ticks {
    body.lines()
        .filter_map(|line| {
            let (core, counters) = line.split_once(char::is_whitespace)?;
            if core.strip_prefix("cpu")?.parse::<usize>().is_err() {
                return None;
            }
            let mut ticks = counters
                .split_whitespace()
                .map(|value| value.parse().unwrap_or(0));
            let (user, nice, system, idle, wait, irq, softirq, steal) = (
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
                ticks.next()?,
            );
            let idle = idle + wait;
            let busy = user + nice + system + irq + softirq + steal;
            Some([busy, busy + idle])
        })
        .collect()
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_own_ticks(body: &str) -> u64 {
    let rest = body.rsplit_once(')').map(|(_, rest)| rest).unwrap_or(body);
    let fields: Vec<u64> = rest
        .split_whitespace()
        .map(|value| value.parse().unwrap_or(0))
        .collect();
    [11, 12, 13, 14]
        .into_iter()
        .map(|index| fields.get(index).copied().unwrap_or(0))
        .sum()
}

fn read() -> Option<Reading> {
    platform().filter(|reading| !reading.cores.is_empty())
}

#[cfg(target_os = "macos")]
fn platform() -> Option<Reading> {
    Some(Reading {
        cores: super::macos::cpu_ticks()?,
        own: super::macos::own_cpu_ticks().unwrap_or(0),
    })
}

#[cfg(target_os = "linux")]
fn platform() -> Option<Reading> {
    Some(Reading {
        cores: parse_proc_stat(&std::fs::read_to_string("/proc/stat").ok()?),
        own: parse_own_ticks(&std::fs::read_to_string("/proc/self/stat").ok()?),
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform() -> Option<Reading> {
    None
}

#[cfg(test)]
#[path = "../../tests/unit/collect/cpu.rs"]
mod tests;
