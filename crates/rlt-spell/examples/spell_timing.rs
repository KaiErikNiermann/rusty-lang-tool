//! Time `rlt-spell` on the spell probe's lists: artifact load, `is_misspelled` per word and
//! `multitoken_suggestions` per phrase (median and p95).
//!
//! Run from the repository root, after `just build-spell <lang>` and `just spell-probe <lang>`:
//!
//! ```text
//! cargo run --release -p rlt-spell --example spell_timing -- de
//! ```
//!
//! Each word and phrase is timed once, in list order, after one untimed pass over the lists, so the
//! numbers are of a warm process.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rlt_spell::LtSpelling;

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let last = sorted.len().saturating_sub(1);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an index into a list of at most a few hundred thousand timings"
    )]
    let i = ((last as f64) * p).round() as usize;
    sorted.get(i).copied().unwrap_or_default()
}

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let total: Duration = times.iter().sum();
    println!(
        "{what}: n={} median={:?} p95={:?} max={:?} total={total:?}",
        times.len(),
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        times.last().copied().unwrap_or_default(),
    );
}

fn lines(path: &PathBuf) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e} (run `just spell-probe`)", path.display()))
        .lines()
        .map(|l| serde_json::from_str(l).expect("JSON line"))
        .collect()
}

fn main() {
    let lang = std::env::args().nth(1).unwrap_or_else(|| "de".to_owned());
    let artifact = PathBuf::from(format!("resources/{lang}/spell.rkyv"));
    let bytes = std::fs::read(&artifact).unwrap_or_else(|e| {
        panic!(
            "{}: {e} (run `just build-spell {lang}`)",
            artifact.display()
        )
    });
    let start = Instant::now();
    let spell = LtSpelling::from_bytes(&bytes).expect("artifact loads");
    println!("{lang}: load {:?} ({} bytes)", start.elapsed(), bytes.len());

    let probe = PathBuf::from(format!("target/spell-probe/{lang}"));
    let words: Vec<String> = lines(&probe.join("words.in.jsonl"))
        .iter()
        .map(|v| v["w"].as_str().expect("w").to_owned())
        .collect();
    let phrases: Vec<(String, bool)> = lines(&probe.join("phrases.in.jsonl"))
        .iter()
        .map(|v| {
            (
                v["p"].as_str().expect("p").to_owned(),
                v["a"].as_bool().expect("a"),
            )
        })
        .collect();

    let mut sink = 0usize;
    for w in &words {
        sink += usize::from(spell.is_misspelled(w));
    }
    for (p, a) in &phrases {
        sink += spell.multitoken_suggestions(p, *a).len();
    }

    let word_times = words
        .iter()
        .map(|w| {
            let t = Instant::now();
            sink += usize::from(std::hint::black_box(spell.is_misspelled(w)));
            t.elapsed()
        })
        .collect();
    report("is_misspelled", word_times);
    let phrase_times = phrases
        .iter()
        .map(|(p, a)| {
            let t = Instant::now();
            sink += std::hint::black_box(spell.multitoken_suggestions(p, *a)).len();
            t.elapsed()
        })
        .collect();
    report("multitoken_suggestions", phrase_times);
    std::hint::black_box(sink);
}
