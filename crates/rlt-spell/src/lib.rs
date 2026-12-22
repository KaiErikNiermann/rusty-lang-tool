//! LanguageTool 6.8's spelling verdicts for en-US and de-DE, ported from Java.
//!
//! [`LtSpelling::is_misspelled`] answers as `Language.getDefaultSpellingRule().isMisspelled(word)`
//! does for LT's `AmericanEnglish` (`MorfologikAmericanSpellerRule`) and `GermanyGerman`
//! (`GermanSpellerRule`): the call LT's rule filters make (`AbstractSuppressMisspelledSuggestionsFilter`,
//! `RemoveUnknownCompoundsFilter`, `GermanNumberInWordFilter`, `MultitokenSpellerFilter`).
//! [`LtSpelling::multitoken_suggestions`] answers as `MultitokenSpeller.getSuggestions(phrase,
//! accepted)` of `EnglishMultitokenSpeller` and `GermanMultitokenSpeller`.
//!
//! The data comes from one artifact, `resources/<lang>/spell.rkyv`, which `cargo xtask build-spell`
//! extracts from LT's jars; the library only takes its bytes, so it runs on wasm32 too.
//!
//! Two differences from Java are deliberate:
//!
//! - `MultitokenSpeller` caches results by phrase alone, ignoring the `accepted` flag
//!   (`MultitokenSpeller.java:70-84`), so in Java a phrase asked again with the other flag gets the
//!   first answer. This port has no cache and always answers for the flag given.
//! - Where Java would throw (`computeSuggestions` on a phrase that normalises to nothing), the port
//!   returns no suggestions.

mod added_compound;
mod artifact;
mod english;
mod fsa;
mod german;
mod hunspell;
mod java;
mod lines;
mod multitoken;

pub use artifact::{
    RULES_PREFIX, ResourceFile, SPELL_FORMAT_VERSION, SpellData, VerbForms, to_bytes,
};

use added_compound::AddedCompounds;
use english::English;
use german::German;
pub use german::{German as GermanSpeller, WordList};
use multitoken::{Flavour, MultitokenSpeller};

/// Why an artifact could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum SpellError {
    /// The bytes are not a valid `spell.rkyv`.
    #[error("invalid spell artifact: {0}")]
    Artifact(String),
    /// The artifact was built for another format version.
    #[error("spell artifact has format version {found}, this build reads {expected}")]
    Version {
        /// The artifact's version.
        found: u32,
        /// [`SPELL_FORMAT_VERSION`].
        expected: u32,
    },
    /// The artifact's language is neither `en` nor `de`.
    #[error("no spelling port for language {0:?} (supported: en, de)")]
    Language(String),
    /// A resource the language needs is missing from the artifact.
    #[error("spell artifact lacks {0}")]
    MissingFile(String),
    /// A dictionary in the artifact is malformed.
    #[error("bad dictionary: {0}")]
    Dictionary(String),
}

/// The resource paths (as [`ResourceFile::path`]) a language's artifact must hold, or
/// `None` if the language has no port.
#[must_use]
pub fn resource_paths(lang: &str) -> Option<Vec<&'static str>> {
    let (own, flavour): (Vec<&'static str>, Flavour) = match lang {
        "en" => (
            [english::DICT, english::INFO]
                .into_iter()
                .chain(english::PLAIN)
                .chain([english::VARIANT])
                .collect(),
            Flavour::English,
        ),
        "de" => (
            [
                german::AFF,
                german::DIC,
                german::IGNORE,
                added_compound::FILE,
            ]
            .into_iter()
            .chain(german::SPELLING)
            .chain(german::PROHIBIT)
            .chain(german::WORD_LISTS)
            .collect(),
            Flavour::German,
        ),
        _ => return None,
    };
    let mut paths = own;
    for p in multitoken::files(flavour) {
        if !paths.contains(p) {
            paths.push(p);
        }
    }
    Some(paths)
}

/// The verbs whose forms German's `LineExpander` needs (`ab_reisen` lines name `reisen`), read
/// from `data`'s word lists; `cargo xtask build-spell` stores their forms in
/// [`SpellData::verb_forms`].
///
/// # Errors
/// Returns [`SpellError::MissingFile`] if a word list is missing.
pub fn german_prefixed_verbs(data: &SpellData) -> Result<Vec<String>, SpellError> {
    german::prefixed_verbs(&|path: &str| {
        data.file(path)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| SpellError::MissingFile(path.to_owned()))
    })
}

/// The language-specific verdict.
enum Checker {
    English(Box<English>),
    German(Box<German>),
}

/// One language's spelling verdicts, loaded from a `spell.rkyv` artifact.
pub struct LtSpelling {
    lang: String,
    checker: Checker,
    multitoken: MultitokenSpeller,
    /// German only.
    added_compounds: Option<AddedCompounds>,
}

impl std::fmt::Debug for LtSpelling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LtSpelling")
            .field("lang", &self.lang)
            .finish_non_exhaustive()
    }
}

impl LtSpelling {
    /// Load from the bytes of a `spell.rkyv` artifact (any alignment).
    ///
    /// # Errors
    /// Returns [`SpellError`] if the bytes are not a valid artifact of this format version, its
    /// language has no port, or a resource it needs is missing or malformed.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SpellError> {
        let data = artifact::from_bytes(bytes).map_err(|e| SpellError::Artifact(e.to_string()))?;
        Self::from_data(&data)
    }

    /// Load from an already deserialized artifact.
    ///
    /// # Errors
    /// As [`LtSpelling::from_bytes`], less the decoding.
    pub fn from_data(data: &SpellData) -> Result<Self, SpellError> {
        if data.version != SPELL_FORMAT_VERSION {
            return Err(SpellError::Version {
                found: data.version,
                expected: SPELL_FORMAT_VERSION,
            });
        }
        let file = |path: &str| {
            data.file(path)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| SpellError::MissingFile(path.to_owned()))
        };
        let (checker, flavour) = match data.lang.as_str() {
            "en" => (
                Checker::English(Box::new(English::new(&file)?)),
                Flavour::English,
            ),
            "de" => (
                Checker::German(Box::new(German::new(&file, &data.verb_forms)?)),
                Flavour::German,
            ),
            other => return Err(SpellError::Language(other.to_owned())),
        };
        let contents = multitoken::files(flavour)
            .iter()
            .map(|p| file(p))
            .collect::<Result<Vec<_>, _>>()?;
        let multitoken = MultitokenSpeller::new(flavour, &contents);
        let added_compounds = match checker {
            Checker::English(_) => None,
            Checker::German(_) => Some(AddedCompounds::new(&file(added_compound::FILE)?)?),
        };
        Ok(Self {
            lang: data.lang.clone(),
            checker,
            multitoken,
            added_compounds,
        })
    }

    /// The German speller's data, if this is one.
    #[must_use]
    pub fn german(&self) -> Option<&GermanSpeller> {
        match &self.checker {
            Checker::German(german) => Some(german),
            Checker::English(_) => None,
        }
    }

    /// The language code the artifact was built for (`en` or `de`).
    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// Whether LT's default spelling rule for the language calls `word` misspelled
    /// (`SpellingCheckRule.isMisspelled(String)` as the rule overrides it).
    #[must_use]
    pub fn is_misspelled(&self, word: &str) -> bool {
        match &self.checker {
            Checker::English(e) => e.is_misspelled(word),
            Checker::German(g) => g.is_misspelled(word),
        }
    }

    /// Whether `CompoundCheckFilter` finds `first` and `last` in its list of compounds, or `None`
    /// for a language without one.
    #[must_use]
    pub fn is_listed_compound(&self, first: &str, last: &str) -> Option<bool> {
        Some(self.added_compounds.as_ref()?.contains(first, last))
    }

    /// `MultitokenSpeller.getSuggestions(original, accepted_by_speller)`: suggestions for a phrase,
    /// where `accepted_by_speller` says whether the speller accepts all of its tokens.
    #[must_use]
    pub fn multitoken_suggestions(&self, original: &str, accepted_by_speller: bool) -> Vec<String> {
        self.multitoken
            .suggestions(original, accepted_by_speller, &|w| self.is_misspelled(w))
            .unwrap_or_default()
    }
}
