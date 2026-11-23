//! Summaries of a results directory: per checker and language, from every repeat's raw result.
//!
//! A checker's raw results are `<lang>/<checker>.r<N>.json`, one per worker process (repeat); an
//! older run's single `<lang>/<checker>.json` counts as one repeat. Figures measured once per
//! process (ready time, memory, the cold pass) are summarised as the median and range over the
//! repeats; per-text times as the median over repeats of each text's median over passes.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use super::read_corpus;

/// Every checker a results directory can hold, in the order the page shows them.
pub const CHECKERS: [&str; 4] = [
    "rusty-lang-tool",
    "languagetool",
    "languagetool-restricted",
    "harper",
];

/// The raw results of `checker` in `dir`, one per repeat, in file-name order.
pub fn repeats(dir: &Path, checker: &str) -> Result<Vec<Value>> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            // `<checker>.json` (one repeat), or `<checker>.r<N>.json`.
            let json = p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
            let stem = p.file_stem().and_then(|n| n.to_str()).unwrap_or_default();
            let repeat = stem
                .strip_prefix(checker)
                .and_then(|rest| rest.strip_prefix(".r"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            json && (stem == checker || repeat)
        })
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?))
        .collect()
}

/// Summarise every checker's results under `dir` into `summary.json` and `summary.md`; returns
/// the table.
pub fn summarise_dir(dir: &Path, langs: &[String]) -> Result<String> {
    let mut summary = Vec::new();
    for code in langs {
        let texts = read_corpus(&dir.join(code).join("corpus.jsonl"))?;
        for checker in CHECKERS {
            let results = repeats(&dir.join(code), checker)?;
            if !results.is_empty() {
                summary.push(summarise(code, checker, &results, &texts));
            }
        }
    }
    let summary = Value::Array(summary);
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    let table = table(&summary);
    std::fs::write(dir.join("summary.md"), &table)?;
    Ok(table)
}

/// The `p`th percentile (in percent) of sorted values, by nearest rank.
pub(super) fn percentile(sorted: &[f64], p: usize) -> f64 {
    let rank = (p * sorted.len())
        .div_ceil(100)
        .clamp(1, sorted.len().max(1));
    sorted.get(rank - 1).copied().unwrap_or(0.0)
}

/// `{median, min, max}` of some values (all 0 when there are none).
pub(super) fn spread(mut values: Vec<f64>) -> Value {
    values.retain(|v| v.is_finite());
    values.sort_by(f64::total_cmp);
    json!({
        "median": percentile(&values, 50),
        "min": values.first().copied().unwrap_or(0.0),
        "max": values.last().copied().unwrap_or(0.0),
    })
}

/// A field of every repeat, as f64, divided by `scale`; repeats without it are left out.
fn each(results: &[Value], field: &str, scale: f64) -> Vec<f64> {
    results
        .iter()
        .filter_map(|r| r.get(field).and_then(Value::as_f64))
        .filter(|v| *v >= 0.0)
        .map(|v| v / scale)
        .collect()
}

/// Mean time per text of `kind` in each pass of `field` (`pass_ns` or `warmup_pass_ns`), in ms,
/// from every repeat; with `first_only`, only each repeat's first such pass.
fn per_text_ms(results: &[Value], field: &str, kind: &str, n: usize, first_only: bool) -> Vec<f64> {
    #[allow(clippy::cast_precision_loss)] // a corpus has far fewer than 2^52 texts
    let n = n.max(1) as f64;
    results
        .iter()
        .flat_map(|r| {
            let passes = r[field].as_array().cloned().unwrap_or_default();
            let take = if first_only { 1 } else { passes.len() };
            passes
                .into_iter()
                .take(take)
                .filter_map(|p| p[kind].as_f64())
                .map(move |t| t / 1e6 / n)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// One summary row for a checker's repeats in one language.
fn summarise(code: &str, checker: &str, results: &[Value], texts: &[(String, usize)]) -> Value {
    let ms = 1e6;
    let mib = 1_048_576.0;
    let mut kinds = serde_json::Map::new();
    for kind in ["sentence", "paragraph"] {
        let idx: Vec<usize> = (0..texts.len()).filter(|&i| texts[i].0 == kind).collect();
        // Each text's median over passes, then the median over repeats.
        let mut lat: Vec<f64> = idx
            .iter()
            .map(|&i| {
                let mut v: Vec<f64> = results
                    .iter()
                    .filter_map(|r| r["texts"][i]["median_ns"].as_f64())
                    .map(|t| t / ms)
                    .collect();
                v.sort_by(f64::total_cmp);
                percentile(&v, 50)
            })
            .collect();
        lat.sort_by(f64::total_cmp);
        let chars: usize = idx.iter().map(|&i| texts[i].1).sum();
        #[allow(clippy::cast_precision_loss)] // far fewer than 2^52 characters
        let chars_f = chars as f64;
        let tput: Vec<f64> = results
            .iter()
            .flat_map(|r| r["pass_ns"].as_array().cloned().unwrap_or_default())
            .filter_map(|p| p[kind].as_f64())
            .map(|t| chars_f / (t / 1e9))
            .collect();
        let matches = idx
            .iter()
            .map(|&i| results[0]["texts"][i]["matches"].as_u64().unwrap_or(0))
            .sum::<u64>();
        kinds.insert(
            kind.to_owned(),
            json!({
                "texts": idx.len(),
                "chars": chars,
                "matches": matches,
                "latency_ms": {
                    "p25": percentile(&lat, 25), "p50": percentile(&lat, 50), "p75": percentile(&lat, 75),
                    "p90": percentile(&lat, 90), "p99": percentile(&lat, 99),
                    "max": lat.last().copied().unwrap_or(0.0),
                },
                "chars_per_s": spread(tput),
                // Absent in runs from before warm-up passes were recorded.
                "cold_ms_per_text": Some(per_text_ms(results, "warmup_pass_ns", kind, idx.len(), true))
                    .filter(|v| !v.is_empty())
                    .map(spread),
                "warm_ms_per_text": spread(per_text_ms(results, "pass_ns", kind, idx.len(), false)),
            }),
        );
    }
    let ready = spread(each(results, "ready_ns", ms));
    let peak = spread(each(results, "peak_rss_bytes", mib));
    let heap = each(results, "heap_used_after_gc_bytes", mib);
    let ready_rss = each(results, "ready_rss_bytes", mib);
    json!({
        "language": code,
        "checker": checker,
        "repeats": results.len(),
        "ready_ms": ready["median"],
        "ready_ms_range": [ready["min"], ready["max"]],
        "load_ms": spread(each(results, "load_ns", ms))["median"],
        "first_check_ms": spread(each(results, "first_check_ns", ms)),
        "peak_rss_mib": peak["median"],
        "peak_rss_mib_range": [peak["min"], peak["max"]],
        "ready_rss_mib": (!ready_rss.is_empty()).then(|| spread(ready_rss)),
        "heap_used_after_gc_mib": (!heap.is_empty()).then(|| spread(heap)["median"].clone()),
        "active_rules": results[0].get("active_rules_after"),
        "kinds": Value::Object(kinds),
    })
}

/// A Markdown table of the summary.
fn table(summary: &Value) -> String {
    let mut s = String::from(
        "| lang | checker | repeats | ready ms | cold ms/sentence | warm ms/sentence | sentence p50 ms | p90 | paragraph p50 ms | peak RSS MiB (range) | matches |\n|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for r in summary.as_array().into_iter().flatten() {
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        let k = &r["kinds"]["sentence"];
        let _ = writeln!(
            s,
            "| {} | {} | {} | {:.0} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.0} ({:.0}-{:.0}) | {} |",
            r["language"].as_str().unwrap_or_default(),
            r["checker"].as_str().unwrap_or_default(),
            r["repeats"],
            f(&r["ready_ms"]),
            f(&k["cold_ms_per_text"]["median"]),
            f(&k["warm_ms_per_text"]["median"]),
            f(&k["latency_ms"]["p50"]),
            f(&k["latency_ms"]["p90"]),
            f(&r["kinds"]["paragraph"]["latency_ms"]["p50"]),
            f(&r["peak_rss_mib"]),
            f(&r["peak_rss_mib_range"][0]),
            f(&r["peak_rss_mib_range"][1]),
            k["matches"],
        );
    }
    s
}
