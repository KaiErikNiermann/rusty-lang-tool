//! The `<filter>`s of LanguageTool's disambiguation rules: a rule whose filter rejects a match
//! leaves its tokens alone.
//!
//! Ported from LT v6.8: `languagetool-core/src/main/java/org/languagetool/rules/
//! IsEnglishWordFilter.java` (de, fr, es) and `PartialPosTagFilter.java`, as
//! `NoDisambiguationEnglishPartialPosTagFilter` (en) and `NoDisambiguationRussianPartialPosTagFilter`
//! (ru) use it. Both tag a single word on its own, through [`Lexicon::word_tags`]: the English
//! tagger for `IsEnglishWordFilter`, the rule's own language's tagger for the partial-postag
//! filters. A filter whose tagger is not attached rejects every match, as LT's
//! `IsEnglishWordFilter` does without an English tagger (line 55); any other filter class makes its
//! rule inert, since it cannot run as LT runs it.

use std::sync::Arc;

use regex::Regex;

use crate::Lexicon;

/// A disambiguation rule's filter, compiled.
#[derive(Debug)]
pub(crate) enum DisambigFilter {
    /// `IsEnglishWordFilter`: the English tagger gives each form a reading (or one matching its
    /// postag regex).
    IsEnglishWord {
        /// `formPositions`, the 1-based pattern elements whose last matched token is checked.
        positions: Vec<usize>,
        /// `postags`, one per position, if given.
        postags: Option<Vec<Arc<Regex>>>,
    },
    /// `PartialPosTagFilter`: the part of a token `regexp` captures, tagged on its own, has a
    /// reading matching `postag_regexp` (or, with `negate_pos`, has readings and none match).
    PartialPosTag {
        /// `no`: the 1-based matched token, counted from the match's start.
        no: usize,
        regexp: Arc<Regex>,
        postag: Arc<Regex>,
        negate: bool,
        prefix: String,
        suffix: String,
    },
}

/// The lexicons a disambiguation filter tags words with.
#[derive(Clone, Default)]
pub(crate) struct FilterLexicons {
    /// The language's own tagger.
    pub(crate) own: Option<Arc<dyn Lexicon>>,
    /// LT's en-US tagger.
    pub(crate) english: Option<Arc<dyn Lexicon>>,
}

impl DisambigFilter {
    /// The filter for `class` and its `args`; `None` for a class not ported or malformed args, which
    /// leave the rule inert.
    pub(crate) fn compile(class: &str, args: &str) -> Option<Self> {
        // `RuleFilterEvaluator.getResolvedArguments`: whitespace-separated `key:value` pairs.
        let args: Vec<(&str, &str)> = args
            .split_whitespace()
            .map(|a| a.split_once(':'))
            .collect::<Option<_>>()?;
        let get = |key: &str| args.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
        let regex = |p: &str| crate::matcher::anchored_regex(p);
        match class {
            "org.languagetool.rules.IsEnglishWordFilter" => {
                let positions: Vec<usize> = get("formPositions")?
                    .split(',')
                    .map(|n| n.parse().ok().filter(|&n| n >= 1))
                    .collect::<Option<_>>()?;
                let postags = match get("postags") {
                    Some(p) => {
                        let tags: Vec<_> = p.split(',').map(regex).collect::<Option<_>>()?;
                        // Lines 67-69: LT throws when the counts differ.
                        (tags.len() == positions.len()).then_some(())?;
                        Some(tags)
                    }
                    None => None,
                };
                Some(Self::IsEnglishWord { positions, postags })
            }
            "org.languagetool.rules.en.NoDisambiguationEnglishPartialPosTagFilter"
            | "org.languagetool.rules.ru.NoDisambiguationRussianPartialPosTagFilter" => {
                let regexp = regex(get("regexp")?)?;
                let two_groups = get("two_groups_regexp").is_some();
                // Lines 80-85: one capture group, or two with `two_groups_regexp`.
                (regexp.captures_len() - 1 == if two_groups { 2 } else { 1 }).then_some(())?;
                Some(Self::PartialPosTag {
                    no: get("no")?.parse().ok().filter(|&n| n >= 1)?,
                    regexp,
                    postag: regex(get("postag_regexp")?)?,
                    negate: get("negate_pos").is_some(),
                    prefix: get("prefix").unwrap_or_default().to_owned(),
                    suffix: get("suffix").unwrap_or_default().to_owned(),
                })
            }
            _ => None,
        }
    }

    /// Whether the match of `tokens[start..]` stands. `lasts[n - 1]` is the last token pattern
    /// element `n` matched (LT `getSkipCorrectedReference`).
    pub(crate) fn accepts(
        &self,
        texts: &dyn Fn(usize) -> Option<String>,
        start: usize,
        lasts: &[Option<usize>],
        lexicons: &FilterLexicons,
    ) -> bool {
        match self {
            Self::IsEnglishWord { positions, postags } => {
                let Some(english) = &lexicons.english else {
                    return false;
                };
                positions.iter().enumerate().all(|(i, &n)| {
                    let Some(word) = lasts.get(n - 1).copied().flatten().and_then(texts) else {
                        return false;
                    };
                    let tags = english.word_tags(&word);
                    match postags {
                        // `wordIsTaggedWith` (line 82): `matchesPosTagRegex`.
                        Some(p) => tags.iter().any(|t| p[i].is_match(t)),
                        // `wordIsTagged` (line 86): `isTagged`.
                        None => !tags.is_empty(),
                    }
                })
            }
            Self::PartialPosTag {
                no,
                regexp,
                postag,
                negate,
                prefix,
                suffix,
            } => {
                let Some(own) = &lexicons.own else {
                    return false;
                };
                // Line 77: `patternTokens[tokenPos - 1]`, not skip-corrected.
                let Some(text) = texts(start + no - 1) else {
                    return false;
                };
                let token = format!("{prefix}{text}{suffix}");
                let Some(caps) = regexp.captures(&token) else {
                    return false;
                };
                // Lines 87-90: group 1, then group 2 when there is one.
                let part: String = caps
                    .iter()
                    .skip(1)
                    .map(|g| g.map_or("", |g| g.as_str()))
                    .collect();
                let tags = own.word_tags(&part);
                // `partialTagHasRequiredTag` (lines 100-122).
                if *negate {
                    !tags.is_empty() && !tags.iter().any(|t| postag.is_match(t))
                } else {
                    tags.iter().any(|t| postag.is_match(t))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Words(&'static [(&'static str, &'static str)]);

    impl Lexicon for Words {
        fn word_tags(&self, word: &str) -> Vec<String> {
            self.0
                .iter()
                .filter(|(w, _)| *w == word)
                .map(|(_, t)| (*t).to_owned())
                .collect()
        }

        fn similar_words(&self, _word: &str) -> Option<Vec<String>> {
            None
        }
    }

    fn texts(words: &'static [&'static str]) -> impl Fn(usize) -> Option<String> {
        move |i| words.get(i).map(|w| (*w).to_owned())
    }

    #[test]
    fn english_words_need_the_english_tagger() {
        let f = DisambigFilter::compile(
            "org.languagetool.rules.IsEnglishWordFilter",
            "formPositions:2",
        )
        .unwrap();
        let lex = FilterLexicons {
            own: None,
            english: Some(Arc::new(Words(&[("Objects", "NNS")]))),
        };
        let lasts = [Some(0), Some(1)];
        assert!(f.accepts(&texts(&["Java", "Objects"]), 0, &lasts, &lex));
        assert!(!f.accepts(&texts(&["mit", "Programmierung"]), 0, &lasts, &lex));
        // No English tagger: rejected (line 55).
        assert!(!f.accepts(
            &texts(&["Java", "Objects"]),
            0,
            &lasts,
            &FilterLexicons::default()
        ));
    }

    #[test]
    fn english_words_with_postags() {
        let f = DisambigFilter::compile(
            "org.languagetool.rules.IsEnglishWordFilter",
            "formPositions:1 postags:VB[PD]",
        )
        .unwrap();
        let lex = FilterLexicons {
            own: None,
            english: Some(Arc::new(Words(&[("made", "VBD"), ("make", "VB")]))),
        };
        assert!(f.accepts(&texts(&["made"]), 0, &[Some(0)], &lex));
        assert!(!f.accepts(&texts(&["make"]), 0, &[Some(0)], &lex));
        // Counts that differ: LT throws, the rule stays inert here.
        assert!(
            DisambigFilter::compile(
                "org.languagetool.rules.IsEnglishWordFilter",
                "formPositions:1,2 postags:VB"
            )
            .is_none()
        );
    }

    #[test]
    fn partial_postag_tags_the_captured_part() {
        let f = DisambigFilter::compile(
            "org.languagetool.rules.en.NoDisambiguationEnglishPartialPosTagFilter",
            "no:1 regexp:([a-z]{3,20})-?wise postag_regexp:NN(:UN?)?",
        )
        .unwrap();
        let lex = FilterLexicons {
            own: Some(Arc::new(Words(&[("money", "NN:UN"), ("other", "JJ")]))),
            english: None,
        };
        assert!(f.accepts(&texts(&["moneywise"]), 0, &[Some(0)], &lex));
        assert!(!f.accepts(&texts(&["otherwise"]), 0, &[Some(0)], &lex));
        assert!(!f.accepts(&texts(&["Wise"]), 0, &[Some(0)], &lex));
        assert!(DisambigFilter::compile("org.languagetool.rules.SomethingElse", "no:1").is_none());
    }
}
