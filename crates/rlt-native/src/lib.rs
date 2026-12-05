//! Native analysis engine — the on-thesis replacement for the vendored nlprule engine.
//!
//! Pipeline (pure Rust, wasm-capable): `text → srx sentence segmentation → word tokenization → FST
//! POS tagging → disambiguation → Analysis`. It implements [`rlt_core::Engine`], so it drops in
//! behind the same seam nlprule sits behind today, but produces **current-LT** tags/lemmas (the
//! lever on the L2 oracle) instead of nlprule's LT-v5.2 ones.
//!
//! This module currently provides the segmentation + tokenization front of the pipeline (spans into
//! the source text); the FST tagger and disambiguation land in the following milestones.

#![forbid(unsafe_code)]

mod compound;
pub use compound::CompoundSplitter;
mod en_tokenize;
mod lt_tokenize;
mod srx_subset;
mod synth;
mod tagger;

pub use synth::{
    DictSynthesizer, ManualEntry, SynthError, SynthSources, build_artifact as build_synth_artifact,
    parse_manual_entries,
};
pub use tagger::{Tagger, TaggerError, WordData, build_artifact, build_from_triples};

use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use rlt_core::{Analysis, Disambiguator, Engine, Span, Token, push_unique};
use rlt_lang::{Compounding, LangConfig, Normalization, TagSet, WordTagger, WordTokenizer};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// Errors constructing the engine from its artifacts.
#[derive(Debug, thiserror::Error)]
pub enum NativeError {
    /// `segment.srx` could not be parsed.
    #[error("parsing segment.srx: {0}")]
    Srx(String),
    /// The tagger artifact could not be loaded.
    #[error(transparent)]
    Tagger(#[from] TaggerError),
    /// The disambiguation artifact could not be loaded.
    #[error("loading disambiguation rules: {0}")]
    Disambig(String),
    /// An artifact file could not be read.
    #[error("reading artifact: {0}")]
    Io(#[from] std::io::Error),
}

/// The native analysis engine: sentence segmentation + tokenization + FST POS tagging + (optional)
/// disambiguation behind [`rlt_core::Engine`]. A drop-in replacement for the vendored nlprule engine.
pub struct NativeEngine {
    segmenter: Segmenter,
    /// Shared with the synthesizer's compound splitter ([`compound_splitter`](Self::compound_splitter)).
    tagger: Arc<Tagger>,
    disambiguator: Option<Disambiguator>,
    /// The structural tagset this language's grammar anchors on (Penn vs STTS).
    tagset: &'static TagSet,
    /// Compound-word splitting rules, if the language compounds (German); `None` otherwise.
    compounds: Option<&'static Compounding>,
    /// How surface forms are normalized to their dictionary-lookup key (Arabic strips tashkeel; the
    /// default `None` is a no-op, so en/de/ru stay byte-identical).
    normalization: Normalization,
    /// Elision clitics that split off a leading apostrophe-word (French/Italian); empty otherwise.
    elision: &'static [&'static str],
    /// Add the lower-case form's analyses to the sentence-initial word (German).
    sentence_start_lowercase: bool,
    word_tokenizer: WordTokenizer,
    word_tagger: WordTagger,
}

impl NativeEngine {
    /// Assemble from a loaded segmenter + tagger, using the English tagset (no disambiguation). Use
    /// [`with_tagset`](Self::with_tagset) for another language and [`with_disambiguator`](Self::with_disambiguator)
    /// to add disambiguation.
    #[must_use]
    pub fn new(segmenter: Segmenter, tagger: Tagger) -> Self {
        Self {
            segmenter,
            tagger: Arc::new(tagger),
            disambiguator: None,
            tagset: &rlt_lang::EN.tagset,
            compounds: None,
            normalization: Normalization::None,
            elision: &[],
            sentence_start_lowercase: false,
            word_tokenizer: WordTokenizer::Generic,
            word_tagger: WordTagger::Lookup,
        }
    }

    /// Use a specific language's structural tagset.
    #[must_use]
    pub fn with_tagset(mut self, tagset: &'static TagSet) -> Self {
        self.tagset = tagset;
        self
    }

    /// Attach a disambiguation pass (run after tagging, before the result is returned).
    #[must_use]
    pub fn with_disambiguator(mut self, disambiguator: Disambiguator) -> Self {
        self.disambiguator = Some(disambiguator);
        self
    }

    /// The language's compound splitter over this engine's dictionary, for the synthesizer's compound
    /// fallback ([`DictSynthesizer::with_compounds`]); `None` if the language does not compound.
    #[must_use]
    pub fn compound_splitter(&self) -> Option<CompoundSplitter> {
        self.compounds
            .map(|rules| CompoundSplitter::new(Arc::clone(&self.tagger), rules))
    }

    /// The distinct POS tags the lexicon assigns to `word` (deduplicated) — used at build time to
    /// derive the L3 confusion model's POS-context statistics. Empty for unknown words.
    #[must_use]
    pub fn pos_tags(&self, word: &str) -> Vec<String> {
        let mut tags = Vec::new();
        if let Some(analyses) = self.tagger.analyses(word) {
            for wd in analyses {
                push_unique(&mut tags, &wd.tag);
            }
        }
        tags
    }

    /// Load from in-memory bytes — the wasm path. `segment_srx` is the SRX XML; `tagger` is the rkyv
    /// tagger artifact; `cfg` selects the SRX language + the structural tagset. Disambiguation is
    /// attached via [`with_disambiguator`](Self::with_disambiguator).
    ///
    /// # Errors
    /// Returns [`NativeError`] if either artifact is malformed.
    pub fn from_bytes(
        cfg: &'static LangConfig,
        segment_srx: &str,
        tagger: &[u8],
    ) -> Result<Self, NativeError> {
        Ok(Self {
            segmenter: Segmenter::from_srx(segment_srx, cfg.code)?,
            tagger: Arc::new(Tagger::from_bytes(tagger)?),
            disambiguator: None,
            tagset: &cfg.tagset,
            compounds: cfg.compounds.as_ref(),
            normalization: cfg.normalization,
            elision: cfg.elision,
            sentence_start_lowercase: cfg.sentence_start_lowercase,
            word_tokenizer: cfg.word_tokenizer,
            word_tagger: cfg.word_tagger,
        })
    }

    /// Load from files on disk — the native path. `disambig` (the `disambig.rkyv` artifact) is
    /// optional; without it the engine emits raw, un-disambiguated lexicon tags.
    ///
    /// # Errors
    /// Returns [`NativeError`] if a file is missing or an artifact is malformed.
    pub fn from_paths(
        cfg: &'static LangConfig,
        segment_srx: &Path,
        tagger: &Path,
        disambig: Option<&Path>,
    ) -> Result<Self, NativeError> {
        let mut engine = Self::from_bytes(
            cfg,
            &std::fs::read_to_string(segment_srx)?,
            &std::fs::read(tagger)?,
        )?;
        if let Some(path) = disambig {
            engine.disambiguator = Some(
                Disambiguator::from_rkyv_bytes(&std::fs::read(path)?)
                    .map_err(|e| NativeError::Disambig(e.to_string()))?,
            );
        }
        Ok(engine)
    }

    /// Load `cfg`'s artifacts from their default paths (`segment.srx`, `resources/<code>/tagger.rkyv`,
    /// and `disambig.rkyv` when it exists) — the engine the CLI and the oracle tasks check with.
    ///
    /// # Errors
    /// Returns [`NativeError`] if a file is missing or an artifact is malformed.
    pub fn for_lang(cfg: &'static LangConfig) -> Result<Self, NativeError> {
        let disambig = std::path::PathBuf::from(cfg.disambig_path());
        Self::from_paths(
            cfg,
            Path::new(cfg.segment_srx_path()),
            Path::new(&cfg.tagger_path()),
            disambig.exists().then_some(disambig.as_path()),
        )
    }
}

impl Engine for NativeEngine {
    fn analyze(&self, text: &str) -> Analysis {
        let mut tokens = Vec::new();
        for range in self.segmenter.sentence_ranges(text) {
            // A zero-width SENT_START sentinel opens each sentence — LanguageTool authors its rules
            // (979 reference SENT_START) assuming this boundary token exists at position 0; without
            // it, every position-anchored pattern mis-aligns.
            let mut sentence = vec![Token {
                text: String::new(),
                span: Span {
                    start: range.start,
                    end: range.start,
                },
                tags: vec![self.tagset.sent_start.to_owned()],
                lemmas: Vec::new(),
                chunks: None,
            }];
            match self.word_tokenizer {
                WordTokenizer::Generic => {
                    tokenize_into(&text[range.clone()], range.start, &mut sentence);
                }
                WordTokenizer::LanguageTool { extra } => {
                    lt_tokenize::tokenize(&text[range.clone()], range.start, extra, &mut sentence);
                }
                WordTokenizer::English => en_tokenize::tokenize(
                    &text[range.clone()],
                    range.start,
                    &|w| self.en_is_tagged(w),
                    &mut sentence,
                ),
            }
            // Romance elision: split `l'homme` → `l'` + `homme` so each clitic is tagged from the dict.
            if !self.elision.is_empty() {
                sentence = apply_elision(sentence, self.elision);
            }
            for token in &mut sentence {
                // Tag by the normalized lookup key (Arabic: tashkeel stripped) while preserving the
                // token's surface text/span. en/de/ru + unvocalized input take the existing zero-alloc
                // `tag_token` path; only marked input allocates a stripped key.
                match (self.word_tagger, self.lookup_key(&token.text)) {
                    (WordTagger::English, _) => self.en_tag_token(token),
                    (WordTagger::Lookup, Cow::Borrowed(_)) => self.tagger.tag_token(token),
                    (WordTagger::Lookup, Cow::Owned(key)) => self.tagger.tag_token_as(token, &key),
                }
                if self.sentence_start_lowercase && token.span.start == range.start {
                    self.add_lowercase_analyses(token);
                }
                // Out-of-lexicon word + a compounding language → try a compound split, taking the head
                // constituent's analyses (so e.g. German `Haustür` is tagged, not flagged unknown).
                if token.tags.is_empty() {
                    if let Some(rules) = self.compounds {
                        // LT's GermanTagger tries a compound split first and only then a
                        // dash-linked word's last part.
                        if let Some(analyses) =
                            compound::analyze_compound(&token.text, &self.tagger, rules).or_else(
                                || compound::analyze_hyphenated(&token.text, &self.tagger, rules),
                            )
                        {
                            for wd in &analyses {
                                push_unique(&mut token.tags, &wd.tag);
                                push_unique(&mut token.lemmas, &wd.lemma);
                            }
                        }
                    }
                }
                push_structural_tags(token, self.tagset);
            }
            // SENT_END marks the sentence's final token — 331 grammar rules anchor on it.
            if let Some(last) = sentence.last_mut() {
                push_unique(&mut last.tags, self.tagset.sent_end);
            }
            // Disambiguation runs per sentence (LT's rules don't cross boundaries; the sentinels
            // bound them), narrowing/fixing tags before the L2 matcher sees them.
            if let Some(disambiguator) = &self.disambiguator {
                disambiguator.disambiguate(&mut sentence);
            }
            tokens.append(&mut sentence);
        }
        Analysis { tokens }
    }

    fn is_known(&self, word: &str) -> bool {
        let key = self.lookup_key(word);
        self.tagger.is_known(&key)
            || self
                .compounds
                .is_some_and(|rules| compound::is_compound(&key, &self.tagger, rules))
    }
}

impl NativeEngine {
    /// Whether LT's `EnglishTagger.tag` gives `word` a reading (v6.8, `EnglishTagger.java` lines
    /// 58-100): the word itself; its lower-case form unless it is lower-case or mixed-case; for an
    /// all-upper-case word, its capitalised form; for a word ending in `in'`, the `ing` form.
    fn en_is_tagged(&self, word: &str) -> bool {
        en_tagger_lookups(word, |key| self.tagger.is_known_exact(key))
    }

    /// Tag `token` as LT's `EnglishTagger.tag` does (see [`en_tagger_lookups`]).
    fn en_tag_token(&self, token: &mut Token) {
        let word = token.text.clone();
        en_tagger_lookups(&word, |key| self.tagger.tag_token_exact(token, key));
    }
}

/// The dictionary lookups of LT's `EnglishTagger.tag` (v6.8, `EnglishTagger.java` lines 58-89), in
/// order: `word`; its lower-case form when `word` is capitalised or all upper-case (not lower-case,
/// not mixed-case), *in addition to* the word's own readings; if neither had any, the capitalised form
/// of an all-upper-case word (`FRANCE` → `France`); if still none, for a word ending in `in'`, the
/// form ending in `ing` (and its lower-case form, under the same condition as above). `lookup(key)`
/// looks `key` up exactly, adding its readings if it is tagging, and says whether it had any; the
/// return value is whether any lookup did.
fn en_tagger_lookups(word: &str, mut lookup: impl FnMut(&str) -> bool) -> bool {
    let lower = word.to_lowercase();
    let all_upper = case::is_all_uppercase(word);
    let add_lower = lower != word && !case::is_mixed_case(word);
    let mut tagged = lookup(word);
    if add_lower {
        tagged |= lookup(&lower);
    }
    if !tagged && all_upper {
        let mut chars = lower.chars();
        let first_upper: String = chars
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(chars)
            .collect();
        tagged = lookup(&first_upper);
    }
    if !tagged && lower.ends_with("in'") {
        let g = if all_upper { "G" } else { "g" };
        let corrected = format!("{}{g}", &word[..word.len() - 1]);
        tagged = lookup(&corrected);
        if add_lower {
            tagged |= lookup(&corrected.to_lowercase());
        }
    }
    tagged
}

impl NativeEngine {
    /// Add the analyses of `token`'s lower-case form when it differs ("Ich" also gets "ich").
    fn add_lowercase_analyses(&self, token: &mut Token) {
        let lower = token.text.to_lowercase();
        if lower == token.text {
            return;
        }
        if let Some(analyses) = self.tagger.analyses(&lower) {
            for wd in &analyses {
                push_unique(&mut token.tags, &wd.tag);
                push_unique(&mut token.lemmas, &wd.lemma);
            }
        }
    }

    /// The dictionary-lookup key for a surface form under this engine's normalization. For
    /// `StripCombiningMarks`, drop every nonspacing mark; otherwise borrow the surface unchanged
    /// (zero-cost for en/de/ru, and for Arabic input that carries no tashkeel).
    fn lookup_key<'a>(&self, surface: &'a str) -> Cow<'a, str> {
        if self.normalization == Normalization::StripCombiningMarks
            && surface.chars().any(is_combining_mark)
        {
            Cow::Owned(surface.chars().filter(|c| !is_combining_mark(*c)).collect())
        } else {
            Cow::Borrowed(surface)
        }
    }
}

/// Sentence segmenter driven by LanguageTool's `segment.srx` (via the `srx` crate), specialized to
/// one language's rules.
pub struct Segmenter {
    rules: srx::Rules,
}

impl Segmenter {
    /// Build from the contents of `segment.srx`, selecting the rules for `lang` (e.g. `"en"`).
    ///
    /// Only the rule sets `lang` selects are compiled (see `srx_subset`).
    ///
    /// # Errors
    /// Returns [`NativeError::Srx`] if the SRX XML does not parse.
    pub fn from_srx(srx_xml: &str, lang: &str) -> Result<Self, NativeError> {
        let srx: srx::SRX = srx_subset::subset(srx_xml, lang)?
            .parse()
            .map_err(|e| NativeError::Srx(format!("{e:?}")))?;
        Ok(Self {
            rules: srx.language_rules(lang),
        })
    }

    /// Byte ranges of the sentences in `text`.
    #[must_use]
    pub fn sentence_ranges(&self, text: &str) -> Vec<Range<usize>> {
        self.rules.split_ranges(text)
    }
}

/// Add the tokenizer-level **structural** tags LanguageTool's tagger assigns by token *shape* — the
/// ones grammar rules anchor on heavily but the morphological lexicon doesn't carry. The tag *strings*
/// come from the language's [`TagSet`] (English Penn `CD`/`PCT`/`NNP` vs German STTS `ZAL`/…/`EIG`):
/// - all-digit token → `digit_tag` (a replacement, per `<token regexp>\d+</token>`);
/// - punctuation → `punctuation_tag`, plus the per-character literal class;
/// - an out-of-lexicon word → `proper_noun_tag` if capitalized, else `oov_tag`.
fn push_structural_tags(token: &mut Token, tagset: &TagSet) {
    let text = token.text.as_str();
    if !text.is_empty() && text.chars().all(is_decimal_digit) {
        token.tags.clear();
        token.lemmas.clear();
        token.tags.push(tagset.digit_tag.to_owned());
        return;
    }
    if !text.is_empty() && text.chars().all(|c| tagset.punctuation_chars.contains(&c)) {
        push_unique(&mut token.tags, tagset.punctuation_tag);
        if let Some((_, class)) = tagset
            .punctuation_classes
            .iter()
            .find(|(ch, _)| *ch == text)
        {
            push_unique(&mut token.tags, class);
        }
        return;
    }
    if token.tags.is_empty() {
        let capitalized = text.chars().next().is_some_and(char::is_uppercase);
        push_unique(
            &mut token.tags,
            if capitalized {
                tagset.proper_noun_tag
            } else {
                tagset.oov_tag
            },
        );
    }
}

/// LT's `StringTools` case tests (v6.8, `languagetool-core/.../tools/StringTools.java` lines
/// 180-247), on letters only.
mod case {
    /// `isAllUppercase`: no lower-case letter.
    pub(crate) fn is_all_uppercase(s: &str) -> bool {
        !s.chars().any(|c| c.is_alphabetic() && c.is_lowercase())
    }

    /// `isMixedCase`: not all upper-case, not capitalised, and not all lower-case.
    pub(crate) fn is_mixed_case(s: &str) -> bool {
        let not_all_lower = s.chars().any(|c| c.is_alphabetic() && !c.is_lowercase());
        !is_all_uppercase(s) && !is_capitalized(s) && not_all_lower
    }

    /// `isCapitalizedWord`: an upper-case first character and no other non-lower-case letter.
    fn is_capitalized(s: &str) -> bool {
        let mut chars = s.chars();
        chars.next().is_some_and(char::is_uppercase)
            && chars.all(|c| !c.is_alphabetic() || c.is_lowercase())
    }
}

/// Whether `c` belongs to a word token in the generic tokenizer (vs. a standalone punctuation or
/// symbol token). Apostrophe is included, so contractions stay one token; English has its own
/// tokenizer (`en_tokenize`), which splits them as LT does.
fn is_word_char(c: char) -> bool {
    // Nonspacing marks (Mn) are combining by definition — never a token of their own — so they fold
    // into the adjacent word (Arabic tashkeel, Hebrew niqqud, combining diacritics on decomposed
    // Latin). NFC en/de/ru text has no standalone Mn, so this clause never fires for them.
    c.is_alphanumeric() || c == '\'' || is_combining_mark(c)
}

/// Whether `c` is a Unicode nonspacing mark (general category `Mn`) — a combining diacritic.
fn is_combining_mark(c: char) -> bool {
    c.general_category() == GeneralCategory::NonspacingMark
}

/// Whether `c` is a Unicode decimal digit (general category `Nd`) — ASCII `0–9`, Arabic-Indic `٠–٩`,
/// Persian/Extended `۰–۹`, Devanagari, etc. Excludes `Nl`/`No` (Roman numerals, fractions like ½) so
/// en/de/ru stay byte-identical: their digit tokens are ASCII ⊂ Nd, so the truth value is unchanged.
fn is_decimal_digit(c: char) -> bool {
    c.general_category() == GeneralCategory::DecimalNumber
}

/// Tokenize `sentence` into word + punctuation tokens (whitespace is a boundary, not a token),
/// appending to `out` with byte spans **absolute** into the source text (offset by `base`). Tags and
/// lemmas are left empty here — the tagger fills them.
pub fn tokenize_into(sentence: &str, base: usize, out: &mut Vec<Token>) {
    let mut word_start: Option<usize> = None;
    for (i, c) in sentence.char_indices() {
        if is_word_char(c) {
            word_start.get_or_insert(i);
            continue;
        }
        if let Some(s) = word_start.take() {
            out.push(make_token(sentence, s, i, base));
        }
        if !c.is_whitespace() {
            out.push(make_token(sentence, i, i + c.len_utf8(), base));
        }
    }
    if let Some(s) = word_start {
        out.push(make_token(sentence, s, sentence.len(), base));
    }
}

/// Expand each token through [`split_elision`], so an elided clitic (`l'`, `dell'`) becomes its own
/// token. Tokens are still untagged here, so the new fragments inherit empty tags/lemmas.
fn apply_elision(tokens: Vec<Token>, clitics: &[&str]) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        split_elision(token, clitics, &mut out);
    }
    out
}

/// If `token` begins with an elision clitic followed (no space) by more letters — an **internal**
/// apostrophe whose prefix is in `clitics` — emit the clitic (with its apostrophe) and recurse on the
/// remainder; otherwise emit the token unchanged. Span arithmetic is exact (the apostrophe is one
/// ASCII byte), so `token.text == source[span]` still holds for every fragment.
fn split_elision(token: Token, clitics: &[&str], out: &mut Vec<Token>) {
    if let Some(p) = token.text.find('\'') {
        let after = p + 1; // ' is one byte
        if p > 0 && after < token.text.len() {
            let prefix = &token.text[..after];
            if clitics
                .iter()
                .any(|c| rlt_core::fold_case(c).eq(rlt_core::fold_case(prefix)))
            {
                let start = token.span.start;
                out.push(Token {
                    text: prefix.to_owned(),
                    span: Span {
                        start,
                        end: start + after,
                    },
                    tags: Vec::new(),
                    lemmas: Vec::new(),
                    chunks: None,
                });
                split_elision(
                    Token {
                        text: token.text[after..].to_owned(),
                        span: Span {
                            start: start + after,
                            end: token.span.end,
                        },
                        tags: Vec::new(),
                        lemmas: Vec::new(),
                        chunks: None,
                    },
                    clitics,
                    out,
                );
                return;
            }
        }
    }
    out.push(token);
}

fn make_token(sentence: &str, start: usize, end: usize, base: usize) -> Token {
    Token {
        text: sentence[start..end].to_owned(),
        span: Span {
            start: base + start,
            end: base + end,
        },
        tags: Vec::new(),
        lemmas: Vec::new(),
        chunks: None,
    }
}

/// Segment `text` into sentences and tokenize each, returning all tokens (untagged) in source order.
#[must_use]
pub fn segment_tokenize(segmenter: &Segmenter, text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for range in segmenter.sentence_ranges(text) {
        tokenize_into(&text[range.clone()], range.start, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surfaces(text: &str) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        tokenize_into(text, 0, &mut out);
        out.into_iter()
            .map(|t| (t.span.start, t.span.end, t.text))
            .collect()
    }

    #[test]
    fn tokenizes_words_and_punctuation_with_spans() {
        let toks = surfaces("Hello, world!");
        assert_eq!(
            toks,
            vec![
                (0, 5, "Hello".to_owned()),
                (5, 6, ",".to_owned()),
                (7, 12, "world".to_owned()),
                (12, 13, "!".to_owned()),
            ]
        );
    }

    #[test]
    fn keeps_contraction_as_one_token() {
        let toks = surfaces("don't");
        assert_eq!(toks, vec![(0, 5, "don't".to_owned())]);
    }

    #[test]
    fn spans_are_absolute_with_base_offset() {
        let mut out = Vec::new();
        tokenize_into("cat.", 10, &mut out);
        assert_eq!(out[0].span, Span { start: 10, end: 13 });
        assert_eq!(out[1].span, Span { start: 13, end: 14 });
    }

    #[test]
    fn handles_unicode_spans() {
        // "café." — é is 2 bytes, so the word span is 0..5 and the period 5..6.
        let toks = surfaces("café.");
        assert_eq!(
            toks,
            vec![(0, 5, "café".to_owned()), (5, 6, ".".to_owned()),]
        );
    }

    #[test]
    fn combining_marks_fold_into_one_token() {
        // مَكْتَبَة (library, fully vocalized) — tashkeel are combining marks (Mn); the whole vocalized
        // word must stay ONE token whose span covers every marked byte (not shatter into 6).
        let toks = surfaces("مَكْتَبَة");
        assert_eq!(toks.len(), 1, "vocalized word must be one token: {toks:?}");
        assert_eq!(toks[0].2, "مَكْتَبَة");
        assert_eq!(toks[0].0, 0);
        assert_eq!(toks[0].1, "مَكْتَبَة".len(), "span must cover the marked bytes");
    }

    #[test]
    fn elision_splits_clitics_but_not_truncations() {
        // Build the tokens for `text`, run the elision split, return (start, end, surface) tuples.
        let split = |text: &str, clitics: &[&str]| -> Vec<(usize, usize, String)> {
            let mut toks = Vec::new();
            tokenize_into(text, 0, &mut toks);
            apply_elision(toks, clitics)
                .into_iter()
                .map(|t| (t.span.start, t.span.end, t.text))
                .collect()
        };
        // French: l'homme → l' + homme (spans exact); qu'il → qu' + il; jusqu'à → jusqu' + à.
        assert_eq!(
            split("l'homme", rlt_lang::FR.elision),
            vec![(0, 2, "l'".into()), (2, 7, "homme".into())],
        );
        assert_eq!(split("qu'il", rlt_lang::FR.elision).len(), 2);
        assert_eq!(split("jusqu'à", rlt_lang::FR.elision)[0].2, "jusqu'");
        // Case folds for every letter: a sentence-initial `Ç'a` matches the clitic `ç'`.
        assert_eq!(split("Ç'a", rlt_lang::FR.elision)[0].2, "Ç'");
        // `aujourd'hui` is a whole word (prefix `aujourd'` is not a clitic) — must NOT split.
        assert_eq!(split("aujourd'hui", rlt_lang::FR.elision).len(), 1);
        // Italian: dell'arte splits; the truncation `po'` (terminal apostrophe) stays whole.
        assert_eq!(split("dell'arte", rlt_lang::IT.elision)[0].2, "dell'");
        assert_eq!(
            split("po'", rlt_lang::IT.elision),
            vec![(0, 3, "po'".into())]
        );
        // No elision configured → tokens pass through unchanged (en/de/ru/ar/es byte-identical).
        assert_eq!(split("don't", &[]), vec![(0, 5, "don't".into())]);
    }

    #[test]
    fn unicode_decimal_digits_get_digit_tag() {
        let tagset = &rlt_lang::EN.tagset; // digit_tag = "CD" (language-agnostic generalization)
        let digit_tags = |text: &str| {
            let mut t = Token {
                text: text.to_owned(),
                span: Span {
                    start: 0,
                    end: text.len(),
                },
                tags: Vec::new(),
                lemmas: Vec::new(),
                chunks: None,
            };
            push_structural_tags(&mut t, tagset);
            t.tags
        };
        // Arabic-Indic ٠–٩ and Extended/Persian ۰–۹ are Nd → digit_tag, like ASCII.
        assert_eq!(digit_tags("٢٠٢٤"), vec!["CD".to_owned()]);
        assert_eq!(digit_tags("۱۲۳"), vec!["CD".to_owned()]);
        assert_eq!(digit_tags("2024"), vec!["CD".to_owned()]);
        // Nl/No (Roman numerals, fractions) are NOT decimal digits → must stay out of digit_tag, so
        // en/de/ru never reclassify "½"/"Ⅻ" — proves the Nd (not is_numeric) choice.
        assert_ne!(digit_tags("½"), vec!["CD".to_owned()]);
        assert_ne!(digit_tags("Ⅻ"), vec!["CD".to_owned()]);
    }

    #[test]
    fn segmenter_splits_with_real_lt_srx() {
        // Exercise the actual LanguageTool segment.srx (fetched to resources/); skip if absent.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        let seg = Segmenter::from_srx(&xml, "en").expect("parse segment.srx");
        let text = "He went home. She stayed.";
        let sents: Vec<String> = seg
            .sentence_ranges(text)
            .iter()
            .map(|r| text[r.clone()].to_owned())
            .collect();
        assert_eq!(sents.len(), 2, "{sents:?}");
        assert!(
            sents[0].contains("home") && sents[1].contains("stayed"),
            "{sents:?}"
        );
        // Spans must tile the text exactly.
        assert_eq!(sents.concat(), text);
    }

    #[test]
    fn german_sentence_start_adds_lower_case_readings() {
        use std::collections::BTreeMap;

        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        let word = |lemma: &str, tag: &str| WordData {
            lemma: lemma.to_owned(),
            tag: tag.to_owned(),
        };
        let mut words = BTreeMap::new();
        words.insert("Ich".to_owned(), vec![word("Ich", "SUB:NOM:SIN:NEU")]);
        words.insert("ich".to_owned(), vec![word("ich", "PRO:PER:NOM:SIN:ALG")]);
        let artifact = build_artifact(&words).unwrap();
        let engine = |cfg: &'static LangConfig| {
            let tagger = Tagger::from_bytes(&artifact).unwrap();
            let mut e = NativeEngine::new(Segmenter::from_srx(&xml, "de").unwrap(), tagger);
            e.sentence_start_lowercase = cfg.sentence_start_lowercase;
            e.word_tokenizer = cfg.word_tokenizer;
            e.word_tagger = cfg.word_tagger;
            e
        };
        let tags = |e: &NativeEngine, text: &str| -> Vec<Vec<String>> {
            e.analyze(text)
                .tokens
                .into_iter()
                .filter(|t| t.text == "Ich")
                .map(|t| t.tags)
                .collect()
        };
        let de = engine(&rlt_lang::DE);
        // At the sentence start: the noun and the pronoun; elsewhere: the noun only.
        assert_eq!(
            tags(&de, "Ich sagte Ich laut"),
            [
                vec![
                    "SUB:NOM:SIN:NEU".to_owned(),
                    "PRO:PER:NOM:SIN:ALG".to_owned()
                ],
                vec!["SUB:NOM:SIN:NEU".to_owned()],
            ]
        );
        // Languages without the flag keep the plain lookup.
        assert_eq!(
            tags(&engine(&rlt_lang::RU), "Ich sagte"),
            [vec!["SUB:NOM:SIN:NEU".to_owned()]]
        );
    }

    /// English tags as LT's `EnglishTagger.tag` does (v6.8 lines 58-89): a capitalised or
    /// all-upper-case word gets its lower-case form's readings on top of its own, anywhere in the
    /// sentence; a mixed-case word does not; an all-upper-case word unknown in both forms falls back
    /// to its capitalised form; `-in'` falls back to `-ing`.
    #[test]
    fn english_merges_lower_case_readings_like_english_tagger() {
        use std::collections::BTreeMap;

        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        let word = |lemma: &str, tag: &str| WordData {
            lemma: lemma.to_owned(),
            tag: tag.to_owned(),
        };
        let mut words = BTreeMap::new();
        words.insert("Bill".to_owned(), vec![word("Bill", "NNP")]);
        words.insert("bill".to_owned(), vec![word("bill", "NN")]);
        words.insert("France".to_owned(), vec![word("France", "NNP")]);
        words.insert("going".to_owned(), vec![word("go", "VBG")]);
        let artifact = build_artifact(&words).unwrap();
        let tagger = Tagger::from_bytes(&artifact).unwrap();
        let mut e = NativeEngine::new(Segmenter::from_srx(&xml, "en").unwrap(), tagger);
        e.word_tokenizer = rlt_lang::EN.word_tokenizer;
        e.word_tagger = rlt_lang::EN.word_tagger;
        let tags = |text: &str, surface: &str| -> Vec<String> {
            let token = e
                .analyze(text)
                .tokens
                .into_iter()
                .find(|t| t.text == surface);
            let mut tags = token.unwrap().tags;
            tags.retain(|t| t.chars().all(|c| c.is_ascii_uppercase()));
            tags
        };
        assert_eq!(tags("I paid Bill today", "Bill"), ["NNP", "NN"]);
        assert_eq!(tags("I paid BILL today", "BILL"), ["NN"]);
        // A mixed-case word is looked up as written only, so it stays unknown.
        assert_eq!(tags("I paid bILL today", "bILL"), ["UNKNOWN"]);
        assert_eq!(tags("I love FRANCE today", "FRANCE"), ["NNP"]);
        assert_eq!(tags("I am goin' home", "goin'"), ["VBG"]);
    }

    #[test]
    fn analyze_segments_tokenizes_and_tags() {
        use std::collections::BTreeMap;

        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        let segmenter = Segmenter::from_srx(&xml, "en").expect("parse segment.srx");

        let mut words = BTreeMap::new();
        words.insert(
            "the".to_owned(),
            vec![WordData {
                lemma: "the".to_owned(),
                tag: "DT".to_owned(),
            }],
        );
        words.insert(
            "cat".to_owned(),
            vec![WordData {
                lemma: "cat".to_owned(),
                tag: "NN".to_owned(),
            }],
        );
        let tagger = Tagger::from_bytes(&build_artifact(&words).unwrap()).unwrap();

        let engine = NativeEngine::new(segmenter, tagger);
        let analysis = engine.analyze("The cat.");
        let toks: Vec<(&str, Vec<&str>)> = analysis
            .tokens
            .iter()
            .map(|t| (t.text.as_str(), t.tags.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            toks,
            vec![
                ("", vec!["SENT_START"]), // zero-width sentence-start sentinel
                ("The", vec!["DT"]),      // lower-case fallback resolves the sentence-initial cap
                ("cat", vec!["NN"]),
                (".", vec!["PCT", ".", "SENT_END"]), // structural: punctuation class + sentence-final
            ]
        );
        assert!(engine.is_known("The") && !engine.is_known("zzz"));
    }
}
