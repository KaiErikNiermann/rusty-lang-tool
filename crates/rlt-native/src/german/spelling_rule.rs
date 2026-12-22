//! What LanguageTool's de-DE spelling rule reports in a text of one word.
//!
//! A port of `HunspellRule.match` (`languagetool-core/.../spelling/hunspell/HunspellRule.java`
//! lines 163-309) as `GermanSpellerRule` (`languagetool-language-modules/de/.../rules/de/
//! GermanSpellerRule.java`) specialises it, v6.8: the word is cut as Hunspell's words are, and each
//! piece is reported if the speller calls it misspelled and neither `ignoreWord` here nor
//! `ignorePotentiallyMisspelledWord` ([`compounds`](super::compounds)) accepts it. Line numbers
//! are of `GermanSpellerRule.java` unless another file is named.

use std::sync::LazyLock;

use regex::Regex;
use rlt_core::string_tools::uppercase_first_char;
use rlt_core::{Reading, Span, Token, java_regex};
use rlt_spell::{GermanSpeller, WordList};

use super::German;
use super::spelling_patterns as java;
use crate::lt_tokenize::{is_email, is_url};
use crate::words::WordAnalyzer;

/// What the rule asks of the speller, the tagger and the compound tokenizers.
pub(super) trait Sources {
    /// `GermanSpellerRule.isMisspelled`.
    fn is_misspelled(&self, word: &str) -> bool;
    /// `hunspell.spell`.
    fn spell(&self, word: &str) -> bool;
    /// `isProhibited`.
    fn is_prohibited(&self, word: &str) -> bool;
    /// `SpellingCheckRule.ignoreWord(String)`.
    fn ignore_word(&self, word: &str) -> bool;
    /// `startsWithIgnoredWord(word, true)`, in UTF-16 units.
    fn starts_with_ignored_word(&self, word: &str) -> usize;
    /// `wordsToBeIgnoredInCompounds.contains(word)`.
    fn is_ignored_in_compounds(&self, word: &str) -> bool;
    /// Whether `word` is on one of the rule's lists.
    fn is_listed(&self, list: WordList, word: &str) -> bool;
    /// `getTagger().tag(singletonList(word))`: the word's readings, none if it is unknown.
    fn readings(&self, word: &str) -> Vec<Reading>;
    /// `compoundTokenizer.tokenize` (strict) or `nonStrictCompoundTokenizer.tokenize`.
    fn split(&self, word: &str, strict: bool) -> Vec<String>;
}

/// The engine's German data as [`Sources`].
struct Loaded<'a> {
    speller: &'a GermanSpeller,
    words: &'a WordAnalyzer,
    german: &'a German,
}

impl Sources for Loaded<'_> {
    fn is_misspelled(&self, word: &str) -> bool {
        self.speller.is_misspelled(word)
    }
    fn spell(&self, word: &str) -> bool {
        self.speller.spell(word)
    }
    fn is_prohibited(&self, word: &str) -> bool {
        self.speller.is_prohibited(word)
    }
    fn ignore_word(&self, word: &str) -> bool {
        self.speller.ignore_word(word)
    }
    fn starts_with_ignored_word(&self, word: &str) -> usize {
        self.speller.starts_with_ignored_word(word)
    }
    fn is_ignored_in_compounds(&self, word: &str) -> bool {
        self.speller.is_ignored_in_compounds(word)
    }
    fn is_listed(&self, list: WordList, word: &str) -> bool {
        self.speller.is_listed(list, word)
    }
    fn readings(&self, word: &str) -> Vec<Reading> {
        let span = Span {
            start: 0,
            end: word.len(),
        };
        let mut token = Token::new(word, span);
        self.words.tag(word, 0, std::slice::from_mut(&mut token));
        token.analyses
    }
    fn split(&self, word: &str, strict: bool) -> Vec<String> {
        if strict {
            self.german.splitter.split(word)
        } else {
            self.german.splitter.split_non_strict(word)
        }
    }
}

/// Whether the rule's `match` reports anything in a sentence holding only `word`.
pub(crate) fn reports(
    speller: &GermanSpeller,
    words: &WordAnalyzer,
    german: &German,
    word: &str,
) -> bool {
    let data = Loaded {
        speller,
        words,
        german,
    };
    SpellingRule(&data).reports(word)
}

/// A Java regex as one that matches whole strings (`Matcher.matches`).
pub(super) fn whole(pattern: &str) -> Regex {
    let translated = java_regex::translate(pattern);
    Regex::new(&format!("^(?:{translated})$")).expect("valid regex")
}

/// A Java regex to search with.
pub(super) fn anywhere(pattern: &str) -> Regex {
    Regex::new(&java_regex::translate(pattern)).expect("valid regex")
}

/// `missingAdjPattern` and the patterns of `match` (lines 67-92, 101) and of `ignoreWord`.
struct Patterns {
    missing_adj: Regex,
    adj_suffix: Regex,
    special_case: Regex,
    special_case_with_s: Regex,
    special_case_third: Regex,
    direction: Regex,
    directional_ending: Regex,
    gender_star_word: Regex,
    file_underline: Regex,
    mention_underline: Regex,
    lower_case_word: Regex,
    prevent: Vec<Regex>,
    letter: Regex,
    not_for_spelling: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    missing_adj: whole(java::MISSING_ADJ_PATTERN),
    adj_suffix: anywhere(&format!("{}(er|es|en|em|e)?", java::ADJ_SUFFIX)),
    special_case: whole(java::SPECIAL_CASE),
    special_case_with_s: whole(java::SPECIAL_CASE_WITH_S),
    special_case_third: whole(java::SPECIAL_CASE_THIRD),
    direction: whole(java::DIRECTION),
    // `partialWord.matches(".+ische?[mnrs]?")` (line 3355).
    directional_ending: whole(".+ische?[mnrs]?"),
    gender_star_word: anywhere(java::GENDER_STAR_PATTERN),
    file_underline: anywhere(java::FILE_UNDERLINE_PATTERN),
    mention_underline: anywhere(java::MENTION_UNDERLINE_PATTERN),
    lower_case_word: whole(java::LOWER_CASE_WORD),
    prevent: java::PREVENT_SUGGESTIONS.iter().map(|p| whole(p)).collect(),
    letter: whole(r"\p{L}"),
    // `StringTools.CHARS_NOT_FOR_SPELLING` (`StringTools.java` line 84).
    not_for_spelling: whole(r"[^\p{L}\d\p{P}\p{Zs}]"),
});

/// A match, as the UTF-16 range it covers.
#[derive(Debug, Clone, Copy)]
struct Found {
    from: usize,
    to: usize,
}

/// The spelling rule over its sources.
pub(super) struct SpellingRule<'a>(pub(super) &'a dyn Sources);

impl SpellingRule<'_> {
    /// `GermanSpellerRule.match` (lines 1701-1705): `HunspellRule.match`, then
    /// `removeGenderCompoundMatches`.
    pub(super) fn reports(&self, word: &str) -> bool {
        // `getSentenceTextWithoutUrlsAndImmunizedTokens`: URLs and addresses become spaces.
        if is_url(word) || is_email(word) {
            return false;
        }
        let tokens = tokenize_text(&string_for_speller(word));
        let matches = self.matches(&tokens);
        !matches.is_empty() && self.without_gender_matches(word, matches)
    }

    /// `HunspellRule.match`'s loop over the words (`HunspellRule.java` lines 192-287).
    fn matches(&self, tokens: &[String]) -> Vec<Found> {
        let mut matches = Vec::new();
        let mut previous_start = None;
        let mut len = 0;
        for (i, word) in tokens.iter().enumerate() {
            let next = len + len16(word) + 1;
            let mut dash = 0;
            let skipped = (self.ignore_token(tokens, i) || self.0.ignore_word(word))
                && !self.0.is_prohibited(cut_off_dot(word));
            if !skipped && self.0.is_misspelled(word) && !self.ignore_potentially_misspelled(word) {
                let clean = cut_off_dot(word);
                if let Some(rest) = clean.strip_prefix('-') {
                    // `MINUS_PLUS` is `-+` (`HunspellRule.java` line 80).
                    if !self.0.is_misspelled(rest) || rest.chars().all(|c| c == '-') {
                        len = next;
                        continue;
                    }
                    dash = 1;
                }
                if let Some(start) = previous_start {
                    self.wrong_split(&mut matches, &tokens[i - 1], word, (start, len));
                }
                matches.push(Found {
                    from: len + dash,
                    to: len + len16(clean),
                });
            }
            previous_start = Some(len + dash);
            len = next;
        }
        matches
    }

    /// The "thanky ou" matches (`HunspellRule.java` lines 215-246), from `previous` at `starts.0`
    /// and `word` at `starts.1`.
    fn wrong_split(
        &self,
        matches: &mut Vec<Found>,
        previous: &str,
        word: &str,
        starts: (usize, usize),
    ) {
        let common = |w: &str| java::COMMON_GERMAN_WORDS.contains(&w.to_lowercase().as_str());
        let mut head = previous.chars();
        let Some(moved) = head.next_back() else {
            return;
        };
        if common(previous) || common(word) {
            return;
        }
        let mut tail = word.chars();
        let Some(first) = tail.next() else {
            return;
        };
        let splits = [
            (head.as_str().to_owned(), format!("{moved}{word}")),
            (format!("{previous}{first}"), tail.as_str().to_owned()),
        ];
        for (left, right) in splits {
            let right = cut_off_dot(&right);
            if !self.0.is_misspelled(&left)
                && !self.0.is_misspelled(right)
                && accepts_suggestion(&format!("{left} {right}"))
                // `GermanSpellerRule.createWrongSplitMatch` (lines 1919-1925).
                && !PATTERNS.lower_case_word.is_match(right)
            {
                // `SpellingCheckRule.createWrongSplitMatch` (lines 192-205).
                if matches.last().is_some_and(|m| m.from == starts.0) {
                    matches.pop();
                }
                matches.push(Found {
                    from: starts.0,
                    to: starts.1 + len16(cut_off_dot(word)),
                });
            }
        }
    }

    /// `removeGenderCompoundMatches` (lines 1709-1740): whether any match is left.
    fn without_gender_matches(&self, text: &str, mut matches: Vec<Found>) -> bool {
        let p = &*PATTERNS;
        let range = |m: regex::Match<'_>| (len16(&text[..m.start()]), len16(&text[..m.end()]));
        for found in p.gender_star_word.find_iter(text) {
            let joined = found.as_str().replacen(['*', ':', '_'], "", 1);
            if !self.0.is_misspelled(&joined) {
                let (start, end) = range(found);
                matches
                    .retain(|m| !(start < m.from && end == m.to || start == m.from && end > m.to));
            }
        }
        for pattern in [&p.file_underline, &p.mention_underline] {
            for found in pattern.find_iter(text) {
                let (start, end) = range(found);
                matches.retain(|m| !(start <= m.from && end >= m.to));
            }
        }
        !matches.is_empty()
    }

    /// `GermanSpellerRule.ignoreWord(List<String>, int)` (lines 2216-2297).
    fn ignore_token(&self, words: &[String], i: usize) -> bool {
        let word = words[i].as_str();
        if len16(word) > 200 {
            return true;
        }
        let after_gap = i > 0 && words[i - 1].is_empty();
        let ignored = self.0.ignore_word(word);
        let uncapitalized = !ignored && i == 0 && self.0.ignore_word(&uncapitalize(word));
        // A list item's first word, behind the empty word an invisible character leaves.
        let bullet_point = !uncapitalized
            && !ignored
            && i == 1
            && words[0].is_empty()
            && starts_with_uppercase(word)
            && self.0.is_misspelled(word)
            && !self.0.is_misspelled(&word.to_lowercase());
        let mut by_hyphen = false;
        let mut hyphenated = false;
        if !ignored && !uncapitalized {
            if word.contains('-') {
                if after_gap && (word.starts_with("stel-") || word.starts_with("tel-")) {
                    // "100stel-Millimeter", "5tel-Gramm".
                    let rest = word.split_once('-').map_or("", |(_, rest)| rest);
                    return !self.0.is_misspelled(rest);
                }
                by_hyphen = word.ends_with('-') && self.ignore_by_hanging_hyphen(words, i);
            }
            hyphenated = !by_hyphen && self.ignore_compound_with_ignored_word(word);
        }
        if has_file_suffix(word) || self.ignore_missing_adjective(word) {
            return true;
        }
        if (word.ends_with("mitarbeitende") || word.ends_with("mitarbeitenden"))
            && self.0.spell(&replace_mitarbeitende(word))
        {
            return true;
        }
        // ".mp3", "3sat", "100stel": the digits went in `tokenize_text`.
        // Lower case only, as `String.endsWith` in Java.
        #[allow(clippy::case_sensitive_file_extension_comparisons)]
        let extension = (word.ends_with(".mp") || word.ends_with(".woff"))
            && words.get(i + 1).is_some_and(String::is_empty);
        if extension || (after_gap && matches!(word, "sat" | "stel" | "tel" | "stels" | "tels")) {
            return true;
        }
        ignored
            || uncapitalized
            || bullet_point
            || by_hyphen
            || hyphenated
            || self.ignore_elative(word)
    }

    /// The `missingAdjPattern` branch of `ignoreWord` (lines 2245-2280): a noun with an adjective
    /// ending, such as "-artig", if the noun joins another word.
    fn ignore_missing_adjective(&self, word: &str) -> bool {
        let p = &*PATTERNS;
        if !p.missing_adj.is_match(word) || !self.0.is_misspelled(word) {
            return false;
        }
        let first = uppercase_first_char(&p.adj_suffix.replacen(word, 1, ""));
        let joins = |noun: &str| {
            !self.0.is_misspelled(noun)
                && self.is_only_noun(noun)
                && !self.0.is_misspelled(&format!("{first}test"))
        };
        // Java does not try the joining `s` for a first part that is a word as it stands.
        if !self.0.is_misspelled(&first) && !p.special_case.is_match(&first) {
            return joins(&first);
        }
        first
            .strip_suffix('s')
            .is_some_and(|stem| p.special_case_with_s.is_match(&first) && joins(stem))
    }

    /// `ignoreElative` (lines 2187-2194).
    fn ignore_elative(&self, word: &str) -> bool {
        const STARTS: [&str; 15] = [
            "bitter", "dunkel", "erz", "extra", "früh", "gemein", "hyper", "lau", "mega", "minder",
            "stock", "super", "tod", "ultra", "ur",
        ];
        const REMOVED: [&str; 17] = [
            "bitter", "dunkel", "erz", "extra", "früh", "gemein", "grund", "hyper", "lau", "mega",
            "minder", "stock", "super", "tod", "ultra", "ur", "voll",
        ];
        if !STARTS.iter().any(|s| word.starts_with(s)) {
            return false;
        }
        let rest = REMOVED.iter().find_map(|s| word.strip_prefix(s));
        let rest = rest.unwrap_or(word);
        len16(rest) >= 3 && !self.0.is_misspelled(rest)
    }

    /// `ignoreByHangingHyphen` (lines 3286-3306) with `getWordAfterEnumerationOrNull`
    /// (lines 3314-3323): "Stil-" in "Stil- und Grammatikprüfung".
    fn ignore_by_hanging_hyphen(&self, words: &[String], i: usize) -> bool {
        const BETWEEN: [&str; 9] = [
            ",",
            "/",
            "&",
            "und",
            "oder",
            "bzw.",
            "beziehungsweise",
            "sowie",
            "statt",
        ];
        let next = words[i + 1..]
            .iter()
            .map(String::as_str)
            .find(|w| !(w.ends_with('-') || BETWEEN.contains(w) || w.trim().is_empty()));
        let Some(next) = next.map(cut_off_dot) else {
            return false;
        };
        let compound = self.0.split(next, true).len() > 1
            || next.find('-').is_some_and(|at| at > 0)
            || PATTERNS.special_case_third.is_match(next);
        if !compound {
            return false;
        }
        let word = words[i].strip_suffix('-').unwrap_or(&words[i]);
        if self.0.spell(word) || self.0.ignore_word(word) || self.0.is_ignored_in_compounds(word) {
            return true;
        }
        // `isNeedingFugenS`: "Vertuschungs- und ..." is checked without its "s".
        word.strip_suffix('s')
            .is_some_and(|stem| is_needing_fugen_s(stem) && self.0.spell(stem))
    }

    /// `ignoreCompoundWithIgnoredWord` (lines 3327-3404): "Feynmandiagramm" and
    /// "Feynman-Diagramm" with "Feynman" on the spelling list.
    fn ignore_compound_with_ignored_word(&self, word: &str) -> bool {
        let directions = ["nord", "west", "ost", "süd"];
        if !starts_with_uppercase(word) && !directions.iter().any(|d| word.starts_with(d)) {
            return false;
        }
        let words = java_split(word, '-');
        match words.as_slice() {
            [] | [_] => self.ignore_joined(word),
            [first, .., last] => self.ignore_hyphenated(word, &words, first, last),
        }
    }

    /// The part of `ignoreCompoundWithIgnoredWord` for a word without a hyphen (lines 3336-3373).
    fn ignore_joined(&self, word: &str) -> bool {
        let mut end = self.0.starts_with_ignored_word(word);
        if end < 3 {
            // Geographical adjectives: "westperuanisch", "südukrainisch".
            end = if word.starts_with("ost") || word.starts_with("süd") {
                3
            } else if word.starts_with("west") || word.starts_with("nord") {
                4
            } else {
                return false;
            };
        }
        let (head, rest) = split_at16(word, end);
        let rest = cut_off_dot(rest);
        let noun = self.is_noun(rest)
            || (!starts_with_uppercase(rest) && self.is_noun(&uppercase_first_char(rest)));
        let p = &*PATTERNS;
        let directional = p.direction.is_match(head)
            && (self.has_tag_prefix(head, "ADJ:") || p.directional_ending.is_match(rest));
        let all_upper = !head.is_empty() && head.chars().all(char::is_uppercase);
        let all_lower = !rest.is_empty() && rest.chars().all(char::is_lowercase);
        let candidate = (directional || noun) && !all_upper && (all_lower || head.ends_with('-'));
        if !candidate || len16(rest) <= 2 {
            return false;
        }
        let rest = match rest.strip_prefix('s') {
            Some(cut) if is_needing_fugen_s(head) => cut,
            _ => rest,
        };
        self.0.spell(rest) || self.0.spell(&capitalize(rest))
    }

    /// The part of `ignoreCompoundWithIgnoredWord` for a hyphenated word (lines 3374-3403).
    fn ignore_hyphenated(&self, word: &str, words: &[&str], first: &str, last: &str) -> bool {
        let known = |w: &str| self.0.ignore_word(w) || self.0.is_ignored_in_compounds(w);
        // Everything after the first "-", and everything up to the last one.
        let after_first = word.get(first.len() + 1..).unwrap_or_default();
        let before_last = word
            .len()
            .checked_sub(last.len() + 1)
            .and_then(|end| word.get(..end))
            .unwrap_or_default();
        let unchecked = |w: &'_ str| (!self.0.ignore_word(w)).then(|| w.to_owned());
        let to_check: Vec<String> = if known(after_first) {
            unchecked(first).into_iter().collect()
        } else if known(before_last) {
            unchecked(last).into_iter().collect()
        } else {
            let others: Vec<_> = words.iter().filter(|w| !known(w)).collect();
            if others.len() == words.len() {
                return false;
            }
            others.into_iter().map(|w| (*w).to_owned()).collect()
        };
        to_check.iter().all(|w| self.0.spell(w))
    }

    /// Whether some reading's tag starts with `prefix` (`hasPosTagStartingWith`).
    pub(super) fn has_tag_prefix(&self, word: &str, prefix: &str) -> bool {
        self.0
            .readings(word)
            .iter()
            .any(|r| r.tag.as_deref().is_some_and(|t| t.starts_with(prefix)))
    }

    /// `isNoun` (lines 2485-2487).
    pub(super) fn is_noun(&self, word: &str) -> bool {
        self.has_tag_prefix(word, "SUB:")
    }

    /// `isOnlyNoun` (lines 2136-2149).
    fn is_only_noun(&self, word: &str) -> bool {
        let readings = self.0.readings(word);
        !readings.is_empty()
            && readings
                .iter()
                .all(|r| r.tag.as_deref().is_some_and(|t| t.starts_with("SUB:")))
    }
}

/// `acceptSuggestion` (lines 1959-1986).
fn accepts_suggestion(s: &str) -> bool {
    !PATTERNS.prevent.iter().any(|p| p.is_match(s))
        && !s.contains("--")
        && !java::REFUSED_ENDS.iter().any(|e| s.ends_with(e))
        && !java::REFUSED_STARTS.iter().any(|e| s.starts_with(e))
}

/// `tokenizeText`: `nonWordPattern.split`. The pattern is `(?![ß\-.])[^\p{L}]` (`de_DE.aff`'s
/// `WORDCHARS`; `HunspellRule.java` lines 546-558), or a `-` next to digits or after `°`
/// (`GermanSpellerRule.init`, lines 1811-1817).
fn tokenize_text(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let separates = |i: usize| {
        let c = chars[i];
        if c == '-' {
            let before = i.checked_sub(1).map(|j| chars[j]);
            return before.is_some_and(|b| b.is_ascii_digit() || b == '°')
                || chars.get(i + 1).is_some_and(char::is_ascii_digit);
        }
        !(c == 'ß' || c == '.' || PATTERNS.letter.is_match(c.encode_utf8(&mut [0; 4])))
    };
    let mut tokens = vec![String::new()];
    for (i, &c) in chars.iter().enumerate() {
        if separates(i) {
            tokens.push(String::new());
        } else if let Some(token) = tokens.last_mut() {
            token.push(c);
        }
    }
    // `String.split` drops trailing empty strings, unless nothing was cut.
    if tokens.len() > 1 {
        while tokens.last().is_some_and(String::is_empty) {
            tokens.pop();
        }
    }
    tokens
}

/// `StringTools.stringForSpeller` (`StringTools.java` lines 937-947): in a text with a character
/// outside the BMP, symbols become spaces, one per UTF-16 unit.
fn string_for_speller(text: &str) -> String {
    if text.chars().all(|c| c.len_utf16() == 1) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if PATTERNS
            .not_for_spelling
            .is_match(c.encode_utf8(&mut [0; 4]))
        {
            out.extend(std::iter::repeat_n(' ', c.len_utf16()));
        } else {
            out.push(c);
        }
    }
    out
}

/// `CommonFileTypes.getSuffixPattern().matcher(word).matches()`: something, a dot and a known
/// extension in any case.
fn has_file_suffix(word: &str) -> bool {
    // Java's pattern is `CASE_INSENSITIVE` without `UNICODE_CASE`: it folds ASCII letters only.
    // nosemgrep: ascii-case-fold-on-text
    let lower = word.to_ascii_lowercase();
    java::COMMON_FILE_TYPES.iter().any(|kind| {
        lower
            .strip_suffix(kind)
            .and_then(|rest| rest.strip_suffix('.'))
            .is_some_and(|name| !name.is_empty() && !name.contains(['\n', '\r']))
    })
}

/// `word.replaceFirst("mitarbeitenden?", "mitarbeiter")`.
fn replace_mitarbeitende(word: &str) -> String {
    let found = if word.contains("mitarbeitenden") {
        "mitarbeitenden"
    } else {
        "mitarbeitende"
    };
    word.replacen(found, "mitarbeiter", 1)
}

/// `isNeedingFugenS` (lines 3308-3311).
fn is_needing_fugen_s(word: &str) -> bool {
    const ENDINGS: [&str; 9] = [
        "tum", "ling", "ion", "tät", "keit", "schaft", "sicht", "ung", "en",
    ];
    ENDINGS.iter().any(|e| word.ends_with(e))
}

/// `HunspellRule.cutOffDot` (`HunspellRule.java` lines 421-423).
pub(super) fn cut_off_dot(word: &str) -> &str {
    word.strip_suffix('.').unwrap_or(word)
}

/// Java's `length()`.
pub(super) fn len16(word: &str) -> usize {
    word.encode_utf16().count()
}

/// `word` cut after `units` UTF-16 units, or before the character they end in.
fn split_at16(word: &str, units: usize) -> (&str, &str) {
    let mut seen = 0;
    let at = word.char_indices().find_map(|(i, c)| {
        seen += c.len_utf16();
        (seen > units).then_some(i)
    });
    word.split_at(at.unwrap_or(word.len()))
}

/// Java's `word.split(separator)`: trailing empty strings dropped, all of them if `word` is
/// separators alone.
pub(super) fn java_split(word: &str, separator: char) -> Vec<&str> {
    let mut parts: Vec<&str> = word.split(separator).collect();
    if word.contains(separator) {
        while parts.last().is_some_and(|p| p.is_empty()) {
            parts.pop();
        }
    }
    parts
}

/// `Character.isUpperCase(word.charAt(0))`.
fn starts_with_uppercase(word: &str) -> bool {
    word.starts_with(char::is_uppercase)
}

/// `StringUtils.capitalize`: the first character in title case.
fn capitalize(word: &str) -> String {
    map_first(word, |c| {
        let mut upper = c.to_uppercase();
        upper.next().filter(|_| upper.next().is_none())
    })
}

/// `StringUtils.uncapitalize`: the first character in lower case.
fn uncapitalize(word: &str) -> String {
    map_first(word, |c| c.to_lowercase().next())
}

fn map_first(word: &str, map: impl Fn(char) -> Option<char>) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}", map(first).unwrap_or(first), chars.as_str())
    })
}

#[cfg(test)]
pub(super) mod tests;
