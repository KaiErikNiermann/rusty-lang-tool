//! Running a worker process: waiting for idle CPUs, timing spawn-to-ready, reading its result.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use super::{IDLE_WAIT_S, MAX_BUSY};

/// Fraction of all CPU time spent busy over the next second (`/proc/stat`, every core counted).
fn busy_fraction() -> Result<f64> {
    let sample = || -> Result<(u64, u64)> {
        let stat = std::fs::read_to_string("/proc/stat")?;
        let fields: Vec<u64> = stat
            .lines()
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .skip(1)
            .filter_map(|f| f.parse().ok())
            .collect();
        // user nice system idle iowait irq softirq steal ...: idle and iowait are not busy.
        let idle = fields.get(3).copied().unwrap_or(0) + fields.get(4).copied().unwrap_or(0);
        Ok((fields.iter().sum::<u64>(), idle))
    };
    let (t0, i0) = sample()?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    let (t1, i1) = sample()?;
    let total = t1.saturating_sub(t0).max(1);
    let busy = total.saturating_sub(i1.saturating_sub(i0));
    // Jiffies over one second are small numbers, so the conversion is exact.
    #[allow(clippy::cast_precision_loss)]
    Ok(busy as f64 / total as f64)
}

/// Wait until the machine is idle before a worker starts: other work would show up as checker
/// time. CPU use is sampled each second rather than read from the load average, which still
/// counts the previous worker for a minute after it exits.
pub(super) fn wait_idle(allow_busy: bool) -> Result<()> {
    let mut busy = busy_fraction()?;
    for _ in 0..IDLE_WAIT_S {
        if busy <= MAX_BUSY || allow_busy {
            return Ok(());
        }
        busy = busy_fraction()?;
    }
    bail!(
        "the CPUs stayed {:.0}% busy (> {:.0}%) for {IDLE_WAIT_S} s; wait for the machine to be idle or pass --allow-busy",
        busy * 100.0,
        MAX_BUSY * 100.0
    )
}

/// Spawn a worker, time spawn-to-ready, and return its result object with `ready_ns` added.
pub(super) fn run_worker(argv: &[String], stderr_log: &Path) -> Result<Value> {
    let (program, rest) = argv
        .split_first()
        .ok_or_else(|| anyhow!("empty worker command"))?;
    let start = Instant::now();
    let mut child = Command::new(program)
        .args(rest)
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(stderr_log)?)
        .spawn()
        .with_context(|| format!("spawning {program}"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut lines = BufReader::new(stdout).lines();
    let mut ready_ns = None;
    let mut result = None;
    for line in lines.by_ref() {
        let v: Value = serde_json::from_str(&line?)?;
        if v.get("ready").is_some() {
            ready_ns = Some(start.elapsed().as_nanos());
        } else {
            result = Some(v);
        }
    }
    let status = child.wait()?;
    let (Some(ready_ns), Some(mut result)) = (ready_ns, result) else {
        bail!(
            "{program} exited ({status}) without a result; see {}",
            stderr_log.display()
        );
    };
    result["ready_ns"] = json!(ready_ns);
    Ok(result)
}
