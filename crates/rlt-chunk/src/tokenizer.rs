//! OpenNLP's `TokenizerME` with `DefaultTokenContextGenerator` (opennlp-tools 1.9.4).

use crate::features::{Features, feat};
use crate::java;
use crate::maxent::GisModel;

/// The maxent tokenizer of `en-token.bin`.
#[derive(Debug, Clone)]
pub(crate) struct Tokenizer {
    model: GisModel,
    /// Whether outcome `o` is `TokenizerME.SPLIT` ("T", TokenizerME.java:81).
    is_split: Vec<bool>,
    alnum_optimization: bool,
}

/// `Factory.DEFAULT_ALPHANUMERIC` = `^[A-Za-z0-9]+$` (tokenize/lang/Factory.java:28), the pattern
/// `TokenizerFactory.getAlphaNumericPattern` falls back to for `en` (TokenizerFactory.java:167-182).
fn is_alphanumeric(tok: &[u16]) -> bool {
    !tok.is_empty()
        && tok
            .iter()
            .all(|&c| u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric()))
}

impl Tokenizer {
    pub(crate) fn new(model: GisModel, alnum_optimization: bool) -> Self {
        let is_split = (0..model.num_outcomes())
            .map(|o| model.outcome(o) == "T")
            .collect();
        Self {
            model,
            is_split,
            alnum_optimization,
        }
    }

    /// `TokenizerME.tokenizePos` (TokenizerME.java:179-217): token spans of `d` in code units.
    pub(crate) fn tokenize_pos(&self, d: &[u16]) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        let mut features = Features::new(&self.model);
        let mut probs = Vec::with_capacity(self.model.num_outcomes());
        for (start, end) in whitespace_spans(d) {
            let tok = &d[start..end];
            if tok.len() < 2 || (self.alnum_optimization && is_alphanumeric(tok)) {
                spans.push((start, end));
                continue;
            }
            let mut tok_start = start;
            for j in start + 1..end {
                features.preds.clear();
                token_context(tok, j - start, &mut features);
                self.model.eval(&features.preds, &mut probs);
                if self.is_split[GisModel::argmax(&probs)] {
                    spans.push((tok_start, j));
                    tok_start = j;
                }
            }
            spans.push((tok_start, end));
        }
        spans
    }
}

/// `WhitespaceTokenizer.tokenizePos` (WhitespaceTokenizer.java:46-74).
fn whitespace_spans(d: &[u16]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut tok_start = None;
    for (i, &c) in d.iter().enumerate() {
        if java::is_opennlp_whitespace(c) {
            if let Some(s) = tok_start.take() {
                spans.push((s, i));
            }
        } else if tok_start.is_none() {
            tok_start = Some(i);
        }
    }
    if let Some(s) = tok_start {
        spans.push((s, d.len()));
    }
    spans
}

/// `DefaultTokenContextGenerator.createContext` (DefaultTokenContextGenerator.java:72-109) for a
/// model without abbreviations, so `pabb` never fires.
fn token_context(sentence: &[u16], index: usize, f: &mut Features<'_>) {
    feat!(f; "p=", &sentence[..index]);
    feat!(f; "s=", &sentence[index..]);
    if index > 0 {
        char_preds("p1", sentence[index - 1], f);
        if index > 1 {
            char_preds("p2", sentence[index - 2], f);
            feat!(f; "p21=", sentence[index - 2], sentence[index - 1]);
        } else {
            feat!(f; "p2=bok");
        }
        feat!(f; "p1f1=", sentence[index - 1], sentence[index]);
    } else {
        feat!(f; "p1=bok");
    }
    char_preds("f1", sentence[index], f);
    if index + 1 < sentence.len() {
        char_preds("f2", sentence[index + 1], f);
        feat!(f; "f12=", sentence[index], sentence[index + 1]);
    } else {
        feat!(f; "f2=bok");
    }
    if sentence[0] == u16::from(b'&') && sentence[sentence.len() - 1] == u16::from(b';') {
        feat!(f; "cc");
    }
}

/// `DefaultTokenContextGenerator.addCharPreds` (DefaultTokenContextGenerator.java:115-143).
fn char_preds(key: &str, c: u16, f: &mut Features<'_>) {
    feat!(f; key, "=", c);
    if java::is_letter(c) {
        feat!(f; key, "_alpha");
        if java::is_upper_case(c) {
            feat!(f; key, "_caps");
        }
    } else if java::is_digit(c) {
        feat!(f; key, "_num");
    } else if java::is_opennlp_whitespace(c) {
        feat!(f; key, "_ws");
    } else {
        let class = match u8::try_from(c) {
            Ok(b'.' | b'?' | b'!') => "_eos",
            Ok(b'`' | b'"' | b'\'') => "_quote",
            Ok(b'[' | b'{' | b'(') => "_lp",
            Ok(b']' | b'}' | b')') => "_rp",
            _ => return,
        };
        feat!(f; key, class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn splits_on_java_and_opennlp_whitespace() {
        let d = units(" a\u{00A0}bc\t d\u{FEFF}");
        assert_eq!(whitespace_spans(&d), [(1, 2), (3, 5), (7, 9)]);
    }

    #[test]
    fn alphanumeric_pattern_is_ascii_only() {
        assert!(is_alphanumeric(&units("abc123")));
        assert!(!is_alphanumeric(&units("abc-1")));
        assert!(!is_alphanumeric(&units("caf\u{e9}")));
    }
}
