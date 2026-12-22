//! `<unify>`: whether the tokens of a match agree in features such as number, case and gender, and
//! which of their readings do.
//!
//! A port of LT's `Unifier` (`languagetool-core/src/main/java/org/languagetool/rules/patterns/
//! Unifier.java`, v6.8) and of the part of `AbstractPatternRulePerformer.testUnification` that drives
//! it. It keeps LT's steps rather than restating them as "some value is shared by all tokens",
//! because LT's answer differs from that in corner cases: a neutral first token takes the place of
//! the first set of readings, and a feature none of the kept values has counts as agreeing.

use rlt_ir::UnifyFeature;

use super::{RefCtx, TokenMatcher, compile_token};
use crate::{Reading, Token};

/// What a pattern element does in a `<unify>`.
pub(super) struct Role {
    pub(super) features: std::sync::Arc<Vec<Feature>>,
    /// Inside `<unify-ignore>`: the token need not agree.
    pub(super) neutral: bool,
    /// The region's last element, where its outcome is decided.
    pub(super) last: bool,
    /// `negate="yes"`, on the last element: the match stands only if the tokens do not agree.
    pub(super) negated: bool,
}

/// A feature, as the token tests of the values a rule compares.
pub(super) struct Feature {
    values: Vec<TokenMatcher>,
}

/// The most values a feature may have (LT's have at most 6): they are kept as a bit set.
const MAX_VALUES: usize = 64;

/// Compile a `<unify>`'s features; `None` if a value's test does not compile, or there are too many.
pub(super) fn compile_features(features: &[UnifyFeature]) -> Option<Vec<Feature>> {
    features
        .iter()
        .map(|f| {
            let values: Vec<TokenMatcher> = f
                .values
                .iter()
                .map(|(_, token)| compile_token(token))
                .collect::<Option<_>>()?;
            (values.len() <= MAX_VALUES).then_some(Feature { values })
        })
        .collect()
}

impl Feature {
    /// The values `reading` of `token` has.
    fn values_of(&self, token: &Token, reading: &Reading) -> u64 {
        self.values
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.constraint_on(token, std::slice::from_ref(reading), &[], &RefCtx::NONE)
            })
            .fold(0, |set, (i, _)| set | 1 << i)
    }
}

/// The readings of the tokens an element was tested on that passed its test, for each time it was
/// tested: a token and the indices of its readings.
pub(super) type Candidates = Vec<(usize, Vec<usize>)>;

/// One element's part of a match, as [`unify`] reads it.
pub(super) struct Member<'a> {
    pub(super) role: &'a Role,
    pub(super) candidates: &'a Candidates,
    /// The tokens a neutral element matched.
    pub(super) neutral: &'a [usize],
}

/// Whether a match's tokens agree as its `<unify>` regions ask, with the readings of the last
/// region's tokens that do (LT `testUnification`). `None` if they do not.
pub(super) fn unify<'a>(
    tokens: &[Token],
    members: impl Iterator<Item = Member<'a>>,
) -> Option<Vec<Vec<Reading>>> {
    let mut agreeing = Vec::new();
    let mut unifier = Unifier::new(tokens);
    for m in members {
        if !m.neutral.is_empty() {
            for &t in m.neutral {
                unifier.add_neutral(t);
            }
            continue;
        }
        for (i, (token, readings)) in m.candidates.iter().enumerate() {
            let mut agrees = false;
            for (n, &r) in readings.iter().enumerate() {
                let last = n + 1 == readings.len();
                agrees |= unifier.is_unified((*token, r), &m.role.features, last);
            }
            if m.role.negated && agrees {
                return None;
            }
            if m.role.last && i + 1 == m.candidates.len() {
                if !agrees && !m.role.negated {
                    return None;
                }
                agreeing = unifier
                    .unified_readings(m.role.features.len())
                    .unwrap_or_default();
                unifier = Unifier::new(tokens);
            }
        }
    }
    Some(agreeing)
}

/// The feature values of one reading, kept as they are narrowed down to those shared with the
/// tokens after it. A feature it has no entry for (`None`) is not the same as one with no value left
/// (`Some(0)`): LT counts the first as agreeing.
#[derive(Default, Clone)]
struct Values {
    neutral: bool,
    of: Vec<Option<u64>>,
}

/// A reading: its token's index and its own.
type At = (usize, usize);

/// LT's `Unifier`, for one region. Lists of values refer to [`Unifier::values`] by index, since LT
/// narrows the first token's through two lists that share them.
struct Unifier<'t> {
    tokens: &'t [Token],
    values: Vec<Values>,
    /// `tokSequence`: per token, the readings that agree so far.
    sequence: Vec<Vec<At>>,
    /// `tokSequenceEquivalences`: per token and reading, its values.
    sequence_values: Vec<Vec<usize>>,
    /// `equivalencesMatched`: the first token's readings' values.
    first_values: Vec<usize>,
    /// `equivalencesToBeKept`.
    kept: Vec<Option<u64>>,
    readings_counter: usize,
    /// `inUnification`: the first token is done.
    past_first: bool,
    /// `uniMatched`: a reading of the current token agrees.
    matched: bool,
}

impl<'t> Unifier<'t> {
    fn new(tokens: &'t [Token]) -> Self {
        Self {
            tokens,
            values: Vec::new(),
            sequence: Vec::new(),
            sequence_values: Vec::new(),
            first_values: Vec::new(),
            kept: Vec::new(),
            readings_counter: 1,
            past_first: false,
            matched: false,
        }
    }

    fn reading(&self, at: At) -> &'t Reading {
        &self.tokens[at.0].readings()[at.1]
    }

    /// `AnalyzedTokenReadings.addReading`: a last reading without a tag is replaced.
    fn push(&self, readings: &mut Vec<At>, at: At) {
        if readings
            .last()
            .is_some_and(|&last| self.reading(last).tag.is_none())
        {
            readings.pop();
        }
        readings.push(at);
    }

    fn add_values(&mut self, values: Values) -> usize {
        self.values.push(values);
        self.values.len() - 1
    }

    /// `addNeutralElement`.
    fn add_neutral(&mut self, token: usize) {
        let readings = self.tokens[token].readings().len();
        let values = self.add_values(Values {
            neutral: true,
            of: Vec::new(),
        });
        self.sequence
            .push((0..readings).map(|r| (token, r)).collect());
        self.sequence_values.push(vec![values; readings]);
        self.readings_counter += 1;
    }

    /// `isUnified`: take in one reading of the current token, its `last` one or not; whether the
    /// tokens so far agree.
    fn is_unified(&mut self, at: At, features: &[Feature], last: bool) -> bool {
        if !self.past_first {
            self.take_first(at, features);
            if last {
                self.past_first = true;
            }
            return true;
        }
        self.matched |= !self.first_values.is_empty() && self.check_next(at, features);
        let matched = self.matched;
        if last {
            self.start_next_token(features.len());
            self.matched = false;
        }
        matched && self.all_agree(features.len())
    }

    /// `isSatisfied` for the first token: its reading counts if it has a value of every feature.
    fn take_first(&mut self, at: At, features: &[Feature]) {
        let reading = self.reading(at);
        let of: Vec<Option<u64>> = features
            .iter()
            .map(|f| Some(f.values_of(&self.tokens[at.0], reading)).filter(|v| *v != 0))
            .collect();
        if of.iter().any(Option::is_none) {
            return;
        }
        let values = self.add_values(Values { neutral: false, of });
        if self.first_values.is_empty() || self.sequence.is_empty() {
            self.sequence.push(vec![at]);
            self.sequence_values.push(vec![values]);
        } else {
            let mut readings = std::mem::take(&mut self.sequence[0]);
            self.push(&mut readings, at);
            self.sequence[0] = readings;
            self.sequence_values[0].push(values);
        }
        self.first_values.push(values);
    }

    /// `checkNext`: whether a later token's reading shares a value of every feature with one reading
    /// of the first token.
    fn check_next(&mut self, at: At, features: &[Feature]) -> bool {
        let reading = self.reading(at);
        let own: Vec<u64> = features
            .iter()
            .map(|f| f.values_of(&self.tokens[at.0], reading))
            .collect();
        self.kept.resize(features.len(), None);
        let mut here = Values {
            neutral: false,
            of: vec![None; features.len()],
        };
        let mut any = false;
        for &first in &self.first_values {
            let mut all = true;
            for (f, own) in own.iter().enumerate() {
                let value = self.values[first].of.get(f).copied().flatten();
                let shared = value.unwrap_or(0) & own;
                if shared == 0 {
                    all = false;
                } else {
                    *self.kept[f].get_or_insert(0) |= shared;
                    *here.of[f].get_or_insert(0) |= shared;
                }
            }
            any |= all;
        }
        if !any || self.readings_counter > self.sequence.len() {
            return false;
        }
        let values = self.add_values(here);
        if self.readings_counter == self.sequence.len() {
            self.sequence.push(vec![at]);
            self.sequence_values.push(vec![values]);
        } else {
            let n = self.readings_counter;
            let mut readings = std::mem::take(&mut self.sequence[n]);
            self.push(&mut readings, at);
            self.sequence[n] = readings;
            self.sequence_values[n].push(values);
        }
        true
    }

    /// `startNextToken`: keep only the values the token just done shares.
    fn start_next_token(&mut self, features: usize) {
        self.readings_counter += 1;
        self.kept.resize(features, None);
        for &v in self.sequence_values.iter().flatten() {
            let values = &mut self.values[v];
            for (value, kept) in values.of.iter_mut().zip(&self.kept) {
                *value = value.zip(*kept).map(|(v, k)| v & k);
            }
        }
        self.kept.clear();
    }

    /// Whether every feature of these values agrees: none was narrowed down to nothing.
    fn agrees(&self, values: usize, features: usize) -> bool {
        features > 0 && self.values[values].of.iter().all(|v| *v != Some(0))
    }

    /// `getFinalUnificationValue`.
    fn all_agree(&self, features: usize) -> bool {
        let mut unified = 0;
        for (j, readings) in self.sequence_values.iter().enumerate() {
            let mut found = false;
            for (i, &v) in readings.iter().enumerate() {
                if self.values[v].neutral {
                    unified += usize::from(i == 0);
                    found = true;
                } else if self.agrees(v, features) && unified <= j {
                    unified += 1;
                    found = true;
                }
            }
            if !found {
                return false;
            }
        }
        unified == self.sequence.len()
    }

    /// `getFinalUnified`: per token, the readings that agree; `None` if a token has none, or only
    /// one token was seen.
    fn unified_readings(&self, features: usize) -> Option<Vec<Vec<Reading>>> {
        if !self.past_first || self.sequence.is_empty() {
            return None;
        }
        self.sequence
            .iter()
            .zip(&self.sequence_values)
            .map(|(readings, values)| {
                let mut out: Vec<At> = Vec::new();
                for (&at, &v) in readings.iter().zip(values) {
                    if self.values[v].neutral || self.agrees(v, features) {
                        self.push(&mut out, at);
                    }
                }
                (!out.is_empty())
                    .then(|| out.into_iter().map(|at| self.reading(at).clone()).collect())
            })
            .collect()
    }
}
