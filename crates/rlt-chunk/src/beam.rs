//! OpenNLP's `BeamSearch` (opennlp-tools 1.9.4, `ml/BeamSearch.java`), with the
//! `java.util.PriorityQueue` it relies on, so ties between equal scores break the same way.

use std::cmp::Ordering;

use crate::features::Features;
use crate::java;
use crate::maxent::GisModel;

/// `BeamSearch.zeroLog`, the default minimum sequence score (BeamSearch.java:51, 162-165).
const MIN_SEQUENCE_SCORE: f64 = -100_000.0;

/// Context generation and validation for one input sequence.
pub(crate) trait SequenceContext {
    /// Emits the features for position `i`, given the outcomes chosen before it, into `f.preds`
    /// (which the caller has cleared).
    fn context(&mut self, i: usize, prior: &[u16], f: &mut Features<'_>);

    /// Whether `outcome` may follow `prior` at position `i` (`SequenceValidator.validSequence`).
    fn valid(&self, i: usize, prior: &[u16], outcome: u16) -> bool;
}

/// `opennlp.tools.util.Sequence`: outcome ids and the sum of their log probabilities.
#[derive(Debug, Clone)]
pub(crate) struct Sequence {
    pub(crate) outcomes: Vec<u16>,
    pub(crate) score: f64,
}

impl Sequence {
    /// `new Sequence(s, outcome, p)`: $score = s.score + \log p$ (Sequence.java:47-55).
    fn extend(&self, outcome: u16, p: f64) -> Self {
        let mut outcomes = Vec::with_capacity(self.outcomes.len() + 1);
        outcomes.extend_from_slice(&self.outcomes);
        outcomes.push(outcome);
        Self {
            outcomes,
            score: self.score + java::log(p),
        }
    }

    /// `Sequence.compareTo`: `Double.compare(s.score, score)`, so higher scores come first
    /// (Sequence.java:62-64).
    fn compare_to(&self, other: &Self) -> Ordering {
        java::double_compare(other.score, self.score)
    }
}

/// `java.util.PriorityQueue` with natural ordering, as in JDK 21: a binary heap whose `offer` sifts
/// up and whose `poll` moves the last element to the root and sifts it down. The exact sift steps
/// decide which of several equal elements comes out first.
#[derive(Debug, Default)]
pub(crate) struct PriorityQueue {
    heap: Vec<Sequence>,
}

impl PriorityQueue {
    pub(crate) fn len(&self) -> usize {
        self.heap.len()
    }

    pub(crate) fn clear(&mut self) {
        self.heap.clear();
    }

    /// `offer` → `siftUpComparable`.
    pub(crate) fn offer(&mut self, x: Sequence) {
        let mut k = self.heap.len();
        self.heap.push(x);
        while k > 0 {
            let parent = (k - 1) >> 1;
            if self.heap[k].compare_to(&self.heap[parent]) != Ordering::Less {
                break;
            }
            self.heap.swap(k, parent);
            k = parent;
        }
    }

    /// `poll` → `siftDownComparable`.
    pub(crate) fn poll(&mut self) -> Option<Sequence> {
        let last = self.heap.pop()?;
        if self.heap.is_empty() {
            return Some(last);
        }
        let result = std::mem::replace(&mut self.heap[0], last);
        let n = self.heap.len();
        let half = n >> 1;
        let mut k = 0;
        while k < half {
            let mut child = (k << 1) + 1;
            let right = child + 1;
            if right < n && self.heap[child].compare_to(&self.heap[right]) == Ordering::Greater {
                child = right;
            }
            if self.heap[k].compare_to(&self.heap[child]) != Ordering::Greater {
                break;
            }
            self.heap.swap(k, child);
            k = child;
        }
        Some(result)
    }
}

/// `BeamSearch.bestSequence` (BeamSearch.java:85-175) with `numSequences` 1 and no cache.
///
/// Each step keeps the `size` best sequences; for each it evaluates the model and extends it with
/// every valid outcome whose probability is at least the `size`-th largest,
/// $score' = score + \log p_o$, falling back to every valid outcome when nothing was added yet.
/// Returns `None` when no sequence survives, where Java's `bestSequence` returns null.
pub(crate) fn best_sequence(
    model: &GisModel,
    size: usize,
    len: usize,
    ctx: &mut impl SequenceContext,
) -> Option<Sequence> {
    let mut prev = PriorityQueue::default();
    let mut next = PriorityQueue::default();
    prev.offer(Sequence {
        outcomes: Vec::new(),
        score: 0.0,
    });
    let mut features = Features::new(model);
    let mut scores = Vec::with_capacity(model.num_outcomes());
    let mut sorted = Vec::with_capacity(model.num_outcomes());
    for i in 0..len {
        let sz = size.min(prev.len());
        for _ in 0..sz {
            let Some(top) = prev.poll() else { break };
            features.preds.clear();
            ctx.context(i, &top.outcomes, &mut features);
            model.eval(&features.preds, &mut scores);
            sorted.clear();
            sorted.extend_from_slice(&scores);
            // `Arrays.sort(double[])` orders like `Double.compare`.
            sorted.sort_by(|a, b| java::double_compare(*a, *b));
            let min = sorted[scores.len().saturating_sub(size)];
            for (p, &score) in scores.iter().enumerate() {
                if score >= min {
                    offer_valid(&mut next, &top, ctx, i, p, score);
                }
            }
            if next.len() == 0 {
                for (p, &score) in scores.iter().enumerate() {
                    offer_valid(&mut next, &top, ctx, i, p, score);
                }
            }
        }
        prev.clear();
        std::mem::swap(&mut prev, &mut next);
    }
    prev.poll()
}

fn offer_valid(
    next: &mut PriorityQueue,
    top: &Sequence,
    ctx: &impl SequenceContext,
    i: usize,
    p: usize,
    score: f64,
) {
    let outcome = u16::try_from(p).expect("under 2^16 outcomes");
    if ctx.valid(i, &top.outcomes, outcome) {
        let ns = top.extend(outcome, score);
        if ns.score > MIN_SEQUENCE_SCORE {
            next.offer(ns);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact::{GisData, Interned};

    fn seq(tag: u16, score: f64) -> Sequence {
        Sequence {
            outcomes: vec![tag],
            score,
        }
    }

    #[test]
    fn priority_queue_polls_highest_score_first() {
        let mut q = PriorityQueue::default();
        for (t, s) in [(0, -3.0), (1, -1.0), (2, -2.0), (3, -0.5)] {
            q.offer(seq(t, s));
        }
        let order: Vec<u16> = std::iter::from_fn(|| q.poll())
            .map(|s| s.outcomes[0])
            .collect();
        assert_eq!(order, [3, 1, 2, 0]);
    }

    #[test]
    fn priority_queue_breaks_ties_like_the_jdk_heap() {
        // Four equal scores: offer never moves an equal element up, and poll moves the last
        // element to the root, where it stays (siftDown stops on `<= 0`). The JDK polls 0, 3, 2, 1.
        let mut q = PriorityQueue::default();
        for t in 0..4 {
            q.offer(seq(t, -1.0));
        }
        let order: Vec<u16> = std::iter::from_fn(|| q.poll())
            .map(|s| s.outcomes[0])
            .collect();
        assert_eq!(order, [0, 3, 2, 1]);
    }

    /// Accepts everything except outcome 1 after outcome 0; no features.
    struct NoZeroOne;

    impl SequenceContext for NoZeroOne {
        fn context(&mut self, _: usize, _: &[u16], _: &mut Features<'_>) {}
        fn valid(&self, _: usize, prior: &[u16], outcome: u16) -> bool {
            !(prior.last() == Some(&0) && outcome == 1)
        }
    }

    #[test]
    fn one_beam_step_extends_with_valid_outcomes() {
        // Three outcomes, no predicates: every step sees the uniform distribution, so the
        // threshold admits all three and the scores tie at log(1/3) per step.
        let model = GisModel::new(GisData {
            outcomes: Interned::new(["a", "b", "c"]),
            preds: Interned::default(),
            patterns: vec![],
            pattern_counts: vec![],
            params: vec![],
        })
        .unwrap();
        let best = best_sequence(&model, 2, 2, &mut NoZeroOne).unwrap();
        // Step 0 offers [a], [b], [c]; the beam keeps [a] then [c] (the JDK heap order for ties).
        // From [a] only a and c are valid, so [a, a] is offered first and wins the tie.
        assert_eq!(best.outcomes, [0, 0]);
        let third = (1.0f64 / 3.0).ln();
        assert!((best.score - 2.0 * third).abs() < 1e-12);
    }
}
