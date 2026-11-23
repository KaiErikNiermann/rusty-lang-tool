//! Turn diagnostics into text edits.

use std::ops::Range;

use crate::diagnostics::Diagnostic;

/// Replace byte `range` of a text with `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

/// Each diagnostic's first suggestion as an edit, in document order, without overlaps.
///
/// Two rules can flag the same or touching spans; applying both would give overlapping edits,
/// which most editors reject. Edits are sorted by start and kept greedily, so the earliest wins.
#[must_use]
pub fn plan_fixes(diagnostics: &[Diagnostic]) -> Vec<TextEdit> {
    let mut edits: Vec<TextEdit> = diagnostics
        .iter()
        .filter_map(|d| {
            d.suggestions.first().map(|s| TextEdit {
                range: d.range.clone(),
                text: s.clone(),
            })
        })
        .collect();
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let mut kept: Vec<TextEdit> = Vec::with_capacity(edits.len());
    for e in edits {
        if kept
            .last()
            .is_none_or(|prev| prev.range.end <= e.range.start)
        {
            kept.push(e);
        }
    }
    kept
}

/// `text` with non-overlapping `edits` (as from [`plan_fixes`]) applied. Edits that overlap an
/// earlier one, fall outside `text` or split a character are skipped.
#[must_use]
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| e.range.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for e in sorted {
        if e.range.start >= at && rlt_core::is_valid_span(text, e.range.start, e.range.end) {
            out.push_str(&text[at..e.range.start]);
            out.push_str(&e.text);
            at = e.range.end;
        }
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::DiagnosticSource;

    fn diag(range: Range<usize>, suggestions: &[&str]) -> Diagnostic {
        Diagnostic {
            range,
            code: "X".into(),
            message: String::new(),
            source: DiagnosticSource::Grammar,
            suggestions: suggestions.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn plans_first_suggestions_in_order_without_overlaps() {
        let plan = plan_fixes(&[
            diag(6..8, &["b", "c"]),
            diag(0..5, &["a"]),
            diag(3..7, &["x"]),
            diag(9..10, &[]),
        ]);
        assert_eq!(
            plan,
            vec![
                TextEdit {
                    range: 0..5,
                    text: "a".into()
                },
                TextEdit {
                    range: 6..8,
                    text: "b".into()
                }
            ]
        );
    }

    #[test]
    fn applies_edits_keeping_offsets_valid() {
        let text = "Your going to recieve it";
        let plan = plan_fixes(&[diag(0..4, &["You're"]), diag(14..21, &["receive"])]);
        assert_eq!(apply_edits(text, &plan), "You're going to receive it");
    }

    #[test]
    fn skips_edits_it_cannot_apply() {
        let text = "aé";
        let bad = [
            TextEdit {
                range: 2..2,
                text: "x".into(),
            },
            TextEdit {
                range: 0..9,
                text: "y".into(),
            },
        ];
        assert_eq!(apply_edits(text, &bad), "aé");
    }
}
