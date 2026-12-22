//! The rule's branches over a few hand-picked words.

use std::collections::{HashMap, HashSet};

use super::*;

/// Sources held in small tables: a word is known to Hunspell if `spelled` has it.
#[derive(Default)]
struct Fake {
    spelled: HashSet<&'static str>,
    ignored: HashSet<&'static str>,
    tags: HashMap<&'static str, Vec<Reading>>,
    splits: HashMap<&'static str, Vec<&'static str>>,
    lists: Vec<(WordList, &'static str)>,
}

impl Fake {
    fn new(spelled: &[&'static str]) -> Self {
        Self {
            spelled: spelled.iter().copied().collect(),
            ..Self::default()
        }
    }

    fn noun(mut self, word: &'static str, tag: &str) -> Self {
        let reading = Reading::new(word, format!("SUB:{tag}"));
        self.tags.entry(word).or_default().push(reading);
        self
    }

    fn split_as(mut self, word: &'static str, parts: &[&'static str]) -> Self {
        self.splits.insert(word, parts.to_vec());
        self
    }

    fn list(mut self, list: WordList, word: &'static str) -> Self {
        self.lists.push((list, word));
        self
    }

    fn reports(&self, word: &str) -> bool {
        SpellingRule(self).reports(word)
    }
}

impl Sources for Fake {
    fn is_misspelled(&self, word: &str) -> bool {
        !word.is_empty() && !self.spell(word) && !self.ignore_word(word)
    }
    fn spell(&self, word: &str) -> bool {
        self.spelled.contains(word)
    }
    fn is_prohibited(&self, _word: &str) -> bool {
        false
    }
    fn ignore_word(&self, word: &str) -> bool {
        len16(word) <= 1 || self.ignored.contains(word)
    }
    fn starts_with_ignored_word(&self, word: &str) -> usize {
        let starts = |w: &&&str| word.starts_with(**w);
        self.ignored
            .iter()
            .filter(starts)
            .map(|w| len16(w))
            .max()
            .unwrap_or(0)
    }
    fn is_ignored_in_compounds(&self, _word: &str) -> bool {
        false
    }
    fn is_listed(&self, list: WordList, word: &str) -> bool {
        self.lists.contains(&(list, word))
    }
    fn readings(&self, word: &str) -> Vec<Reading> {
        self.tags.get(word).cloned().unwrap_or_default()
    }
    fn split(&self, word: &str, _strict: bool) -> Vec<String> {
        let parts = self.splits.get(word).cloned().unwrap_or_else(|| vec![word]);
        parts.into_iter().map(str::to_owned).collect()
    }
}

fn breakfast() -> Fake {
    Fake::new(&["Rohkost", "Frühstück"])
        .noun("Rohkost", "NOM:SIN:FEM")
        .noun("Frühstück", "NOM:SIN:NEU")
        .split_as("Rohkostfrühstück", &["Rohkost", "frühstück"])
}

#[test]
fn a_compound_of_two_nouns_is_accepted() {
    assert!(!breakfast().reports("Rohkostfrühstück"));
    // Unsplit, or with a second part that is no noun, it stays reported.
    assert!(breakfast().reports("Rohkostfrühstuck"));
}

#[test]
fn old_spellings_and_listed_infix_s_nouns_are_refused() {
    let old = breakfast().list(WordList::OldSpelling, "Frühstück");
    assert!(old.reports("Rohkostfrühstück"));
    let infix = breakfast().list(WordList::NeedsInfixS, "Rohkost");
    assert!(infix.reports("Rohkostfrühstück"));
}

#[test]
fn a_verb_stem_or_prefix_may_come_first() {
    let base = || {
        Fake::new(&["Zeit"])
            .noun("Zeit", "NOM:SIN:FEM")
            .split_as("Kennenlernzeit", &["Kennenlern", "zeit"])
    };
    assert!(base().reports("Kennenlernzeit"));
    let stem = base().list(WordList::VerbStems, "kennenlern");
    assert!(!stem.reports("Kennenlernzeit"));
    let prefix = base().list(WordList::OtherPrefixes, "kennenlern");
    assert!(!prefix.reports("Kennenlernzeit"));
}

#[test]
fn hanging_hyphens_and_known_beginnings() {
    let mut fake = Fake::new(&["diagramm", "Diagramm"]).noun("diagramm", "NOM:SIN:NEU");
    fake.ignored.insert("Feynman");
    assert!(!fake.reports("Feynmandiagramm"));
    assert!(!fake.reports("Feynman-Diagramm"));
    assert!(fake.reports("Feynman-Diagrmm"));
}

#[test]
fn elatives_file_names_and_urls_are_accepted() {
    let fake = Fake::new(&["schlau"]);
    for word in ["superschlau", "bericht.PDF", "www.example", "a@example.org"] {
        assert!(!fake.reports(word), "{word}");
    }
    assert!(fake.reports("superschlua"));
    assert!(fake.reports("bericht.pdfx"));
}

#[test]
fn words_are_cut_as_hunspells_are() {
    assert_eq!(tokenize_text("3sat"), ["", "sat"]);
    assert_eq!(tokenize_text("Expert*in"), ["Expert", "in"]);
    assert_eq!(tokenize_text("5-Jahres-Plan."), ["", "", "Jahres-Plan."]);
    assert_eq!(tokenize_text("12"), [] as [&str; 0]);
    assert_eq!(tokenize_text(""), [""]);
}

#[test]
fn java_split_drops_trailing_empty_parts() {
    assert_eq!(java_split("a-b--", '-'), ["a", "b"]);
    assert_eq!(java_split("-a", '-'), ["", "a"]);
    assert_eq!(java_split("--", '-'), [] as [&str; 0]);
    assert_eq!(java_split("a", '-'), ["a"]);
}
