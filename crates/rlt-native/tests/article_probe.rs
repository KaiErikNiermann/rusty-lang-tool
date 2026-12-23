//! The article tags (`+DT`, `+INDT`) against LanguageTool 6.8's own answers.
//!
//! `tools/article-probe/samples.tsv` holds real output of `tools/article-probe/ArticleProbe.java`.
//! To compare a larger run, generate the inputs with `tools/article-probe/gen_inputs.py`, probe
//! them, and set `ARTICLE_PROBE_OUTPUT` to the output file.

use std::collections::HashMap;
use std::sync::Arc;

use rlt_core::{Analysis, GrammarChecker as _, IrMatcher, Reading, Span, Synthesizer, Token};
use rlt_ir::{Case, Construct, Rule, SugPart, Suggestion, TokenPat};
use rlt_native::DictSynthesizer;

const SAMPLES: &str = include_str!("../../../tools/article-probe/samples.tsv");

/// A rule marking any one token before a lower-case one and suggesting
/// `<match no="1" postag="…">` between `X<` and `>`.
///
/// The lower-case token and the capital keep the matcher from re-casing the suggestion to the
/// matched text, so what comes out is what the synthesizer answered.
fn matcher(postag: &str, regexp: bool, synth: Arc<dyn Synthesizer>) -> IrMatcher {
    let rule = Rule {
        id: "PROBE".to_owned(),
        pattern: vec![
            Construct::MarkerStart,
            Construct::Token(TokenPat::default()),
            Construct::MarkerEnd,
            Construct::Token(TokenPat {
                text: Some("zz".to_owned()),
                ..TokenPat::default()
            }),
        ],
        antipatterns: Vec::new(),
        message: String::new(),
        suggestions: vec![Suggestion {
            parts: vec![
                SugPart::Text("X<".to_owned()),
                SugPart::Synth {
                    no: 1,
                    case: Case::Keep,
                    transform: None,
                    postag: postag.to_owned(),
                    postag_regexp: regexp,
                    postag_replace: None,
                    lemma: None,
                },
                SugPart::Text(">".to_owned()),
            ],
            suppress_misspelled: false,
        }],
        priority: 0,
        picky: false,
        needs_suggestion: false,
    };
    IrMatcher::with_synthesizer(&[rule], Some(synth))
}

/// The suggestions for one token `word` with the lemma `lemma` and no tag.
fn suggestions(matcher: &IrMatcher, word: &str, lemma: &str) -> Vec<String> {
    let text = format!("{word} zz");
    let token = |text: &str, start: usize, lemma: &str| {
        let end = start + text.len();
        let mut token = Token::new(text, Span { start, end });
        token.analyses = vec![Reading {
            lemma: Some(lemma.to_owned()),
            tag: None,
        }];
        token
    };
    let analysis = Analysis {
        tokens: vec![token(word, 0, lemma), token("zz", word.len() + 1, "zz")],
    };
    matcher
        .grammar_diagnostics(&text, &analysis)
        .into_iter()
        .flat_map(|d| d.suggestions)
        .map(|s| {
            let inner = s.replacement.strip_prefix("X<");
            inner
                .and_then(|r| r.strip_suffix('>'))
                .unwrap_or(&s.replacement)
                .to_owned()
        })
        .collect()
}

#[test]
#[cfg_attr(
    miri,
    ignore = "reads built artifacts from disk; miri runs under fs isolation"
)]
fn article_tags_render_as_languagetool_does() {
    let artifact = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/en/synth.rkyv");
    let Ok(bytes) = std::fs::read(artifact) else {
        eprintln!("skip: resources/en/synth.rkyv not present (cargo xtask build-synth --lang en)");
        return;
    };
    let policy = rlt_lang::EN
        .synth
        .expect("English has a synthesizer")
        .policy;
    let synth: Arc<dyn Synthesizer> =
        Arc::new(DictSynthesizer::from_bytes(&bytes, policy).expect("load artifact"));
    let full = std::env::var("ARTICLE_PROBE_OUTPUT").ok().map(|path| {
        // A relative path is taken from the repository root.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::read_to_string(root.join(path)).expect("readable probe output")
    });
    let mut matchers: HashMap<(&str, bool), IrMatcher> = HashMap::new();
    let (mut total, mut differing) = (0, Vec::new());
    for line in full.as_deref().unwrap_or(SAMPLES).lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [word, lemma, tag, regexp, expected @ ..] = fields.as_slice() else {
            panic!("malformed probe line: {line:?}");
        };
        let regexp = *regexp == "1";
        let m = matchers
            .entry((tag, regexp))
            .or_insert_with(|| matcher(tag, regexp, Arc::clone(&synth)));
        let got = suggestions(m, word, lemma);
        total += 1;
        if got != expected {
            differing.push(format!("{line:?}: ours {got:?}"));
        }
    }
    eprintln!("{} of {total} agree with LT", total - differing.len());
    assert!(
        differing.is_empty(),
        "{} of {total} differ, e.g.\n{}",
        differing.len(),
        differing[..differing.len().min(40)].join("\n")
    );
}
