//! Building the phrase lists LT's `MultiWordChunker` marks before the disambiguation rules run
//! (`MultiWordChunker.java`, v6.8, `loadWords` and `fillMaps`).

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result, bail};
use regex::Regex;
use rlt_core::string_tools::{is_camel_case, uppercase_first_char};
use rlt_ir::MultiwordList;
use rlt_lang::{MultiwordFile, MultiwordTag};

/// Build one list from `files`, each with its text. Files that share a list must not give tags,
/// since a phrase has one tag per list.
///
/// # Errors
/// Returns an error for a line without the fields the file's [`MultiwordTag`] asks for, or a list
/// too large to number.
pub fn multiword_list(
    files: &[(&MultiwordFile, String)],
    ignore_spelling: bool,
    replace_tags: bool,
) -> Result<MultiwordList> {
    let mut phrases = Phrases::default();
    for (file, text) in files {
        let mut found = BTreeMap::new();
        for (phrase, tag) in entries(file, text)? {
            let lemma = phrase.clone();
            for variant in variants(file, &phrase, &found) {
                found.insert(variant, (Some(lemma.clone()), tag.clone()));
            }
            found.insert(phrase, (None, tag));
        }
        for (phrase, (lemma, tag)) in found {
            let value = phrases.value(lemma, tag)?;
            phrases.values.insert(phrase, value);
        }
    }
    let map = fst::Map::from_iter(phrases.values).context("building a phrase index")?;
    Ok(MultiwordList {
        index: map.into_fst().into_inner(),
        tags: phrases.tags.names,
        lemmas: phrases.lemmas.names,
        ignore_spelling,
        replace_tags,
    })
}

#[derive(Default)]
struct Phrases {
    values: BTreeMap<String, u64>,
    tags: Names,
    lemmas: Names,
}

impl Phrases {
    fn value(&mut self, lemma: Option<String>, tag: Option<String>) -> Result<u64> {
        // Without a tag there is no reading, and so no lemma.
        let lemma = lemma.filter(|_| tag.is_some());
        let lemma = lemma.map(|l| self.lemmas.index(l));
        let tag = tag.map(|t| self.tags.index(t));
        MultiwordList::pack(lemma, tag).context("too many phrases or tags")
    }
}

/// Strings with their places in a table.
#[derive(Default)]
struct Names {
    names: Vec<String>,
    places: HashMap<String, usize>,
}

impl Names {
    fn index(&mut self, name: String) -> usize {
        *self.places.entry(name).or_insert_with_key(|name| {
            self.names.push(name.clone());
            self.names.len() - 1
        })
    }
}

/// The phrases of a file with their tags.
fn entries(file: &MultiwordFile, text: &str) -> Result<Vec<(String, Option<String>)>> {
    let mut separator = Regex::new("\t")?;
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(pattern) = line.strip_prefix("#separatorRegExp=") {
            separator = Regex::new(pattern)?;
        }
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let mut lines = vec![line.to_owned()];
        // `GermanLineExpander`.
        let is_suffixes = |s: &str| !s.is_empty() && s.chars().all(|c| "ESN".contains(c));
        let expands = line.rsplit('/').next().is_some_and(is_suffixes);
        if let Some((word, rest)) = line.split_once('/').filter(|_| expands) {
            let suffixes = rest.split('/').next().unwrap_or_default();
            let word = word.trim();
            let forms = [('E', "e"), ('S', "s"), ('N', "n")].into_iter();
            let forms = forms.filter(|(flag, _)| suffixes.contains(*flag));
            lines = vec![word.to_owned()];
            lines.extend(forms.map(|(_, ending)| format!("{word}{ending}")));
        }
        for line in lines {
            let mut fields: Vec<&str> = separator.split(&line).collect();
            while fields.last() == Some(&"") {
                fields.pop();
            }
            // LT trims a tag wherever it makes a reading (`AnalyzedToken`'s constructor).
            let (phrase, tag) = match (fields.as_slice(), file.tag) {
                (&[phrase, tag], MultiwordTag::Listed) | (&[phrase], MultiwordTag::Every(tag)) => {
                    (phrase, Some(tag))
                }
                (&[phrase], MultiwordTag::None) => (phrase, None),
                _ => bail!("{}: unexpected number of fields: {raw:?}", file.name),
            };
            out.push((phrase.to_owned(), tag.map(|t| t.trim().to_owned())));
        }
    }
    Ok(out)
}

/// `getTokenLettercaseVariants`: the other spellings of `phrase` the file allows, except those it
/// has already.
fn variants<V>(file: &MultiwordFile, phrase: &str, known: &BTreeMap<String, V>) -> Vec<String> {
    // "iPad" is not written "IPAD".
    let upper = file.all_uppercase && !is_camel_case(phrase);
    let upper = upper.then(|| phrase.to_uppercase());
    let first = file.first_uppercase.then(|| uppercase_first_char(phrase));
    let new = |v: &String| v != phrase && !known.contains_key(v);
    upper.into_iter().chain(first).filter(new).collect()
}

#[cfg(test)]
mod tests {
    use rlt_core::{Disambiguator, Reading, Span, Token};

    use super::*;

    const LISTED: MultiwordFile = MultiwordFile {
        name: "list",
        shared: false,
        first_uppercase: true,
        all_uppercase: true,
        tag: MultiwordTag::Listed,
    };

    /// `words`, "" standing for a space, with a reading each, after the phrases of `text` are marked.
    fn mark(file: MultiwordFile, text: &str, replace: bool, words: &[&str]) -> Vec<Token> {
        let list = multiword_list(&[(&file, text.to_owned())], true, replace).expect("list");
        let bytes = rlt_ir::serialize_disambig(&rlt_ir::Disambiguation {
            multiwords: vec![list],
            rules: Vec::new(),
        });
        let disambiguator =
            Disambiguator::from_rkyv_bytes(&bytes.expect("serialize")).expect("load");
        let (mut tokens, mut at) = (Vec::new(), 0);
        for word in words {
            if word.is_empty() {
                at += 1;
                continue;
            }
            let end = at + word.len();
            let mut token = Token::new(*word, Span { start: at, end });
            token.add_reading(Reading::new(*word, "OWN"));
            tokens.push(token);
            at = end;
        }
        disambiguator.disambiguate(&mut tokens);
        tokens
    }

    fn readings(token: &Token) -> Vec<String> {
        let show = |r: &Reading| {
            let part = |s: &Option<String>| s.clone().unwrap_or_default();
            format!("{}/{}", part(&r.lemma), part(&r.tag))
        };
        token.readings().iter().map(show).collect()
    }

    #[test]
    fn a_phrase_marks_its_first_and_last_token() {
        let tokens = mark(
            LISTED,
            "at the end\tRB\n",
            false,
            &["At", "", "the", "", "end"],
        );
        let got: Vec<_> = tokens.iter().map(readings).collect();
        assert_eq!(got[0], ["At/OWN", "at the end/<RB>"]);
        assert_eq!(got[1], ["the/OWN"]);
        assert_eq!(got[2], ["end/OWN", "at the end/</RB>"]);
        assert!(tokens.iter().all(|t| t.ignore_spelling));
    }

    #[test]
    fn a_phrase_replaces_the_readings_and_the_longest_wins() {
        let text = "#separatorRegExp=[\\t;]\nfin de; N m s\nfin de semana;NCMS000 # comment\n";
        let words = ["fin", "", "", "de", "", "semana", "", "ya"];
        let tokens = mark(LISTED, text, true, &words);
        let got: Vec<_> = tokens.iter().flat_map(readings).collect();
        let lemma = "fin de semana";
        assert_eq!(
            got,
            [
                format!("{lemma}/NCMS000"),
                format!("{lemma}/AQ0MS0"),
                format!("{lemma}/AQ0MS0"),
                "ya/OWN".to_owned()
            ]
        );
        let short = mark(LISTED, text, true, &["fin", "", "de"]);
        assert_eq!(readings(&short[1]), ["fin de/J m s"]);
        assert!(!tokens[3].ignore_spelling);
    }

    #[test]
    fn a_phrase_is_found_only_where_its_spaces_are() {
        let ignored = |text: &str, words: &[&str]| {
            let file = MultiwordFile {
                tag: MultiwordTag::None,
                ..LISTED
            };
            let tokens = mark(file, text, false, words);
            tokens.iter().map(|t| t.ignore_spelling).collect::<Vec<_>>()
        };
        assert_eq!(ignored("AT&T", &["AT", "&", "T"]), [true, true, true]);
        assert_eq!(ignored("AT&T", &["AT", "", "&", "T"]), [false; 3]);
        assert_eq!(ignored("New York", &["New", "York"]), [false; 2]);
        // Camel case has no all-upper-case form; suffix flags make forms.
        assert_eq!(ignored("iPad", &["IPAD"]), [false]);
        assert_eq!(ignored("iPad", &["IPad"]), [true]);
        assert_eq!(ignored("Haus/ES", &["Hause"]), [true]);
        assert_eq!(ignored("Haus/ES", &["Hausn"]), [false]);
    }

    #[test]
    fn a_line_with_other_fields_is_an_error() {
        for (tag, line) in [
            (MultiwordTag::Listed, "no tag"),
            (MultiwordTag::None, "one\ttag"),
        ] {
            let file = MultiwordFile { tag, ..LISTED };
            assert!(multiword_list(&[(&file, line.to_owned())], false, false).is_err());
        }
    }
}
