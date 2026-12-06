//! The chunker against LanguageTool 6.8 and OpenNLP 1.9.4 on the English coverage corpus.
//!
//! Inputs, in `target/coverage/en/` (or `$RLT_CHUNK_CORPUS_DIR`), and the artifact
//! `resources/en/chunker.rkyv` (or `$RLT_CHUNK_ARTIFACT`); each test is skipped when they are absent:
//! - `opennlp-probe.jsonl`: every stage per sentence from `tools/opennlp-probe/OpenNlpProbe.java`
//!   (`just chunk-probe`), including LT's own tokens and their NNS readings at chunking time;
//! - `lt-probe.jsonl` and `outcomes.jsonl`: LT's tokens with their final chunk tags, and the example
//!   texts, from `cargo xtask coverage en`.
//!
//! Run in release mode with `--nocapture` for the agreement numbers and timings.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rlt_chunk::{EnglishChunker, LtToken};
use serde::Deserialize;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus_dir() -> PathBuf {
    std::env::var_os("RLT_CHUNK_CORPUS_DIR")
        .map_or_else(|| workspace().join("target/coverage/en"), PathBuf::from)
}

/// The chunker and its load time, or `None` (with a skip notice) without the artifact.
fn load() -> Option<(EnglishChunker, f64)> {
    let path = std::env::var_os("RLT_CHUNK_ARTIFACT").map_or_else(
        || workspace().join("resources/en/chunker.rkyv"),
        PathBuf::from,
    );
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!(
            "skip: {} not built (cargo xtask build-chunker)",
            path.display()
        );
        return None;
    };
    let start = Instant::now();
    let chunker = EnglishChunker::from_bytes(&bytes).expect("artifact loads");
    Some((chunker, start.elapsed().as_secs_f64() * 1e3))
}

fn read_lines(name: &str) -> Option<Vec<String>> {
    let path = corpus_dir().join(name);
    if let Ok(text) = std::fs::read_to_string(&path) {
        Some(text.lines().map(str::to_owned).collect())
    } else {
        eprintln!("skip: {} missing", path.display());
        None
    }
}

#[derive(Deserialize)]
struct ProbeSentence {
    id: String,
    sent: usize,
    lt_tokens: Vec<String>,
    nns: Vec<bool>,
    onlp_tokens: Vec<String>,
    pos: Vec<String>,
    raw_chunks: Vec<String>,
    filtered: Vec<Vec<String>>,
    lt_chunks: Vec<Vec<String>>,
}

/// Agreement of one stage: sentences and items (tokens) that match.
#[derive(Default)]
struct Tally {
    sentences: usize,
    sentences_ok: usize,
    items: usize,
    items_ok: usize,
}

impl Tally {
    fn add<T: PartialEq>(&mut self, ours: &[T], theirs: &[T]) -> bool {
        self.sentences += 1;
        self.items += theirs.len();
        self.items_ok += ours.iter().zip(theirs).filter(|(a, b)| a == b).count();
        let ok = ours == theirs;
        self.sentences_ok += usize::from(ok);
        ok
    }

    fn line(&self, name: &str) -> String {
        format!(
            "{name}: sentences {}/{} tokens {}/{}",
            self.sentences_ok, self.sentences, self.items_ok, self.items
        )
    }

    fn exact(&self) -> bool {
        self.sentences_ok == self.sentences && self.items_ok == self.items
    }
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let i = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[i]
}

#[test]
fn every_stage_matches_opennlp_and_languagetool() {
    let Some((chunker, load_ms)) = load() else {
        return;
    };
    let Some(lines) = read_lines("opennlp-probe.jsonl") else {
        return;
    };
    let mut stages: [(&str, Tally); 5] = [
        ("tokens", Tally::default()),
        ("pos", Tally::default()),
        ("raw chunks", Tally::default()),
        ("filtered", Tally::default()),
        ("lt chunks", Tally::default()),
    ];
    let mut times = Vec::with_capacity(lines.len());
    let mut shown = 0;
    for line in &lines {
        let s: ProbeSentence = serde_json::from_str(line).expect("probe line parses");
        let tokens: Vec<LtToken<'_>> = s
            .lt_tokens
            .iter()
            .zip(&s.nns)
            .map(|(text, &has_nns)| LtToken { text, has_nns })
            .collect();
        let start = Instant::now();
        let a = chunker.analyze(&tokens);
        times.push(start.elapsed().as_secs_f64() * 1e6);
        let ok = [
            stages[0].1.add(&a.onlp_tokens, &s.onlp_tokens),
            stages[1].1.add(
                &a.pos_tags,
                &s.pos.iter().map(String::as_str).collect::<Vec<_>>(),
            ),
            stages[2].1.add(
                &a.raw_chunks,
                &s.raw_chunks.iter().map(String::as_str).collect::<Vec<_>>(),
            ),
            stages[3].1.add(
                &a.filtered,
                &s.filtered
                    .iter()
                    .map(|t| t.iter().map(String::as_str).collect())
                    .collect::<Vec<Vec<&str>>>(),
            ),
            stages[4].1.add(
                &a.lt_chunks,
                &s.lt_chunks
                    .iter()
                    .map(|t| t.iter().map(String::as_str).collect())
                    .collect::<Vec<Vec<&str>>>(),
            ),
        ];
        if ok.contains(&false) && shown < 5 {
            shown += 1;
            eprintln!(
                "mismatch in {} sentence {}: {ok:?}\n  ours:   {:?} {:?} {:?}\n  theirs: {:?} {:?} {:?}",
                s.id,
                s.sent,
                a.onlp_tokens,
                a.pos_tags,
                a.raw_chunks,
                s.onlp_tokens,
                s.pos,
                s.raw_chunks
            );
        }
    }
    times.sort_by(f64::total_cmp);
    for (name, tally) in &stages {
        eprintln!("{}", tally.line(name));
    }
    eprintln!(
        "load {load_ms:.1} ms; per sentence median {:.1} us, p95 {:.1} us, max {:.1} us over {}",
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        times.last().copied().unwrap_or(0.0),
        times.len()
    );
    for (name, tally) in &stages {
        assert!(tally.exact(), "{}", tally.line(name));
    }
}

#[derive(Deserialize)]
struct LtProbeToken {
    text: String,
    readings: Vec<(Option<String>, Option<String>)>,
    chunks: Vec<String>,
}

#[derive(Deserialize)]
struct LtProbeLine {
    tokens: Vec<LtProbeToken>,
}

#[derive(Deserialize)]
struct Outcome {
    text: String,
}

/// Bytes of `rest` that spell `token`, if it starts there. LT's word tokenizer turns "’" into "'"
/// in contractions ("’re" becomes "'re") but not elsewhere, so either may stand for "'".
fn spelled_at(rest: &str, token: &str) -> Option<usize> {
    let mut used = 0;
    let mut text = rest.chars();
    for want in token.chars() {
        let got = text.next()?;
        if got != want && !(want == '\'' && got == '\u{2019}') {
            return None;
        }
        used += got.len_utf8();
    }
    Some(used)
}

/// LT's sentences of one example with the whitespace between tokens restored from the text, each
/// whitespace character as its own token; `None` when the tokens do not spell the text.
fn reconstruct<'t>(
    text: &str,
    tokens: &'t [LtProbeToken],
) -> Option<Vec<Vec<(String, &'t LtProbeToken)>>> {
    let mut sentences: Vec<Vec<(String, &'t LtProbeToken)>> = Vec::new();
    let mut rest = text;
    for t in tokens {
        let is_start = t.text.is_empty()
            && t.readings
                .iter()
                .any(|r| r.1.as_deref() == Some("SENT_START"));
        if is_start {
            sentences.push(Vec::new());
            continue;
        }
        let sentence = sentences.last_mut()?;
        if t.text.trim().is_empty() {
            // A whitespace token the probe kept; the text supplies whitespace below.
            continue;
        }
        let used = loop {
            if let Some(used) = spelled_at(rest, &t.text) {
                break used;
            }
            let c = rest.chars().next().filter(|c| c.is_whitespace())?;
            sentence.push((c.to_string(), t));
            rest = &rest[c.len_utf8()..];
        };
        sentence.push((t.text.clone(), t));
        rest = &rest[used..];
    }
    Some(sentences)
}

/// Compares our chunk tags with LT's final ones on one rebuilt sentence.
fn compare(
    chunker: &EnglishChunker,
    sentence: &[(String, &LtProbeToken)],
    nns: &[bool],
    tally: &mut Tally,
) {
    let input: Vec<LtToken<'_>> = sentence
        .iter()
        .zip(nns)
        .map(|((text, _), &has_nns)| LtToken { text, has_nns })
        .collect();
    let ours = chunker.chunk(&input);
    let (ours, theirs): (Vec<Vec<&str>>, Vec<Vec<&str>>) = sentence
        .iter()
        .zip(&ours)
        .filter(|((text, t), _)| text == &t.text)
        .map(|((_, t), tags)| (tags.clone(), t.chunks.iter().map(String::as_str).collect()))
        .unzip();
    tally.add(&ours, &theirs);
}

/// Against LT's final chunk tags in `lt-probe.jsonl`, with the input rebuilt as an engine without
/// LT would have it: whitespace tokens from the example text, one per whitespace character.
///
/// NNS readings come from two places. The readings `lt-probe.jsonl` holds are those left after
/// disambiguation, while LT's filter reads them before (the chunker runs in
/// `getRawAnalyzedSentence`, JLanguageTool.java:1802-1808), so that comparison is reported but not
/// required to be exact. With the readings before disambiguation, from `opennlp-probe.jsonl`, every
/// rebuilt sentence must agree.
#[test]
fn final_tags_match_languagetool_probe() {
    let Some((chunker, _)) = load() else {
        return;
    };
    let (Some(probe), Some(outcomes)) =
        (read_lines("lt-probe.jsonl"), read_lines("outcomes.jsonl"))
    else {
        return;
    };
    assert_eq!(probe.len(), outcomes.len(), "one probe line per example");
    // Pre-disambiguation NNS of the non-whitespace tokens, by (example, sentence).
    let raw_nns: HashMap<(String, usize), Vec<(String, bool)>> = read_lines("opennlp-probe.jsonl")
        .unwrap_or_default()
        .iter()
        .map(|l| {
            let s: ProbeSentence = serde_json::from_str(l).expect("probe line parses");
            let words = s
                .lt_tokens
                .into_iter()
                .zip(s.nns)
                .filter(|(t, _)| !t.trim().is_empty())
                .collect();
            ((s.id, s.sent), words)
        })
        .collect();
    let (mut after, mut before) = (Tally::default(), Tally::default());
    let mut unbuilt = 0;
    for (id, (p, o)) in probe.iter().zip(&outcomes).enumerate() {
        let p: LtProbeLine = serde_json::from_str(p).expect("lt-probe line parses");
        let o: Outcome = serde_json::from_str(o).expect("outcome line parses");
        let Some(rebuilt) = reconstruct(&o.text, &p.tokens) else {
            unbuilt += 1;
            continue;
        };
        for (k, sentence) in rebuilt.iter().enumerate() {
            let nns_after: Vec<bool> = sentence
                .iter()
                .map(|(text, t)| {
                    text == &t.text && t.readings.iter().any(|r| r.1.as_deref() == Some("NNS"))
                })
                .collect();
            compare(&chunker, sentence, &nns_after, &mut after);
            let Some(words) = raw_nns.get(&(id.to_string(), k)) else {
                continue;
            };
            let mut words = words.iter();
            let nns_before: Option<Vec<bool>> = sentence
                .iter()
                .map(|(text, t)| {
                    if text != &t.text {
                        return Some(false);
                    }
                    words.next().filter(|(w, _)| w == text).map(|&(_, n)| n)
                })
                .collect();
            if let Some(nns) = nns_before {
                compare(&chunker, sentence, &nns, &mut before);
            }
        }
    }
    eprintln!("{unbuilt} examples could not be rebuilt from their text");
    eprintln!("{}", after.line("vs lt-probe, NNS after disambiguation"));
    eprintln!("{}", before.line("vs lt-probe, NNS before disambiguation"));
    assert!(after.sentences > 0, "no sentence was compared");
    assert!(
        before.exact(),
        "{}",
        before.line("NNS before disambiguation")
    );
}
