//! OpenNLP's `POSTaggerME` for a 1.5 model: `DefaultPOSContextGenerator`, the tag dictionary and
//! `DefaultPOSSequenceValidator` (opennlp-tools 1.9.4).

use crate::artifact::StrTable;
use crate::beam::{self, SequenceContext};
use crate::features::{Features, feat};
use crate::java::JString;
use crate::maxent::GisModel;

/// `DefaultPOSContextGenerator.SE` = `"*SE*"` and `SB` = `"*SB*"` (DefaultPOSContextGenerator.java:34-35).
const SE: &[u16] = &[0x2A, 0x53, 0x45, 0x2A];
const SB: &[u16] = &[0x2A, 0x53, 0x42, 0x2A];

/// `PREFIX_LENGTH` / `SUFFIX_LENGTH` (DefaultPOSContextGenerator.java:36-37).
const AFFIX_LENGTH: usize = 4;

/// The POS tagger of `en-pos-maxent.bin`.
#[derive(Debug, Clone)]
pub(crate) struct PosTagger {
    pub(crate) model: GisModel,
    beam: usize,
    dict: StrTable,
    dict_tags: Vec<Vec<u16>>,
}

impl PosTagger {
    pub(crate) fn new(
        model: GisModel,
        beam: usize,
        dict: StrTable,
        dict_tags: Vec<Vec<u16>>,
    ) -> Self {
        Self {
            model,
            beam,
            dict,
            dict_tags,
        }
    }

    /// `POSTaggerME.tag` (POSTaggerME.java:133-141): one outcome id per token, `None` where the
    /// beam search ends without a sequence (Java would throw).
    pub(crate) fn tag(&self, tokens: &[JString]) -> Option<Vec<u16>> {
        let allowed = tokens
            .iter()
            .map(|t| {
                self.dict
                    .get(t)
                    .map(|i| self.dict_tags[i as usize].as_slice())
            })
            .collect();
        let mut ctx = PosContext {
            tokens,
            tags: (0..self.model.num_outcomes())
                .map(|o| self.model.outcome(o))
                .collect(),
            allowed,
            cache: Vec::with_capacity(self.beam + 1),
            cache_size: self.beam,
        };
        beam::best_sequence(&self.model, self.beam, tokens.len(), &mut ctx).map(|s| s.outcomes)
    }
}

struct PosContext<'a> {
    tokens: &'a [JString],
    tags: Vec<&'a str>,
    /// Tag dictionary entry of each token; `None` when the word is not in it.
    allowed: Vec<Option<&'a [u16]>>,
    /// `DefaultPOSContextGenerator.contextsCache`: an `opennlp.tools.util.Cache`, which is a
    /// `LinkedHashMap` in insertion order dropping its eldest entry past `cache_size`
    /// (Cache.java:26-37). The generator is made with the beam size as cache size
    /// (POSTaggerME.java:107, POSTaggerFactory.java:271-285).
    cache: Vec<(String, Vec<u32>)>,
    cache_size: usize,
}

impl SequenceContext for PosContext<'_> {
    /// `DefaultPOSContextGenerator.getContext` (DefaultPOSContextGenerator.java:100-200).
    fn context(&mut self, index: usize, prior: &[u16], f: &mut Features<'_>) {
        let tokens = self.tokens;
        let lex = &tokens[index];
        let (next, nextnext): (&[u16], Option<&[u16]>) = match tokens.get(index + 1) {
            Some(n) => (n, Some(tokens.get(index + 2).map_or(SE, |t| t.as_slice()))),
            None => (SE, None),
        };
        let tag = |i: usize| self.tags[usize::from(prior[i])];
        let (prev, prevprev, tagprev, tagprevprev): (&[u16], Option<&[u16]>, _, _) = if index >= 1 {
            if index >= 2 {
                (
                    &tokens[index - 1],
                    Some(&tokens[index - 2]),
                    Some(tag(index - 1)),
                    Some(tag(index - 2)),
                )
            } else {
                (&tokens[index - 1], Some(SB), Some(tag(index - 1)), None)
            }
        } else {
            (SB, None, None, None)
        };
        // The key is the string concatenation `index + tagprev + tagprevprev`, nulls included, so
        // two histories can share a key ("NN" + "PRP" and "NNP" + "RP"); the cache then returns
        // the first one's contexts, and so does this port.
        let key = format!(
            "{index}{}{}",
            tagprev.unwrap_or("null"),
            tagprevprev.unwrap_or("null")
        );
        if let Some((_, preds)) = self.cache.iter().find(|(k, _)| *k == key) {
            f.preds.extend_from_slice(preds);
            return;
        }
        feat!(f; "default");
        feat!(f; "w=", lex);
        // `dict` is the n-gram dictionary, which 1.5 models do not have, so the affix features are
        // always emitted.
        for li in 0..AFFIX_LENGTH {
            feat!(f; "suf=", &lex[lex.len().saturating_sub(li + 1)..]);
        }
        for li in 0..AFFIX_LENGTH {
            feat!(f; "pre=", &lex[..lex.len().min(li + 1)]);
        }
        if lex.contains(&u16::from(b'-')) {
            feat!(f; "h");
        }
        if lex
            .iter()
            .any(|&c| (u16::from(b'A')..=u16::from(b'Z')).contains(&c))
        {
            feat!(f; "c");
        }
        if lex
            .iter()
            .any(|&c| (u16::from(b'0')..=u16::from(b'9')).contains(&c))
        {
            feat!(f; "d");
        }
        feat!(f; "p=", prev);
        if let Some(tp) = tagprev {
            feat!(f; "t=", tp);
        }
        if let Some(pp) = prevprev {
            feat!(f; "pp=", pp);
            if let (Some(tpp), Some(tp)) = (tagprevprev, tagprev) {
                feat!(f; "t2=", tpp, ",", tp);
            }
        }
        feat!(f; "n=", next);
        if let Some(nn) = nextnext {
            feat!(f; "nn=", nn);
        }
        self.cache.push((key, f.preds.clone()));
        if self.cache.len() > self.cache_size {
            self.cache.remove(0);
        }
    }

    /// `DefaultPOSSequenceValidator.validSequence` (DefaultPOSSequenceValidator.java:32-40).
    fn valid(&self, i: usize, _: &[u16], outcome: u16) -> bool {
        self.allowed[i].is_none_or(|tags| tags.contains(&outcome))
    }
}
