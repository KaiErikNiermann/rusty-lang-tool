//! Compare our findings with LanguageTool's one by one: the same rule on the same words.
//!
//! The example scores in [`coverage`](crate::coverage) ask whether a correction is reproduced, so
//! they cannot see a rule that reports a problem without suggesting a fix, nor a finding on a
//! sentence written for another rule. This module takes every finding of the rules both sides have.

use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasher;

use rlt_core::{Diagnostic, Span};
use serde::Serialize;

use crate::coverage::LtSentence;

/// How many findings each side reports, and how many they share.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// Findings LT reports with the rules of the compared `grammar.xml`.
    pub lt: usize,
    /// Findings we report.
    pub ours: usize,
    /// Findings both report: the same rule id on the same span.
    pub shared: usize,
    /// Findings LT reports without a suggestion.
    pub lt_without_fix: usize,
    /// Findings we report without a suggestion.
    pub ours_without_fix: usize,
    /// Findings both report without a suggestion.
    pub shared_without_fix: usize,
}

/// A finding the two sides disagree on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Difference {
    /// The checked text.
    pub text: String,
    /// The rule id (the group id for a rule inside a `<rulegroup>`).
    pub rule: String,
    /// The flagged words.
    pub flagged: String,
    /// LT's first suggestions, empty for a finding without one; `None` where LT reports nothing.
    pub lt: Option<Vec<String>>,
    /// Ours, likewise.
    pub ours: Option<Vec<String>>,
}

/// Suggestions kept per side of a [`Difference`].
const SHOWN: usize = 3;

/// The byte offset in `text` of UTF-16 offset `units`.
fn byte_offset(text: &str, units: usize) -> usize {
    let mut seen = 0;
    text.char_indices()
        .find(|(_, c)| {
            let here = seen;
            seen += c.len_utf16();
            here >= units
        })
        .map_or(text.len(), |(i, _)| i)
}

/// Compare the findings on each `(text, ours, LT's row)`, for the rules of `full_ids` (LT's
/// `ID[n]`); the texts must be distinct.
#[must_use]
pub fn compare(
    texts: Vec<(&str, Vec<Diagnostic>, &LtSentence)>,
    full_ids: &HashSet<String, impl BuildHasher>,
) -> (Totals, Vec<Difference>) {
    let ids: HashSet<&str> = full_ids
        .iter()
        .map(|f| f.rsplit_once('[').map_or(f.as_str(), |(id, _)| id))
        .collect();
    let mut totals = Totals::default();
    let mut differences = Vec::new();
    let mut texts = texts;
    texts.sort_unstable_by_key(|(text, _, _)| *text);
    for (text, ours, lt) in texts {
        // (start, end, rule) → the suggestions of LT and of ours.
        type Sides = [Option<Vec<String>>; 2];
        let mut found: BTreeMap<(usize, usize, &str), Sides> = BTreeMap::new();
        for m in &lt.matches {
            if !m.java && full_ids.contains(&m.full_id) {
                let span = (byte_offset(text, m.from), byte_offset(text, m.to));
                found.entry((span.0, span.1, &m.rule)).or_default()[0] = Some(m.repl.clone());
            }
        }
        for d in &ours {
            if ids.contains(d.code.as_str()) {
                let Span { start, end } = d.span;
                let fixes = d.suggestions.iter().map(|s| s.replacement.clone());
                found.entry((start, end, &d.code)).or_default()[1] = Some(fixes.collect());
            }
        }
        for ((start, end, rule), [lt, ours]) in found {
            let bare = |side: &Option<Vec<String>>| side.as_ref().map(Vec::is_empty);
            let (lt_bare, ours_bare) = (bare(&lt), bare(&ours));
            totals.lt += usize::from(lt.is_some());
            totals.ours += usize::from(ours.is_some());
            totals.shared += usize::from(lt.is_some() && ours.is_some());
            totals.lt_without_fix += usize::from(lt_bare == Some(true));
            totals.ours_without_fix += usize::from(ours_bare == Some(true));
            totals.shared_without_fix += usize::from(lt_bare == Some(true) && ours_bare == lt_bare);
            if lt_bare != ours_bare {
                let shown = |side: Option<Vec<String>>| {
                    side.map(|s| s.into_iter().take(SHOWN).collect::<Vec<_>>())
                };
                differences.push(Difference {
                    text: text.to_owned(),
                    rule: rule.to_owned(),
                    flagged: text.get(start..end).unwrap_or_default().to_owned(),
                    lt: shown(lt),
                    ours: shown(ours),
                });
            }
        }
    }
    (totals, differences)
}

#[cfg(test)]
mod tests {
    use rlt_core::{Source, Suggestion};

    use super::*;
    use crate::coverage::LtMatch;

    fn lt_match(rule: &str, from: usize, to: usize, repl: &[&str]) -> LtMatch {
        LtMatch {
            rule: rule.to_owned(),
            full_id: format!("{rule}[1]"),
            java: false,
            from,
            to,
            repl: repl.iter().map(|&r| r.to_owned()).collect(),
        }
    }

    fn ours(rule: &str, start: usize, end: usize, fixes: &[&str]) -> Diagnostic {
        Diagnostic {
            span: Span { start, end },
            code: rule.to_owned(),
            message: String::new(),
            suggestions: fixes
                .iter()
                .map(|&f| Suggestion {
                    replacement: f.to_owned(),
                })
                .collect(),
            source: Source::Grammar,
            priority: 0,
        }
    }

    #[test]
    fn pairs_findings_by_rule_and_span() {
        // '😀' is 4 bytes and 2 UTF-16 units, so "ab" is at bytes 5..7 and units 3..5.
        let text = "😀 ab cd";
        let row = LtSentence {
            id: "0".to_owned(),
            matches: vec![
                lt_match("BARE", 3, 5, &[]),
                lt_match("ONLY_LT", 6, 8, &["x"]),
                lt_match("NOT_IN_GRAMMAR", 0, 2, &[]),
            ],
            tokens: vec![],
        };
        let found = vec![
            ours("BARE", 5, 7, &[]),
            ours("FIXED", 8, 10, &["y"]),
            ours("JAVA_RULE", 0, 4, &[]),
        ];
        let ids = ["BARE[1]", "ONLY_LT[1]", "FIXED[2]"].map(str::to_owned);
        let (totals, differences) = compare(vec![(text, found, &row)], &HashSet::from(ids));
        assert_eq!(
            totals,
            Totals {
                lt: 2,
                ours: 2,
                shared: 1,
                lt_without_fix: 1,
                ours_without_fix: 1,
                shared_without_fix: 1,
            }
        );
        let who: Vec<_> = differences
            .iter()
            .map(|d| (d.rule.as_str(), d.flagged.as_str(), d.lt.is_some()))
            .collect();
        assert_eq!(who, [("FIXED", "cd", false), ("ONLY_LT", "cd", true)]);
    }

    /// The same finding with a fix on one side only is a difference.
    #[test]
    fn a_fix_on_one_side_only_is_a_difference() {
        let row = LtSentence {
            id: "0".to_owned(),
            matches: vec![lt_match("R", 0, 2, &["x"])],
            tokens: vec![],
        };
        let ids = HashSet::from(["R[1]".to_owned()]);
        let (totals, differences) = compare(vec![("ab", vec![ours("R", 0, 2, &[])], &row)], &ids);
        assert_eq!((totals.shared, totals.shared_without_fix), (1, 0));
        assert_eq!(differences.len(), 1);
    }
}
