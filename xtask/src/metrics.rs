//! The measured runs the docs site quotes, and the snapshots it quotes them from.
//!
//! The docs pages do not carry numbers in their text: they read them at build time from committed
//! results, through `web/src/lib/metrics/`. Two kinds of result exist:
//!
//! - benchmark runs, `bench/results/<date>-<commit>/` (written by `bench-lt`);
//! - coverage snapshots, `metrics/coverage/<date>-<commit>/<lang>.json` (written by
//!   `coverage --record`): the totals of one language's comparison with LanguageTool, and its
//!   gaps and false positives by cause.
//!
//! `metrics/docs.json` names the benchmark run and the coverage snapshot the pages report as
//! current. `docs-metrics` sets it, so moving the docs to a new run is one command and no edit to
//! any page.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::{Value, json};

/// The pin: which runs the docs report as current.
pub const PIN: &str = "metrics/docs.json";
/// Where `coverage --record` writes its snapshots.
pub const COVERAGE_DIR: &str = "metrics/coverage";
/// Where `bench-lt` writes its runs.
pub const BENCH_DIR: &str = "bench/results";

/// The commit and date a measurement belongs to.
pub struct Stamp {
    /// `YYYY-MM-DD`, local time.
    pub date: String,
    /// The short commit hash, with `-dirty` when tracked files differ from it.
    pub commit: String,
}

impl Stamp {
    /// The current checkout's stamp.
    pub fn now() -> Self {
        let dirty = !output("git", &["status", "--porcelain", "--untracked-files=no"]).is_empty();
        let commit = output("git", &["rev-parse", "--short", "HEAD"]);
        Self {
            date: output("date", &["+%F"]),
            commit: if dirty {
                format!("{commit}-dirty")
            } else {
                commit
            },
        }
    }

    /// The results directory name, `<date>-<commit>`.
    pub fn id(&self) -> String {
        format!("{}-{}", self.date, self.commit)
    }
}

/// Run `cmd args` and return its stdout and stderr, trimmed (empty if it cannot run).
pub fn output(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .map_or_else(
            |_| String::new(),
            |o| {
                let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
                s.push_str(&String::from_utf8_lossy(&o.stderr));
                s.trim().to_owned()
            },
        )
}

/// Write one language's coverage totals, and the `breakdowns` named beside them (the gap and
/// false-positive causes), to `metrics/coverage/<date>-<commit>/<lang>.json`.
pub fn record_coverage(
    code: &str,
    lt_version: &str,
    totals: &impl Serialize,
    breakdowns: &[(&str, Value)],
) -> Result<PathBuf> {
    let stamp = Stamp::now();
    if stamp.commit.ends_with("-dirty") {
        eprintln!(
            "warning: recording coverage from a checkout with uncommitted changes ({}); the docs \
             cannot point a reader at the code that produced it",
            stamp.commit
        );
    }
    let dir = Path::new(COVERAGE_DIR).join(stamp.id());
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{code}.json"));
    let mut snapshot = json!({
        "language": code,
        "commit": stamp.commit,
        "date": stamp.date,
        "time": output("date", &["--iso-8601=seconds"]),
        "languagetool": lt_version,
        "totals": totals,
    });
    for (name, value) in breakdowns {
        snapshot[*name] = value.clone();
    }
    std::fs::write(&path, serde_json::to_string_pretty(&snapshot)? + "\n")?;
    Ok(path)
}

/// Point the docs at a benchmark run and/or a coverage snapshot (`latest` = the newest one), and
/// print what they now report.
pub fn pin(bench: Option<&str>, coverage: Option<&str>) -> Result<()> {
    let mut pinned: Value = match std::fs::read_to_string(PIN) {
        Ok(s) => serde_json::from_str(&s).with_context(|| format!("parsing {PIN}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e).with_context(|| format!("reading {PIN}")),
    };
    if let Some(id) = bench {
        pinned["bench"] = resolve(BENCH_DIR, id, "summary.json")?.into();
    }
    if let Some(id) = coverage {
        pinned["coverage"] = resolve(COVERAGE_DIR, id, "")?.into();
    }
    for (key, dir, file) in [
        ("bench", BENCH_DIR, "summary.json"),
        ("coverage", COVERAGE_DIR, ""),
    ] {
        let Some(id) = pinned[key].as_str() else {
            bail!("{PIN} names no {key} run; pass --{key} <id|latest>");
        };
        // Re-check what was pinned before, too: a deleted run must not pass silently.
        resolve(dir, id, file)?;
        println!("{key}: {dir}/{id}");
    }
    std::fs::write(PIN, serde_json::to_string_pretty(&pinned)? + "\n")?;
    Ok(())
}

/// The run `id` under `dir`, checked to exist (and to hold `file`, when given); `latest` is the
/// newest by the date in its name, ties broken by modification time.
fn resolve(dir: &str, id: &str, file: &str) -> Result<String> {
    if id == "latest" {
        let mut runs = runs(dir, file)?;
        runs.sort_by(|a, b| (&a.0[..10], a.1).cmp(&(&b.0[..10], b.1)));
        return runs
            .pop()
            .map(|(name, _)| name)
            .ok_or_else(|| anyhow::anyhow!("no runs in {dir}/"));
    }
    let path = Path::new(dir).join(id);
    if !path.join(file).exists() {
        let known: Vec<String> = runs(dir, file)?.into_iter().map(|(n, _)| n).collect();
        bail!("no run {id:?} in {dir}/ (known: {})", known.join(", "));
    }
    Ok(id.to_owned())
}

/// Every complete run directory under `dir` with its modification time.
fn runs(dir: &str, file: &str) -> Result<Vec<(String, std::time::SystemTime)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {dir}/"))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // `<date>-<commit>`: the date is the first ten characters.
        if name.len() > 11 && entry.path().join(file).exists() {
            out.push((name, entry.metadata()?.modified()?));
        }
    }
    Ok(out)
}
