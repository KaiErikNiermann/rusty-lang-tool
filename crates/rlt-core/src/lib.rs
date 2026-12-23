//! Runtime checker core.
//!
//! This crate owns the **abstractions** every surface (CLI, WASM) and every cascade layer agree
//! on, but it does *not* depend on any concrete engine — the engine is injected. That dependency
//! inversion is the seam described in the plan: [`Engine`] is implemented by `rlt-engine` (a
//! vendored nlprule) today and can be swapped for a custom implementation later without touching
//! callers.
//!
//! ## Layout
//! - [`Engine`] — linguistic analysis seam (tokenize/tag/chunk → [`Analysis`]).
//! - [`Diagnostic`] & friends — the uniform output every layer emits.
//! - [`Checker`] — wires an [`Engine`] + L1 spelling + L2 rule matching and runs the cascade.
//!
//! M0 establishes these shapes; L1/L2 bodies arrive in M3/M4.

#![forbid(unsafe_code)]

mod clock;
mod date_filter;
mod date_names;
mod disambig;
mod disambig_filter;
mod find_suggestions;
mod insert_comma;
pub mod java_regex;
mod lexicon;
mod lookaround;
mod matcher;
pub mod overlap;
mod regex_cache;
mod spell;
mod spelling_filters;
pub mod string_tools;
mod suggestion_filter;
mod synth;
#[doc(hidden)]
pub use spell::fuzz_edits1;

#[cfg(not(target_arch = "wasm32"))]
pub use clock::SystemClock;
pub use clock::{Clock, Date, FixedClock, Weekday};
pub use disambig::ConfusionChecker;
pub use lexicon::Lexicon;
pub use matcher::compound_rule::{AntiToken, CompoundRule, CompoundRuleSpec};
pub use matcher::{Disambiguator, IrMatcher};
pub use synth::{Articles, Synthesizer};

use serde::{Deserialize, Serialize};

/// `s` lower-cased character by character, the key for case-insensitive comparison of text in any
/// script (ASCII-only folding leaves "Ü", "Ç" or Cyrillic capitals alone).
pub fn fold_case(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

/// Append `value` to `out` iff it is non-empty and not already present (order-preserving unique) —
/// taggers yield the same POS/lemma across a word's analyses, and downstream wants each once.
pub fn push_unique(out: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !out.iter().any(|v| v == value) {
        out.push(value.to_owned());
    }
}

/// Re-case `candidate` to match `source`'s leading capitalization (so `Recieve` → `Receive`, not
/// `receive`); leaves it untouched when `source` starts lower-case.
pub(crate) fn recase(source: &str, candidate: &str) -> String {
    if source.chars().next().is_some_and(char::is_uppercase) {
        string_tools::uppercase_first_char(candidate)
    } else {
        candidate.to_owned()
    }
}

/// Largest char-boundary offset `<= i` in `text` (`i` clamped to `text.len()` first).
///
/// `str::floor_char_boundary` is still unstable, so this is the stable stand-in.
#[must_use]
pub fn floor_char_boundary(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Smallest char-boundary offset `>= i` in `text` (`i` clamped to `text.len()` first).
///
/// `str::ceil_char_boundary` is still unstable, so this is the stable stand-in.
#[must_use]
pub fn ceil_char_boundary(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Whether `[start, end)` addresses `text` exactly: both ends in bounds, on char boundaries, and
/// ordered. Use this where a bad span must be **rejected** rather than repaired — the example
/// oracle, which would silently corrupt its own corpus if it spliced at a mid-character offset.
#[must_use]
pub fn is_valid_span(text: &str, start: usize, end: usize) -> bool {
    start <= end && end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end)
}

/// `&text[start..end]`, with both ends snapped **inward** to char boundaries and clamped to
/// `text.len()` — never panics, whatever offsets it is handed.
///
/// Byte offsets that reach this crate are ENGINE-REPORTED (an [`Engine`] tokenizer, an L4 tagger's
/// word spans, a `Diagnostic` deserialized from wasm) and so are not trusted to land on a UTF-8 char
/// boundary. Raw indexing panics on the first multi-byte document; since every non-English language
/// this tool ships is full of those, that is a crash on ordinary input rather than an edge case.
/// Use this where a bad span should be **tolerated**; use [`is_valid_span`] where it must be caught.
#[must_use]
pub fn safe_slice(text: &str, start: usize, end: usize) -> &str {
    let end = floor_char_boundary(text, end);
    let start = floor_char_boundary(text, start.min(end));
    &text[start..end]
}

/// A half-open byte range `[start, end)` into the checked text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "arbitrary", derive(arbitrary::Arbitrary))]
pub struct Span {
    /// Byte offset of the first byte in the span.
    pub start: usize,
    /// Byte offset one past the last byte in the span.
    pub end: usize,
}

/// A proposed replacement for the text under a diagnostic's span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    /// The text to substitute for the span.
    pub replacement: String,
}

/// Which cascade layer produced a diagnostic. Lets the UI and tests attribute findings, and lets
/// later layers compose with (rather than override) earlier ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// L1 — FSA dictionary spell check.
    Spelling,
    /// L2 — LanguageTool rule grammar.
    Grammar,
    /// L3 — statistical confusion-pair disambiguation (real-word errors, e.g. their/there).
    Statistical,
    /// L4 — neural edit-tagger (GECToR-style; the long-tail grammatical errors L1–L3 miss).
    Neural,
}

/// One finding: a span, the rule/source that flagged it, a human message, and ordered fixes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// The text region the finding applies to.
    pub span: Span,
    /// Machine-readable code: an LT rule id for [`Source::Grammar`], or `"SPELL"` for spelling.
    pub code: String,
    /// Human-readable explanation of the issue.
    pub message: String,
    /// Ordered candidate fixes (best first); may be empty.
    pub suggestions: Vec<Suggestion>,
    /// Which cascade layer produced this finding.
    pub source: Source,
    /// LanguageTool's priority for the rule behind it (`rlt_lang::rule_priority`): of two
    /// overlapping diagnostics the one with the higher priority is kept (see [`overlap`]). Internal
    /// to the checker: not serialized.
    #[serde(skip)]
    pub priority: i32,
}

/// The tag of the zero-width token opening a sentence (LT `SENTENCE_START_TAGNAME`).
pub const SENT_START: &str = "SENT_START";
/// The tag added to a sentence's last token (LT `SENTENCE_END_TAGNAME`).
pub const SENT_END: &str = "SENT_END";
/// The tag added to a paragraph's last token (LT `PARAGRAPH_END_TAGNAME`).
pub const PARA_END: &str = "PARA_END";
/// The `postag` that matches a token without readings (LT `PatternToken.UNKNOWN_TAG`). No reading
/// carries it.
pub const UNKNOWN_TAG: &str = "UNKNOWN";

/// One analysis of a token (LT `AnalyzedToken`): a lemma with its tag. A word the tagger does not
/// know has a single reading with neither.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "arbitrary", derive(arbitrary::Arbitrary))]
pub struct Reading {
    /// The base form, or `None` where the tagger gives none.
    pub lemma: Option<String>,
    /// The part-of-speech tag (LT tagset), or `None` for a word it does not know.
    pub tag: Option<String>,
}

impl Reading {
    /// The reading of a word nothing is known about.
    pub const BLANK: Self = Self {
        lemma: None,
        tag: None,
    };

    /// `lemma` tagged `tag`.
    #[must_use]
    pub fn new(lemma: impl Into<String>, tag: impl Into<String>) -> Self {
        Self {
            lemma: Some(lemma.into()),
            tag: Some(tag.into()),
        }
    }

    /// A tag that comes without a lemma (`SENT_START`, a punctuation class).
    #[must_use]
    pub fn tag_only(tag: impl Into<String>) -> Self {
        Self {
            lemma: None,
            tag: Some(tag.into()),
        }
    }

    /// Whether the reading says something about the word: it has a tag that is not the edge of a
    /// sentence or paragraph.
    #[must_use]
    pub fn is_analysis(&self) -> bool {
        self.tag
            .as_deref()
            .is_some_and(|t| t != SENT_END && t != PARA_END)
    }
}

/// A single analysed token: surface text, its span and its readings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "arbitrary", derive(arbitrary::Arbitrary))]
pub struct Token {
    /// The token's surface form as it appears in the source text.
    pub text: String,
    /// Where the token sits in the source text.
    pub span: Span,
    /// The analyses, in the tagger's order. Read them through [`readings`](Self::readings), which
    /// gives a token without any its blank one.
    pub analyses: Vec<Reading>,
    /// Chunk tags (`B-NP-singular`, `I-VP`, …), or `None` when no chunker ran, in which case a
    /// pattern's `chunk`/`chunk_re` constraint is not checked.
    pub chunks: Option<Vec<String>>,
    /// Set by a disambiguation rule with `action="immunize"` (LT's
    /// `AnalyzedTokenReadings.immunize`): no grammar-rule pattern token matches it, and the spelling
    /// check and the compound rule pass over it.
    pub immunized: bool,
    /// Set by a disambiguation rule with `action="ignore_spelling"`: the spelling check passes over
    /// it.
    pub ignore_spelling: bool,
}

impl Token {
    /// The token `text` at `span`, not analysed yet.
    #[must_use]
    pub fn new(text: impl Into<String>, span: Span) -> Self {
        Self {
            text: text.into(),
            span,
            ..Self::default()
        }
    }

    /// The analyses, at least one: a token the tagger gave none has [`Reading::BLANK`].
    #[must_use]
    pub fn readings(&self) -> &[Reading] {
        if self.analyses.is_empty() {
            &[Reading::BLANK]
        } else {
            &self.analyses
        }
    }

    /// The tags of its readings, in order.
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        self.analyses.iter().filter_map(|r| r.tag.as_deref())
    }

    /// The lemmas of its readings, in order; one per reading that has one.
    pub fn lemmas(&self) -> impl Iterator<Item = &str> {
        self.analyses.iter().filter_map(|r| r.lemma.as_deref())
    }

    /// Whether some reading has exactly this tag.
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags().any(|t| t == tag)
    }

    /// Whether some reading says something about the word (LT `isTagged`).
    #[must_use]
    pub fn is_tagged(&self) -> bool {
        self.analyses.iter().any(Reading::is_analysis)
    }

    /// The first reading's tag, or [`UNKNOWN_TAG`].
    #[must_use]
    pub fn first_tag(&self) -> &str {
        self.tags().next().unwrap_or(UNKNOWN_TAG)
    }

    /// Add a reading; it takes the place of a last one without a tag (LT
    /// `AnalyzedTokenReadings.addReading`).
    pub fn add_reading(&mut self, reading: Reading) {
        if self.analyses.last().is_some_and(|r| r.tag.is_none()) {
            self.analyses.pop();
        }
        self.analyses.push(reading);
    }

    /// Mark the token as its sentence's last (LT `setSentEnd`): one more reading, with the first
    /// one's lemma.
    pub fn set_sentence_end(&mut self) {
        self.set_edge(SENT_END);
    }

    fn set_edge(&mut self, tag: &str) {
        if !self.has_tag(tag) {
            let lemma = self.readings()[0].lemma.clone();
            self.add_reading(Reading {
                lemma,
                tag: Some(tag.to_owned()),
            });
        }
    }

    /// Replace the readings, keeping the marks of a sentence's and a paragraph's end (LT's
    /// `AnalyzedTokenReadings(old, newReadings, rule)`).
    pub fn replace_readings(&mut self, readings: Vec<Reading>) {
        let edges = [SENT_END, PARA_END].map(|edge| self.has_tag(edge).then_some(edge));
        self.analyses = readings;
        for edge in edges.into_iter().flatten() {
            self.set_edge(edge);
        }
    }

    /// Drop the readings `matches` holds for, keeping the marks of a sentence's and a paragraph's
    /// end (LT `removeReading`).
    pub fn remove_readings(&mut self, matches: impl Fn(&Reading) -> bool) {
        let kept = self
            .analyses
            .iter()
            .filter(|r| !matches(r))
            .cloned()
            .collect();
        self.replace_readings(kept);
    }
}

/// The result of running an [`Engine`] over a piece of text: the token graph downstream layers walk.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "arbitrary", derive(arbitrary::Arbitrary))]
pub struct Analysis {
    /// Tokens in source order.
    pub tokens: Vec<Token>,
}

/// Linguistic analysis seam: tokenization, POS tagging, chunking and disambiguation.
///
/// The vendored nlprule lives behind this trait (`rlt-engine`); a future custom engine implements
/// the same trait and drops in unchanged. Nothing in `rlt-core` names a concrete engine type.
pub trait Engine {
    /// Tokenize, tag, chunk and disambiguate `text` into the token graph the cascade walks.
    fn analyze(&self, text: &str) -> Analysis;

    /// Whether `word` is in the engine's lexicon (any inflected form / casing). This is the L1
    /// spelling membership oracle and the validity filter for correction candidates. The future
    /// custom engine answers it from its own FSA dictionary.
    fn is_known(&self, word: &str) -> bool;
}

/// L2 — rule-based grammar/style checking seam.
///
/// The baseline (`rlt-engine`) wraps nlprule's rule engine; the on-thesis swap walks `rlt-ir`
/// rules (compiled from current LT) over the token graph. Either way it emits [`Source::Grammar`]
/// diagnostics, so the cascade and the example oracle are agnostic to which backs it.
pub trait GrammarChecker {
    /// Produce grammar/style diagnostics for `text`, given its already-computed [`Analysis`] (the
    /// IR matcher walks the token graph; the nlprule baseline uses `text` directly). Only the IR
    /// matcher has rules that depend on `level`.
    fn grammar_diagnostics_at(
        &self,
        text: &str,
        analysis: &Analysis,
        level: Level,
    ) -> Vec<Diagnostic>;

    /// [`grammar_diagnostics_at`](Self::grammar_diagnostics_at) the default level.
    fn grammar_diagnostics(&self, text: &str, analysis: &Analysis) -> Vec<Diagnostic> {
        self.grammar_diagnostics_at(text, analysis, Level::Default)
    }
}

/// How strict a check is: LanguageTool's `JLanguageTool.Level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Level {
    /// Every rule but the `picky` ones.
    #[default]
    Default,
    /// The rules LanguageTool tags `picky` too: matters of style and typography that many texts
    /// get wrong on purpose.
    Picky,
}

/// A level name that is not one of [`Level`]'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownLevel(String);

impl std::fmt::Display for UnknownLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unknown level {:?}: expected \"default\" or \"picky\"",
            self.0
        )
    }
}

impl std::error::Error for UnknownLevel {}

impl std::str::FromStr for Level {
    type Err = UnknownLevel;

    /// `default` or `picky`, in any letter case (LanguageTool writes `PICKY`).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "default" => Ok(Self::Default),
            "picky" => Ok(Self::Picky),
            _ => Err(UnknownLevel(s.to_owned())),
        }
    }
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Default => "default",
            Self::Picky => "picky",
        })
    }
}

impl Level {
    /// Whether a rule runs at this level (`JLanguageTool.java:1228`, v6.8).
    fn runs(self, picky: bool) -> bool {
        !picky || self == Self::Picky
    }
}

/// Wires the L1 spelling and L2 grammar layers and runs the cascade over text.
///
/// Generic over a backend providing both seams so the concrete type is a compile-time choice at
/// the binary, with no dynamic dispatch on the hot path.
pub struct Checker<B: Engine + GrammarChecker> {
    backend: B,
    /// The script's lower-case alphabet, driving L1 spell-check membership + edit generation.
    /// Defaults to [`spell::ASCII_ALPHABET`] (en/de); the CLI/wasm pass the language's alphabet.
    alphabet: &'static str,
    /// The L1 spelling-diagnostic message, in the checked language (LanguageTool's localized
    /// `spelling` string). Defaults to English; the CLI/wasm pass the language's variant.
    spell_message: &'static str,
}

/// English default for the L1 spelling message when no language-specific one is supplied (the nlprule
/// baseline path); the native path passes the localized [`rlt_lang::SpellConfig::message`].
const DEFAULT_SPELL_MESSAGE: &str = "Possible spelling mistake found.";

impl<B: Engine + GrammarChecker> Checker<B> {
    /// Construct a checker over the given analysis + grammar backend, spell-checking against the
    /// ASCII alphabet (the historical English/German default).
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            alphabet: spell::ASCII_ALPHABET,
            spell_message: DEFAULT_SPELL_MESSAGE,
        }
    }

    /// Construct a checker whose L1 spell-checker uses the active language's `alphabet` (e.g. Cyrillic
    /// for Russian) and localized `spell_message` — both from `rlt_lang::SpellConfig`.
    pub fn with_spell(backend: B, alphabet: &'static str, spell_message: &'static str) -> Self {
        Self {
            backend,
            alphabet,
            spell_message,
        }
    }

    /// [`check_at`](Self::check_at) the default level.
    #[must_use]
    pub fn check(&self, text: &str) -> Vec<Diagnostic> {
        self.check_at(text, Level::Default)
    }

    /// Run the full cascade (L1 spelling + L2 grammar) over `text` and return its diagnostics,
    /// ordered by start position, with the overlapping ones LanguageTool would drop removed
    /// ([`overlap::clean_overlapping`]). L1 spelling diagnostics take part with priority 0; LT's
    /// German speller has -3 (`GERMAN_SPELLER_RULE`, `German.java:444`).
    #[must_use]
    pub fn check_at(&self, text: &str, level: Level) -> Vec<Diagnostic> {
        let analysis = self.backend.analyze(text);
        let mut diagnostics = spell::spelling_diagnostics(
            &self.backend,
            &analysis,
            self.alphabet,
            self.spell_message,
        );
        diagnostics.extend(self.backend.grammar_diagnostics_at(text, &analysis, level));
        strip_noop_suggestions(text, &mut diagnostics);
        diagnostics.sort_by_key(|d| d.span.start);
        overlap::clean_overlapping(text, diagnostics)
    }
}

/// Drop "fixes" that would replace a span with the text it already contains. Such **no-op suggestions**
/// are the formal signature of a *cyclic correction*: the user applies the fix, the text is unchanged,
/// the same diagnostic re-fires, and the editor offers the identical no-op again. They arise from
/// false-positive matches (e.g. a spacing rule firing on already-correct text and reconstructing it) or
/// a suggestion template that rebuilds its own input.
///
/// Enforcing "every surfaced suggestion strictly changes its span" makes the cyclic state
/// *unrepresentable* at this single chokepoint (every concrete checker funnels through here): applying
/// any offered fix is guaranteed to change the text, so it always makes progress. A diagnostic whose
/// suggestions were *all* no-ops has no real change to offer and is itself spurious, so it is removed;
/// a diagnostic that never carried a suggestion is informational (nothing to apply, cannot cycle) and
/// is kept.
fn strip_noop_suggestions(text: &str, diagnostics: &mut Vec<Diagnostic>) {
    diagnostics.retain_mut(|d| {
        if d.suggestions.is_empty() {
            return true;
        }
        let spanned = text.get(d.span.start..d.span.end).unwrap_or_default();
        d.suggestions.retain(|s| s.replacement != spanned);
        !d.suggestions.is_empty()
    });
}

/// Composes a separate [`Engine`] and [`GrammarChecker`] into one backend — e.g. nlprule for
/// analysis (L0/L1) plus the IR matcher for L2 — so [`Checker`] can drive both.
pub struct Composite<E: Engine, G: GrammarChecker> {
    engine: E,
    grammar: G,
}

impl<E: Engine, G: GrammarChecker> Composite<E, G> {
    /// Combine an analysis engine with a grammar checker.
    pub fn new(engine: E, grammar: G) -> Self {
        Self { engine, grammar }
    }
}

impl<E: Engine, G: GrammarChecker> Engine for Composite<E, G> {
    fn analyze(&self, text: &str) -> Analysis {
        self.engine.analyze(text)
    }
    fn is_known(&self, word: &str) -> bool {
        self.engine.is_known(word)
    }
}

impl<E: Engine, G: GrammarChecker> GrammarChecker for Composite<E, G> {
    fn grammar_diagnostics_at(
        &self,
        text: &str,
        analysis: &Analysis,
        level: Level,
    ) -> Vec<Diagnostic> {
        self.grammar.grammar_diagnostics_at(text, analysis, level)
    }
}

/// A [`GrammarChecker`] that contributes nothing — the L2 seam left deliberately empty. Composing it
/// with an [`Engine`] (via [`Composite`]) yields an L1-spelling-only backend, which the web demo's
/// progressive load uses to light up spelling the instant the tagger arrives, before the grammar IR
/// has finished downloading. Replacing it with a real [`IrMatcher`] later is a drop-in upgrade.
pub struct NoGrammar;

impl GrammarChecker for NoGrammar {
    fn grammar_diagnostics_at(
        &self,
        _text: &str,
        _analysis: &Analysis,
        _level: Level,
    ) -> Vec<Diagnostic> {
        Vec::new()
    }
}

/// Stacks an additional [`GrammarChecker`] `G` onto an [`Engine`] + [`GrammarChecker`] backend `B`,
/// **concatenating** both layers' diagnostics — additive composition where `G` never overrides `B`.
/// This is the seam every new cascade layer slots onto: analysis (`Engine`) is delegated to `B`,
/// and `grammar_diagnostics` runs `B` first, then appends `G`'s findings. L3 confusion ([`WithConfusion`])
/// and the L4 neural tagger are both just specialisations of this.
pub struct WithGrammar<B: Engine + GrammarChecker, G: GrammarChecker> {
    inner: B,
    extra: G,
}

impl<B: Engine + GrammarChecker, G: GrammarChecker> WithGrammar<B, G> {
    /// Wrap `inner`, appending `extra`'s diagnostics to the cascade.
    pub fn new(inner: B, extra: G) -> Self {
        Self { inner, extra }
    }
}

impl<B: Engine + GrammarChecker, G: GrammarChecker> Engine for WithGrammar<B, G> {
    fn analyze(&self, text: &str) -> Analysis {
        self.inner.analyze(text)
    }
    fn is_known(&self, word: &str) -> bool {
        self.inner.is_known(word)
    }
}

impl<B: Engine + GrammarChecker, G: GrammarChecker> GrammarChecker for WithGrammar<B, G> {
    fn grammar_diagnostics_at(
        &self,
        text: &str,
        analysis: &Analysis,
        level: Level,
    ) -> Vec<Diagnostic> {
        let mut diagnostics = self.inner.grammar_diagnostics_at(text, analysis, level);
        diagnostics.extend(self.extra.grammar_diagnostics_at(text, analysis, level));
        diagnostics
    }
}

/// L3 real-word-error detection stacked onto any backend — the [`WithGrammar`] specialisation for
/// [`ConfusionChecker`]. With an empty model it is a no-op. Construct via `WithConfusion::new`.
pub type WithConfusion<B> = WithGrammar<B, ConfusionChecker>;

#[cfg(test)]
mod noop_guard_tests {
    use super::*;

    fn diag(start: usize, end: usize, reps: &[&str]) -> Diagnostic {
        Diagnostic {
            span: Span { start, end },
            code: "TEST".to_owned(),
            message: String::new(),
            suggestions: reps
                .iter()
                .map(|r| Suggestion {
                    replacement: (*r).to_owned(),
                })
                .collect(),
            source: Source::Grammar,
            priority: 0,
        }
    }

    #[test]
    fn drops_diagnostic_whose_only_suggestion_is_identity() {
        // ESPACIO firing on correctly-spaced text: span ". No" suggested as ". No".
        let text = "pan. No se";
        let mut d = vec![diag(3, 7, &[". No"])];
        strip_noop_suggestions(text, &mut d);
        assert!(
            d.is_empty(),
            "a sole no-op suggestion → drop the spurious diagnostic"
        );
    }

    #[test]
    fn keeps_real_fix_that_changes_the_span() {
        // ESPACIO firing on genuinely-missing space: span ".No" suggested as ". No".
        let text = "pan.No se";
        let mut d = vec![diag(3, 6, &[". No"])];
        strip_noop_suggestions(text, &mut d);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].suggestions.len(), 1);
    }

    #[test]
    fn strips_only_the_noop_when_mixed() {
        let text = "teh cat";
        let mut d = vec![diag(0, 3, &["teh", "the"])]; // identity + real
        strip_noop_suggestions(text, &mut d);
        assert_eq!(d.len(), 1);
        assert_eq!(
            d[0].suggestions,
            vec![Suggestion {
                replacement: "the".to_owned()
            }]
        );
    }

    #[test]
    fn keeps_informational_diagnostic_with_no_suggestions() {
        // A spell flag with no candidate (e.g. an OOV with no edit-1 hit) cannot cycle → keep it.
        let text = "xyzzy";
        let mut d = vec![diag(0, 5, &[])];
        strip_noop_suggestions(text, &mut d);
        assert_eq!(d.len(), 1);
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    // "naïve" — the 'ï' occupies bytes 2..4, so 3 is a mid-character offset.
    const S: &str = "naïve";

    #[test]
    fn floor_and_ceil_snap_off_a_mid_char_offset() {
        assert!(!S.is_char_boundary(3));
        assert_eq!(floor_char_boundary(S, 3), 2);
        assert_eq!(ceil_char_boundary(S, 3), 4);
    }

    #[test]
    fn boundaries_clamp_past_the_end() {
        assert_eq!(floor_char_boundary(S, 999), S.len());
        assert_eq!(ceil_char_boundary(S, 999), S.len());
    }

    #[test]
    fn safe_slice_does_not_panic_on_a_mid_char_span() {
        assert_eq!(safe_slice(S, 0, 3), "na");
        assert_eq!(safe_slice(S, 3, 999), "ïve");
        assert_eq!(safe_slice(S, 0, S.len()), S);
    }

    #[test]
    fn safe_slice_tolerates_inverted_and_out_of_range_spans() {
        assert_eq!(safe_slice(S, 4, 2), "");
        assert_eq!(safe_slice(S, 900, 999), "");
    }

    #[test]
    fn is_valid_span_rejects_what_safe_slice_repairs() {
        assert!(is_valid_span(S, 0, 2));
        assert!(!is_valid_span(S, 0, 3), "3 is mid-character");
        assert!(!is_valid_span(S, 0, 999), "past the end");
        assert!(!is_valid_span(S, 4, 2), "inverted");
    }
}

/// Builders the unit tests share.
#[cfg(test)]
pub(crate) mod testing {
    use rlt_ir::{Construct, TokenPat};

    use crate::{Reading, Span, Token};

    /// A token at the start of the text with one reading per tag and lemma, paired in order; the
    /// shorter list repeats its last entry, and an empty one gives readings without a tag or lemma.
    pub(crate) fn token(text: &str, tags: &[&str], lemmas: &[&str]) -> Token {
        let nth = |list: &[&str], i: usize| {
            let last = list.len().checked_sub(1)?;
            Some(list[i.min(last)].to_owned())
        };
        let end = text.len();
        let mut token = Token::new(text, Span { start: 0, end });
        token.analyses = (0..tags.len().max(lemmas.len()))
            .map(|i| Reading {
                lemma: nth(lemmas, i),
                tag: nth(tags, i),
            })
            .collect();
        token
    }

    /// The tags of a token's readings.
    pub(crate) fn tags(token: &Token) -> Vec<&str> {
        token.tags().collect()
    }

    /// A pattern token for exactly `word`.
    pub(crate) fn lit(word: &str) -> Construct {
        Construct::Token(TokenPat {
            text: Some(word.to_owned()),
            ..Default::default()
        })
    }
}
