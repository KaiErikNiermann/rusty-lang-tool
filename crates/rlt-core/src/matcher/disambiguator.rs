//! Applying LT's `disambiguation.xml` rules to a tagged sentence.
//!
//! A port of `DisambiguationPatternRuleReplacer` (`languagetool-core/src/main/java/org/languagetool/
//! tagging/disambiguation/rules/`, v6.8). Each rule finds its matches with the same loop as a
//! grammar rule ([`super::scan`]) and changes the readings of the tokens it marks.

use std::collections::BTreeMap;
use std::sync::Arc;

use rlt_ir::{Construct, DisambigRule, NewReading, TagAction};

use super::multiword::Multiwords;
use super::scan::{Memo, Pattern, Scratch, Sentence, Target};
use super::{TextWords, compile_pattern, last_tokens, marker_token_range, uses_chunks};
use crate::disambig_filter::{DisambigFilter, FilterLexicons};
use crate::lookaround::TextRegex;
use crate::{Lexicon, PARA_END, Reading, SENT_END, Token};

/// Runs LanguageTool's `disambiguation.xml` rules over a tagged token sequence, narrowing or fixing
/// the readings the tagger gave before the L2 grammar matcher keys on them.
pub struct Disambiguator {
    /// The phrase lists marked before the rules run.
    multiwords: Vec<Multiwords>,
    rules: Vec<CompiledDisambig>,
    /// The taggers the rules' filters tag single words with.
    lexicons: FilterLexicons,
}

/// A disambiguation rule compiled for matching.
struct CompiledDisambig {
    /// The LT rule id, for tracing.
    id: String,
    /// The pattern, whose marked elements are the tokens the action changes.
    pattern: Pattern,
    /// The antipatterns, those without `chunk`/`chunk_re` constraints first.
    antipatterns: Vec<Pattern>,
    /// How many of `antipatterns` have no chunk constraint: the ones that apply to a sentence
    /// without chunk tags.
    chunk_free_antipatterns: usize,
    /// The pattern has a `chunk`/`chunk_re` constraint, so the rule runs only on a sentence that
    /// carries chunk tags. Without them it stays inert and its chunk-constrained antipatterns are
    /// left out, rather than either running unconstrained.
    needs_chunks: bool,
    /// The rule's `<filter>`, which may reject a match.
    filter: Option<DisambigFilter>,
    action: Action,
}

/// A compiled [`TagAction`].
enum Action {
    Replace(Vec<NewReading>),
    ReplaceTag(Option<String>),
    Select(TagSelector),
    Add(Vec<NewReading>),
    AddChunk(Vec<String>),
    Remove(Vec<NewReading>),
    RemoveTag(TextRegex),
    Filter(TagSelector),
    /// Per pattern element, the selector its `postag` makes.
    FilterAll(Vec<Option<TagSelector>>),
    Unify,
    Immunize,
    IgnoreSpelling,
}

/// Keeps the readings a `postag` selects (LT `MatchState.filterReadings` for a `<match>` without a
/// lemma, case conversion or `regexp_match`, which no `<disambig>` of LT's has).
struct TagSelector {
    postag: String,
    /// `postag_regexp`: the regex over whole tags, over any part of one, and what to replace that
    /// part with.
    regexp: Option<(TextRegex, TextRegex, Option<String>)>,
}

impl TagSelector {
    fn new(postag: &str, regexp: bool, replace: Option<&str>) -> Option<Self> {
        let regexp = if regexp {
            let find = crate::lookaround::compile(&crate::java_regex::translate(postag))?;
            let replace =
                replace.map(|r| crate::java_regex::translate_replacement(r, find.group_count()));
            Some((super::anchored_text(postag, false)?, find, replace))
        } else {
            None
        };
        Some(Self {
            postag: postag.to_owned(),
            regexp,
        })
    }

    /// Whether some reading of `token` has a tag it selects.
    fn selects_any(&self, token: &Token) -> bool {
        token.is_tagged()
            && match &self.regexp {
                Some((whole, _, _)) => token.tags().any(|t| whole.is_match(t)),
                None => token.has_tag(&self.postag),
            }
    }

    /// The readings of `token` whose tag matches, rewritten; where none does, all of them with
    /// `postag` itself as their tag.
    fn select(&self, token: &Token) -> Vec<Reading> {
        let mut kept: Vec<Reading> = match &self.regexp {
            Some((whole, find, replace)) => token
                .readings()
                .iter()
                .filter_map(|r| {
                    let tag = r.tag.as_deref().filter(|t| whole.is_match(t))?;
                    Some(Reading {
                        lemma: r.lemma.clone(),
                        tag: Some(
                            replace
                                .as_ref()
                                .map_or_else(|| tag.to_owned(), |to| find.replace_all(tag, to)),
                        ),
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        if kept.is_empty() {
            kept = self.with_postag(token);
        }
        let lemma = &token.readings()[0].lemma;
        for edge in [SENT_END, PARA_END] {
            if token.has_tag(edge) {
                kept.push(Reading {
                    lemma: lemma.clone(),
                    tag: Some(edge.to_owned()),
                });
            }
        }
        if kept.is_empty() {
            token.readings().to_vec()
        } else {
            kept
        }
    }

    /// `getNewToken`: one reading tagged `postag` for each reading with a tag, with the lemma of the
    /// last such reading that was already tagged so, or the first reading's.
    fn with_postag(&self, token: &Token) -> Vec<Reading> {
        let readings = token.readings();
        let mut lemma: Option<&String> = None;
        readings
            .iter()
            .filter(|r| r.tag.is_some())
            .map(|r| {
                if r.tag.as_ref() == Some(&self.postag) && r.lemma.is_some() {
                    lemma = r.lemma.as_ref();
                }
                if lemma.is_none_or(String::is_empty) {
                    lemma = readings[0].lemma.as_ref();
                }
                Reading {
                    lemma: lemma.cloned(),
                    tag: Some(self.postag.clone()),
                }
            })
            .collect()
    }
}

impl Disambiguator {
    /// Compile a set of disambiguation rules (skipping unsupported/unmatchable ones).
    #[must_use]
    pub fn new(rules: &[DisambigRule]) -> Self {
        Self {
            multiwords: Vec::new(),
            rules: crate::regex_cache::scoped(|| rules.iter().filter_map(compile).collect()),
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
    /// Returns an error if `bytes` is not a valid disambiguation artifact.
    pub fn from_rkyv_bytes(bytes: &[u8]) -> Result<Self, rkyv::rancor::Error> {
        use rkyv::rancor::{Error, Source};
        let rlt_ir::Disambiguation { multiwords, rules } = rlt_ir::deserialize_disambig(bytes)?;
        let lists = multiwords.into_iter().map(Multiwords::new);
        let multiwords = lists.collect::<Result<_, _>>().map_err(Error::new)?;
        Ok(Self {
            multiwords,
            ..Self::new(&rules)
        })
    }

    /// Number of compiled (applicable) rules.
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Mark the phrases of the lists, then apply every rule in order to one sentence. Rules run one
    /// after another, so a later rule sees earlier rules' edits, as in LT.
    pub fn disambiguate(&self, tokens: &mut [Token]) {
        for list in &self.multiwords {
            list.apply(tokens);
        }
        let words = TextWords::new(tokens);
        let chunked = tokens.first().is_some_and(|t| t.chunks.is_some());
        let mut scratch = Scratch::default();
        for rule in self.rules.iter().filter(|r| chunked || !r.needs_chunks) {
            let antipatterns = if chunked {
                &rule.antipatterns[..]
            } else {
                &rule.antipatterns[..rule.chunk_free_antipatterns]
            };
            rule.apply(antipatterns, &words, &self.lexicons, tokens, &mut scratch);
        }
    }
}

impl CompiledDisambig {
    /// Apply the rule to each of its matches, in order.
    ///
    /// LT matches on the token objects the sentence had when the rule started. An action that
    /// changes a token in place (adding or removing a reading, marking it) is seen by the matches
    /// after it; one that makes a new token is not, and a second one on the same token builds on the
    /// first.
    fn apply(
        &self,
        antipatterns: &[Pattern],
        words: &TextWords,
        lexicons: &FilterLexicons,
        tokens: &mut [Token],
        scratch: &mut Scratch,
    ) {
        let mut replaced: BTreeMap<usize, Token> = BTreeMap::new();
        let mut antipatterns = Antipatterns::new(antipatterns, words);
        let mut memo = Memo::default();
        for start in words.starts(&self.pattern) {
            let sentence = Sentence {
                tokens,
                synth: None,
                skip_immunized: false,
            };
            let found =
                sentence.match_from(&self.pattern, start, scratch, &mut memo, &mut |_| false);
            let Some(end) = found else {
                continue;
            };
            if self.filter.as_ref().is_some_and(|f| {
                let texts = |i: usize| tokens.get(i).map(|t| t.text.clone());
                !f.accepts(&texts, start, &last_tokens(&scratch.captures), lexicons)
            }) || antipatterns.suppress(tokens, start..end)
            {
                continue;
            }
            tracing::trace!(rule = %self.id, start, end, "disambiguation rule applies");
            let target = Target::of(self.pattern.marker, &scratch.captures, start);
            if self.action.in_place() {
                self.action.change(tokens, &target);
                memo = Memo::default();
            } else {
                for (i, readings) in self.action.readings(tokens, &replaced, &target, scratch) {
                    replaced
                        .entry(i)
                        .or_insert_with(|| tokens[i].clone())
                        .replace_readings(readings);
                }
            }
        }
        for (i, token) in replaced {
            tokens[i] = token;
        }
    }
}

impl Action {
    /// Whether LT changes the matched tokens themselves instead of replacing them.
    fn in_place(&self) -> bool {
        matches!(
            self,
            Self::Add(_)
                | Self::AddChunk(_)
                | Self::Remove(_)
                | Self::RemoveTag(_)
                | Self::Immunize
                | Self::IgnoreSpelling
        )
    }

    /// Apply an [`in_place`](Self::in_place) action.
    fn change(&self, tokens: &mut [Token], target: &Target) {
        let range = target.tokens(tokens.len());
        let tokens = &mut tokens[range];
        match self {
            // LT applies `<wd>`s only if there is one for each token.
            Self::Add(new) if new.len() == target.count => {
                for (token, wd) in tokens.iter_mut().zip(new) {
                    token.add_reading(reading_of(wd, token));
                }
            }
            Self::AddChunk(new) if new.len() == target.count => {
                for (token, chunk) in tokens.iter_mut().zip(new) {
                    crate::push_unique(token.chunks.get_or_insert_default(), chunk);
                }
            }
            Self::Remove(old) if old.len() == target.count => {
                for (token, wd) in tokens.iter_mut().zip(old) {
                    let same_text = wd.text.as_ref().is_none_or(|t| *t == token.text);
                    if same_text && wd != &NewReading::default() {
                        token.remove_readings(|r| {
                            (wd.lemma.is_none() || wd.lemma == r.lemma)
                                && (wd.tag.is_none() || wd.tag == r.tag)
                        });
                    }
                }
            }
            Self::RemoveTag(postag) => {
                if let Some(token) = tokens.first_mut() {
                    token.remove_readings(|r| r.tag.as_deref().is_some_and(|t| postag.is_match(t)));
                }
            }
            Self::Immunize => tokens.iter_mut().for_each(|t| t.immunized = true),
            Self::IgnoreSpelling => tokens.iter_mut().for_each(|t| t.ignore_spelling = true),
            _ => {}
        }
    }

    /// The new readings any other action gives the target's tokens. `replaced` holds the tokens
    /// earlier matches of the rule have replaced.
    fn readings(
        &self,
        tokens: &[Token],
        replaced: &BTreeMap<usize, Token>,
        target: &Target,
        scratch: &Scratch,
    ) -> Vec<(usize, Vec<Reading>)> {
        let range = target.tokens(tokens.len());
        let current = |i: usize| replaced.get(&i).unwrap_or(&tokens[i]);
        // `filter` and `replace` without `<wd>`s change one token, whatever the marker holds.
        let first = target.from.min(tokens.len().saturating_sub(1));
        match self {
            Self::Replace(new) if new.len() == target.count => range
                .zip(new)
                .map(|(i, wd)| (i, vec![reading_of(wd, current(i))]))
                .collect(),
            Self::ReplaceTag(postag) => {
                let token = current(first);
                vec![(first, vec![retagged(token, postag.as_ref())])]
            }
            Self::Select(selector) => vec![(first, selector.select(current(first)))],
            Self::Filter(selector) if selector.selects_any(current(first)) => {
                vec![(first, selector.select(current(first)))]
            }
            Self::FilterAll(selectors) => range
                .enumerate()
                .filter_map(|(n, i)| {
                    let element = target.element_of(n, &scratch.captures);
                    let selector = selectors.get(element)?.as_ref()?;
                    Some((i, selector.select(current(i))))
                })
                .collect(),
            Self::Unify if scratch.unified.len() == target.count => {
                range.zip(scratch.unified.iter().cloned()).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// The reading a `<wd>` stands for on `token`: without a lemma, its text is the lemma, and without a
/// text, the token's.
fn reading_of(wd: &NewReading, token: &Token) -> Reading {
    let lemma = wd.lemma.as_ref().or(wd.text.as_ref());
    Reading {
        lemma: Some(lemma.unwrap_or(&token.text).clone()),
        tag: wd.tag.clone(),
    }
}

/// `token`'s only reading after `<disambig postag="…"/>`: the lemma of its last reading already
/// tagged so, else its first reading's.
fn retagged(token: &Token, postag: Option<&String>) -> Reading {
    let readings = token.readings();
    let tagged = readings
        .iter()
        .rev()
        .filter(|r| r.tag.is_some() && r.tag.as_ref() == postag)
        .find_map(|r| r.lemma.as_ref())
        .filter(|l| !l.is_empty());
    Reading {
        lemma: tagged.or(readings[0].lemma.as_ref()).cloned(),
        tag: postag.cloned(),
    }
}

/// A disambiguation rule's antipatterns on one sentence.
struct Antipatterns<'a> {
    patterns: &'a [Pattern],
    words: &'a TextWords,
    /// Per pattern, the tokens it can start at, once the rule has matched somewhere: an action
    /// changes no words.
    starts: Vec<Vec<usize>>,
    scratch: Scratch,
}

impl<'a> Antipatterns<'a> {
    fn new(patterns: &'a [Pattern], words: &'a TextWords) -> Self {
        Self {
            patterns,
            words,
            starts: Vec::new(),
            scratch: Scratch::default(),
        }
    }

    /// Whether one of them keeps the rule from applying to its match `range` (`keepByDisambig`):
    /// the antipattern's marked text overlaps the match, or touches it.
    fn suppress(&mut self, tokens: &[Token], range: std::ops::Range<usize>) -> bool {
        if self.starts.is_empty() {
            self.starts = self.patterns.iter().map(|p| self.words.starts(p)).collect();
        }
        let (from, to) = (
            tokens[range.start].span.start,
            tokens[range.end - 1].span.end,
        );
        let sentence = Sentence {
            tokens,
            synth: None,
            skip_immunized: true,
        };
        self.patterns.iter().zip(&self.starts).any(|(p, starts)| {
            // A match that ends before the token next to `range`, or starts after the other one,
            // cannot touch it.
            let near = range
                .start
                .saturating_sub(p.reach.unwrap_or(range.start) + 1);
            let first = starts.partition_point(|&s| s < near);
            let last = starts.partition_point(|&s| s <= range.end);
            let mut memo = Memo::default();
            starts[first..last].iter().any(|&start| {
                sentence
                    .match_from(p, start, &mut self.scratch, &mut memo, &mut |_| false)
                    .is_some_and(|end| {
                        let (a, b) =
                            marker_token_range(p.marker, &self.scratch.captures, start, end);
                        let (a, b) = (tokens[a].span.start, tokens[b - 1].span.end);
                        a < b
                            && (a <= from && b >= from
                                || a <= to && b >= to
                                || a >= from && b <= to)
                    })
            })
        })
    }
}

/// Compile a [`DisambigRule`]; `None` if its action is unsupported or its pattern contains something
/// that cannot be matched.
fn compile(rule: &DisambigRule) -> Option<CompiledDisambig> {
    let action = compile_action(&rule.action, &rule.pattern)?;
    // A filter not ported leaves the rule inert rather than applying it unfiltered.
    let mut filter = None;
    for c in &rule.pattern {
        if let Construct::Opaque { class, args } = c {
            filter = Some(DisambigFilter::compile(class, args)?);
        }
    }
    // Drop (don't skip the rule for) any antipattern with an unmatchable construct: a missing
    // antipattern only costs precision, same policy as the grammar matcher.
    let (chunk_free, chunked): (Vec<_>, Vec<_>) = rule
        .antipatterns
        .iter()
        .filter_map(|ap| Some((uses_chunks(ap), compile_pattern(ap)?)))
        .partition(|(chunks, _)| !chunks);
    let chunk_free_antipatterns = chunk_free.len();
    Some(CompiledDisambig {
        id: rule.id.clone(),
        pattern: compile_pattern(&rule.pattern)?,
        antipatterns: chunk_free
            .into_iter()
            .chain(chunked)
            .map(|(_, ap)| ap)
            .collect(),
        chunk_free_antipatterns,
        needs_chunks: uses_chunks(&rule.pattern),
        filter,
        action,
    })
}

/// Compile a [`TagAction`] of a rule with `pattern`; `None` if it is unsupported or a postag regex
/// does not compile.
fn compile_action(action: &TagAction, pattern: &[Construct]) -> Option<Action> {
    Some(match action {
        TagAction::Replace(new) => Action::Replace(new.clone()),
        TagAction::ReplaceTag(postag) => Action::ReplaceTag(postag.clone()),
        TagAction::Select(s) => {
            Action::Select(TagSelector::new(&s.postag, s.regexp, s.replace.as_deref())?)
        }
        TagAction::Add(new) => Action::Add(new.clone()),
        TagAction::AddChunk(chunks) => Action::AddChunk(chunks.clone()),
        TagAction::Remove(old) => Action::Remove(old.clone()),
        // LT reads the `postag` of `remove`, `filter` and `filterall` as a regex whatever
        // `postag_regexp` says.
        TagAction::RemoveTag(postag) => Action::RemoveTag(super::anchored_text(postag, false)?),
        TagAction::Filter(postag) => Action::Filter(TagSelector::new(postag, true, None)?),
        TagAction::FilterAll => Action::FilterAll(
            pattern
                .iter()
                .filter_map(|c| match c {
                    Construct::Token(t) => Some(Some(t)),
                    Construct::RefToken(r) => Some(Some(&r.token)),
                    Construct::Or(ts) | Construct::And(ts) => Some(ts.first()),
                    _ => None,
                })
                .map(|t| {
                    let Some(postag) = t.and_then(|t| t.postag.as_deref()) else {
                        return Some(None);
                    };
                    TagSelector::new(postag, true, None).map(Some)
                })
                .collect::<Option<_>>()?,
        ),
        TagAction::Unify => Action::Unify,
        TagAction::Immunize => Action::Immunize,
        TagAction::IgnoreSpelling => Action::IgnoreSpelling,
        _ => return None, // TagAction::Unsupported (and any future variant)
    })
}

#[cfg(test)]
mod tests {
    use rlt_ir::{ChunkPat, TagSelect, TokenPat, UnifyFeature};

    use super::*;
    use crate::testing::{lit, tags, token};
    use crate::{SENT_END, Span};

    fn rule(pattern: Vec<Construct>, action: TagAction) -> DisambigRule {
        DisambigRule {
            id: "R".to_owned(),
            pattern,
            antipatterns: vec![],
            action,
        }
    }

    fn any() -> Construct {
        Construct::Token(TokenPat::default())
    }

    fn wd(lemma: Option<&str>, tag: &str) -> NewReading {
        NewReading {
            text: None,
            lemma: lemma.map(str::to_owned),
            tag: Some(tag.to_owned()),
        }
    }

    /// `tokens` one space apart.
    fn sentence(mut tokens: Vec<Token>) -> Vec<Token> {
        let mut start = 0;
        for t in &mut tokens {
            let end = start + t.text.len();
            t.span = Span { start, end };
            start = end + 1;
        }
        tokens
    }

    fn apply(rules: &[DisambigRule], tokens: Vec<Token>) -> Vec<Token> {
        let mut tokens = sentence(tokens);
        let dis = Disambiguator::new(rules);
        assert_eq!(dis.rule_count(), rules.len());
        dis.disambiguate(&mut tokens);
        tokens
    }

    /// The `(lemma, tag)` pairs of a token's readings.
    fn pairs(token: &Token) -> Vec<(Option<&str>, Option<&str>)> {
        token
            .readings()
            .iter()
            .map(|r| (r.lemma.as_deref(), r.tag.as_deref()))
            .collect()
    }

    #[test]
    fn word_actions_replace_add_and_remove_readings() {
        let walk = || vec![token("walks", &["NNS", "VBZ"], &["walk"])];
        let run = |action| apply(&[rule(vec![lit("walks")], action)], walk());
        // Without a lemma the token's text is the new reading's.
        let out = run(TagAction::Replace(vec![wd(None, "NNP")]));
        assert_eq!(pairs(&out[0]), [(Some("walks"), Some("NNP"))]);
        let out = run(TagAction::Add(vec![wd(Some("w"), "X")]));
        assert_eq!(tags(&out[0]), ["NNS", "VBZ", "X"]);
        let out = run(TagAction::Remove(vec![wd(None, "NNS")]));
        assert_eq!(tags(&out[0]), ["VBZ"]);
        let out = run(TagAction::Remove(vec![wd(Some("other"), "NNS")]));
        assert_eq!(tags(&out[0]), ["NNS", "VBZ"]);
        // One `<wd>` for each marked token, or none is applied.
        let out = run(TagAction::Replace(vec![wd(None, "A"), wd(None, "B")]));
        assert_eq!(tags(&out[0]), ["NNS", "VBZ"]);
    }

    #[test]
    fn tag_actions_change_the_first_marked_token() {
        let run = |action| {
            let marked = vec![
                lit("the"),
                Construct::MarkerStart,
                any(),
                any(),
                Construct::MarkerEnd,
            ];
            let tokens = vec![
                token("the", &["DT"], &["the"]),
                token("are", &["NN", "NN:U", "VBP"], &["are", "are", "be"]),
                token("dogs", &["NNS", "VBZ"], &["dog"]),
            ];
            let out = apply(&[rule(marked, action)], tokens);
            assert_eq!(tags(&out[2]), ["NNS", "VBZ"]);
            pairs(&out[1])
                .into_iter()
                .map(|(l, t)| format!("{}/{}", l.unwrap_or("-"), t.unwrap_or("-")))
                .collect::<Vec<_>>()
        };
        let postag = "NN.*".to_owned();
        assert_eq!(
            run(TagAction::Filter(postag.clone())),
            ["are/NN", "are/NN:U"]
        );
        assert_eq!(run(TagAction::RemoveTag(postag)), ["be/VBP"]);
        // A filter that no reading passes changes nothing.
        assert_eq!(run(TagAction::Filter("JJ".to_owned())).len(), 3);
        // The lemma is that of the reading already tagged so, or the first one's.
        let retag = |t: &str| run(TagAction::ReplaceTag(Some(t.to_owned())));
        assert_eq!(retag("VBP"), ["be/VBP"]);
        assert_eq!(retag("JJ"), ["are/JJ"]);
        let select = TagSelect {
            postag: "VB(.*)".to_owned(),
            regexp: true,
            replace: Some("V$1".to_owned()),
        };
        assert_eq!(run(TagAction::Select(select)), ["be/VP"]);
    }

    /// `filterall` filters each marked token by the `postag` of the element that matched it.
    #[test]
    fn filterall_filters_each_token_by_its_own_element() {
        let tagged = |tag: &str| {
            Construct::Token(TokenPat {
                postag: Some(tag.to_owned()),
                ..Default::default()
            })
        };
        let out = apply(
            &[rule(
                vec![tagged("DT"), any(), tagged("NN")],
                TagAction::FilterAll,
            )],
            vec![
                token("that", &["DT", "IN"], &["that"]),
                token("old", &["JJ", "NN"], &["old"]),
                token("walk", &["NN", "VB"], &["walk"]),
            ],
        );
        assert_eq!(tags(&out[0]), ["DT"]);
        assert_eq!(tags(&out[1]), ["JJ", "NN"]);
        assert_eq!(tags(&out[2]), ["NN"]);
    }

    #[test]
    fn unify_keeps_the_readings_that_agree() {
        let value = |tag: &str| {
            let test = TokenPat {
                postag: Some(format!(".*:{tag}")),
                postag_regexp: true,
                ..Default::default()
            };
            (tag.to_owned(), test)
        };
        let number = UnifyFeature {
            name: "number".to_owned(),
            values: vec![value("SIN"), value("PLU")],
        };
        let pattern = vec![
            Construct::UnifyStart {
                features: vec![number],
                negate: false,
            },
            any(),
            any(),
            Construct::UnifyEnd,
        ];
        let run = |second: &[&str]| {
            let first = token("die", &["ART:SIN", "ART:PLU"], &["der"]);
            let tokens = vec![first, token("x", second, &["x"])];
            let out = apply(&[rule(pattern.clone(), TagAction::Unify)], tokens);
            out.iter()
                .flat_map(|t| tags(t).into_iter().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(&["SUB:PLU"]), ["ART:PLU", "SUB:PLU"]);
        assert_eq!(
            run(&["SUB:SIN", "SUB:PLU"]),
            ["ART:SIN", "ART:PLU", "SUB:SIN", "SUB:PLU"]
        );
        // Nothing agrees: the rule does not match.
        assert_eq!(run(&["VER"]), ["ART:SIN", "ART:PLU", "VER"]);
    }

    #[test]
    fn the_end_of_the_sentence_survives_every_change() {
        for action in [
            TagAction::Replace(vec![wd(None, "X")]),
            TagAction::Filter("NN".to_owned()),
            TagAction::RemoveTag(".*".to_owned()),
        ] {
            let mut last = token("walk", &["NN", "VB"], &["walk"]);
            last.set_sentence_end();
            let out = apply(&[rule(vec![lit("walk")], action)], vec![last]);
            assert!(out[0].has_tag(SENT_END));
            assert!(!out[0].has_tag("VB"));
        }
    }

    /// de `EARL_GREY` immunizes two words; a later disambiguation rule still sees them.
    #[test]
    fn flags_do_not_hide_a_token_from_later_rules() {
        let words = || vec![lit("Earl"), lit("Grey")];
        let out = apply(
            &[
                rule(words(), TagAction::Immunize),
                rule(vec![lit("Grey")], TagAction::Add(vec![wd(None, "X")])),
                rule(vec![lit("Grey")], TagAction::IgnoreSpelling),
            ],
            vec![
                token("Earl", &[], &[]),
                token("Grey", &[], &[]),
                token("Tea", &[], &[]),
            ],
        );
        let flags: Vec<_> = out
            .iter()
            .map(|t| (t.immunized, t.ignore_spelling))
            .collect();
        assert_eq!(flags, [(true, false), (true, true), (false, false)]);
        assert_eq!(tags(&out[1]), ["X"]);
    }

    #[test]
    fn an_antipattern_overlapping_or_touching_the_match_suppresses_it() {
        let mut may = rule(vec![lit("May")], TagAction::Remove(vec![wd(None, "NNP")]));
        may.antipatterns = vec![vec![lit("in"), lit("May")]];
        let word = || token("May", &["NNP", "VB"], &["may"]);
        let alone = apply(std::slice::from_ref(&may), vec![word()]);
        assert_eq!(tags(&alone[0]), ["VB"]);
        let after_in = apply(&[may], vec![token("in", &["IN"], &["in"]), word()]);
        assert_eq!(tags(&after_in[1]), ["NNP", "VB"]);
    }

    #[test]
    fn chunk_constrained_rules_run_only_on_chunk_tagged_sentences() {
        let in_np = || {
            Construct::Token(TokenPat {
                text: Some("working".to_owned()),
                chunk: Some(Box::new(ChunkPat {
                    tag: "I-NP.*".to_owned(),
                    regexp: true,
                })),
                ..Default::default()
            })
        };
        let remove = |tag: &str| TagAction::Remove(vec![wd(None, tag)]);
        // The first rule's pattern needs a chunk, the second one's antipattern does.
        let mut suppressed = rule(vec![lit("working")], remove("JJ"));
        suppressed.antipatterns = vec![vec![in_np()]];
        let rules = [rule(vec![in_np()], remove("VBG")), suppressed];
        let run = |chunks: Option<&[&str]>| {
            let mut working = token("working", &["JJ", "VBG"], &["work"]);
            working.chunks = chunks.map(|c| c.iter().map(|&t| t.to_owned()).collect());
            let out = apply(&rules, vec![working]);
            tags(&out[0]).join(" ")
        };
        assert_eq!(run(None), "VBG");
        assert_eq!(run(Some(&["I-NP-singular"])), "JJ");
        assert_eq!(run(Some(&["B-VP"])), "VBG");
    }

    /// A region whose last element is left out does not end, so the next one starts on its values:
    /// a feature only the second has counts as having none, and nothing goes past their end.
    #[test]
    fn a_region_left_open_meets_one_with_more_features() {
        let feature = |tag: &str| UnifyFeature {
            name: tag.to_owned(),
            values: vec![(
                tag.to_owned(),
                TokenPat {
                    postag: Some(tag.to_owned()),
                    ..TokenPat::default()
                },
            )],
        };
        let start = |features| Construct::UnifyStart {
            features,
            negate: false,
        };
        let optional = Construct::Token(TokenPat {
            min: Some(0),
            ..match lit("absent") {
                Construct::Token(t) => t,
                _ => unreachable!("a literal is a token"),
            }
        });
        let pattern = vec![
            start(vec![feature("A")]),
            lit("a"),
            optional,
            Construct::UnifyEnd,
            start(vec![feature("A"), feature("B")]),
            lit("b"),
            lit("c"),
            Construct::UnifyEnd,
        ];
        let words = || {
            ["a", "b", "c"]
                .map(|w| token(w, &["A", "B"], &[w]))
                .to_vec()
        };
        let out = apply(&[rule(pattern, TagAction::Unify)], words());
        assert_eq!(out, sentence(words()));
    }
}
