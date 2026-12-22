//! Tagging German words as LanguageTool does.
//!
//! A port of `GermanTagger.tag` (`languagetool-language-modules/de/src/main/java/org/languagetool/
//! tagging/de/GermanTagger.java`, v6.8). A word the dictionary has gets its readings. Any other is
//! read, in this order, as a word of the spelling list with a verb prefix or adjective ending, as a
//! compound, as a short imperative or a noun made from an adjective, or as a prefix with a known
//! word after it. Several steps depend on the words around it, so a sentence is tagged as a whole.

mod compounds;
mod lists;
mod spelling_patterns;
mod spelling_rule;
mod splitter;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use fst::{Map, Set, SetBuilder, Streamer};
use regex::Regex;
use rkyv::{Archive, Deserialize, Serialize};
use rlt_core::Reading;
use rlt_core::string_tools::{lowercase_first_char, uppercase_first_char};

use crate::tagger::{GermanSources, Tagger, TaggerError, verified};
use lists::{
    ADJECTIVE_E, ADJECTIVE_EM, ADJECTIVE_EN, ADJECTIVE_ER, ADJECTIVE_ES, EXTRA_PARTS, EXTRA_SPLITS,
    NON_SEPARABLE_PREFIXES, NOT_A_VERB, NOT_COMPOUND_PREFIXES, PARTICIPLE_LIKE_PAST,
    PARTICIPLE_LIKE_PRESENT, SEPARABLE_PREFIXES,
};
pub(crate) use spelling_rule::reports;
use splitter::Splitter;

const IMPERATIVE_SINGULAR: &str = "VER:IMP:SIN";

/// The word lists the tagger has besides its dictionary, as the artifact stores them.
#[derive(Debug, Default, Archive, Serialize, Deserialize)]
pub(crate) struct WordLists {
    /// The parts compounds are made of, as an `fst::Set`.
    parts: Vec<u8>,
    /// Words split by hand: in lower case, with their parts.
    exceptions: Vec<(String, Vec<String>)>,
    /// `prefix_verb` lines of the spelling list, as an `fst::Set`.
    prefix_verbs: Vec<u8>,
    /// Its adjectives, as an `fst::Map`: 1 for a participle.
    adjectives: Vec<u8>,
    /// The imperatives LT removes from the dictionary: form, lemma and tag.
    removed: Vec<(String, String, String)>,
}

impl WordLists {
    /// # Errors
    /// Returns [`TaggerError::Fst`] if a list cannot be built.
    pub(crate) fn new(sources: &GermanSources<'_>) -> Result<Self, TaggerError> {
        let lines = |s: &'static str| move |l: &&str| !l.is_empty() && !l.starts_with(s);
        let part_words = sources.parts.lines().map(str::trim).filter(lines("#"));
        let mut splits: HashMap<String, Vec<String>> = HashMap::new();
        let mut add = |parts: Vec<String>| {
            splits.insert(parts.concat().to_lowercase(), parts);
        };
        for line in sources.exceptions.lines().map(str::trim).filter(lines("#")) {
            let (word, suffixes) = match line.strip_suffix("/NS") {
                Some(word) => (word, &["", "n", "s"][..]),
                None => (line, &[""][..]),
            };
            for suffix in suffixes {
                add(format!("{word}{suffix}")
                    .split('|')
                    .map(str::to_owned)
                    .collect());
            }
        }
        for split in EXTRA_SPLITS {
            add(split.split('|').map(str::to_owned).collect());
        }
        let mut exceptions: Vec<_> = splits.into_iter().collect();
        exceptions.sort_unstable();

        // `CachingWordListLoader`, `initExpansionInfos`.
        let mut prefix_verbs = Vec::new();
        let mut adjectives = Vec::new();
        for line in sources.spelling.lines().filter(lines("#")) {
            let line = line.split('#').next().unwrap_or_default().trim();
            let word = line.split('/').next().unwrap_or_default().to_owned();
            if line.ends_with("/P") {
                adjectives.push((word, 1));
            } else if line.ends_with("/A") {
                // Comparatives and superlatives have other tags.
                if !line.ends_with("ste/A") && !line.ends_with("er/A") {
                    adjectives.push((word, 0));
                }
            } else if line.contains('_') && !line.ends_with("_in") {
                let mut parts = line.split('_');
                if let (Some(prefix), Some(verb)) = (parts.next(), parts.next()) {
                    prefix_verbs.push(format!("{prefix}_{verb}"));
                }
            }
        }
        let mut removed: Vec<_> = (sources.removed.iter())
            .filter(|(_, _, tag)| tag.starts_with(IMPERATIVE_SINGULAR))
            .cloned()
            .collect();
        removed.sort();
        adjectives.sort();
        adjectives.dedup_by(|a, b| a.0 == b.0);
        let extra = EXTRA_PARTS.iter().copied();
        Ok(Self {
            parts: set(part_words.chain(extra).map(str::to_lowercase).collect())?,
            exceptions,
            removed,
            prefix_verbs: set(prefix_verbs)?,
            adjectives: Map::from_iter(adjectives)
                .map(|m| m.into_fst().into_inner())
                .map_err(|e| TaggerError::Fst(e.to_string()))?,
        })
    }
}

/// `words` as the bytes of an `fst::Set`.
fn set(mut words: Vec<String>) -> Result<Vec<u8>, TaggerError> {
    words.sort_unstable();
    words.dedup();
    let mut builder = SetBuilder::memory();
    builder
        .extend_iter(words)
        .and_then(|()| builder.into_inner())
        .map_err(|e| TaggerError::Fst(e.to_string()))
}

/// The loaded [`WordLists`].
pub(crate) struct German {
    pub(crate) splitter: Splitter,
    prefix_verbs: Set<Vec<u8>>,
    /// The bytes of the longest prefix of those.
    longest_prefix: usize,
    adjectives: Map<Vec<u8>>,
    /// See [`WordLists::removed`].
    removed: Vec<(String, String, String)>,
}

impl German {
    /// # Errors
    /// Returns [`TaggerError::Fst`] if a list is malformed.
    pub(crate) fn new(lists: WordLists) -> Result<Self, TaggerError> {
        let prefix_verbs: Set<_> = verified(lists.prefix_verbs)?.into();
        let mut longest_prefix = 0;
        let mut listed = prefix_verbs.stream();
        while let Some(line) = listed.next() {
            let prefix = line.iter().position(|b| *b == b'_').unwrap_or_default();
            longest_prefix = longest_prefix.max(prefix);
        }
        Ok(Self {
            splitter: Splitter {
                parts: verified(lists.parts)?.into(),
                exceptions: lists.exceptions.into_iter().collect(),
            },
            prefix_verbs,
            longest_prefix,
            adjectives: verified(lists.adjectives)?.into(),
            removed: lists.removed,
        })
    }

    /// The ways to cut `word` after what may be the prefix of a listed verb.
    fn verb_splits<'w>(&self, word: &'w str) -> impl Iterator<Item = (&'w str, &'w str)> + use<'w> {
        let longest = self.longest_prefix;
        let cuts = word.char_indices().map(|(i, _)| i).skip(1);
        cuts.take_while(move |&i| i <= longest)
            .map(|i| word.split_at(i))
    }
}

/// LT's compound splitter, for the synthesizer's compound fallback.
#[derive(Clone)]
pub struct CompoundSplitter(Arc<Tagger>);

impl CompoundSplitter {
    /// `None` if the dictionary comes without German's word lists.
    pub(crate) fn new(tagger: &Arc<Tagger>) -> Option<Self> {
        tagger.german.as_ref()?;
        Some(Self(Arc::clone(tagger)))
    }

    /// The parts of `word` before the last one, joined, and the last; `None` if it has only one.
    #[must_use]
    pub fn split_last(&self, word: &str) -> Option<(String, String)> {
        let mut parts = self.0.german.as_ref()?.splitter.split(word);
        let last = parts.pop().filter(|_| !parts.is_empty())?;
        Some((parts.concat(), last))
    }
}

/// `mitarbeitendenPattern`.
static STAFF: LazyLock<Regex> =
    LazyLock::new(|| regex("^[A-ZÖÄÜ][a-zöäüß]{2,25}(mitarbeitenden?)$"));
/// `innenPattern1`, `innenPattern2`.
static GENDER_GAP_DASH: LazyLock<Regex> =
    LazyLock::new(|| regex("^in(?:nen)-[A-ZÖÄÜ][a-zöäüß-]+$"));
static GENDER_GAP_COMPOUND: LazyLock<Regex> = LazyLock::new(|| regex("^innen[a-zöäüß-]+$"));

#[expect(clippy::expect_used, reason = "the patterns above are constant")]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// A sentence to tag: all its tokens, whitespace included, as LT's tokenizer gives them.
pub(crate) struct Sentence<'a> {
    words: &'a [&'a str],
    /// Where each word is first: LT finds a word's neighbours by asking for its first place.
    first_places: HashMap<&'a str, usize>,
    dict: &'a Tagger,
    german: &'a German,
}

/// The word being tagged.
#[derive(Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    /// Its index in the sentence.
    index: usize,
    /// Whether the sentence starts with this word: LT asks for the first place it occurs in.
    opens: bool,
}

impl Word<'_> {
    /// Written as inside a sentence, or its first word: whether it can be a verb.
    fn may_be_verb(self) -> bool {
        self.opens || lowercase_first_char(self.text) == self.text
    }

    /// The same for a word that must be in lower case throughout.
    fn is_lower_or_opens(self) -> bool {
        self.opens || self.text.to_lowercase() == self.text
    }
}

fn starts_with_any(word: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| word.starts_with(p))
}

fn contains_any(word: &str, parts: &[&str]) -> bool {
    parts.iter().any(|p| word.contains(p))
}

fn starts_uppercase(word: &str) -> bool {
    word.starts_with(char::is_uppercase)
}

/// All lower case, or only its first letter upper case: not `CamelCase` or `ALLCAPS`.
fn is_plainly_cased(word: &str, lower: &str) -> bool {
    word == lower || word == uppercase_first_char(lower)
}

/// The last three letters of a verb's tag: `SFT` (weak) or `NON`.
fn inflection(tag: &str) -> &str {
    let at = tag.char_indices().rev().nth(2).map_or(0, |(i, _)| i);
    &tag[at..]
}

/// `word.matches(".*i.+")`: there is an `i` before the last letter ("aufnimm").
fn has_inner_i(word: &str) -> bool {
    let mut letters = word.chars();
    letters.next_back();
    letters.any(|c| c == 'i')
}

/// The adjective endings with their tags, without `ADJ:`.
const ENDINGS: [(&str, &[&str]); 5] = [
    ("e", ADJECTIVE_E),
    ("em", ADJECTIVE_EM),
    ("en", ADJECTIVE_EN),
    ("er", ADJECTIVE_ER),
    ("es", ADJECTIVE_ES),
];

impl<'a> Sentence<'a> {
    pub(crate) fn new(words: &'a [&'a str], dict: &'a Tagger, german: &'a German) -> Self {
        let mut first_places = HashMap::with_capacity(words.len());
        for (i, &word) in words.iter().enumerate() {
            first_places.entry(word).or_insert(i);
        }
        Self {
            words,
            first_places,
            dict,
            german,
        }
    }

    /// Call `found` with the readings of each word; none for an unknown one.
    pub(crate) fn tag(&self, mut found: impl FnMut(usize, Vec<Reading>)) {
        // `firstWord`: until the first unknown word made of letters and digits, wherever that is.
        let mut first_word = true;
        let mut offset = 0;
        let mut previous = "";
        for (index, &text) in self.words.iter().enumerate() {
            let word = Word {
                text,
                index,
                opens: self.words[0] == text,
            };
            let mut known = self.gender_gap(index).unwrap_or_else(|| self.lookup(text));
            if known.is_empty() && (first_word || previous == ":") {
                known = self.lookup(&text.to_lowercase());
                first_word = !text.chars().all(char::is_alphanumeric);
            } else if offset == 0 || known.is_empty() && offset > 1 && self.opens_speech(text) {
                known.extend(self.lookup(&text.to_lowercase()));
            }
            let readings = if known.is_empty() {
                self.unknown(word, offset == 0)
            } else {
                self.with_verb_forms(word, known)
            };
            found(index, readings);
            offset += text.encode_utf16().count();
            previous = text;
        }
    }

    /// The dictionary's readings of exactly `word`.
    fn lookup(&self, word: &str) -> Vec<Reading> {
        self.dict.readings_exact(word)
    }

    /// Whether `word`'s first occurrence opens direct speech: `: „word`.
    fn opens_speech(&self, word: &str) -> bool {
        self.first_places
            .get(word)
            .is_some_and(|&i| i > 2 && self.words[i - 1] == "„" && self.words[i - 3] == ":")
    }

    /// The readings of a word before a gender gap: "jede*r", "Werkstudent:innen-Zielgruppe".
    fn gender_gap(&self, index: usize) -> Option<Vec<Reading>> {
        let word = self.words[index];
        let [gap, ending] = self.words.get(index + 1..index + 3)? else {
            return None;
        };
        if !matches!(*gap, "*" | ":" | "_" | "/") {
            return None;
        }
        if matches!(*ending, "in" | "innen" | "r" | "e") {
            let mut readings = self.lookup(word);
            readings.extend(self.lookup(&format!("{word}{ending}")));
            Some(readings)
        } else if GENDER_GAP_DASH.is_match(ending) {
            Some(self.lookup(ending.rsplit('-').next()?))
        } else if GENDER_GAP_COMPOUND.is_match(ending) {
            let (_, last) = ending.rsplit_once("innen")?;
            Some(self.lookup(&uppercase_first_char(last)))
        } else {
            None
        }
    }

    /// A known word's readings, with the first person of a weak verb where the dictionary has only
    /// the imperative, and the other way round (lines 319-342).
    fn with_verb_forms(&self, word: Word<'_>, mut readings: Vec<Reading>) -> Vec<Reading> {
        const FIRST_PERSON: &str = "VER:1:SIN:PRÄ:SFT";
        const IMPERATIVE: &str = "VER:IMP:SIN:SFT";
        let lower = word.text.to_lowercase();
        if starts_with_any(&lower, SEPARABLE_PREFIXES)
            || starts_with_any(&lower, NOT_A_VERB)
            || !is_plainly_cased(word.text, &lower)
            || !word.may_be_verb()
        {
            return readings;
        }
        let (prefix, stem) = match strip_prefix(&lower, NON_SEPARABLE_PREFIXES) {
            Some((prefix, stem)) => (prefix, stem),
            None => ("", word.text),
        };
        if matches!(stem, "gar" | "mal" | "null" | "trotz") {
            return readings;
        }
        for verb in self.lookup(stem) {
            for (has, add) in [(IMPERATIVE, FIRST_PERSON), (FIRST_PERSON, IMPERATIVE)] {
                if tag_of(&verb).starts_with(has)
                    && !readings.iter().any(|r| tag_of(r).contains(add))
                {
                    readings.push(Reading::new(format!("{prefix}{}", lemma_of(&verb)), add));
                }
            }
        }
        readings
    }

    /// The readings of a word the dictionary does not have (lines 343-657).
    fn unknown(&self, word: Word<'_>, at_start: bool) -> Vec<Reading> {
        let text = word.text;
        if text.chars().all(char::is_whitespace) {
            return Vec::new();
        }
        if let Some(readings) = self
            .listed_verb(word)
            .or_else(|| self.listed_verb_as_noun(text))
            .or_else(|| self.listed_adjective(text))
        {
            return readings;
        }
        if let Some(adjective) = text.strip_suffix("erweise") {
            if self
                .lookup(adjective)
                .iter()
                .any(|r| tag_of(r).starts_with("ADJ"))
            {
                return adjective_readings(text, ADJECTIVE_E, false)
                    .chain([Reading::new(text, "ADJ:PRD:GRU")])
                    .collect();
            }
        }
        if let Some(staff) = STAFF.captures(text).and_then(|c| c.get(1)) {
            let lemma = format!("{}mitarbeitende", &text[..staff.start()]);
            let known = self.lookup(&uppercase_first_char(staff.as_str()));
            return known
                .iter()
                .map(|r| Reading::new(lemma.as_str(), tag_of(r)))
                .collect();
        }
        let parts = self.german.splitter.split(text);
        if parts.len() > 1 {
            return self.compound(word, &parts);
        }
        self.imperative(word, at_start)
            .or_else(|| self.noun_from_adjective(text))
            .unwrap_or_else(|| self.with_known_ending(word))
    }

    /// A form of a `prefix_verb` of the spelling list: "herumgeben" (lines 350-392).
    fn listed_verb(&self, word: Word<'_>) -> Option<Vec<Reading>> {
        let text = word.text;
        let listed = |prefix: &str, verb: &str| {
            self.german
                .prefix_verbs
                .contains(format!("{prefix}_{verb}"))
        };
        let splits = || self.german.verb_splits(text);
        let zu = splits().find_map(|(prefix, rest)| {
            let verb = rest.strip_prefix("zu")?;
            listed(prefix, verb).then_some((prefix, verb))
        });
        if let Some((prefix, verb)) = zu {
            if starts_uppercase(prefix) {
                return Some(Vec::new());
            }
            let weak = self.lookup(verb).iter().any(|r| {
                let tag = tag_of(r);
                is_main_verb(tag) && tag.contains(":SFT")
            });
            let tag = if weak { "VER:EIZ:SFT" } else { "VER:EIZ:NON" };
            return Some(vec![Reading::new(format!("{prefix}{verb}"), tag)]);
        }
        let (prefix, form) = splits().find(|(prefix, form)| {
            // The forms are the synthesizer's; those with ß may be old spellings.
            !form.contains('ß')
                && self
                    .lookup(form)
                    .iter()
                    .any(|r| tag_of(r).starts_with("VER:") && listed(prefix, lemma_of(r)))
        })?;
        let mut readings = Vec::new();
        if starts_uppercase(prefix) {
            return Some(readings);
        }
        let not_a_verb = contains_any(text, NOT_A_VERB);
        let separable = starts_with_any(prefix, SEPARABLE_PREFIXES) && !not_a_verb;
        let inseparable = starts_with_any(prefix, NON_SEPARABLE_PREFIXES) && !not_a_verb;
        for known in self.lookup(form) {
            let tag = tag_of(&known);
            if !is_main_verb(tag) {
                continue;
            }
            let kind = inflection(tag);
            let lemma = format!("{prefix}{}", lemma_of(&known));
            let mut add = |tag: String| readings.push(Reading::new(lemma.as_str(), tag));
            // Not "aufnimm" or "zernimm".
            let first_person = kind == "SFT" || !has_inner_i(text);
            if separable {
                if is_finite(tag) && word.may_be_verb() {
                    add(format!("{tag}:NEB"));
                } else if !tag.starts_with("VER:IMP") {
                    add(tag.to_owned());
                } else if tag.starts_with(IMPERATIVE_SINGULAR) && first_person {
                    add(format!("VER:1:SIN:PRÄ:{kind}:NEB"));
                }
            } else if inseparable {
                if starts_with_any(tag, &[IMPERATIVE_SINGULAR, "VER:1:SIN:PRÄ"]) {
                    if first_person {
                        // LT leaves out the colon.
                        add(format!("VER:IMP:SIN{kind}"));
                        add(format!("VER:1:SIN:PRÄ:{kind}"));
                    }
                } else {
                    add(tag.to_owned());
                }
            }
        }
        Some(readings)
    }

    /// A `prefix_verb` as a noun: "Herumgeben", "Herumgebens" (lines 393-399).
    fn listed_verb_as_noun(&self, text: &str) -> Option<Vec<Reading>> {
        if text == "Wegstrecken" || !starts_uppercase(text) {
            return None;
        }
        // The list may have the prefix in either case.
        let listed = |noun: &str| {
            [lowercase_first_char(noun), noun.to_owned()]
                .iter()
                .any(|word| {
                    self.german.verb_splits(word).any(|(prefix, verb)| {
                        self.german
                            .prefix_verbs
                            .contains(format!("{prefix}_{verb}"))
                    })
                })
        };
        if listed(text) {
            let tag = |case: &str| Reading::new(text, format!("SUB:{case}:SIN:NEU:INF"));
            return Some(["NOM", "AKK", "DAT"].map(tag).to_vec());
        }
        let noun = text.strip_suffix('s').filter(|noun| listed(noun))?;
        Some(vec![Reading::new(noun, "SUB:GEN:SIN:NEU:INF")])
    }

    /// An adjective or participle of the spelling list, with or without an ending.
    fn listed_adjective(&self, text: &str) -> Option<Vec<Reading>> {
        let participle = |base: &str| self.german.adjectives.get(base).map(|v| v == 1);
        if let Some(participle) = participle(text) {
            let tag = if participle {
                "PA2:PRD:GRU:VER"
            } else {
                "ADJ:PRD:GRU"
            };
            return Some(vec![Reading::new(text, tag)]);
        }
        ENDINGS.iter().find_map(|(ending, tags)| {
            let base = text.strip_suffix(ending)?;
            Some(adjective_readings(base, tags, participle(base)?).collect())
        })
    }

    /// A compound, read as its last part (lines 623-654).
    fn compound(&self, word: Word<'_>, parts: &[String]) -> Vec<Reading> {
        let after = |n: usize| self.words.get(word.index + n).copied();
        let domains = ["com", "net", "org", "de", "at", "ch", "fr", "uk", "gov"];
        if after(1) == Some(".") && after(2).is_some_and(|w| domains.contains(&w)) {
            return Vec::new();
        }
        let [first, .., last] = parts else {
            return Vec::new();
        };
        let adjective = ["freie", "freier", "freien", "freies", "freiem"];
        let known = if starts_uppercase(word.text) && !contains_any(last, &adjective) {
            self.lookup(&uppercase_first_char(last))
        } else {
            self.lookup(last)
        };
        let is_prefix =
            |p: &str| SEPARABLE_PREFIXES.contains(&p) && !NOT_COMPOUND_PREFIXES.contains(&p);
        if !is_prefix(first) {
            let mut readings = compound_readings(&known, parts);
            readings.retain(|r| !tag_of(r).contains("VER"));
            return readings;
        }
        known
            .iter()
            .filter_map(|r| {
                let mut tag = tag_of(r).to_owned();
                if is_finite(&tag) && word.may_be_verb() {
                    if !tag.ends_with("NEB") {
                        tag.push_str(":NEB");
                    }
                } else if tag.starts_with("VER:IMP") {
                    return None;
                }
                Some(Reading::new(format!("{first}{}", lemma_of(r)), tag))
            })
            .collect()
    }

    /// `getImperativeForm`: an imperative without its `e` ("Geh bitte!"), at the start of a sentence
    /// or after some words.
    fn imperative(&self, word: Word<'_>, at_start: bool) -> Option<Vec<Reading>> {
        const BEFORE: [&str; 9] = [
            "ich", "er", "es", "sie", "bitte", "aber", "nun", "jetzt", "„",
        ];
        let first = *self.first_places.get(word.text)?;
        // The word before it that is not whitespace, or whatever the sentence starts with.
        let previous = self.words[..first]
            .iter()
            .rev()
            .find(|w| !w.chars().all(char::is_whitespace))
            .or(self.words[..first].first())
            .copied()
            .unwrap_or_default();
        let after = BEFORE.contains(&previous.to_lowercase().as_str());
        if !after && (!at_start || self.words.len() == 1) {
            return None;
        }
        let form = if at_start || previous == "„" {
            word.text.to_lowercase()
        } else {
            word.text.to_owned()
        };
        let known = self.lookup(&format!("{form}e"));
        let imperative = known
            .into_iter()
            .find(|r| tag_of(r).starts_with(IMPERATIVE_SINGULAR))?;
        // One LT has taken out by hand stays out.
        if (self.german.removed.iter())
            .any(|(f, l, t)| *f == form && l == lemma_of(&imperative) && t == tag_of(&imperative))
        {
            return None;
        }
        Some(vec![imperative])
    }

    /// `getSubstantivatedForms`: "Verletzter" as a noun, and "2019er".
    fn noun_from_adjective(&self, text: &str) -> Option<Vec<Reading>> {
        let stem = text.strip_suffix("er")?;
        if stem.len() == 4 && stem.bytes().all(|b| b.is_ascii_digit()) {
            let mut tags = Vec::new();
            for case in ["NOM", "AKK", "GEN", "DAT"] {
                for number in ["PLU", "SIN"] {
                    for gender in ["MAS", "FEM", "NEU"] {
                        for article in ["DEF", "IND", "SOL"] {
                            let tag = format!("ADJ:{case}:{number}:{gender}:GRU:{article}");
                            tags.push(Reading::new(text, tag));
                        }
                    }
                }
            }
            return Some(tags);
        }
        let is_adverb = |r: &Reading| tag_of(r).starts_with("ADV");
        if self.lookup(&text.to_lowercase()).iter().any(is_adverb) {
            return None;
        }
        // Before a noun it is an adjective.
        let first = *self.first_places.get(text)?;
        let next = self.words[first + 1..]
            .iter()
            .find(|w| !w.chars().all(char::is_whitespace));
        if next.is_some_and(|w| starts_uppercase(w) || *w == "als") {
            return None;
        }
        let feminine = self.lookup(&text[..text.len() - 1]);
        feminine
            .iter()
            .any(|r| tag_of(r) == "SUB:NOM:SIN:FEM:ADJ")
            .then(|| {
                ["SUB:NOM:SIN:MAS:ADJ", "SUB:GEN:PLU:MAS:ADJ"]
                    .map(|tag| Reading::new(text, tag))
                    .to_vec()
            })
    }

    /// A word that is no compound, read as the known word it ends with (lines 432-619).
    fn with_known_ending(&self, word: Word<'_>) -> Vec<Reading> {
        let mut readings = self.after_intensifier(word.text);
        if word.text.starts_with(char::is_numeric) {
            return readings;
        }
        let linked = self.linked(word.text);
        if !linked.is_empty() {
            readings.extend(linked);
            return readings;
        }
        let lower = word.text.to_lowercase();
        let verb = strip_verb_prefix(&lower)
            .filter(|_| !contains_any(&lower, NOT_A_VERB) && is_plainly_cased(word.text, &lower));
        if let Some((_, stem)) = verb {
            if stem.chars().count() > 2 {
                // `StringUtils.removeEnd(word, lastPart)`.
                let prefix = word.text.strip_suffix(stem).unwrap_or(word.text);
                readings.extend(self.prefixed_verb(word, prefix, stem));
            }
        } else if !readings.is_empty() {
            readings.push(Reading::BLANK);
        }
        readings
    }

    /// "erzkatholisch", "unschön": what comes after a prefix that only strengthens or negates.
    fn after_intensifier(&self, text: &str) -> Vec<Reading> {
        const PREFIXES: [&str; 16] = [
            "bitter", "dunkel", "erz", "extra", "früh", "gemein", "hyper", "lau", "mega", "minder",
            "stock", "super", "tod", "ultra", "un", "ur",
        ];
        let Some((prefix, stem)) = strip_prefix(text, &PREFIXES) else {
            return Vec::new();
        };
        if stem.chars().count() <= 3 {
            return Vec::new();
        }
        self.lookup(stem)
            .iter()
            .filter(|r| prefix.len() != 2 || !tag_of(r).starts_with("VER"))
            .map(|r| Reading::new(format!("{prefix}{}", lemma_of(r)), tag_of(r)))
            .collect()
    }

    /// A word linked with dashes, read as its last part: "SSL-Zertifikat" (lines 449-475, 604-611).
    fn linked(&self, text: &str) -> Vec<Reading> {
        let last = self.last_part(text);
        // LT cuts the word by the length of its last part, whatever that is.
        let stem_len = text.chars().count().saturating_sub(last.chars().count());
        let stem: String = text.chars().take(stem_len).collect();
        let parts = self.german.splitter.split(&last);
        let end = parts.last().map_or("", String::as_str);
        let end = if parts.len() > 1 {
            uppercase_first_char(end)
        } else {
            end.to_owned()
        };
        // `addStem`.
        let mut known: Vec<Reading> = self.lookup(&end);
        for r in &mut known {
            let inside = !stem.is_empty() && !stem.ends_with('-') && tag_of(r).starts_with("SUB");
            let lemma = lemma_of(r);
            r.lemma = Some(if inside {
                format!("{stem}{}", lemma.to_lowercase())
            } else {
                format!("{stem}{lemma}")
            });
        }
        // An adjective may be written upper case after a dash.
        if known.is_empty() && text.contains('-') && self.is_adjective_in_lower_case(&end) {
            known = self.lookup(&lowercase_first_char(&end));
        }
        if starts_uppercase(text) {
            known
        } else {
            compound_readings(&known, &parts)
        }
    }

    /// `sanitizeWord`: the last part of a word with dashes, if it is a noun or an adjective, else the
    /// word.
    fn last_part(&self, text: &str) -> String {
        if text.ends_with('-') {
            return text.to_owned();
        }
        let last = text
            .rsplit('-')
            .next()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(text);
        let parts = self.german.splitter.split(last);
        let end = parts.last().map_or(last, String::as_str);
        let end = if parts.len() > 1 && starts_uppercase(text) {
            uppercase_first_char(end)
        } else {
            end.to_owned()
        };
        let known = self.lookup(&end);
        let fits = known.first().is_some_and(|r| {
            starts_with_any(tag_of(r), &["SUB", "ADJ"]) || self.is_adjective_in_lower_case(&end)
        });
        if fits { end } else { text.to_owned() }
    }

    /// `matchesUppercaseAdjective`.
    fn is_adjective_in_lower_case(&self, word: &str) -> bool {
        self.lookup(&lowercase_first_char(word))
            .first()
            .is_some_and(|r| tag_of(r).starts_with("ADJ"))
    }

    /// A verb with a prefix (lines 487-600). LT tags forms such as "einlädst", which stand only in
    /// a subordinate clause, with `NEB`.
    fn prefixed_verb(&self, word: Word<'_>, prefix: &str, stem: &str) -> Vec<Reading> {
        let mut readings = Vec::new();
        // The infinitive with "zu".
        if let Some(infinitive) = stem.strip_prefix("zu") {
            for r in self.lookup(infinitive) {
                if let Some(kind) = tag_of(&r).strip_prefix("VER:INF") {
                    let lemma = format!("{prefix}{}", lemma_of(&r));
                    readings.push(Reading::new(lemma, format!("VER:EIZ{kind}")));
                }
            }
        }
        let negated = prefix == "un";
        for known in self.lookup(stem) {
            let tag = tag_of(&known);
            if is_plain_verb(tag) && !negated {
                verb_readings(word, prefix, &known, &mut readings);
            } else if starts_with_any(tag, &["PA", "VER:PA"])
                && word.is_lower_or_opens()
                && !(negated && tag.starts_with("VER:PA"))
            {
                let lemma = format!("{}{}", prefix.to_lowercase(), lemma_of(&known));
                readings.push(Reading::new(lemma, tag));
            }
        }
        // "erstickter" from "stickt": LT takes the last ending that fits.
        let ending = ENDINGS.iter().rev().find(|(e, _)| stem.ends_with(e));
        if let Some((ending, tags)) = ending.filter(|_| word.is_lower_or_opens()) {
            let base = &stem[..stem.len() - ending.len()];
            let lemma = &word.text[..word.text.len() - ending.len()];
            for r in self.lookup(base) {
                if tag_of(&r).starts_with("VER:3:SIN:PRÄ:SFT") {
                    readings.extend(adjective_readings(lemma, tags, true));
                }
            }
        }
        readings
    }
}

/// The readings of `word`, `prefix` and the finite form or infinitive `known` (lines 508-575).
fn verb_readings(word: Word<'_>, prefix: &str, known: &Reading, readings: &mut Vec<Reading>) {
    let text = word.text;
    let tag = tag_of(known);
    let kind = inflection(tag);
    let own = format!("{prefix}{}", lemma_of(known));
    let small_prefix = prefix.to_lowercase();
    let lemma = format!("{small_prefix}{}", lemma_of(known));
    let separable = SEPARABLE_PREFIXES.contains(&small_prefix.as_str());
    let mut add = |lemma: &str, tag: String| readings.push(Reading::new(lemma, tag));
    if tag.starts_with("VER:INF") {
        let capitalised = uppercase_first_char(text) == text;
        if capitalised {
            for case in ["NOM", "DAT", "AKK"] {
                add(text, format!("SUB:{case}:SIN:NEU:INF"));
            }
        }
        if !capitalised || word.opens {
            add(&lemma, tag.to_owned());
        }
        return;
    }
    if !word.is_lower_or_opens() {
        return;
    }
    if tag.starts_with("VER:IMP") {
        // A separable verb has no imperative in one word.
        if !separable {
            add(&lemma, tag.to_owned());
            if tag.starts_with(IMPERATIVE_SINGULAR) {
                add(&own, format!("VER:1:SIN:PRÄ:{kind}"));
            }
        } else if kind == "SFT" || !has_inner_i(text) {
            add(&own, format!("VER:1:SIN:PRÄ:{kind}:NEB"));
        }
    } else if separable {
        let clause = if tag.ends_with(":NEB") { "" } else { ":NEB" };
        add(&lemma, format!("{tag}{clause}"));
        // "durchläuft" may also be of the verb that does not separate.
        if tag.starts_with("VER:3:SIN:PRÄ") && matches!(prefix, "durch" | "um") {
            add(&own, "VER:PA2:SFT".to_owned());
            add(text, "PA2:PRD:GRU:VER".to_owned());
        }
    } else if NON_SEPARABLE_PREFIXES.contains(&small_prefix.as_str()) {
        add(&lemma, tag.to_owned());
        // "erstickt" is a participle too, though "stickt" is not.
        let is = |start: &str, verbs: &[&str]| {
            tag.starts_with(start) && contains_any(lemma_of(known), verbs)
        };
        if tag.starts_with("VER:3:SIN:PRÄ:SFT")
            || is("VER:1:PLU:PRÄ:NON", PARTICIPLE_LIKE_PRESENT)
            || is("VER:1:PLU:PRT:NON", PARTICIPLE_LIKE_PAST)
        {
            add(&own, format!("VER:PA2:{kind}"));
            add(text, "PA2:PRD:GRU:VER".to_owned());
        }
    }
}

fn tag_of(r: &Reading) -> &str {
    r.tag.as_deref().unwrap_or_default()
}

fn lemma_of(r: &Reading) -> &str {
    r.lemma.as_deref().unwrap_or_default()
}

/// A verb form that is no participle, of a verb that is neither modal nor auxiliary.
fn is_plain_verb(tag: &str) -> bool {
    tag.starts_with("VER") && !starts_with_any(tag, &["VER:PA", "VER:AUX", "VER:MOD"])
}

/// A verb form or participle of a verb that is neither modal nor auxiliary.
fn is_main_verb(tag: &str) -> bool {
    starts_with_any(tag, &["VER:", "PA1:", "PA2:"])
        && !starts_with_any(tag, &["VER:MOD", "VER:AUX"])
}

fn is_finite(tag: &str) -> bool {
    starts_with_any(tag, &["VER:1", "VER:2", "VER:3"])
}

/// `word` cut after the first of `prefixes` it starts with.
fn strip_prefix<'w>(word: &'w str, prefixes: &[&str]) -> Option<(&'w str, &'w str)> {
    let prefix = prefixes.iter().find(|p| word.starts_with(**p))?;
    Some(word.split_at(prefix.len()))
}

/// The same for any verb prefix, the longest that fits (`prefixesVerbsRegexp` has them by length).
fn strip_verb_prefix(word: &str) -> Option<(&str, &str)> {
    let separable = strip_prefix(word, SEPARABLE_PREFIXES);
    let other = strip_prefix(word, NON_SEPARABLE_PREFIXES);
    separable
        .into_iter()
        .chain(other)
        .max_by_key(|(p, _)| p.len())
}

/// The readings of an adjective's form, or a participle's.
fn adjective_readings<'t>(
    lemma: &'t str,
    tags: &'t [&'t str],
    participle: bool,
) -> impl Iterator<Item = Reading> + 't {
    tags.iter().map(move |tag| {
        let tag = if participle {
            format!("PA2:{tag}:VER")
        } else {
            format!("ADJ:{tag}")
        };
        Reading::new(lemma, tag)
    })
}

/// `getAnalyzedTokens` for a compound: the last part's readings but its imperatives, with the parts
/// before it in the lemma.
fn compound_readings(known: &[Reading], parts: &[String]) -> Vec<Reading> {
    let mut before = String::new();
    for (i, part) in parts.iter().take(parts.len().saturating_sub(1)).enumerate() {
        before.push_str(&if i == 0 {
            part.clone()
        } else {
            lowercase_first_char(part)
        });
    }
    known
        .iter()
        .filter(|r| !tag_of(r).starts_with("VER:IMP"))
        .map(|r| {
            Reading::new(
                format!("{before}{}", lowercase_first_char(lemma_of(r))),
                tag_of(r),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};
    use std::path::Path;

    use rlt_core::{Engine, SENT_END};

    use super::*;
    use crate::{NativeEngine, build_german};

    /// Each sentence is there for a branch of `GermanTagger.tag`: gender gaps, direct speech, the
    /// spelling list, compounds, imperatives, nouns from adjectives, prefixes and dashes.
    #[test]
    #[cfg_attr(miri, ignore = "reads built artifacts from disk")]
    fn tags_as_languagetool_does() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
        let cfg = &rlt_lang::DE;
        let segments = format!("{root}{}", cfg.segment_srx_path());
        let tagger = format!("{root}{}", cfg.tagger_path());
        if !Path::new(&tagger).exists() || !Path::new(&segments).exists() {
            eprintln!("skip: German artifacts not present (cargo xtask build-lang --lang de)");
            return;
        }
        let engine =
            NativeEngine::from_paths(cfg, segments.as_ref(), tagger.as_ref(), None, None).unwrap();
        let probed = include_str!("../testdata/german-tagger.tsv");
        let mut sentences = 0;
        for part in probed.split("\n> ").skip(1) {
            let (sentence, expected) = part.split_once('\n').unwrap();
            let analysis = engine.analyze(sentence);
            let words = analysis.tokens.iter().filter(|t| !t.text.is_empty());
            let ours: Vec<_> = words
                .map(|t| {
                    let known = t.analyses.iter().filter(|r| tag_of(r) != SENT_END);
                    let known = known.filter(|r| r.tag.is_some());
                    let readings = known.map(|r| format!("{}/{}", lemma_of(r), tag_of(r)));
                    (t.text.clone(), readings.collect::<BTreeSet<_>>())
                })
                .collect();
            let lt: Vec<_> = expected
                .lines()
                .map(|line| {
                    let mut fields = line.split('\t').map(str::to_owned);
                    (fields.next().unwrap(), fields.collect::<BTreeSet<_>>())
                })
                .collect();
            assert_eq!(ours, lt, "{sentence}");
            sentences += 1;
        }
        assert_eq!(sentences, 31);
    }

    fn tagger(words: &[(&str, &str, &str)], spelling: &str, removed: &[[&str; 3]]) -> Arc<Tagger> {
        let owned = |[f, l, t]: [&str; 3]| (f.to_owned(), l.to_owned(), t.to_owned());
        let sources = GermanSources {
            parts: "haus\ntür\nschlüssel\nurlaub\nsorte\norte\n# no part\n",
            exceptions: "Pilot|sendung/NS\n",
            spelling,
            removed: &removed.iter().copied().map(owned).collect::<HashSet<_>>(),
        };
        let triples = words.iter().map(|&(f, l, t)| owned([f, l, t]));
        Arc::new(Tagger::from_bytes(&build_german(triples, &sources).unwrap()).unwrap())
    }

    fn tags_of(tagger: &Tagger, words: &[&str], at: usize) -> Vec<Reading> {
        let mut readings = Vec::new();
        let german = tagger.german.as_ref().unwrap();
        Sentence::new(words, tagger, german).tag(|i, found| {
            if i == at {
                readings = found;
            }
        });
        readings
    }

    #[test]
    fn splits_only_into_listed_parts() {
        let tagger = tagger(&[], "", &[]);
        let split = |word| tagger.german.as_ref().unwrap().splitter.split(word);
        assert_eq!(split("Haustürschlüssel"), ["Haus", "tür", "schlüssel"]);
        assert_eq!(split("Tür-Haus"), ["Tür", "", "Haus"]);
        // "s-" is tried before "-", and "Hau" is no part.
        assert_eq!(split("Haus-Tür"), ["Haus-Tür"]);
        // The "s" could belong to "Sorte", so it stays on its own.
        assert_eq!(split("Urlaubsorte"), ["Urlaub", "sorte"]);
        assert_eq!(split("Haustürs"), ["Haus", "tür", "s"]);
        assert_eq!(split("Pilotsendungs"), ["Pilot", "sendungs"]);
        assert_eq!(split("Haustor"), ["Haustor"]);
        assert_eq!(split(""), [""]);
        let long = "haus".repeat(18);
        assert_eq!(split(&long), [long.as_str()]);
        let last = CompoundSplitter::new(&tagger).unwrap();
        let halves = ("Haustür".to_owned(), "schlüssel".to_owned());
        assert_eq!(last.split_last("Haustürschlüssel"), Some(halves));
        assert_eq!(last.split_last("Haus"), None);
    }

    #[test]
    fn a_reading_removed_by_hand_is_no_imperative() {
        let words = [("barre", "barren", "VER:IMP:SIN:SFT")];
        let sentence = ["Barr", " ", "das"];
        let reading = Reading::new("barren", "VER:IMP:SIN:SFT");
        assert_eq!(tags_of(&tagger(&words, "", &[]), &sentence, 0), [reading]);
        let removed = [["barr", "barren", "VER:IMP:SIN:SFT"]];
        assert_eq!(tags_of(&tagger(&words, "", &removed), &sentence, 0), []);
    }

    #[test]
    fn reads_the_spelling_list() {
        let words = [("geben", "geben", "VER:INF:NON")];
        let list =
            "# comment\nherum_geben # note\nmausgrau/A\ndatenbasiert/P\nLehrer_in\ngrößer/A\n";
        let tagger = tagger(&words, list, &[]);
        let tags = |word: &str| -> Vec<String> {
            let found = tags_of(&tagger, &["x", " ", word], 2);
            found.iter().map(|r| tag_of(r).to_owned()).collect()
        };
        assert_eq!(tags("herumzugeben"), ["VER:EIZ:NON"]);
        assert_eq!(tags("mausgrau"), ["ADJ:PRD:GRU"]);
        assert_eq!(tags("mausgrauem").len(), ADJECTIVE_EM.len());
        assert_eq!(tags("datenbasiert"), ["PA2:PRD:GRU:VER"]);
        assert_eq!(tags("größer"), [] as [&str; 0]);
    }
}
