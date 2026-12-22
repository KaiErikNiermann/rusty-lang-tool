//! LanguageTool's `StringTools` case tests and case changes.
//!
//! Ported from LT v6.8, `languagetool-core/src/main/java/org/languagetool/tools/StringTools.java`.
//! Java's `Character.isLetter` is read as [`char::is_alphabetic`], which also counts a few marks
//! and letter numbers as letters; the words these run on do not contain them.

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

/// `isAllUppercase` (lines 180-188): no letter is lower-case.
#[must_use]
pub fn is_all_uppercase(s: &str) -> bool {
    !s.chars().any(|c| c.is_alphabetic() && c.is_lowercase())
}

/// `isNotAllLowercase` (lines 221-229): some letter is not lower-case (upper-case, title-case, or a
/// letter without case).
#[must_use]
pub fn is_not_all_lowercase(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() && !c.is_lowercase())
}

/// `isCapitalizedWord` (lines 236-247): an upper-case first character, and no later letter that is
/// not lower-case.
#[must_use]
pub fn is_capitalized_word(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(char::is_uppercase)
        && chars.all(|c| !c.is_alphabetic() || c.is_lowercase())
}

/// `isMixedCase` (lines 210-214): not all upper-case, not a capitalised word, and not all
/// lower-case (`MixedCase`, `mixedCase`).
#[must_use]
pub fn is_mixed_case(s: &str) -> bool {
    !is_all_uppercase(s) && !is_capitalized_word(s) && is_not_all_lowercase(s)
}

/// `lowercaseFirstCharIfCapitalized` (lines 367-372 and 383-399): a capitalised word
/// ([`is_capitalized_word`]) starts in lower case; anything else stays.
///
/// As in [`uppercase_first_char`], a one-character string is mapped whole, and otherwise a
/// character whose lower case is longer (`İ`) keeps only its first code point, which is what
/// Java's one-to-one `Character.toLowerCase` answers.
#[must_use]
pub fn lowercase_first_char_if_capitalized(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) if is_capitalized_word(s) => {
            let rest = chars.as_str();
            if rest.is_empty() {
                s.to_lowercase()
            } else {
                first.to_lowercase().take(1).chain(rest.chars()).collect()
            }
        }
        _ => s.to_owned(),
    }
}

/// `isPunctuationMark` (lines 87, 743-745): one character of Unicode category P, or `'`.
#[must_use]
pub fn is_punctuation_mark(s: &str) -> bool {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => {
            c == '\'' || c.general_category_group() == GeneralCategoryGroup::Punctuation
        }
        _ => false,
    }
}

/// `isNotWordString` (lines 90, 887-889): non-empty, and no character of Unicode category L.
#[must_use]
pub fn is_not_word_string(s: &str) -> bool {
    !s.is_empty()
        && !s
            .chars()
            .any(|c| c.general_category_group() == GeneralCategoryGroup::Letter)
}

/// `uppercaseFirstChar` (lines 291-293 and `changeFirstCharCase`, 383-399): upper-case the first
/// letter or digit, skipping what comes before it; a one-character string is upper-cased whole.
///
/// Java's `Character.toUpperCase` maps one character to one, so a character whose upper case is
/// longer (`ß`) stays as it is.
#[must_use]
pub fn uppercase_first_char(s: &str) -> String {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (None, _) => String::new(),
        (Some(_), None) => s.to_uppercase(),
        _ => {
            let last = s.char_indices().last().map_or(0, |(i, _)| i);
            let (pos, first) = s
                .char_indices()
                .find(|&(i, c)| c.is_alphanumeric() || i == last)
                .unwrap_or((0, ' '));
            let mut upper = first.to_uppercase();
            let mapped = match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => first,
            };
            let mut out = String::with_capacity(s.len());
            out.push_str(&s[..pos]);
            out.push(mapped);
            out.push_str(&s[pos + first.len_utf8()..]);
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_and_non_word_strings() {
        for p in ["\"", "'", "„", "-", "…"] {
            assert!(is_punctuation_mark(p), "{p}");
        }
        for p in ["", "..", "a", "$", "1"] {
            assert!(!is_punctuation_mark(p), "{p}");
        }
        for w in ["1984", "--", "$", " "] {
            assert!(is_not_word_string(w), "{w}");
        }
        for w in ["", "a1", "ß", "日"] {
            assert!(!is_not_word_string(w), "{w}");
        }
    }

    #[test]
    fn case_tests_follow_string_tools() {
        assert!(is_all_uppercase("USA-2"));
        assert!(!is_all_uppercase("USa"));
        assert!(is_capitalized_word("Haus-tür"));
        assert!(!is_capitalized_word("HAus"));
        assert!(is_mixed_case("iPad"));
        assert!(is_mixed_case("McDonald"));
        assert!(!is_mixed_case("Paris"));
        assert!(!is_mixed_case("paris"));
        assert!(!is_mixed_case("NASA"));
        // A letter without case is "not lower-case" (`isNotAllLowercase`, line 224).
        assert!(is_mixed_case("abc中"));
    }

    #[test]
    fn only_a_capitalised_word_is_lower_cased() {
        for (word, expected) in [
            ("Haus", "haus"),
            ("A", "a"),
            ("HAus", "HAus"),
            ("haus", "haus"),
            ("\"Haus", "\"Haus"),
            ("İs", "is"),
            ("", ""),
        ] {
            assert_eq!(
                lowercase_first_char_if_capitalized(word),
                expected,
                "{word}"
            );
        }
    }

    #[test]
    fn uppercase_first_char_skips_leading_punctuation_and_keeps_one_to_one_mapping() {
        assert_eq!(uppercase_first_char("receive"), "Receive");
        assert_eq!(uppercase_first_char("'tis"), "'Tis");
        assert_eq!(uppercase_first_char("ßtraße"), "ßtraße");
        assert_eq!(uppercase_first_char("ß"), "SS");
        assert_eq!(uppercase_first_char("--"), "--");
        assert_eq!(uppercase_first_char(""), "");
    }
}
