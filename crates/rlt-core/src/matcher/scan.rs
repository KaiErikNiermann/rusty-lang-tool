//! Matching a pattern from one token, as LT does.
//!
//! A port of `AbstractPatternRulePerformer.matchFrom` and `testAllReadings`
//! (`languagetool-core/src/main/java/org/languagetool/rules/patterns/`, v6.8). LT scans left to
//! right and never goes back: an element takes the first token its test holds for, then as many
//! more as its `max` allows, and the match fails if a later element finds nothing. So
//! "a … b c" with a skip after `a` does not match "a b x b c": `b` is settled on the first one.

use super::unify::{Candidates, Member, Role, unify};
use super::{Elem, Matcher, RefCtx, TextWords, TokenMatcher};
use crate::{Reading, Synthesizer, Token};

/// A compiled pattern: a rule's own, or an antipattern.
pub(super) struct Pattern {
    /// The elements. One with `min="2"` or more is there that many times, as in LT
    /// (`XMLRuleHandler.finalizeTokens`), so references count it that often.
    pub(super) elements: Vec<Elem>,
    /// The elements inside `<marker>`, as a range.
    pub(super) marker: Option<(usize, usize)>,
    /// Words a sentence needs for the pattern to match in it.
    pub(super) required: Vec<Vec<String>>,
    /// A word every match has at a fixed distance from its first token: that distance and the
    /// words it can be.
    pub(super) anchor: Option<(usize, Vec<String>)>,
    /// Every element takes exactly one token, the one after the element before it.
    pub(super) plain: bool,
    /// How many elements have `min="0"`.
    pub(super) optional: usize,
    /// Some element is inside `<unify>`.
    pub(super) unifies: bool,
    /// The most tokens a match can span; `None` if a `skip` or `max` has no limit.
    pub(super) reach: Option<usize>,
}

/// What the attempts of one pattern on one sentence have found out, so that the next ones do not
/// search the same tokens again: without it, a pattern with an unlimited `skip` or `max` reads the
/// rest of the sentence from every token. It holds while the tokens do not change.
#[derive(Default)]
pub(super) struct Memo {
    elements: Vec<ElementMemo>,
}

#[derive(Default, Clone, Copy)]
struct ElementMemo {
    /// The element's last search over skipped tokens: from which token, and the token it found, or
    /// `None` if there was none up to the end of the sentence.
    found: Option<(usize, Option<usize>)>,
    /// The last run of an element without a `max`: its first token and its end, and whether it came
    /// after a skip, which decides the exceptions it is tested for.
    run: Option<(usize, usize, bool)>,
}

impl Memo {
    /// Whether attempts of `pattern` can repeat a long search. A pattern with `<unify>` cannot use
    /// a memo, as its tests leave the readings they matched behind.
    pub(super) fn helps(pattern: &Pattern) -> bool {
        pattern.reach.is_none() && !pattern.unifies
    }

    /// The memo for an attempt of `pattern`: this one, sized for it, if it helps.
    fn prepared(&mut self, pattern: &Pattern) -> Option<&mut Self> {
        if !Self::helps(pattern) {
            return None;
        }
        self.elements
            .resize(pattern.elements.len(), ElementMemo::default());
        Some(self)
    }
}

/// What one element captured: a token range, or `None` for an optional element left out.
pub(super) type Capture = Option<(usize, usize)>;

/// The state of one match attempt, reused between attempts.
#[derive(Default)]
pub(super) struct Scratch {
    /// After a match: what each element captured.
    pub(super) captures: Vec<Capture>,
    /// After a match of a pattern with `<unify>`: per token, the readings that agree.
    pub(super) unified: Vec<Vec<Reading>>,
    /// Per element, the readings that passed its test (`toUnify`).
    candidates: Vec<Candidates>,
    /// Per element, the tokens it matched as `<unify-ignore>` (`neutralReadings`).
    neutral: Vec<Vec<usize>>,
    /// `prevMatched`: a `scope="next"` exception hit while looking for the current element.
    blocked: bool,
    /// Token tests made, for tests that bound the work without timing it.
    #[cfg(test)]
    pub(super) steps: u64,
}

/// The sentence patterns are matched in.
#[derive(Clone, Copy)]
pub(super) struct Sentence<'a> {
    pub(super) tokens: &'a [Token],
    pub(super) synth: Option<&'a dyn Synthesizer>,
    /// No element matches a token with [`Token::immunized`] set: true for grammar rules and the
    /// antipatterns of disambiguation rules (`PatternRuleMatcher.testAllReadings`), false for
    /// disambiguation rules and the antipatterns of grammar rules.
    pub(super) skip_immunized: bool,
}

/// One test of an element on a token.
struct Test<'p> {
    /// The element's index.
    element: usize,
    /// The element before it, if any.
    previous: Option<&'p Elem>,
    token: usize,
    /// The first token of the match so far (`firstMatchToken`).
    first: Option<usize>,
    /// How many tokens the previous element lets be skipped here (`prevSkipNext`).
    skip: isize,
}

impl Sentence<'_> {
    /// Match `pattern` starting at token `start`; the token after the match's last, with the
    /// captures in `scratch`. `shielded` says which tokens the rule's antipatterns cover: no element
    /// matches those. It is asked only once the rule's second element matches somewhere, as the
    /// answer takes running all of its antipatterns; for a plain pattern, where a shielded token can only
    /// make the match fail, once all of it matches. `memo` is the pattern's own for the sentence.
    pub(super) fn match_from(
        &self,
        pattern: &Pattern,
        start: usize,
        scratch: &mut Scratch,
        memo: &mut Memo,
        shielded: &mut dyn FnMut(usize) -> bool,
    ) -> Option<usize> {
        let mut memo = memo.prepared(pattern);
        let elements = &pattern.elements;
        let size = elements.len();
        let len = self.tokens.len();
        if start >= (len + 1).saturating_sub(size) + pattern.optional || start >= len {
            return None;
        }
        scratch.captures.clear();
        if pattern.unifies {
            scratch.candidates.clear();
            scratch.candidates.resize_with(size, Vec::new);
            scratch.neutral.clear();
            scratch.neutral.resize_with(size, Vec::new);
        }
        // The first element is settled on `start` unless it is optional or repeats, so whether an
        // antipattern covers `start` can wait.
        let wait = size > 1 && !elements[0].optional && elements[0].max == Some(1);
        let mut first = None;
        let mut next = start;
        let mut skip: isize = 0;
        for (k, element) in elements.iter().enumerate() {
            scratch.blocked = false;
            let (total, at) = (signed(len), signed(next));
            if skip + at >= total || skip < 0 {
                skip = total - (at + 1);
            }
            // The last token that leaves one for each element after it.
            let limit = (total - 1).min(total - signed(size - k) + signed(pattern.optional));
            let last = usize::try_from(limit.min(at + skip)).ok()?;
            let to_the_end = at + skip >= limit;
            let previous = k.checked_sub(1).map(|p| &elements[p]);
            let mut found = None;
            // What the element matches after a skip does not depend on where the match started, but
            // for a reference to its first token.
            let mut own = memo
                .as_mut()
                .map(|m| &mut m.elements[k])
                .filter(|_| !element.has_ref);
            // Whether an optional element is left out depends on others.
            let after_skip = skip > 0 && !element.optional;
            let mut from = next;
            if let Some(memo) = own.as_ref().filter(|_| after_skip) {
                match memo.found {
                    Some((searched, None)) if searched <= next => return None,
                    Some((searched, Some(at))) if searched <= next && next <= at => from = at,
                    _ => {}
                }
            }
            for token in from..=last {
                let test = Test {
                    element: k,
                    previous,
                    token,
                    first,
                    skip,
                };
                let mut ask = |t: usize| !(pattern.plain || wait && k == 0) && shielded(t);
                found = self.take(pattern, &test, scratch, own.as_deref(), &mut ask);
                if found.is_some() {
                    break;
                }
            }
            if let Some(memo) = &mut own {
                let settled = found.is_some() || to_the_end && !scratch.blocked;
                if after_skip && from == next && settled {
                    memo.found = Some((next, found.flatten().map(|(at, _)| at)));
                }
                match found {
                    Some(Some((begin, end))) if end > begin + 1 => {
                        memo.run = Some((begin, end, skip > 0));
                    }
                    _ => {}
                }
            }
            let capture = found?;
            scratch.captures.push(capture);
            if let Some((from, end)) = capture {
                first = first.or(Some(from));
                next = end;
                skip = element.skip;
            }
            if wait && !pattern.plain && k == 1 && shielded(start) {
                return None;
            }
        }
        if pattern.plain && (start..next).any(&mut *shielded) {
            return None;
        }
        if pattern.unifies {
            let members = elements.iter().enumerate().filter_map(|(k, e)| {
                Some(Member {
                    role: e.unify.as_ref()?,
                    candidates: &scratch.candidates[k],
                    neutral: &scratch.neutral[k],
                })
            });
            scratch.unified = unify(self.tokens, members)?;
        }
        Some(next)
    }

    /// What the element of `test` captures if it is settled on this token: `None` if it is not.
    fn take(
        &self,
        pattern: &Pattern,
        test: &Test<'_>,
        scratch: &mut Scratch,
        memo: Option<&ElementMemo>,
        shielded: &mut dyn FnMut(usize) -> bool,
    ) -> Option<Capture> {
        let element = &pattern.elements[test.element];
        let token = test.token;
        let holds = self.holds(pattern, test, scratch, shielded);
        if element.optional && self.left_out(pattern, test, scratch, shielded) {
            return Some(None);
        }
        if !holds {
            return None;
        }
        // An exception hit while looking at the elements after an optional one ends its run at once.
        let run = memo
            .filter(|_| !scratch.blocked)
            .and_then(|m| m.run)
            .filter(|&(begin, end, skipped)| {
                element.max.is_none() && (begin..end).contains(&token) && skipped == (test.skip > 0)
            });
        let end = match run {
            Some((_, end, _)) => end,
            None => self.take_more(pattern, test, scratch, shielded),
        };
        Some(Some((token, end)))
    }

    /// Whether the optional element of `test` is left out: one of the elements after it, up to the
    /// first that is not optional, matches the token instead.
    fn left_out(
        &self,
        pattern: &Pattern,
        test: &Test<'_>,
        scratch: &mut Scratch,
        shielded: &mut dyn FnMut(usize) -> bool,
    ) -> bool {
        let k = test.element;
        for (n, later) in pattern.elements.iter().enumerate().skip(k + 1) {
            let instead = Test {
                element: n,
                previous: Some(&pattern.elements[k]),
                ..*test
            };
            if self.holds(pattern, &instead, scratch, shielded) {
                return true;
            }
            if !later.optional {
                return false;
            }
        }
        false
    }

    /// The end of the run of tokens the element of `test` takes, at most its `max`, leaving one
    /// token for each element after it (`skipMaxTokens`).
    fn take_more(
        &self,
        pattern: &Pattern,
        test: &Test<'_>,
        scratch: &mut Scratch,
        shielded: &mut dyn FnMut(usize) -> bool,
    ) -> usize {
        let after = pattern.elements.len() - test.element - 1;
        let limit = self.tokens.len().saturating_sub(after);
        let max = pattern.elements[test.element].max.unwrap_or(usize::MAX);
        let mut end = test.token + 1;
        while end - test.token < max
            && end < limit
            && self.holds(
                pattern,
                &Test {
                    token: end,
                    ..*test
                },
                scratch,
                shielded,
            )
        {
            end += 1;
        }
        end
    }

    /// Whether an element's test holds for a token (`testAllReadings`), with what the test leaves
    /// behind in `scratch`.
    fn holds(
        &self,
        pattern: &Pattern,
        test: &Test<'_>,
        scratch: &mut Scratch,
        shielded: &mut dyn FnMut(usize) -> bool,
    ) -> bool {
        #[cfg(test)]
        {
            scratch.steps += 1;
        }
        let k = test.token;
        let token = &self.tokens[k];
        if self.skip_immunized && token.immunized {
            return false;
        }
        let element = &pattern.elements[test.element];
        // A `scope="next"` exception is tested on every token a skip passes over and the one after
        // it, and, for an element that follows no skip, on the first reading of the token right
        // after it. Once one hits, the element cannot match any more.
        let was_blocked = scratch.blocked;
        scratch.blocked = was_blocked
            || test.skip > 0
                && test
                    .previous
                    .is_some_and(|p| p.matcher.blocks_next(self.tokens, k, token.readings()))
            || test.skip == 0
                && self.tokens.get(k + 1).is_some_and(|next| {
                    let first = &next.readings()[..1];
                    element.matcher.blocks_next(self.tokens, k + 1, first)
                });
        let ctx = RefCtx {
            first: if element.has_ref { test.first } else { None },
            synth: self.synth,
        };
        let matches = !scratch.blocked && element.matcher.matches(self.tokens, k, &ctx);
        if matches && shielded(k) {
            scratch.blocked = was_blocked; // LT does not look at such a token
            return false;
        }
        if matches {
            if let Some(role) = &element.unify {
                if role.neutral {
                    scratch.neutral[test.element].push(k);
                } else if let Some(main) = element.matcher.main() {
                    let readings = main.matching_readings(self.tokens, k, &ctx);
                    if !readings.is_empty() {
                        scratch.candidates[test.element].push((k, readings));
                    }
                }
            }
        }
        matches
    }

    /// The tokens the antipatterns of a grammar rule cover: LT immunizes them before it matches the
    /// rule (`AbstractPatternRule.getSentenceWithImmunization`). `words` are the sentence's.
    pub(super) fn covered(&self, antipatterns: &[Pattern], words: &TextWords) -> Vec<bool> {
        let sentence = Sentence {
            skip_immunized: false,
            ..*self
        };
        let mut covered = vec![false; self.tokens.len()];
        let mut scratch = Scratch::default();
        for pattern in antipatterns {
            let mut memo = Memo::default();
            for start in words.starts(pattern) {
                let found =
                    sentence.match_from(pattern, start, &mut scratch, &mut memo, &mut |_| false);
                if found.is_some() {
                    // An antipattern without a marker is marked whole (`PatternRuleHandler`, lines
                    // 588-592), so what its elements skip is covered as well.
                    let marker = pattern.marker.unwrap_or((0, pattern.elements.len()));
                    let target = Target::of(Some(marker), &scratch.captures, start);
                    for t in target.tokens(covered.len()) {
                        covered[t] = true;
                    }
                }
            }
        }
        covered
    }
}

fn signed(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

/// The tokens a disambiguation action changes, as `DisambiguationPatternRuleReplacer.executeAction`
/// (v6.8) works them out from the positions of a match: the marked ones where every element matched
/// one token, which is not always so otherwise. Without a marker, tokens beyond one per matched
/// element are not counted.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Target {
    /// The first token (`firstMatchToken + correctedStPos`).
    pub(super) from: usize,
    /// How many tokens (`matchingTokensWithCorrection - startPositionCorrection +
    /// endPositionCorrection`).
    pub(super) count: usize,
    /// The element the first token belongs to (`startPositionCorrection`).
    pub(super) element: usize,
    /// How many of the pattern's elements to leave out at its end (`-endPositionCorrection`).
    pub(super) leave_out: usize,
}

impl Target {
    /// The target of a match from `start` with `captures`, of a pattern whose elements `marker` are
    /// marked.
    pub(super) fn of(marker: Option<(usize, usize)>, captures: &[Capture], start: usize) -> Self {
        let size = captures.len();
        // `tokenPositions`: how far each element's last token is from the one before it.
        let mut last = signed(start) - 1;
        let positions: Vec<isize> = captures
            .iter()
            .map(|c| {
                c.map_or(0, |(_, end)| {
                    let end = signed(end) - 1;
                    let step = end - last;
                    last = end;
                    step
                })
            })
            .collect();
        let skipped = |range: std::ops::Range<usize>| {
            signed(positions[range].iter().filter(|p| **p == 0).count())
        };
        let (from_element, to_element) = marker.unwrap_or((0, size));
        let mut element = signed(from_element);
        let mut end_correction = signed(to_element) - signed(size);
        let matched = signed(size) - skipped(0..size);
        let mut from = signed(start);
        if from_element > 0 {
            let through = (from_element + 1).min(size);
            from += positions[..through].iter().sum::<isize>() - 1;
            element -= skipped(0..through);
        }
        if end_correction < 0 {
            let begin = usize::try_from(element).unwrap_or(0).min(size);
            end_correction += skipped(begin..size);
        }
        let last_marked = marker
            .and_then(|(s, e)| captures[s..e].iter().flatten().last())
            .map(|(_, end)| signed(*end));
        let extra = last_marked.map_or(0, |end| (end - from - matched).max(0));
        Self {
            from: usize::try_from(from).unwrap_or(0),
            count: usize::try_from(matched + extra - element + end_correction).unwrap_or(0),
            element: usize::try_from(element).unwrap_or(0),
            leave_out: usize::try_from(-end_correction).unwrap_or(0),
        }
    }

    /// The target's tokens in a sentence of `len`.
    pub(super) fn tokens(&self, len: usize) -> std::ops::Range<usize> {
        self.from.min(len)..(self.from + self.count).min(len)
    }

    /// The element whose `postag` a `filterall` applies to the target's token `i`.
    pub(super) fn element_of(&self, i: usize, captures: &[Capture]) -> usize {
        let mut element = i + self.element;
        if captures.get(element).is_some_and(Option::is_none) {
            element += 1;
            let end = captures.len().saturating_sub(self.leave_out);
            while element < end && captures[element].is_none() {
                element += 1;
            }
        }
        element
    }
}

impl Matcher {
    /// The first token of the element, the one LT hangs the others on (`None` for `<or>`, which LT
    /// splits into one rule per alternative).
    fn main(&self) -> Option<&TokenMatcher> {
        match self {
            Matcher::One(m) => Some(m),
            Matcher::And(ms) => ms.first(),
            Matcher::Or(_) => None,
        }
    }
}

/// `compile`'s view of the `<unify>` region it is in.
#[derive(Default)]
pub(super) struct UnifyRegion {
    pub(super) features: Option<std::sync::Arc<Vec<super::unify::Feature>>>,
    pub(super) negate: bool,
    pub(super) neutral: bool,
}

impl UnifyRegion {
    /// The role of an element compiled now.
    pub(super) fn role(&self) -> Option<Role> {
        Some(Role {
            features: self.features.clone()?,
            neutral: self.neutral,
            last: false,
            negated: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use rlt_ir::{Construct, ExceptionPat, ExceptionScope, TokenPat};

    use super::super::compile_pattern;
    use super::{Memo, Scratch, Sentence, Target};
    use crate::testing::token;

    /// The pattern numbered `code`: three elements, each with one of the words, `min`, `max`, `skip`
    /// and `scope="next"` exceptions a digit of it picks.
    fn pattern(mut code: usize) -> Vec<Construct> {
        let mut pick = |n: usize| {
            let digit = code % n;
            code /= n;
            digit
        };
        (0..3)
            .map(|_| {
                Construct::Token(TokenPat {
                    text: [Some("a"), Some("b"), None][pick(3)].map(str::to_owned),
                    min: [None, Some(0)][pick(2)],
                    max: [None, Some(-1)][pick(2)],
                    skip: [None, Some(1), Some(-1)][pick(3)],
                    exceptions: [None, Some("b")][pick(2)]
                        .map(|text| ExceptionPat {
                            text: Some(text.to_owned()),
                            scope: ExceptionScope::Next,
                            ..ExceptionPat::default()
                        })
                        .into_iter()
                        .collect(),
                    ..TokenPat::default()
                })
            })
            .collect()
    }

    /// A shared [`Memo`] changes no attempt's outcome: every start gives what it gives with a new one.
    #[test]
    #[cfg_attr(miri, ignore = "hundreds of thousands of matches")]
    fn a_memo_changes_no_match() {
        let texts = ["abcab", "aacba", "cabcb", "bbaac", "acaca", "abab"];
        for code in (0..72_usize.pow(3)).step_by(7) {
            let Some(pattern) = compile_pattern(&pattern(code)) else {
                continue;
            };
            for (n, text) in texts.iter().enumerate() {
                let words = text.split("").filter(|w| !w.is_empty());
                let tokens: Vec<_> = words.map(|w| token(w, &["X"], &[w])).collect();
                let sentence = Sentence {
                    tokens: &tokens,
                    synth: None,
                    skip_immunized: true,
                };
                // One token is covered by an antipattern in some of the texts.
                let mut shielded = |t: usize| n % 2 == 1 && t == 2;
                let (mut one, mut other) = (Scratch::default(), Scratch::default());
                let mut memo = Memo::default();
                for start in 0..tokens.len() {
                    let shared =
                        sentence.match_from(&pattern, start, &mut one, &mut memo, &mut shielded);
                    let fresh = sentence.match_from(
                        &pattern,
                        start,
                        &mut other,
                        &mut Memo::default(),
                        &mut shielded,
                    );
                    assert_eq!(shared, fresh, "pattern {code}, {text:?} from {start}");
                    if shared.is_some() {
                        assert_eq!(one.captures, other.captures, "pattern {code}, {text:?}");
                    }
                }
            }
        }
    }

    fn target(
        marker: Option<(usize, usize)>,
        captures: &[Option<(usize, usize)>],
    ) -> (usize, usize) {
        let target = Target::of(marker, captures, 2);
        (target.from, target.count)
    }

    /// Two elements that match tokens 2 and 5, the first with a skip.
    #[test]
    fn skipped_tokens_count_only_with_a_marker() {
        let captures = [Some((2, 3)), Some((5, 6))];
        assert_eq!(target(None, &captures), (2, 2));
        assert_eq!(target(Some((0, 2)), &captures), (2, 4));
        assert_eq!(target(Some((1, 2)), &captures), (5, 1));
        assert_eq!(target(Some((0, 1)), &captures), (2, 1));
    }

    #[test]
    fn an_element_left_out_does_not_count() {
        let captures = [Some((2, 3)), None, Some((3, 4))];
        assert_eq!(target(None, &captures), (2, 2));
        assert_eq!(target(Some((2, 3)), &captures), (3, 1));
        // LT starts a token too early when the first marked element is the one left out.
        assert_eq!(target(Some((1, 3)), &captures), (2, 2));
        // And covers a token too many when the element left out is the last marked one: its lines
        // 139-143 make up for every such element, also for one inside the marker.
        assert_eq!(target(Some((0, 2)), &captures), (2, 2));
    }
}
