//! Time the native library on a corpus, for `cargo xtask bench` (the benchmark against
//! LanguageTool).
//!
//! Usage: `bench_worker <resources dir> <lang> <corpus.jsonl> <warmup passes> <measured passes>`.
//!
//! The counterpart of `tools/lt-probe/LtBench.java`, with the same protocol: prints
//! `{"ready": true}` once the language is loaded (the caller times spawn-to-ready), then one JSON
//! object with per-text latency (median over the measured passes, ns), each pass's total time per
//! kind (the warm-up passes too, the first of them cold), matches per text, the resident memory
//! right after loading (`VmRSS`) and the peak (`VmHWM`). Each text is one `Checker::check` call on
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
    let ready_rss = proc_status_bytes("VmRSS:");
    writeln!(out, "{}", json!({"ready": true}))?;
    out.flush()?;

    let first = Instant::now();
    checker.check(texts.first().map_or("", String::as_str))?;
    let first_check_ns = first.elapsed().as_nanos();

    // Every pass, warm-up passes first; per text, the matches of the last pass.
    let mut all = vec![vec![0u128; texts.len()]; warmup + passes];
    let mut matches = vec![0usize; texts.len()];
    for row in &mut all {
        for (i, text) in texts.iter().enumerate() {
            let s = Instant::now();
            matches[i] = checker.check(text)?.diagnostics.len();
            row[i] = s.elapsed().as_nanos();
        }
    }
    let (cold_and_warmup, ns) = all.split_at(warmup);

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
    let totals = |rows: &[Vec<u128>]| -> Vec<BTreeMap<String, u128>> {
        rows.iter()
            .map(|row| {
                let mut totals = BTreeMap::new();
                for (kind, t) in kinds.iter().zip(row) {
                    *totals.entry(kind.clone()).or_default() += t;
                }
                totals
            })
            .collect()
    };
    writeln!(
        out,
        "{}",
        json!({
            "checker": "rusty-lang-tool",
            "language": lang,
            "load_ns": load_ns,
            "first_check_ns": first_check_ns,
            "texts": per_text,
            "pass_ns": totals(ns),
            "warmup_pass_ns": totals(cold_and_warmup),
            "ready_rss_bytes": ready_rss,
            "peak_rss_bytes": proc_status_bytes("VmHWM:"),
        })
    )?;
    Ok(())
}

/// A memory field of `/proc/self/status` (`VmRSS:`, `VmHWM:`, in kB) in bytes; `None` elsewhere.
fn proc_status_bytes(field: &str) -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix(field))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()
        .map(|kb| kb * 1024)
}
