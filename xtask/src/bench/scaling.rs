//! How check time and memory grow with the length of the text.
//!
//! For each size in [`SIZES`] (characters), [`SAMPLES`] texts are built from the corpus's own
//! sentences, each starting at another point of it and running on until it reaches the size, and
//! written to `scaling/<lang>/size-<n>.jsonl`. Every checker then checks one size per process
//! (so the process's peak memory belongs to that size), [`super::Measure::repeats`] processes per
//! size, with as many unmeasured and measured passes as [`passes`] gives for the size. `scaling.json` holds, per
//! checker, language and size: the time per check (median and range over the samples' per-text
//! medians across repeats), the process's peak resident memory and its growth from loading to the
//! peak (median and range over repeats).

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use serde_json::{Value, json};

use super::summary::spread;

/// Text sizes, in characters.
pub const SIZES: [usize; 5] = [250, 1_000, 4_000, 16_000, 64_000];
/// Texts per size.
pub const SAMPLES: usize = 3;
/// Characters of text checked before measuring, per process, whatever the size: a JVM compiles
/// LanguageTool's code only after it has run for a while, so one pass over three short texts left
/// it cold (250 characters took 28.8 ms against 1.4 ms per sentence warm, 2026-11-24).
const WARM_CHARS: usize = 200_000;
/// Characters of text measured per process, so short sizes get as many samples as long ones.
const MEASURE_CHARS: usize = 50_000;

/// Warm-up and measured passes for texts of `size` characters: enough passes over the
/// [`SAMPLES`] texts to cover [`WARM_CHARS`] and [`MEASURE_CHARS`], at least 1 and 2.
pub fn passes(size: usize) -> (usize, usize) {
    let per_pass = size * SAMPLES;
    (
        WARM_CHARS.div_ceil(per_pass).max(1),
        MEASURE_CHARS.div_ceil(per_pass).max(2),
    )
}

/// Write the scaling corpora for one language from its benchmark corpus's sentences.
pub fn prepare(dir: &Path, code: &str) -> Result<()> {
    let sentences: Vec<String> = std::fs::read_to_string(dir.join(code).join("corpus.jsonl"))?
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["kind"] == "sentence")
        .filter_map(|v| v["text"].as_str().map(str::to_owned))
        .collect();
    anyhow::ensure!(
        !sentences.is_empty(),
        "{code}: no sentences to build scaling texts from"
    );
    let out = dir.join("scaling").join(code);
    std::fs::create_dir_all(&out)?;
    for size in SIZES {
        let mut lines = String::new();
        for k in 0..SAMPLES {
            let mut text = String::new();
            let mut i = k * sentences.len() / SAMPLES;
            while text.chars().count() < size {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&sentences[i % sentences.len()]);
                i += 1;
            }
            let id = format!("size-{size}-{k}");
            writeln!(
                lines,
                "{}",
                json!({"id": id, "kind": format!("size-{size}"), "text": text})
            )?;
        }
        std::fs::write(out.join(format!("size-{size}.jsonl")), lines)?;
    }
    Ok(())
}

/// The raw result files' name for one checker, size and repeat.
pub fn result_name(checker: &str, size: usize, repeat: usize) -> String {
    format!("{checker}.size-{size}.r{repeat}.json")
}

/// Summarise `scaling/<lang>/` for every language into `scaling.json`.
pub fn summarise(dir: &Path, langs: &[String]) -> Result<()> {
    let mut rows = Vec::new();
    for code in langs {
        let base = dir.join("scaling").join(code);
        if !base.is_dir() {
            continue;
        }
        for checker in super::summary::CHECKERS {
            for size in SIZES {
                let results: Vec<Value> = (0..)
                    .map(|r| base.join(result_name(checker, size, r)))
                    .take_while(|p| p.is_file())
                    .map(|p| Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?))
                    .collect::<Result<_>>()?;
                if results.is_empty() {
                    continue;
                }
                let mib = 1_048_576.0;
                let times: Vec<f64> = results
                    .iter()
                    .flat_map(|r| r["texts"].as_array().cloned().unwrap_or_default())
                    .filter_map(|t| t["median_ns"].as_f64())
                    .map(|t| t / 1e6)
                    .collect();
                let field = |r: &Value, f: &str| r[f].as_f64().unwrap_or(f64::NAN);
                let peak = results
                    .iter()
                    .map(|r| field(r, "peak_rss_bytes") / mib)
                    .collect();
                let growth = results
                    .iter()
                    .map(|r| (field(r, "peak_rss_bytes") - field(r, "ready_rss_bytes")) / mib)
                    .collect();
                rows.push(json!({
                    "language": code,
                    "checker": checker,
                    "size": size,
                    "repeats": results.len(),
                    "time_ms": spread(times),
                    "peak_rss_mib": spread(peak),
                    "rss_growth_mib": spread(growth),
                }));
            }
        }
    }
    std::fs::write(
        dir.join("scaling.json"),
        serde_json::to_string_pretty(&rows)?,
    )?;
    Ok(())
}
