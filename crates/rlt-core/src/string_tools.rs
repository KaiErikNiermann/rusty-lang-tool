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

/// `isCamelCase` (lines 735-737), of ASCII words: `iPad`, not `IPad` or `iP`.
#[must_use]
pub fn is_camel_case(s: &str) -> bool {
    let rest = s.trim_start_matches(|c: char| c.is_ascii_lowercase());
    rest.len() < s.len()
        && rest.len() > 1
        && rest.starts_with(|c: char| c.is_ascii_uppercase())
        && rest.chars().all(|c| c.is_ascii_alphabetic())
}

/// `lowercaseFirstCharIfCapitalized` (lines 367-372): a capitalised word ([`is_capitalized_word`])
/// starts in lower case; anything else stays.
#[must_use]
pub fn lowercase_first_char_if_capitalized(s: &str) -> String {
    if is_capitalized_word(s) {
        lowercase_first_char(s)
    } else {
        s.to_owned()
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

/// `uppercaseFirstChar` (lines 291-293): the first letter or digit in upper case, whatever comes
/// before it (`receive` → `Receive`, `'tis` → `'Tis`).
#[must_use]
pub fn uppercase_first_char(s: &str) -> String {
    // Java's one-to-one `Character.toUpperCase` leaves a character whose upper case is longer (`ß`).
    change_first_char_case(s, str::to_uppercase, |c| {
        let mut upper = c.to_uppercase();
        upper.next().filter(|_| upper.next().is_none())
    })
}

/// `lowercaseFirstChar` (lines 358-360): the same in lower case.
#[must_use]
pub fn lowercase_first_char(s: &str) -> String {
    // Of a longer lower case (`İ`), Java's `Character.toLowerCase` answers the first code point.
    change_first_char_case(s, str::to_lowercase, |c| c.to_lowercase().next())
}

/// `changeFirstCharCase` (lines 383-399): a one-character string is mapped `whole`, and otherwise
/// the first letter or digit, or the last character if there is none, by `one` (`None`: it stays).
fn change_first_char_case(
    s: &str,
    whole: impl Fn(&str) -> String,
    one: impl Fn(char) -> Option<char>,
) -> String {
    let Some((last, _)) = s.char_indices().next_back() else {
        return String::new();
    };
    if last == 0 {
        return whole(s);
    }
    let first = (s.char_indices()).find(|&(i, c)| c.is_alphanumeric() || i == last);
    let Some((at, c)) = first else {
        return s.to_owned();
    };
    let mapped = one(c).unwrap_or(c);
    format!("{}{mapped}{}", &s[..at], &s[at + c.len_utf8()..])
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
    #[test]
    fn camel_case_is_a_lower_case_start_with_a_capital_after_it() {
        for (s, is) in [
            ("iPad", true),
            ("eBay", true),
            ("iP", false),
            ("IPad", false),
            ("ipad", false),
            ("iPad 2", false),
        ] {
            assert_eq!(is_camel_case(s), is, "{s}");
        }
    }

    #[test]
    fn lowercase_first_char_is_its_counterpart() {
        for (s, lower) in [
            ("Receive", "receive"),
            ("-Ende", "-ende"),
            ("Ü", "ü"),
            ("İx", "ix"),
            ("", ""),
        ] {
            assert_eq!(lowercase_first_char(s), lower);
        }
    }
}
