//! LanguageTool's choice between "a" and "an" (`AvsAnRule.suggestAorAn`).
//!
//! Ported from LT v6.8, `languagetool-language-modules/en/.../rules/en/`: `AvsAnRule.java` and
//! `AvsAnData.java`, which reads the exception lists `det_a.txt` and `det_an.txt`.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use rlt_core::Articles;
use rlt_core::string_tools::{
    is_all_uppercase, is_mixed_case, lowercase_first_char_if_capitalized,
};

/// `AvsAnRule.java` line 54; Java's `CASE_INSENSITIVE` without `UNICODE_CASE` folds ASCII only.
static AN_PREFIXES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^(unidentif|uni[mn])[a-z]+$").expect("valid regex"));

/// `AvsAnRule.java` line 55.
static AN_EXCEPTION_PREFIXES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)^(eu|one|uni|u[rst][aeiou])[a-z]*$").expect("valid regex"));

/// The words of one exception list, as `AvsAnData.loadWords` keeps them (lines 49-69).
///
/// Lines are trimmed; blank lines and `#` lines are skipped. A word is lower-cased, unless its
/// line starts with `*`: then it is kept as written, without the `*`.
pub(crate) fn parse_list(text: &str) -> Vec<String> {
    text.lines()
        // Java's `trim` cuts every character up to U+0020.
        .map(|line| line.trim_matches(|c: char| c <= ' '))
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            line.strip_prefix('*')
                .map_or_else(|| line.to_lowercase(), str::to_owned)
        })
        .collect()
}

/// The loaded exception lists.
pub(crate) struct ArticleLists {
    requires_a: HashSet<String>,
    requires_an: HashSet<String>,
}

/// What `AvsAnRule.getCorrectDeterminerFor` answers. LT's `A_OR_AN` is [`Determiner::A`] here, as
/// its one use in `suggestAorAn` treats the two alike (line 142).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Determiner {
    A,
    An,
    Unknown,
}

impl ArticleLists {
    /// From the lists [`parse_list`] read; `None` if a language has neither.
    pub(crate) fn new(requires_a: Vec<String>, requires_an: Vec<String>) -> Option<Self> {
        if requires_a.is_empty() && requires_an.is_empty() {
            return None;
        }
        Some(Self {
            requires_a: requires_a.into_iter().collect(),
            requires_an: requires_an.into_iter().collect(),
        })
    }

    /// `AvsAnRule.getCorrectDeterminerFor` (lines 151-191) for a token without whitespace
    /// before it, which is what `suggestAorAn` builds (line 140).
    fn determiner(&self, token: &str) -> Determiner {
        // Line 154 splits at `-` and `'`. Java drops trailing empty parts, so a token of
        // separators only has no part at all, and "'tis" has the empty first part.
        let separator = |c: char| c == '-' || c == '\'';
        let only_separators = !token.is_empty() && token.chars().all(separator);
        let first = token.split(separator).next().filter(|_| !only_separators);
        // Line 157: "A-levels" stays whole.
        let word = match first {
            Some(part) if !part.eq_ignore_ascii_case("a") => part,
            _ => token,
        };
        // Lines 160-164 with `cleanupPattern` (line 51); a lone "-" is left as it is.
        let word: String = if word == "-" {
            word.to_owned()
        } else {
            word.chars()
                .filter(|&c| c == 'α' || c.is_ascii_alphanumeric() || ".;,:'".contains(c))
                .collect()
        };
        let Some(initial) = word.chars().next() else {
            return Determiner::Unknown;
        };
        // Lines 167-176.
        let lower = word.to_lowercase();
        let listed = |set: &HashSet<String>| set.contains(&lower) || set.contains(&word);
        if listed(&self.requires_a) {
            return Determiner::A;
        }
        if listed(&self.requires_an) {
            return Determiner::An;
        }
        // Lines 177-188: abbreviations are left alone; the two patterns see the whole token.
        if is_all_uppercase(&word) || is_mixed_case(&word) {
            Determiner::Unknown
        } else if AN_PREFIXES.is_match(token)
            || ("aeiouAEIOU".contains(initial) && !AN_EXCEPTION_PREFIXES.is_match(token))
        {
            Determiner::An
        } else {
            Determiner::A
        }
    }
}

impl Articles for ArticleLists {
    /// `AvsAnRule.suggestAorAn` (lines 139-149).
    fn suggest_a_or_an(&self, word: &str) -> String {
        let article = match self.determiner(word) {
            Determiner::A => "a",
            Determiner::An => "an",
            Determiner::Unknown => return word.to_owned(),
        };
        format!("{article} {}", lowercase_first_char_if_capitalized(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists() -> ArticleLists {
        ArticleLists::new(
            parse_list("# comment\n\n  Euro \nhistorical\nunion\n"),
            parse_list("hour\nhistorical\n*A10\n*f\n"),
        )
        .expect("two non-empty lists")
    }

    #[test]
    fn lists_are_lower_cased_unless_starred() {
        assert_eq!(
            parse_list("# c\n\t\n Euro\n*A10 \n"),
            ["euro".to_owned(), "A10".to_owned()]
        );
        assert!(ArticleLists::new(Vec::new(), Vec::new()).is_none());
    }

    /// `AvsAnRule.java` lines 139-196.
    #[test]
    fn suggestions_follow_suggest_a_or_an() {
        let l = lists();
        for (word, expected) in [
            ("apple", "an apple"),
            ("Tree", "a tree"),
            // Listed words, in any case; a word on both lists takes "a" (lines 167-176).
            ("Hour", "an hour"),
            ("Euro", "a euro"),
            ("historical", "a historical"),
            // A starred entry matches only as written.
            ("A10", "an a10"),
            ("a10", "an a10"),
            ("f", "an f"),
            // Only the part before a dash or quote counts (line 157), except "a".
            ("hour-long", "an hour-long"),
            ("A-levels", "an a-levels"),
            ("'tis", "'tis"),
            ("-", "-"),
            ("--", "--"),
            // Abbreviations, numbers and mixed case are left alone (line 179).
            ("NASA", "NASA"),
            ("iPad", "iPad"),
            ("1984", "1984"),
            // The prefixes are tried on the whole token (lines 184-186).
            ("unimportant", "an unimportant"),
            ("university", "a university"),
            ("\"apple\"", "an \"apple\""),
        ] {
            assert_eq!(l.suggest_a_or_an(word), expected, "{word}");
        }
    }
}
