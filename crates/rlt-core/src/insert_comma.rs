//! LanguageTool's German `InsertCommaFilter`: rewrites a rule's suggestions by where a comma
//! belongs, judged from the POS tags of the suggestion's words.
//!
//! Ported from LT v6.8, `languagetool-language-modules/de/src/main/java/org/languagetool/rules/de/
//! InsertCommaFilter.java` (line numbers below are into that file). The filter reads the rendered
//! suggestions, so it runs after rendering ([`InsertComma::apply`]); the facts it needs about the
//! match are taken when the match is filtered ([`InsertComma::new`]).

use std::fmt;
use std::sync::Arc;

use crate::Lexicon;

/// `SAGT` (line 44).
fn sagt(s: &str) -> bool {
    matches!(s, "sag" | "Sag" | "sagt" | "Sagt")
}

/// `DER_ETC` (line 45).
fn der_etc(s: &str) -> bool {
    matches!(
        s,
        "der"
            | "die"
            | "das"
            | "seine"
            | "ihre"
            | "deine"
            | "unsere"
            | "meine"
            | "folgender"
            | "dieser"
    )
}

/// `DENKE_ETC` (line 46).
fn denke_etc(s: &str) -> bool {
    matches!(
        s,
        "denke" | "dachte" | "glaube" | "schätze" | "vermute" | "behaupte"
    )
}

/// `BEI_FUER_MIT` (line 47).
fn bei_fuer_mit(s: &str) -> bool {
    matches!(s, "bei" | "für" | "mit")
}

/// `DIR_ETC` (line 48): `[Di]ir|[Dd]ich|[Ee]uer|[Ee]uch`. The first class is LT's typo for
/// `[Dd]`, so it accepts `Dir` and `iir`, not `dir`.
fn dir_etc(s: &str) -> bool {
    matches!(
        s,
        "Dir" | "iir" | "dich" | "Dich" | "euer" | "Euer" | "euch" | "Euch"
    )
}

/// Java's `Pattern.compile("\\s").split(s)`: split at each of ` \t\n\x0B\f\r`, dropping trailing
/// empty parts; a string without such a character is one part.
fn split_whitespace_java(s: &str) -> Vec<&str> {
    let is_ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r');
    if !s.contains(is_ws) {
        return vec![s];
    }
    let mut parts: Vec<&str> = s.split(is_ws).collect();
    while parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
}

/// What the filter needs from the match, with the lexicon that tags the suggestion's words.
pub(crate) struct InsertComma {
    lexicon: Arc<dyn Lexicon>,
    /// `patternTokenPos`: the match's first token, counted in its sentence (sentence start is 0).
    pattern_token_pos: usize,
    /// The sentence's first token has a tag starting with `ADV:` (line 80).
    first_token_adv: bool,
    /// The match's first token has a tag starting with `VER:` (line 85).
    match_first_ver: bool,
    /// The match's second token, if any (line 86).
    match_second: Option<String>,
}

impl fmt::Debug for InsertComma {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InsertComma")
            .field("pattern_token_pos", &self.pattern_token_pos)
            .field("first_token_adv", &self.first_token_adv)
            .field("match_first_ver", &self.match_first_ver)
            .field("match_second", &self.match_second)
            .finish_non_exhaustive()
    }
}

impl InsertComma {
    pub(crate) fn new(
        lexicon: Arc<dyn Lexicon>,
        pattern_token_pos: usize,
        first_token_adv: bool,
        match_first_ver: bool,
        match_second: Option<String>,
    ) -> Self {
        Self {
            lexicon,
            pattern_token_pos,
            first_token_adv,
            match_first_ver,
            match_second,
        }
    }

    /// The suggestions the filter makes from the rendered ones (lines 52-116); empty when none of
    /// its cases applies.
    pub(crate) fn apply(&self, rendered: &[String]) -> Vec<String> {
        rendered
            .iter()
            .filter_map(|r| self.rewrite(&split_whitespace_java(r)))
            .collect()
    }

    /// Whether `GermanTagger` gives `word` alone a tag starting with `prefix` (`hasTag`, lines 122-124).
    fn has_tag(&self, word: &str, prefix: &str) -> bool {
        self.lexicon
            .word_tags(word)
            .iter()
            .any(|t| t.starts_with(prefix))
    }

    /// One suggestion's rewrite, split at whitespace into `parts`.
    fn rewrite(&self, parts: &[&str]) -> Option<String> {
        let tag = |i: usize, prefix: &str| self.has_tag(parts[i], prefix);
        match parts.len() {
            2 => Some(format!("{}, {}", parts[0], parts[1])),
            3 => {
                if tag(0, "VER:") && tag(1, "PRO:PER:") {
                    // "Ich hoffe(,) es geht Ihnen gut." (lines 64-66)
                    Some(format!("{}, {} {}", parts[0], parts[1], parts[2]))
                } else if sagt(parts[0]) && parts[1] == "mal" && tag(2, "VER:") {
                    // "Sag mal(,) hast du" (lines 67-69)
                    Some(format!("{} {}, {}", parts[0], parts[1], parts[2]))
                } else if tag(0, "VER:") && tag(1, "ADV:") && tag(2, "VER:") {
                    // "Ich denke(,) hier kann aber auch ..." (lines 70-72)
                    Some(format!("{}, {} {}", parts[0], parts[1], parts[2]))
                } else {
                    None
                }
            }
            4..=7 => self.rewrite_long(parts),
            _ => None,
        }
    }

    /// Lines 74-109: four to seven words, only near the sentence start (line 80).
    fn rewrite_long(&self, parts: &[&str]) -> Option<String> {
        if !(self.pattern_token_pos <= 2 || self.pattern_token_pos == 3 && self.first_token_adv) {
            return None;
        }
        let tag = |i: usize, prefix: &str| self.has_tag(parts[i], prefix);
        let rest1 = parts[1..].join(" ");
        if parts.len() == 5
            && tag(0, "VER:")
            && tag(1, "ART:")
            && tag(2, "SUB:")
            && tag(3, "SUB:")
            && tag(4, "VER:")
        {
            // "Ist der Kunde Verbraucher(,) gilt ..." (lines 81-83)
            Some(format!(
                "{} {} {} {},",
                parts[0], parts[1], parts[2], parts[3]
            ))
        } else if parts.len() == 4
            && self.match_first_ver
            && self.match_second.as_deref().is_some_and(der_etc)
        {
            // "Aristoteles meint(,) das Genussleben führe nicht zum Glück." (lines 84-88)
            Some(format!("{}, {rest1}", parts[0]))
        } else if tag(0, "VER:") && tag(1, "PRO:POS:") && tag(2, "SUB:") {
            // "Ich glaube(,) eure Premium-Accounts sind noch aktiv." (lines 89-91)
            Some(format!("{}, {rest1}", parts[0]))
        } else if tag(0, "VER:") && tag(1, "PRO:PER:") && tag(2, "ADV:INR") {
            // "Weißt du(,) warum diese Regel aus ist?" (lines 92-95)
            Some(format!(
                "{} {}, {}",
                parts[0],
                parts[1],
                parts[2..].join(" ")
            ))
        } else if tag(0, "VER:") && tag(1, "PRO:POS:") && tag(2, "ADJ:") {
            // "Ich glaube(,) eure individuellen Premium-Accounts sind noch aktiv." (lines 96-98)
            Some(format!("{}, {rest1}", parts[0]))
        } else if denke_etc(parts[0]) && tag(1, "PRO:DEM:") && tag(2, "SUB:") {
            // "Ich schätze(,) diese Krawatte passt gut zum Anzug." (lines 99-101)
            Some(format!("{}, {rest1}", parts[0]))
        } else if self.pattern_token_pos == 1
            && bei_fuer_mit(parts[1])
            && dir_etc(parts[2])
            && tag(3, "VER:")
        {
            // "Hoffe(,) bei euch ist alles gut." (lines 102-106)
            Some(format!("{}, {rest1}", parts[0]))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lexicon over a literal word → tags table.
    struct Table(Vec<(&'static str, Vec<&'static str>)>);

    impl Lexicon for Table {
        fn word_tags(&self, word: &str) -> Vec<String> {
            self.0
                .iter()
                .find(|(w, _)| *w == word)
                .map(|(_, t)| t.iter().map(|&t| t.to_owned()).collect())
                .unwrap_or_default()
        }

        fn similar_words(&self, _word: &str) -> Option<Vec<String>> {
            None
        }
    }

    fn filter(pos: usize) -> InsertComma {
        InsertComma::new(
            Arc::new(Table(vec![
                ("hoffe", vec!["VER:1:SIN:PRÄ:SFT"]),
                ("es", vec!["PRO:PER:NOM:SIN:NEU"]),
                ("hast", vec!["VER:2:SIN:PRÄ:NON"]),
                ("denke", vec!["VER:1:SIN:PRÄ:SFT"]),
                ("hier", vec!["ADV:LOK"]),
                ("sollten", vec!["VER:MOD:1:PLU:PRT"]),
                ("Hoffe", vec!["VER:1:SIN:PRÄ:SFT"]),
                ("ist", vec!["VER:3:SIN:PRÄ:NON"]),
            ])),
            pos,
            false,
            false,
            None,
        )
    }

    fn apply(f: &InsertComma, s: &str) -> Vec<String> {
        f.apply(&[s.to_owned()])
    }

    #[test]
    fn two_words_always_take_a_comma() {
        assert_eq!(apply(&filter(5), "ankamen waren"), ["ankamen, waren"]);
    }

    #[test]
    fn three_words_follow_their_tags() {
        let f = filter(2);
        assert_eq!(apply(&f, "hoffe es geht"), ["hoffe, es geht"]);
        assert_eq!(apply(&f, "Sag mal hast"), ["Sag mal, hast"]);
        assert_eq!(apply(&f, "denke hier sollten"), ["denke, hier sollten"]);
        assert_eq!(apply(&f, "x y z"), [] as [String; 0]);
    }

    #[test]
    fn longer_suggestions_only_near_the_sentence_start() {
        assert_eq!(
            apply(&filter(1), "Hoffe bei euch ist"),
            ["Hoffe, bei euch ist"]
        );
        assert_eq!(apply(&filter(4), "Hoffe bei euch ist"), [] as [String; 0]);
        // `[Di]ir` (line 48) does not accept `dir`.
        assert_eq!(apply(&filter(1), "Hoffe bei dir ist"), [] as [String; 0]);
    }

    #[test]
    fn splits_like_java() {
        assert_eq!(split_whitespace_java("a  b "), ["a", "", "b"]);
        assert_eq!(split_whitespace_java(""), [""]);
        assert_eq!(split_whitespace_java(" a"), ["", "a"]);
    }
}
