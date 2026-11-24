//! LanguageTool's English rule filters that rewrite a match's suggestions or span: `OrdinalSuffixFilter`,
//! `AdverbFilter` and `UnderlineSpacesFilter`.
//!
//! Ported from LT v6.8 (`languagetool-language-modules/en/.../rules/en/{OrdinalSuffixFilter,AdverbFilter}.java`
//! and `languagetool-core/.../rules/UnderlineSpacesFilter.java`). Each runs after the rule's own
//! suggestions are rendered, and (like LT's `RuleMatch.setSuggestedReplacement`) a replacement
//! drops every suggestion the rule had. The rule's message keeps the text of its own suggestions,
//! as in LT, which does not touch the message either.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::Span;

/// `AdverbFilter.java:37-548`: the adverb to adjective table.
const ADVERBS: &str = include_str!("../data/en_adverbs.tsv");

/// `OrdinalSuffixFilter.acceptRuleMatch` (`OrdinalSuffixFilter.java:42-56`): the digits of the
/// first suggestion with the ordinal suffix that belongs to them (`11nd` becomes `11th`, `101nd`
/// becomes `101st`).
pub(crate) fn ordinal_suffix(first_suggestion: &str) -> String {
    // `NON_DIGITS = [^0-9]`, line 38.
    let ordinal: String = first_suggestion
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    // `PATTERN = .*(11|12|13)` used with `matches()`, line 37: the number ends in 11, 12 or 13.
    let suffix = if ["11", "12", "13"].iter().any(|t| ordinal.ends_with(t)) {
        "th"
    } else if ordinal.ends_with('1') {
        "st"
    } else if ordinal.ends_with('2') {
        "nd"
    } else if ordinal.ends_with('3') {
        "rd"
    } else {
        "th"
    };
    format!("{ordinal}{suffix}")
}

/// `AdverbFilter.acceptRuleMatch` (`AdverbFilter.java:552-562`): the one suggestion `adjective noun`
/// for an adverb with a different adjective in the table; `None` where the match keeps the rule's
/// own suggestions.
pub(crate) fn adverb_suggestion(adverb: &str, noun: &str) -> Option<String> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        ADVERBS
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t'))
            .collect()
    });
    let adjective = table.get(adverb)?;
    // "we can't simply cut off "ly"": `fast`, `hard`, ... map to themselves and are left alone.
    (*adjective != adverb).then(|| format!("{adjective} {noun}"))
}

/// `UnderlineSpacesFilter.acceptRuleMatch` (`UnderlineSpacesFilter.java:34-51`): the span of `span`
/// in `text`, grown by the whitespace character before it if `before` and the one after it if
/// `after`.
pub(crate) fn underline_spaces(text: &str, span: Span, before: bool, after: bool) -> Span {
    let Span { mut start, mut end } = span;
    if before {
        if let Some(c) = text
            .get(..start)
            .and_then(|head| head.chars().next_back())
            .filter(|c| is_whitespace(*c))
        {
            start -= c.len_utf8();
        }
    }
    if after {
        // `getToPos() + 1 < sentence.length()`: the whitespace must not be the last character.
        let mut rest = text.get(end..).unwrap_or_default().chars();
        if let Some(c) = rest.next().filter(|c| is_whitespace(*c)) {
            if rest.next().is_some() {
                end += c.len_utf8();
            }
        }
    }
    Span { start, end }
}

/// `StringTools.isWhitespace(String)` for one character (`StringTools.java:548-569`): Java's
/// `trim()` empties anything up to U+0020 except the two field markers, and the non-breaking
/// spaces count; otherwise `Character.isWhitespace`, which leaves out U+0085 and U+2007.
fn is_whitespace(c: char) -> bool {
    match c {
        '\u{1}' | '\u{2}' => false,
        '\u{FEFF}' | '\u{200B}' | '\u{A0}' | '\u{202F}' => true,
        c if c <= ' ' => true,
        '\u{85}' | '\u{2007}' => false,
        c => c.is_whitespace(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinal_suffix_follows_the_last_digits() {
        // The examples of `ORDINAL_NUMBER_SUFFIX` in LT v6.8 `en/grammar.xml`, and the branches of
        // `OrdinalSuffixFilter.java:44-54`.
        for (given, expected) in [
            ("11nd", "11th"),
            ("12nd", "12th"),
            ("13st", "13th"),
            ("111st", "111th"),
            ("1nd", "1st"),
            ("101nd", "101st"),
            ("2th", "2nd"),
            ("102rd", "102nd"),
            ("3nd", "3rd"),
            ("103th", "103rd"),
            ("4nd", "4th"),
            ("100nd", "100th"),
            ("0st", "0th"),
            // No digit: the empty number gets `th` (line 53).
            ("nd", "th"),
        ] {
            assert_eq!(ordinal_suffix(given), expected, "{given}");
        }
    }

    #[test]
    fn adverbs_map_to_their_adjective_unless_it_is_the_same_word() {
        // The examples of `A_RB_NN` in LT v6.8 `en/grammar.xml`.
        assert_eq!(
            adverb_suggestion("philosophically", "question").as_deref(),
            Some("philosophical question")
        );
        assert_eq!(
            adverb_suggestion("really", "solution").as_deref(),
            Some("real solution")
        );
        assert_eq!(
            adverb_suggestion("simply", "solution").as_deref(),
            Some("simple solution")
        );
        // `put("fast", "fast")` (line 40): left to the rule's own suggestions.
        assert_eq!(adverb_suggestion("fast", "car"), None);
        // Not in the table, and the table is case-sensitive (`HashMap.get`).
        assert_eq!(adverb_suggestion("masterly", "style"), None);
        assert_eq!(adverb_suggestion("Really", "solution"), None);
        // `jokily` is put twice, lines 199 and 499: the later one wins.
        assert_eq!(
            adverb_suggestion("jokily", "x").as_deref(),
            Some("joking x")
        );
    }

    #[test]
    fn underlined_spaces_are_taken_in_when_there_is_one() {
        let text = "ab - cd";
        let word = Span { start: 3, end: 4 };
        assert_eq!(
            underline_spaces(text, word, true, true),
            Span { start: 2, end: 5 }
        );
        assert_eq!(
            underline_spaces(text, word, true, false),
            Span { start: 2, end: 4 }
        );
        assert_eq!(
            underline_spaces(text, word, false, true),
            Span { start: 3, end: 5 }
        );
        // Nothing to take in beside a word or at the edge of the text.
        let tight = "ab-cd";
        assert_eq!(
            underline_spaces(tight, Span { start: 2, end: 3 }, true, true),
            Span { start: 2, end: 3 }
        );
        assert_eq!(
            underline_spaces("- a", Span { start: 0, end: 1 }, true, true),
            Span { start: 0, end: 2 }
        );
    }

    #[test]
    fn a_trailing_space_that_ends_the_text_is_not_underlined() {
        // `UnderlineSpacesFilter.java:45`: `getToPos() + 1 < sentence.length()`.
        assert_eq!(
            underline_spaces("a- ", Span { start: 1, end: 2 }, false, true),
            Span { start: 1, end: 2 }
        );
        assert_eq!(
            underline_spaces("a- b", Span { start: 1, end: 2 }, false, true),
            Span { start: 1, end: 3 }
        );
    }

    #[test]
    fn whitespace_is_what_java_string_tools_says() {
        // `StringTools.isWhitespace`: the field markers are not, the non-breaking spaces are.
        assert!(!is_whitespace('\u{1}'));
        assert!(!is_whitespace('\u{2}'));
        assert!(is_whitespace('\u{3}'));
        assert!(is_whitespace('\u{A0}'));
        assert!(is_whitespace('\u{202F}'));
        assert!(is_whitespace('\u{200B}'));
        assert!(!is_whitespace('\u{2007}'));
        assert!(!is_whitespace('\u{85}'));
        assert!(!is_whitespace('a'));
    }
}
