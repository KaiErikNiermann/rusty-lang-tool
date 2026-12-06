//! The `chunker.rkyv` artifact: the three OpenNLP models and the POS tag dictionary.
//!
//! Strings are interned per table as one text blob plus end offsets, and weights are kept as the
//! `f64` the models store, so evaluation is bit-identical to OpenNLP's.

use std::hash::Hasher;

use hashbrown::HashTable;
use rkyv::{Archive, Deserialize, Serialize};
use rustc_hash::FxHasher;

/// Version of the artifact layout; bump on any change to these types.
pub const FORMAT_VERSION: u32 = 1;

/// A list of strings stored as one blob: string `i` is `text[ends[i - 1]..ends[i]]`.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Interned {
    /// All strings, concatenated.
    pub text: String,
    /// Byte offset in `text` where each string ends.
    pub ends: Vec<u32>,
}

impl Interned {
    /// Interns `strings` in order.
    ///
    /// # Panics
    /// When the text passes 4 GiB.
    #[must_use]
    pub fn new<'a>(strings: impl IntoIterator<Item = &'a str>) -> Self {
        let mut out = Self::default();
        for s in strings {
            out.text.push_str(s);
            out.ends
                .push(u32::try_from(out.text.len()).expect("interned text under 4 GiB"));
        }
        out
    }

    /// Number of strings.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether there are no strings.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// String `i`.
    ///
    /// # Panics
    /// When `i` is out of range.
    #[must_use]
    pub fn get(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.text[start..self.ends[i] as usize]
    }
}

/// One maxent model as `GISModelReader.constructModel` reads it (GISModelReader.java:67-80).
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct GisData {
    /// Outcome names, by outcome id.
    pub outcomes: Interned,
    /// Predicate names, by predicate id.
    pub preds: Interned,
    /// Outcome patterns: the outcome ids each group of predicates has parameters for.
    pub patterns: Vec<Vec<u8>>,
    /// How many consecutive predicates (in id order) use each pattern.
    pub pattern_counts: Vec<u32>,
    /// Parameters of every predicate in id order, one per outcome of its pattern.
    pub params: Vec<f64>,
}

/// The whole chunker artifact.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ChunkerData {
    /// [`FORMAT_VERSION`] at build time.
    pub format: u32,
    /// `en-token.bin`'s `token.model`.
    pub tokenizer: GisData,
    /// The tokenizer manifest's `useAlphaNumericOptimization`.
    pub tokenizer_alnum_optimization: bool,
    /// `en-pos-maxent.bin`'s `pos.model`.
    pub pos: GisData,
    /// The POS beam size (manifest `BeamSize`, else `POSTaggerME.DEFAULT_BEAM_SIZE` = 3).
    pub pos_beam: u32,
    /// Words of `tags.tagdict` (case-sensitive).
    pub tag_dict_words: Interned,
    /// For each word, the POS outcome ids its dictionary entry allows.
    pub tag_dict_tags: Vec<Vec<u16>>,
    /// `en-chunker.bin`'s `chunker.model`.
    pub chunker: GisData,
    /// The chunker beam size (`ChunkerME.DEFAULT_BEAM_SIZE` = 10 unless the manifest sets one).
    pub chunker_beam: u32,
}

fn hash_units(units: impl Iterator<Item = u16>) -> u64 {
    let mut h = FxHasher::default();
    for u in units {
        h.write_u16(u);
    }
    h.finish()
}

/// Exact-match lookup from a Java string to the index of an interned string.
#[derive(Debug, Clone)]
pub(crate) struct StrTable {
    strings: Interned,
    table: HashTable<u32>,
}

impl StrTable {
    /// Indexes `strings`; a later duplicate shadows an earlier one.
    pub(crate) fn new(strings: Interned) -> Self {
        let mut table = HashTable::with_capacity(strings.len());
        for i in 0..strings.len() {
            let s = strings.get(i);
            let hash = hash_units(s.encode_utf16());
            let id = u32::try_from(i).expect("under 2^32 strings");
            match table.find_mut(hash, |&j: &u32| strings.get(j as usize) == s) {
                Some(slot) => *slot = id,
                None => {
                    table.insert_unique(hash, id, |&j: &u32| {
                        hash_units(strings.get(j as usize).encode_utf16())
                    });
                }
            }
        }
        Self { strings, table }
    }

    /// Index of the string equal to `key`; a key with unpaired surrogates matches nothing, as no
    /// interned string has them.
    pub(crate) fn get(&self, key: &[u16]) -> Option<u32> {
        let hash = hash_units(key.iter().copied());
        self.table
            .find(hash, |&j| {
                self.strings
                    .get(j as usize)
                    .encode_utf16()
                    .eq(key.iter().copied())
            })
            .copied()
    }
}
