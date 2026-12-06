//! OpenNLP's `GISModel` evaluation (opennlp-tools 1.9.4, `ml/maxent/GISModel.java`).

use crate::artifact::{GisData, Interned, StrTable};
use crate::java;

/// A maxent model ready for evaluation.
#[derive(Debug, Clone)]
pub(crate) struct GisModel {
    outcomes: Interned,
    preds: StrTable,
    /// Outcome ids each pattern has parameters for.
    patterns: Vec<Vec<u8>>,
    /// Pattern of each predicate.
    pred_pattern: Vec<u32>,
    /// Offset in `params` of each predicate's first parameter.
    pred_offset: Vec<u32>,
    params: Vec<f64>,
    /// `UniformPrior`'s $r = \log(1 / n)$ (UniformPrior.java:45-48).
    log_prior: f64,
}

/// Why model data cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The pattern counts do not cover the predicates exactly.
    #[error("pattern counts cover {covered} predicates, the model has {preds}")]
    PatternCount {
        /// Predicates the patterns cover.
        covered: usize,
        /// Predicates in the model.
        preds: usize,
    },
    /// The parameter array has the wrong length.
    #[error("model has {found} parameters, its patterns need {expected}")]
    ParamCount {
        /// Parameters the patterns need.
        expected: usize,
        /// Parameters present.
        found: usize,
    },
    /// A pattern names an outcome the model does not have.
    #[error("pattern names outcome {0}, which the model does not have")]
    Outcome(u8),
    /// The model has no outcomes.
    #[error("model has no outcomes")]
    NoOutcomes,
}

impl GisModel {
    /// Checks `data` and indexes its predicates.
    pub(crate) fn new(data: GisData) -> Result<Self, ModelError> {
        let n_outcomes = data.outcomes.len();
        if n_outcomes == 0 {
            return Err(ModelError::NoOutcomes);
        }
        let mut pred_pattern = Vec::with_capacity(data.preds.len());
        let mut pred_offset = Vec::with_capacity(data.preds.len());
        let mut offset = 0usize;
        for (p, (pattern, &count)) in data.patterns.iter().zip(&data.pattern_counts).enumerate() {
            if let Some(&bad) = pattern.iter().find(|&&o| usize::from(o) >= n_outcomes) {
                return Err(ModelError::Outcome(bad));
            }
            for _ in 0..count {
                pred_pattern.push(u32::try_from(p).expect("under 2^32 patterns"));
                pred_offset.push(u32::try_from(offset).expect("under 2^32 parameters"));
                offset += pattern.len();
            }
        }
        if pred_pattern.len() != data.preds.len() {
            return Err(ModelError::PatternCount {
                covered: pred_pattern.len(),
                preds: data.preds.len(),
            });
        }
        if offset != data.params.len() {
            return Err(ModelError::ParamCount {
                expected: offset,
                found: data.params.len(),
            });
        }
        #[allow(clippy::cast_precision_loss)] // outcome counts are tiny
        let log_prior = java::log(1.0 / n_outcomes as f64);
        Ok(Self {
            outcomes: data.outcomes,
            preds: StrTable::new(data.preds),
            patterns: data.patterns,
            pred_pattern,
            pred_offset,
            params: data.params,
            log_prior,
        })
    }

    /// Number of outcomes.
    pub(crate) fn num_outcomes(&self) -> usize {
        self.outcomes.len()
    }

    /// Name of outcome `o`.
    pub(crate) fn outcome(&self, o: usize) -> &str {
        self.outcomes.get(o)
    }

    /// Predicate id of a feature string, `None` where `pmap.get` gives null (GISModel.java:107-110).
    pub(crate) fn pred(&self, feature: &[u16]) -> Option<u32> {
        self.preds.get(feature)
    }

    /// Evaluates the observed predicates `preds` (in feature order) into `probs`, one per outcome.
    ///
    /// This is `GISModel.eval` (GISModel.java:106-113 and 184-199) with `UniformPrior` and every
    /// feature value 1 (`ArrayMath.sumFeatures`, ArrayMath.java:105-121):
    /// $$s_o = r + \sum_{c \in preds,\ o \in pattern(c)} \lambda_{c,o}, \qquad
    /// p_o = \frac{\exp(s_o)}{\sum_{o'} \exp(s_{o'})}, \qquad r = \log\frac{1}{n}$$
    /// The sums run in feature order and the normaliser in outcome order, with fdlibm `exp`, so the
    /// result is bit-identical to Java's.
    pub(crate) fn eval(&self, preds: &[u32], probs: &mut Vec<f64>) {
        probs.clear();
        probs.resize(self.outcomes.len(), self.log_prior);
        for &pid in preds {
            let pattern = &self.patterns[self.pred_pattern[pid as usize] as usize];
            let offset = self.pred_offset[pid as usize] as usize;
            for (&oid, &param) in pattern.iter().zip(&self.params[offset..]) {
                // Java computes `prior[oid] += activeParameters[ai] * value` with value 1.0.
                probs[usize::from(oid)] += param;
            }
        }
        let mut normal = 0.0;
        for p in probs.iter_mut() {
            *p = java::exp(*p);
            normal += *p;
        }
        for p in probs.iter_mut() {
            *p /= normal;
        }
    }

    /// Index of the first highest probability, as `ArrayMath.argmax` (ArrayMath.java:92-103).
    pub(crate) fn argmax(probs: &[f64]) -> usize {
        let mut best = 0;
        for (i, &p) in probs.iter().enumerate().skip(1) {
            if probs[best] < p {
                best = i;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// Two outcomes, two predicates: "a" has weights for both outcomes, "b" only for outcome 1.
    fn two_feature_model() -> GisModel {
        GisModel::new(GisData {
            outcomes: Interned::new(["x", "y"]),
            preds: Interned::new(["a", "b"]),
            patterns: vec![vec![0, 1], vec![1]],
            pattern_counts: vec![1, 1],
            params: vec![0.5, -0.25, 1.0],
        })
        .unwrap()
    }

    #[test]
    fn evaluates_two_features_by_hand() {
        let m = two_feature_model();
        let a = m.pred(&units("a")).unwrap();
        let b = m.pred(&units("b")).unwrap();
        assert_eq!(m.pred(&units("c")), None);
        let mut probs = Vec::new();
        m.eval(&[a, b], &mut probs);
        // s_x = log(1/2) + 0.5, s_y = log(1/2) - 0.25 + 1.0; p_x = 1 / (1 + e^{0.25}).
        let r = (0.5f64).ln();
        let (sx, sy) = (r + 0.5, r - 0.25 + 1.0);
        let px = sx.exp() / (sx.exp() + sy.exp());
        assert!((probs[0] - px).abs() < 1e-15, "{probs:?}");
        assert!((probs[0] + probs[1] - 1.0).abs() < 1e-15);
        assert_eq!(GisModel::argmax(&probs), 1);
    }

    #[test]
    fn no_features_give_the_uniform_distribution() {
        let m = two_feature_model();
        let mut probs = Vec::new();
        m.eval(&[], &mut probs);
        assert_eq!(probs, [0.5, 0.5]);
        assert_eq!(GisModel::argmax(&probs), 0, "ties go to the first outcome");
    }

    #[test]
    fn rejects_inconsistent_data() {
        let bad = GisData {
            outcomes: Interned::new(["x"]),
            preds: Interned::new(["a"]),
            patterns: vec![vec![0]],
            pattern_counts: vec![1],
            params: vec![],
        };
        assert!(matches!(
            GisModel::new(bad),
            Err(ModelError::ParamCount { .. })
        ));
    }
}
