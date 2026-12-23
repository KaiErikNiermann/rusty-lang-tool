//! L2 — matching `rlt-ir` rules (compiled from *current* LanguageTool) over the token graph.
//!
//! This is the on-thesis differentiator: instead of nlprule's bundled v5.2 rules, it runs the
//! rules our converter compiled from LT's own XML. It is scored by the same example oracle as the
//! nlprule baseline, so the two are directly comparable.
//!
//! Scope: literal/regex/POS token matching with `inflected`, `negate`, `case_sensitive`,
//! `<exception>`s, `min`/`max`/`skip` quantifiers, `<or>`/`<and>` groups, `<marker>` spans,
//! `<antipattern>` suppression, rule-level `<regexp>` rules (matched over text), and suggestion
//! rendering — literal text + `<match no>`/`\N` token copies with case conversion and
//! `regexp_replace` transforms. `<phraseref>`s are inlined at convert time. Suggestions needing
//! morphological synthesis (`<match postag=…>`) are filled by a [`Synthesizer`] when the matcher is
//! given one; without it a `postag_replace` drops the suggestion and a plain `postag` copies the
//! matched surface. Rules left with an unsupported construct are skipped rather than matched wrong.
//!
//! How a pattern is matched is in [`scan`], agreement (`<unify>`) in [`unify`], and
//! `disambiguation.xml`, which uses the same patterns, in [`disambiguator`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use regex::Regex;
use rlt_ir::{
    BackRef, Case, Construct, ExceptionPat, ExceptionScope, RefToken, Rule, SugPart,
    Suggestion as IrSuggestion, TokenPat,
};

use crate::clock::Clock;
use crate::date_filter::{CompiledFilter, Matched, Rewrite, Verdict};
use crate::lookaround::{Groups, TextRegex};
use crate::synth::CompiledSynth;
use crate::{
    Analysis, Diagnostic, GrammarChecker, Level, Lexicon, Reading, Source, Span, Suggestion,
    Synthesizer, Token, UNKNOWN_TAG,
};

pub mod compound_rule;
mod disambiguator;
mod multiword;
mod scan;
mod unify;

pub use disambiguator::Disambiguator;
use scan::{Capture, Memo, Pattern, Scratch, Sentence, UnifyRegion};

/// The IR-rule grammar checker: compiles a rule set once, then matches it over each analysis.
pub struct IrMatcher {
    rules: Vec<CompiledRule>,
    /// Indices of rules whose first element is a plain literal word → only tried where it occurs.
    by_first_literal: HashMap<String, Vec<usize>>,
    /// Indices of rules whose first element is not a plain literal and that require no literal word
    /// anywhere → tried at every position of every text.
    general: Vec<usize>,
    /// Indices of the other rules whose first element is not a plain literal, keyed by one word
    /// they require ([`CompiledRule::required`]) → tried at every position, but only in texts
    /// that contain all their required words.
    general_by_word: HashMap<String, Vec<usize>>,
    /// Per compiled rule, the group of its first-element test (see [`first_test_key`]): rules
    /// whose first token test is the same share one evaluation per start position.
    first_group: Vec<Option<usize>>,
    /// For each first-element group, a rule whose first element is that test.
    first_reps: Vec<usize>,
    /// Rule-level `<regexp>` rules, matched as a regex over the sentence text.
    regexp_rules: Vec<CompiledRegexpRule>,
    /// The language's word-form generator, if its artifact is present.
    synthesizer: Option<Arc<dyn Synthesizer>>,
    /// Today's date, for the rules whose filter compares with it (see [`crate::clock`]).
    clock: Option<Arc<dyn Clock>>,
    /// Word lookups for the rules whose filter tags or spells words outside the sentence (see
    /// [`crate::lexicon`]).
    lexicon: Option<Arc<dyn Lexicon>>,
    /// The language's rule for compounds written apart (`DE_COMPOUNDS`, `EN_COMPOUNDS`), if
    /// attached.
    compound_rule: Option<Arc<compound_rule::CompoundRule>>,
}

impl IrMatcher {
    /// Compile a rule set (skipping rules that cannot be matched faithfully), without synthesis.
    #[must_use]
    pub fn new(rules: &[Rule]) -> Self {
        Self::with_synthesizer(rules, None)
    }

    /// Compile a rule set; with a `synthesizer`, suggestions that ask for inflected forms
    /// (`<match postag=…>`) are rendered with them, otherwise they behave as in [`IrMatcher::new`].
    #[must_use]
    pub fn with_synthesizer(rules: &[Rule], synthesizer: Option<Arc<dyn Synthesizer>>) -> Self {
        crate::regex_cache::scoped(|| Self::build(rules, synthesizer))
    }

    /// [`with_synthesizer`](Self::with_synthesizer), inside its regex cache scope.
    fn build(rules: &[Rule], synthesizer: Option<Arc<dyn Synthesizer>>) -> Self {
        let synthesis = synthesizer.is_some();
        let mut compiled = Vec::new();
        let mut by_first_literal: HashMap<String, Vec<usize>> = HashMap::new();
        let mut general = Vec::new();
        let mut general_by_word: HashMap<String, Vec<usize>> = HashMap::new();
        let mut first_group = Vec::new();
        let mut first_reps = Vec::new();
        let mut first_keys: HashMap<String, usize> = HashMap::new();
        let mut regexp_rules = Vec::new();
        for (order, r) in rules.iter().enumerate() {
            if r.pattern
                .iter()
                .any(|c| matches!(c, Construct::Regexp { .. }))
            {
                regexp_rules.extend(compile_regexp_rule(r).map(|rr| CompiledRegexpRule {
                    order: order + 1,
                    ..rr
                }));
                continue;
            }
            let Some(rule) = compile_rule(r, synthesis).map(|cr| CompiledRule {
                order: order + 1,
                ..cr
            }) else {
                continue;
            };
            let idx = compiled.len();
            first_group.push(first_test_key(r, &rule).map(|key| {
                let next = first_reps.len();
                let g = *first_keys.entry(key).or_insert(next);
                if g == next {
                    first_reps.push(idx);
                }
                g
            }));
            match rule.pattern.first_literal() {
                Some(word) => by_first_literal.entry(word).or_default().push(idx),
                None => match rule.pattern.index_clause() {
                    Some(words) => {
                        for w in words {
                            general_by_word.entry(w.clone()).or_default().push(idx);
                        }
                    }
                    None => general.push(idx),
                },
            }
            compiled.push(rule);
        }
        Self {
            rules: compiled,
            by_first_literal,
            general,
            general_by_word,
            first_group,
            first_reps,
            regexp_rules,
            synthesizer,
            // The operating system's clock where it can be read; wasm has none until the caller
            // supplies one (`SystemTime::now()` panics there).
            #[cfg(not(target_arch = "wasm32"))]
            clock: Some(Arc::new(crate::clock::SystemClock)),
            #[cfg(target_arch = "wasm32")]
            clock: None,
            lexicon: None,
            compound_rule: None,
        }
    }

    /// Use `lexicon` for the filters that look words up outside the sentence; without one, a rule
    /// whose filter needs it is skipped.
    #[must_use]
    pub fn with_lexicon(mut self, lexicon: Arc<dyn Lexicon>) -> Self {
        self.lexicon = Some(lexicon);
        self
    }

    /// Also run the language's compound rule, a port of one of LT's Java rules. Its spelling
    /// check of a suggestion uses the lexicon given to [`IrMatcher::with_lexicon`].
    #[must_use]
    pub fn with_compound_rule(mut self, rule: Arc<compound_rule::CompoundRule>) -> Self {
        self.compound_rule = Some(rule);
        self
    }

    /// Run without a date: rules whose filter needs it are skipped (what a wasm build does until it
    /// is given a clock).
    #[must_use]
    pub fn without_clock(mut self) -> Self {
        self.clock = None;
        self
    }

    /// Use `clock` for today's date instead of the default (the system clock on native targets, none
    /// on wasm). A rule whose filter needs the date is skipped while there is no date to read.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Compile a rule set from the converter's rkyv artifact bytes.
    ///
    /// # Errors
    /// Returns an error if `bytes` is not a valid archived `Vec<Rule>`.
    pub fn from_rkyv_bytes(bytes: &[u8]) -> Result<Self, rkyv::rancor::Error> {
        Self::from_rkyv_bytes_with(bytes, None)
    }

    /// [`IrMatcher::from_rkyv_bytes`] with a [`Synthesizer`] (see [`IrMatcher::with_synthesizer`]).
    ///
    /// # Errors
    /// Returns an error if `bytes` is not a valid archived `Vec<Rule>`.
    pub fn from_rkyv_bytes_with(
        bytes: &[u8],
        synthesizer: Option<Arc<dyn Synthesizer>>,
    ) -> Result<Self, rkyv::rancor::Error> {
        Ok(Self::with_synthesizer(
            &rlt_ir::deserialize_rules(bytes)?,
            synthesizer,
        ))
    }

    /// Number of rules successfully compiled (the matchable subset, including regexp rules).
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.rules.len() + self.regexp_rules.len()
    }

    fn diagnostics(&self, text: &str, tokens: &[Token], level: Level) -> Vec<Diagnostic> {
        let mut out: Vec<(usize, Diagnostic)> = Vec::new();
        let lower: Vec<String> = tokens
            .iter()
            .map(|t| crate::fold_case(&t.text).collect())
            .collect();
        // Reused across every (start, rule) pair so its lists are not reallocated for each of the
        // thousands of rule attempts per token.
        let mut scratch = Scratch::default();
        // Per start position, each first-element test's outcome: 0 not run yet, 1 holds, 2 fails.
        let mut first_ok = vec![0u8; self.first_reps.len()];
        // A rule can only match a sentence that contains every word it requires, so it is tried
        // only at positions in such sentences: LT skips rules per sentence the same way
        // (`PatternRule.canBeIgnoredFor`), as it matches one sentence at a time. A match starting
        // in one sentence and needing a word of the next is one LT never makes.
        for sentence in sentence_ranges(tokens) {
            self.sentence_diagnostics(
                text,
                &tokens[sentence.clone()],
                &lower[sentence],
                level,
                &mut scratch,
                &mut first_ok,
                &mut out,
            );
        }
        for (at, sentence) in sentence_texts(text, tokens) {
            for rr in self.regexp_rules.iter().filter(|r| level.runs(r.picky)) {
                rr.diagnostics(sentence, at, &mut out);
            }
        }
        // LT runs its Java rules before the XML ones (order 0; XML rules count from 1).
        if let Some(cr) = &self.compound_rule {
            out.extend(
                cr.diagnostics(text, tokens, self.lexicon.as_ref())
                    .into_iter()
                    .map(|d| (0, d)),
            );
        }
        // LT runs one rule after another and then sorts the matches by start position only
        // (`Collections.sort` is stable), so of two matches starting together the earlier rule's
        // comes first; that decides which one `SameRuleGroupFilter` keeps. Identical (span, rule)
        // hits, produced at overlapping start positions, are reported once.
        out.sort_by_key(|(order, d)| (d.span.start, *order));
        // Of one rule's matches, one inside the match before it is dropped (`RuleWithMaxFilter`).
        let mut last_of_rule: HashMap<usize, Span> = HashMap::new();
        let mut seen = HashSet::new();
        out.into_iter()
            .filter(|(order, d)| match last_of_rule.get(order) {
                Some(last) if last.start <= d.span.start && last.end >= d.span.end => false,
                _ => {
                    last_of_rule.insert(*order, d.span);
                    true
                }
            })
            .map(|(_, d)| d)
            .filter(|d| seen.insert((d.span, d.code.clone())))
            .collect()
    }

    /// The rules to try at each token of a sentence of the case-folded words `lower`, leaving out
    /// those that `words` or `level` rule out.
    fn rules_to_try(&self, words: &TextWords, lower: &[String], level: Level) -> Vec<Vec<usize>> {
        let possible = |ri: &usize| {
            let rule = &self.rules[*ri];
            level.runs(rule.picky) && words.allows(&rule.pattern)
        };
        let mut general: Vec<usize> = words
            .positions
            .keys()
            .filter_map(|w| self.general_by_word.get(w.as_str()))
            .flatten()
            .chain(&self.general)
            .copied()
            .filter(possible)
            .collect();
        general.sort_unstable();
        general.dedup();
        let mut tried: Vec<Vec<usize>> = vec![Vec::new(); lower.len()];
        for ri in general {
            for start in words.starts(&self.rules[ri].pattern) {
                tried[start].push(ri);
            }
        }
        for (tried, word) in tried.iter_mut().zip(lower) {
            let literal = self.by_first_literal.get(word).into_iter().flatten();
            tried.extend(literal.copied().filter(possible));
        }
        tried
    }

    /// The pattern rules' matches in the sentence `tokens`, appended to `out`; `lower` are its
    /// words, case-folded.
    #[allow(
        clippy::too_many_arguments,
        reason = "one sentence of a check, with the buffers the sentences share"
    )]
    fn sentence_diagnostics(
        &self,
        text: &str,
        tokens: &[Token],
        lower: &[String],
        level: Level,
        scratch: &mut Scratch,
        first_ok: &mut [u8],
        out: &mut Vec<(usize, Diagnostic)>,
    ) {
        let words = TextWords::from_lower(lower);
        let synth = self.synthesizer.as_deref();
        let tried = self.rules_to_try(&words, lower, level);
        let sentence = Sentence {
            tokens,
            synth,
            // LT's grammar rules do not match immunized tokens.
            skip_immunized: true,
        };
        // Per rule, the tokens its antipatterns cover, worked out when first asked for.
        let mut covered: HashMap<usize, Vec<bool>> = HashMap::new();
        let (mut memos, mut no_memo): (HashMap<usize, Memo>, _) = (HashMap::new(), Memo::default());
        for (start, tried) in tried.into_iter().enumerate() {
            first_ok.fill(0);
            for ri in tried {
                let rule = &self.rules[ri];
                // A rule whose first element must match here cannot start where its test fails;
                // the test is run once per start for all rules that share it.
                if let Some(g) = self.first_group[ri] {
                    if first_ok[g] == 0 {
                        let rep = &self.rules[self.first_reps[g]].pattern.elements[0];
                        let ctx = RefCtx { first: None, synth };
                        first_ok[g] = if rep.matcher.matches(tokens, start, &ctx) {
                            1
                        } else {
                            2
                        };
                    }
                    if first_ok[g] == 2 {
                        continue;
                    }
                }
                let mut shielded = |token: usize| {
                    !rule.antipatterns.is_empty()
                        && covered
                            .entry(ri)
                            .or_insert_with(|| sentence.covered(&rule.antipatterns, &words))[token]
                };
                let memo = if Memo::helps(&rule.pattern) {
                    memos.entry(ri).or_default()
                } else {
                    &mut no_memo
                };
                let found = sentence.match_from(&rule.pattern, start, scratch, memo, &mut shielded);
                if let Some(end) = found {
                    let verdict = match &rule.filter {
                        None => Verdict::Keep(Vec::new()),
                        Some(f) => {
                            let (from, to) = marker_token_range(
                                rule.pattern.marker,
                                &scratch.captures,
                                start,
                                end,
                            );
                            f.evaluate(&Matched {
                                tokens,
                                lasts: last_tokens(&scratch.captures),
                                today: self.clock.as_ref().and_then(|c| c.today()),
                                lexicon: self.lexicon.as_ref(),
                                range: start..end,
                                marker_start: from,
                                underlined: text
                                    .get(tokens[from].span.start..tokens[to - 1].span.end)
                                    .unwrap_or_default(),
                            })
                        }
                    };
                    if matches!(verdict, Verdict::Reject) {
                        continue;
                    }
                    if let Some(d) = render(
                        rule,
                        text,
                        tokens,
                        start,
                        end,
                        &scratch.captures,
                        Vocabulary {
                            synthesizer: self.synthesizer.as_deref(),
                            lexicon: self.lexicon.as_deref(),
                        },
                        verdict,
                    ) {
                        out.push((rule.order, d));
                    }
                }
            }
        }
    }
}

impl GrammarChecker for IrMatcher {
    fn grammar_diagnostics_at(
        &self,
        text: &str,
        analysis: &Analysis,
        level: Level,
    ) -> Vec<Diagnostic> {
        self.diagnostics(text, &analysis.tokens, level)
    }
}

/// A compiled rule: pattern elements, the marker element-range, correction templates, and the
/// antipatterns that suppress it.
struct CompiledRule {
    id: String,
    /// [`rlt_ir::Rule::priority`].
    priority: i32,
    /// [`rlt_ir::Rule::picky`].
    picky: bool,
    /// [`rlt_ir::Rule::needs_suggestion`].
    needs_suggestion: bool,
    /// One more than the rule's index in the rule list: LT runs its rules in this order, after
    /// its Java rules (order 0).
    order: usize,
    message: String,
    pattern: Pattern,
    /// Indexed like the IR rule's suggestions; `None` where a template cannot render.
    suggestions: Vec<Option<CompiledSuggestion>>,
    /// No element matches a token one of these covers.
    antipatterns: Vec<Pattern>,
    /// Whether suggestions follow the matched text's case (see [`CaseAdjust`]).
    adjust_case: bool,
    /// The rule's `<filter>`, run on each match after the antipatterns.
    filter: Option<CompiledFilter>,
}

/// Where a sentence has which words, case-folded: decides which patterns can match in it, and from
/// which tokens.
struct TextWords {
    /// The tokens of every folded surface, and of its spelling with `s` where it has `ſ` (long s): a
    /// case-insensitive regex matches `ſ` where its word has `s`, which lower-casing does not give.
    positions: HashMap<String, Vec<usize>>,
    /// The number of tokens.
    len: usize,
}

impl TextWords {
    fn new(tokens: &[Token]) -> Self {
        let lower: Vec<String> = tokens
            .iter()
            .map(|t| crate::fold_case(&t.text).collect())
            .collect();
        Self::from_lower(&lower)
    }

    /// From token surfaces already case-folded ([`crate::fold_case`]).
    fn from_lower(lower: &[String]) -> Self {
        let mut positions: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, word) in lower.iter().enumerate() {
            if word.contains('ſ') {
                positions.entry(word.replace('ſ', "s")).or_default().push(i);
            }
            positions.entry(word.clone()).or_default().push(i);
        }
        Self {
            positions,
            len: lower.len(),
        }
    }

    /// Whether `pattern` can match: each clause of [`Pattern::required`] has a word among the
    /// tokens.
    fn allows(&self, pattern: &Pattern) -> bool {
        pattern
            .required
            .iter()
            .all(|clause| clause.iter().any(|w| self.positions.contains_key(w)))
    }

    /// The tokens a match of `pattern` can start at, in order.
    fn starts(&self, pattern: &Pattern) -> Vec<usize> {
        if !self.allows(pattern) {
            return Vec::new();
        }
        let Some((distance, words)) = &pattern.anchor else {
            return (0..self.len).collect();
        };
        let mut starts: Vec<usize> = words
            .iter()
            .filter_map(|w| self.positions.get(w))
            .flatten()
            .filter_map(|at| at.checked_sub(*distance))
            .collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    }
}

/// The token ranges of `tokens`' sentences: each starts at a zero-width token (the engine's
/// sentence-start sentinel, which opens every sentence) and runs to the next one. Without such
/// tokens the whole text is one range.
fn sentence_ranges(tokens: &[Token]) -> Vec<std::ops::Range<usize>> {
    let mut starts: Vec<usize> = tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| *i > 0 && t.text.is_empty() && t.span.start == t.span.end)
        .map(|(i, _)| i)
        .collect();
    starts.insert(0, 0);
    starts.push(tokens.len());
    starts.windows(2).map(|w| w[0]..w[1]).collect()
}

/// The most UTF-16 units a sentence may have for `<regexp>` rules to read it
/// (`RegexPatternRule.MAX_SENT_LENGTH`, v6.8).
const MAX_REGEXP_SENTENCE: usize = 2000;

/// The sentences `<regexp>` rules read, with their byte offsets in `text`: a sentence runs from its
/// first token (the engine's zero-width one) to the next sentence, white space included.
fn sentence_texts<'t>(text: &'t str, tokens: &[Token]) -> Vec<(usize, &'t str)> {
    let mut starts: Vec<usize> = sentence_ranges(tokens)
        .iter()
        .skip(1)
        .map(|r| tokens[r.start].span.start)
        .collect();
    starts.insert(0, 0);
    starts.push(text.len());
    starts
        .windows(2)
        .filter_map(|w| Some((w[0], text.get(w[0]..w[1])?)))
        .filter(|(_, sentence)| sentence.encode_utf16().count() <= MAX_REGEXP_SENTENCE)
        .collect()
}

/// A key equal for rules whose first element is the same token test, if that test decides whether
/// the rule can start at a position: the element is not optional, so a
/// match starting at `k` needs `tokens[k]` to pass it, and it holds no back-reference, so the
/// outcome depends on the token alone. The key is the IR construct the element was compiled from
/// (elements map one to one onto the pattern's `Token`/`RefToken`/`Or`/`And` constructs), which
/// includes its quantifiers and exceptions.
fn first_test_key(ir: &Rule, rule: &CompiledRule) -> Option<String> {
    let first = rule.pattern.elements.first()?;
    if first.optional || first.has_ref {
        return None;
    }
    let construct = ir.pattern.iter().find(|c| {
        matches!(
            c,
            Construct::Token(_) | Construct::RefToken(_) | Construct::Or(_) | Construct::And(_)
        )
    })?;
    match construct {
        Construct::RefToken(_) => None,
        c => Some(format!("{c:?}")),
    }
}

/// A correction template with any `regexp_replace` transforms pre-compiled.
struct CompiledSuggestion {
    parts: Vec<CompiledPart>,
    /// Drop it if a part renders a word the tagger does not know (`suppress_misspelled`).
    known_words_only: bool,
}

impl CompiledSuggestion {
    /// Whether the template is empty on purpose (`<suggestion></suggestion>`): it deletes the
    /// marked text.
    fn deletes(&self) -> bool {
        self.parts.is_empty()
    }
}

enum CompiledPart {
    Text(String),
    /// Copy the Nth matched token's surface (or `word`), apply the optional regex substitution, then
    /// `case`, which follows the surface.
    Token {
        no: usize,
        case: Case,
        regex: Option<(TextRegex, String)>,
        word: Option<String>,
    },
    /// The inflected forms of the Nth matched token (see [`CompiledSynth`]); every form is cased
    /// like the matched surface and yields its own suggestion.
    Synth {
        no: usize,
        case: Case,
        synth: CompiledSynth,
    },
    /// The tokens the Nth element skipped past (see [`SugPart::Skipped`]).
    Skipped {
        no: usize,
        following: bool,
    },
}

impl Pattern {
    /// What a sentence must contain for a pattern of `elements` to match in it, as clauses that each
    /// need one of their words: for every element that is not optional, the words its un-negated,
    /// non-`inflected` constraints accept ([`TokenMatcher::words`]; each constraint of an `<and>`,
    /// the union over an `<or>` whose alternatives all have words).
    fn required_words(elements: &[Elem]) -> Vec<Vec<String>> {
        let mut clauses: Vec<Vec<String>> = elements
            .iter()
            .filter(|e| !e.optional)
            .flat_map(|e| e.matcher.words())
            .collect();
        clauses.sort_unstable();
        clauses.dedup();
        clauses
    }

    /// The best clause of the elements that match a token at a fixed distance from the match's
    /// first, with that distance: LT's `anchorHint`.
    fn anchor(elements: &[Elem]) -> Option<(usize, Vec<String>)> {
        let fixed = elements.iter().take_while(|e| e.is_single()).count();
        elements
            .iter()
            .take(fixed + 1)
            .enumerate()
            .filter(|(_, e)| !e.optional)
            .flat_map(|(k, e)| e.matcher.words().into_iter().map(move |c| (k, c)))
            .min_by_key(|(_, clause)| rarity(clause))
    }

    /// The clause to index the rule by, so that it is tried in the fewest texts.
    fn index_clause(&self) -> Option<&[String]> {
        self.required
            .iter()
            .min_by_key(|c| rarity(c))
            .map(Vec::as_slice)
    }

    /// The first element's literal case-folded word, if it is an un-negated literal-text token —
    /// used to index the rule so it is only attempted where that word occurs.
    fn first_literal(&self) -> Option<String> {
        let Matcher::One(m) = &self.elements.first()?.matcher else {
            return None; // or/and groups are tried at every position
        };
        match (&m.text, m.negate, &m.postag) {
            (Some(TextMatch::Literal { value, .. }), false, None) if !m.inflected => {
                Some(crate::fold_case(value).collect())
            }
            _ => None,
        }
    }
}

/// Sorts clauses of words by how few tokens they are likely to be found on: the fewest words, then
/// the longest shortest word (long words tend to be rare).
fn rarity(clause: &[String]) -> (usize, std::cmp::Reverse<Option<usize>>) {
    let shortest = clause.iter().map(String::len).min();
    (clause.len(), std::cmp::Reverse(shortest))
}

/// One pattern element: a token matcher plus its `min`/`max`/`skip` quantifiers.
struct Elem {
    matcher: Matcher,
    /// `min="0"`.
    optional: bool,
    /// How many tokens in a row it takes at most; `None` for `max="-1"`.
    max: Option<usize>,
    /// How many tokens may be skipped before the next element; negative for any number.
    skip: isize,
    /// The matcher holds a back-reference, so its outcome depends on the first matched token.
    has_ref: bool,
    /// Its part in the `<unify>` it is in.
    unify: Option<unify::Role>,
}

impl Elem {
    /// The most tokens it can take and skip; `None` if there is no limit.
    fn reach(&self) -> Option<usize> {
        self.max?.checked_add(usize::try_from(self.skip).ok()?)
    }

    /// Whether it always takes exactly one token, right before the next element's.
    fn is_single(&self) -> bool {
        !self.optional && self.max == Some(1) && self.skip == 0
    }
}

/// How a single token position is matched.
enum Matcher {
    /// A single `<token>` constraint.
    One(TokenMatcher),
    /// `<or>`: the position matches if **any** alternative matches.
    Or(Vec<TokenMatcher>),
    /// `<and>`: the position matches if **all** constraints hold on the token.
    And(Vec<TokenMatcher>),
}

/// A single token constraint: text and/or POS, with `inflected`/`negate`/exceptions.
struct TokenMatcher {
    text: Option<TextMatch>,
    postag: Option<TagMatch>,
    inflected: bool,
    negate: bool,
    /// `negate_pos`: invert the POS test.
    negate_pos: bool,
    /// `spacebefore`: `Some(true)` requires whitespace before the token, `Some(false)` forbids it,
    /// `None` ignores it (the default). Checked against the gap between adjacent token spans.
    space_before: Option<bool>,
    exceptions: Vec<TokenMatcher>,
    /// The case-folded words the text test accepts, when it accepts only a known list: a literal,
    /// or a regex that is a plain alternation of words (see [`word_list`]). `None` otherwise, and
    /// for exceptions, which never make a word required.
    words: Option<Vec<String>>,
    /// Which token this matcher is checked against when it is an exception (`scope` attribute).
    scope: ExceptionScope,
    /// `chunk`/`chunk_re`; checked per position by [`Matcher::matches`], as LT does.
    chunk: Option<ChunkTest>,
}

/// A compiled `chunk` (exact) or `chunk_re` (a regex matching a whole chunk tag).
struct ChunkTest {
    test: TagTest,
    /// The attribute as written: later members of an `<and>` compare it as a literal.
    tag: String,
}

enum TextMatch {
    Literal {
        value: String,
        case_sensitive: bool,
    },
    Regex(TextRegex),
    /// The text of another matched token (`<match no>` in a token), known only while matching.
    BackRef(Box<CompiledBackRef>),
}

/// A token whose text is built from another matched token's (see [`BackRef`]).
struct CompiledBackRef {
    /// LT's token string with the `\N` placeholder still in it.
    template: String,
    /// The placeholder: `\` and the referenced offset.
    placeholder: String,
    /// The referenced token's offset from the first matched one.
    no: usize,
    /// `regexp="yes"`: the substituted string is a regex.
    regexp: bool,
    case_sensitive: bool,
    case: Case,
    transform: Option<(TextRegex, String)>,
    synth: Option<CompiledSynth>,
}

/// What a back-reference needs besides the token it is tested on: where the match began, and the
/// synthesizer for `postag`.
#[derive(Clone, Copy)]
struct RefCtx<'a> {
    /// Index of the first token the match has captured so far (LT `firstMatchToken`).
    first: Option<usize>,
    synth: Option<&'a dyn Synthesizer>,
}

impl RefCtx<'_> {
    /// For matchers that cannot hold a back-reference (exceptions, disambiguation).
    const NONE: RefCtx<'static> = RefCtx {
        first: None,
        synth: None,
    };
}

impl CompiledBackRef {
    /// The token's text for this match: LT's `PatternToken.doCompile` (v6.8) replaces the
    /// placeholder with `MatchState.toTokenString` of the token `first + no`; where that token does
    /// not exist (`PatternTokenMatcher.resolveReference`, `refPos < tokens.length`) the
    /// placeholder stays in the text and so matches nothing, but is not a wildcard.
    fn resolve(&self, tokens: &[Token], ctx: &RefCtx<'_>) -> String {
        let Some(token) = ctx
            .first
            .and_then(|first| tokens.get(first.checked_add(self.no)?))
        else {
            return self.template.clone();
        };
        let surface = token.text.as_str();
        // `MatchState.toFinalString(null)`: a `postag` replaces the text by the synthesized forms
        // (or the surface where there is no synthesizer); else `regexp_replace` runs on the surface.
        let forms: Vec<String> = match (&self.synth, ctx.synth) {
            (Some(_), None) => vec![apply_case(surface, self.case, surface)],
            (Some(synth), Some(sy)) => synth
                .forms(sy, token, false)
                .unwrap_or_default()
                .iter()
                .map(|f| apply_case(f, self.case, surface))
                .collect(),
            (None, _) => {
                let replaced = match &self.transform {
                    Some((re, rep)) => re.replace_all(surface, rep),
                    None => surface.to_owned(),
                };
                vec![apply_case(&replaced, self.case, surface)]
            }
        };
        // `PatternToken.normalizeTextPattern` trims the result.
        self.template
            .replace(&self.placeholder, &forms.join("|"))
            .trim()
            .to_owned()
    }

    /// Whether the token text `subject` matches the resolved `text`. An empty text sets no text
    /// test in LT (`PatternToken.setTextMatcher`), so the caller treats it like a missing one.
    fn accepts(&self, text: &str, subject: &str, negate: bool) -> bool {
        if self.regexp {
            let prefix = if self.case_sensitive { "" } else { "(?i)" };
            let translated = crate::java_regex::translate(text);
            // A surface that is not a valid regex makes LT throw; here the token matches nothing.
            crate::regex_cache::compile(&format!("{prefix}^(?:{translated})$"))
                .is_some_and(|re| re.is_match(subject) != negate)
        } else {
            eq(subject, text, self.case_sensitive) != negate
        }
    }
}

struct TagMatch {
    test: TagTest,
    /// The test accepts [`UNKNOWN_TAG`], and so a reading of a token that has no tag.
    unknown: bool,
}

enum TagTest {
    Literal(String),
    Regex(TextRegex),
}

impl TagTest {
    /// The test `tag` makes, as a literal or as a regex over whole tags; `None` if the regex does not
    /// compile.
    fn compile(tag: &str, regexp: bool) -> Option<Self> {
        Some(if regexp {
            Self::Regex(anchored_text(tag, false)?)
        } else {
            Self::Literal(tag.to_owned())
        })
    }

    fn matches(&self, tag: &str) -> bool {
        match self {
            Self::Literal(t) => t == tag,
            Self::Regex(re) => re.is_match(tag),
        }
    }
}

impl TagMatch {
    fn compile(postag: &str, regexp: bool) -> Option<Self> {
        let test = TagTest::compile(postag, regexp)?;
        Some(Self {
            unknown: test.matches(UNKNOWN_TAG),
            test,
        })
    }

    /// Whether this matcher accepts `reading` of a token that is `tagged` or not (LT
    /// `PatternToken.isPosTokenMatched`).
    fn matches(&self, reading: &Reading, tagged: bool) -> bool {
        self.unknown && !tagged || reading.tag.as_deref().is_some_and(|t| self.test.matches(t))
    }
}

/// Compile a rule, or `None` if it cannot be matched faithfully (unsupported construct, suggestions
/// none of which can be rendered, empty pattern, or an uncompilable main regex).
fn compile_rule(r: &Rule, synthesis: bool) -> Option<CompiledRule> {
    // A `<filter>` we implement runs on the match; any other one makes the rule unmatchable.
    let mut filter = None;
    for c in &r.pattern {
        if let Construct::Opaque { class, args } = c {
            filter = Some(CompiledFilter::compile(class, args)?);
        }
    }
    let suggestions = compile_suggestions(&r.suggestions, synthesis)?;
    let pattern = compile_pattern(&r.pattern)?;
    // Compile antipatterns; drop (rather than skip the rule for) any that cannot be matched —
    // a missing antipattern only costs precision, whereas dropping the rule costs recall.
    let antipatterns = r
        .antipatterns
        .iter()
        .filter_map(|ap| compile_pattern(ap))
        .collect();
    Some(CompiledRule {
        id: r.id.clone(),
        priority: r.priority,
        picky: r.picky,
        needs_suggestion: r.needs_suggestion,
        order: 0,
        message: r.message.clone(),
        pattern,
        suggestions,
        antipatterns,
        adjust_case: preserves_case(&r.suggestions),
        filter,
    })
}

/// Pre-compile a rule's suggestion templates (regex transforms included); empty for a rule that
/// has none, which reports its message alone. `None` if the rule has some and this matcher can
/// render none of them: LT would report fixes there, so the caller skips the rule.
///
/// The result keeps the IR's indices (`None` where a template cannot render), since a message names
/// its inline suggestions by index.
fn compile_suggestions(
    suggestions: &[IrSuggestion],
    synthesis: bool,
) -> Option<Vec<Option<CompiledSuggestion>>> {
    let compiled: Vec<Option<CompiledSuggestion>> = suggestions
        .iter()
        .map(|s| compile_suggestion(s, synthesis))
        .collect();
    let usable = compiled.is_empty() || compiled.iter().any(Option::is_some);
    usable.then_some(compiled)
}

/// Pre-compile a suggestion's parts (compiling any `regexp_replace`); `None` if a transform regex
/// or an unknown part makes it unrenderable.
/// `synthesis` says whether the matcher has a synthesizer for `<match postag=…>` parts.
fn compile_suggestion(s: &IrSuggestion, synthesis: bool) -> Option<CompiledSuggestion> {
    let mut parts = Vec::new();
    for p in &s.parts {
        match p {
            SugPart::Text(t) => parts.push(CompiledPart::Text(t.clone())),
            SugPart::Token {
                no,
                case,
                transform,
                word,
            } => {
                parts.push(compile_token_part(
                    *no,
                    *case,
                    transform.as_ref(),
                    word.as_deref(),
                )?);
            }
            SugPart::Synth {
                no,
                case,
                transform,
                postag,
                postag_regexp,
                postag_replace,
                lemma,
            } => {
                if synthesis {
                    parts.push(CompiledPart::Synth {
                        no: *no,
                        case: *case,
                        synth: CompiledSynth::new(
                            postag,
                            *postag_regexp,
                            postag_replace.as_deref(),
                            lemma.as_deref(),
                        )?,
                    });
                } else if postag_replace.is_some() {
                    // Without a synthesizer LT copies the matched token (`MatchState.toFinalString`,
                    // line 232); this matcher always dropped a suggestion that needed `postag_replace`.
                    return None;
                } else {
                    parts.push(compile_token_part(*no, *case, transform.as_ref(), None)?);
                }
            }
            SugPart::Skipped { no, following } => parts.push(CompiledPart::Skipped {
                no: *no,
                following: *following,
            }),
            _ => return None,
        }
    }
    Some(CompiledSuggestion {
        parts,
        known_words_only: s.suppress_misspelled,
    })
}

/// A copy of the Nth matched token's surface, or `word` in its place, with its `regexp_replace`
/// compiled.
fn compile_token_part(
    no: usize,
    case: Case,
    transform: Option<&(String, String)>,
    word: Option<&str>,
) -> Option<CompiledPart> {
    let regex = match transform {
        Some((m, r)) => {
            let re = crate::lookaround::compile(&crate::java_regex::translate(m))?;
            let rep = crate::java_regex::translate_replacement(r, re.group_count());
            Some((re, rep))
        }
        None => None,
    };
    Some(CompiledPart::Token {
        no,
        case,
        regex,
        word: word.map(str::to_owned),
    })
}

/// A compiled rule-level `<regexp>` rule, matched as a regex over the sentence text.
struct CompiledRegexpRule {
    id: String,
    /// [`rlt_ir::Rule::priority`].
    priority: i32,
    /// [`rlt_ir::Rule::picky`].
    picky: bool,
    /// One more than the rule's index in the rule list: LT runs its rules in this order, after
    /// its Java rules (order 0).
    order: usize,
    message: String,
    regex: TextRegex,
    /// `RegexAntiPatternFilter`: matches here that overlap a match of one of these are dropped.
    anti: Vec<TextRegex>,
    mark: Option<usize>,
    /// Indexed like the IR rule's suggestions; `None` where a template cannot render.
    suggestions: Vec<Option<CompiledSuggestion>>,
}

impl CompiledRegexpRule {
    /// Append a diagnostic for each regex match over `text`, the sentence at byte `at` of the
    /// checked text. Each is paired with the rule's [`CompiledRegexpRule::order`].
    fn diagnostics(&self, text: &str, at: usize, out: &mut Vec<(usize, Diagnostic)>) {
        // LT's filter drops a match that touches (even at one end) a match of an antipattern.
        let anti: Vec<(usize, usize)> = self
            .anti
            .iter()
            .flat_map(|re| re.all_captures(text))
            .filter_map(|g| g.span(0))
            .collect();
        for caps in self.regex.all_captures(text) {
            let Some((m_start, m_end)) = self
                .mark
                .and_then(|g| caps.span(g))
                .or_else(|| caps.span(0))
            else {
                continue;
            };
            let touches = |at: usize| anti.iter().any(|&(s, e)| s <= at && e >= at);
            if touches(m_end) || touches(m_start) {
                continue;
            }
            // `RegexPatternRule.doMatch`: a capital at the very start of the sentence is kept.
            let start_upper = caps.span(0).is_some_and(|(start, _)| start == 0)
                && text.starts_with(char::is_uppercase);
            let rendered: Vec<Vec<String>> = self
                .suggestions
                .iter()
                .map(|s| {
                    s.as_ref()
                        .and_then(|s| render_regexp_suggestion(s, &caps))
                        .map(|s| {
                            if start_upper {
                                crate::string_tools::uppercase_first_char(&s)
                            } else {
                                s
                            }
                        })
                        .into_iter()
                        .collect()
                })
                .collect();
            let suggestions =
                dedup_suggestions(rendered.iter().zip(&self.suggestions).map(|(r, t)| {
                    (
                        r.as_slice(),
                        t.as_ref().is_some_and(CompiledSuggestion::deletes),
                    )
                }));
            out.push((
                self.order,
                Diagnostic {
                    span: Span {
                        start: at + m_start,
                        end: at + m_end,
                    },
                    code: self.id.clone(),
                    message: render_message(&self.message, &rendered, |n| {
                        caps.get(n).map(str::to_owned)
                    }),
                    suggestions,
                    source: Source::Grammar,
                    priority: self.priority,
                },
            ));
        }
    }
}

/// Compile a rule whose pattern is a rule-level `<regexp>`; `None` if the regex does not compile or
/// no suggestion renders.
fn compile_regexp_rule(r: &Rule) -> Option<CompiledRegexpRule> {
    let (pattern, mark, case_sensitive) = r.pattern.iter().find_map(|c| match c {
        Construct::Regexp {
            pattern,
            mark,
            case_sensitive,
        } => Some((pattern, *mark, *case_sensitive)),
        _ => None,
    })?;
    let src = if case_sensitive {
        pattern.clone()
    } else {
        format!("(?i){pattern}")
    };
    let regex = crate::lookaround::compile(&crate::java_regex::translate(&src))?;
    let anti = regexp_anti_patterns(&r.pattern)?;
    // Capture groups carry no tags, so there is nothing to synthesize from.
    let suggestions = compile_suggestions(&r.suggestions, false)?;
    Some(CompiledRegexpRule {
        id: r.id.clone(),
        priority: r.priority,
        picky: r.picky,
        order: 0,
        message: r.message.clone(),
        regex,
        anti,
        mark,
        suggestions,
    })
}

/// The antipatterns of a regexp rule's `RegexAntiPatternFilter` (LT v6.8,
/// `RegexAntiPatternFilter.java`: `args="antipatterns:p1|p2"`, each a Java regex with no spaces),
/// empty for a rule without a filter; `None` for a filter this matcher does not implement or a
/// pattern it cannot compile, which makes the rule unmatchable.
fn regexp_anti_patterns(pattern: &[Construct]) -> Option<Vec<TextRegex>> {
    let mut anti = Vec::new();
    for c in pattern {
        let Construct::Opaque { class, args } = c else {
            continue;
        };
        if class != "org.languagetool.rules.patterns.RegexAntiPatternFilter" {
            return None;
        }
        let list = args.trim().strip_prefix("antipatterns:")?;
        for p in list.split('|') {
            anti.push(crate::lookaround::compile(&crate::java_regex::translate(
                p,
            ))?);
        }
    }
    Some(anti)
}

/// Render a suggestion against regex capture groups (`<match no="N">` / `\N` → group N).
fn render_regexp_suggestion(sug: &CompiledSuggestion, caps: &Groups<'_>) -> Option<String> {
    let mut out = String::new();
    for part in &sug.parts {
        match part {
            CompiledPart::Text(t) => out.push_str(t),
            CompiledPart::Token {
                no,
                case,
                regex,
                word,
            } => {
                // A group that took no part renders as "" (`RegexPatternRule`, v6.8 lines
                // 169-172); a number past the regex's groups has nothing to render.
                if *no >= caps.len() {
                    return None;
                }
                let surface = caps.get(*no).unwrap_or("");
                let copied = word.as_deref().unwrap_or(surface);
                let transformed = match regex {
                    Some((re, rep)) => re.replace_all(copied, rep),
                    None => copied.to_owned(),
                };
                out.push_str(&apply_case(&transformed, *case, surface));
            }
            // Never compiled for a rule matched over text (compiled without synthesis).
            CompiledPart::Synth { .. } => return None,
            // A regex match has no pattern elements, so nothing was skipped.
            CompiledPart::Skipped { .. } => {}
        }
    }
    Some(out)
}

/// Collect rendered suggestion strings into [`Suggestion`]s, dropping duplicates (order-preserving)
/// — the same templates can render to the same correction — and empties, except those of a
/// template that is empty on purpose: `<suggestion></suggestion>` offers to delete the marked text
/// (LT keeps it as a suggestion with no replacement text), whereas a template whose references
/// render nothing has no correction to offer.
fn dedup_suggestions<'a>(rendered: impl Iterator<Item = (&'a [String], bool)>) -> Vec<Suggestion> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (forms, deletes) in rendered {
        for rep in forms {
            if (rep.is_empty() && !deletes) || seen.contains(rep) {
                continue;
            }
            seen.push(rep.clone());
            out.push(Suggestion {
                replacement: rep.clone(),
            });
        }
    }
    out
}

/// Compile a rule's pattern or an antipattern; `None` if it is empty or holds an unsupported
/// construct or an uncompilable regex. A `<filter>` is the caller's to read.
fn compile_pattern(constructs: &[Construct]) -> Option<Pattern> {
    let mut elements: Vec<Elem> = Vec::new();
    let mut marker_start = None;
    let mut marker = None;
    let mut region = UnifyRegion::default();
    for c in constructs {
        match c {
            Construct::MarkerStart => marker_start = Some(elements.len()),
            Construct::MarkerEnd => marker = marker_start.map(|s| (s, elements.len())),
            Construct::UnifyStart { features, negate } => {
                region = UnifyRegion {
                    features: Some(Arc::new(unify::compile_features(features)?)),
                    negate: *negate,
                    neutral: false,
                };
            }
            Construct::UnifyEnd => {
                // LT decides the outcome at the pattern's last element so far
                // (`DisambiguationRuleHandler`, `UNIFY`).
                if let Some(role) = elements.last_mut().and_then(|e| e.unify.as_mut()) {
                    role.last = true;
                    role.negated = region.negate;
                }
                region = UnifyRegion::default();
            }
            Construct::UnifyIgnoreStart => region.neutral = true,
            Construct::UnifyIgnoreEnd => region.neutral = false,
            Construct::Token(_) | Construct::RefToken(_) | Construct::Or(_) | Construct::And(_) => {
                for _ in 0..repeats(c) {
                    elements.push(compile_construct(c, region.role())?);
                }
            }
            Construct::Opaque { .. } => {}
            _ => return None,
        }
    }
    (!elements.is_empty()).then(|| Pattern {
        required: Pattern::required_words(&elements),
        anchor: Pattern::anchor(&elements),
        plain: elements.iter().all(Elem::is_single),
        optional: elements.iter().filter(|e| e.optional).count(),
        unifies: elements.iter().any(|e| e.unify.is_some()),
        reach: elements.iter().map(Elem::reach).sum(),
        elements,
        marker,
    })
}

/// The token whose `min`/`max`/`skip` an element has. An `<and>`/`<or>` group is its first token
/// with the others attached (`XMLRuleHandler`, v6.8 lines 628-638, which rejects quantifiers on the
/// others).
fn quantified(c: &Construct) -> Option<&TokenPat> {
    match c {
        Construct::Token(t) => Some(t),
        Construct::RefToken(r) => Some(&r.token),
        Construct::Or(alts) | Construct::And(alts) => alts.first(),
        _ => None,
    }
}

/// The most times an element is repeated for its `min` (LT's largest is 20).
const MAX_REPEATS: i32 = 100;

/// How often `c` is in the pattern: LT adds a token with `min="3"` three times
/// (`XMLRuleHandler.finalizeTokens`, v6.8 lines 640-645).
fn repeats(c: &Construct) -> i32 {
    quantified(c)
        .and_then(|t| t.min)
        .map_or(1, |min| min.clamp(1, MAX_REPEATS))
}

/// Compile a single-position construct (`<token>`/`<or>`/`<and>`) into an [`Elem`]; `None` if a
/// regex fails to compile. Group elements (`<or>`/`<and>`) occupy exactly one token position.
fn compile_construct(c: &Construct, unify: Option<unify::Role>) -> Option<Elem> {
    let matcher = match c {
        Construct::Token(t) => Matcher::One(compile_token(t)?),
        Construct::RefToken(r) => Matcher::One(compile_ref_token(r)?),
        Construct::Or(alts) => Matcher::Or(alts.iter().map(compile_token).collect::<Option<_>>()?),
        Construct::And(alts) => {
            Matcher::And(alts.iter().map(compile_token).collect::<Option<_>>()?)
        }
        _ => return None,
    };
    let quant = quantified(c)?;
    let has_ref =
        matches!(&matcher, Matcher::One(m) if matches!(m.text, Some(TextMatch::BackRef(_))));
    Some(Elem {
        matcher,
        optional: quant.min == Some(0),
        max: match quant.max {
            Some(-1) => None,
            max => Some(max.and_then(|m| usize::try_from(m).ok()).unwrap_or(1)),
        },
        skip: quant
            .skip
            .and_then(|s| isize::try_from(s).ok())
            .unwrap_or(0),
        has_ref,
        unify,
    })
}

/// Compile a [`TokenPat`] into a single [`TokenMatcher`]; `None` if a regex does not compile.
fn compile_token(t: &TokenPat) -> Option<TokenMatcher> {
    let (text, postag) = compile_constraint(
        t.text.as_deref(),
        t.postag.as_deref(),
        t.regexp,
        t.postag_regexp,
        t.case_sensitive,
    )?;
    token_matcher(t, text, postag)
}

/// A [`TokenMatcher`] from `t`'s other attributes and its already compiled text and POS tests;
/// `None` if its `chunk_re` is not a valid regex.
fn token_matcher(
    t: &TokenPat,
    text: Option<TextMatch>,
    postag: Option<TagMatch>,
) -> Option<TokenMatcher> {
    let chunk = match t.chunk.as_deref() {
        Some(c) => Some(ChunkTest {
            test: TagTest::compile(&c.tag, c.regexp)?,
            tag: c.tag.clone(),
        }),
        None => None,
    };
    // Exceptions: drop any whose regex fails to compile rather than discard the whole rule.
    let exceptions = t.exceptions.iter().filter_map(compile_exception).collect();
    // Only a text test compiled from `t.text` itself: a back-reference's template is no word.
    let words = match &text {
        Some(TextMatch::Literal { .. } | TextMatch::Regex(_)) => t
            .text
            .as_deref()
            .and_then(|s| word_list(s, t.regexp, t.case_sensitive)),
        _ => None,
    };
    Some(TokenMatcher {
        text,
        postag,
        inflected: t.inflected,
        negate: t.negate,
        negate_pos: t.negate_pos,
        space_before: t.space_before,
        exceptions,
        words,
        scope: ExceptionScope::Current,
        chunk,
    })
}

/// The case-folded words a text test accepts, if it accepts only a fixed list of them: a literal,
/// or a regex that is an alternation of plain words (`a|an`, `(?:für|über)`), matched whole as
/// every token regex is.
///
/// A case-insensitive regex folds with Unicode's simple case folding, the literal and the token
/// with [`crate::fold_case`]; those agree on ASCII and Latin-1 letters except that the regex also
/// matches `ſ` for `s`, which the caller accounts for. Words with other letters are not listed for
/// a case-insensitive regex (`σ` would also match `ς`, which lower-cases to itself).
fn word_list(text: &str, regexp: bool, case_sensitive: bool) -> Option<Vec<String>> {
    if text.is_empty() {
        return None;
    }
    if !regexp {
        return Some(vec![crate::fold_case(text).collect()]);
    }
    let inner = text
        .strip_prefix("(?:")
        .or_else(|| text.strip_prefix('('))
        .and_then(|t| t.strip_suffix(')'))
        .unwrap_or(text);
    let plain = |c: char| {
        matches!(c, '\'' | '’' | '-')
            || c.is_ascii_alphanumeric()
            || (case_sensitive && c.is_alphanumeric())
            || (('\u{c0}'..='\u{ff}').contains(&c) && c != '×' && c != '÷')
    };
    let mut words: Vec<String> = inner
        .split('|')
        .map(|w| (!w.is_empty() && w.chars().all(plain)).then(|| crate::fold_case(w).collect()))
        .collect::<Option<_>>()?;
    words.sort_unstable();
    words.dedup();
    Some(words)
}

/// Compile a [`RefToken`]: its text is the back-reference, so only the POS test is compiled here.
fn compile_ref_token(r: &RefToken) -> Option<TokenMatcher> {
    let t = &r.token;
    let (_, postag) = compile_constraint(
        None,
        t.postag.as_deref(),
        t.regexp,
        t.postag_regexp,
        t.case_sensitive,
    )?;
    let text = TextMatch::BackRef(Box::new(compile_back_ref(t, &r.back_ref)?));
    token_matcher(t, Some(text), postag)
}

/// Compile a token's [`BackRef`]; `None` if one of its regexes does not compile.
fn compile_back_ref(t: &TokenPat, b: &BackRef) -> Option<CompiledBackRef> {
    let transform = match &b.transform {
        Some((m, r)) => {
            let re = crate::lookaround::compile(&crate::java_regex::translate(m))?;
            let rep = crate::java_regex::translate_replacement(r, re.group_count());
            Some((re, rep))
        }
        None => None,
    };
    let synth = match &b.synth {
        Some(s) => Some(CompiledSynth::new(
            &s.postag,
            s.postag_regexp,
            s.postag_replace.as_deref(),
            None,
        )?),
        None => None,
    };
    let template = t.text.clone().unwrap_or_default();
    Some(CompiledBackRef {
        placeholder: format!("\\{}", b.no),
        template,
        no: b.no,
        regexp: t.regexp,
        case_sensitive: t.case_sensitive,
        case: b.case,
        transform,
        synth,
    })
}

fn compile_exception(e: &ExceptionPat) -> Option<TokenMatcher> {
    let (text, postag) = compile_constraint(
        e.text.as_deref(),
        e.postag.as_deref(),
        e.regexp,
        e.postag_regexp,
        e.case_sensitive,
    )?;
    Some(TokenMatcher {
        text,
        postag,
        inflected: e.inflected,
        negate: e.negate,
        negate_pos: e.negate_pos,
        space_before: e.space_before,
        exceptions: Vec::new(),
        words: None,
        scope: e.scope,
        chunk: None,
    })
}

/// Compile the text + POS-tag constraints shared by tokens and exceptions. `text`/`postag` are
/// regexes when their respective `regexp` flag is set (the converter carries `postag_regexp`
/// explicitly, so the runtime never guesses). `None` if a regex fails to compile.
fn compile_constraint(
    text: Option<&str>,
    postag: Option<&str>,
    regexp: bool,
    postag_regexp: bool,
    case_sensitive: bool,
) -> Option<(Option<TextMatch>, Option<TagMatch>)> {
    let text = match text {
        Some(s) if regexp => Some(TextMatch::Regex(anchored_text(s, !case_sensitive)?)),
        Some(s) => Some(TextMatch::Literal {
            value: s.to_owned(),
            case_sensitive,
        }),
        None => None,
    };
    let postag = match postag {
        Some(p) => Some(TagMatch::compile(p, postag_regexp)?),
        None => None,
    };
    Some((text, postag))
}

/// Compile a whole-token-anchored regex (optionally case-insensitive). `None` on regex error.
/// A Java regex that must match a whole string (`String.matches`), case-sensitive.
pub(crate) fn anchored_regex(pattern: &str) -> Option<Arc<Regex>> {
    anchored(pattern, false)
}

fn anchored(pattern: &str, case_insensitive: bool) -> Option<Arc<Regex>> {
    let prefix = if case_insensitive { "(?i)" } else { "" };
    let pattern = crate::java_regex::translate(pattern);
    crate::regex_cache::compile(&format!("{prefix}^(?:{pattern})$"))
}

/// [`anchored`] for a token's text, which may use look-around (see [`crate::lookaround`]).
fn anchored_text(pattern: &str, case_insensitive: bool) -> Option<TextRegex> {
    let prefix = if case_insensitive { "(?i)" } else { "" };
    let pattern = crate::java_regex::translate(pattern);
    crate::lookaround::compile(&format!("{prefix}^(?:{pattern})$"))
}

/// Whether whitespace precedes `tokens[k]` — i.e. there is a gap between this token's start and the
/// previous token's end (the tokenizer drops only whitespace, so any gap is a space). The first token
/// is treated as preceded by whitespace (it follows the segment boundary).
fn has_space_before(tokens: &[Token], k: usize) -> bool {
    k == 0
        || tokens
            .get(k - 1)
            .is_none_or(|prev| tokens[k].span.start > prev.span.end)
}

impl Matcher {
    /// The words the token must have, case-folded, as clauses that each need one of them: those of
    /// its un-negated, non-`inflected` tests ([`TokenMatcher::words`]; each test of an `<and>`, the
    /// union over an `<or>` whose alternatives all have words).
    fn words(&self) -> Vec<Vec<String>> {
        let words = |m: &TokenMatcher| {
            if m.negate || m.inflected {
                None
            } else {
                m.words.clone()
            }
        };
        match self {
            Self::One(m) => words(m).into_iter().collect(),
            Self::And(ms) => ms.iter().filter_map(words).collect(),
            Self::Or(ms) => ms
                .iter()
                .map(words)
                .collect::<Option<Vec<_>>>()
                .map(|alternatives| {
                    let mut all: Vec<String> = alternatives.into_iter().flatten().collect();
                    all.sort_unstable();
                    all.dedup();
                    all
                })
                .into_iter()
                .collect(),
        }
    }

    /// Whether this position-matcher accepts `tokens[k]`: some reading passes each token's test and
    /// no exception hits. Of the tokens of an `<and>` after the first, LT reads the current-token
    /// exceptions but not the `scope="previous"` ones (`testAllReadings`, lines 230-244).
    fn matches(&self, tokens: &[Token], k: usize, ctx: &RefCtx<'_>) -> bool {
        match self {
            Matcher::One(m) => m.matches(tokens, k, ctx) && m.chunk_holds(&tokens[k]),
            Matcher::Or(ms) => {
                // LT makes one rule per alternative (`PatternRuleHandler.createRules`), so each has
                // its own chunk test.
                ms.iter()
                    .any(|m| m.matches(tokens, k, ctx) && m.chunk_holds(&tokens[k]))
            }
            Matcher::And(ms) => ms.split_first().is_some_and(|(main, others)| {
                main.matches(tokens, k, ctx)
                    && others.iter().all(|m| {
                        m.holds(tokens, k, tokens[k].readings(), ctx)
                            && !m.excepted(tokens, k)
                            && m.chunk_literal_holds(&tokens[k])
                    })
                    && main.chunk_holds(&tokens[k])
            }),
        }
    }

    /// Whether a `scope="next"` exception hits one of `readings`, which are `tokens[k]`'s. LT asks
    /// only the first token of an `<and>`.
    fn blocks_next(&self, tokens: &[Token], k: usize, readings: &[Reading]) -> bool {
        match self {
            Matcher::One(m) => m.blocks_next(tokens, k, readings),
            Matcher::Or(ms) => ms.iter().any(|m| m.blocks_next(tokens, k, readings)),
            Matcher::And(ms) => ms
                .first()
                .is_some_and(|m| m.blocks_next(tokens, k, readings)),
        }
    }
}

impl TokenMatcher {
    /// Whether this matcher accepts `tokens[k]`: some reading passes its test and no exception hits.
    /// `scope="next"` exceptions are applied by the match loop, see `blocks_next`.
    fn matches(&self, tokens: &[Token], k: usize, ctx: &RefCtx<'_>) -> bool {
        self.holds(tokens, k, tokens[k].readings(), ctx)
            && !self.excepted(tokens, k)
            && !(k > 0
                && self.exceptions.iter().any(|e| {
                    e.scope == ExceptionScope::Previous
                        && e.holds(tokens, k - 1, tokens[k - 1].readings(), &RefCtx::NONE)
                }))
    }

    /// Whether one of its exceptions hits `tokens[k]` itself.
    fn excepted(&self, tokens: &[Token], k: usize) -> bool {
        self.exceptions.iter().any(|e| {
            e.scope == ExceptionScope::Current
                && e.holds(tokens, k, tokens[k].readings(), &RefCtx::NONE)
        })
    }

    /// Whether one of `readings` of `tokens[k]` hits one of its `scope="next"` exceptions.
    fn blocks_next(&self, tokens: &[Token], k: usize, readings: &[Reading]) -> bool {
        self.exceptions
            .iter()
            .any(|e| e.scope == ExceptionScope::Next && e.holds(tokens, k, readings, &RefCtx::NONE))
    }

    /// Whether the test itself, with `spacebefore` but without exceptions, holds for one of
    /// `readings` of `tokens[k]`.
    fn holds(&self, tokens: &[Token], k: usize, readings: &[Reading], ctx: &RefCtx<'_>) -> bool {
        self.space_before
            .is_none_or(|want| has_space_before(tokens, k) == want)
            && self.constraint_on(&tokens[k], readings, tokens, ctx)
    }

    /// The indices of the readings of `tokens[k]` the test holds for.
    fn matching_readings(&self, tokens: &[Token], k: usize, ctx: &RefCtx<'_>) -> Vec<usize> {
        let readings = tokens[k].readings();
        (0..readings.len())
            .filter(|&r| self.holds(tokens, k, &readings[r..=r], ctx))
            .collect()
    }

    /// The chunk test of an element's first token (LT `AbstractPatternRulePerformer.testAllReadings`,
    /// v6.8 lines 246-254): $(\exists c \in \text{chunks}: \text{test}(c)) \oplus \text{negate}$.
    /// The first token of an `<and>` carries the group's test, and every alternative of an `<or>` its
    /// own. Holds when the token has no chunk information.
    fn chunk_holds(&self, token: &Token) -> bool {
        match (&self.chunk, &token.chunks) {
            (Some(c), Some(chunks)) => chunks.iter().any(|t| c.test.matches(t)) != self.negate,
            _ => true,
        }
    }

    /// The chunk test of a later `<and>` member (lines 256-262): its tag compared as written, even a
    /// `chunk_re` (`ChunkTag.equals` compares the strings), inverted by the member's `negate`.
    fn chunk_literal_holds(&self, token: &Token) -> bool {
        match (&self.chunk, &token.chunks) {
            (Some(c), Some(chunks)) => chunks.contains(&c.tag) != self.negate,
            _ => true,
        }
    }

    /// Whether one of `readings` of `token` passes both the text and the POS test. As in LT's
    /// `PatternToken.isMatched`, for each reading on its own,
    /// $(\text{text\_ok} \oplus \text{negate}) \land (\text{tag\_ok} \oplus \text{negate\_pos})$,
    /// and a negated token without text matches nothing.
    fn constraint_on(
        &self,
        token: &Token,
        readings: &[Reading],
        tokens: &[Token],
        ctx: &RefCtx<'_>,
    ) -> bool {
        // An empty text sets no text test in LT, also where a reference resolves to nothing.
        let resolved = match &self.text {
            Some(TextMatch::BackRef(b)) => Some(b.resolve(tokens, ctx)),
            _ => None,
        };
        let text_ok = |subject: &str| match &self.text {
            None => !self.negate,
            Some(TextMatch::BackRef(b)) => match resolved.as_deref() {
                None | Some("") => !self.negate,
                Some(text) => b.accepts(text, subject, self.negate),
            },
            Some(TextMatch::Regex(re)) => re.is_match(subject) != self.negate,
            Some(TextMatch::Literal {
                value,
                case_sensitive,
            }) => eq(subject, value, *case_sensitive) != self.negate,
        };
        // Without `postag` LT's POS test holds, so `negate_pos` alone matches nothing.
        let tagged = self.postag.is_some() && token.is_tagged();
        let tag_ok = |reading: &Reading| {
            self.postag
                .as_ref()
                .is_none_or(|p| p.matches(reading, tagged))
                != self.negate_pos
        };
        if self.inflected {
            // LT's `getTestToken`: the lemma, or the text for a reading without one.
            readings
                .iter()
                .any(|r| tag_ok(r) && text_ok(r.lemma.as_deref().unwrap_or(&token.text)))
        } else {
            text_ok(&token.text) && readings.iter().any(tag_ok)
        }
    }
}

/// String equality, optionally case-insensitive. LT compares literals with Java's
/// `equalsIgnoreCase` (`StringMatcher`, v6.8), which folds every letter, not only ASCII: "Über"
/// equals "über", and Cyrillic and Greek fold too.
fn eq(a: &str, b: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        crate::fold_case(a).eq(crate::fold_case(b))
    }
}

/// Build a diagnostic from a successful match, or `None` if the marker is empty or no suggestion
/// renders.
/// LT's `matchPreservesCase` (`PatternRuleMatcher`, v6.8): a rule whose first suggestion starts with
/// a token reference, while some reference converts case, keeps its suggestions' case as written.
/// LT checks the suggestions inside `<message>` and those after it separately; the IR keeps one
/// list, so this checks the first suggestion of that list.
fn preserves_case(suggestions: &[IrSuggestion]) -> bool {
    let starts_with_ref = suggestions
        .first()
        .is_some_and(|s| matches!(s.parts.first(), Some(SugPart::Token { .. })));
    let converts = suggestions
        .iter()
        .flat_map(|s| &s.parts)
        .any(|p| matches!(p, SugPart::Token { case, .. } if !matches!(case, Case::Keep)));
    !(starts_with_ref && converts)
}

/// LT's adjustment of a suggestion's case to the matched text (`PatternRuleMatcher.createRuleMatch`
/// and the `RuleMatch` constructor, v6.8): all upper-case when the matched words are, otherwise a
/// capital first letter when the first marked word has one (the word after the sentence start, if
/// the marker begins there).
struct CaseAdjust<'a> {
    all_upper: bool,
    start_upper: bool,
    /// The marked text: an all-upper-case suggestion equal to it is left as written.
    original: &'a str,
}

impl<'a> CaseAdjust<'a> {
    /// The adjustment for a match whose marker starts at token `first`, whose pattern ends before
    /// token `end`, and whose marked text is `original`.
    fn new(adjust: bool, tokens: &[Token], first: usize, end: usize, original: &'a str) -> Self {
        let words: Vec<&str> = tokens[first..end].iter().map(|t| t.text.as_str()).collect();
        let first_text = words.first().copied().unwrap_or_default();
        let all_upper = words.iter().all(|w| !w.chars().any(char::is_lowercase))
            && words.iter().any(|w| w.chars().any(char::is_alphabetic))
            && (first_text.replace('\'', "").chars().count() > 1 || end - first > 1);
        // The zero-width sentence-start token has no case of its own: LT looks at the next one.
        let lead = if first_text.is_empty() && first + 1 < tokens.len() {
            tokens[first + 1].text.as_str()
        } else {
            first_text
        };
        Self {
            all_upper: adjust && all_upper,
            start_upper: adjust && lead.chars().next().is_some_and(char::is_uppercase),
            original,
        }
    }

    fn apply(&self, suggestion: String) -> String {
        // A single mixed-case word (`iPhone`) keeps its case even in upper-case text.
        if self.all_upper
            && (!crate::string_tools::is_mixed_case(&suggestion) || suggestion.contains(' '))
        {
            let upper = suggestion.to_uppercase();
            if upper == self.original {
                suggestion
            } else {
                upper
            }
        } else if self.start_upper {
            crate::string_tools::uppercase_first_char(&suggestion)
        } else {
            suggestion
        }
    }
}

/// For a filter: the index of the last token each element matched, running over the elements (see
/// [`Matched::lasts`]).
fn last_tokens(captures: &[Capture]) -> Vec<Option<usize>> {
    let mut last = None;
    captures
        .iter()
        .map(|c| {
            if let Some((_, end)) = c {
                last = Some(end - 1);
            }
            last
        })
        .collect()
}

/// Replace each `(placeholder, value)` of a filter in `text`.
fn substitute(text: &str, subst: &[(&str, String)]) -> String {
    subst
        .iter()
        .fold(text.to_owned(), |t, (from, to)| t.replace(from, to))
}

#[allow(
    clippy::too_many_arguments,
    reason = "the match, its analysis and the filter's verdict all feed one diagnostic"
)]
fn render(
    rule: &CompiledRule,
    text: &str,
    tokens: &[Token],
    start: usize,
    end: usize,
    captures: &[Capture],
    vocab: Vocabulary<'_>,
    verdict: Verdict,
) -> Option<Diagnostic> {
    let (mtok_start, mtok_end) = marker_token_range(rule.pattern.marker, captures, start, end);
    let span = Span {
        start: tokens[mtok_start].span.start,
        end: tokens[mtok_end - 1].span.end,
    };

    let case = CaseAdjust::new(
        rule.adjust_case,
        tokens,
        mtok_start,
        end,
        text.get(span.start..span.end).unwrap_or_default(),
    );
    // A filter that keeps the match may fill placeholders (`{realYear}`) in its message and
    // suggestions; one that replaces it brings its own span, suggestions and maybe message.
    let subst: &[(&str, String)] = match &verdict {
        Verdict::Keep(subst) => subst,
        Verdict::Reject | Verdict::Rewrite(_) | Verdict::Replace(_) => &[],
    };
    let rendered: Vec<Vec<String>> = rule
        .suggestions
        .iter()
        .map(|s| {
            s.as_ref().map_or_else(Vec::new, |s| {
                render_suggestion(s, text, tokens, captures, vocab)
                    .into_iter()
                    .map(|r| case.apply(substitute(&r, subst)))
                    .collect()
            })
        })
        .collect();
    // LT tests this before it runs the filter (`PatternRuleMatcher.java:181-184`, v6.8).
    if rule.needs_suggestion && rendered.iter().all(Vec::is_empty) {
        return None;
    }
    let message = |subst: &[(&str, String)]| {
        substitute(
            &render_message(&rule.message, &rendered, |n| {
                captured_surface(n, text, tokens, captures)
            }),
            subst,
        )
    };
    if let Verdict::Replace(rep) = verdict {
        let suggestions = dedup_suggestions(std::iter::once((rep.suggestions.as_slice(), false)));
        return Some(Diagnostic {
            span: rep.span,
            code: rule.id.clone(),
            message: rep.message.unwrap_or_else(|| message(&rep.subst)),
            suggestions,
            source: Source::Grammar,
            priority: rule.priority,
        });
    }
    let suggestions = dedup_suggestions(rendered.iter().zip(&rule.suggestions).map(|(r, t)| {
        (
            r.as_slice(),
            t.as_ref().is_some_and(CompiledSuggestion::deletes),
        )
    }));
    let (span, suggestions) = match &verdict {
        Verdict::Rewrite(edit) => rewrite(edit, text, span, suggestions)?,
        _ => (span, suggestions),
    };
    Some(Diagnostic {
        span,
        code: rule.id.clone(),
        message: message(subst),
        suggestions,
        source: Source::Grammar,
        priority: rule.priority,
    })
}

/// Apply a filter's [`Rewrite`] to a rendered match; the message is not touched, as in LT. `None`
/// when the filter drops the match for having no suggestion left.
fn rewrite(
    edit: &Rewrite,
    text: &str,
    span: Span,
    suggestions: Vec<Suggestion>,
) -> Option<(Span, Vec<Suggestion>)> {
    let only = |replacement: String| vec![Suggestion { replacement }];
    Some(match edit {
        Rewrite::OrdinalSuffix => {
            let first = suggestions
                .first()
                .map(|s| crate::suggestion_filter::ordinal_suffix(&s.replacement));
            (span, first.map_or(suggestions, only))
        }
        Rewrite::Suggestion(replacement) => (span, only(replacement.clone())),
        Rewrite::Suggestions(all) => (
            span,
            all.iter()
                .map(|r| Suggestion {
                    replacement: r.clone(),
                })
                .collect(),
        ),
        Rewrite::SuppressMisspelled(filter) => (
            span,
            filter
                .apply(suggestions.into_iter().map(|s| s.replacement).collect())?
                .into_iter()
                .map(|replacement| Suggestion { replacement })
                .collect(),
        ),
        Rewrite::UnderlineSpaces { before, after } => (
            crate::suggestion_filter::underline_spaces(text, span, *before, *after),
            suggestions,
        ),
        Rewrite::InsertComma(filter) => {
            let rendered: Vec<String> = suggestions.into_iter().map(|s| s.replacement).collect();
            (
                span,
                filter
                    .apply(&rendered)
                    .into_iter()
                    .map(|replacement| Suggestion { replacement })
                    .collect(),
            )
        }
        Rewrite::FindSuggestions(found) => {
            let rendered = suggestions.into_iter().map(|s| s.replacement).collect();
            let original = text.get(span.start..span.end).unwrap_or_default();
            let out = crate::find_suggestions::finish(found, rendered, original)?;
            (
                span,
                out.into_iter()
                    .map(|replacement| Suggestion { replacement })
                    .collect(),
            )
        }
    })
}

/// The text of the token(s) captured by the `no`-th (1-based) pattern element, or `None` if that
/// element matched nothing: one token's own text, or the source span of several. Shared by suggestion
/// and message rendering.
fn captured_surface(
    no: usize,
    text: &str,
    tokens: &[Token],
    captures: &[Capture],
) -> Option<String> {
    let (ts, te) = captures
        .get(capture_index(no, captures)?)
        .copied()
        .flatten()?;
    // LT renders a reference from the token's text, which its tokenizer may have normalised (the
    // English one turns `’s` into `'s`), not from the source (MatchState.java:116-117 at v6.8).
    if te - ts == 1 {
        return Some(tokens[ts].text.clone());
    }
    text.get(tokens[ts].span.start..tokens[te - 1].span.end)
        .map(str::to_owned)
}

/// Render a rule message: each inline-suggestion marker (see [`rlt_ir::MESSAGE_SUGGESTION_START`])
/// becomes what that suggestion rendered, forms joined by ", " as LT lists several synthesized forms
/// (`PatternRuleMatcher.formatMultipleSynthesis`), or its `\N` fallback when it rendered nothing;
/// the remaining text has its `\N` references resolved. Rendered suggestions are not scanned again.
fn render_message(
    message: &str,
    rendered: &[Vec<String>],
    resolve: impl Fn(usize) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(start) = rest.find(rlt_ir::MESSAGE_SUGGESTION_START) {
        out.push_str(&render_message_refs(&rest[..start], &resolve));
        let body = &rest[start + rlt_ir::MESSAGE_SUGGESTION_START.len_utf8()..];
        let Some(end) = body.find(rlt_ir::MESSAGE_SUGGESTION_END) else {
            rest = body; // malformed: drop the stray marker, keep the text
            continue;
        };
        let (index, fallback) = body[..end]
            .split_once(rlt_ir::MESSAGE_SUGGESTION_FALLBACK)
            .unwrap_or(("", &body[..end]));
        match index.parse::<usize>().ok().and_then(|k| rendered.get(k)) {
            Some(forms) if !forms.is_empty() => out.push_str(&forms.join(", ")),
            _ => out.push_str(&render_message_refs(fallback, &resolve)),
        }
        rest = &body[end + rlt_ir::MESSAGE_SUGGESTION_END.len_utf8()..];
    }
    out.push_str(&render_message_refs(rest, &resolve));
    out
}

/// Substitute `\N` backreferences in a message with `resolve(N)` (the Nth matched token/group surface);
/// an unresolved ref is left literal. LT messages embed `<match>`/`<suggestion>` (lowered to `\N`), so
/// without this they render with the words missing or the raw `\1` showing.
fn render_message_refs(message: &str, resolve: &impl Fn(usize) -> Option<String>) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(bs) = rest.find('\\') {
        out.push_str(&rest[..bs]);
        let after = &rest[bs + 1..];
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        if let Some(v) = digits.parse::<usize>().ok().and_then(resolve) {
            out.push_str(&v);
        } else {
            out.push('\\');
            out.push_str(&digits);
        }
        rest = &after[digits.len()..];
    }
    out.push_str(rest);
    out
}

/// The tokens `[from, to)` a match of tokens `[start, end)` underlines: what the marked elements
/// captured, or the whole match without a `<marker>` or where no marked element matched.
fn marker_token_range(
    marker: Option<(usize, usize)>,
    captures: &[Capture],
    start: usize,
    end: usize,
) -> (usize, usize) {
    let covered = marker.and_then(|(first, last)| {
        let mut ranges = captures.get(first..last)?.iter().flatten();
        let (from, to) = ranges.next()?;
        Some((*from, ranges.next_back().map_or(*to, |c| c.1)))
    });
    covered.unwrap_or((start, end))
}

/// What rendering a suggestion looks words up in.
#[derive(Clone, Copy)]
struct Vocabulary<'a> {
    synthesizer: Option<&'a dyn Synthesizer>,
    lexicon: Option<&'a dyn Lexicon>,
}

impl Vocabulary<'_> {
    /// Whether the language's tagger has a reading for `form` (LT `MatchState.java:306-317`: a
    /// form it cannot tag is a mistake). Without a lexicon every form counts as known.
    fn knows(self, form: &str) -> bool {
        self.lexicon.is_none_or(|l| !l.word_tags(form).is_empty())
    }
}

/// Render one suggestion template against the captured tokens: one string per combination of the
/// forms its [`CompiledPart::Synth`] parts produce (the first such part varies slowest, as in LT's
/// `PatternRuleMatcher.formatMultipleSynthesis`), or none if a token reference is missing.
///
/// A reference to an optional element that matched nothing renders as nothing and takes one of the
/// spaces around it with it (LT `formatMatches`, lines 273-279, and `concatWithoutExtraSpace`).
fn render_suggestion(
    sug: &CompiledSuggestion,
    text: &str,
    tokens: &[Token],
    captures: &[Capture],
    vocab: Vocabulary<'_>,
) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut skip_leading_space = false;
    for (i, part) in sug.parts.iter().enumerate() {
        match part {
            CompiledPart::Text(t) => {
                let t = if std::mem::take(&mut skip_leading_space) {
                    t.strip_prefix(' ').unwrap_or(t)
                } else {
                    t
                };
                for o in &mut out {
                    o.push_str(t);
                }
            }
            CompiledPart::Token { no, .. } | CompiledPart::Synth { no, .. }
                if is_unmatched_optional(*no, captures) =>
            {
                // The element's own skipped tokens (`include_skipped`) render nothing either.
                let next = sug.parts[i + 1..]
                    .iter()
                    .find(|p| !matches!(p, CompiledPart::Skipped { no: n, .. } if n == no));
                skip_leading_space = drop_extra_space(&mut out, next);
            }
            CompiledPart::Token {
                no,
                case,
                regex,
                word,
            } => {
                let Some(surface) = captured_surface(*no, text, tokens, captures) else {
                    return Vec::new();
                };
                let copied = word.as_ref().unwrap_or(&surface);
                let transformed = match regex {
                    Some((re, rep)) => re.replace_all(copied, rep),
                    None => copied.clone(),
                };
                let copy = apply_case(&transformed, *case, &surface);
                if sug.known_words_only && !vocab.knows(&copy) {
                    return Vec::new();
                }
                for o in &mut out {
                    o.push_str(&copy);
                }
            }
            CompiledPart::Synth { no, case, synth } => {
                let (Some(synthesizer), Some(token)) =
                    (vocab.synthesizer, captured_token(*no, tokens, captures))
                else {
                    return Vec::new();
                };
                let Some(forms) = synth.forms(synthesizer, token, sug.known_words_only) else {
                    return Vec::new();
                };
                let forms: Vec<String> = forms
                    .iter()
                    .map(|f| apply_case(f, *case, &token.text))
                    .filter(|f| !sug.known_words_only || vocab.knows(f))
                    .collect();
                out = out
                    .iter()
                    .flat_map(|prefix| forms.iter().map(move |f| format!("{prefix}{f}")))
                    .collect();
            }
            CompiledPart::Skipped { no, following } => {
                let skipped = skipped_surface(*no, *following, text, tokens, captures);
                for o in &mut out {
                    o.push_str(&skipped);
                }
            }
        }
    }
    out
}

/// The tokens between the `no`-th element's match and the next element that matched, as LT's
/// `MatchState.setToken` joins them (`MatchState.java:92-103`, v6.8): each token's text, after a
/// space where whitespace precedes it, except before the first one when `following`. Empty when
/// the element matched nothing, skipped nothing, or no later element matched.
fn skipped_surface(
    no: usize,
    following: bool,
    text: &str,
    tokens: &[Token],
    captures: &[Capture],
) -> String {
    let Some(i) = capture_index(no, captures) else {
        return String::new();
    };
    let (Some((_, end)), Some((next, _))) = (
        captures[i],
        captures[i + 1..].iter().flatten().next().copied(),
    ) else {
        return String::new();
    };
    let mut out = String::new();
    for k in end..next {
        let gap = text
            .get(tokens[k - 1].span.end..tokens[k].span.start)
            .unwrap_or_default();
        if gap.chars().any(char::is_whitespace) && !(following && k == end) {
            out.push(' ');
        }
        out.push_str(&tokens[k].text);
    }
    out
}

/// Whether pattern element `no` (1-based) exists but matched no token (`min="0"`).
fn is_unmatched_optional(no: usize, captures: &[Capture]) -> bool {
    no.checked_sub(1)
        .and_then(|i| captures.get(i))
        .is_some_and(Option::is_none)
}

/// The capture slot a 1-based reference `no` reads. LT clamps a reference past the pattern's last
/// element to that element (`PatternRuleMatcher.formatMatches`, v6.8 line 284:
/// `l <= Math.min(j, positions.length - 1)`), for `\N` and `<match no>` alike.
fn capture_index(no: usize, captures: &[Capture]) -> Option<usize> {
    Some(no.checked_sub(1)?.min(captures.len().checked_sub(1)?))
}

/// LT's `concatWithoutExtraSpace` for a removed reference between `out` and the `next` part: a
/// space before it goes when what follows starts with whitespace or punctuation (or ends the
/// suggestion); at the start of the suggestion, a space after it goes instead. Returns whether the
/// next text part must drop its leading space.
fn drop_extra_space(out: &mut [String], next: Option<&CompiledPart>) -> bool {
    let next_text = match next {
        None => Some(""),
        Some(CompiledPart::Text(t)) => Some(t.as_str()),
        Some(_) => None,
    };
    let Some(right) = next_text else {
        return false;
    };
    let closes_gap =
        right.is_empty() || right.starts_with(|c: char| c.is_whitespace() || ",:;.!?".contains(c));
    let mut popped = false;
    if closes_gap {
        for o in out.iter_mut() {
            if o.ends_with(' ') {
                o.pop();
                popped = true;
            }
        }
    }
    // Only at the start of the suggestion, where there is no text to the left.
    !popped && out.iter().all(String::is_empty) && right.starts_with(' ')
}

/// The first token captured by the `no`-th (1-based) pattern element: the one LT's `MatchState`
/// formats (`setToken(tokens, index, next)`), or `None` if that element matched nothing.
fn captured_token<'t>(no: usize, tokens: &'t [Token], captures: &[Capture]) -> Option<&'t Token> {
    let (first, _) = captures
        .get(capture_index(no, captures)?)
        .copied()
        .flatten()?;
    tokens.get(first)
}

/// Apply a [`Case`] transform to a copied token surface.
/// Apply a `case_conversion` to `s`; `sample` is the matched token's surface, which `Preserve`
/// follows (LT's `CaseConversionHelper.convertCase`).
fn apply_case(s: &str, case: Case, sample: &str) -> String {
    match case {
        Case::Upper => s.to_uppercase(),
        Case::Lower => s.to_lowercase(),
        Case::StartUpper => crate::string_tools::uppercase_first_char(s),
        Case::StartLower => crate::string_tools::lowercase_first_char(s),
        Case::FirstUpper => crate::string_tools::uppercase_first_char(&s.to_lowercase()),
        Case::Preserve if sample.chars().next().is_some_and(char::is_uppercase) => {
            if sample.chars().any(char::is_lowercase) {
                crate::string_tools::uppercase_first_char(s)
            } else {
                s.to_uppercase()
            }
        }
        Case::Keep | Case::Preserve => s.to_owned(),
    }
}

/// Whether any token of `pattern` has a `chunk`/`chunk_re` constraint.
fn uses_chunks(pattern: &[Construct]) -> bool {
    pattern.iter().any(|c| match c {
        Construct::Token(t) => t.chunk.is_some(),
        Construct::RefToken(r) => r.token.chunk.is_some(),
        Construct::Or(ts) | Construct::And(ts) => ts.iter().any(|t| t.chunk.is_some()),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use rlt_ir::TokenPat;

    use super::*;
    use crate::SENT_START;
    use crate::clock::{Date, FixedClock};
    use crate::testing::{lit, token};

    fn suggest(parts: Vec<SugPart>) -> IrSuggestion {
        IrSuggestion {
            parts,
            suppress_misspelled: false,
        }
    }

    /// Build an analysis by splitting on spaces, with given per-token (tags, lemmas).
    fn analyze(text: &str, tagged: &[(&str, &[&str], &[&str])]) -> Analysis {
        let mut tokens = Vec::new();
        let mut pos = 0;
        for (i, raw) in text.split(' ').enumerate() {
            let start = pos;
            pos += raw.len() + 1; // +1 for the space
            let (_, tags, lemmas) = tagged[i];
            tokens.push(Token {
                span: Span {
                    start,
                    end: start + raw.len(),
                },
                ..token(raw, tags, lemmas)
            });
        }
        Analysis { tokens }
    }

    #[test]
    fn message_shows_what_its_inline_suggestion_renders() {
        use rlt_ir::{
            MESSAGE_SUGGESTION_END as END, MESSAGE_SUGGESTION_FALLBACK as SEP,
            MESSAGE_SUGGESTION_START as START,
        };
        let resolve = |n: usize| (n == 2).then(|| "schnelle".to_owned());
        let message = format!("Meinten Sie {START}0{SEP}\\2{END}? Oder {START}1{SEP}\\2{END}.");
        // Suggestion 0 rendered two forms; suggestion 1 rendered nothing, so its fallback shows.
        let rendered = [vec!["schnell".to_owned(), "schneller".to_owned()], vec![]];
        assert_eq!(
            render_message(&message, &rendered, resolve),
            "Meinten Sie schnell, schneller? Oder schnelle."
        );
    }

    #[test]
    fn render_message_refs_substitutes_known_and_keeps_unknown() {
        let resolve = |n: usize| (n == 1).then(|| "should".to_owned());
        assert_eq!(
            render_message_refs("Use \\1 have.", &resolve),
            "Use should have."
        );
        assert_eq!(render_message_refs("a \\2 b", &resolve), "a \\2 b"); // unresolved → literal
        assert_eq!(render_message_refs("plain text", &resolve), "plain text");
    }

    #[test]
    fn has_space_before_reflects_the_gap_between_token_spans() {
        let tok = |start: usize, end: usize| Token::new("", Span { start, end });
        // "pan. No": pan[0,3] .[3,4] No[5,7] — a space precedes "No".
        let spaced = [tok(0, 3), tok(3, 4), tok(5, 7)];
        // "pan.No":  pan[0,3] .[3,4] No[4,6] — "No" is adjacent to the period.
        let adjacent = [tok(0, 3), tok(3, 4), tok(4, 6)];
        assert!(
            has_space_before(&spaced, 0),
            "first token treated as preceded by the boundary"
        );
        assert!(!has_space_before(&spaced, 1), "'.' is adjacent to 'pan'");
        assert!(has_space_before(&spaced, 2), "'No' has a space before it");
        assert!(
            !has_space_before(&adjacent, 2),
            "'No' is adjacent to '.' — no space"
        );
    }

    /// `PatternRuleMatcher.testAllReadings` (LT v6.8, line 110).
    #[test]
    fn immunized_tokens_match_no_grammar_rule() {
        let matcher = IrMatcher::new(&[
            rule_of("GREY", vec![lit("Grey")]),
            rule_of("TEA", vec![lit("Tea")]),
        ]);
        let text = "Earl Grey Tea";
        let mut analysis = plain(text);
        let codes = |a: &Analysis| -> Vec<String> {
            matcher
                .grammar_diagnostics(text, a)
                .into_iter()
                .map(|d| d.code)
                .collect()
        };
        assert_eq!(codes(&analysis), ["GREY", "TEA"]);
        analysis.tokens[1].immunized = true;
        assert_eq!(codes(&analysis), ["TEA"]);
    }

    #[test]
    fn matches_should_of_and_renders_literal_suggestion() {
        // Rule: <marker>should of</marker> -> "should have"
        let rule = Rule {
            id: "MODAL_OF".to_owned(),
            pattern: vec![
                Construct::MarkerStart,
                lit("should"),
                lit("of"),
                Construct::MarkerEnd,
            ],
            antipatterns: vec![],
            message: "Did you mean “should have”?".to_owned(),
            suggestions: vec![suggest(vec![SugPart::Text("should have".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);

        let text = "It should of worked";
        let analysis = analyze(
            text,
            &[
                ("It", &["PRP"], &["it"]),
                ("should", &["MD"], &["should"]),
                ("of", &["IN"], &["of"]),
                ("worked", &["VBD"], &["work"]),
            ],
        );
        let diags = matcher.grammar_diagnostics(text, &analysis);

        assert_eq!(diags.len(), 1, "got {diags:?}");
        assert_eq!(diags[0].code, "MODAL_OF");
        assert_eq!(diags[0].suggestions[0].replacement, "should have");
        // Span covers exactly "should of".
        assert_eq!(&text[diags[0].span.start..diags[0].span.end], "should of");
    }

    #[test]
    fn inflected_and_match_reference_render() {
        // Rule: <marker><token inflected>be</token></marker> <token postag=DT/> -> match copy.
        let rule = Rule {
            id: "DEMO".to_owned(),
            pattern: vec![
                Construct::MarkerStart,
                Construct::Token(TokenPat {
                    text: Some("be".to_owned()),
                    inflected: true,
                    ..Default::default()
                }),
                Construct::MarkerEnd,
                Construct::Token(TokenPat {
                    postag: Some("DT".to_owned()),
                    ..Default::default()
                }),
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Token {
                no: 1,
                case: Case::StartUpper,
                transform: None,
                word: None,
            }])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);

        let text = "were the best";
        let analysis = analyze(
            text,
            &[
                ("were", &["VBD"], &["be"]),
                ("the", &["DT"], &["the"]),
                ("best", &["JJS"], &["best"]),
            ],
        );
        let diags = matcher.grammar_diagnostics(text, &analysis);
        assert_eq!(
            diags.len(),
            1,
            "inflected `were`→lemma `be` should match: {diags:?}"
        );
        // <match no=1> copies the first token surface ("were"), StartUpper → "Were".
        assert_eq!(diags[0].suggestions[0].replacement, "Were");
    }

    /// A synthesizer over a literal `(lemma, tag) -> forms` table.
    struct Forms(Vec<(&'static str, &'static str, &'static [&'static str])>);

    impl Synthesizer for Forms {
        fn synthesize(&self, lemma: &str, tag: &str) -> Vec<String> {
            self.synthesize_matching(
                lemma,
                &Regex::new(&format!("^{}$", regex::escape(tag))).unwrap(),
            )
        }

        fn synthesize_matching(&self, lemma: &str, tags: &Regex) -> Vec<String> {
            self.0
                .iter()
                .filter(|(l, t, _)| *l == lemma && tags.is_match(t))
                .flat_map(|(_, _, forms)| forms.iter().map(|f| (*f).to_owned()))
                .collect()
        }
    }

    fn synth_part(no: usize, postag: &str, replace: Option<&str>) -> SugPart {
        SugPart::Synth {
            no,
            case: Case::Keep,
            transform: None,
            postag: postag.to_owned(),
            postag_regexp: true,
            postag_replace: replace.map(str::to_owned),
            lemma: None,
        }
    }

    /// `<marker><token>schnelle</token> <token>Autos</token></marker>` suggesting `parts`.
    fn synth_rule(parts: Vec<SugPart>) -> Rule {
        Rule {
            id: "SYNTH".to_owned(),
            pattern: vec![
                Construct::MarkerStart,
                lit("schnelle"),
                lit("Autos"),
                Construct::MarkerEnd,
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(parts)],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        }
    }

    fn synth_analysis() -> (&'static str, Analysis) {
        let text = "schnelle Autos";
        let analysis = analyze(
            text,
            &[
                ("schnelle", &["ADJ:NOM:PLU:NEU:GRU:DEF"], &["schnell"]),
                ("Autos", &["SUB:NOM:PLU:NEU"], &["Auto"]),
            ],
        );
        (text, analysis)
    }

    fn german_forms() -> Arc<dyn Synthesizer> {
        Arc::new(Forms(vec![
            ("schnell", "ADJ:PRD:GRU", &["schnell"]),
            (
                "schnell",
                "ADJ:NOM:PLU:NEU:GRU:SOL",
                &["schnelle", "schnelle2"],
            ),
            ("Auto", "SUB:NOM:SIN:NEU", &["Auto", "Auto2"]),
        ]))
    }

    fn replacements(matcher: &IrMatcher, text: &str, analysis: &Analysis) -> Vec<String> {
        matcher
            .grammar_diagnostics(text, analysis)
            .into_iter()
            .flat_map(|d| d.suggestions.into_iter().map(|s| s.replacement))
            .collect()
    }

    #[test]
    fn a_synth_part_renders_every_form_as_its_own_suggestion() {
        let (text, analysis) = synth_analysis();
        let rule = synth_rule(vec![
            synth_part(1, "ADJ:NOM:(.*):GRU:DEF", Some("ADJ:NOM:$1:GRU:SOL")),
            SugPart::Text(" Autos".to_owned()),
        ]);
        let matcher = IrMatcher::with_synthesizer(&[rule], Some(german_forms()));
        assert_eq!(
            replacements(&matcher, text, &analysis),
            ["schnelle Autos", "schnelle2 Autos"]
        );
    }

    #[test]
    fn two_synth_parts_give_the_product_with_the_first_varying_slowest() {
        let (text, analysis) = synth_analysis();
        let rule = synth_rule(vec![
            synth_part(1, "ADJ:NOM:(.*):GRU:DEF", Some("ADJ:NOM:$1:GRU:SOL")),
            SugPart::Text("+".to_owned()),
            synth_part(2, "SUB:NOM:PLU:NEU", Some("SUB:NOM:SIN:NEU")),
        ]);
        let matcher = IrMatcher::with_synthesizer(&[rule], Some(german_forms()));
        assert_eq!(
            replacements(&matcher, text, &analysis),
            [
                "schnelle+Auto",
                "schnelle+Auto2",
                "schnelle2+Auto",
                "schnelle2+Auto2"
            ]
        );
    }

    #[test]
    fn synthesized_forms_follow_the_requested_case_of_the_matched_surface() {
        let (text, analysis) = synth_analysis();
        let mut part = synth_part(1, "ADJ:NOM:(.*):GRU:DEF", Some("ADJ:PRD:GRU"));
        if let SugPart::Synth { case, .. } = &mut part {
            *case = Case::StartUpper;
        }
        let matcher = IrMatcher::with_synthesizer(&[synth_rule(vec![part])], Some(german_forms()));
        assert_eq!(replacements(&matcher, text, &analysis), ["Schnell"]);
    }

    /// [`synth_rule`] with `suppress_misspelled="yes"` on its suggestion.
    fn suppressing_rule(parts: Vec<SugPart>) -> Rule {
        let mut rule = synth_rule(parts);
        rule.suggestions[0].suppress_misspelled = true;
        rule
    }

    #[test]
    fn suppress_misspelled_drops_a_suggestion_nothing_was_synthesized_for() {
        let (text, analysis) = synth_analysis();
        let parts = || {
            vec![
                synth_part(2, "ADJ:.*", None),
                SugPart::Text(" x".to_owned()),
            ]
        };
        let shown = IrMatcher::with_synthesizer(&[synth_rule(parts())], Some(german_forms()));
        assert_eq!(replacements(&shown, text, &analysis), ["(Autos) x"]);
        let dropped =
            IrMatcher::with_synthesizer(&[suppressing_rule(parts())], Some(german_forms()));
        assert_eq!(replacements(&dropped, text, &analysis), [] as [String; 0]);
    }

    /// A match left without a suggestion is reported without one, unless the rule's `<message>`
    /// has `suppress_misspelled` too (`PatternRuleMatcher.java:181-184`, v6.8).
    #[test]
    fn a_match_whose_suggestions_are_all_dropped_is_reported_without_one() {
        let (text, analysis) = synth_analysis();
        let parts = vec![synth_part(2, "ADJ:.*", None)];
        let mut rule = suppressing_rule(parts);
        let found = |rule: &Rule| {
            IrMatcher::with_synthesizer(std::slice::from_ref(rule), Some(german_forms()))
                .grammar_diagnostics(text, &analysis)
        };
        let reported = found(&rule);
        assert_eq!(reported.len(), 1);
        assert_eq!(reported[0].suggestions, []);
        rule.needs_suggestion = true;
        assert_eq!(found(&rule), []);
    }

    #[test]
    fn a_rule_without_suggestions_reports_its_message() {
        let mut rule = rule_of("NOTE", vec![lit("foo"), lit("bar")]);
        rule.suggestions.clear();
        rule.message = "\\1 needs no \\2.".to_owned();
        let regexp = Rule {
            id: "REGEXP_NOTE".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: "ba[rz]".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            ..rule.clone()
        };
        let text = "foo bar";
        let found = IrMatcher::new(&[rule, regexp]).grammar_diagnostics(text, &plain(text));
        let shown: Vec<_> = found
            .iter()
            .map(|d| (d.code.as_str(), &text[d.span.start..d.span.end]))
            .collect();
        assert_eq!(shown, [("NOTE", "foo bar"), ("REGEXP_NOTE", "bar")]);
        assert_eq!(found[0].message, "foo needs no bar.");
        assert!(found.iter().all(|d| d.suggestions.is_empty()));
    }

    /// A rule with suggestions this matcher cannot render is skipped, not reported without them.
    #[test]
    fn a_rule_whose_suggestions_cannot_be_rendered_is_skipped() {
        let mut rule = rule_of("X", vec![lit("foo")]);
        rule.suggestions = vec![suggest(vec![synth_part(1, "X", Some("Y"))])];
        assert_eq!(IrMatcher::new(&[rule]).rule_count(), 0);
    }

    #[test]
    fn picky_rules_run_only_at_the_picky_level() {
        let plain_rule = rule_of("PLAIN", vec![lit("foo")]);
        let mut picky = rule_of("PICKY", vec![lit("bar")]);
        picky.picky = true;
        let regexp = Rule {
            id: "PICKY_REGEXP".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: "baz".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            ..picky.clone()
        };
        // No literal word to index it by, as in LT's EN_QUOTES.
        let unindexed = Rule {
            id: "PICKY_UNINDEXED".to_owned(),
            pattern: vec![re_token("qu.")],
            ..picky.clone()
        };
        let text = "foo bar baz qux";
        let matcher = IrMatcher::new(&[plain_rule, picky, regexp, unindexed]);
        let codes = |level| -> Vec<String> {
            matcher
                .grammar_diagnostics_at(text, &plain(text), level)
                .into_iter()
                .map(|d| d.code)
                .collect()
        };
        assert_eq!(codes(Level::Default), ["PLAIN"]);
        assert_eq!(
            codes(Level::Picky),
            ["PLAIN", "PICKY", "PICKY_REGEXP", "PICKY_UNINDEXED"]
        );
    }

    /// A lexicon whose tagger knows only these words.
    struct Tagged(&'static [&'static str]);

    impl Lexicon for Tagged {
        fn word_tags(&self, word: &str) -> Vec<String> {
            let tag = self.0.contains(&word).then(|| "X".to_owned());
            tag.into_iter().collect()
        }

        fn similar_words(&self, _word: &str) -> Option<Vec<String>> {
            None
        }
    }

    #[test]
    fn suppress_misspelled_drops_forms_the_tagger_does_not_know() {
        let (text, analysis) = synth_analysis();
        let forms = || {
            vec![synth_part(
                1,
                "ADJ:NOM:(.*):GRU:DEF",
                Some("ADJ:NOM:$1:GRU:SOL"),
            )]
        };
        // A plain `<match>` with `regexp_replace` is checked the same way.
        let replaced = || {
            vec![SugPart::Token {
                no: 1,
                case: Case::Keep,
                transform: Some(("lle$".to_owned(), "l".to_owned())),
                word: None,
            }]
        };
        let run = |rule: Rule| {
            let matcher = IrMatcher::with_synthesizer(&[rule], Some(german_forms()))
                .with_lexicon(Arc::new(Tagged(&["schnelle"])));
            replacements(&matcher, text, &analysis)
        };
        assert_eq!(run(suppressing_rule(forms())), ["schnelle"]);
        assert_eq!(run(synth_rule(forms())), ["schnelle", "schnelle2"]);
        assert_eq!(run(suppressing_rule(replaced())), [] as [String; 0]);
        assert_eq!(run(synth_rule(replaced())), ["schnel"]);
    }

    #[test]
    fn without_a_synthesizer_the_matcher_behaves_as_before() {
        let (text, analysis) = synth_analysis();
        // `postag_replace` needs forms: the suggestion (and so this rule) was never rendered.
        let replaced = synth_rule(vec![synth_part(1, "ADJ:(.*)", Some("ADJ:PRD:GRU"))]);
        assert_eq!(IrMatcher::new(&[replaced]).rule_count(), 0);
        // A plain `postag` copied the matched surface, with its `regexp_replace`.
        let mut copy = synth_part(1, "ADJ:.*", None);
        if let SugPart::Synth { transform, .. } = &mut copy {
            *transform = Some(("e$".to_owned(), "em".to_owned()));
        }
        let matcher = IrMatcher::new(&[synth_rule(vec![copy])]);
        assert_eq!(replacements(&matcher, text, &analysis), ["schnellem"]);
    }

    /// `a [b]? c` suggesting `parts`, run over `a c` and `a b c`.
    fn optional_middle(parts: Vec<SugPart>) -> (Vec<String>, Vec<String>) {
        let optional = Construct::Token(TokenPat {
            text: Some("b".to_owned()),
            min: Some(0),
            ..Default::default()
        });
        let rule = Rule {
            id: "OPT".to_owned(),
            pattern: vec![lit("a"), optional, lit("c")],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(parts)],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let run = |text: &str, words: &[&str]| {
            let tagged: Vec<(&str, &[&str], &[&str])> =
                words.iter().map(|w| (*w, &[][..], &[][..])).collect();
            replacements(&matcher, text, &analyze(text, &tagged))
        };
        (run("a c", &["a", "c"]), run("a b c", &["a", "b", "c"]))
    }

    fn copy(no: usize) -> SugPart {
        SugPart::Token {
            no,
            case: Case::Keep,
            transform: None,
            word: None,
        }
    }

    fn text(t: &str) -> SugPart {
        SugPart::Text(t.to_owned())
    }

    #[test]
    fn a_reference_renders_the_token_text_not_the_source() {
        // APOSTROPHE_IN_DATES[1]: LT's English tokenizer turns `’s` into `'s`, and `<match no="2"
        // regexp_match="'" regexp_replace=""/>` works on that text (MatchState.java:116-117 at v6.8).
        let matcher = IrMatcher::new(&[rlt_ir::Rule {
            suggestions: vec![suggest(vec![
                copy(1),
                SugPart::Token {
                    no: 2,
                    case: Case::Keep,
                    transform: Some(("'".to_owned(), String::new())),
                    word: None,
                },
            ])],
            ..rule_of("DATES", vec![lit("1990"), lit("'s")])
        }]);
        let text = "1990 ’s";
        let mut analysis = analyze(text, &[("1990", &[], &[]), ("’s", &[], &[])]);
        analysis.tokens[1].text = "'s".to_owned();
        assert_eq!(replacements(&matcher, text, &analysis), ["1990s"]);
    }

    #[test]
    fn a_reference_to_a_skipped_optional_token_takes_one_space_with_it() {
        // `\1 \2 \3`: the gap closes in the middle.
        let (without, with) =
            optional_middle(vec![copy(1), text(" "), copy(2), text(" "), copy(3)]);
        assert_eq!(
            (without, with),
            (
                ["a c"].map(String::from).to_vec(),
                ["a b c"].map(String::from).to_vec()
            )
        );
        // `\1 \2`: the trailing space goes, since nothing follows.
        let (without, _) = optional_middle(vec![copy(1), text(" "), copy(2)]);
        assert_eq!(without, ["a"]);
        // `\2 \3`: at the start, the space after it goes.
        let (without, _) = optional_middle(vec![copy(2), text(" "), copy(3)]);
        assert_eq!(without, ["c"]);
        // Punctuation after it also closes the gap: `\1 \2, \3`.
        let (without, _) = optional_middle(vec![copy(1), text(" "), copy(2), text(", "), copy(3)]);
        assert_eq!(without, ["a, c"]);
    }

    #[test]
    fn next_scope_exception_blocks_skip_over_comma() {
        // `a` (skip=-1, exception scope=next ",") … `b`: a skip may not pass over a comma.
        let rule = Rule {
            id: "SCOPE_NEXT".to_owned(),
            pattern: vec![
                Construct::Token(TokenPat {
                    text: Some("a".to_owned()),
                    skip: Some(-1),
                    exceptions: vec![rlt_ir::ExceptionPat {
                        text: Some(",".to_owned()),
                        scope: rlt_ir::ExceptionScope::Next,
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Construct::Token(TokenPat {
                    text: Some("b".to_owned()),
                    ..Default::default()
                }),
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let plain = analyze(
            "a x b",
            &[("a", &[], &[]), ("x", &[], &[]), ("b", &[], &[])],
        );
        assert_eq!(matcher.grammar_diagnostics("a x b", &plain).len(), 1);
        let comma = analyze(
            "a x , b",
            &[
                ("a", &[], &[]),
                ("x", &[], &[]),
                (",", &[], &[]),
                ("b", &[], &[]),
            ],
        );
        assert_eq!(
            matcher.grammar_diagnostics("a x , b", &comma),
            [] as [Diagnostic; 0]
        );
    }

    fn tok_next_exc(text: &str, skip: Option<i32>, exc: &str) -> Construct {
        Construct::Token(TokenPat {
            text: Some(text.to_owned()),
            skip,
            exceptions: vec![rlt_ir::ExceptionPat {
                text: Some(exc.to_owned()),
                scope: rlt_ir::ExceptionScope::Next,
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    fn rule_of(id: &str, pattern: Vec<Construct>) -> Rule {
        Rule {
            id: id.to_owned(),
            pattern,
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        }
    }

    fn plain(text: &str) -> Analysis {
        let words: Vec<(&str, &[&str], &[&str])> =
            text.split(' ').map(|w| (w, &[][..], &[][..])).collect();
        analyze(text, &words)
    }

    #[test]
    fn next_scope_exception_on_last_element_checks_following_token() {
        // LT checks a last element's `scope="next"` exception against the token after the match:
        // `a` not followed by `b`.
        let matcher = IrMatcher::new(&[rule_of("LAST_NEXT", vec![tok_next_exc("a", None, "b")])]);
        assert_eq!(matcher.grammar_diagnostics("a c", &plain("a c")).len(), 1);
        assert_eq!(matcher.grammar_diagnostics("c a", &plain("c a")).len(), 1);
        assert_eq!(
            matcher.grammar_diagnostics("a b", &plain("a b")),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn next_scope_exception_after_skip_element_is_not_checked() {
        // LT only tests an element's own `scope="next"` exception when the element before it has
        // no `skip` (`prevSkipNext == 0` in `testAllReadings`); after a skipping element it is inert.
        let matcher = IrMatcher::new(&[rule_of(
            "QUIRK",
            vec![
                Construct::Token(TokenPat {
                    text: Some("a".to_owned()),
                    skip: Some(-1),
                    ..Default::default()
                }),
                tok_next_exc("b", None, "c"),
                lit("c"),
            ],
        )]);
        let text = "a b c";
        assert_eq!(matcher.grammar_diagnostics(text, &plain(text)).len(), 1);
        // The same element after a non-skipping predecessor is checked, and blocks the match.
        let checked = IrMatcher::new(&[rule_of(
            "CHECKED",
            vec![lit("a"), tok_next_exc("b", None, "c"), lit("c")],
        )]);
        assert_eq!(
            checked.grammar_diagnostics(text, &plain(text)),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn next_scope_exception_without_skip_sees_only_the_first_reading() {
        // VERB_APOSTROPHE_S[4]: `'s` with `<exception scope="next" postag="VBN"/>` before "used"
        // (JJ, VBD, VBN). LT tests the next token's first reading only when there is no skip
        // (AbstractPatternRulePerformer.java:186-189 at v6.8), so the exception does not fire.
        let exc_vbn = |skip| {
            Construct::Token(TokenPat {
                text: Some("'s".to_owned()),
                skip,
                exceptions: vec![rlt_ir::ExceptionPat {
                    postag: Some("VBN".to_owned()),
                    scope: rlt_ir::ExceptionScope::Next,
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let text = "get 's used";
        let words: [(&str, &[&str], &[&str]); 3] = [
            ("get", &["VB"], &["get"]),
            ("'s", &["POS"], &["'s"]),
            ("used", &["JJ", "VBD", "VBN"], &["used", "use"]),
        ];
        let analysis = analyze(text, &words);
        let rule = IrMatcher::new(&[rule_of("FIRST", vec![lit("get"), exc_vbn(None)])]);
        assert_eq!(rule.grammar_diagnostics(text, &analysis).len(), 1);
        // A first reading that is VBN does block it.
        let vbn_first: [(&str, &[&str], &[&str]); 3] = [
            words[0],
            words[1],
            ("used", &["VBN", "JJ"], &["use", "used"]),
        ];
        assert_eq!(
            rule.grammar_diagnostics(text, &analyze(text, &vbn_first)),
            [] as [Diagnostic; 0]
        );
        // After a skip LT tests every reading of the token reached, so any VBN reading blocks.
        let skipping =
            IrMatcher::new(&[rule_of("ALL", vec![lit("get"), exc_vbn(Some(1)), lit("x")])]);
        let skip_text = "get 's used x";
        let skip_words: [(&str, &[&str], &[&str]); 4] =
            [words[0], words[1], words[2], ("x", &[], &[])];
        assert_eq!(
            skipping.grammar_diagnostics(skip_text, &analyze(skip_text, &skip_words)),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn inflected_regex_matches_lemma_and_falls_back_to_surface() {
        let matcher = IrMatcher::new(&[rule_of(
            "INFL_RE",
            vec![Construct::Token(TokenPat {
                text: Some("be|have".to_owned()),
                regexp: true,
                inflected: true,
                ..Default::default()
            })],
        )]);
        let lemma = analyze("was", &[("was", &["VBD"], &["be"])]);
        assert_eq!(matcher.grammar_diagnostics("was", &lemma).len(), 1);
        let surface_only = analyze("have", &[("have", &[], &[])]);
        assert_eq!(matcher.grammar_diagnostics("have", &surface_only).len(), 1);
        let other_lemma = analyze("have", &[("have", &["NN"], &["haves"])]);
        assert_eq!(
            matcher.grammar_diagnostics("have", &other_lemma),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn negate_inverts_only_the_text_test() {
        // LT: `<token negate="yes" postag="NN">run</token>` is a noun other than "run".
        let matcher = IrMatcher::new(&[rule_of(
            "NEG",
            vec![Construct::Token(TokenPat {
                text: Some("run".to_owned()),
                postag: Some("NN".to_owned()),
                negate: true,
                ..Default::default()
            })],
        )]);
        let noun = analyze("walk", &[("walk", &["NN"], &[])]);
        assert_eq!(matcher.grammar_diagnostics("walk", &noun).len(), 1);
        let verb = analyze("walk", &[("walk", &["VB"], &[])]);
        assert_eq!(
            matcher.grammar_diagnostics("walk", &verb),
            [] as [Diagnostic; 0]
        );
        let run = analyze("run", &[("run", &["NN"], &[])]);
        assert_eq!(
            matcher.grammar_diagnostics("run", &run),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn negate_pos_inverts_the_pos_test() {
        // `<token postag="VB.*" postag_regexp="yes" negate_pos="yes"/>`: a token with a non-verb reading,
        // and an exception that disqualifies non-nouns.
        let matcher = IrMatcher::new(&[rule_of(
            "NEG_POS",
            vec![Construct::Token(TokenPat {
                postag: Some("VB.*".to_owned()),
                postag_regexp: true,
                negate_pos: true,
                exceptions: vec![rlt_ir::ExceptionPat {
                    postag: Some("NN".to_owned()),
                    negate_pos: true,
                    ..Default::default()
                }],
                ..Default::default()
            })],
        )]);
        let noun = analyze("dog", &[("dog", &["NN"], &[])]);
        assert_eq!(matcher.grammar_diagnostics("dog", &noun).len(), 1);
        let verb = analyze("go", &[("go", &["VB"], &[])]);
        assert_eq!(
            matcher.grammar_diagnostics("go", &verb),
            [] as [Diagnostic; 0]
        );
        let adj = analyze("red", &[("red", &["JJ"], &[])]);
        assert_eq!(
            matcher.grammar_diagnostics("red", &adj),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn exception_spacebefore_constrains_the_tested_token() {
        // `-` unless it is glued to the previous token: `<exception spacebefore="no">-</exception>`.
        let matcher = IrMatcher::new(&[rule_of(
            "DASH",
            vec![Construct::Token(TokenPat {
                text: Some("-".to_owned()),
                exceptions: vec![rlt_ir::ExceptionPat {
                    text: Some("-".to_owned()),
                    space_before: Some(false),
                    ..Default::default()
                }],
                ..Default::default()
            })],
        )]);
        let spaced = plain("a - b");
        assert_eq!(matcher.grammar_diagnostics("a - b", &spaced).len(), 1);
        let glued = Analysis {
            tokens: vec![
                Token {
                    text: "a".to_owned(),
                    span: Span { start: 0, end: 1 },
                    ..Default::default()
                },
                Token {
                    text: "-".to_owned(),
                    span: Span { start: 1, end: 2 },
                    ..Default::default()
                },
            ],
        };
        assert_eq!(
            matcher.grammar_diagnostics("a-", &glued),
            [] as [Diagnostic; 0]
        );
    }

    #[test]
    fn case_conversions_follow_lt() {
        assert_eq!(apply_case("Haus", Case::StartLower, "Haus"), "haus");
        assert_eq!(apply_case("hAUS", Case::FirstUpper, "x"), "Haus");
        assert_eq!(apply_case("haus", Case::Preserve, "Baum"), "Haus");
        assert_eq!(apply_case("haus", Case::Preserve, "BAUM"), "HAUS");
        assert_eq!(apply_case("Haus", Case::Preserve, "baum"), "Haus");
        assert_eq!(apply_case("", Case::StartLower, "x"), "");
    }

    #[test]
    fn suggestion_case_follows_the_marked_text() {
        let fix = suggest;
        let rule = |id: &str, sug: IrSuggestion| Rule {
            id: id.to_owned(),
            pattern: vec![lit("viele"), lit("erfolg")],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![sug],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let literal = IrMatcher::new(&[rule(
            "LIT",
            fix(vec![SugPart::Text("viel Erfolg".to_owned())]),
        )]);
        let check = |m: &IrMatcher, text: &str| {
            m.grammar_diagnostics(text, &plain(text))[0].suggestions[0]
                .replacement
                .clone()
        };
        assert_eq!(check(&literal, "Viele Erfolg"), "Viel Erfolg");
        assert_eq!(check(&literal, "viele Erfolg"), "viel Erfolg");
        assert_eq!(check(&literal, "VIELE ERFOLG"), "VIEL ERFOLG");
        // First suggestion starts with a reference that converts case: written case is kept.
        let converting = IrMatcher::new(&[rule(
            "REF",
            fix(vec![SugPart::Token {
                no: 1,
                case: Case::Lower,
                transform: None,
                word: None,
            }]),
        )]);
        assert_eq!(check(&converting, "Viele Erfolg"), "viele");
    }

    /// Skip patterns must not blow up: four `skip="-1"` wildcards before a token that never
    /// matches took `n^4` steps without failure memoization (8.5 s at 200 tokens). With it, each
    /// start costs at most elements x reachable tokens x (skip width + 1) calls.
    #[test]
    fn required_words_are_the_mandatory_surface_literals() {
        let tok = |text: &str, f: fn(&mut TokenPat)| {
            let mut t = TokenPat {
                text: Some(text.to_owned()),
                ..Default::default()
            };
            f(&mut t);
            Construct::Token(t)
        };
        let pattern = vec![
            Construct::Token(TokenPat {
                postag: Some("MD".to_owned()),
                ..Default::default()
            }),
            lit("Of"),
            tok("maybe", |t| t.min = Some(0)),
            tok("not", |t| t.negate = true),
            tok("go", |t| t.inflected = true),
            tok("i.e|e.g", |t| t.regexp = true),
            tok("(?:An|a)", |t| t.regexp = true),
            tok("σ|x", |t| t.regexp = true),
            tok("σ|x", |t| {
                t.regexp = true;
                t.case_sensitive = true;
            }),
            lit("Of"),
        ];
        assert_eq!(
            compile_pattern(&pattern).expect("compiles").required,
            [vec!["a", "an"], vec!["of"], vec!["x", "σ"]]
        );
    }

    #[test]
    fn a_rule_runs_only_in_texts_with_its_required_words() {
        // The first element is a POS test, so the rule is not indexed by its first word; "of" is
        // required, matched case-insensitively.
        let rule = Rule {
            id: "MODAL_OF".to_owned(),
            pattern: vec![
                Construct::Token(TokenPat {
                    postag: Some("MD".to_owned()),
                    ..Default::default()
                }),
                lit("of"),
            ],
            antipatterns: vec![],
            message: "Did you mean \"have\"?".to_owned(),
            suggestions: vec![suggest(vec![SugPart::Text("should have".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(matcher.general, [] as [usize; 0]);
        assert_eq!(matcher.general_by_word.len(), 1);
        let fired = |text: &str, tokens: &[(&str, &[&str], &[&str])]| {
            matcher
                .grammar_diagnostics(text, &analyze(text, tokens))
                .len()
        };
        assert_eq!(
            fired(
                "should OF",
                &[("should", &["MD"], &["should"]), ("OF", &["IN"], &["of"])]
            ),
            1
        );
        assert_eq!(
            fired(
                "should have",
                &[
                    ("should", &["MD"], &["should"]),
                    ("have", &["VB"], &["have"])
                ]
            ),
            0
        );
    }

    /// The number of token tests a failing `pattern` takes over all starts of `n` times "a".
    fn steps(pattern: &[Construct], n: usize) -> u64 {
        let pattern = compile_pattern(pattern).expect("compiles");
        let tokens = plain(&vec!["a"; n].join(" ")).tokens;
        let sentence = Sentence {
            tokens: &tokens,
            synth: None,
            skip_immunized: true,
        };
        let (mut scratch, mut memo) = (Scratch::default(), Memo::default());
        for start in 0..n {
            let found =
                sentence.match_from(&pattern, start, &mut scratch, &mut memo, &mut |_| false);
            assert_eq!(found, None);
        }
        scratch.steps
    }

    /// What a skip finds is kept for the starts after it, so all of them together read the sentence
    /// a few times, not once each.
    #[test]
    #[cfg_attr(miri, ignore = "a work-bound test; tens of minutes under miri")]
    fn skip_patterns_do_bounded_work() {
        let skipping = Construct::Token(TokenPat {
            text: Some("a".to_owned()),
            skip: Some(-1),
            ..Default::default()
        });
        let mut pattern = vec![skipping; 4];
        pattern.push(lit("z"));
        let n = 300;
        let steps = steps(&pattern, n);
        let bound = (3 * n * pattern.len()) as u64;
        assert!(steps <= bound, "{steps} tests, more than {bound}");
    }

    #[test]
    fn case_insensitive_literals_fold_non_ascii_letters() {
        let rule = |word: &str| rule_of("FOLD", vec![lit(word)]);
        let matcher = IrMatcher::new(&[rule("über"), rule("мама")]);
        for text in ["Über", "МАМА"] {
            assert_eq!(
                matcher.grammar_diagnostics(text, &plain(text)).len(),
                1,
                "{text}"
            );
        }
    }

    #[test]
    fn previous_scope_exception_checks_preceding_token() {
        let rule = Rule {
            id: "SCOPE_PREV".to_owned(),
            pattern: vec![Construct::Token(TokenPat {
                text: Some("b".to_owned()),
                exceptions: vec![rlt_ir::ExceptionPat {
                    text: Some("a".to_owned()),
                    scope: rlt_ir::ExceptionScope::Previous,
                    ..Default::default()
                }],
                ..Default::default()
            })],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let hit = analyze("c b", &[("c", &[], &[]), ("b", &[], &[])]);
        assert_eq!(matcher.grammar_diagnostics("c b", &hit).len(), 1);
        let blocked = analyze("a b", &[("a", &[], &[]), ("b", &[], &[])]);
        assert_eq!(
            matcher.grammar_diagnostics("a b", &blocked),
            [] as [Diagnostic; 0]
        );
    }

    /// A chunk test is checked only on tokens with chunk tags: exact, as a whole-tag regex, inverted
    /// by `negate`, on an `<or>` by its first token only, and on later `<and>` members literally.
    #[test]
    fn chunk_constraints_follow_lt_on_chunked_tokens_and_are_skipped_without_chunks() {
        let chunk = |tag: &str, regexp: bool| {
            Some(Box::new(rlt_ir::ChunkPat {
                tag: tag.to_owned(),
                regexp,
            }))
        };
        let tok = |text: Option<&str>, negate: bool, c| TokenPat {
            text: text.map(str::to_owned),
            negate,
            chunk: c,
            ..Default::default()
        };
        let fires = |pattern: Construct, chunks: Option<&[&str]>| {
            let rule = Rule {
                id: "CHUNK".to_owned(),
                pattern: vec![pattern],
                antipatterns: vec![],
                message: String::new(),
                suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
                priority: 0,
                picky: false,
                needs_suggestion: false,
            };
            let mut a = analyze("its", &[("its", &["PRP$"], &["its"])]);
            a.tokens[0].chunks = chunks.map(|c| c.iter().map(|s| (*s).to_owned()).collect());
            !IrMatcher::new(&[rule])
                .grammar_diagnostics("its", &a)
                .is_empty()
        };
        let one = |negate, c| Construct::Token(tok(Some("its"), negate, c));
        assert!(fires(one(false, chunk("B-VP", false)), Some(&["B-VP"])));
        assert!(!fires(one(false, chunk("B-VP", false)), Some(&["I-VP"])));
        assert!(!fires(one(false, chunk("B-VP", false)), Some(&[])));
        // No chunker ran: not checked.
        assert!(fires(one(false, chunk("B-VP", false)), None));
        // chunk_re matches a whole tag.
        assert!(fires(
            one(false, chunk("B-NP-.*", true)),
            Some(&["B-NP-plural"])
        ));
        assert!(!fires(
            one(false, chunk("NP", true)),
            Some(&["B-NP-plural"])
        ));
        // negate inverts the chunk test too: "not its" fails on the text, but a token with another
        // text and no chunk passes both.
        assert!(fires(
            Construct::Token(tok(Some("it"), true, chunk("B-VP", false))),
            Some(&["O"])
        ));
        assert!(!fires(
            Construct::Token(tok(Some("it"), true, chunk("B-VP", false))),
            Some(&["B-VP"])
        ));
        // <or>: each alternative has its own chunk test.
        let or = |first, second| {
            Construct::Or(vec![
                tok(Some("its"), false, first),
                tok(Some("its"), false, second),
            ])
        };
        assert!(fires(or(None, chunk("B-VP", false)), Some(&["O"])));
        assert!(fires(or(chunk("B-VP", false), None), Some(&["O"])));
        let both = || or(chunk("B-VP", false), chunk("I-VP", false));
        assert!(fires(both(), Some(&["I-VP"])));
        assert!(!fires(both(), Some(&["O"])));
        // <and>: a later member's chunk_re is compared as a literal string.
        let and = |second| {
            Construct::And(vec![
                tok(Some("its"), false, None),
                tok(None, false, second),
            ])
        };
        assert!(fires(and(chunk("B-VP", false)), Some(&["B-VP"])));
        assert!(!fires(and(chunk("B-.*", true)), Some(&["B-VP"])));
        assert!(fires(and(chunk("B-.*", true)), Some(&["B-.*"])));
    }

    #[test]
    fn exception_suppresses_match() {
        // Token matches any "run" EXCEPT when tagged NN.
        let rule = Rule {
            id: "EXC".to_owned(),
            pattern: vec![Construct::Token(TokenPat {
                text: Some("run".to_owned()),
                exceptions: vec![rlt_ir::ExceptionPat {
                    postag: Some("NN".to_owned()),
                    ..Default::default()
                }],
                ..Default::default()
            })],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);

        let noun = analyze("run", &[("run", &["NN"], &["run"])]);
        assert!(
            matcher.grammar_diagnostics("run", &noun).is_empty(),
            "NN exception suppresses"
        );

        let verb = analyze("run", &[("run", &["VB"], &["run"])]);
        assert_eq!(
            matcher.grammar_diagnostics("run", &verb).len(),
            1,
            "VB is not excepted"
        );
    }

    #[test]
    fn an_antipattern_starting_before_the_match_suppresses_it_deep_into_a_text() {
        // "lead" fires unless "the lead" covers it; the antipattern starts one token before the
        // match, 300 tokens into the text, so the window of start positions must reach back to it.
        let rule = Rule {
            id: "LEAD".to_owned(),
            pattern: vec![lit("lead")],
            antipatterns: vec![vec![lit("the"), lit("lead")]],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("led".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let filler = vec![("x", &["NN"][..], &["x"][..]); 300];
        let check = |tail: &[(&str, &[&str], &[&str])]| {
            let words: Vec<(&str, &[&str], &[&str])> =
                filler.iter().copied().chain(tail.iter().copied()).collect();
            let text = words.iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
            matcher
                .grammar_diagnostics(&text, &analyze(&text, &words))
                .len()
        };
        let the = ("the", &["DT"][..], &["the"][..]);
        let lead = ("lead", &["NN"][..], &["lead"][..]);
        let other = ("role", &["NN"][..], &["role"][..]);
        assert_eq!(check(&[the, lead]), 0, "the antipattern covers the match");
        // An antipattern that ends before the match does not suppress it.
        assert_eq!(
            check(&[the, lead, other, lead]),
            1,
            "only the second lead fires"
        );
    }

    #[test]
    fn a_rule_is_tried_only_in_sentences_that_hold_its_words() {
        // "done <any> please": the any-token can be the zero-width token opening the next
        // sentence, but neither sentence holds both words, so the rule is not tried and
        // "done." + "please" does not fire (LT, matching one sentence at a time, cannot match it);
        // within one sentence it does.
        let rule = Rule {
            id: "DONE_PLEASE".to_owned(),
            pattern: vec![
                lit("done"),
                Construct::Token(TokenPat::default()),
                lit("please"),
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("done, please".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let token = |text: &str, start: usize| {
            let end = start + text.len();
            Token::new(text, Span { start, end })
        };
        let sentence_start = |at: usize| Token {
            analyses: vec![Reading::tag_only(SENT_START)],
            ..token("", at)
        };
        let across = "done please";
        let tokens = vec![
            sentence_start(0),
            token("done", 0),
            sentence_start(5),
            token("please", 5),
        ];
        assert_eq!(
            matcher
                .grammar_diagnostics(across, &Analysis { tokens })
                .len(),
            0,
            "the match would start in one sentence and end in the next"
        );
        let within = "done now please";
        let tokens = vec![
            sentence_start(0),
            token("done", 0),
            token("now", 5),
            token("please", 9),
        ];
        assert_eq!(
            matcher
                .grammar_diagnostics(within, &Analysis { tokens })
                .len(),
            1
        );
    }

    #[test]
    fn antipattern_suppresses_overlapping_match() {
        // Rule fires on the word "lead"; antipattern "lead singer" suppresses it.
        let rule = Rule {
            id: "LEAD".to_owned(),
            pattern: vec![lit("lead")],
            antipatterns: vec![vec![lit("lead"), lit("singer")]],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("led".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);

        // "lead role" → fires (antipattern doesn't match).
        let fires_on = analyze(
            "lead role",
            &[("lead", &["NN"], &["lead"]), ("role", &["NN"], &["role"])],
        );
        assert_eq!(matcher.grammar_diagnostics("lead role", &fires_on).len(), 1);

        // "lead singer" → suppressed by the antipattern.
        let singer = analyze(
            "lead singer",
            &[
                ("lead", &["NN"], &["lead"]),
                ("singer", &["NN"], &["singer"]),
            ],
        );
        assert!(
            matcher
                .grammar_diagnostics("lead singer", &singer)
                .is_empty(),
            "antipattern suppresses"
        );
    }

    #[test]
    fn or_matches_any_alternative() {
        // <marker><or>cat|dog</or></marker> -> "pet"
        let rule = Rule {
            id: "OR".to_owned(),
            pattern: vec![
                Construct::MarkerStart,
                Construct::Or(vec![
                    TokenPat {
                        text: Some("cat".to_owned()),
                        ..Default::default()
                    },
                    TokenPat {
                        text: Some("dog".to_owned()),
                        ..Default::default()
                    },
                ]),
                Construct::MarkerEnd,
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("pet".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(
            matcher
                .grammar_diagnostics("dog", &analyze("dog", &[("dog", &[], &[])]))
                .len(),
            1
        );
        assert_eq!(
            matcher
                .grammar_diagnostics("cat", &analyze("cat", &[("cat", &[], &[])]))
                .len(),
            1
        );
        let diags = matcher.grammar_diagnostics("fish", &analyze("fish", &[("fish", &[], &[])]));
        assert_eq!(diags, [], "expected no diagnostics, got {diags:?}");
    }

    #[test]
    fn match_regexp_replace_transforms_surface() {
        // <marker>cats</marker> -> <match no="1" regexp_match="s$" regexp_replace=""/> (strip plural)
        let rule = Rule {
            id: "DEPLURAL".to_owned(),
            pattern: vec![
                Construct::MarkerStart,
                Construct::Token(TokenPat {
                    text: Some(r"\w+s".to_owned()),
                    regexp: true,
                    ..Default::default()
                }),
                Construct::MarkerEnd,
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Token {
                no: 1,
                case: Case::Keep,
                transform: Some(("s$".to_owned(), String::new())),
                word: None,
            }])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let diags =
            matcher.grammar_diagnostics("cats", &analyze("cats", &[("cats", &["NNS"], &[])]));
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].suggestions[0].replacement, "cat");
    }

    /// The `regexp_match` of a `<match>` may use look-around and Java's empty flag group `(?)`:
    /// en COUD_T `(?<=ou)[ldn]+$`, ISEN_T `[ieun](?=n$)`, LIFE_LIVE and ID_CASING `(?)ife`
    /// (LT v6.8 `en/grammar.xml`, rules `COUD_T`, `ISEN_T`, `LIFE_LIVE`, `ID_CASING`).
    #[test]
    fn match_regexp_replace_reads_look_around_and_empty_flags() {
        for (word, pattern, replacement, expected) in [
            ("coudn", "(?<=ou)[ldn]+$", "ldn", "couldn"),
            ("could", "(?<=ou)[ldn]+$", "ldn", "couldn"),
            ("isen", "[ieun](?=n$)", "", "isn"),
            ("hasen", "[ieun](?=n$)", "", "hasn"),
            ("life", "(?)ife", "ive", "live"),
            ("id", "(?)id", "ID", "ID"),
        ] {
            let rule = Rule {
                id: "T".to_owned(),
                pattern: vec![
                    Construct::MarkerStart,
                    Construct::Token(TokenPat {
                        text: Some(word.to_owned()),
                        ..Default::default()
                    }),
                    Construct::MarkerEnd,
                ],
                antipatterns: vec![],
                message: String::new(),
                suggestions: vec![suggest(vec![SugPart::Token {
                    no: 1,
                    case: Case::Keep,
                    transform: Some((pattern.to_owned(), replacement.to_owned())),
                    word: None,
                }])],
                priority: 0,
                picky: false,
                needs_suggestion: false,
            };
            let matcher = IrMatcher::new(&[rule]);
            assert_eq!(matcher.rule_count(), 1, "{pattern} must compile");
            let diags = matcher.grammar_diagnostics(word, &analyze(word, &[(word, &[], &[])]));
            assert_eq!(diags.len(), 1, "{word}: {diags:?}");
            assert_eq!(diags[0].suggestions[0].replacement, expected, "{word}");
        }
    }

    #[test]
    fn regexp_rule_matches_over_text_and_renders_groups() {
        // Rule-level <regexp> "(\d+) dollars" → suggest "$<group 1>".
        let rule = Rule {
            id: "DOLLARS".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: r"(\d+) dollars".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            antipatterns: vec![],
            message: "Use the $ sign.".to_owned(),
            suggestions: vec![suggest(vec![
                SugPart::Text("$".to_owned()),
                SugPart::Token {
                    no: 1,
                    case: Case::Keep,
                    transform: None,
                    word: None,
                },
            ])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let text = "I have 50 dollars left";
        // Regexp rules match over text, not tokens, so the token graph is irrelevant.
        let diags = matcher.grammar_diagnostics(text, &Analysis { tokens: vec![] });
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].suggestions[0].replacement, "$50");
        assert_eq!(&text[diags[0].span.start..diags[0].span.end], "50 dollars");
    }

    #[test]
    fn a_regexp_rule_keeps_the_capital_a_sentence_starts_with() {
        let rule = Rule {
            id: "IN_PUNCTO".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: r"\bin punkto\b".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("in puncto".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let fix = |text: &str| {
            let diags = matcher.grammar_diagnostics(text, &Analysis { tokens: vec![] });
            diags[0].suggestions[0].replacement.clone()
        };
        assert_eq!(fix("In punkto Preis"), "In puncto");
        assert_eq!(fix("Gut in punkto Preis"), "in puncto");
        assert_eq!(fix("Gut In punkto Preis"), "in puncto");
    }

    #[test]
    fn a_regexp_rule_reads_one_sentence_at_a_time() {
        let rule = Rule {
            id: "R".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: r"^ab|b\.\s+a".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let spans = |text: &str, starts: &[usize]| -> Vec<(usize, usize, String)> {
            let tokens = starts
                .iter()
                .map(|&start| Token::new("", Span { start, end: start }))
                .collect();
            matcher
                .grammar_diagnostics(text, &Analysis { tokens })
                .into_iter()
                .map(|d| {
                    let fix = d.suggestions[0].replacement.clone();
                    (d.span.start, d.span.end, fix)
                })
                .collect()
        };
        // `^` holds at each sentence's start, and no match runs into the next sentence.
        assert_eq!(
            spans("ab. Ab.", &[0, 4]),
            [(0, 2, "x".to_owned()), (4, 6, "X".to_owned())]
        );
        assert_eq!(spans("cab. Ab.", &[0]), [(2, 6, "x".to_owned())]);
        assert_eq!(spans("cab. Ab.", &[0, 5]), [(5, 7, "X".to_owned())]);
        // `MAX_SENT_LENGTH` counts the whole sentence.
        let long = format!("ab {}. Ab.", "c".repeat(2000));
        assert_eq!(spans(&long, &[0, 2005]).len(), 1);
    }

    #[test]
    fn a_reference_with_its_own_text_copies_that_and_takes_the_case_of_the_token() {
        // KOFFERWOERTER: `<match no="1">zumindest</match>`.
        let part = |case| SugPart::Token {
            no: 1,
            case,
            transform: None,
            word: Some("zumindest".to_owned()),
        };
        let render = |case, text: &str| {
            let mut rule = ref_rule(vec![lit("zumindestens")], vec![]);
            rule.suggestions = vec![suggest(vec![SugPart::Text("so ".to_owned()), part(case)])];
            let matcher = IrMatcher::new(&[rule]);
            let analysis = analyze(text, &[("", &[], &[])]);
            let diags = matcher.grammar_diagnostics(text, &analysis);
            diags[0].suggestions[0].replacement.clone()
        };
        assert_eq!(render(Case::Keep, "zumindestens"), "so zumindest");
        assert_eq!(render(Case::Preserve, "Zumindestens"), "So Zumindest");
    }

    /// GENANT_SPELLING_RULE: `genant(e[rsnm]?)?` suggesting `genannt\1`. A group that took no part
    /// renders as "" (`RegexPatternRule`, v6.8 lines 169-172); a group the regex lacks renders
    /// nothing.
    #[test]
    fn regexp_rule_renders_a_group_that_took_no_part_as_empty() {
        let rule = |no: usize| Rule {
            id: "GENANT".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: r"\bgenant(e[rsnm]?)?\b".to_owned(),
                mark: None,
                case_sensitive: false,
            }],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![
                SugPart::Text("genannt".to_owned()),
                SugPart::Token {
                    no,
                    case: Case::Keep,
                    transform: None,
                    word: None,
                },
            ])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let none = Analysis { tokens: vec![] };
        let render = |m: &IrMatcher, text: &str| -> Vec<String> {
            m.grammar_diagnostics(text, &none)
                .into_iter()
                .flat_map(|d| d.suggestions)
                .map(|s| s.replacement)
                .collect()
        };
        let matcher = IrMatcher::new(&[rule(1)]);
        assert_eq!(render(&matcher, "der genant Mann"), ["genannt"]);
        assert_eq!(render(&matcher, "der genanten Mann"), ["genannten"]);
        assert_eq!(
            render(&IrMatcher::new(&[rule(2)]), "der genant Mann"),
            [] as [String; 0]
        );
    }

    /// THE_DUTCH: a one-token pattern suggesting `<match no="2"/>`. LT clamps a reference past the
    /// last pattern element to that element (`PatternRuleMatcher.formatMatches`, v6.8 line 284).
    #[test]
    fn a_reference_past_the_last_element_reads_the_last_element() {
        let rule = Rule {
            id: "THE_DUTCH".to_owned(),
            pattern: vec![lit("dutch")],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Token {
                no: 2,
                case: Case::StartUpper,
                transform: None,
                word: None,
            }])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let analysis = analyze("dutch", &[("dutch", &[], &[])]);
        assert_eq!(replacements(&matcher, "dutch", &analysis), ["Dutch"]);
    }

    #[test]
    fn and_requires_all_constraints() {
        // <and>: token must be "run" AND tagged VB (not the noun "run").
        let rule = Rule {
            id: "AND".to_owned(),
            pattern: vec![Construct::And(vec![
                TokenPat {
                    text: Some("run".to_owned()),
                    ..Default::default()
                },
                TokenPat {
                    postag: Some("VB".to_owned()),
                    ..Default::default()
                },
            ])],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        // "run" tagged VB → matches; tagged NN → does not.
        assert_eq!(
            matcher
                .grammar_diagnostics("run", &analyze("run", &[("run", &["VB"], &[])]))
                .len(),
            1
        );
        let diags = matcher.grammar_diagnostics("run", &analyze("run", &[("run", &["NN"], &[])]));
        assert_eq!(diags, [], "expected no diagnostics, got {diags:?}");
    }

    /// A token whose text is the `\no` placeholder, as the converter writes it.
    fn back_ref(no: usize, case: Case) -> RefToken {
        RefToken {
            token: TokenPat {
                text: Some(format!("\\{no}")),
                ..Default::default()
            },
            back_ref: BackRef {
                no,
                case,
                transform: None,
                synth: None,
            },
        }
    }

    fn reference(token: RefToken) -> Construct {
        Construct::RefToken(Box::new(token))
    }

    /// A rule over `pattern` (suggesting "x") with the given antipatterns.
    fn ref_rule(pattern: Vec<Construct>, antipatterns: Vec<Vec<Construct>>) -> Rule {
        Rule {
            id: "REF".to_owned(),
            pattern,
            antipatterns,
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        }
    }

    /// How many diagnostics `matcher` reports for `words` (untagged, space separated).
    fn hits(matcher: &IrMatcher, words: &str) -> usize {
        let tagged: Vec<(&str, &[&str], &[&str])> =
            words.split(' ').map(|w| (w, &[][..], &[][..])).collect();
        matcher
            .grammar_diagnostics(words, &analyze(words, &tagged))
            .len()
    }

    #[test]
    fn include_skipped_appends_the_tokens_an_element_skipped_past() {
        // <token skip="-1">hoffe</token><token>geht</token> with
        // <match no="1" include_skipped="all"/> <match no="2"/> (and "following" for the second).
        let skipping = Construct::Token(TokenPat {
            text: Some("hoffe".to_owned()),
            skip: Some(-1),
            ..Default::default()
        });
        let token = |no| SugPart::Token {
            no,
            case: Case::Keep,
            transform: None,
            word: None,
        };
        let skipped = |following| SugPart::Skipped { no: 1, following };
        let space = || SugPart::Text(" ".to_owned());
        let mut rule = ref_rule(vec![skipping, lit("geht")], vec![]);
        rule.suggestions = vec![
            suggest(vec![token(1), skipped(false), space(), token(2)]),
            suggest(vec![skipped(true), space(), token(2)]),
        ];
        let matcher = IrMatcher::new(&[rule]);
        let render = |words: &str| -> Vec<String> {
            let tagged: Vec<(&str, &[&str], &[&str])> =
                words.split(' ').map(|w| (w, &[][..], &[][..])).collect();
            matcher
                .grammar_diagnostics(words, &analyze(words, &tagged))
                .into_iter()
                .flat_map(|d| d.suggestions)
                .map(|s| s.replacement)
                .collect()
        };
        assert_eq!(
            render("ich hoffe Ihnen sehr geht"),
            ["hoffe Ihnen sehr geht", "Ihnen sehr geht"]
        );
        // Nothing skipped: "all" adds nothing, "following" leaves the match itself out.
        assert_eq!(render("ich hoffe geht"), ["hoffe geht", " geht"]);
    }

    #[test]
    fn an_unmatched_optional_with_include_skipped_still_takes_one_space_with_it() {
        // APPLY_TO (en grammar.xml): `\1 for <match no='3' include_skipped='all'/>
        // <match no='4' include_skipped='all'/> \5`, where elements 3 and 4 are optional.
        let optional = |word: &str| {
            Construct::Token(TokenPat {
                text: Some(word.to_owned()),
                min: Some(0),
                ..Default::default()
            })
        };
        let token = |no| SugPart::Token {
            no,
            case: Case::Keep,
            transform: None,
            word: None,
        };
        let text = |t: &str| SugPart::Text(t.to_owned());
        let mut rule = ref_rule(
            vec![
                lit("apply"),
                lit("to"),
                optional("the"),
                optional("more"),
                lit("welfare"),
            ],
            vec![],
        );
        rule.suggestions = vec![suggest(vec![
            token(1),
            text(" for "),
            token(3),
            SugPart::Skipped {
                no: 3,
                following: false,
            },
            text(" "),
            token(4),
            SugPart::Skipped {
                no: 4,
                following: false,
            },
            text(" "),
            token(5),
        ])];
        let matcher = IrMatcher::new(&[rule]);
        let render = |words: &str| -> Vec<String> {
            let tagged: Vec<(&str, &[&str], &[&str])> =
                words.split(' ').map(|w| (w, &[][..], &[][..])).collect();
            matcher
                .grammar_diagnostics(words, &analyze(words, &tagged))
                .into_iter()
                .flat_map(|d| d.suggestions)
                .map(|s| s.replacement)
                .collect()
        };
        assert_eq!(render("you apply to welfare"), ["apply for welfare"]);
        assert_eq!(
            render("you apply to more welfare"),
            ["apply for more welfare"]
        );
    }

    #[test]
    fn a_token_reference_must_equal_the_referenced_token() {
        // <token>a</token><token><match no="0"/></token>: the second token repeats the first.
        let rule = ref_rule(vec![lit("a"), reference(back_ref(0, Case::Keep))], vec![]);
        let matcher = IrMatcher::new(&[rule]);
        // "a" is the first matched token and the placeholder reads its own text: "a a" matches.
        assert_eq!(hits(&matcher, "a a"), 1);
        assert_eq!(hits(&matcher, "a b"), 0);
    }

    #[test]
    fn the_reference_number_is_an_offset_from_the_first_matched_token() {
        // LT `PatternTokenMatcher.resolveReference`: `tokens[firstMatchToken + no]`, whatever lies
        // between. Here `a` has a `skip`, so the second pattern element can sit at token 1 or 2,
        // while `no="1"` always reads token 1.
        let skipping_a = Construct::Token(TokenPat {
            text: Some("a".to_owned()),
            skip: Some(1),
            ..Default::default()
        });
        let any = Construct::Token(TokenPat::default());
        let rule = ref_rule(
            vec![skipping_a, any, reference(back_ref(1, Case::Keep))],
            vec![],
        );
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(hits(&matcher, "a z z b"), 1);
        // The element after the wildcard repeats the wildcard's token only if both are token 1.
        assert_eq!(hits(&matcher, "a z b b"), 0);
    }

    #[test]
    fn a_reference_applies_case_conversion_and_regexp_replace() {
        let case_sensitive = |mut t: RefToken| {
            t.token.case_sensitive = true;
            reference(t)
        };
        let lower = ref_rule(
            vec![lit("Ein"), case_sensitive(back_ref(0, Case::Lower))],
            vec![],
        );
        let matcher = IrMatcher::new(&[lower]);
        assert_eq!(hits(&matcher, "Ein ein"), 1);
        assert_eq!(hits(&matcher, "Ein Ein"), 0);

        let mut stem = back_ref(0, Case::Keep);
        stem.back_ref.transform = Some(("(.)en$".to_owned(), "$1".to_owned()));
        let matcher = IrMatcher::new(&[ref_rule(vec![lit("gehen"), reference(stem)], vec![])]);
        assert_eq!(hits(&matcher, "gehen geh"), 1);
        assert_eq!(hits(&matcher, "gehen gehen"), 0);
    }

    #[test]
    fn a_negated_reference_matches_a_different_token() {
        let mut different = back_ref(0, Case::Keep);
        different.token.negate = true;
        let matcher = IrMatcher::new(&[ref_rule(vec![lit("a"), reference(different)], vec![])]);
        assert_eq!(hits(&matcher, "a b"), 1);
        assert_eq!(hits(&matcher, "a a"), 0);
    }

    #[test]
    fn an_antipattern_may_hold_a_reference() {
        // Before this, such an antipattern was dropped and could not suppress anything.
        let rule = ref_rule(
            vec![lit("dog")],
            vec![vec![lit("dog"), reference(back_ref(0, Case::Keep))]],
        );
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(hits(&matcher, "dog cat"), 1);
        assert_eq!(hits(&matcher, "dog dog"), 0);
    }

    #[test]
    fn a_reference_with_postag_compares_with_the_synthesized_forms() {
        // DOPPELTES_VERB: the second verb must be a form of the first one's lemma.
        let mut second = back_ref(0, Case::Keep);
        second.back_ref.synth = Some(rlt_ir::BackRefSynth {
            postag: "VER:.+".to_owned(),
            postag_regexp: true,
            postag_replace: None,
        });
        let synth: Arc<dyn Synthesizer> = Arc::new(Forms(vec![("essen", "VER:3:SIN", &["isst"])]));
        let analysis = analyze(
            "isst isst",
            &[
                ("isst", &["VER:3:SIN"], &["essen"]),
                ("isst", &["VER:3:SIN"], &["essen"]),
            ],
        );
        let first_verb = Construct::Token(TokenPat {
            postag: Some("VER:.+".to_owned()),
            postag_regexp: true,
            ..Default::default()
        });
        let matcher = IrMatcher::with_synthesizer(
            &[ref_rule(vec![first_verb, reference(second)], vec![])],
            Some(synth),
        );
        assert_eq!(matcher.grammar_diagnostics("isst isst", &analysis).len(), 1);
        // A different surface is not among the forms.
        let other = analyze(
            "isst isse",
            &[
                ("isst", &["VER:3:SIN"], &["essen"]),
                ("isse", &["VER:1:SIN"], &["essen"]),
            ],
        );
        assert_eq!(matcher.grammar_diagnostics("isst isse", &other), []);
    }

    #[test]
    fn an_empty_suggestion_deletes_the_marked_text() {
        // DOPPELTES_VERB: `<suggestion></suggestion>`. LT keeps it; an empty rendering from
        // references that match nothing is still no correction.
        let delete = Rule {
            id: "DEL".to_owned(),
            pattern: vec![Construct::MarkerStart, lit("dog"), Construct::MarkerEnd],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[delete]);
        let analysis = analyze("dog", &[("dog", &[], &[])]);
        assert_eq!(replacements(&matcher, "dog", &analysis), [String::new()]);

        let optional = Rule {
            id: "OPT".to_owned(),
            pattern: vec![
                Construct::Token(TokenPat {
                    text: Some("cat".to_owned()),
                    min: Some(0),
                    ..Default::default()
                }),
                lit("dog"),
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Token {
                no: 1,
                case: Case::Keep,
                transform: None,
                word: None,
            }])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[optional]);
        assert_eq!(replacements(&matcher, "dog", &analysis), [] as [String; 0]);
    }

    /// A back-reference behind an optional first element keeps the bound of
    /// `skip_patterns_do_bounded_work`.
    #[test]
    #[cfg_attr(miri, ignore = "a work-bound test; tens of minutes under miri")]
    fn back_reference_after_optional_first_element_does_bounded_work() {
        let skipping = |text: &str| {
            Construct::Token(TokenPat {
                text: Some(text.to_owned()),
                skip: Some(-1),
                ..Default::default()
            })
        };
        let pattern = vec![
            Construct::Token(TokenPat {
                text: Some("a".to_owned()),
                min: Some(0),
                ..Default::default()
            }),
            skipping("a"),
            skipping("a"),
            Construct::RefToken(Box::new(RefToken {
                token: TokenPat {
                    text: Some("\\0".to_owned()),
                    skip: Some(-1),
                    ..Default::default()
                },
                back_ref: BackRef {
                    no: 0,
                    case: Case::Keep,
                    transform: None,
                    synth: None,
                },
            })),
            lit("z"),
        ];
        let n = 60;
        let steps = steps(&pattern, n);
        // An optional element tests the ones after it on the same token as well.
        let bound = (n * 2 * (n + pattern.len())) as u64;
        assert!(steps <= bound, "{steps} tests, more than {bound}");
    }

    #[test]
    fn a_trailing_optional_element_needs_a_token_as_in_lt() {
        // LT `matchFrom`: an optional last element that matches no token fails the attempt, it is
        // only skipped when a later element matches.
        let optional_last = |text: &str| {
            Construct::Token(TokenPat {
                text: Some(text.to_owned()),
                min: Some(0),
                ..Default::default()
            })
        };
        let trailing = IrMatcher::new(&[ref_rule(vec![lit("a"), optional_last("b")], vec![])]);
        assert_eq!(hits(&trailing, "a b"), 1);
        assert_eq!(hits(&trailing, "a c"), 0);
        let middle = IrMatcher::new(&[ref_rule(
            vec![lit("a"), optional_last("b"), lit("c")],
            vec![],
        )]);
        assert_eq!(hits(&middle, "a c"), 1);
    }

    #[test]
    fn an_exception_with_look_ahead_is_kept() {
        // en `<exception postag="JJ.*" regexp="yes">(?!just$).+</exception>`: every word but "just".
        let token = TokenPat {
            text: Some("really".to_owned()),
            exceptions: vec![ExceptionPat {
                text: Some("(?!just$).+".to_owned()),
                regexp: true,
                scope: ExceptionScope::Next,
                ..Default::default()
            }],
            ..Default::default()
        };
        let rule = ref_rule(vec![Construct::Token(token)], vec![]);
        let matcher = IrMatcher::new(&[rule]);
        // The exception holds for any next word except "just", so only "really just" fires.
        assert_eq!(hits(&matcher, "really just"), 1);
        assert_eq!(hits(&matcher, "really fine"), 0);
    }

    #[test]
    fn a_regexp_rule_may_use_look_behind_and_look_ahead() {
        // de EINHEIT_LEERZEICHEN in miniature: a number glued to its unit, but not after a letter.
        let rule = Rule {
            id: "UNIT".to_owned(),
            pattern: vec![Construct::Regexp {
                pattern: "(?<![A-Za-z0-9])([0-9]+)(kg)(?![a-z])".to_owned(),
                mark: None,
                case_sensitive: true,
            }],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![
                SugPart::Token {
                    no: 1,
                    case: Case::Keep,
                    transform: None,
                    word: None,
                },
                SugPart::Text(" ".to_owned()),
                SugPart::Token {
                    no: 2,
                    case: Case::Keep,
                    transform: None,
                    word: None,
                },
            ])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        let analysis = |text: &str| plain(text);
        let fixed = |text: &str| replacements(&matcher, text, &analysis(text));
        assert_eq!(fixed("Er wiegt 70kg."), ["70 kg"]);
        assert_eq!(fixed("Er wiegt A70kg."), [] as [String; 0]);
        assert_eq!(fixed("Er wiegt 70kgx."), [] as [String; 0]);
    }

    /// An analysis whose tokens are `pieces`, found in `text` in order (so the gaps are the spaces).
    fn pieces(text: &str, pieces: &[&str]) -> Analysis {
        let mut at = 0;
        let tokens = pieces
            .iter()
            .map(|p| {
                let start = at + text[at..].find(p).expect("piece in text");
                at = start + p.len();
                Token::new(*p, Span { start, end: at })
            })
            .collect();
        Analysis { tokens }
    }

    fn re_token(pattern: &str) -> Construct {
        Construct::Token(TokenPat {
            text: Some(pattern.to_owned()),
            regexp: true,
            case_sensitive: true,
            ..Default::default()
        })
    }

    fn filtered(
        class: &str,
        args: &str,
        pattern: Vec<Construct>,
        message: &str,
        parts: Vec<SugPart>,
    ) -> Rule {
        filtered_in(
            "org.languagetool.rules.de",
            class,
            args,
            pattern,
            message,
            parts,
        )
    }

    fn filtered_in(
        package: &str,
        class: &str,
        args: &str,
        pattern: Vec<Construct>,
        message: &str,
        parts: Vec<SugPart>,
    ) -> Rule {
        let mut pattern = pattern;
        pattern.push(Construct::Opaque {
            class: format!("{package}.{class}"),
            args: args.to_owned(),
        });
        Rule {
            id: class.to_owned(),
            pattern,
            antipatterns: vec![],
            message: message.to_owned(),
            suggestions: if parts.is_empty() {
                vec![]
            } else {
                vec![suggest(parts)]
            },
            priority: 0,
            picky: false,
            needs_suggestion: false,
        }
    }

    fn on(y: i32, m: u8, d: u8) -> Arc<dyn Clock> {
        Arc::new(FixedClock(Date::new(y, m, d).expect("a date")))
    }

    /// `d.m.yyyy` as the five tokens the German date rules match.
    fn numeric_date(text: &str) -> Analysis {
        let parts: Vec<&str> = text.split_inclusive('.').collect();
        let mut pieces_vec = Vec::new();
        for part in parts {
            match part.strip_suffix('.') {
                Some(n) => {
                    pieces_vec.push(n);
                    pieces_vec.push(".");
                }
                None => pieces_vec.push(part),
            }
        }
        pieces(text, &pieces_vec)
    }

    fn date_pattern() -> Vec<Construct> {
        vec![
            re_token(r"\d\d?"),
            lit("."),
            re_token(r"\d\d?"),
            lit("."),
            re_token(r"\d\d\d\d"),
        ]
    }

    fn token_part(no: usize) -> SugPart {
        SugPart::Token {
            no,
            case: Case::Keep,
            transform: None,
            word: None,
        }
    }

    #[test]
    fn future_date_filter_keeps_only_dates_after_today() {
        let rule = filtered(
            "FutureDateFilter",
            r"year:\5 month:\3 day:\1",
            date_pattern(),
            "future",
            vec![SugPart::Text("x".to_owned())],
        );
        let matcher = IrMatcher::new(&[rule]).with_clock(on(2026, 11, 23));
        let hits = |text: &str| matcher.grammar_diagnostics(text, &numeric_date(text)).len();
        assert_eq!(hits("7.8.2027"), 1);
        assert_eq!(hits("24.11.2026"), 1);
        assert_eq!(hits("23.11.2026"), 0, "today is not ahead");
        assert_eq!(hits("7.8.2025"), 0);
        assert_eq!(hits("31.2.2030"), 0, "no such date");
        // With no date to read, the rule does not run.
        let rule = filtered(
            "FutureDateFilter",
            r"year:\5 month:\3 day:\1",
            date_pattern(),
            "m",
            vec![SugPart::Text("x".to_owned())],
        );
        let none = IrMatcher::new(&[rule]).without_clock();
        assert_eq!(
            none.grammar_diagnostics("7.8.2027", &numeric_date("7.8.2027")),
            []
        );
    }

    #[test]
    fn new_year_filter_fills_the_real_year_in_january_only() {
        let parts = vec![
            token_part(1),
            SugPart::Text(".".to_owned()),
            token_part(3),
            SugPart::Text(".".to_owned()),
            SugPart::Text("{realYear}".to_owned()),
        ];
        let rule = filtered(
            "NewYearDateFilter",
            r"year:\5 month:\3 day:\1",
            date_pattern(),
            "Meinten Sie {year}?",
            parts,
        );
        let january = IrMatcher::new(std::slice::from_ref(&rule)).with_clock(on(2026, 1, 15));
        let text = "23.08.2025";
        let found = january.grammar_diagnostics(text, &numeric_date(text));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].suggestions[0].replacement, "23.08.2026");
        assert_eq!(found[0].message, "Meinten Sie 2025?");
        // December of last year is left alone, and so is any other month or year.
        let december = "23.12.2025";
        assert_eq!(
            january.grammar_diagnostics(december, &numeric_date(december)),
            []
        );
        let later = "23.08.2024";
        assert_eq!(january.grammar_diagnostics(later, &numeric_date(later)), []);
        let november = IrMatcher::new(&[rule]).with_clock(on(2026, 11, 23));
        assert_eq!(november.grammar_diagnostics(text, &numeric_date(text)), []);
    }

    fn weekday_rule() -> Rule {
        filtered(
            "DateCheckFilter",
            "year:7 month:5 day:3 weekDay:1",
            vec![
                re_token("Sonntag|So|Samstag|Sa"),
                lit(","),
                re_token(r"\d\d?"),
                lit("."),
                re_token(r"\d\d?"),
                lit("."),
                re_token(r"\d\d\d\d"),
            ],
            r"Das Datum \3.\5.\7 fällt nicht auf einen {day}, sondern auf einen {realDay}.",
            vec![],
        )
    }

    /// The diagnostics for `text` cut into words and single punctuation marks.
    fn weekday_hits(matcher: &IrMatcher, text: &str) -> Vec<Diagnostic> {
        let mut words: Vec<&str> = Vec::new();
        let mut from = None;
        for (i, c) in text.char_indices() {
            if c.is_alphanumeric() {
                from.get_or_insert(i);
                continue;
            }
            if let Some(f) = from.take() {
                words.push(&text[f..i]);
            }
            if !c.is_whitespace() {
                words.push(&text[i..i + c.len_utf8()]);
            }
        }
        if let Some(f) = from {
            words.push(&text[f..]);
        }
        matcher.grammar_diagnostics(text, &pieces(text, &words))
    }

    #[test]
    fn date_check_filter_suggests_the_weekday_or_the_day() {
        // LT's own examples are written for 2014 (its tests run with that year): 23.08.2014 was a
        // Saturday.
        let matcher = IrMatcher::new(&[weekday_rule()]).with_clock(on(2014, 6, 1));
        let found = weekday_hits(&matcher, "Termin: Sonntag, 23.08.2014");
        assert_eq!(found.len(), 1, "{found:?}");
        let d = &found[0];
        assert_eq!(
            &"Termin: Sonntag, 23.08.2014"[d.span.start..d.span.end],
            "Sonntag, 23"
        );
        assert_eq!(
            d.message,
            "Das Datum 23.08.2014 fällt nicht auf einen Sonntag, sondern auf einen Samstag."
        );
        let replacements: Vec<&str> = d
            .suggestions
            .iter()
            .map(|s| s.replacement.as_str())
            .collect();
        assert_eq!(replacements, ["Samstag, 23", "Sonntag, 24"]);
        // An abbreviation keeps its form, and gets the dot after it that LT's `adjustSuggestion` adds.
        let found = weekday_hits(&matcher, "Termin: So, 23.08.2014");
        let replacements: Vec<&str> = found[0]
            .suggestions
            .iter()
            .map(|s| s.replacement.as_str())
            .collect();
        assert_eq!(replacements, ["Samstag, 23", "So., 24"]);
        // The right weekday, and a date that does not exist, are left alone.
        assert_eq!(weekday_hits(&matcher, "Termin: Samstag, 23.08.2014"), []);
        assert_eq!(weekday_hits(&matcher, "Termin: Sa, 33.08.2014"), []);
    }

    #[test]
    fn date_check_filter_suggests_the_current_year_when_the_weekday_fits_it() {
        // 23 August 2026 is a Sunday, so "Sonntag, 23.08.2014" is probably last decade's year.
        let matcher = IrMatcher::new(&[weekday_rule()]).with_clock(on(2026, 11, 23));
        let text = "Termin: Sonntag, 23.08.2014";
        let found = weekday_hits(&matcher, text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].span.start..found[0].span.end], "2014");
        assert_eq!(
            found[0].message,
            "Dieses Datum stimmt nicht mit dem Tag überein. Meinten Sie \"2026\"?"
        );
        assert_eq!(found[0].suggestions[0].replacement, "2026");
    }

    const EN: &str = "org.languagetool.rules.en";

    /// The suggestions a one-token `yyyy-mm-dd` rule gives for `text` on 15 January 2014.
    fn ymd_new_year(text: &str) -> Vec<String> {
        let rule = filtered(
            "YMDNewYearDateFilter",
            r"date:\1",
            vec![re_token(r"\d\d\d\d-\d\d-\d\d")],
            "Meinten Sie {realDate}?",
            vec![SugPart::Text("{realDate}".to_owned())],
        );
        IrMatcher::new(&[rule])
            .with_clock(on(2014, 1, 15))
            .grammar_diagnostics(text, &pieces(text, &[text]))
            .into_iter()
            .flat_map(|d| d.suggestions.into_iter().map(|s| s.replacement))
            .collect()
    }

    #[test]
    fn ymd_new_year_filter_moves_last_year_s_date_to_this_year() {
        // The examples of de DATUM_NEUES_JAHR[5].
        assert_eq!(ymd_new_year("2013-09-28"), ["2014-09-28"]);
        for other in ["2014-09-28", "2017-09-28", "2011-09-28"] {
            assert_eq!(ymd_new_year(other), [] as [&str; 0], "{other}");
        }
        // December is not a slip in January; the day must exist.
        assert_eq!(ymd_new_year("2013-12-28"), [] as [&str; 0]);
        assert_eq!(ymd_new_year("2013-02-30"), [] as [&str; 0]);
    }

    /// A rule with LT's filter `class` (its name under `org.languagetool.rules`) that suggests "x",
    /// for the filters whose rules in LT only have a message.
    fn message_rule(class: &str, args: &str, pattern: Vec<Construct>, message: &str) -> Rule {
        let mut rule = filtered(
            "",
            args,
            pattern,
            message,
            vec![SugPart::Text("x".to_owned())],
        );
        for c in &mut rule.pattern {
            if let Construct::Opaque { class: name, .. } = c {
                *name = format!("org.languagetool.rules.{class}");
            }
        }
        rule
    }

    #[test]
    fn date_range_checker_keeps_ranges_that_do_not_go_forward() {
        let rule = message_rule(
            "DateRangeChecker",
            r"x:\1 y:\3",
            vec![re_token(r"\d+"), lit("bis"), re_token(r"\d+")],
            "m",
        );
        let matcher = IrMatcher::new(&[rule]);
        for (text, hits) in [("12 bis 11", 1), ("12 bis 12", 1), ("2 bis 11", 0)] {
            assert_eq!(weekday_hits(&matcher, text).len(), hits, "{text}");
        }
    }

    #[test]
    fn weekday_check_names_the_right_day_in_the_message() {
        // it DATE_WEEKDAY[1] and [2]: 7 October 2014 was a Tuesday.
        let pattern = || {
            vec![
                re_token(r"\p{L}+"),
                re_token(r"\d\d?"),
                re_token(r"\p{L}+"),
                re_token(r"\d\d\d\d"),
            ]
        };
        let with_year = message_rule(
            "it.DateCheckFilter",
            r"year:\4 month:\3 day:\2 weekDay:\1",
            pattern(),
            "Questa data non è un {day} ma un {realDay}.",
        );
        let matcher = IrMatcher::new(&[with_year]).with_clock(on(2026, 1, 1));
        let found = weekday_hits(&matcher, "Lunedì 7 ottobre 2014");
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].message,
            "Questa data non è un lunedì ma un martedì."
        );
        assert_eq!(weekday_hits(&matcher, "Martedì 7 ottobre 2014"), []);
        assert_eq!(weekday_hits(&matcher, "Lunedì 32 ottobre 2014"), []);

        let mut no_year = pattern();
        no_year.pop();
        let this_year = message_rule(
            "it.DateCheckFilter",
            r"month:\3 day:\2 weekDay:\1",
            no_year,
            "{currentYear}: {realDay}",
        );
        let matcher = IrMatcher::new(&[this_year]).with_clock(on(2014, 1, 1));
        let found = weekday_hits(&matcher, "Lunedì 7 ottobre");
        assert_eq!(found[0].message, "2014: martedì");
    }

    #[test]
    fn spanish_date_check_suggests_the_weekday_or_the_day() {
        // The first example of es ES_DATE_WEEKDAY[1], with its suggestions in LT's order.
        let rule = message_rule(
            "es.DateCheckFilter",
            "year:7 month:5 day:3 weekDay:1",
            vec![
                re_token("Lunes|Martes"),
                lit(","),
                re_token(r"\d\d?"),
                lit("de"),
                lit("octubre"),
                lit("de"),
                re_token(r"\d\d\d\d"),
            ],
            "Esta fecha no es un {day} sino un {realDay}.",
        );
        let matcher = IrMatcher::new(&[rule]).with_clock(on(2014, 1, 1));
        let found = weekday_hits(&matcher, "Lunes, 7 de octubre de 2014");
        assert_eq!(texts(&found), ["Martes, 7", "Lunes, 6"]);
        assert_eq!(
            found[0].message,
            "Esta fecha no es un lunes sino un martes."
        );
    }

    fn en_weekday_rule() -> Rule {
        // `EN_DATE_WEEKDAY`, first rule (LT v6.8 `en/grammar.xml`): "Monday, 7 October 2014".
        filtered_in(
            EN,
            "DateCheckFilter",
            "year:5 month:4 day:3 weekDay:1",
            vec![
                re_token("Monday|Mon|Tuesday|Friday"),
                lit(","),
                re_token(r"\d\d?(st|nd|rd|th)?"),
                re_token("October|August"),
                re_token(r"\d\d\d\d"),
            ],
            r"The date \3 \4 \5 is not a {day}, but a {realDay}.",
            vec![],
        )
    }

    fn texts(found: &[Diagnostic]) -> Vec<&str> {
        found
            .iter()
            .flat_map(|d| d.suggestions.iter().map(|s| s.replacement.as_str()))
            .collect()
    }

    #[test]
    fn english_date_check_suggests_the_weekday_or_the_day_with_its_suffix() {
        // en `DateCheckFilter` (v6.8): the examples of `EN_DATE_WEEKDAY`, run on 2014 as LT's tests
        // do. 7 October 2014 was a Tuesday.
        let matcher = IrMatcher::new(&[en_weekday_rule()]).with_clock(on(2014, 6, 1));
        let text = "IGD Convention - Monday, 7th October 2014";
        let found = weekday_hits(&matcher, text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].span.start..found[0].span.end], "Monday, 7th");
        assert_eq!(texts(&found), ["Tuesday, 7th", "Monday, 6th"]);
        assert_eq!(
            found[0].message,
            "The date 7th October 2014 is not a Monday, but a Tuesday."
        );
        // A numeric day stays numeric, and an abbreviation of the weekday is written out.
        let found = weekday_hits(&matcher, "IGD Convention - Mon, 7 October 2014");
        assert_eq!(texts(&found), ["Tuesday, 7", "Mon, 6"]);
        // The right weekday is left alone.
        assert_eq!(
            weekday_hits(&matcher, "IGD Convention - Tuesday, 7 October 2014"),
            []
        );
    }

    #[test]
    fn english_date_check_suggests_the_current_year_when_the_weekday_fits_it() {
        // "Friday, 15 August 2013": 15 August 2014 was a Friday (LT's example, correction "2014").
        let matcher = IrMatcher::new(&[en_weekday_rule()]).with_clock(on(2014, 6, 1));
        let text = "Friday, 15 August 2013";
        let found = weekday_hits(&matcher, text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].span.start..found[0].span.end], "2013");
        assert_eq!(texts(&found), ["2014"]);
        assert_eq!(
            found[0].message,
            "This date is wrong. Did you mean \"2014\"?"
        );
    }

    #[test]
    fn ordinal_suffix_filter_replaces_the_suggestion_with_the_right_suffix() {
        // `ORDINAL_NUMBER_SUFFIX`: pattern `([0-9]*)(11|12|13)(st|nd|rd)`, suggestion `\1`.
        let rule = filtered_in(
            EN,
            "OrdinalSuffixFilter",
            "ignored:ignored",
            vec![re_token("([0-9]*)(11|12|13)(st|nd|rd)")],
            "The suffix does not match the ordinal number.",
            vec![token_part(1)],
        );
        let matcher = IrMatcher::new(&[rule]);
        let found = weekday_hits(&matcher, "This was my 11nd try.");
        assert_eq!(texts(&found), ["11th"]);
        assert_eq!(
            texts(&weekday_hits(&matcher, "This was my 111st try.")),
            ["111th"]
        );
        assert_eq!(weekday_hits(&matcher, "This was my 11th try."), []);
    }

    #[test]
    fn adverb_filter_suggests_adjective_and_noun() {
        // `A_RB_NN`: `adverb:\2 noun:\3`, no suggestion of its own.
        let rule = filtered_in(
            EN,
            "AdverbFilter",
            r"adverb:\2 noun:\3",
            vec![
                re_token("an?|the"),
                re_token(r"\w+ly|fast"),
                re_token(r"\w+"),
            ],
            "You used an adverb ('\\2') instead of an adjective.",
            vec![],
        );
        let matcher = IrMatcher::new(&[rule]);
        let text = "It's a really solution.";
        let found = weekday_hits(&matcher, text);
        assert_eq!(texts(&found), ["real solution"]);
        assert_eq!(
            found[0].message,
            "You used an adverb ('really') instead of an adjective."
        );
        // An adverb that is its own adjective, or is not in the table, is reported without a fix.
        for text in ["It's a fast car.", "It's a masterly style."] {
            let found = weekday_hits(&matcher, text);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].suggestions, []);
        }
    }

    #[test]
    fn underline_spaces_filter_takes_in_the_spaces_beside_the_match() {
        // `DASH_RULE` marks a dash; `underlineSpaces:both`.
        let rule = filtered_in(
            "org.languagetool.rules",
            "UnderlineSpacesFilter",
            "underlineSpaces:both",
            vec![Construct::MarkerStart, lit("-"), Construct::MarkerEnd],
            "Dash.",
            vec![SugPart::Text("\u{2013}".to_owned())],
        );
        let matcher = IrMatcher::new(&[rule]);
        let text = "one - two";
        let found = weekday_hits(&matcher, text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].span.start..found[0].span.end], " - ");
        // No space beside it, nothing to take in.
        let text = "one-two";
        let found = weekday_hits(&matcher, text);
        assert_eq!(&text[found[0].span.start..found[0].span.end], "-");
    }

    #[test]
    fn date_check_filter_without_a_date_to_read_does_not_run() {
        let matcher = IrMatcher::new(&[weekday_rule()]).without_clock();
        assert_eq!(weekday_hits(&matcher, "Termin: Sonntag, 23.08.2014"), []);
    }

    #[test]
    fn regex_anti_pattern_filter_drops_matches_touching_an_antipattern() {
        // en CURRENCY: "5-10$" is a range, not a price written wrong.
        let rule = Rule {
            id: "CURRENCY".to_owned(),
            pattern: vec![
                Construct::Regexp {
                    pattern: r"([0-9]+)\$".to_owned(),
                    mark: None,
                    case_sensitive: true,
                },
                Construct::Opaque {
                    class: "org.languagetool.rules.patterns.RegexAntiPatternFilter".to_owned(),
                    args: r"antipatterns:[0-9][-–][0-9]{1,10}\$|zzz".to_owned(),
                },
            ],
            antipatterns: vec![],
            message: String::new(),
            suggestions: vec![suggest(vec![SugPart::Text("x".to_owned())])],
            priority: 0,
            picky: false,
            needs_suggestion: false,
        };
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(hits(&matcher, "I have 5$ for you"), 1);
        assert_eq!(hits(&matcher, "I have 5-10$ for you"), 0);
    }
}
