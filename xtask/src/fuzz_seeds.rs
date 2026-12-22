//! `fuzz-seeds`: write seed corpora for the artifact fuzz targets, cut from the real artifacts.
//!
//! From random bytes, rkyv validation rejects nearly every input, so a fuzzer without seeds seldom
//! gets past loading. The real artifacts are 0.3-60 MB, too large to mutate usefully, so each seed
//! is a small artifact built from a slice of the real one (ten grammar rules, three confusion pairs,
//! a few hundred tagger entries), paired with text that exercises it: LanguageTool's own example
//! sentences for those rules, or the words the slice contains.
//!
//! Every seed has the layout the fuzz crate's `rlt_fuzz::split_seeded` reads: one byte selecting the
//! language (its index in `rlt_lang::LANGUAGES`), the text, a NUL byte, then the artifact bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use rlt_ir::{ConfusionModel, ConfusionPair, Rule};
use rlt_lang::LangConfig;

/// Seeds per target and language.
const SEEDS: usize = 24;
/// Grammar or disambiguation rules per seed.
const RULES_PER_SEED: usize = 10;
/// Confusion pairs per seed.
const PAIRS_PER_SEED: usize = 3;
/// Tagger entries per seed.
const TRIPLES_PER_SEED: usize = 300;
/// Keys looked up per morfologik seed.
const KEYS_PER_SEED: usize = 40;
/// Whole artifacts larger than this are not used as seeds (each fuzz run would load all of it).
const MAX_WHOLE: usize = 2 << 20;
/// Slice seeds larger than this are dropped: a few rules with huge word lists would otherwise make
/// every mutation of that seed slow.
const MAX_SLICE: usize = 128 << 10;
/// Strongest counts of each kind kept in a confusion slice (a pair word like "the" has thousands).
const COUNTS_PER_KIND: usize = 400;

/// Write the seed corpora under `out/<target>/` for every language with built artifacts.
pub fn run(out: &Path) -> Result<()> {
    for (idx, cfg) in rlt_lang::LANGUAGES.iter().enumerate() {
        let lang = u8::try_from(idx).map_err(|_| anyhow!("more than 256 languages"))?;
        let mut written = Vec::new();
        let mut put = |target: &str, name: String, text: &str, blob: &[u8]| -> Result<()> {
            let dir = out.join(target);
            std::fs::create_dir_all(&dir)?;
            std::fs::write(
                dir.join(format!("seed-{}-{name}", cfg.code)),
                encode(lang, text, blob),
            )?;
            written.push(target.to_owned());
            Ok(())
        };
        let examples = examples(cfg);
        grammar_seeds(cfg, &examples, &mut put)?;
        disambig_seeds(cfg, &examples, &mut put)?;
        confusion_seeds(cfg, &examples, &mut put)?;
        dictionary_seeds(cfg, &mut put)?;
        written.dedup();
        if !written.is_empty() {
            println!("{}: seeds for {}", cfg.code, written.join(", "));
        }
    }
    Ok(())
}

/// The seed layout (see the module docs). The text must not contain a NUL byte.
fn encode(lang: u8, text: &str, blob: &[u8]) -> Vec<u8> {
    let text = text.replace('\0', " ");
    [&[lang][..], text.as_bytes(), &[0], blob].concat()
}

type Put<'a> = dyn FnMut(&str, String, &str, &[u8]) -> Result<()> + 'a;

/// `n` evenly spaced starting offsets into a sequence of `len` items, for chunks of `chunk`.
fn starts(len: usize, chunk: usize, n: usize) -> impl Iterator<Item = usize> {
    let span = len.saturating_sub(chunk);
    let n = n.min(span / chunk.max(1) + 1);
    (0..n).map(move |i| i * span / n.max(1))
}

/// Positive and negative example sentences per rule index, or empty when grammar.xml is absent.
fn examples(cfg: &LangConfig) -> BTreeMap<usize, Vec<String>> {
    let mut by_rule: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for e in rlt_convert::extract_examples(Path::new(&cfg.grammar_xml_path())).unwrap_or_default() {
        by_rule.entry(e.rule_index).or_default().push(e.text);
    }
    by_rule
}

fn read(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// Slices of the grammar rules, each with the example sentences of its own rules.
fn grammar_seeds(
    cfg: &LangConfig,
    examples: &BTreeMap<usize, Vec<String>>,
    put: &mut Put<'_>,
) -> Result<()> {
    let Some(bytes) = read(&cfg.grammar_blob_path()) else {
        return Ok(());
    };
    let rules = rlt_ir::deserialize_rules(&bytes).context("grammar.rkyv")?;
    for (n, at) in starts(rules.len(), RULES_PER_SEED, SEEDS).enumerate() {
        let slice: Vec<Rule> = rules[at..at + RULES_PER_SEED.min(rules.len())].to_vec();
        let text = (at..at + slice.len())
            .filter_map(|i| examples.get(&i))
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let blob = rlt_ir::serialize_rules(&slice)?.to_vec();
        if blob.len() <= MAX_SLICE {
            put("ir_rkyv", n.to_string(), &text, &blob)?;
        }
    }
    Ok(())
}

/// Slices of the disambiguation rules, with example sentences from the same language.
fn disambig_seeds(
    cfg: &LangConfig,
    examples: &BTreeMap<usize, Vec<String>>,
    put: &mut Put<'_>,
) -> Result<()> {
    let Some(bytes) = read(&cfg.disambig_path()) else {
        return Ok(());
    };
    // Stale artifacts from an older format are skipped rather than failing the whole run.
    let Ok(rlt_ir::Disambiguation { rules, .. }) = rlt_ir::deserialize_disambig(&bytes) else {
        eprintln!(
            "{}: disambig.rkyv does not deserialize, skipped (rebuild it)",
            cfg.code
        );
        return Ok(());
    };
    let sentences: Vec<&String> = examples.values().flatten().collect();
    // The real lists are megabytes; one of a few words of the sentences reaches the same code.
    let phrases = seed_phrases(&sentences)?;
    for (n, at) in starts(rules.len(), RULES_PER_SEED, SEEDS).enumerate() {
        let slice = rlt_ir::Disambiguation {
            multiwords: vec![phrases.clone()],
            rules: rules[at..at + RULES_PER_SEED.min(rules.len())].to_vec(),
        };
        let text = sentences
            .iter()
            .skip(n * 7 % sentences.len().max(1))
            .take(5)
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        put(
            "disambig_rkyv",
            n.to_string(),
            &text,
            &rlt_ir::serialize_disambig(&slice)?,
        )?;
    }
    Ok(())
}

/// A phrase list with the first two words of some sentences.
fn seed_phrases(sentences: &[&String]) -> Result<rlt_ir::MultiwordList> {
    let file = rlt_lang::MultiwordFile {
        name: "seed",
        shared: false,
        first_uppercase: true,
        all_uppercase: true,
        tag: rlt_lang::MultiwordTag::Every("NN"),
    };
    let starts = sentences.iter().take(20).filter_map(|s| {
        let mut words = s.split_whitespace();
        Some(format!("{} {}", words.next()?, words.next()?))
    });
    let text = starts
        .filter(|s| !s.contains(['#', '\t']))
        .collect::<Vec<_>>();
    rlt_convert::multiword_list(&[(&file, text.join("\n"))], true, true)
}

/// Confusion models cut down to a few pairs and the counts that mention their words, with example
/// sentences containing those words.
fn confusion_seeds(
    cfg: &LangConfig,
    examples: &BTreeMap<usize, Vec<String>>,
    put: &mut Put<'_>,
) -> Result<()> {
    let Some(bytes) = read(&cfg.confusion_path()) else {
        return Ok(());
    };
    let model = rlt_ir::deserialize_confusion(&bytes).context("confusion.rkyv")?;
    let sentences: Vec<&String> = examples.values().flatten().collect();
    for (n, at) in starts(model.pairs.len(), PAIRS_PER_SEED, SEEDS).enumerate() {
        let pairs = &model.pairs[at..at + PAIRS_PER_SEED.min(model.pairs.len())];
        let sub = cut_confusion(&model, pairs);
        let words: Vec<String> = pairs
            .iter()
            .flat_map(|p| [p.a.to_lowercase(), p.b.to_lowercase()])
            .collect();
        let mut text: Vec<&str> = sentences
            .iter()
            .filter(|s| {
                let lower = s.to_lowercase();
                lower
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| words.iter().any(|x| x == w))
            })
            .take(6)
            .map(|s| s.as_str())
            .collect();
        let fallback = pairs.iter().fold(String::new(), |mut acc, p| {
            let _ = write!(acc, "the {} of it. a {} one. ", p.a, p.b);
            acc
        });
        text.push(&fallback);
        put(
            "confusion_rkyv",
            n.to_string(),
            &text.join(" "),
            &rlt_ir::serialize_confusion(&sub),
        )?;
    }
    Ok(())
}

/// `model` restricted to `pairs`: the counts that mention a pair word, re-interned into a new
/// vocabulary, and sorted as the format requires.
fn cut_confusion(model: &ConfusionModel, pairs: &[ConfusionPair]) -> ConfusionModel {
    let index: BTreeMap<&str, u32> = model
        .vocab
        .iter()
        .enumerate()
        .filter_map(|(i, w)| Some((w.as_str(), u32::try_from(i).ok()?)))
        .collect();
    let members: BTreeSet<u32> = pairs
        .iter()
        .flat_map(|p| [&p.a, &p.b])
        .filter_map(|w| index.get(w.to_lowercase().as_str()).copied())
        .collect();
    let unigrams: Vec<(u32, u32)> = model
        .unigrams
        .iter()
        .filter(|u| members.contains(&u.0))
        .copied()
        .collect();
    let bigrams = strongest(
        model
            .bigrams
            .iter()
            .filter(|b| members.contains(&b.0) || members.contains(&b.1)),
    );
    let left_pos = strongest(model.left_pos.iter().filter(|r| members.contains(&r.1)));
    let right_pos = strongest(model.right_pos.iter().filter(|r| members.contains(&r.0)));
    let used: BTreeSet<u32> = members
        .iter()
        .copied()
        .chain(bigrams.iter().flat_map(|b| [b.0, b.1]))
        .chain(left_pos.iter().map(|r| r.0))
        .chain(right_pos.iter().map(|r| r.1))
        .collect();
    let remap: BTreeMap<u32, u32> = used
        .iter()
        .zip(0u32..)
        .map(|(&old, new)| (old, new))
        .collect();
    let re = |i: u32| remap[&i];
    let mut sub = ConfusionModel {
        pairs: pairs.to_vec(),
        vocab: used
            .iter()
            .map(|&i| model.vocab[i as usize].clone())
            .collect(),
        unigrams: unigrams.iter().map(|u| (re(u.0), u.1)).collect(),
        bigrams: bigrams.iter().map(|b| (re(b.0), re(b.1), b.2)).collect(),
        left_pos: left_pos.iter().map(|r| (re(r.0), re(r.1), r.2)).collect(),
        right_pos: right_pos.iter().map(|r| (re(r.0), re(r.1), r.2)).collect(),
    };
    sub.unigrams.sort_unstable();
    sub.bigrams.sort_unstable();
    sub.left_pos.sort_unstable();
    sub.right_pos.sort_unstable();
    sub
}

/// Tagger slices built from the POS dictionary, the morfologik dictionaries themselves (when small
/// enough) with keys read from them, and the whole synthesis artifact (when small enough) with
/// lemma and tag pairs from its dictionary.
fn dictionary_seeds(cfg: &LangConfig, put: &mut Put<'_>) -> Result<()> {
    let dicts = [
        ("pos", cfg.pos_dict_local(), cfg.pos_info_local()),
        ("synth", cfg.synth_dict_local(), cfg.synth_info_local()),
    ];
    for (kind, dict_path, info_path) in dicts {
        let (Some(dict), Ok(info)) = (read(&dict_path), std::fs::read_to_string(&info_path)) else {
            continue;
        };
        let Ok(meta) = rlt_morfologik::parse_info(&info) else {
            continue;
        };
        let Ok(triples) = rlt_morfologik::read_triples(&dict, &meta) else {
            continue;
        };
        if triples.is_empty() {
            continue;
        }
        if kind == "pos" {
            for (n, at) in starts(triples.len(), TRIPLES_PER_SEED, SEEDS).enumerate() {
                let slice = &triples[at..at + TRIPLES_PER_SEED.min(triples.len())];
                let blob = rlt_native::build_from_triples(slice.iter().cloned())
                    .map_err(|e| anyhow!("tagger: {e}"))?;
                let words: Vec<&str> = slice.iter().map(|t| t.0.as_str()).step_by(3).collect();
                put(
                    "tagger_load",
                    n.to_string(),
                    &format!("{} unbekanntwort", words.join(" ")),
                    &blob,
                )?;
            }
        }
        if dict.len() <= MAX_WHOLE {
            let step = (triples.len() / KEYS_PER_SEED).max(1);
            let keys: Vec<&str> = triples.iter().step_by(step).map(|t| t.0.as_str()).collect();
            let fsa_info = info.lines().filter(|l| l.starts_with("fsa.dict.")).fold(
                String::new(),
                |mut acc, l| {
                    let _ = writeln!(acc, "{l}");
                    acc
                },
            );
            put(
                "morfologik_dict",
                kind.to_owned(),
                &format!("{fsa_info}{}", keys.join("\n")),
                &dict,
            )?;
        }
        // Synthesis is asked for a lemma and a tag, which is what the POS dictionary's entries hold.
        if kind == "pos"
            && let Some(blob) = read(&cfg.synth_path()).filter(|b| b.len() <= MAX_WHOLE)
        {
            let step = (triples.len() / KEYS_PER_SEED).max(1);
            let lines: Vec<String> = triples
                .iter()
                .step_by(step)
                .map(|t| format!("{}\t{}", t.1, t.2))
                .collect();
            put("synth_load", "0".to_owned(), &lines.join("\n"), &blob)?;
        }
    }
    Ok(())
}

/// The [`COUNTS_PER_KIND`] count rows with the highest counts (the last field).
fn strongest<'a>(rows: impl Iterator<Item = &'a (u32, u32, u32)>) -> Vec<(u32, u32, u32)> {
    let mut rows: Vec<(u32, u32, u32)> = rows.copied().collect();
    rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.2));
    rows.truncate(COUNTS_PER_KIND);
    rows
}
