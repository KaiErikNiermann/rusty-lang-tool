//! LanguageTool's rule filters that ask the language's speller (through [`Lexicon`]):
//! `MultitokenSpellerFilter`, `AbstractSuppressMisspelledSuggestionsFilter` (English), and the
//! German `RemoveUnknownCompoundsFilter`, `PotentialCompoundFilter` and `ValidWordFilter`, and
//! `AbstractNumberInWordFilter` (English and German).
//!
//! Ported from LT v6.8: `languagetool-core/src/main/java/org/languagetool/rules/spelling/multitoken/
//! MultitokenSpellerFilter.java`, `languagetool-core/src/main/java/org/languagetool/rules/
//! AbstractSuppressMisspelledSuggestionsFilter.java` and `languagetool-language-modules/de/src/main/
//! java/org/languagetool/rules/de/{RemoveUnknownCompoundsFilter,PotentialCompoundFilter,
//! ValidWordFilter}.java`, and `languagetool-core/src/main/java/org/languagetool/rules/
//! AbstractNumberInWordFilter.java`.
//! Each function returns `None` when the lexicon has no spelling data, and the caller rejects the
//! match then: the rule cannot run as LT runs it.

use std::fmt;
use std::sync::Arc;

use crate::Lexicon;
use crate::string_tools::{
    is_all_uppercase, is_mixed_case, is_not_word_string, is_punctuation_mark, uppercase_first_char,
};

/// `RemoveUnknownCompoundsFilter.acceptRuleMatch` (lines 35-43): whether the match stands, i.e.
/// the spelling rule accepts `part1` joined to `part2` in lower case.
pub(crate) fn keeps_unknown_compound(
    lexicon: &dyn Lexicon,
    part1: &str,
    part2: &str,
) -> Option<bool> {
    let misspelled = lexicon.is_misspelled(&format!("{part1}{}", part2.to_lowercase()))?;
    Some(!misspelled)
}

/// `PotentialCompoundFilter.acceptRuleMatch` (lines 46-92): the joined word if the spelling rule
/// accepts it (and the hyphenated one first when the joined word is longer than 20 UTF-16 units),
/// else the hyphenated word.
///
/// The verdict is the spelling rule's `match` on a sentence holding only the joined word (lines
/// 64-74), [`Lexicon::is_reported`].
pub(crate) fn potential_compound(
    lexicon: &dyn Lexicon,
    part1: &str,
    part2: &str,
) -> Option<Vec<String>> {
    let plain = |s: &str| !is_mixed_case(s) && !is_all_uppercase(s);
    let (part2_lower, part2_capitalized) = if plain(part2) {
        let lower = part2.to_lowercase();
        let capitalized = uppercase_first_char(&lower);
        (lower, capitalized)
    } else {
        (part2.to_owned(), part2.to_owned())
    };
    let part1_capitalized = if plain(part1) {
        uppercase_first_char(&part1.to_lowercase())
    } else {
        part1.to_owned()
    };
    let joined = format!("{part1_capitalized}{part2_lower}");
    let hyphenated = format!("{part1_capitalized}-{part2_capitalized}");
    Some(if lexicon.is_reported(&joined)? {
        vec![hyphenated]
    } else if joined.encode_utf16().count() > 20 {
        vec![hyphenated, joined]
    } else {
        vec![joined]
    })
}

/// `ValidWordFilter.acceptRuleMatch` (lines 36-46): whether the match stands, i.e. the spelling
/// rule rejects `word1` joined to `word2`, both as written and with `word2` in lower case
/// ("(Promotions)Studierende" is one word, "(vielleicht)der" is two).
pub(crate) fn joins_to_no_word(lexicon: &dyn Lexicon, word1: &str, word2: &str) -> Option<bool> {
    let as_written = lexicon.is_misspelled(&format!("{word1}{word2}"))?;
    let lower = lexicon.is_misspelled(&format!("{word1}{}", word2.to_lowercase()))?;
    Some(as_written && lower)
}

/// `AbstractNumberInWordFilter.acceptRuleMatch` (lines 43-69): `word` with its zeros read as the
/// letter o, and `word` without its digits, each if the spelling rule accepts it.
///
/// With neither accepted, LT asks its speller for corrections of the word without digits
/// (`getSuggestions`). Its ranked suggestions are not ported, so the list is empty then and the
/// match is dropped: a word with a digit and a second mistake goes unreported.
pub(crate) fn number_in_word(lexicon: &dyn Lexicon, word: &str) -> Option<Vec<String>> {
    let zero_as_o = word.replace('0', "o");
    let without_digits = word.replace(|c: char| c.is_ascii_digit(), "");
    let mut suggestions = Vec::new();
    if zero_as_o != word && !lexicon.is_misspelled(&zero_as_o)? {
        suggestions.push(zero_as_o);
    }
    if !lexicon.is_misspelled(&without_digits)? {
        suggestions.push(without_digits);
    }
    Some(suggestions)
}

/// `MultitokenSpellerFilter.acceptRuleMatch` (lines 41-96): the multi-word speller's suggestions
/// for the underlined text, upper-cased when it is, or capitalised when the match starts the
/// sentence's words; empty when the match should be dropped.
pub(crate) fn multitoken(
    lexicon: &dyn Lexicon,
    underlined: &str,
    starts_sentence_words: bool,
) -> Option<Vec<String>> {
    // Lines 44-52: en and de, the only languages ported, ask the spelling rule first.
    let accepted = !lexicon.is_phrase_misspelled(underlined)?;
    let replacements = lexicon.multitoken_suggestions(underlined, accepted)?;
    let mut out: Vec<String> = Vec::new();
    let mut push = |r: String| {
        if !out.contains(&r) && r != underlined {
            out.push(r);
        }
    };
    if underlined.encode_utf16().count() > 4 && is_all_uppercase(underlined) {
        // Lines 58-66.
        for r in replacements {
            push(r.to_uppercase());
        }
    } else if starts_sentence_words {
        // Lines 76-88: "do not capitalize iPad".
        for r in replacements {
            push(if r == r.to_lowercase() {
                uppercase_first_char(&r)
            } else {
                r
            });
        }
    } else {
        return Some(replacements);
    }
    Some(out)
}

/// Lines 69-76: whether the match's first token is the sentence's first word, counting from the
/// token after the sentence start and skipping punctuation and tokens without letters. `sentence`
/// is the sentence's tokens, its start token first; `pattern_token_pos` the match's first token's
/// index in it.
pub(crate) fn starts_sentence_words(sentence: &[&str], pattern_token_pos: usize) -> bool {
    let mut words_start = 1;
    while words_start < sentence.len()
        && (is_punctuation_mark(sentence[words_start]) || is_not_word_string(sentence[words_start]))
    {
        words_start += 1;
    }
    pattern_token_pos == words_start
}

/// `AbstractSuppressMisspelledSuggestionsFilter` (lines 40-74) with `suppressMatch` and without
/// `SuppressPostag`: keeps the rendered suggestions the spelling rule accepts. With none left and
/// `suppress_match`, the match is dropped; without `suppress_match` it stands with no suggestions,
/// which this matcher does not report either.
pub(crate) struct SuppressMisspelled {
    lexicon: Arc<dyn Lexicon>,
    /// `suppressMatch`: a match left without a suggestion is dropped, not reported without one
    /// (lines 64-73).
    suppress_match: bool,
}

impl fmt::Debug for SuppressMisspelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SuppressMisspelled").finish_non_exhaustive()
    }
}

impl SuppressMisspelled {
    pub(crate) fn new(lexicon: Arc<dyn Lexicon>, suppress_match: bool) -> Self {
        Self {
            lexicon,
            suppress_match,
        }
    }

    /// The suggestions of `rendered` whose words the spelling rule accepts; `None` when the match
    /// is dropped for having none left.
    pub(crate) fn apply(&self, rendered: Vec<String>) -> Option<Vec<String>> {
        let accepted: Vec<String> = rendered
            .into_iter()
            .filter(|r| self.lexicon.is_phrase_misspelled(r) == Some(false))
            .collect();
        (!accepted.is_empty() || !self.suppress_match).then_some(accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lexicon that knows a fixed set of correct words, and suggests from a phrase table.
    struct Words(
        &'static [&'static str],
        &'static [(&'static str, &'static [&'static str])],
    );

    impl Lexicon for Words {
        fn word_tags(&self, _word: &str) -> Vec<String> {
            Vec::new()
        }

        fn similar_words(&self, _word: &str) -> Option<Vec<String>> {
            None
        }

        fn is_misspelled(&self, word: &str) -> Option<bool> {
            Some(!self.0.contains(&word))
        }

        fn is_phrase_misspelled(&self, text: &str) -> Option<bool> {
            Some(text.split(' ').any(|w| !self.0.contains(&w)))
        }

        fn multitoken_suggestions(&self, text: &str, _accepted: bool) -> Option<Vec<String>> {
            Some(
                self.1
                    .iter()
                    .find(|(t, _)| *t == text)
                    .map(|(_, s)| s.iter().map(|&s| s.to_owned()).collect())
                    .unwrap_or_default(),
            )
        }
    }

    /// A speller whose `match` accepts a word its `isMisspelled` refuses.
    struct MatchAccepts(&'static str);

    impl Lexicon for MatchAccepts {
        fn word_tags(&self, _word: &str) -> Vec<String> {
            Vec::new()
        }

        fn similar_words(&self, _word: &str) -> Option<Vec<String>> {
            None
        }

        fn is_misspelled(&self, _word: &str) -> Option<bool> {
            Some(true)
        }

        fn is_reported(&self, word: &str) -> Option<bool> {
            Some(word != self.0)
        }
    }

    #[test]
    fn potential_compounds_ask_the_rules_match() {
        assert_eq!(
            potential_compound(&MatchAccepts("Rohkostfrühstück"), "rohkost", "Frühstück")
                .as_deref(),
            Some(&["Rohkostfrühstück".to_owned()][..])
        );
    }

    #[test]
    fn unknown_compounds_drop_the_match() {
        let lex = Words(&["Haustür"], &[]);
        assert_eq!(keeps_unknown_compound(&lex, "Haus", "Tür"), Some(true));
        assert_eq!(keeps_unknown_compound(&lex, "Haus", "Xür"), Some(false));
    }

    #[test]
    fn potential_compounds_join_when_the_speller_accepts_it() {
        let lex = Words(&["Haustür", "Verkehrsinfrastrukturplanung"], &[]);
        assert_eq!(
            potential_compound(&lex, "haus", "Tür").as_deref(),
            Some(&["Haustür".to_owned()][..])
        );
        // Unknown when joined: hyphenated (lines 80-81).
        assert_eq!(
            potential_compound(&lex, "Haus", "Xür").as_deref(),
            Some(&["Haus-Xür".to_owned()][..])
        );
        // Over 20 units: the hyphenated form first (lines 76-78).
        assert_eq!(
            potential_compound(&lex, "Verkehrsinfrastruktur", "Planung").as_deref(),
            Some(
                &[
                    "Verkehrsinfrastruktur-Planung".to_owned(),
                    "Verkehrsinfrastrukturplanung".to_owned()
                ][..]
            )
        );
    }

    #[test]
    fn a_missing_space_after_a_bracket_needs_two_words() {
        let lex = Words(&["Promotionsstudierende", "Haustür"], &[]);
        assert_eq!(
            joins_to_no_word(&lex, "Promotionss", "Tudierende"),
            Some(false)
        );
        assert_eq!(joins_to_no_word(&lex, "Haus", "tür"), Some(false));
        assert_eq!(joins_to_no_word(&lex, "vielleicht", "der"), Some(true));
    }

    #[test]
    fn a_digit_in_a_word_is_an_o_or_a_slip() {
        // The examples of en NUMBERS_IN_WORDS.
        let lex = Words(&["Good", "God", "Aft"], &[]);
        let suggestions = |w| number_in_word(&lex, w).expect("spelling data");
        assert_eq!(suggestions("Go0d"), ["Good", "God"]);
        assert_eq!(suggestions("A3ft"), ["Aft"]);
        assert_eq!(suggestions("Xq3z"), [] as [&str; 0]);
    }

    #[test]
    fn multitoken_cases_follow_the_match() {
        let lex = Words(
            &[],
            &[
                ("new york", &["new york", "New York", "iPad"]),
                ("NEW YORKK", &["New York"]),
            ],
        );
        // Mid-sentence: the speller's list as it is.
        assert_eq!(
            multitoken(&lex, "new york", false),
            Some(vec![
                "new york".to_owned(),
                "New York".to_owned(),
                "iPad".to_owned()
            ])
        );
        // Sentence start: lower-case ones capitalised, duplicates and the original dropped.
        assert_eq!(
            multitoken(&lex, "new york", true),
            Some(vec![
                "New york".to_owned(),
                "New York".to_owned(),
                "iPad".to_owned()
            ])
        );
        // All upper case, longer than 4: upper-cased.
        assert_eq!(
            multitoken(&lex, "NEW YORKK", false),
            Some(vec!["NEW YORK".to_owned()])
        );
    }

    #[test]
    fn sentence_words_start_after_leading_punctuation() {
        assert!(starts_sentence_words(&["", "\"", "New"], 2));
        assert!(!starts_sentence_words(&["", "\"", "New"], 1));
        assert!(starts_sentence_words(&["", "New", "york"], 1));
    }

    #[test]
    fn suppress_keeps_accepted_suggestions() {
        let words: Arc<dyn Lexicon> = Arc::new(Words(&["in", "front"], &[]));
        let filter = SuppressMisspelled::new(Arc::clone(&words), true);
        assert_eq!(
            filter
                .apply(vec!["in front".to_owned(), "infront".to_owned()])
                .expect("kept"),
            ["in front"]
        );
        // None left: `suppressMatch` decides whether the match goes too.
        let misspelled = || vec!["infront".to_owned()];
        assert_eq!(filter.apply(misspelled()), None);
        assert_eq!(
            SuppressMisspelled::new(words, false)
                .apply(misspelled())
                .expect("kept"),
            [] as [String; 0]
        );
    }
}
