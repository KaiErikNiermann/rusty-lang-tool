//! L2 — matching `rlt-ir` rules (compiled from *current* LanguageTool) over the token graph.
//!
//! This is the on-thesis differentiator: instead of nlprule's bundled v5.2 rules, it runs the
//! rules our converter compiled from LT v6.7. It is scored by the same example oracle as the
//! nlprule baseline, so the two are directly comparable.
//!
//! Scope: literal/regex/POS token matching with `inflected`, `negate`, `case_sensitive`,
//! `<exception>`s, `min`/`max`/`skip` quantifiers, `<or>`/`<and>` groups, `<marker>` spans,
//! `<antipattern>` suppression, rule-level `<regexp>` rules (matched over text), and suggestion
//! rendering — literal text + `<match no>`/`\N` token copies with case conversion and
//! `regexp_replace` transforms. `<phraseref>`s are inlined at convert time. Suggestions needing
//! morphological synthesis (`<match postag=…>`) are filled by a [`Synthesizer`] when the matcher is
//! given one; without it a `postag_replace` drops the suggestion and a plain `postag` copies the
//! matched surface. Rules left with an unsupported construct (`<unify>` — unused in English — or
//! `<filter>`) are skipped rather than matched wrong.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use regex::Regex;
use rlt_ir::{
    BackRef, Case, Construct, DisambigRule, ExceptionPat, ExceptionScope, RefToken, Rule, SugPart,
    Suggestion as IrSuggestion, TagAction, TokenPat,
};

use crate::clock::Clock;
use crate::date_filter::{CompiledFilter, Matched, Rewrite, Verdict};
use crate::disambig_filter::{DisambigFilter, FilterLexicons};
use crate::lookaround::{Groups, TextRegex};
use crate::synth::CompiledSynth;
use crate::{
    Analysis, Diagnostic, GrammarChecker, Lexicon, Source, Span, Suggestion, Synthesizer, Token,
};

/// Most failure marks one match attempt may keep (16 MB of `u32`).
const MAX_MEMO_SLOTS: usize = 1 << 22;

/// Cap for unbounded (`skip="-1"` / `max="-1"`) quantifiers, to bound backtracking.
const UNBOUNDED_CAP: usize = 64;

pub mod compound_rule;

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
            match rule.first_literal() {
                Some(word) => by_first_literal.entry(word).or_default().push(idx),
                None => match rule.index_clause() {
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

    fn diagnostics(&self, text: &str, tokens: &[Token]) -> Vec<Diagnostic> {
        let mut out: Vec<(usize, Diagnostic)> = Vec::new();
        let lower: Vec<String> = tokens
            .iter()
            .map(|t| crate::fold_case(&t.text).collect())
            .collect();
        // Reused across every (start, rule) pair so the capture slots and failure marks are not
        // reallocated for each of the thousands of rule attempts per token. Grammar rules do not
        // match immunized tokens.
        let mut scratch = MatchScratch {
            skip_immunized: true,
            ..MatchScratch::default()
        };
        // Per start position, each first-element test's outcome: 0 not run yet, 1 holds, 2 fails.
        let mut first_ok = vec![0u8; self.first_reps.len()];
        // A rule can only match a sentence that contains every word it requires, so it is tried
        // only at positions in such sentences: LT skips rules per sentence the same way
        // (`PatternRule.canBeIgnoredFor`), as it matches one sentence at a time. A match starting
        // in one sentence and needing a word of the next is one LT never makes. The rules tried
        // at each position stay in index order.
        for sentence in sentence_ranges(tokens) {
            let words = TextWords::from_lower(&lower[sentence.clone()]);
            self.sentence_diagnostics(
                text,
                tokens,
                &lower,
                sentence,
                &words,
                &mut scratch,
                &mut first_ok,
                &mut out,
            );
        }
        for rr in &self.regexp_rules {
            rr.diagnostics(text, &mut out);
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
        let mut seen = std::collections::HashSet::new();
        out.into_iter()
            .map(|(_, d)| d)
            .filter(|d| seen.insert((d.span, d.code.clone())))
            .collect()
    }

    /// The pattern rules' matches starting in the tokens `sentence` of `tokens`, appended to
    /// `out`; `words` are that sentence's words.
    ///
    /// A match may still run on past the sentence's end. Bounding it there (as LT, matching one
    /// sentence at a time, does) made 3 correct German examples fire on 2026-11-24: our segmenter
    /// splits after abbreviations LT does not split after ("v. u. Z."), and the antipatterns that
    /// spanned that false boundary stopped suppressing. It waits for segmentation parity.
    #[allow(clippy::too_many_arguments)] // the per-text state, reused across sentences
    fn sentence_diagnostics(
        &self,
        text: &str,
        tokens: &[Token],
        lower: &[String],
        sentence: std::ops::Range<usize>,
        words: &TextWords,
        scratch: &mut MatchScratch,
        first_ok: &mut [u8],
        out: &mut Vec<(usize, Diagnostic)>,
    ) {
        let synth = self.synthesizer.as_deref();
        let possible = |ri: &usize| words.allows(&self.rules[*ri].required);
        let mut general: Vec<usize> = words
            .present
            .iter()
            .filter_map(|w| self.general_by_word.get(w.as_str()))
            .flatten()
            .copied()
            .filter(possible)
            .chain(self.general.iter().copied())
            .collect();
        general.sort_unstable();
        general.dedup();
        for start in sentence {
            let key = &lower[start];
            first_ok.fill(0);
            let literal = self
                .by_first_literal
                .get(key)
                .map_or(&[][..], Vec::as_slice);
            for &ri in general
                .iter()
                .chain(literal.iter().filter(|ri| possible(ri)))
            {
                let rule = &self.rules[ri];
                // A rule whose first element must match here cannot start where its test fails;
                // the test is run once per start for all rules that share it.
                if let Some(g) = self.first_group[ri] {
                    if first_ok[g] == 0 {
                        let rep = &self.rules[self.first_reps[g]].elements[0];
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
                scratch.reset(&rule.elements, tokens, start);
                if let Some(end) = match_elements(&rule.elements, 0, tokens, start, scratch, synth)
                {
                    if suppressed(rule, tokens, start, end, synth) {
                        continue;
                    }
                    let verdict = match &rule.filter {
                        None => Verdict::Keep(Vec::new()),
                        Some(f) => {
                            let marker =
                                marker_token_range(rule.marker, &scratch.captures, start, end);
                            f.evaluate(&Matched {
                                tokens,
                                lasts: last_tokens(&scratch.captures),
                                today: self.clock.as_ref().and_then(|c| c.today()),
                                lexicon: self.lexicon.as_ref(),
                                range: start..end,
                                marker_start: marker.map_or(start, |(s, _)| s),
                                underlined: marker
                                    .and_then(|(s, e)| {
                                        text.get(tokens[s].span.start..tokens[e - 1].span.end)
                                    })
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
    fn grammar_diagnostics(&self, text: &str, analysis: &Analysis) -> Vec<Diagnostic> {
        self.diagnostics(text, &analysis.tokens)
    }
}

/// A compiled rule: pattern elements, the marker element-range, correction templates, and the
/// antipatterns that suppress it.
struct CompiledRule {
    id: String,
    /// [`rlt_ir::Rule::priority`].
    priority: i32,
    /// One more than the rule's index in the rule list: LT runs its rules in this order, after
    /// its Java rules (order 0).
    order: usize,
    /// Case-folded words a text needs for the rule to match: each clause needs one of its words
    /// among the text's tokens. See [`CompiledRule::required_words`].
    required: Vec<Vec<String>>,
    message: String,
    elements: Vec<Elem>,
    marker: Option<(usize, usize)>,
    /// Indexed like the IR rule's suggestions; `None` where a template cannot render.
    suggestions: Vec<Option<CompiledSuggestion>>,
    /// Antipattern element sequences; if any matches overlapping the rule's match, suppress it.
    antipatterns: Vec<Vec<Elem>>,
    /// Whether suggestions follow the matched text's case (see [`CaseAdjust`]).
    adjust_case: bool,
    /// The rule's `<filter>`, run on each match after the antipatterns.
    filter: Option<CompiledFilter>,
}

/// The case-folded surfaces of a text's (or a sentence's) tokens, as the required-word prefilter
/// reads them.
struct TextWords {
    /// Every folded surface, plus a spelling with `s` for each that has `ſ` (long s): a
    /// case-insensitive regex matches `ſ` where its word has `s`, which lower-casing does not give.
    present: HashSet<String>,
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
        let present = lower
            .iter()
            .cloned()
            .chain(
                lower
                    .iter()
                    .filter(|w| w.contains('ſ'))
                    .map(|w| w.replace('ſ', "s")),
            )
            .collect();
        Self { present }
    }

    /// Whether a rule with these required clauses ([`CompiledRule::required_words`]) can match:
    /// each clause has a word among the text's tokens.
    fn allows(&self, required: &[Vec<String>]) -> bool {
        required
            .iter()
            .all(|clause| clause.iter().any(|w| self.present.contains(w)))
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

/// A key equal for rules whose first element is the same token test, if that test decides whether
/// the rule can start at a position: the element must match at least once (`min >= 1`), so a
/// match starting at `k` needs `tokens[k]` to pass it, and it holds no back-reference, so the
/// outcome depends on the token alone. The key is the IR construct the element was compiled from
/// (elements map one to one onto the pattern's `Token`/`RefToken`/`Or`/`And` constructs), which
/// includes its quantifiers and exceptions.
fn first_test_key(ir: &Rule, rule: &CompiledRule) -> Option<String> {
    let first = rule.elements.first()?;
    if first.min == 0 || first.has_ref {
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
    /// Copy the Nth matched token's surface, apply the optional regex substitution, then `case`.
    Token {
        no: usize,
        case: Case,
        regex: Option<(TextRegex, String)>,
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

impl CompiledRule {
    /// What a text must contain for this rule to match anywhere in it, as clauses that each
    /// need one of their words: for every element that must match at least once, the words its
    /// un-negated, non-`inflected` constraints accept ([`TokenMatcher::words`]; each constraint
    /// of an `<and>`, the union over an `<or>` whose alternatives all have words).
    fn required_words(elements: &[Elem]) -> Vec<Vec<String>> {
        let words = |m: &TokenMatcher| {
            (!m.negate && !m.inflected)
                .then(|| m.words.clone())
                .flatten()
        };
        let mut clauses: Vec<Vec<String>> = elements
            .iter()
            .filter(|e| e.min >= 1)
            .flat_map(|e| match &e.matcher {
                Matcher::One(m) => words(m).into_iter().collect::<Vec<_>>(),
                Matcher::And(ms) => ms.iter().filter_map(words).collect(),
                Matcher::Or(ms) => ms
                    .iter()
                    .map(words)
                    .collect::<Option<Vec<_>>>()
                    .map(|alts| {
                        let mut all: Vec<String> = alts.into_iter().flatten().collect();
                        all.sort_unstable();
                        all.dedup();
                        all
                    })
                    .into_iter()
                    .collect(),
            })
            .collect();
        clauses.sort_unstable();
        clauses.dedup();
        clauses
    }

    /// The clause to index the rule by: the fewest words, then the longest shortest word (long
    /// words tend to be rare, so the rule is tried in fewest texts).
    fn index_clause(&self) -> Option<&[String]> {
        self.required
            .iter()
            .min_by_key(|c| (c.len(), std::cmp::Reverse(c.iter().map(String::len).min())))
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

/// One pattern element: a token matcher plus its `min`/`max`/`skip` quantifiers.
struct Elem {
    matcher: Matcher,
    min: usize,
    max: usize,
    skip: usize,
    /// The matcher holds a back-reference, so its outcome depends on the first matched token.
    has_ref: bool,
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
    test: TagMatch,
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

enum TagMatch {
    Literal(String),
    Regex(Arc<Regex>),
}

impl TagMatch {
    /// Whether this matcher accepts the POS `tag`.
    fn matches(&self, tag: &str) -> bool {
        match self {
            TagMatch::Literal(p) => p == tag,
            TagMatch::Regex(re) => re.is_match(tag),
        }
    }
}

/// Compile a rule, or `None` if it cannot be matched faithfully (unsupported construct, no
/// suggestions, empty pattern, or an uncompilable main regex).
fn compile_rule(r: &Rule, synthesis: bool) -> Option<CompiledRule> {
    // A `<filter>` we implement runs on the match; any other one makes the rule unmatchable.
    let mut filter = None;
    for c in &r.pattern {
        if let Construct::Opaque { class, args } = c {
            filter = Some(CompiledFilter::compile(class, args)?);
        }
    }
    // Compile suggestions up front (pre-compiling regex transforms); a rule with no renderable
    // suggestion cannot produce a correction, so skip it, unless its filter makes the suggestions.
    let suggestions = if r.suggestions.is_empty()
        && filter
            .as_ref()
            .is_some_and(CompiledFilter::supplies_suggestions)
    {
        Vec::new()
    } else {
        compile_suggestions(&r.suggestions, synthesis)?
    };
    let mut elements = Vec::new();
    let mut marker_start = None;
    let mut marker = None;
    for c in &r.pattern {
        match c {
            Construct::MarkerStart => marker_start = Some(elements.len()),
            Construct::MarkerEnd => marker = marker_start.map(|s| (s, elements.len())),
            Construct::Token(_) | Construct::RefToken(_) | Construct::Or(_) | Construct::And(_) => {
                elements.push(compile_construct(c)?);
            }
            Construct::Opaque { .. } => {} // compiled above
            // Unsupported (and any future construct) can't be matched faithfully — skip.
            _ => return None,
        }
    }
    if elements.is_empty() {
        return None;
    }
    // Compile antipatterns; drop (rather than skip the rule for) any that cannot be matched —
    // a missing antipattern only costs precision, whereas dropping the rule costs recall.
    let antipatterns = r
        .antipatterns
        .iter()
        .filter_map(|ap| compile_elements(ap))
        .collect();
    Some(CompiledRule {
        id: r.id.clone(),
        priority: r.priority,
        order: 0,
        required: CompiledRule::required_words(&elements),
        message: r.message.clone(),
        elements,
        marker,
        suggestions,
        antipatterns,
        adjust_case: preserves_case(&r.suggestions),
        filter,
    })
}

/// Pre-compile a rule's suggestion templates, or `None` if none render — a rule with no renderable
/// correction cannot produce a fix, so the caller skips it.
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
    compiled.iter().any(Option::is_some).then_some(compiled)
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
            } => {
                parts.push(compile_token_part(*no, *case, transform.as_ref())?);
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
                    parts.push(compile_token_part(*no, *case, transform.as_ref())?);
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

/// A copy of the Nth matched token's surface, with its `regexp_replace` compiled.
fn compile_token_part(
    no: usize,
    case: Case,
    transform: Option<&(String, String)>,
) -> Option<CompiledPart> {
    let regex = match transform {
        Some((m, r)) => {
            let re = crate::lookaround::compile(&crate::java_regex::translate(m))?;
            let rep = crate::java_regex::translate_replacement(r, re.group_count());
            Some((re, rep))
        }
        None => None,
    };
    Some(CompiledPart::Token { no, case, regex })
}

/// A compiled rule-level `<regexp>` rule, matched as a regex over the sentence text.
struct CompiledRegexpRule {
    id: String,
    /// [`rlt_ir::Rule::priority`].
    priority: i32,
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
    /// Append a diagnostic for each regex match over `text`.
    /// Each is paired with the rule's [`CompiledRegexpRule::order`].
    fn diagnostics(&self, text: &str, out: &mut Vec<(usize, Diagnostic)>) {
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
            let rendered: Vec<Vec<String>> = self
                .suggestions
                .iter()
                .map(|s| {
                    s.as_ref()
                        .and_then(|s| render_regexp_suggestion(s, &caps))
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
            if suggestions.is_empty() {
                continue;
            }
            out.push((
                self.order,
                Diagnostic {
                    span: Span {
                        start: m_start,
                        end: m_end,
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
            CompiledPart::Token { no, case, regex } => {
                // A group that took no part renders as "" (`RegexPatternRule`, v6.8 lines
                // 169-172); a number past the regex's groups has nothing to render.
                if *no >= caps.len() {
                    return None;
                }
                let surface = caps.get(*no).unwrap_or("");
                let transformed = match regex {
                    Some((re, rep)) => re.replace_all(surface, rep),
                    None => surface.to_owned(),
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

/// Compile a construct list (antipattern body) into matchable elements; `None` if it contains an
/// unsupported construct or an uncompilable regex (so it cannot suppress). Markers are ignored.
fn compile_elements(constructs: &[Construct]) -> Option<Vec<Elem>> {
    let mut elements = Vec::new();
    for c in constructs {
        match c {
            Construct::Token(_) | Construct::RefToken(_) | Construct::Or(_) | Construct::And(_) => {
                elements.push(compile_construct(c)?);
            }
            Construct::MarkerStart | Construct::MarkerEnd => {}
            _ => return None,
        }
    }
    (!elements.is_empty()).then_some(elements)
}

/// Compile a single-position construct (`<token>`/`<or>`/`<and>`) into an [`Elem`]; `None` if a
/// regex fails to compile. Group elements (`<or>`/`<and>`) occupy exactly one token position.
fn compile_construct(c: &Construct) -> Option<Elem> {
    let (matcher, quant) = match c {
        Construct::Token(t) => (Matcher::One(compile_token(t)?), Some(t)),
        Construct::RefToken(r) => (Matcher::One(compile_ref_token(r)?), Some(&r.token)),
        // An `<and>`/`<or>` group is its first token with the others attached
        // (`XMLRuleHandler`, v6.8 lines 628-638, which rejects quantifiers on the others), so the
        // first token's `min`/`max`/`skip` are the group's.
        Construct::Or(alts) => (
            Matcher::Or(alts.iter().map(compile_token).collect::<Option<_>>()?),
            alts.first(),
        ),
        Construct::And(alts) => (
            Matcher::And(alts.iter().map(compile_token).collect::<Option<_>>()?),
            alts.first(),
        ),
        _ => return None,
    };
    let (min, max, skip) = quant.map_or((1, 1, 0), quantifiers);
    let has_ref =
        matches!(&matcher, Matcher::One(m) if matches!(m.text, Some(TextMatch::BackRef(_))));
    Some(Elem {
        matcher,
        min,
        max,
        skip,
        has_ref,
    })
}

/// The `min`/`max`/`skip` quantifiers of a token (unbounded `-1` capped at [`UNBOUNDED_CAP`]).
fn quantifiers(t: &TokenPat) -> (usize, usize, usize) {
    let min = usize::try_from(t.min.unwrap_or(1)).unwrap_or(1);
    let max = match t.max {
        Some(-1) => UNBOUNDED_CAP,
        Some(m) => usize::try_from(m).unwrap_or(1).max(min),
        None => min.max(1),
    };
    let skip = match t.skip {
        Some(-1) => UNBOUNDED_CAP,
        Some(s) => usize::try_from(s).unwrap_or(0),
        None => 0,
    };
    (min, max, skip)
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
            test: if c.regexp {
                TagMatch::Regex(anchored(&c.tag, false)?)
            } else {
                TagMatch::Literal(c.tag.clone())
            },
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
        Some(p) if postag_regexp => Some(TagMatch::Regex(anchored(p, false)?)),
        Some(p) => Some(TagMatch::Literal(p.to_owned())),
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
    /// Whether this position-matcher accepts `tokens[k]`.
    fn matches(&self, tokens: &[Token], k: usize, ctx: &RefCtx<'_>) -> bool {
        match self {
            Matcher::One(m) => m.matches(tokens, k, ctx) && m.chunk_holds(&tokens[k]),
            Matcher::Or(ms) => {
                ms.iter().any(|m| m.matches(tokens, k, ctx))
                    && ms.first().is_none_or(|m| m.chunk_holds(&tokens[k]))
            }
            Matcher::And(ms) => {
                ms.iter().all(|m| m.matches(tokens, k, ctx))
                    && ms.first().is_none_or(|m| m.chunk_holds(&tokens[k]))
                    && ms.iter().skip(1).all(|m| m.chunk_literal_holds(&tokens[k]))
            }
        }
    }
}

/// Which readings of a token a test sees.
///
/// LT tests a `scope="next"` exception against only the first reading of the next token when the
/// element has no skip, and against every reading of the token after a skip
/// (`AbstractPatternRulePerformer.java:181-189` at v6.8). A [`Token`] keeps its tags and lemmas as
/// two deduplicated lists in reading order, so the first reading is the first tag and lemma.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Readings {
    All,
    First,
}

impl Readings {
    fn of(self, token: &Token) -> (&[String], &[String]) {
        match self {
            Readings::All => (&token.lemmas, &token.tags),
            Readings::First => (
                &token.lemmas[..token.lemmas.len().min(1)],
                &token.tags[..token.tags.len().min(1)],
            ),
        }
    }
}

impl Matcher {
    /// `scope="next"` exceptions of every constraint in this position, tested against `token`.
    fn blocks_next(&self, tokens: &[Token], k: usize, readings: Readings) -> bool {
        match self {
            Matcher::One(m) => m.blocks_next(tokens, k, readings),
            Matcher::Or(ms) | Matcher::And(ms) => {
                ms.iter().any(|m| m.blocks_next(tokens, k, readings))
            }
        }
    }
}

impl TokenMatcher {
    /// Whether this matcher accepts `tokens[k]` (applying the spacebefore constraint, negation, and
    /// exceptions).
    fn matches(&self, tokens: &[Token], k: usize, ctx: &RefCtx<'_>) -> bool {
        if let Some(want) = self.space_before {
            if has_space_before(tokens, k) != want {
                return false;
            }
        }
        let token = &tokens[k];
        if !self.constraint(token, tokens, ctx) {
            return false;
        }
        // Disqualified if any exception matches: `current` ones against this token, `previous` ones
        // against the token before it. `next` ones are applied by `match_elements`, see
        // `blocks_next`.
        !self.exceptions.iter().any(|e| match e.scope {
            ExceptionScope::Current => e.exception_hits(tokens, k, Readings::All),
            ExceptionScope::Previous => k > 0 && e.exception_hits(tokens, k - 1, Readings::All),
            ExceptionScope::Next => false,
        })
    }

    /// The chunk test of an element's first token (LT `AbstractPatternRulePerformer.testAllReadings`,
    /// v6.8 lines 246-254): $(\exists c \in \text{chunks}: \text{test}(c)) \oplus \text{negate}$.
    /// The first token of an `<or>`/`<and>` group carries the group's test; an `<or>`'s other
    /// tokens' chunk tags are never read. Holds when the token has no chunk information.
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

    /// Whether this matcher, used as an exception, hits `tokens[k]` (with its `spacebefore`).
    fn exception_hits(&self, tokens: &[Token], k: usize, readings: Readings) -> bool {
        self.space_before
            .is_none_or(|want| has_space_before(tokens, k) == want)
            && self.constraint_on(&tokens[k], readings, tokens, &RefCtx::NONE)
    }

    /// Whether `token` matches one of this matcher's `scope="next"` exceptions (see
    /// `match_elements` for which tokens and readings that is tested against).
    fn blocks_next(&self, tokens: &[Token], k: usize, readings: Readings) -> bool {
        self.exceptions
            .iter()
            .any(|e| e.scope == ExceptionScope::Next && e.exception_hits(tokens, k, readings))
    }

    /// The text and POS constraint with `negate`/`negate_pos`, ignoring exceptions. As in LT's
    /// `PatternToken.isMatched`,
    /// $(\text{text\_ok} \oplus \text{negate}) \land (\text{tag\_ok} \oplus \text{negate\_pos})$,
    /// and a negated token without text matches nothing.
    fn constraint(&self, token: &Token, tokens: &[Token], ctx: &RefCtx<'_>) -> bool {
        self.constraint_on(token, Readings::All, tokens, ctx)
    }

    /// [`Self::constraint`] on the given readings of `token`.
    fn constraint_on(
        &self,
        token: &Token,
        readings: Readings,
        tokens: &[Token],
        ctx: &RefCtx<'_>,
    ) -> bool {
        let (lemmas, tags) = readings.of(token);
        // LT's `PatternToken.getTestToken`: `inflected` tests the lemma, falling back to the surface
        // form for a reading without one; literal and regex text alike.
        let surface = std::slice::from_ref(&token.text);
        let subjects = if self.inflected && !lemmas.is_empty() {
            lemmas
        } else {
            surface
        };
        // LT evaluates each reading on its own, so a negated lemma test holds if any lemma differs.
        let text_ok = match &self.text {
            None => !self.negate,
            Some(TextMatch::BackRef(b)) => {
                let text = b.resolve(tokens, ctx);
                if text.is_empty() {
                    !self.negate // LT sets no text test for an empty string
                } else {
                    subjects.iter().any(|s| b.accepts(&text, s, self.negate))
                }
            }
            Some(TextMatch::Regex(re)) => subjects.iter().any(|s| re.is_match(s) != self.negate),
            Some(TextMatch::Literal {
                value,
                case_sensitive,
            }) => subjects
                .iter()
                .any(|s| eq(s, value, *case_sensitive) != self.negate),
        };
        // `negate_pos` flips the POS test per reading; an untagged token is one reading without a
        // tag, which a POS test fails (so a negated one passes). Without `postag` LT's POS test
        // holds, so `negate_pos` alone matches nothing.
        let tag_ok = match &self.postag {
            None => !self.negate_pos,
            Some(_) if tags.is_empty() => self.negate_pos,
            Some(p) => tags.iter().any(|t| p.matches(t) != self.negate_pos),
        };
        text_ok && tag_ok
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

/// Scratch state for matching one pattern from one start token: each element's captured token
/// range, and the `(element, token)` pairs already known not to lead to a match.
///
/// Whether `elements[ei..]` can match from token `ti` depends only on `ei` and `ti` (elements test
/// token content, and a back-reference reads the first captured token, which is the same on every
/// path unless the first element is optional), so a pair that failed once fails again.
/// Remembering failures bounds a match attempt to (elements × reachable tokens) calls; without it,
/// `k` skipping elements cost on the order of `n^k` on text where each keeps matching.
#[derive(Default)]
struct MatchScratch {
    captures: Vec<Option<(usize, usize)>>,
    /// No element matches a token with [`Token::immunized`] set: true for grammar rules, whose
    /// matcher checks this (`PatternRuleMatcher.testAllReadings`, LT v6.8, line 110); false for
    /// disambiguation rules and anti-patterns, whose matcher does not.
    skip_immunized: bool,
    /// `failed[(ei * width + (ti - start)) * first_dim + first_slot] == stamp` marks a known
    /// failure for this attempt.
    failed: Vec<u32>,
    /// Whether failures are remembered at all (not when the table would be unreasonably large).
    memoize: bool,
    /// 1, or `width + 1` when the outcome also depends on the first captured token: a
    /// back-reference whose first element is optional can see a different first token on another
    /// path, so the failure is keyed by it too (slot 0: nothing captured yet).
    first_dim: usize,
    /// Test hook: remember nothing, to show what the memoization saves.
    #[cfg(test)]
    no_memo: bool,
    stamp: u32,
    start: usize,
    width: usize,
    /// `match_elements` calls made, for tests that bound the work without timing it.
    #[cfg(test)]
    steps: u64,
}

impl MatchScratch {
    /// Prepare to match `elements` from token `start` of `tokens`.
    fn reset(&mut self, elements: &[Elem], tokens: &[Token], start: usize) {
        self.captures.clear();
        self.captures.resize(elements.len(), None);
        // The furthest token a match can reach: every element at its longest run and skip.
        let reach: usize = elements.iter().map(|e| e.max + e.skip).sum();
        self.start = start;
        self.width = reach.min(tokens.len().saturating_sub(start)) + 1;
        let keyed =
            elements.iter().any(|e| e.has_ref) && elements.first().is_some_and(|e| e.min == 0);
        self.first_dim = if keyed { self.width + 1 } else { 1 };
        let needed = elements.len() * self.width * self.first_dim;
        // A pattern this wide (never seen in LT's grammars) is matched without memoization
        // rather than with a table of tens of megabytes.
        self.memoize = needed <= MAX_MEMO_SLOTS;
        #[cfg(test)]
        {
            self.memoize &= !self.no_memo;
        }
        if self.memoize && self.failed.len() < needed {
            self.failed.resize(needed, 0);
        }
        // A new stamp invalidates every earlier mark without clearing the buffer.
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.failed.fill(0);
            self.stamp = 1;
        }
    }

    /// The failure slot for element `ei` at token `ti`, given what the elements before it captured.
    fn slot(&self, ei: usize, ti: usize) -> Option<usize> {
        if !self.memoize {
            return None;
        }
        let rel = ti.checked_sub(self.start)?;
        let first = if self.first_dim == 1 {
            0
        } else {
            let first = self.captures[..ei].iter().flatten().next().map(|c| c.0);
            first.map_or(0, |f| f - self.start + 1)
        };
        (rel < self.width && first < self.first_dim)
            .then_some((ei * self.width + rel) * self.first_dim + first)
    }

    fn known_failure(&self, ei: usize, ti: usize) -> bool {
        self.slot(ei, ti)
            .is_some_and(|i| self.failed[i] == self.stamp)
    }

    fn mark_failure(&mut self, ei: usize, ti: usize) {
        if let Some(i) = self.slot(ei, ti) {
            self.failed[i] = self.stamp;
        }
    }
}

/// Backtracking match of `elements[ei..]` against `tokens[ti..]`; returns the end token index on
/// success and records each element's captured token range in `scratch.captures`. Pairs that
/// failed before in this attempt are skipped (see [`MatchScratch`]); the first match found is the
/// same as without that, since only failures are remembered.
fn match_elements(
    elements: &[Elem],
    ei: usize,
    tokens: &[Token],
    ti: usize,
    scratch: &mut MatchScratch,
    synth: Option<&dyn Synthesizer>,
) -> Option<usize> {
    #[cfg(test)]
    {
        scratch.steps += 1;
    }
    if ei == elements.len() {
        return Some(ti);
    }
    if scratch.known_failure(ei, ti) {
        return None;
    }
    let elem = &elements[ei];
    // LT's `firstMatchToken`: the first token any earlier element captured.
    let ctx = RefCtx {
        first: if elem.has_ref {
            scratch.captures[..ei].iter().flatten().next().map(|c| c.0)
        } else {
            None
        },
        synth,
    };
    let remaining = tokens.len() - ti;
    let max = elem.max.min(remaining);
    // `scope="next"` exceptions are checked where LT v6.8 checks them
    // (`AbstractPatternRulePerformer.testAllReadings`): when the previous element has no `skip`,
    // against the token right after this one, also for the last element of a pattern; and when this
    // element has a `skip`, against every token the skip passes over and the next element's
    // candidate. An element without `skip` that follows one with `skip` is not checked at all.
    let prev_skip = ei.checked_sub(1).map_or(0, |p| elements[p].skip);

    // LT cannot end a match on an optional element that matched nothing: the element is tried at the
    // next token and the attempt fails if it does not match there; only a later element that matches
    // lets it be skipped (`AbstractPatternRulePerformer.matchFrom`, v6.8, lines 111-125 and 154).
    // So the last element needs at least one token.
    let min = if ei + 1 == elements.len() {
        elem.min.max(1)
    } else {
        elem.min
    };
    for count in min..=max {
        if count > 0
            && !(ti..ti + count).all(|k| {
                !(scratch.skip_immunized && tokens[k].immunized)
                    && elem.matcher.matches(tokens, k, &ctx)
            })
        {
            break; // contiguous run broken — larger counts cannot match either
        }
        if count > 0
            && ti + 1 < tokens.len()
            && prev_skip == 0
            && elem.matcher.blocks_next(tokens, ti + 1, Readings::First)
        {
            break; // depends only on `ti`, so larger counts are blocked too
        }
        scratch.captures[ei] = (count > 0).then_some((ti, ti + count));
        let base = ti + count;
        let skip_end = (base + elem.skip).min(tokens.len());
        for next in base..=skip_end {
            if elem.skip > 0
                && next < tokens.len()
                && elem.matcher.blocks_next(tokens, next, Readings::All)
            {
                break;
            }
            if let Some(end) = match_elements(elements, ei + 1, tokens, next, scratch, synth) {
                return Some(end);
            }
        }
    }
    scratch.captures[ei] = None;
    scratch.mark_failure(ei, ti);
    None
}

/// Whether any of `antipatterns` matches a token range overlapping `[start, end)` — the LT suppression
/// rule, shared by the grammar matcher and the disambiguator.
fn antipatterns_suppress(
    antipatterns: &[Vec<Elem>],
    tokens: &[Token],
    start: usize,
    end: usize,
    synth: Option<&dyn Synthesizer>,
) -> bool {
    let mut scratch = MatchScratch::default();
    antipatterns.iter().any(|ap| {
        // Overlap requires the antipattern to start before the rule match ends, and to end after
        // it starts. A match from `from` ends by `from + reach` (every element at its longest run
        // and skip, the bound `MatchScratch::reset` uses), so it must start after
        // `start - reach`. Trying every position from the text's start instead made long texts
        // quadratic (64 000 characters took 4.5 s, 2026-11-24).
        let reach: usize = ap.iter().map(|e| e.max + e.skip).sum();
        (start.saturating_sub(reach)..end).any(|from| {
            scratch.reset(ap, tokens, from);
            matches!(
                match_elements(ap, 0, tokens, from, &mut scratch, synth),
                Some(stop) if stop > from && start < stop
            )
        })
    })
}

/// Whether any of `rule`'s antipatterns suppresses its match `[start, end)`.
fn suppressed(
    rule: &CompiledRule,
    tokens: &[Token],
    start: usize,
    end: usize,
    synth: Option<&dyn Synthesizer>,
) -> bool {
    antipatterns_suppress(&rule.antipatterns, tokens, start, end, synth)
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
            crate::capitalize_first(&suggestion)
        } else {
            suggestion
        }
    }
}

/// For a filter: the index of the last token each element matched, running over the elements (see
/// [`Matched::lasts`]).
fn last_tokens(captures: &[Option<(usize, usize)>]) -> Vec<Option<usize>> {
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
    captures: &[Option<(usize, usize)>],
    vocab: Vocabulary<'_>,
    verdict: Verdict,
) -> Option<Diagnostic> {
    let (mtok_start, mtok_end) = marker_token_range(rule.marker, captures, start, end)?;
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
    let message = |subst: &[(&str, String)]| {
        substitute(
            &render_message(&rule.message, &rendered, |n| {
                captured_surface(n, text, tokens, captures)
            }),
            subst,
        )
    };
    if let Verdict::Replace(rep) = verdict {
        if rep.suggestions.is_empty() {
            return None;
        }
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
        Verdict::Rewrite(edit) => rewrite(edit, text, span, suggestions),
        _ => (span, suggestions),
    };
    if suggestions.is_empty() {
        return None;
    }
    Some(Diagnostic {
        span,
        code: rule.id.clone(),
        message: message(subst),
        suggestions,
        source: Source::Grammar,
        priority: rule.priority,
    })
}

/// Apply a filter's [`Rewrite`] to a rendered match; the message is not touched, as in LT.
fn rewrite(
    edit: &Rewrite,
    text: &str,
    span: Span,
    suggestions: Vec<Suggestion>,
) -> (Span, Vec<Suggestion>) {
    let only = |replacement: String| vec![Suggestion { replacement }];
    match edit {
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
                .apply(suggestions.into_iter().map(|s| s.replacement).collect())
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
            let out = crate::find_suggestions::finish(found, rendered, original);
            (
                span,
                out.into_iter()
                    .map(|replacement| Suggestion { replacement })
                    .collect(),
            )
        }
    }
}

/// The text of the token(s) captured by the `no`-th (1-based) pattern element, or `None` if that
/// element matched nothing: one token's own text, or the source span of several. Shared by suggestion
/// and message rendering.
fn captured_surface(
    no: usize,
    text: &str,
    tokens: &[Token],
    captures: &[Option<(usize, usize)>],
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

/// Token-index range `[start, end)` the diagnostic span covers: the marked elements' captures, or
/// the whole match when there is no `<marker>`.
fn marker_token_range(
    marker: Option<(usize, usize)>,
    captures: &[Option<(usize, usize)>],
    start: usize,
    end: usize,
) -> Option<(usize, usize)> {
    let Some((mi_start, mi_end)) = marker else {
        return (end > start).then_some((start, end));
    };
    let mut lo = usize::MAX;
    let mut hi = 0;
    for cap in captures.iter().take(mi_end).skip(mi_start).flatten() {
        lo = lo.min(cap.0);
        hi = hi.max(cap.1);
    }
    (hi > lo).then_some((lo, hi))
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
    captures: &[Option<(usize, usize)>],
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
            CompiledPart::Token { no, case, regex } => {
                let Some(surface) = captured_surface(*no, text, tokens, captures) else {
                    return Vec::new();
                };
                let transformed = match regex {
                    Some((re, rep)) => re.replace_all(&surface, rep),
                    None => surface.clone(),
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
    captures: &[Option<(usize, usize)>],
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
fn is_unmatched_optional(no: usize, captures: &[Option<(usize, usize)>]) -> bool {
    no.checked_sub(1)
        .and_then(|i| captures.get(i))
        .is_some_and(Option::is_none)
}

/// The capture slot a 1-based reference `no` reads. LT clamps a reference past the pattern's last
/// element to that element (`PatternRuleMatcher.formatMatches`, v6.8 line 284:
/// `l <= Math.min(j, positions.length - 1)`), for `\N` and `<match no>` alike.
fn capture_index(no: usize, captures: &[Option<(usize, usize)>]) -> Option<usize> {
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
fn captured_token<'t>(
    no: usize,
    tokens: &'t [Token],
    captures: &[Option<(usize, usize)>],
) -> Option<&'t Token> {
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
        Case::StartUpper => crate::capitalize_first(s),
        Case::StartLower => crate::lowercase_first(s),
        Case::FirstUpper => crate::capitalize_first(&s.to_lowercase()),
        Case::Preserve if sample.chars().next().is_some_and(char::is_uppercase) => {
            if sample.chars().any(char::is_lowercase) {
                crate::capitalize_first(s)
            } else {
                s.to_uppercase()
            }
        }
        Case::Keep | Case::Preserve => s.to_owned(),
    }
}

// ---- Disambiguation: applying disambiguation.xml tag-actions over a tagged token sequence --------

/// Runs LanguageTool's `disambiguation.xml` rules over a tagged token sequence, mutating tags/lemmas
/// to narrow or fix the raw-lexicon analyses before the L2 grammar matcher keys on them. Reuses the
/// exact pattern-matching engine the grammar matcher uses.
pub struct Disambiguator {
    rules: Vec<CompiledDisambig>,
    /// The taggers the rules' filters tag single words with.
    lexicons: FilterLexicons,
}

/// A disambiguation rule compiled for matching: pattern elements, the marked element range (the
/// tokens the action mutates), the antipatterns that suppress it, and the action.
struct CompiledDisambig {
    /// The LT rule id, for tracing.
    id: String,
    elements: Vec<Elem>,
    /// Words a text needs for the rule to match ([`CompiledRule::required_words`]). Actions change
    /// only tags and lemmas, never a token's text, so this holds throughout disambiguation.
    required: Vec<Vec<String>>,
    marker: Option<(usize, usize)>,
    /// The antipatterns, those without `chunk`/`chunk_re` constraints first.
    antipatterns: Vec<Vec<Elem>>,
    /// How many of `antipatterns` have no chunk constraint: the ones that apply to a sentence
    /// without chunk tags.
    chunk_free_antipatterns: usize,
    /// The pattern has a `chunk`/`chunk_re` constraint, so the rule runs only on a sentence that
    /// carries chunk tags. Without them it stays inert and its chunk-constrained antipatterns are
    /// left out, rather than either running unconstrained.
    needs_chunks: bool,
    /// The rule's `<filter>`, which may reject a match.
    filter: Option<DisambigFilter>,
    action: CompiledAction,
}

/// A compiled [`TagAction`]: postag/lemma edits applied to a matched token's flattened tag/lemma
/// lists, or its immunization.
enum CompiledAction {
    Replace {
        postags: Vec<String>,
        lemmas: Vec<String>,
    },
    Add {
        postags: Vec<String>,
        lemmas: Vec<String>,
    },
    Remove {
        tags: Vec<TagMatch>,
        lemmas: Vec<String>,
    },
    Filter {
        tags: Vec<TagMatch>,
    },
    /// Set [`Token::immunized`].
    Immunize,
}

impl Disambiguator {
    /// Compile a set of disambiguation rules (skipping unsupported/unmatchable ones).
    #[must_use]
    pub fn new(rules: &[DisambigRule]) -> Self {
        Self {
            rules: crate::regex_cache::scoped(|| {
                rules.iter().filter_map(compile_disambig).collect()
            }),
            lexicons: FilterLexicons::default(),
        }
    }

    /// Give the rules' filters the language's own tagger (`PartialPosTagFilter`), as single-word
    /// lookups. Without it those rules never apply.
    pub fn set_lexicon(&mut self, own: Arc<dyn Lexicon>) {
        self.lexicons.own = Some(own);
    }

    /// Whether some rule's filter needs LT's en-US tagger ([`set_english_lexicon`](Self::set_english_lexicon)).
    #[must_use]
    pub fn needs_english(&self) -> bool {
        self.rules
            .iter()
            .any(|r| matches!(r.filter, Some(DisambigFilter::IsEnglishWord { .. })))
    }

    /// Give the rules' filters LT's en-US tagger (`IsEnglishWordFilter`, used by de, fr and es).
    /// Without it those rules never apply, as in LT without English.
    pub fn set_english_lexicon(&mut self, english: Arc<dyn Lexicon>) {
        self.lexicons.english = Some(english);
    }

    /// Compile from the rkyv artifact produced by the converter.
    ///
    /// # Errors
    /// Returns an error if `bytes` is not a valid archived `Vec<DisambigRule>`.
    pub fn from_rkyv_bytes(bytes: &[u8]) -> Result<Self, rkyv::rancor::Error> {
        Ok(Self::new(&rlt_ir::deserialize_disambig(bytes)?))
    }

    /// Number of compiled (applicable) rules.
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Apply every rule in order, mutating `tokens`' tags/lemmas. Rules run sequentially, so a later
    /// rule sees earlier rules' edits — matching LanguageTool's pipeline.
    pub fn disambiguate(&self, tokens: &mut [Token]) {
        let words = TextWords::new(tokens);
        let chunked = tokens.first().is_some_and(|t| t.chunks.is_some());
        for rule in self
            .rules
            .iter()
            .filter(|r| (chunked || !r.needs_chunks) && words.allows(&r.required))
        {
            let antipatterns = if chunked {
                &rule.antipatterns[..]
            } else {
                &rule.antipatterns[..rule.chunk_free_antipatterns]
            };
            apply_disambig_rule(rule, antipatterns, &self.lexicons, tokens);
        }
    }
}

/// Scan `tokens` for every (non-overlapping) match of `rule`, then apply its action to each match's
/// marked tokens. Matches are collected before mutating so the scan can borrow `tokens` immutably.
fn apply_disambig_rule(
    rule: &CompiledDisambig,
    antipatterns: &[Vec<Elem>],
    lexicons: &FilterLexicons,
    tokens: &mut [Token],
) {
    let mut hits: Vec<(usize, usize)> = Vec::new();
    let mut scratch = MatchScratch::default();
    let mut ti = 0;
    while ti < tokens.len() {
        scratch.reset(&rule.elements, tokens, ti);
        match match_elements(&rule.elements, 0, tokens, ti, &mut scratch, None) {
            Some(end) if end > ti => {
                let rejected = || {
                    rule.filter.as_ref().is_some_and(|f| {
                        let texts = |i: usize| tokens.get(i).map(|t| t.text.clone());
                        !f.accepts(&texts, ti, &last_tokens(&scratch.captures), lexicons)
                    })
                };
                if antipatterns_suppress(antipatterns, tokens, ti, end, None) || rejected() {
                    ti += 1; // suppressed here — let a later, non-excluded position match
                } else {
                    if let Some(range) = marker_token_range(rule.marker, &scratch.captures, ti, end)
                    {
                        hits.push(range);
                    }
                    ti = end; // non-overlapping: resume past this match
                }
            }
            _ => ti += 1,
        }
    }
    for (start, end) in hits {
        tracing::trace!(rule = %rule.id, start, end, "disambiguation rule applies");
        // LT's FILTER acts on the first marked token only (`fromPos`); the other actions on all.
        let end = if matches!(rule.action, CompiledAction::Filter { .. }) {
            start + 1
        } else {
            end
        };
        for token in &mut tokens[start..end] {
            apply_action(&rule.action, token);
        }
    }
}

/// Apply one compiled action to a single token's flattened tag/lemma lists.
fn apply_action(action: &CompiledAction, token: &mut Token) {
    match action {
        CompiledAction::Replace { postags, lemmas } => {
            // Soft replace: when the target reading is already among the token's analyses, narrow to
            // it (the rule's intent — pick the right reading); when it is absent, *add* it rather than
            // clobber. Hard-clobbering craters recall when a replace rule over-fires on the
            // over-generated raw lexicon, destroying tags later grammar rules need.
            if !postags.is_empty() {
                if postags.iter().any(|p| token.tags.contains(p)) {
                    token.tags.retain(|t| postags.contains(t));
                } else {
                    for p in postags {
                        crate::push_unique(&mut token.tags, p);
                    }
                }
            }
            if !lemmas.is_empty() {
                if lemmas.iter().any(|l| token.lemmas.contains(l)) {
                    token.lemmas.retain(|l| lemmas.contains(l));
                } else {
                    for l in lemmas {
                        crate::push_unique(&mut token.lemmas, l);
                    }
                }
            }
        }
        CompiledAction::Add { postags, lemmas } => {
            for p in postags {
                crate::push_unique(&mut token.tags, p);
            }
            for l in lemmas {
                crate::push_unique(&mut token.lemmas, l);
            }
        }
        CompiledAction::Remove { tags, lemmas } => {
            token.tags.retain(|t| !tags.iter().any(|m| m.matches(t)));
            if !lemmas.is_empty() {
                token.lemmas.retain(|l| !lemmas.iter().any(|rm| rm == l));
            }
        }
        CompiledAction::Immunize => token.immunized = true,
        CompiledAction::Filter { tags } => {
            // LT only filters when some reading matches; otherwise the token is left as it is.
            if token.tags.iter().any(|t| tags.iter().any(|m| m.matches(t))) {
                token.tags.retain(|t| tags.iter().any(|m| m.matches(t)));
            }
        }
    }
}

/// Compile a [`DisambigRule`] for matching; `None` if its action is unsupported or its pattern
/// contains an unmatchable construct.
fn compile_disambig(r: &DisambigRule) -> Option<CompiledDisambig> {
    let action = compile_action(&r.action)?;
    let mut filter = None;
    let mut elements = Vec::new();
    let mut marker_start = None;
    let mut marker = None;
    for c in &r.pattern {
        match c {
            Construct::MarkerStart => marker_start = Some(elements.len()),
            Construct::MarkerEnd => marker = marker_start.map(|s| (s, elements.len())),
            Construct::Token(_) | Construct::RefToken(_) | Construct::Or(_) | Construct::And(_) => {
                elements.push(compile_construct(c)?);
            }
            // A filter not ported leaves the rule inert rather than applying it unfiltered.
            Construct::Opaque { class, args } => {
                filter = Some(DisambigFilter::compile(class, args)?);
            }
            _ => return None,
        }
    }
    // Drop (don't skip the rule for) any antipattern with an unmatchable construct — a missing
    // antipattern only costs precision, same policy as the grammar matcher.
    let (chunk_free, chunked): (Vec<_>, Vec<_>) = r
        .antipatterns
        .iter()
        .filter_map(|ap| Some((uses_chunks(ap), compile_elements(ap)?)))
        .partition(|(chunks, _)| !chunks);
    let chunk_free_antipatterns = chunk_free.len();
    let antipatterns = chunk_free
        .into_iter()
        .chain(chunked)
        .map(|(_, ap)| ap)
        .collect();
    (!elements.is_empty()).then_some(CompiledDisambig {
        id: r.id.clone(),
        required: CompiledRule::required_words(&elements),
        elements,
        marker,
        antipatterns,
        chunk_free_antipatterns,
        needs_chunks: uses_chunks(&r.pattern),
        filter,
        action,
    })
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

/// Compile a [`TagAction`] into a [`CompiledAction`]; `None` if unsupported or a postag regex fails.
fn compile_action(a: &TagAction) -> Option<CompiledAction> {
    let tag_matches = |postags: &[String], regexp: bool| -> Option<Vec<TagMatch>> {
        postags
            .iter()
            .map(|p| {
                if regexp {
                    Some(TagMatch::Regex(anchored(p, false)?))
                } else {
                    Some(TagMatch::Literal(p.clone()))
                }
            })
            .collect()
    };
    Some(match a {
        TagAction::Replace { postags, lemmas } => CompiledAction::Replace {
            postags: postags.clone(),
            lemmas: lemmas.clone(),
        },
        TagAction::Add { postags, lemmas } => CompiledAction::Add {
            postags: postags.clone(),
            lemmas: lemmas.clone(),
        },
        TagAction::Remove {
            postags,
            lemmas,
            postag_regexp,
        } => CompiledAction::Remove {
            tags: tag_matches(postags, *postag_regexp)?,
            lemmas: lemmas.clone(),
        },
        TagAction::Filter {
            postags,
            postag_regexp,
        } => CompiledAction::Filter {
            tags: tag_matches(postags, *postag_regexp)?,
        },
        TagAction::Immunize => CompiledAction::Immunize,
        _ => return None, // TagAction::Unsupported (and any future variant)
    })
}

#[cfg(test)]
mod tests {
    use rlt_ir::TokenPat;

    use super::*;
    use crate::clock::{Date, FixedClock};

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
                text: raw.to_owned(),
                span: Span {
                    start,
                    end: start + raw.len(),
                },
                tags: tags.iter().map(|s| (*s).to_owned()).collect(),
                lemmas: lemmas.iter().map(|s| (*s).to_owned()).collect(),
                chunks: None,
                immunized: false,
            });
        }
        Analysis { tokens }
    }

    fn lit(word: &str) -> Construct {
        Construct::Token(TokenPat {
            text: Some(word.to_owned()),
            ..Default::default()
        })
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
        let tok = |s: usize, e: usize| Token {
            text: String::new(),
            span: Span { start: s, end: e },
            tags: Vec::new(),
            lemmas: Vec::new(),
            chunks: None,
            immunized: false,
        };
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

    #[test]
    fn chunk_constrained_disambiguation_runs_only_on_chunk_tagged_sentences() {
        use rlt_ir::{ChunkPat, DisambigRule, TagAction};

        let in_np = |word: &str| {
            Construct::Token(TokenPat {
                text: Some(word.to_owned()),
                chunk: Some(Box::new(ChunkPat {
                    tag: "I-NP.*".to_owned(),
                    regexp: true,
                })),
                ..Default::default()
            })
        };
        let remove = |tag: &str| TagAction::Remove {
            postags: vec![tag.to_owned()],
            lemmas: vec![],
            postag_regexp: false,
        };
        let dis = Disambiguator::new(&[
            // Pattern needs a chunk: inert without chunk tags.
            DisambigRule {
                id: "P".to_owned(),
                pattern: vec![in_np("working")],
                antipatterns: vec![],
                action: remove("VBG"),
            },
            // Chunk-constrained antipattern: left out without chunk tags.
            DisambigRule {
                id: "A".to_owned(),
                pattern: vec![lit("working")],
                antipatterns: vec![vec![in_np("working")]],
                action: remove("JJ"),
            },
        ]);
        let sentence = |chunks: Option<&[&str]>| {
            vec![
                Token {
                    chunks: chunks.map(|_| Vec::new()),
                    ..Default::default()
                },
                Token {
                    text: "working".to_owned(),
                    tags: vec!["JJ".to_owned(), "VBG".to_owned()],
                    chunks: chunks.map(|c| c.iter().map(|&t| t.to_owned()).collect()),
                    ..Default::default()
                },
            ]
        };
        let tags = |mut s: Vec<Token>| {
            dis.disambiguate(&mut s);
            s.swap_remove(1).tags
        };
        // No chunker: P does not run, A runs without its antipattern.
        assert_eq!(tags(sentence(None)), ["VBG"]);
        // In a noun phrase: P removes VBG, A's antipattern suppresses it.
        assert_eq!(tags(sentence(Some(&["I-NP-singular"]))), ["JJ"]);
        // Outside one: P does not match, A runs.
        assert_eq!(tags(sentence(Some(&["B-VP"]))), ["VBG"]);
    }

    #[test]
    fn immunized_tokens_match_no_grammar_rule_but_later_disambiguation_rules() {
        use rlt_ir::{DisambigRule, TagAction};

        // de disambiguation.xml EARL_GREY immunizes "Earl Grey"; a later rule still sees the
        // tokens (DisambiguationPatternRuleReplacer has no immunization check), grammar rules do
        // not (PatternRuleMatcher.testAllReadings, LT v6.8, line 110).
        let dis = Disambiguator::new(&[
            DisambigRule {
                id: "EARL_GREY".to_owned(),
                pattern: vec![lit("Earl"), lit("Grey")],
                antipatterns: vec![],
                action: TagAction::Immunize,
            },
            DisambigRule {
                id: "LATER".to_owned(),
                pattern: vec![lit("Grey")],
                antipatterns: vec![],
                action: TagAction::Add {
                    postags: vec!["X".to_owned()],
                    lemmas: vec![],
                },
            },
        ]);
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
        dis.disambiguate(&mut analysis.tokens);
        let flags: Vec<bool> = analysis.tokens.iter().map(|t| t.immunized).collect();
        assert_eq!(flags, [true, true, false]);
        assert_eq!(analysis.tokens[1].tags, ["X"]);
        assert_eq!(codes(&analysis), ["TEA"]);
    }

    #[test]
    fn disambiguator_applies_remove_add_filter_and_soft_replace() {
        use rlt_ir::{DisambigRule, TagAction};

        let tok = |text: &str, tags: &[&str]| Token {
            text: text.to_owned(),
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        };
        let rule = |id: &str, word: &str, action: TagAction| DisambigRule {
            id: id.to_owned(),
            pattern: vec![lit(word)],
            antipatterns: vec![],
            action,
        };
        let dis = Disambiguator::new(&[
            // remove NNS from the verb "gives"
            rule(
                "R",
                "gives",
                TagAction::Remove {
                    postags: vec!["NNS".to_owned()],
                    lemmas: vec![],
                    postag_regexp: false,
                },
            ),
            // add PCT to a comma
            rule(
                "A",
                ",",
                TagAction::Add {
                    postags: vec!["PCT".to_owned()],
                    lemmas: vec![],
                },
            ),
            // soft-replace: "or" narrows to CC (present) — JJ/NN:U dropped
            rule(
                "S",
                "or",
                TagAction::Replace {
                    postags: vec!["CC".to_owned()],
                    lemmas: vec![],
                },
            ),
            // soft-replace where target absent → added, not clobbered
            rule(
                "S2",
                "10",
                TagAction::Replace {
                    postags: vec!["CD".to_owned()],
                    lemmas: vec![],
                },
            ),
        ]);

        let mut tokens = vec![
            tok("gives", &["NNS", "VBZ"]),
            tok(",", &[]),
            tok("or", &["CC", "JJ", "NN:U"]),
            tok("10", &["FOO"]),
        ];
        dis.disambiguate(&mut tokens);
        assert_eq!(tokens[0].tags, vec!["VBZ"], "NNS removed");
        assert_eq!(tokens[1].tags, vec!["PCT"], "PCT added");
        assert_eq!(tokens[2].tags, vec!["CC"], "narrowed to the present target");
        assert_eq!(
            tokens[3].tags,
            vec!["FOO", "CD"],
            "target absent → added, not clobbered"
        );
    }

    #[test]
    fn disambiguator_filter_keeps_matching_readings_on_first_marked_token() {
        use rlt_ir::{DisambigRule, TagAction};

        let tok = |text: &str, tags: &[&str]| Token {
            text: text.to_owned(),
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        };
        let any = || {
            Construct::Token(TokenPat {
                text: Some(".*".to_owned()),
                regexp: true,
                ..Default::default()
            })
        };
        let dis = Disambiguator::new(&[DisambigRule {
            id: "F".to_owned(),
            pattern: vec![
                lit("the"),
                Construct::MarkerStart,
                any(),
                any(),
                Construct::MarkerEnd,
            ],
            antipatterns: vec![],
            action: TagAction::Filter {
                postags: vec!["NN.*".to_owned()],
                postag_regexp: true,
            },
        }]);
        let mut tokens = vec![
            tok("the", &["DT"]),
            tok("are", &["NN", "VBP"]),
            tok("dogs", &["NNS", "VBZ"]),
        ];
        dis.disambiguate(&mut tokens);
        assert_eq!(
            tokens[1].tags,
            vec!["NN"],
            "filtered to the matching reading"
        );
        assert_eq!(
            tokens[2].tags,
            vec!["NNS", "VBZ"],
            "only the first marked token"
        );

        let mut no_match = vec![tok("the", &["DT"]), tok("go", &["VB"]), tok("x", &[])];
        dis.disambiguate(&mut no_match);
        assert_eq!(
            no_match[1].tags,
            vec!["VB"],
            "no matching reading: left as it is"
        );
    }

    #[test]
    fn disambiguator_antipattern_suppresses_in_excluded_context() {
        use rlt_ir::{DisambigRule, TagAction};

        let tok = |text: &str, tags: &[&str]| Token {
            text: text.to_owned(),
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        };
        // Remove NNP from "May" — but NOT when preceded by "in" (the antipattern context).
        let dis = Disambiguator::new(&[DisambigRule {
            id: "MAY".to_owned(),
            pattern: vec![lit("May")],
            antipatterns: vec![vec![lit("in"), lit("May")]],
            action: TagAction::Remove {
                postags: vec!["NNP".to_owned()],
                lemmas: vec![],
                postag_regexp: false,
            },
        }]);

        let mut alone = vec![tok("May", &["NNP", "VB"])];
        dis.disambiguate(&mut alone);
        assert_eq!(
            alone[0].tags,
            vec!["VB"],
            "rule applies outside the antipattern context"
        );

        let mut ctx = vec![tok("in", &["IN"]), tok("May", &["NNP", "VB"])];
        dis.disambiguate(&mut ctx);
        assert_eq!(
            ctx[1].tags,
            vec!["NNP", "VB"],
            "antipattern context suppresses the action"
        );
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
            }])],
            priority: 0,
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
        let elements = compile_elements(&pattern).expect("compiles");
        assert_eq!(
            CompiledRule::required_words(&elements),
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

    #[test]
    #[cfg_attr(miri, ignore = "a work-bound test; tens of minutes under miri")]
    fn skip_patterns_do_bounded_work() {
        let pattern: Vec<Construct> = (0..4)
            .map(|_| {
                Construct::Token(TokenPat {
                    text: Some("a".to_owned()),
                    skip: Some(-1),
                    ..Default::default()
                })
            })
            .chain([lit("z")])
            .collect();
        let elements = compile_elements(&pattern).expect("compiles");
        let n = 300;
        let words = vec!["a"; n].join(" ");
        let tokens = plain(&words).tokens;
        let mut scratch = MatchScratch::default();
        for start in 0..n {
            scratch.reset(&elements, &tokens, start);
            assert_eq!(
                match_elements(&elements, 0, &tokens, start, &mut scratch, None),
                None
            );
        }
        let reach: usize = elements.iter().map(|e| e.max + e.skip).sum();
        let bound = n * (elements.len() + 1) * (reach + 1) * (UNBOUNDED_CAP + 2);
        // Without memoization this pattern takes on the order of n^4 / 24 (~3e8) calls here.
        assert!(
            scratch.steps <= bound as u64,
            "{} calls, more than the memoized bound {bound}",
            scratch.steps
        );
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
        // <or>: only the first token's chunk counts.
        let or = |first, second| {
            Construct::Or(vec![
                tok(Some("its"), false, first),
                tok(Some("its"), false, second),
            ])
        };
        assert!(fires(or(None, chunk("B-VP", false)), Some(&["O"])));
        assert!(!fires(or(chunk("B-VP", false), None), Some(&["O"])));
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
        };
        let matcher = IrMatcher::new(&[rule]);
        let token = |text: &str, at: usize| Token {
            text: text.to_owned(),
            span: Span {
                start: at,
                end: at + text.len(),
            },
            tags: vec![],
            lemmas: vec![],
            chunks: None,
            immunized: false,
        };
        let sentence_start = |at: usize| Token {
            tags: vec!["SENT_START".to_owned()],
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
            }])],
            priority: 0,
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
                }])],
                priority: 0,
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
                },
            ])],
            priority: 0,
        };
        let matcher = IrMatcher::new(&[rule]);
        let text = "I have 50 dollars left";
        // Regexp rules match over text, not tokens, so the token graph is irrelevant.
        let diags = matcher.grammar_diagnostics(text, &Analysis { tokens: vec![] });
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(diags[0].suggestions[0].replacement, "$50");
        assert_eq!(&text[diags[0].span.start..diags[0].span.end], "50 dollars");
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
                },
            ])],
            priority: 0,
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
            }])],
            priority: 0,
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
            }])],
            priority: 0,
        };
        let matcher = IrMatcher::new(&[optional]);
        assert_eq!(replacements(&matcher, "dog", &analysis), [] as [String; 0]);
    }

    /// A back-reference behind an optional first element still gets the bounded work of
    /// `skip_patterns_do_bounded_work`: failures are remembered per first captured token.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "a work-bound test that runs the n^4 unmemoized search on purpose; hours under miri"
    )]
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
        let elements = compile_elements(&pattern).expect("compiles");
        let n = 60;
        let tokens = plain(&vec!["a"; n].join(" ")).tokens;
        let steps = |no_memo: bool| {
            let mut scratch = MatchScratch {
                no_memo,
                ..Default::default()
            };
            for start in 0..n {
                scratch.reset(&elements, &tokens, start);
                assert_eq!(
                    match_elements(&elements, 0, &tokens, start, &mut scratch, None),
                    None
                );
            }
            scratch.steps
        };
        let reach: usize = elements.iter().map(|e| e.max + e.skip).sum();
        let bound = n * (elements.len() + 1) * (reach + 1) * (UNBOUNDED_CAP + 2) * (n + 1);
        let (memoized, plain_steps) = (steps(false), steps(true));
        assert!(memoized <= bound as u64, "{memoized} calls, bound {bound}");
        // Without remembering failures the work grows with the n^4 ways to place the skips.
        assert!(
            plain_steps > 10 * memoized,
            "{plain_steps} unmemoized vs {memoized} memoized calls"
        );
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
                },
                SugPart::Text(" ".to_owned()),
                SugPart::Token {
                    no: 2,
                    case: Case::Keep,
                    transform: None,
                },
            ])],
            priority: 0,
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
                Token {
                    text: (*p).to_owned(),
                    span: Span { start, end: at },
                    tags: vec![],
                    lemmas: vec![],
                    chunks: None,
                    immunized: false,
                }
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
        // An adverb that is its own adjective, or is not in the table, gives no correction.
        assert_eq!(weekday_hits(&matcher, "It's a fast car."), []);
        assert_eq!(weekday_hits(&matcher, "It's a masterly style."), []);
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
        };
        let matcher = IrMatcher::new(&[rule]);
        assert_eq!(hits(&matcher, "I have 5$ for you"), 1);
        assert_eq!(hits(&matcher, "I have 5-10$ for you"), 0);
    }
}
