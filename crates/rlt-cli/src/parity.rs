//! How far our analysis of a text agrees with LanguageTool's, token by token.
//!
//! The example comparison ([`crate::coverage`]) shows an analysis difference only where some rule
//! depends on it. This one lists every token whose readings differ, so a wrong lookup is found by
//! the word it concerns.

use std::collections::{BTreeSet, HashMap};

use rlt_core::{Analysis, PARA_END, Reading, SENT_END, SENT_START, Token};
use serde::Serialize;

/// Token counts of a comparison.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// Texts compared.
    pub texts: usize,
    /// Of these, those split into the same tokens.
    pub same_split: usize,
    /// LT's tokens.
    pub tokens: usize,
    /// Of these, those we have at the same place with the same text.
    pub same_token: usize,
    /// Of these, those with the same tags.
    pub same_tags: usize,
    /// Of these, those with the same pairs of lemma and tag.
    pub same_readings: usize,
}

/// One of LT's tokens that we do not have, or read differently. Readings are written `lemma/tag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Difference {
    /// The text it is in.
    pub text: String,
    /// The token.
    pub token: String,
    /// Our readings; `None` without such a token.
    pub ours: Option<Vec<String>>,
    /// LT's readings.
    pub lt: Vec<String>,
}

/// The tags that mark a boundary rather than say something about the word.
pub const BOUNDARY: [&str; 3] = [SENT_START, SENT_END, PARA_END];

/// A token's readings that say something about the word, in a fixed order.
fn words(token: &Token) -> BTreeSet<(&str, &str)> {
    token
        .analyses
        .iter()
        .filter(|r| r.is_analysis())
        .map(|r: &Reading| {
            (
                r.lemma.as_deref().unwrap_or("-"),
                r.tag.as_deref().unwrap_or("-"),
            )
        })
        .collect()
}

/// Compare the analyses of the same texts.
pub fn compare<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a Analysis, &'a Analysis)>,
) -> (Totals, Vec<Difference>) {
    let mut totals = Totals::default();
    let mut differences = Vec::new();
    for (text, ours, lt) in pairs {
        let visible = |a: &'a Analysis| a.tokens.iter().filter(|t| !t.text.is_empty());
        let by_span: HashMap<_, &Token> = visible(ours)
            .map(|t| ((t.span.start, t.span.end, t.text.as_str()), t))
            .collect();
        totals.texts += 1;
        let mut same_split = by_span.len() == visible(lt).count();
        for theirs in visible(lt) {
            totals.tokens += 1;
            let key = (theirs.span.start, theirs.span.end, theirs.text.as_str());
            let own = by_span.get(&key).map(|t| words(t));
            let expected = words(theirs);
            same_split &= own.is_some();
            totals.same_token += usize::from(own.is_some());
            let tags = |r: &BTreeSet<(&'a str, &'a str)>| -> BTreeSet<&str> {
                r.iter().map(|(_, tag)| *tag).collect()
            };
            if own.as_ref().is_some_and(|o| tags(o) == tags(&expected)) {
                totals.same_tags += 1;
            }
            if own.as_ref() == Some(&expected) {
                totals.same_readings += 1;
                continue;
            }
            let shown = |r: BTreeSet<(&str, &str)>| {
                r.into_iter()
                    .map(|(lemma, tag)| format!("{lemma}/{tag}"))
                    .collect()
            };
            differences.push(Difference {
                text: text.to_owned(),
                token: theirs.text.clone(),
                ours: own.map(shown),
                lt: shown(expected),
            });
        }
        totals.same_split += usize::from(same_split);
    }
    (totals, differences)
}

#[cfg(test)]
mod tests {
    use rlt_core::Span;

    use super::*;

    fn token(text: &str, start: usize, readings: &[(&str, &str)]) -> Token {
        let end = start + text.len();
        Token {
            analyses: readings.iter().map(|(l, t)| Reading::new(*l, *t)).collect(),
            ..Token::new(text, Span { start, end })
        }
    }

    #[test]
    fn counts_tokens_tags_and_readings_apart() {
        let lt = Analysis {
            tokens: vec![
                token("a", 0, &[("a", "DT"), ("a", SENT_END)]),
                token("b", 2, &[("b", "NN")]),
                token("c-d", 4, &[]),
            ],
        };
        let ours = Analysis {
            tokens: vec![
                token("a", 0, &[("a", "DT")]),
                token("b", 2, &[("x", "NN")]),
                token("c", 4, &[]),
            ],
        };
        let (totals, differences) = compare([("a b c-d", &ours, &lt)]);
        assert_eq!(
            totals,
            Totals {
                texts: 1,
                same_split: 0,
                tokens: 3,
                same_token: 2,
                same_tags: 2,
                same_readings: 1,
            }
        );
        let shown: Vec<_> = differences
            .iter()
            .map(|d| (d.token.as_str(), d.ours.clone(), d.lt.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                ("b", Some(vec!["x/NN".to_owned()]), vec!["b/NN".to_owned()]),
                ("c-d", None, vec![]),
            ]
        );
    }
}
