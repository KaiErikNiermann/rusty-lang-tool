//! OpenNLP's `ChunkerME` with `DefaultChunkerContextGenerator` and
//! `DefaultChunkerSequenceValidator` (opennlp-tools 1.9.4).

use crate::beam::{self, SequenceContext};
use crate::features::{Features, feat};
use crate::java::JString;
use crate::maxent::GisModel;

/// The phrase chunker of `en-chunker.bin`.
#[derive(Debug, Clone)]
pub(crate) struct Chunker {
    pub(crate) model: GisModel,
    beam: usize,
    /// UTF-16 form of each outcome name, for the `p_1=`/`p_2` features.
    outcomes16: Vec<JString>,
}

impl Chunker {
    pub(crate) fn new(model: GisModel, beam: usize) -> Self {
        let outcomes16 = (0..model.num_outcomes())
            .map(|o| model.outcome(o).encode_utf16().collect())
            .collect();
        Self {
            model,
            beam,
            outcomes16,
        }
    }

    /// `ChunkerME.chunk` (ChunkerME.java:120-125): one outcome id per token, `None` where the beam
    /// search ends without a sequence (Java would throw).
    pub(crate) fn chunk(&self, tokens: &[JString], tags: &[JString]) -> Option<Vec<u16>> {
        let mut ctx = ChunkContext {
            tokens,
            tags,
            chunker: self,
        };
        beam::best_sequence(&self.model, self.beam, tokens.len(), &mut ctx).map(|s| s.outcomes)
    }
}

struct ChunkContext<'a> {
    tokens: &'a [JString],
    tags: &'a [JString],
    chunker: &'a Chunker,
}

/// `"bos"` / `"eos"` as UTF-16.
const BOS: &[u16] = &[0x62, 0x6F, 0x73];
const EOS: &[u16] = &[0x65, 0x6F, 0x73];

/// One feature piece: its key and value, as in `"w0=" + toks[i]`.
#[derive(Clone, Copy)]
struct Part<'a> {
    key: &'static str,
    value: &'a [u16],
}

/// Keys of the five-word window (DefaultChunkerContextGenerator.java:50-91).
const WORD_KEYS: [&str; 5] = ["w_2=", "w_1=", "w0=", "w1=", "w2="];
/// Keys of the five-tag window.
const TAG_KEYS: [&str; 5] = ["t_2=", "t_1=", "t0=", "t1=", "t2="];

/// Emits the 47 features of `DefaultChunkerContextGenerator.getContext` in its order
/// (DefaultChunkerContextGenerator.java:93-144) from the window and the two previous outcomes.
#[allow(clippy::many_single_char_names)] // the names of the Java locals
fn window_features(
    f: &mut Features<'_>,
    w: [Part<'_>; 5],
    t: [Part<'_>; 5],
    p2: Part<'_>,
    p1: Part<'_>,
) {
    // Emits the concatenation of the given parts.
    macro_rules! cat {
        ($($p:expr),+) => { feat!(f; $($p.key, $p.value),+) };
    }
    let [w_2, w_1, w0, w1, w2] = w;
    let [t_2, t_1, t0, t1, t2] = t;
    // Word features (lines 95-101).
    cat!(w_2);
    cat!(w_1);
    cat!(w0);
    cat!(w1);
    cat!(w2);
    cat!(w_1, w0);
    cat!(w0, w1);
    // Tag features (lines 104-115).
    cat!(t_2);
    cat!(t_1);
    cat!(t0);
    cat!(t1);
    cat!(t2);
    cat!(t_2, t_1);
    cat!(t_1, t0);
    cat!(t0, t1);
    cat!(t1, t2);
    cat!(t_2, t_1, t0);
    cat!(t_1, t0, t1);
    cat!(t0, t1, t2);
    // Previous predictions (lines 118-120).
    cat!(p2);
    cat!(p1);
    cat!(p2, p1);
    // Prediction and tags (lines 123-134).
    cat!(p1, t_2);
    cat!(p1, t_1);
    cat!(p1, t0);
    cat!(p1, t1);
    cat!(p1, t2);
    cat!(p1, t_2, t_1);
    cat!(p1, t_1, t0);
    cat!(p1, t0, t1);
    cat!(p1, t1, t2);
    cat!(p1, t_2, t_1, t0);
    cat!(p1, t_1, t0, t1);
    cat!(p1, t0, t1, t2);
    // Prediction and words (lines 137-143).
    cat!(p1, w_2);
    cat!(p1, w_1);
    cat!(p1, w0);
    cat!(p1, w1);
    cat!(p1, w2);
    cat!(p1, w_1, w0);
    cat!(p1, w0, w1);
}

/// The five-item window around `i`: entry `d` is `xs[i + d - 2]`, or `bos`/`eos` outside `xs`.
fn window<'a>(xs: &'a [JString], keys: [&'static str; 5], i: usize) -> [Part<'a>; 5] {
    std::array::from_fn(|d| Part {
        key: keys[d],
        value: (i + d)
            .checked_sub(2)
            .and_then(|j| xs.get(j))
            .map_or(if d < 2 { BOS } else { EOS }, Vec::as_slice),
    })
}

impl SequenceContext for ChunkContext<'_> {
    /// `DefaultChunkerContextGenerator.getContext` (DefaultChunkerContextGenerator.java:40-147):
    /// the window is `bos` before the sentence and `eos` after it.
    fn context(&mut self, i: usize, preds: &[u16], f: &mut Features<'_>) {
        let outcome = |j: usize| self.chunker.outcomes16[usize::from(preds[j])].as_slice();
        // `p_2` has no `=` before the outcome, only before `bos` (lines 53, 58).
        let p2 = match i.checked_sub(2) {
            Some(j) => Part {
                key: "p_2",
                value: outcome(j),
            },
            None => Part {
                key: "p_2=",
                value: BOS,
            },
        };
        let p1 = Part {
            key: "p_1=",
            value: i.checked_sub(1).map_or(BOS, outcome),
        };
        window_features(
            f,
            window(self.tokens, WORD_KEYS, i),
            window(self.tags, TAG_KEYS, i),
            p2,
            p1,
        );
    }

    /// `DefaultChunkerSequenceValidator.validOutcome` (DefaultChunkerSequenceValidator.java:24-45):
    /// an `I-X` outcome must follow `B-X` or `I-X`.
    fn valid(&self, _: usize, prior: &[u16], outcome: u16) -> bool {
        let model = &self.chunker.model;
        let out = model.outcome(usize::from(outcome));
        if !out.starts_with("I-") {
            return true;
        }
        match prior.last() {
            None => false,
            Some(&p) => {
                let prev = model.outcome(usize::from(p));
                prev != "O" && prev.get(2..) == out.get(2..)
            }
        }
    }
}
