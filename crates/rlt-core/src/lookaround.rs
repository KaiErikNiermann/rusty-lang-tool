//! Regexes with look-around, for the few LanguageTool patterns the `regex` crate cannot read.
//!
//! LT writes `(?!…)`, `(?=…)`, `(?<!…)` and `(?<=…)` in some token, exception and `<regexp>`
//! patterns (de: 4 patterns, en: 54, fr: 65, es: 1, ru: 2 in v6.8's `grammar.xml`). The `regex`
//! crate has none of them, so the pattern would not compile and its rule or exception was dropped.
//!
//! [`compile`] first tries the `regex` crate, whose matching time is linear in the text, and only
//! a pattern that fails there and contains look-around goes to `fancy-regex`. That engine matches
//! the parts without look-around with the `regex` crate and the rest with a backtracking VM, which
//! can take exponential time on a crafted pattern-and-text pair. The patterns come from LT's own
//! grammar, not from the user, but the text is untrusted, so the VM is bounded:
//! [`BACKTRACK_LIMIT`] caps the backtracking steps of one search, and a search that hits it is
//! treated as **no match** (the token, exception or rule does not fire), never as a failure of the
//! check. Work per search is therefore at most a constant, as for the linear engine.

use std::sync::Arc;

use regex::Regex;

/// Most backtracking steps one search of a look-around regex may take (fancy-regex's default is
/// 1 000 000). A search past it counts as no match.
pub(crate) const BACKTRACK_LIMIT: usize = 100_000;

/// A compiled LT text pattern: linear-time, or with look-around and a bounded backtracking VM.
#[derive(Clone)]
pub(crate) enum TextRegex {
    Linear(Arc<Regex>),
    Backtracking(Arc<fancy_regex::Regex>),
}

/// The spans of one match's capture groups (group 0 is the whole match), as byte offsets of the
/// searched text.
pub(crate) struct Groups<'t> {
    text: &'t str,
    spans: Vec<Option<(usize, usize)>>,
}

impl<'t> Groups<'t> {
    /// The span of group `i`, if it took part in the match.
    pub(crate) fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.spans.get(i).copied().flatten()
    }

    /// The number of groups, group 0 included.
    pub(crate) fn len(&self) -> usize {
        self.spans.len()
    }

    /// The text of group `i`, if it took part in the match.
    pub(crate) fn get(&self, i: usize) -> Option<&'t str> {
        let (start, end) = self.span(i)?;
        self.text.get(start..end)
    }
}

/// Whether `src` uses look-around (a conservative substring test: an escaped `\(` followed by `?=`
/// also passes, which only sends a pattern to the engine that reads it too).
fn has_look_around(src: &str) -> bool {
    ["(?=", "(?!", "(?<=", "(?<!"]
        .iter()
        .any(|m| src.contains(m))
}

/// Compile `src` (already in `regex` syntax, see [`crate::java_regex::translate`]), or `None` if
/// neither engine reads it. Shared per source inside a [`crate::regex_cache::scoped`] build.
pub(crate) fn compile(src: &str) -> Option<TextRegex> {
    if let Some(re) = crate::regex_cache::compile(src) {
        return Some(TextRegex::Linear(re));
    }
    if !has_look_around(src) {
        return None;
    }
    crate::regex_cache::compile_backtracking(src).map(TextRegex::Backtracking)
}

impl TextRegex {
    /// Whether the regex matches somewhere in `text`; `false` when the backtracking limit is hit.
    pub(crate) fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Linear(re) => re.is_match(text),
            Self::Backtracking(re) => re.is_match(text).unwrap_or(false),
        }
    }

    /// The number of capture groups, group 0 (the whole match) not counted.
    pub(crate) fn group_count(&self) -> usize {
        match self {
            Self::Linear(re) => re.captures_len() - 1,
            Self::Backtracking(re) => re.captures_len() - 1,
        }
    }

    /// `text` with every match replaced by `rep` (`regex` replacement syntax, see
    /// [`crate::java_regex::translate_replacement`]); `text` unchanged when a search hits the
    /// backtracking limit.
    pub(crate) fn replace_all(&self, text: &str, rep: &str) -> String {
        match self {
            Self::Linear(re) => re.replace_all(text, rep).into_owned(),
            Self::Backtracking(re) => re
                .try_replacen(text, 0, rep)
                .map_or_else(|_| text.to_owned(), std::borrow::Cow::into_owned),
        }
    }

    /// The capture groups of every non-overlapping match in `text`; the matches found before a
    /// search hits the backtracking limit are kept and the rest of the text is not searched.
    pub(crate) fn all_captures<'t>(&self, text: &'t str) -> Vec<Groups<'t>> {
        match self {
            Self::Linear(re) => re
                .captures_iter(text)
                .map(|caps| Groups {
                    text,
                    spans: caps
                        .iter()
                        .map(|g| g.map(|m| (m.start(), m.end())))
                        .collect(),
                })
                .collect(),
            Self::Backtracking(re) => re
                .captures_iter(text)
                .map_while(Result::ok)
                .map(|caps| Groups {
                    text,
                    spans: caps
                        .iter()
                        .map(|g| g.map(|m| (m.start(), m.end())))
                        .collect(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TextRegex, compile};

    #[test]
    fn plain_patterns_stay_on_the_linear_engine() {
        assert!(matches!(compile("^(?:a|b)$"), Some(TextRegex::Linear(_))));
    }

    #[test]
    fn look_around_goes_to_the_backtracking_engine() {
        for (src, yes, no) in [
            // LT en/de exceptions: a whole-token regex that excludes some words.
            ("^(?:(?!(go|start)$).+)$", "stop", "go"),
            ("^(?:(?!just$).+)$", "only", "just"),
            // look-behind and look-ahead inside a `<regexp>`.
            ("(?<![A-Z])[0-9]+(?= EUR)", "x 12 EUR", "A1 EUR"),
        ] {
            let re = compile(src).expect(src);
            assert!(matches!(re, TextRegex::Backtracking(_)), "{src}");
            assert!(re.is_match(yes), "{src} should match {yes:?}");
            assert!(!re.is_match(no), "{src} should not match {no:?}");
        }
    }

    #[test]
    fn a_broken_pattern_is_not_rescued() {
        assert!(compile("(unclosed").is_none());
        assert!(compile("(?!(unclosed").is_none());
    }

    #[test]
    fn captures_report_group_spans() {
        let re = compile("(?<!x)([a-z]+)(\\d)").expect("compiles");
        let found = re.all_captures("xab1 cd2");
        let texts: Vec<_> = found.iter().map(|g| (g.get(1), g.get(2))).collect();
        assert_eq!(texts, [(Some("xab"), Some("1")), (Some("cd"), Some("2"))]);
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "runs the backtracking engine to its step limit; tens of minutes under miri"
    )]
    fn a_search_that_hits_the_backtracking_limit_is_no_match() {
        // A look-ahead inside the loop keeps the loop out of the linear engine; each `a` can be
        // taken as `a` or as the first half of `aa`, so the search needs about fib(60) steps.
        let re = compile("^(?:(?=a)(?:a|aa))+b$").expect("compiles");
        let TextRegex::Backtracking(fancy) = &re else {
            panic!("expected the backtracking engine");
        };
        let text = "a".repeat(60);
        assert!(
            matches!(
                fancy.is_match(&text),
                Err(fancy_regex::Error::RuntimeError(
                    fancy_regex::RuntimeError::BacktrackLimitExceeded
                ))
            ),
            "the limit should end the search"
        );
        assert!(!re.is_match(&text));
        assert!(re.is_match("aaab"));
        assert!(re.all_captures(&text).is_empty());
    }
}
