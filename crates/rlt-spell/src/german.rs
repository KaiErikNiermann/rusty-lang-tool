//! `GermanSpellerRule.isMisspelled`: LT 6.8's de-DE verdict.
//!
//! Citations are to LT 6.8's sources: `GermanSpellerRule.java`, `LineExpander.java` (both
//! `org/languagetool/rules/de/`), `HunspellRule.java` and `SpellingCheckRule.java`
//! (`org/languagetool/rules/spelling/`). The verdict is German's pattern checks
//! (`GermanSpellerRule.java:2197-2214`) over `HunspellRule.isMisspelled` (lines 429-449), which
//! asks Hunspell (1.7.1, the version LT bundles; see [`crate::hunspell`]) and then the word lists.

use std::collections::{HashMap, HashSet};

use regex::Regex;
use rlt_core::string_tools::uppercase_first_char;

use crate::hunspell::Hunspell;
use crate::lines::{load_words, read_lines};
use crate::{SpellError, VerbForms, java};

/// The Hunspell dictionary (`HunspellRule.init`, lines 505-520: `/de/hunspell/de_DE.dic`).
pub(crate) const DIC: &str = "de/hunspell/de_DE.dic";
/// Its affix file.
pub(crate) const AFF: &str = "de/hunspell/de_DE.aff";
/// `getIgnoreFileName()` (`SpellingCheckRule.java:405-407`).
pub(crate) const IGNORE: &str = "de/hunspell/ignore.txt";
/// `getSpellingFileName()`, then `getAdditionalSpellingFileNames()` (`SpellingCheckRule.java:414-425`).
pub(crate) const SPELLING: [&str; 3] = [
    "de/hunspell/spelling.txt",
    "de/hunspell/spelling_custom.txt",
    "spelling_global.txt",
];
/// `getProhibitFileName()` and `getAdditionalProhibitFileNames()` (`SpellingCheckRule.java:444-455`).
pub(crate) const PROHIBIT: [&str; 2] = [
    "de/hunspell/prohibit.txt",
    "de/hunspell/prohibit_custom.txt",
];

/// The word lists of `GermanSpellerRule`'s constructor (lines 1789-1793), in the order of
/// [`WordList`]'s variants.
pub(crate) const WORD_LISTS: [&str; 5] = [
    "de/words_infix_s.txt",
    "de/verb_stems.txt",
    "de/verb_prefixes.txt",
    "de/other_prefixes.txt",
    "de/alt_neu.csv",
];

/// One of the word lists `GermanSpellerRule` judges compounds with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordList {
    /// `wordsNeedingInfixS`: nouns that take an `s` before another noun.
    NeedsInfixS,
    /// `verbStems`.
    VerbStems,
    /// `verbPrefixes`.
    VerbPrefixes,
    /// `otherPrefixes`.
    OtherPrefixes,
    /// `oldSpelling`: words as they were spelled before the reform.
    OldSpelling,
}

/// `SpellingCheckRule.MAX_TOKEN_LENGTH` (line 64).
const MAX_TOKEN_LENGTH: usize = 200;

/// `WordTokenizer.TOKENIZING_CHARACTERS` (`WordTokenizer.java:76-88`) plus `_‚`
/// (`GermanWordTokenizer.java:27`).
const TOKENIZING_CHARACTERS: &str = concat!(
    "\u{0020}\u{00A0}\u{115f}\u{1160}\u{1680}",
    "\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}",
    "\u{2008}\u{2009}\u{200A}\u{200B}\u{200c}\u{200d}\u{200e}\u{200f}",
    "\u{2028}\u{2029}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{202f}",
    "\u{205F}\u{2060}\u{2061}\u{2062}\u{2063}\u{206A}\u{206b}\u{206c}\u{206d}",
    "\u{206E}\u{206F}\u{3000}\u{3164}\u{feff}\u{ffa0}\u{fff9}\u{fffa}\u{fffb}",
    "¦‖∣|,.;()[]{}=*#∗+×·÷<>!?:~/\\\"'«»„”“‘’`´‛′›‹…¿¡‼⁇⁈⁉™®\u{203d}\u{00B6}\u{FFEB}\u{2E2E}",
    "\u{2012}\u{2013}\u{2014}\u{2015}",
    "\u{2500}\u{3161}\u{2713}",
    "\u{25CF}\u{25CB}\u{25C6}\u{27A2}\u{25A0}\u{25A1}\u{2605}\u{274F}\u{2794}\u{21B5}\u{2756}\u{25AA}\u{2751}\u{2022}",
    "\u{2B9A}\u{2265}\u{2192}\u{21FE}\u{21C9}\u{21D2}\u{21E8}\u{21DB}",
    "\u{00b9}\u{00b2}\u{00b3}\u{2070}\u{2071}\u{2074}\u{2075}\u{2076}\u{2077}\u{2078}\u{2079}",
    "\t\n\r\u{000B}",
    "_‚",
);

/// The patterns `GermanSpellerRule.isMisspelled` and `isIgnoredNoCase` use (lines 94-112), as
/// whole-string matches (`Matcher.matches`).
struct Patterns {
    schaf: Regex,
    schafe: Regex,
    start_with_spiel: Regex,
    end_with_schafte: Regex,
    first_upper_case: Regex,
    has_no_letter_latin: Regex,
}

impl Patterns {
    fn new() -> Self {
        // Java's `.` stops at the line terminators `\n`, `\r`, U+0085, U+2028 and U+2029.
        let dot = r"[^\n\r\u{85}\u{2028}\u{2029}]";
        let whole = |p: &str| Regex::new(&format!("^(?:{p})$")).expect("valid regex");
        Self {
            schaf: whole(&format!("{dot}{{3,}}schaf(s|en)?")),
            schafe: whole(
                "(Alpenschaf|Berberschaf|Bergschaf|Blauschaf|Brillenschaf|Dachsteinschaf|Deichschaf|Dickhornschaf|Feinwollschaf|Fettschwanzschaf|Fleischschaf|Fuchsschaf|Glücksschaf|Hausschaf|Jungschaf|Karakulschaf|Klonschaf|Merinoschaf|Milchschaf|Mondschaf|Nutzschaf|Rhönschaf|Riesenwildschaf|Schaukelschaf|Schneeschaf|Steinschaf|Steppenschaf|Superschaf|Waldschaf|Weideschaf|Wildschaf|Wollschaf|Zackelschaf|Zuchtschaf|Zwergblauschaf)(s|en)?",
            ),
            start_with_spiel: whole(
                "Spielzugs?|Spielzugangs?|Spielzuganges|Spielzugbuchs?|Spielzugbüchern?|Spielzuges|Spielzugverluste?|Spielzugverluste[ns]",
            ),
            end_with_schafte: whole("[A-ZÖÄÜ][a-zöäß-]+schafte"),
            first_upper_case: whole("[A-ZÖÄÜ][a-zöäüß-]+"),
            // `pHasNoLetterLatin` (`SpellingCheckRule.java:96`); Java's `script=` is the Script
            // property, not Script_Extensions, as is the regex crate's `Script=`.
            has_no_letter_latin: whole(r"[^\p{Script=Latin}]+"),
        }
    }
}

/// The de-DE spelling rule's data, and what its `match` asks of it besides
/// [`is_misspelled`](Self::is_misspelled).
pub struct German {
    hunspell: Hunspell,
    /// `wordsToBeIgnored`.
    ignored: HashSet<String>,
    /// `wordsToBeProhibited`.
    prohibited: HashSet<String>,
    /// `wordStartsToBeProhibited`.
    prohibited_starts: Vec<String>,
    /// `wordEndingsToBeProhibited`.
    prohibited_endings: Vec<String>,
    /// `wordsToBeIgnoredInCompounds`: the `-*` lines.
    ignored_in_compounds: HashSet<String>,
    /// One set per [`WordList`].
    lists: [HashSet<String>; 5],
    patterns: Patterns,
}

type FileFn<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, SpellError>;

impl German {
    pub(crate) fn new(file: FileFn<'_>, verb_forms: &[VerbForms]) -> Result<Self, SpellError> {
        let hunspell = Hunspell::new(&file(AFF)?, &file(DIC)?)?;
        let verbs: HashMap<&str, &[String]> = verb_forms
            .iter()
            .map(|v| (v.verb.as_str(), v.forms.as_slice()))
            .collect();
        let expander = LineExpander { verbs };
        let mut german = Self {
            hunspell,
            ignored: HashSet::new(),
            prohibited: HashSet::new(),
            prohibited_starts: Vec::new(),
            prohibited_endings: Vec::new(),
            ignored_in_compounds: HashSet::new(),
            lists: std::array::from_fn(|_| HashSet::new()),
            patterns: Patterns::new(),
        };
        // `SpellingCheckRule.init` (lines 372-397).
        for path in std::iter::once(IGNORE).chain(SPELLING) {
            for line in load_words(&file(path)?) {
                german.add_ignore_line(&expander, &line)?;
            }
        }
        for path in PROHIBIT {
            for line in load_words(&file(path)?) {
                german.add_prohibited(expander.expand_line(&line)?);
            }
        }
        // `HunspellRule.addIgnoreWords()` (lines 565-577): ignore.txt's raw lines, comments left out.
        german.ignored.extend(
            read_lines(&file(IGNORE)?)
                .into_iter()
                .filter(|l| !l.starts_with('#')),
        );
        for (list, path) in german.lists.iter_mut().zip(WORD_LISTS) {
            *list = load_list(&file(path)?, path)?;
        }
        tracing::debug!(
            ignored = german.ignored.len(),
            prohibited = german.prohibited.len(),
            "loaded the de-DE speller"
        );
        Ok(german)
    }

    /// `GermanSpellerRule.addIgnoreWords(String)` (lines 1898-1911) for de-DE: a `-*` line is only
    /// for hyphenated compounds (not consulted by `isMisspelled`); every other line is expanded and
    /// each form goes through `SpellingCheckRule.addIgnoreWords` (lines 512-535), where a form that
    /// tokenizes into several tokens becomes an anti-pattern instead of an ignored word.
    fn add_ignore_line(
        &mut self,
        expander: &LineExpander<'_>,
        line: &str,
    ) -> Result<(), SpellError> {
        if let Some(word) = line.strip_suffix("-*") {
            self.ignored_in_compounds.insert(word.to_owned());
            return Ok(());
        }
        for word in expander.expand_line(line)? {
            if !is_multi_token(&word) {
                self.ignored.insert(word);
            }
        }
        Ok(())
    }

    /// `GermanSpellerRule.addProhibitedWords` (lines 3445-3454).
    fn add_prohibited(&mut self, words: Vec<String>) {
        match words.as_slice() {
            [only] if only.ends_with(".*") => {
                self.prohibited_starts
                    .push(only[..only.len() - 2].to_owned());
            }
            [first, ..] if first.starts_with(".*") => {
                // Java takes `substring(2)` of every word, assuming each starts with ".*".
                self.prohibited_endings.extend(
                    words
                        .iter()
                        .map(|w| java::substring16(w, 2, java::len16(w))),
                );
            }
            _ => self.prohibited.extend(words),
        }
    }

    /// `GermanSpellerRule.isMisspelled` (lines 2197-2214).
    #[must_use]
    pub fn is_misspelled(&self, word: &str) -> bool {
        let p = &self.patterns;
        if p.schaf.is_match(word) && !p.schafe.is_match(word) {
            let variant = replace_suffix(word, "schaf", "schaft")
                .or_else(|| replace_suffix(word, "schafs", "schaft"))
                .or_else(|| replace_suffix(word, "schafen", "schaften"))
                .unwrap_or_else(|| word.to_owned());
            if !self.is_misspelled(&variant) {
                return true;
            }
        }
        if word.starts_with("Spielzug") && !p.start_with_spiel.is_match(word) {
            return true;
        }
        if word.starts_with("Standart")
            && word != "Standarte"
            && word != "Standarten"
            && !word.starts_with("Standartenträger")
            && !word.starts_with("Standartenführer")
        {
            return true;
        }
        if word.ends_with("schafte") && p.end_with_schafte.is_match(word) {
            return true;
        }
        self.hunspell_rule_is_misspelled(word)
    }

    /// `HunspellRule.isMisspelled` (lines 429-449).
    fn hunspell_rule_is_misspelled(&self, word: &str) -> bool {
        let mut units = word.encode_utf16();
        let is_alphabetic = match (units.next(), units.next()) {
            // `Character.isAlphabetic(word.charAt(0))` for a one-unit word.
            (Some(u), None) => char::from_u32(u32::from(u)).is_some_and(java::is_alphabetic),
            _ => true,
        };
        (is_alphabetic && word != "--" && !self.hunspell.spell(word) && !self.ignore_word(word))
            || self.is_prohibited(word.strip_suffix('.').unwrap_or(word))
    }

    /// `hunspell.spell(word)`: Hunspell's own verdict, without the word lists.
    #[must_use]
    pub fn spell(&self, word: &str) -> bool {
        self.hunspell.spell(word)
    }

    /// `wordsToBeIgnoredInCompounds.contains(word)`.
    #[must_use]
    pub fn is_ignored_in_compounds(&self, word: &str) -> bool {
        self.ignored_in_compounds.contains(word)
    }

    /// Whether `word` is on `list`.
    #[must_use]
    pub fn is_listed(&self, list: WordList, word: &str) -> bool {
        self.lists[list as usize].contains(word)
    }

    /// `SpellingCheckRule.startsWithIgnoredWord(word, true)` (lines 618-647): the length in UTF-16
    /// units of the longest ignored word `word` starts with, 0 if there is none or `word` is
    /// shorter than 4 units. Java finds that prefix by binary search over the sorted words.
    #[must_use]
    pub fn starts_with_ignored_word(&self, word: &str) -> usize {
        if java::len16(word) < 4 {
            return 0;
        }
        let mut ends = word.char_indices().map(|(i, c)| i + c.len_utf8()).rev();
        ends.find(|&end| self.ignored.contains(&word[..end]))
            .map_or(0, |end| java::len16(&word[..end]))
    }

    /// `SpellingCheckRule.ignoreWord(String)` (lines 298-319).
    #[must_use]
    pub fn ignore_word(&self, word: &str) -> bool {
        if java::len16(word) > MAX_TOKEN_LENGTH {
            return true;
        }
        if self.patterns.has_no_letter_latin.is_match(word) {
            return true;
        }
        if let Some(stem) = word.strip_suffix('.') {
            if !self.is_in_ignored_set(word) {
                return self.is_ignored_no_case(stem);
            }
        }
        self.is_ignored_no_case(word)
    }

    /// `HunspellRule.isInIgnoredSet` (lines 579-586).
    fn is_in_ignored_set(&self, word: &str) -> bool {
        self.ignored.contains(word) || word == "LanguageTool" || word == "LanguageTooler"
    }

    /// `GermanSpellerRule.isIgnoredNoCase` (lines 1825-1830), with `ignoreWordsWithLength` 1
    /// (line 1814).
    fn is_ignored_no_case(&self, word: &str) -> bool {
        self.ignored.contains(word)
            || (self.patterns.first_upper_case.is_match(word)
                && self.ignored.contains(&java::to_lower(word)))
            || java::len16(word) <= 1
    }

    /// `GermanSpellerRule.isProhibited` (lines 1891-1895).
    #[must_use]
    pub fn is_prohibited(&self, word: &str) -> bool {
        self.prohibited.contains(word)
            || self
                .prohibited_starts
                .iter()
                .any(|w| word.starts_with(w.as_str()))
            || self
                .prohibited_endings
                .iter()
                .any(|w| word.ends_with(w.as_str()))
    }
}

/// `GermanSpellerRule.loadFile` (lines 1796-1809): every line but the comments, trimmed and cut at
/// the first `;`. An empty line adds the empty word.
fn load_list(bytes: &[u8], path: &str) -> Result<HashSet<String>, SpellError> {
    let mut words = HashSet::new();
    for line in read_lines(bytes) {
        if line.ends_with("_in") || EXPANDED.iter().any(|s| line.ends_with(s)) {
            return Err(bad_line(
                &format!("expansion is not supported in {path}"),
                &line,
            ));
        }
        if !line.starts_with('#') {
            let word = java::trim(&line).split(';').next().unwrap_or_default();
            words.insert(word.to_owned());
        }
    }
    Ok(words)
}

/// The line endings `EXPAND_PATTERN` (`.*/[ESNAPFT]`) matches.
const EXPANDED: [&str; 7] = ["/E", "/S", "/N", "/A", "/P", "/F", "/T"];

/// The verbs of the `prefix_verb` lines in the word lists [`German::new`] expands (the
/// `_in` gender lines excepted), sorted.
pub(crate) fn prefixed_verbs(file: FileFn<'_>) -> Result<Vec<String>, SpellError> {
    let mut verbs = std::collections::BTreeSet::new();
    for path in std::iter::once(IGNORE).chain(SPELLING).chain(PROHIBIT) {
        for line in load_words(&file(path)?) {
            if is_line_with_marker(&line, '_') {
                let cleaned = clean_tags_and_escape_chars(&line);
                if let [_, verb] = java::split(&cleaned, '_').as_slice() {
                    if *verb != "in" {
                        verbs.insert((*verb).to_owned());
                    }
                }
            }
        }
    }
    Ok(verbs.into_iter().collect())
}

/// `word.replaceFirst(suffix + "$", with)`: `Some` if `word` ends in `suffix`.
fn replace_suffix(word: &str, suffix: &str, with: &str) -> Option<String> {
    word.strip_suffix(suffix)
        .map(|stem| format!("{stem}{with}"))
}

/// Whether `GermanWordTokenizer.tokenize(line)` yields more than one token: `StringTokenizer` with
/// the delimiters returned as tokens makes one token of a line without a delimiter and of a line
/// that is a single delimiter, and none of an empty line. The e-mail and URL joining that follows
/// (`WordTokenizer.joinEMailsAndUrls`) needs an `@` or a URL, which no German word list holds
/// (checked by `no_ignore_line_is_an_email_or_url`).
fn is_multi_token(line: &str) -> bool {
    let mut chars = line.chars();
    match (chars.next(), chars.next()) {
        (None, _) | (Some(_), None) => false,
        _ => line.chars().any(|c| TOKENIZING_CHARACTERS.contains(c)),
    }
}

/// `org.languagetool.rules.de.LineExpander` (`LineExpander.java`).
struct LineExpander<'a> {
    verbs: HashMap<&'a str, &'a [String]>,
}

impl LineExpander<'_> {
    /// `expandLine` (lines 94-99).
    fn expand_line(&self, line: &str) -> Result<Vec<String>, SpellError> {
        if is_line_with_marker(line, '_') {
            self.handle_line_with_prefix(line)
        } else if is_line_with_marker(line, '/') {
            handle_line_with_flags(line)
        } else {
            Ok(vec![clean_tags_and_escape_chars(line)])
        }
    }

    /// `handleLineWithPrefix` (lines 48-92).
    fn handle_line_with_prefix(&self, line: &str) -> Result<Vec<String>, SpellError> {
        let cleaned = clean_tags_and_escape_chars(line);
        let parts = java::split(&cleaned, '_');
        let [prefix, verb] = parts.as_slice() else {
            return Err(bad_line("expected at most one '_'", line));
        };
        if prefix.contains('/') || verb.contains('/') {
            return Err(bad_line("'_' cannot be combined with '/'", line));
        }
        if *verb == "in" {
            return Ok(["_in", "_innen", "*in", "*innen", ":in", ":innen"]
                .iter()
                .map(|s| format!("{prefix}{s}"))
                .collect());
        }
        let forms = self
            .verbs
            .get(verb)
            .filter(|f| !f.is_empty())
            .ok_or_else(|| bad_line("no verb forms found", line))?;
        // The forms pass through a `HashSet`, so their order does not matter: everything ends in
        // a set.
        let mut out: Vec<String> = forms
            .iter()
            .filter(|f| !f.contains('ß') && f.chars().next().is_some_and(java::is_lower))
            .map(|f| format!("{prefix}{f}"))
            .collect();
        out.push(format!("{prefix}zu{verb}"));
        out.push(format!("{}{verb}s", uppercase_first_char(prefix)));
        Ok(out)
    }
}

/// `isLineWithVerbPrefix` / `isLineWithFlag` (lines 101-109): the marker occurs after the first
/// character, unescaped, in a line that is not a comment.
fn is_line_with_marker(line: &str, marker: char) -> bool {
    !line.starts_with('#')
        && line
            .find(marker)
            .is_some_and(|i| i > 0 && !line[..i].ends_with('\\'))
}

/// `handleLineWithFlags` (lines 111-161).
fn handle_line_with_flags(line: &str) -> Result<Vec<String>, SpellError> {
    let cleaned = clean_tags_and_escape_chars(line);
    let parts = java::split(&cleaned, '/');
    let [word, suffix] = parts.as_slice() else {
        return Err(bad_line("expected at most one slash", line));
    };
    let mut out: Vec<String> = Vec::new();
    let add = |out: &mut Vec<String>, w: &str| {
        if !out.iter().any(|x| x == w) {
            out.push(w.to_owned());
        }
    };
    for c in suffix.chars() {
        match c {
            'S' | 'N' | 'E' | 'F' => {
                add(&mut out, word);
                let ending = match c {
                    'S' => "s",
                    'N' => "n",
                    'E' => "e",
                    _ => "in",
                };
                out.push(format!("{word}{ending}"));
            }
            'T' => {
                add(&mut out, word);
                if word.ends_with("straße") || word.ends_with("strasse") {
                    out.push(replace_strasse(word, "stra"));
                }
                if word.ends_with("Straße") || word.ends_with("Strasse") {
                    out.push(replace_strasse(word, "Stra"));
                }
            }
            'A' | 'P' => {
                add(&mut out, word);
                let endings: &[&str] = if word.ends_with('e') {
                    &["r", "s", "n", "m"]
                } else {
                    &["e", "er", "es", "en", "em"]
                };
                out.extend(endings.iter().map(|e| format!("{word}{e}")));
            }
            _ => return Err(bad_line("unknown suffix", line)),
        }
    }
    Ok(out)
}

/// `word.replaceAll(stem + "(ß|ss)e", stem_abbrev + ".")`, with `stem` `stra` or `Stra`.
fn replace_strasse(word: &str, stem: &str) -> String {
    let re = Regex::new(&format!("{stem}(ß|ss)e")).expect("valid regex");
    re.replace_all(word, format!("{}.", &stem[..3]).as_str())
        .into_owned()
}

/// `cleanTagsAndEscapeChars` (lines 164-170).
fn clean_tags_and_escape_chars(s: &str) -> String {
    java::trim(&java::substring_before(s, '#').replace('\\', "")).to_owned()
}

fn bad_line(why: &str, line: &str) -> SpellError {
    SpellError::Dictionary(format!("word list line {line:?}: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_expand_as_line_expander_does() {
        // `handleLineWithFlags`, LineExpander.java:111-161.
        assert_eq!(
            handle_line_with_flags("Hund/SE").unwrap(),
            ["Hund", "Hunds", "Hunde"]
        );
        assert_eq!(
            handle_line_with_flags("schnell/A").unwrap(),
            [
                "schnell",
                "schnelle",
                "schneller",
                "schnelles",
                "schnellen",
                "schnellem"
            ]
        );
        assert_eq!(
            handle_line_with_flags("Hauptstraße/T").unwrap(),
            ["Hauptstraße", "Hauptstr."]
        );
        assert!(handle_line_with_flags("Hund/X").is_err());
    }

    #[test]
    fn markers_need_a_character_before_them_and_no_escape() {
        assert!(is_line_with_marker("ab_reisen", '_'));
        assert!(!is_line_with_marker("_reisen", '_'));
        assert!(!is_line_with_marker("a\\_b", '_'));
        assert!(!is_line_with_marker("#a_b", '_'));
    }

    #[test]
    fn gender_lines_expand_to_the_gap_forms() {
        let e = LineExpander {
            verbs: HashMap::new(),
        };
        assert_eq!(
            e.expand_line("Lehrer_in").unwrap(),
            [
                "Lehrer_in",
                "Lehrer_innen",
                "Lehrer*in",
                "Lehrer*innen",
                "Lehrer:in",
                "Lehrer:innen"
            ]
        );
    }

    #[test]
    fn verb_prefix_lines_use_the_lowercase_forms_without_eszett() {
        let forms = vec![
            "reise".to_owned(),
            "Reisen".to_owned(),
            "gereißt".to_owned(),
            "reisten".to_owned(),
        ];
        let e = LineExpander {
            verbs: HashMap::from([("reisen", forms.as_slice())]),
        };
        let mut got = e.expand_line("ab_reisen").unwrap();
        got.sort();
        assert_eq!(got, ["Abreisens", "abreise", "abreisten", "abzureisen"]);
    }

    #[test]
    fn tokenization_counts_as_string_tokenizer_does() {
        assert!(!is_multi_token("Haus"));
        assert!(!is_multi_token("."));
        assert!(!is_multi_token(""));
        assert!(is_multi_token("z.B."));
        assert!(is_multi_token("New York"));
        assert!(is_multi_token("Lehrer_in"));
    }
}
