//! Time the native library on a corpus, for `cargo xtask bench` (the benchmark against
//! LanguageTool).
//!
//! Usage: `bench_worker <resources dir> <lang> <corpus.jsonl> <warmup passes> <measured passes>`.
//!
//! The counterpart of `tools/lt-probe/LtBench.java`, with the same protocol: prints
//! `{"ready": true}` once the language is loaded (the caller times spawn-to-ready), then one JSON
//! object with per-text latency (median over the measured passes, ns), each pass's total time per
//! kind, matches per text, and the peak RSS (`VmHWM`). Each text is one `Checker::check` call on
//! this thread.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::time::Instant;

use rusty_lang_tool::Checker;
use serde_json::{Value, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let [_, resources, lang, corpus, warmup, passes] = args.as_slice() else {
        return Err(
            "usage: bench_worker <resources> <lang> <corpus.jsonl> <warmup> <passes>".into(),
        );
    };
    let (warmup, passes): (usize, usize) = (warmup.parse()?, passes.parse()?);
    let corpus: Vec<Value> = std::fs::read_to_string(corpus)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let field = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let texts: Vec<String> = corpus.iter().map(|v| field(v, "text")).collect();
    let kinds: Vec<String> = corpus.iter().map(|v| field(v, "kind")).collect();

    let checker = Checker::from_resources(resources)?;
    checker.load(lang)?;
    let load_ns = t0.elapsed().as_nanos();
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", json!({"ready": true}))?;
    out.flush()?;

    let first = Instant::now();
    checker.check(texts.first().map_or("", String::as_str))?;
    let first_check_ns = first.elapsed().as_nanos();

    let mut ns = vec![vec![0u128; texts.len()]; passes];
    let mut matches = vec![0usize; texts.len()];
    for p in 0..warmup + passes {
        for (i, text) in texts.iter().enumerate() {
            let s = Instant::now();
            let found = checker.check(text)?.diagnostics.len();
            let elapsed = s.elapsed().as_nanos();
            if let Some(row) = p.checked_sub(warmup).and_then(|m| ns.get_mut(m)) {
                row[i] = elapsed;
                matches[i] = found;
            }
        }
    }

    let per_text: Vec<Value> = (0..texts.len())
        .map(|i| {
            let mut col: Vec<u128> = ns.iter().map(|row| row[i]).collect();
            col.sort_unstable();
            json!({
                "id": field(&corpus[i], "id"),
                "kind": kinds[i],
                "median_ns": col.get(passes / 2).copied().unwrap_or(0),
                "matches": matches[i],
            })
        })
        .collect();
    let pass_ns: Vec<BTreeMap<&str, u128>> = ns
        .iter()
        .map(|row| {
            let mut totals = BTreeMap::new();
            for (kind, t) in kinds.iter().zip(row) {
                *totals.entry(kind.as_str()).or_default() += t;
            }
            totals
        })
        .collect();
    writeln!(
        out,
        "{}",
        json!({
            "checker": "rusty-lang-tool",
            "language": lang,
            "load_ns": load_ns,
            "first_check_ns": first_check_ns,
            "texts": per_text,
            "pass_ns": pass_ns,
            "peak_rss_bytes": vm_hwm(),
        })
    )?;
    Ok(())
}

/// Peak resident set size from `/proc/self/status` (`VmHWM`, in kB), in bytes; `None` elsewhere.
fn vm_hwm() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()
        .map(|kb| kb * 1024)
}
