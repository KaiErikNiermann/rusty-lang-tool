//! LanguageTool's rule priorities, which decide which of two overlapping matches is reported.
//!
//! Ported from LT v6.8: `Language.getRulePriority` and `Language.getPriorityForId`
//! (`languagetool-core/src/main/java/org/languagetool/Language.java:815-849`), and the
//! `getPriorityForId` overrides of `German.java:530`, `English.java:621`, `French.java:379`,
//! `Spanish.java:264` and `Russian.java:215` (all under
//! `languagetool-language-modules/<code>/src/main/java/org/languagetool/language/`). Their
//! `id2prio` maps are generated into [`crate::priority_tables`]; the tests that follow each map are
//! ported here in the order LT runs them. Branches for LT's remote `AI_*` rules, which have no
//! counterpart in this port, are left out.

use crate::priority_tables;

/// What `CleanOverlappingFilter` adds to a `picky` rule's priority (`CleanOverlappingFilter.java:35`,
/// `negativeConstant`), so that any other rule wins over it.
pub const PICKY_OFFSET: i32 = i32::MIN + 10_000;

/// `Language.getRulePriority` for a rule with `id` in the category `category`: the id's priority,
/// else the category's (`Language.java:834-849`).
///
/// Two inputs of LT's are not taken: a `prio` attribute on the rule, rule group or category (no
/// v6.8 `grammar.xml` of a configured language has one) and English's default of -50 for rules of
/// the `style` issue type (`English.java:277`; no configured English rule has that type).
#[must_use]
pub fn rule_priority(lang: &str, id: &str, category: &str) -> i32 {
    match priority_for_id(lang, id) {
        0 => priority_for_id(lang, category),
        p => p,
    }
}

/// `getPriorityForId` of `lang` for a rule or category id.
#[must_use]
pub fn priority_for_id(lang: &str, id: &str) -> i32 {
    match lang {
        "de" => german(id),
        "en" => english(id),
        "fr" => french(id),
        "es" => spanish(id),
        "ru" => russian(id),
        _ => None,
    }
    .unwrap_or_else(|| base(id))
}

/// `Language.getPriorityForId` (`Language.java:815-826`).
fn base(id: &str) -> i32 {
    if id.eq_ignore_ascii_case("TOO_LONG_SENTENCE") {
        -101
    } else if id == "REPETITIONS_STYLE" {
        -55
    } else if id.contains("STYLE") {
        -50
    } else {
        0
    }
}

fn table(map: &[(&str, i32)], id: &str) -> Option<i32> {
    map.binary_search_by(|(k, _)| (*k).cmp(id))
        .ok()
        .map(|i| map[i].1)
}

/// `German.getPriorityForId` (`German.java:530-595`).
fn german(id: &str) -> Option<i32> {
    table(priority_tables::DE, id).or_else(|| {
        if id.starts_with("DE_PROHIBITED_COMPOUNDS_") {
            Some(-4)
        } else if id.starts_with("DE_MULTITOKEN_SPELLING") {
            Some(-2)
        } else if id.starts_with("CONFUSION_RULE_") {
            Some(-1)
        } else {
            None
        }
    })
}

/// `English.getPriorityForId` (`English.java:621-679`).
fn english(id: &str) -> Option<i32> {
    if let Some(p) = table(priority_tables::EN, id) {
        return Some(p);
    }
    let p = if id.starts_with("EN_COMPOUNDS_") {
        2
    } else if id == "PRP_VBZ" {
        -2
    } else if id.starts_with("CONFUSION_RULE_") {
        -20
    } else if id == "EN_UPPER_CASE_NGRAM" {
        -12
    } else if id.starts_with("EN_MULTITOKEN_SPELLING_") {
        -9
    } else if id.starts_with("EN_GB_SIMPLE_REPLACE") || id.starts_with("EN_US_SIMPLE_REPLACE") {
        -5
    } else if id == "QB_EN_OXFORD" {
        -51
    } else if id.starts_with("EN_SIMPLE_REPLACE")
        && (id.ends_with("GRAMME") || id.ends_with("GRAMMES"))
    {
        -49
    } else if is_false_friends(id) {
        -21
    } else {
        return None;
    };
    Some(p)
}

/// `FALSE_FRIENDS_PATTERN` (`English.java:79`): the whole id matches
/// `EN_FOR_[A-Z]+_SPEAKERS_FALSE_FRIENDS.*`.
fn is_false_friends(id: &str) -> bool {
    const MID: &str = "_SPEAKERS_FALSE_FRIENDS";
    id.strip_prefix("EN_FOR_").is_some_and(|rest| {
        rest.match_indices(MID).any(|(i, _)| {
            !rest[..i].is_empty() && rest[..i].bytes().all(|b| b.is_ascii_uppercase())
        })
    })
}

/// `French.getPriorityForId` (`French.java:379-422`).
fn french(id: &str) -> Option<i32> {
    if let Some(p) = table(priority_tables::FR, id) {
        return Some(p);
    }
    let p = if id.starts_with("FR_COMPOUNDS") {
        500
    } else if matches!(
        id,
        "CAT_TYPOGRAPHIE" | "CAT_TOURS_CRITIQUES" | "CAT_HOMONYMES_PARONYMES"
    ) {
        20
    } else if id == "SON" {
        -5
    } else if id.starts_with("CAR") || id == "CONFUSION_RULE_PREMIUM" {
        -50
    } else if id.starts_with("FR_MULTITOKEN_SPELLING_") {
        -90
    } else if id.starts_with("FR_SIMPLE_REPLACE") {
        150
    } else if id.starts_with("grammalecte_") {
        -150
    } else {
        return None;
    };
    Some(p)
}

/// `Spanish.getPriorityForId` (`Spanish.java:264-309`): its equality and prefix tests come before
/// the map.
fn spanish(id: &str) -> Option<i32> {
    let p = match id {
        "CONFUSIONS2" | "RARE_WORDS" => 50,
        "MISSPELLING" | "CONFUSIONS" | "INCORRECT_EXPRESSIONS" => 40,
        "DIACRITICS" => 30,
        _ if id.starts_with("ES_SIMPLE_REPLACE_SIMPLE") => 30,
        _ if id.starts_with("ES_COMPOUNDS") => 50,
        _ => {
            return table(priority_tables::ES, id)
                .or_else(|| id.starts_with("ES_MULTITOKEN_SPELLING").then_some(-95));
        }
    };
    Some(p)
}

/// `Russian.getPriorityForId` (`Russian.java:215-229`).
fn russian(id: &str) -> Option<i32> {
    Some(match id {
        "RU_DASH_RULE" => 12,
        "RU_COMPOUNDS" => 11,
        "RUSSIAN_SIMPLE_REPLACE_RULE" => 10,
        "RUSSIAN_SPECIFIC_CASE" => 9,
        "MORFOLOGIC_RULE_RU_RU_YO" => 2,
        "MORFOLOGIC_RULE_RU_RU" => 1,
        "Word_root_repeat" => -1,
        "PUNCT_DPT_2" => -2,
        "TOO_LONG_PARAGRAPH" => -15,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{priority_for_id, priority_tables, rule_priority};

    #[test]
    fn tables_are_sorted_for_binary_search() {
        for t in [
            priority_tables::DE,
            priority_tables::EN,
            priority_tables::FR,
            priority_tables::ES,
        ] {
            assert!(t.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    #[test]
    fn the_id_wins_over_the_category() {
        // German.java:284 and :444.
        assert_eq!(rule_priority("de", "DE_COMPOUNDS", "COMPOUNDING"), 10);
        assert_eq!(rule_priority("de", "GERMAN_SPELLER_RULE", "TYPOS"), -3);
        // No priority of its own: the category's, from German's map (German.java) or else
        // Language.java's "STYLE" test.
        assert_eq!(rule_priority("de", "SOME_RULE", "STYLE"), -15);
        assert_eq!(rule_priority("de", "SOME_RULE", "WORD_STYLE"), -50);
        assert_eq!(rule_priority("de", "SOME_RULE", "GRAMMAR"), 0);
        assert_eq!(rule_priority("it", "TOO_LONG_SENTENCE", "STYLE"), -101);
    }

    #[test]
    fn prefix_tests_follow_the_map() {
        assert_eq!(priority_for_id("de", "DE_PROHIBITED_COMPOUNDS_X"), -4);
        assert_eq!(priority_for_id("en", "EN_COMPOUNDS_ICE_CREAM"), 2);
        assert_eq!(priority_for_id("en", "EN_SIMPLE_REPLACE_KILOGRAMME"), -49);
        assert_eq!(
            priority_for_id("en", "EN_FOR_DE_SPEAKERS_FALSE_FRIENDS_X"),
            -21
        );
        assert_eq!(priority_for_id("en", "EN_FOR__SPEAKERS_FALSE_FRIENDS"), 0);
        assert_eq!(priority_for_id("fr", "FR_COMPOUNDS_X"), 500);
        assert_eq!(priority_for_id("es", "CONFUSIONS2"), 50);
        assert_eq!(priority_for_id("ru", "RU_COMPOUNDS"), 11);
    }
}
