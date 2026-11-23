//! Time Harper on a corpus, for `cargo xtask bench` (the benchmark against `LanguageTool`).
//!
//! Usage: `harper_worker <lang> <corpus.jsonl> <warmup passes> <measured passes>`.
//!
//! Speaks the protocol of `crates/rusty-lang-tool/examples/bench_worker.rs`: prints
//! `{"ready": true}` once the dictionary and the linter are built, then one JSON object with the
//! per-text latency, per-pass totals per kind, matches per text and the RSS figures. Each text is
//! one check: a `Document` is built for it and linted on this thread.
//!
//! Harper API used, all in `harper-core` 3.2.0 (paths within the crate):
//! - `FstDictionary::curated` (`src/spell/fst_dictionary.rs:51`): the curated dictionary.
//! - `LintGroup::new_curated` (`src/linting/lint_group/mod.rs:600`): the curated lint group with
//!   the default (curated) configuration, `StructuredConfig::curated()` applied at line 1053.
//! - `Document::new` (`src/document.rs:54`) with `PlainEnglish` (`src/parsers/`): lexes and parses
//!   the text and tags it with the dictionary, as `Document::new_curated` (`src/document.rs:62`)
//!   does with the curated one.
//! - `Linter::lint` for `LintGroup` (`src/linting/lint_group/mod.rs:1167`): all enabled linters.
//!
//! The group includes Harper's spell checker (`SpellCheck`), so it is comparable to checkers that
//! report misspellings. Harper has no other languages, so only `en` is accepted.
#![warn(clippy::pedantic)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::time::Instant;

use harper_core::linting::{LintGroup, Linter};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::FstDictionary;
use harper_core::{Dialect, Document};
use serde_json::{Value, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let [_, lang, corpus, warmup, passes] = args.as_slice() else {
        return Err("usage: harper_worker <lang> <corpus.jsonl> <warmup> <passes>".into());
    };
    if lang != "en" {
        return Err(format!("harper supports only `en`, not `{lang}`").into());
    }
    let (warmup, passes): (usize, usize) = (warmup.parse()?, passes.parse()?);
    let corpus: Vec<Value> = std::fs::read_to_string(corpus)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let field = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let texts: Vec<String> = corpus.iter().map(|v| field(v, "text")).collect();
    let kinds: Vec<String> = corpus.iter().map(|v| field(v, "kind")).collect();

    let dictionary = FstDictionary::curated();
    let mut linter = LintGroup::new_curated(dictionary.clone(), Dialect::American);
    let load_ns = t0.elapsed().as_nanos();
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", json!({"ready": true}))?;
    out.flush()?;
    let ready_rss_bytes = proc_status_bytes("VmRSS:");

    let mut check = |text: &str| {
        let document = Document::new(text, &PlainEnglish, &*dictionary);
        linter.lint(&document).len()
    };
    let first = Instant::now();
    check(texts.first().map_or("", String::as_str));
    let first_check_ns = first.elapsed().as_nanos();

    let mut warm_ns = vec![vec![0u128; texts.len()]; warmup];
    let mut ns = vec![vec![0u128; texts.len()]; passes];
    let mut matches = vec![0usize; texts.len()];
    for p in 0..warmup + passes {
        for (i, text) in texts.iter().enumerate() {
            let s = Instant::now();
            let found = check(text);
            let elapsed = s.elapsed().as_nanos();
            if let Some(m) = p.checked_sub(warmup) {
                ns[m][i] = elapsed;
                matches[i] = found;
            } else if let Some(row) = warm_ns.get_mut(p) {
                row[i] = elapsed;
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
    let totals = |rows: &[Vec<u128>]| -> Vec<BTreeMap<String, u128>> {
        rows.iter()
            .map(|row| {
                let mut by_kind = BTreeMap::new();
                for (kind, t) in kinds.iter().zip(row) {
                    *by_kind.entry(kind.clone()).or_default() += t;
                }
                by_kind
            })
            .collect()
    };
    writeln!(
        out,
        "{}",
        json!({
            "checker": "harper",
            "language": lang,
            "load_ns": load_ns,
            "first_check_ns": first_check_ns,
            "texts": per_text,
            "pass_ns": totals(&ns),
            "warmup_pass_ns": totals(&warm_ns),
            "ready_rss_bytes": ready_rss_bytes,
            "peak_rss_bytes": proc_status_bytes("VmHWM:"),
        })
    )?;
    Ok(())
}

/// A `kB` field of `/proc/self/status` (`VmRSS:` or `VmHWM:`) in bytes; `None` elsewhere.
fn proc_status_bytes(key: &str) -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix(key))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()
        .map(|kb| kb * 1024)
}
