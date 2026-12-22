//! Splitting a German compound into its parts, as LanguageTool's tagger and synthesizer do.
//!
//! A port of jWordSplitter 4.7 (`AbstractWordSplitter.splitWord`, `GermanInterfixDisambiguator` and
//! `ExceptionSplits`; Apache License 2.0, copyright Daniel Naber) as LanguageTool's
//! `GermanCompoundTokenizer` sets it up: parts have at least three letters, and a joining `s` or `-`
//! is kept. `getStrictInstance()` splits a word only if every part is in the word list;
//! `getNonStrictInstance()` also splits off a part when only the other one is.

use std::collections::HashMap;

use fst::Set;

/// `minimumWordLength`.
const MIN_PART: usize = 3;
/// `maximumWordLength`, in UTF-16 units: longer words are not split.
const MAX_WORD: usize = 70;
/// What may join two parts (`INTERFIXES`), in the order they are tried.
const INTERFIXES: [&str; 3] = ["s-", "s", "-"];

/// The word list and the words split by hand.
pub(crate) struct Splitter {
    /// The parts, in lower case.
    pub(super) parts: Set<Vec<u8>>,
    /// Per word in lower case, the parts it has.
    pub(super) exceptions: HashMap<String, Vec<String>>,
}

impl Splitter {
    /// The parts of `word`, or `word` alone if it is no compound (strict mode).
    pub(crate) fn split(&self, word: &str) -> Vec<String> {
        self.split_in(word, true)
    }

    /// [`split`](Self::split) with `strictMode` off.
    pub(crate) fn split_non_strict(&self, word: &str) -> Vec<String> {
        self.split_in(word, false)
    }

    fn split_in(&self, word: &str, strict: bool) -> Vec<String> {
        let whole = || vec![word.to_owned()];
        if word.encode_utf16().count() > MAX_WORD {
            return whole();
        }
        let Some(mut attempt) = Attempt::new(self, word, strict) else {
            return whole();
        };
        if let Some(parts) = self.exception(word, &attempt.lower) {
            return parts;
        }
        let Some(parts) = attempt.split(attempt.len(), false) else {
            return whole();
        };
        self.settle_interfixes(parts)
            .into_iter()
            .map(|part| {
                // `cleanLeadingAndTrailingHyphens`: a part with both keeps the first.
                let cut = part.strip_suffix('-').or_else(|| part.strip_prefix('-'));
                cut.map_or_else(|| part.clone(), str::to_owned)
            })
            .collect()
    }

    fn is_part(&self, lower: &str) -> bool {
        self.parts.contains(lower)
    }

    /// `getExceptionSplitOrNull`: the parts in `word`'s own case if they spell it.
    fn exception(&self, word: &str, lower: &str) -> Option<Vec<String>> {
        let parts = self.exceptions.get(lower)?;
        if parts.concat().to_lowercase() != lower {
            return Some(parts.clone());
        }
        let mut letters = word.chars();
        let own_case = |part: &String| letters.by_ref().take(part.chars().count()).collect();
        Some(parts.iter().map(own_case).collect())
    }

    /// `GermanInterfixDisambiguator.disambiguate`: join a lone `s` to the part before it, unless it
    /// may belong to the one after it ("Urlaub", "s", "Orte" could be "Urlaub" and "Sorte").
    fn settle_interfixes(&self, mut parts: Vec<String>) -> Vec<String> {
        if let [.., before, last] = parts.as_mut_slice() {
            if matches!(last.as_str(), "samt" | "samts" | "samtes") {
                before.push('s');
                last.remove(0);
                return parts;
            }
        }
        for i in (2..parts.len()).rev() {
            // An interfix taken out further right leaves the list shorter.
            if parts.get(i).is_none() || parts[i - 1] != "s" {
                continue;
            }
            let joined = format!("s{}", parts[i]).to_lowercase();
            if !self.is_part(&joined) || parts[i - 2] == "Verhalten" {
                parts[i - 2].push('s');
                parts.remove(i - 1);
            }
        }
        parts
    }
}

/// One word being split. Every step looks at the word up to some letter, so positions are letter
/// counts.
struct Attempt<'a> {
    splitter: &'a Splitter,
    word: &'a str,
    lower: String,
    /// Where each letter starts in `word` and in `lower`, and where both end.
    at: Vec<(usize, usize)>,
    /// What [`split`](Self::split) gave for the first letters, by their number: without it, a word
    /// of many short parts takes exponential time.
    done: HashMap<usize, Option<Vec<String>>>,
    /// `strictMode`.
    strict: bool,
}

impl<'a> Attempt<'a> {
    /// `None` if a letter's lower case is not one letter.
    fn new(splitter: &'a Splitter, word: &'a str, strict: bool) -> Option<Self> {
        let lower = word.to_lowercase();
        if lower.chars().count() != word.chars().count() {
            return None;
        }
        let ends = std::iter::once((word.len(), lower.len()));
        let starts = word.char_indices().zip(lower.char_indices());
        let at: Vec<_> = starts.map(|((w, _), (l, _))| (w, l)).chain(ends).collect();
        Some(Self {
            splitter,
            word,
            done: HashMap::new(),
            strict,
            at,
            lower,
        })
    }

    fn len(&self) -> usize {
        self.at.len() - 1
    }

    fn lower(&self, from: usize, to: usize) -> &str {
        &self.lower[self.at[from].1..self.at[to].1]
    }

    fn text(&self, from: usize, to: usize) -> String {
        self.word[self.at[from].0..self.at[to].0].to_owned()
    }

    /// `isSimpleWord`.
    fn is_part(&self, from: usize, to: usize) -> bool {
        to >= from + MIN_PART && self.splitter.is_part(self.lower(from, to))
    }

    fn exception(&self, end: usize) -> Option<Vec<String>> {
        let word = &self.word[..self.at[end].0];
        self.splitter.exception(word, self.lower(0, end))
    }

    /// `split`: the parts of the first `end` letters. With `joins`, they come before another part,
    /// so an interfix may follow a single one.
    fn split(&mut self, end: usize, joins: bool) -> Option<Vec<String>> {
        if let Some(parts) = self.exception(end) {
            return Some(parts);
        }
        if self.is_part(0, end) {
            return Some(vec![self.text(0, end)]);
        }
        let lower = self.lower(0, end);
        let interfix = INTERFIXES.iter().find(|i| lower.ends_with(**i));
        let stem = interfix.map(|i| (end - i.len(), (*i).to_owned()));
        if let Some((stem, interfix)) = stem
            .clone()
            .filter(|&(stem, _)| joins && self.is_part(0, stem))
        {
            return Some(vec![self.text(0, stem), interfix]);
        }
        self.split_from_right(end).or_else(|| {
            let (stem, interfix) = stem?;
            let mut parts = self.split_from_right(stem)?;
            parts.push(interfix);
            Some(parts)
        })
    }

    /// `splitFromRight`: the longest last part that leaves something that can be split. Out of
    /// strict mode, a part split by hand on either side of a cut ends the search, and one listed part
    /// next to an unlisted one is enough.
    fn split_from_right(&mut self, end: usize) -> Option<Vec<String>> {
        if let Some(parts) = self.exception(end) {
            return Some(parts);
        }
        let starts = MIN_PART..(end + 1).saturating_sub(MIN_PART);
        if !self.strict {
            // Java walks the cuts from the right and returns at the first of these.
            let beside = starts
                .clone()
                .rev()
                .find_map(|start| self.beside_exception(start, end));
            if beside.is_some() {
                return beside;
            }
        }
        // Java goes on to the leftmost cut and keeps the last split it found.
        starts.into_iter().find_map(|start| self.cut(start, end))
    }

    /// `getExceptionSplitOrNull(right, left)` for the cut at `start`.
    fn beside_exception(&self, start: usize, end: usize) -> Option<Vec<String>> {
        let (left, right) = (self.text(0, start), self.text(start, end));
        if let Some(mut parts) = self.splitter.exception(&right, self.lower(start, end)) {
            parts.insert(0, left);
            return Some(parts);
        }
        let mut parts = self.splitter.exception(&left, self.lower(0, start))?;
        parts.push(right);
        Some(parts)
    }

    /// The split of the first `end` letters whose last part starts at `start`, if there is one.
    fn cut(&mut self, start: usize, end: usize) -> Option<Vec<String>> {
        let both = |a: &Self| Some(vec![a.text(0, start), a.text(start, end)]);
        if !self.is_part(start, end) {
            return if !self.strict && self.is_part(0, start) {
                both(self)
            } else {
                None
            };
        }
        if !self.done.contains_key(&start) {
            let parts = self.split(start, true);
            self.done.insert(start, parts);
        }
        match self.done.get(&start)?.clone() {
            Some(mut parts) => {
                parts.push(self.text(start, end));
                Some(parts)
            }
            None if !self.strict => both(self),
            None => None,
        }
    }
}
