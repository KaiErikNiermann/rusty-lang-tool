//! The `spell.rkyv` artifact: LanguageTool's spelling resources for one language, as `cargo xtask
//! build-spell` extracts them from LT's jars.
//!
//! The artifact keeps the resource files as LanguageTool ships them, keyed by their path under
//! `org/languagetool/resource/` (or `org/languagetool/rules/`), so that every rule for reading them (comments, `#` tags, flag
//! expansion, line joining across concatenated files) runs in this crate as it does in Java. The one
//! derived table is German's verb forms: `LineExpander` expands `ab_reisen` lines through the German
//! synthesizer, whose dictionary is too large to ship for that alone, so `build-spell` stores the
//! forms each such verb has.

use rkyv::{Archive, Deserialize, Serialize};

/// Format version; bumped whenever [`SpellData`]'s layout or meaning changes, or a language needs
/// another file. 2: German has `rules/de/addedCompound.txt`.
pub const SPELL_FORMAT_VERSION: u32 = 2;

/// The start of the paths of files that LT keeps with its rules (`getFromRulesDirAsStream`), not
/// with its resources. No language has the code `rules`.
pub const RULES_PREFIX: &str = "rules/";

/// One resource file, byte for byte.
#[derive(Debug, Clone, Archive, Serialize, Deserialize)]
pub struct ResourceFile {
    /// The path under `org/languagetool/resource/`, e.g. `en/hunspell/spelling.txt`; a path that
    /// starts with [`RULES_PREFIX`] is under `org/languagetool/` instead.
    pub path: String,
    /// The file's bytes.
    pub bytes: Vec<u8>,
}

/// The verb forms `GermanSynthesizer.synthesizeForPosTags(verb, tag -> tag.startsWith("VER:"))`
/// returns for one verb.
#[derive(Debug, Clone, Archive, Serialize, Deserialize)]
pub struct VerbForms {
    /// The verb (lemma).
    pub verb: String,
    /// Its distinct forms, sorted (`LineExpander` puts them in a `HashSet` first).
    pub forms: Vec<String>,
}

/// Everything one language's spelling verdicts need.
#[derive(Debug, Clone, Archive, Serialize, Deserialize)]
pub struct SpellData {
    /// [`SPELL_FORMAT_VERSION`] at build time.
    pub version: u32,
    /// The language: `en` (LT's en-US speller) or `de` (de-DE).
    pub lang: String,
    /// The resource files the language reads.
    pub files: Vec<ResourceFile>,
    /// German verb forms for `LineExpander` (empty for English).
    pub verb_forms: Vec<VerbForms>,
}

impl SpellData {
    /// The bytes of the resource at `path`, if the artifact has it.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.bytes.as_slice())
    }
}

/// Serialize `data` to the artifact's bytes.
///
/// # Errors
/// Returns rkyv's error if serialization fails (it does not for well-formed data).
pub fn to_bytes(data: &SpellData) -> Result<Vec<u8>, rkyv::rancor::Error> {
    rkyv::to_bytes::<rkyv::rancor::Error>(data).map(|b| b.to_vec())
}

/// Deserialize and validate artifact bytes (any alignment).
pub(crate) fn from_bytes(bytes: &[u8]) -> Result<SpellData, rkyv::rancor::Error> {
    rkyv::from_bytes::<SpellData, rkyv::rancor::Error>(&rlt_ir::align_bytes(bytes))
}
