//! Tagging the phrases of a list, and exempting them from the spelling check.
//!
//! A port of `MultiWordChunker.disambiguate` (`languagetool-core/src/main/java/org/languagetool/
//! tagging/disambiguation/MultiWordChunker.java`, v6.8), which LT runs over a tagged sentence before
//! its disambiguation rules.

use fst::raw::{Fst, Output};
use rlt_ir::MultiwordList;

use crate::{Reading, Token};

/// `MAX_TOKENS_IN_MULTIWORD`, whitespace tokens included.
const MAX_TOKENS: usize = 20;
/// The tag `isLowPriorityTag` names: it is not given to a word that has one.
const LOW_PRIORITY: &str = "NPCN000";

/// A loaded [`MultiwordList`].
pub(super) struct Multiwords {
    index: Fst<Vec<u8>>,
    tags: Vec<String>,
    lemmas: Vec<String>,
    ignore_spelling: bool,
    replace_tags: bool,
}

/// A phrase found in a sentence.
struct Hit {
    /// Its last token.
    last: usize,
    /// It has a space in it.
    spaced: bool,
    value: u64,
}

impl Multiwords {
    /// # Errors
    /// Returns an error if the list's index is malformed.
    pub(super) fn new(list: MultiwordList) -> Result<Self, fst::Error> {
        Ok(Self {
            index: rlt_ir::verified_fst(list.index)?,
            tags: list.tags,
            lemmas: list.lemmas,
            ignore_spelling: list.ignore_spelling,
            replace_tags: list.replace_tags,
        })
    }

    /// Mark the list's phrases in a sentence.
    pub(super) fn apply(&self, tokens: &mut [Token]) {
        for first in 0..tokens.len() {
            let hits = self.hits(tokens, first);
            // LT looks for the phrases with a space first.
            let (spaced, whole): (Vec<_>, Vec<_>) = hits.into_iter().partition(|h| h.spaced);
            for hit in spaced.into_iter().chain(whole) {
                self.mark(tokens, first, &hit);
            }
        }
        if self.replace_tags {
            replace_tags(tokens);
        }
    }

    /// The phrases that start at token `first`, by length.
    fn hits(&self, tokens: &[Token], first: usize) -> Vec<Hit> {
        let mut hits = Vec::new();
        if tokens[first].text.is_empty() {
            return hits;
        }
        let mut walk = Walk {
            fst: &self.index,
            node: self.index.root().addr(),
            value: Output::zero(),
        };
        let mut spaced = false;
        // Whitespace makes no tokens here, so the ones LT has are counted from the text's length.
        let mut count = 1;
        for (last, token) in tokens.iter().enumerate().skip(first) {
            if last > first {
                let gap = token.span.start.saturating_sub(tokens[last - 1].span.end);
                count += gap + 1;
                if gap > 0 {
                    spaced = true;
                    if !walk.step(b" ") {
                        break;
                    }
                }
            }
            if count > MAX_TOKENS || !walk.step(token.text.as_bytes()) {
                break;
            }
            if let Some(value) = walk.found() {
                hits.push(Hit {
                    last,
                    spaced,
                    value,
                });
            }
        }
        hits
    }

    fn mark(&self, tokens: &mut [Token], first: usize, hit: &Hit) {
        let last = hit.last;
        if let Some((tag, lemma)) = self.reading(tokens, first, hit) {
            if first == last {
                if tag != LOW_PRIORITY || !tokens[first].is_tagged() {
                    tokens[first].add_reading(Reading::new(lemma, tag));
                }
            } else {
                let opening = Reading::new(lemma.as_str(), format!("<{tag}>"));
                tokens[first].add_reading(opening);
                tokens[last].add_reading(Reading::new(lemma, format!("</{tag}>")));
            }
        }
        if self.ignore_spelling {
            for token in &mut tokens[first..=last] {
                token.ignore_spelling = true;
            }
        }
    }

    /// The tag and lemma of a phrase; `None` in a list without tags.
    fn reading(&self, tokens: &[Token], first: usize, hit: &Hit) -> Option<(&str, String)> {
        let (lemma, tag) = MultiwordList::unpack(hit.value);
        let tag = self.tags.get(tag?)?;
        let lemma = match lemma {
            Some(i) => self.lemmas.get(i)?.clone(),
            None => phrase(&tokens[first..=hit.last]),
        };
        Some((tag, lemma))
    }
}

/// The text of `tokens` as the lists have it, with one space for any whitespace.
fn phrase(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut end = tokens.first().map_or(0, |t| t.span.start);
    for token in tokens {
        if token.span.start > end {
            out.push(' ');
        }
        out.push_str(&token.text);
        end = token.span.end;
    }
    out
}

/// A key being looked up piece by piece.
struct Walk<'a> {
    fst: &'a Fst<Vec<u8>>,
    node: usize,
    value: Output,
}

impl Walk<'_> {
    /// Go on with `bytes`; `false` if no key does.
    fn step(&mut self, bytes: &[u8]) -> bool {
        for &byte in bytes {
            let node = self.fst.node(self.node);
            let Some(at) = node.find_input(byte) else {
                return false;
            };
            let transition = node.transition(at);
            self.node = transition.addr;
            self.value = self.value.cat(transition.out);
        }
        true
    }

    /// The value of the key read so far, if it is one.
    fn found(&self) -> Option<u64> {
        let node = self.fst.node(self.node);
        let value = || self.value.cat(node.final_output()).value();
        node.is_final().then(value)
    }
}

/// `removePreviousTags`: the phrase's tag in place of its tokens' readings.
fn replace_tags(tokens: &mut [Token]) {
    let mut i = 0;
    while i < tokens.len() {
        let Some((lemma, tag)) = opening(tokens, i) else {
            i += 1;
            continue;
        };
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        if has_reading(&tokens[i], &lemma, &close) {
            // One token of several phrases, of which one ends here.
            for edge in [close, open] {
                let at = (tokens[i].analyses.iter()).position(|r| r.tag.as_ref() == Some(&edge));
                if let Some(reading) = at.map(|at| tokens[i].analyses[at].clone()) {
                    tokens[i].remove_readings(|r| *r == reading);
                }
            }
            tokens[i].add_reading(Reading::new(lemma, tag));
            i += 1;
            continue;
        }
        let rest = rest_tag(&tag);
        tokens[i].replace_readings(vec![Reading::new(lemma.as_str(), tag)]);
        i += 1;
        while i < tokens.len() {
            let ends = has_reading(&tokens[i], &lemma, &close);
            tokens[i].replace_readings(vec![Reading::new(lemma.as_str(), rest.as_str())]);
            i += 1;
            if ends {
                break;
            }
        }
    }
}

fn has_reading(token: &Token, lemma: &str, tag: &str) -> bool {
    let is = |r: &Reading| r.lemma.as_deref() == Some(lemma) && r.tag.as_deref() == Some(tag);
    token.analyses.iter().any(is)
}

/// `getMultiWordAnalyzedToken`: lemma and tag of the longest phrase that starts at token `i`, the
/// last of several. (LT means to prefer any other to a low-priority one, but compares the tag
/// without its last letter, so none is.)
fn opening(tokens: &[Token], i: usize) -> Option<(String, String)> {
    let mut longest = None;
    for reading in &tokens[i].analyses {
        let (Some(lemma), Some(tag)) = (&reading.lemma, &reading.tag) else {
            continue;
        };
        let inner = tag.strip_prefix('<').and_then(|t| t.strip_suffix('>'));
        let Some(inner) = inner.filter(|t| !t.starts_with('/')) else {
            continue;
        };
        let close = format!("</{inner}>");
        // A phrase ends within the tokens it was looked for in.
        let after = tokens[i + 1..].iter().take(MAX_TOKENS);
        let end = after
            .enumerate()
            .find(|(_, t)| has_reading(t, lemma, &close));
        if let Some((distance, _)) = end {
            if longest.as_ref().is_none_or(|&(d, _, _)| distance >= d) {
                longest = Some((distance, lemma.clone(), inner.to_owned()));
            }
        }
    }
    longest.map(|(_, lemma, tag)| (lemma, tag))
}

/// `getNextPosTag`: the tag of a phrase's other tokens. After a noun it is an adjective in Spanish
/// (`NCMS000`) and French (`N m s`).
fn rest_tag(tag: &str) -> String {
    if let Some(agreement) = tag.strip_prefix("NC").and_then(|t| t.get(..2)) {
        format!("AQ0{agreement}0")
    } else if let Some(agreement) = tag.strip_prefix("N ") {
        format!("J {agreement}")
    } else {
        tag.to_owned()
    }
}
