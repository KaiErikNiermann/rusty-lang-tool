//! The compounds LanguageTool's de-DE spelling rule accepts though Hunspell does not.
//!
//! A port of `GermanSpellerRule.ignorePotentiallyMisspelledWord` and what it calls (v6.8,
//! `languagetool-language-modules/de/.../rules/de/GermanSpellerRule.java`, whose line numbers the
//! comments give). The word is split into two or three parts, whose tags, lists and joining `s`
//! decide.

use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use rlt_core::java_regex;
use rlt_core::string_tools::{is_all_uppercase, lowercase_first_char, uppercase_first_char};
use rlt_spell::WordList;

use super::spelling_patterns as java;
use super::spelling_rule::{SpellingRule, anywhere, cut_off_dot, java_split, len16, whole};

/// A Java regex with look-behind, matched against a whole string.
fn whole_backtracking(pattern: &str) -> FancyRegex {
    let translated = java_regex::for_backtracking(&java_regex::translate(pattern));
    FancyRegex::new(&format!("^(?:{translated})$")).expect("valid regex")
}

/// The patterns of lines 92-170 that judge compounds.
struct Patterns {
    compound_typos: Regex,
    compound_end_typos: Regex,
    camel_case: Regex,
    gender_star: FancyRegex,
    gender_star_anywhere: FancyRegex,
    binnen_i: FancyRegex,
    binnen_i_inside: FancyRegex,
    special_chars_singular: Regex,
    special_chars_plural: Regex,
    slash_hyphen: Regex,
    special_chars_in: Regex,
    infix_s_suffixes: Regex,
    wechselinfix: Regex,
    wechselnumerus: Regex,
    confused_prefixes: Regex,
    needs_to_be_plural: Regex,
    subnomplufem_exceptions: Regex,
    person_suffixes: Regex,
    cities_exceptions: Regex,
    invalid_part1: Regex,
    invalid_part2: Regex,
    subinf_singular_object: Regex,
    country_or_region: Regex,
    subinf: Regex,
    arbeit: Regex,
    link: Regex,
    links: Regex,
    recht: Regex,
    rechts: Regex,
    verband: Regex,
    verbands: Regex,
    wochentage: Regex,
    wochentage_s: Regex,
    wochentag: Regex,
    bach: Regex,
    bad: Regex,
    wider: Regex,
    welten: Regex,
    woerter: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let lookbehind = |p: &str| {
        FancyRegex::new(&java_regex::for_backtracking(&java_regex::translate(p)))
            .expect("valid regex")
    };
    Patterns {
        compound_typos: whole(java::COMPOUND_TYPOS),
        compound_end_typos: whole(java::COMPOUND_END_TYPOS),
        camel_case: whole(java::CAMEL_CASE),
        gender_star: lookbehind(java::GENDER_STAR),
        gender_star_anywhere: whole_backtracking(java::GENDER2_STAR2),
        binnen_i: whole_backtracking(java::POTENTIAL_BINNEN_I),
        binnen_i_inside: lookbehind(r"((?<=(\w))In)"),
        special_chars_singular: whole(java::GENDER_NEUTRAL_SPECIAL_CHRS_SIN),
        special_chars_plural: whole(java::GENDER_NEUTRAL_SPECIAL_CHRS_PLU),
        slash_hyphen: whole(java::GENDER_NEUTRAL_SLASH_HYPHEN),
        special_chars_in: anywhere(r"[\*:_/]in"),
        infix_s_suffixes: whole(java::INFIX_S_SUFFIXES),
        wechselinfix: whole(java::WECHSELINFIX),
        wechselnumerus: whole(java::WECHSELNUMERUS),
        confused_prefixes: whole(java::CONFUSED_PREFIXES),
        needs_to_be_plural: whole(java::NEEDS_TO_BE_PLURAL),
        subnomplufem_exceptions: whole(java::SUBNOMPLUFEM_EXCEPTIONS),
        person_suffixes: whole(java::PERSON_SUFFIXES),
        cities_exceptions: whole(java::CITIES_EXCEPTIONS),
        invalid_part1: whole(java::INVALID_COMP_PART_1),
        invalid_part2: whole(java::INVALID_COMP_PART_2),
        subinf_singular_object: whole(java::SUBINF_SINGULAR_OBJECT),
        // `isCountryOrRegionNomSin` and `isSubVerInf` (lines 2851, 2169).
        country_or_region: whole("EIG:NOM:SIN.+(COU|GEB|STD|WAT)"),
        subinf: whole("SUB:.*:INF"),
        arbeit: whole(java::ARBEIT_COMP),
        link: whole(java::LINK_COMP),
        links: whole(java::LINKS_COMP),
        recht: whole(java::RECHT_COMP),
        rechts: whole(java::RECHTS_COMP),
        verband: whole(java::VERBAND_COMP),
        verbands: whole(java::VERBANDS_COMP),
        wochentage: whole(java::WOCHENTAGE),
        wochentage_s: whole(java::WOCHENTAGE_S),
        wochentag: whole(java::WOCHENTAG_COMP),
        bach: whole(java::BACH_COMP),
        bad: whole(java::BAD_COMP),
        wider: whole(java::WIDER_COMP),
        welten: whole(java::WELTEN_COMP),
        woerter: whole(java::WOERTER_COMP),
    }
});

fn found(pattern: &FancyRegex, text: &str) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

/// `removeTrailingHyphen` (line 2477).
fn without_hyphen(part: &str) -> &str {
    part.strip_suffix('-').unwrap_or(part)
}

/// `removeTrailingS` (lines 2473-2475).
fn without_s(part: &str) -> &str {
    part.strip_suffix('s').unwrap_or(part)
}

/// `removeTrailingSAndHyphen` (line 2479).
fn without_s_and_hyphen(part: &str) -> &str {
    without_s(without_hyphen(part))
}

/// The second part of a two-part compound and what was found out about it.
struct Second<'p> {
    part: &'p str,
    upper: String,
}

impl SpellingRule<'_> {
    /// `ignorePotentiallyMisspelledWord` (lines 2299-2391).
    pub(super) fn ignore_potentially_misspelled(&self, word: &str) -> bool {
        let no_dot = cut_off_dot(word);
        let p = &*PATTERNS;
        // `isValidWordLength` is true for the words too short or too long to be judged.
        if len16(word) <= 5
            || len16(word) >= 40
            || word.starts_with(char::is_lowercase)
            || self.0.is_prohibited(word)
            || self.0.is_prohibited(no_dot)
            || p.compound_typos.is_match(word)
            || p.compound_end_typos.is_match(word)
        {
            return false;
        }
        // "Expert*innen" and "ExpertInnen" are split as "Expertinnen".
        let plain = match p.gender_star.find(no_dot) {
            Ok(Some(m)) => format!("{}in{}", &no_dot[..m.start()], &no_dot[m.end()..]),
            _ => no_dot.to_owned(),
        };
        if p.camel_case.is_match(&plain) {
            return false;
        }
        let Some(parts) = self.compound_parts(&plain) else {
            return false;
        };
        if !is_valid_part_length(&parts) || (parts.len() >= 2 && self.is_old_spelling(&parts)) {
            return false;
        }
        if found(&p.gender_star_anywhere, no_dot) && !self.is_valid_gender_word(&parts, no_dot) {
            return false;
        }
        match parts.as_slice() {
            [first, second] => self.two_parts(first, second),
            [first, second, third] => self.three_parts(first, second, third),
            _ => false,
        }
    }

    /// The parts of `word` (lines 2329-2364), or `None` if it has a part that rules it out.
    fn compound_parts(&self, word: &str) -> Option<Vec<String>> {
        let mut parts = self.0.split(word, true);
        if parts.len() == 1 {
            parts = self.0.split(word, false);
        }
        let parts = join_lone_s(parts);
        if !word.contains('-') {
            return Some(parts);
        }
        let by_hyphen = java_split(word, '-');
        // Java throws for a word of hyphens alone.
        let last = by_hyphen.last()?;
        if !self.is_noun(last) && self.is_noun(&uppercase_first_char(last)) {
            return None;
        }
        let misspelled =
            |w: &&str| self.0.is_misspelled(w) && self.0.is_misspelled(without_s_and_hyphen(w));
        if by_hyphen.iter().any(misspelled) {
            return None;
        }
        // `splitPartsByHyphen` (lines 2777-2802).
        let split = parts.iter().flat_map(|part| {
            if part.contains('-') {
                java_split(part, '-')
            } else {
                vec![part.as_str()]
            }
        });
        Some(restore_hyphens(split, word))
    }

    /// `isOldSpelling` (lines 2408-2423).
    fn is_old_spelling(&self, parts: &[String]) -> bool {
        let listed = |w: &str| {
            self.0
                .is_listed(WordList::OldSpelling, &uppercase_first_char(w))
                || self
                    .0
                    .is_listed(WordList::OldSpelling, &lowercase_first_char(w))
        };
        parts
            .iter()
            .any(|part| listed(without_s_and_hyphen(part)) || (part.ends_with('s') && listed(part)))
    }

    /// `isValidGenderNeutralWord` (lines 2425-2471): the parts are cut out of `word`, which still
    /// has its gender signs. Java throws if a part runs past the end; such a word is not valid.
    fn is_valid_gender_word(&self, parts: &[String], word: &str) -> bool {
        let units: Vec<u16> = word.encode_utf16().collect();
        let cut = |from: usize, to: usize| units.get(from..to).map(String::from_utf16_lossy);
        let mut start = 0;
        for part in parts {
            let mut end = start + len16(part);
            let Some(mut check) = cut(start, end) else {
                return false;
            };
            // "AktienIndex".
            if check.starts_with('I') && start > 0 {
                return false;
            }
            let p = &*PATTERNS;
            let ends_in = |w: &str, a: &str, b: &str| w.ends_with(a) || w.ends_with(b);
            if found(&p.binnen_i, &check) {
                let lower = match p.binnen_i_inside.find(&check) {
                    Ok(Some(m)) => format!("{}in{}", &check[..m.start()], &check[m.end()..]),
                    _ => check.clone(),
                };
                if self.0.is_misspelled(&lower) || !ends_in(&check, "In", "Innen") {
                    return false;
                }
            }
            if p.special_chars_singular.is_match(&check) {
                if self
                    .0
                    .is_misspelled(&p.special_chars_in.replacen(&check, 1, "in"))
                {
                    return false;
                }
                end += 1;
            }
            if p.special_chars_plural.is_match(&check) {
                if end < units.len() {
                    end += 1;
                    let Some(longer) = cut(start, end) else {
                        return false;
                    };
                    check = longer;
                }
                if self
                    .0
                    .is_misspelled(&p.special_chars_in.replacen(&check, 1, "in"))
                    || !ends_in(&check, "in", "innen")
                {
                    return false;
                }
            }
            if p.slash_hyphen.is_match(&check) {
                if end + 1 < units.len() {
                    end += 2;
                    let Some(longer) = cut(start, end) else {
                        return false;
                    };
                    check = longer;
                }
                if self.0.is_misspelled(&check.replacen("/-in", "in", 1))
                    || !ends_in(&check, "in", "innen")
                {
                    return false;
                }
            }
            start = end;
        }
        true
    }

    /// `processTwoPartCompounds` (lines 2489-2583).
    fn two_parts(&self, part1: &str, part2: &str) -> bool {
        let p = &*PATTERNS;
        let bare = without_hyphen(part1);
        if p.invalid_part1.is_match(&lowercase_first_char(bare))
            || p.invalid_part2.is_match(&lowercase_first_char(part2))
        {
            return false;
        }
        let upper1 = uppercase_first_char(part1);
        let second = Second {
            part: part2,
            upper: uppercase_first_char(part2),
        };
        // `part1` as singular or plural, without the joining `s` if only that has a lemma.
        let mut without_infix = upper1.clone();
        let mut lemma = self.noun_lemma(bare);
        if lemma.is_empty() && bare.ends_with('s') {
            lemma = self.noun_lemma(without_s_and_hyphen(part1));
            without_s(&upper1).clone_into(&mut without_infix);
        }
        let lemma = lowercase_first_char(&lemma);
        if self.refuses_number(&without_infix, &lemma, &second) {
            return false;
        }
        if p.wechselnumerus.is_match(&lemma) && !self.number_fits(part1, part2) {
            return false;
        }
        // Some pairs decide by themselves whether the `s` belongs.
        if p.wechselinfix.is_match(&lowercase_first_char(part1)) {
            return self.infix_fits(part1, part2);
        }
        let second_is_noun = self.is_noun(&second.upper);
        let second_is_misspelled = self.0.is_misspelled(&uppercase_first_char(&second.upper));
        if p.confused_prefixes.is_match(&lowercase_first_char(part1))
            && !second_is_misspelled
            && second_is_noun
        {
            return self.prefix_fits(part1, part2);
        }
        second_is_noun && !second_is_misspelled && self.first_part_fits(part1, &upper1, part2)
    }

    /// Whether `part1` has the wrong number for this compound (lines 2524-2537).
    fn refuses_number(&self, without_infix: &str, lemma: &str, second: &Second<'_>) -> bool {
        let p = &*PATTERNS;
        let verb_object = || {
            !self.is_sub_ver_inf(&second.upper)
                || p.subinf_singular_object
                    .is_match(&lowercase_first_char(second.part))
        };
        let plural = self.has_tag_prefix(without_infix, "SUB:NOM:PLU")
            && !self.has_tag_prefix(without_infix, "SUB:NOM:SIN")
            && !self.is_country_or_region(without_infix)
            && verb_object()
            && !self.needs_to_be_plural(lemma)
            && !p.wechselnumerus.is_match(lemma)
            && !p
                .wechselinfix
                .is_match(&lowercase_first_char(without_s(lemma)));
        plural
            || (self.needs_to_be_plural(lemma) && self.has_tag_prefix(without_infix, "SUB:NOM:SIN"))
    }

    /// The last cases of `processTwoPartCompounds` (lines 2554-2582), for a second part that is a
    /// noun: what `part1` must be, and whether it has its joining `s`.
    fn first_part_fits(&self, part1: &str, upper1: &str, part2: &str) -> bool {
        let bare = without_hyphen(part1);
        let noun_or_stem = || {
            self.has_tag_prefix(upper1, "SUB:NOM")
                || self.is_listed_lower(part1, WordList::VerbStems)
        };
        if bare.ends_with('s') {
            // The `s` belongs to the word, or it joins the two.
            if noun_or_stem() && !self.needs_infix_s(without_s(upper1)) {
                return true;
            }
            let stem = without_s_and_hyphen(upper1);
            if self.has_tag_prefix(without_s_and_hyphen(upper1), "SUB:NOM")
                && self.needs_infix_s(stem)
            {
                return true;
            }
        } else if noun_or_stem() && !self.needs_infix_s(upper1) {
            return true;
        }
        // An acronym ("SEO-Expertinnen") or a prefix that is no word of its own.
        let short = without_s_and_hyphen(part1);
        if (is_all_uppercase(short) && !self.0.is_misspelled(short))
            || self.is_listed_lower(part1, WordList::OtherPrefixes)
        {
            return true;
        }
        // "Schwedenreise".
        self.is_country_or_region(part1)
            && !PATTERNS
                .cities_exceptions
                .is_match(&lowercase_first_char(part2))
    }

    /// `processThreePartCompound` (lines 2585-2618).
    fn three_parts(&self, part1: &str, part2: &str, part3: &str) -> bool {
        let compound1 = format!("{part1}{part2}");
        let compound2 = format!("{}{part3}", uppercase_first_char(part2));
        let second_noun = self.is_noun(&compound2);
        if self.is_noun(&compound1) && second_noun {
            return self.two_parts(part1, without_hyphen(part2)) && self.two_parts(part2, part3);
        }
        if compound1.ends_with('s') || compound1.ends_with("s-") {
            return self.two_parts(part1, without_s_and_hyphen(part2))
                && self.two_parts(part2, part3);
        }
        if !second_noun {
            return false;
        }
        let stem = |w: &str| self.is_listed_lower(w, WordList::VerbStems);
        let other = |w: &str| self.is_listed_lower(w, WordList::OtherPrefixes);
        // "Aus-leih-stelle", "Wein-kühl-schrank", "Erwachsenen-intensiv-kurse",
        // "Horizontal-bohr-technik".
        (self.is_listed_lower(part1, WordList::VerbPrefixes) && stem(part2))
            || (self.has_tag_prefix(part1, "SUB:NOM:SIN") && stem(part2))
            || (self.has_tag_prefix(part1, "SUB:NOM") && other(part2))
            || (other(part1) && stem(part2))
    }

    /// `checkInfixSForPart1Part2Combination` (lines 2620-2664).
    fn infix_fits(&self, part1: &str, part2: &str) -> bool {
        let p = &*PATTERNS;
        let lemma = self.lemma_with_or_without_s(part2);
        let lemma = lowercase_first_char(&lemma);
        match part1 {
            "Arbeit" if p.arbeit.is_match(part2) => true,
            "Arbeits" if !p.arbeit.is_match(part2) => true,
            "Link" if p.link.is_match(&lemma) => true,
            "Links" if p.links.is_match(&lemma) => true,
            "Recht" if p.recht.is_match(&lemma) => true,
            "Rechts" if p.rechts.is_match(&lemma) => true,
            "Verband" if p.verband.is_match(&lemma) => true,
            "Verbands" if p.verbands.is_match(&lemma) => true,
            _ => {
                (p.wochentage.is_match(part1) && p.wochentag.is_match(&lemma))
                    || (p.wochentage_s.is_match(part1) && !p.wochentag.is_match(&lemma))
            }
        }
    }

    /// `checkConfusionForPart1Part2Combination` (lines 2666-2684): "Bad" or "Bade", "Wider" or
    /// "Wieder".
    fn prefix_fits(&self, part1: &str, part2: &str) -> bool {
        let p = &*PATTERNS;
        let lemma = lowercase_first_char(&self.noun_lemma(without_hyphen(part2)));
        match part1 {
            "Bad" => p.bach.is_match(&lemma) || p.bad.is_match(&lemma),
            "Bade" => !p.bad.is_match(&lemma),
            "Wider" => p.wider.is_match(&lemma),
            "Wieder" => !p.wider.is_match(&lemma),
            _ => false,
        }
    }

    /// `checkPluralForPart1Part2Combination` (lines 2686-2709): "Welt" or "Welten", "Wort" or
    /// "Wörter".
    fn number_fits(&self, part1: &str, part2: &str) -> bool {
        let p = &*PATTERNS;
        let lemma = self.lemma_with_or_without_s(part2);
        match part1 {
            "Welt" => !p.welten.is_match(&lemma),
            "Welten" => p.welten.is_match(&lemma),
            "Wort" => !p.woerter.is_match(&lemma),
            "Wörter" => p.woerter.is_match(&lemma),
            _ => false,
        }
    }

    fn lemma_with_or_without_s(&self, part: &str) -> String {
        let lemma = self.noun_lemma(without_hyphen(part));
        if lemma.is_empty() && without_hyphen(part).ends_with('s') {
            return self.noun_lemma(without_s_and_hyphen(part));
        }
        lemma
    }

    /// `findLemmaForNoun` (lines 2711-2720): the first reading's lemma of a word with a noun
    /// reading, else nothing.
    fn noun_lemma(&self, word: &str) -> String {
        let readings = self.0.readings(&uppercase_first_char(word));
        let noun = readings
            .iter()
            .any(|r| r.tag.as_deref().is_some_and(|t| t.starts_with("SUB")));
        let first = readings.into_iter().next().filter(|_| noun);
        first.and_then(|r| r.lemma).unwrap_or_default()
    }

    /// `needsInfixS` (lines 2814-2822).
    fn needs_infix_s(&self, word: &str) -> bool {
        // The tag keeps out words like "Jungs".
        (PATTERNS.infix_s_suffixes.is_match(word) && self.has_tag_prefix(word, "SUB:NOM:SIN:FEM"))
            || self.0.is_listed(WordList::NeedsInfixS, word)
    }

    /// `needsToBePlural` (lines 2824-2837).
    fn needs_to_be_plural(&self, lemma: &str) -> bool {
        let p = &*PATTERNS;
        p.needs_to_be_plural.is_match(lemma)
            || (lemma.ends_with('e')
                && self.has_tag_prefix(&uppercase_first_char(lemma), "SUB:NOM:SIN:FE")
                && !p.subnomplufem_exceptions.is_match(lemma))
            || p.person_suffixes.is_match(lemma)
    }

    /// `isCountryOrRegionNomSin` (lines 2851-2853).
    fn is_country_or_region(&self, word: &str) -> bool {
        self.has_tag_matching(word, &PATTERNS.country_or_region)
    }

    /// `isSubVerInf` (lines 2169-2176).
    fn is_sub_ver_inf(&self, word: &str) -> bool {
        self.has_tag_matching(word, &PATTERNS.subinf)
    }

    fn has_tag_matching(&self, word: &str, pattern: &Regex) -> bool {
        self.0
            .readings(word)
            .iter()
            .any(|r| r.tag.as_deref().is_some_and(|t| pattern.is_match(t)))
    }

    /// `isOtherPrefix`, `isVerbPrefix` and `isVerbStem` (lines 2855-2865): the lists hold words
    /// with a lower-case first letter.
    fn is_listed_lower(&self, word: &str, list: WordList) -> bool {
        self.0.is_listed(list, &lowercase_first_char(word))
    }
}

/// `avoidInfixSAsSingleToken` (lines 2760-2775): "Priorität", "s", "ding" to "Prioritäts",
/// "ding".
fn join_lone_s(mut parts: Vec<String>) -> Vec<String> {
    for i in (1..parts.len()).rev() {
        if parts.get(i).is_some_and(|p| p == "s") {
            let s = parts.remove(i);
            parts[i - 1].push_str(&s);
        }
    }
    parts
}

/// `restoreRemovedHyphens` (lines 2731-2758): a part gets the hyphen that follows it in `word`.
fn restore_hyphens<'p>(parts: impl Iterator<Item = &'p str>, word: &str) -> Vec<String> {
    let units: Vec<u16> = word.encode_utf16().collect();
    let mut at = 0;
    parts
        .map(|part| {
            let mut part = part.to_owned();
            if units.get(at + len16(&part)) == Some(&u16::from(b'-')) {
                part.push('-');
            }
            at += len16(&part);
            part
        })
        .collect()
}

/// `isValidPartLength` (lines 2397-2406): very short parts are easily typos.
fn is_valid_part_length(parts: &[String]) -> bool {
    match parts {
        [first, second] => len16(first) >= 3 && len16(second) >= 4,
        [first, second, third] => len16(first) >= 3 && len16(second) >= 4 && len16(third) >= 4,
        _ => false,
    }
}
