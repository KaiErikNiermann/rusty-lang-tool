//! LanguageTool's `EnglishChunkFilter` (LT 6.8, `org/languagetool/chunking/EnglishChunkFilter.java`),
//! which marks noun phrases as singular or plural.

/// One OpenNLP token as the filter sees it: its raw chunk tag, and whether the LanguageTool token
/// it aligns with has a reading tagged `NNS` (false when it aligns with none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterInput<'a> {
    /// The chunk tag `ChunkerME` gave the token.
    pub raw: &'a str,
    /// `hasNounWithPluralReading` (EnglishChunkFilter.java:120-129).
    pub plural: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChunkType {
    Singular,
    Plural,
}

/// `isBeginningOfNounPhrase` (lines 82-84): the token's tags contain `B-NP`.
fn is_begin(t: &FilterInput<'_>) -> bool {
    t.raw == "B-NP"
}

/// `isContinuationOfNounPhrase` (lines 96-98): the token's tags contain `I-NP`.
fn is_continuation(t: &FilterInput<'_>) -> bool {
    t.raw == "I-NP"
}

/// `isEndOfNounPhrase` (lines 86-94): the last token, or one not followed by `I-NP`.
fn is_end(tokens: &[FilterInput<'_>], i: usize) -> bool {
    i + 2 > tokens.len() || !is_continuation(&tokens[i + 1])
}

/// `getChunkType` (lines 103-118): plural if any token from `start` up to the first one that is
/// neither `B-NP` nor `I-NP` has a plural noun reading. The run continues across a second `B-NP`.
fn chunk_type(tokens: &[FilterInput<'_>], start: usize) -> ChunkType {
    let plural = tokens[start..]
        .iter()
        .take_while(|t| is_begin(t) || is_continuation(t))
        .any(|t| t.plural);
    if plural {
        ChunkType::Plural
    } else {
        ChunkType::Singular
    }
}

/// `endOfNounPhraseIsSingular` (lines 73-80): the chunk type counted from the first end of a noun
/// phrase at or after `i`.
fn end_is_singular(tokens: &[FilterInput<'_>], i: usize) -> bool {
    (i..tokens.len())
        .find(|&j| is_end(tokens, j))
        .is_some_and(|j| chunk_type(tokens, j) == ChunkType::Singular)
}

/// `EnglishChunkFilter.filter` (lines 38-71): the chunk tags of each token afterwards.
///
/// A token keeps its raw tag unless the filter gives it `B-NP-*`, `E-NP-*` or `I-NP-*` tags, in
/// that order; `E-` replaces `I-` on the last token of a noun phrase.
#[must_use]
pub fn filter<'a>(tokens: &[FilterInput<'a>]) -> Vec<Vec<&'a str>> {
    let mut result = Vec::with_capacity(tokens.len());
    let mut current: Option<ChunkType> = None;
    for (i, token) in tokens.iter().enumerate() {
        let mut tags: Vec<&'a str> = Vec::new();
        if is_begin(token) {
            // Lines 45-54: singular if the phrase from here is, or its end is (line 46).
            if chunk_type(tokens, i) == ChunkType::Singular || end_is_singular(tokens, i) {
                tags.push("B-NP-singular");
                current = Some(ChunkType::Singular);
            } else {
                tags.push("B-NP-plural");
                current = Some(ChunkType::Plural);
            }
        }
        if let Some(kind) = current
            && is_end(tokens, i)
        {
            tags.push(match kind {
                ChunkType::Singular => "E-NP-singular",
                ChunkType::Plural => "E-NP-plural",
            });
            current = None;
        }
        if let Some(kind) = current
            && is_continuation(token)
        {
            tags.push(match kind {
                ChunkType::Singular => "I-NP-singular",
                ChunkType::Plural => "I-NP-plural",
            });
        }
        if tags.is_empty() {
            tags.push(token.raw);
        }
        result.push(tags);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tokens: &[(&'static str, bool)]) -> Vec<Vec<&'static str>> {
        let input: Vec<FilterInput<'static>> = tokens
            .iter()
            .map(|&(raw, plural)| FilterInput { raw, plural })
            .collect();
        filter(&input)
    }

    #[test]
    fn singular_phrase_gets_begin_inside_end() {
        // Lines 44-48 (B-), 60-62 (I-), 56-58 (E- on the last I-NP).
        assert_eq!(
            run(&[
                ("B-NP", false),
                ("I-NP", false),
                ("I-NP", false),
                ("B-VP", false)
            ]),
            [
                vec!["B-NP-singular"],
                vec!["I-NP-singular"],
                vec!["E-NP-singular"],
                vec!["B-VP"],
            ]
        );
    }

    #[test]
    fn plural_reading_makes_the_phrase_plural() {
        // Lines 49-51 and 113-114: "ten books".
        assert_eq!(
            run(&[("B-NP", false), ("I-NP", true), ("O", false)]),
            [vec!["B-NP-plural"], vec!["E-NP-plural"], vec!["O"]]
        );
    }

    #[test]
    fn one_token_phrase_gets_begin_and_end() {
        // Lines 47 and 57 on the same token; the last token is always an end (line 87).
        assert_eq!(run(&[("B-NP", true)]), [vec!["B-NP-plural", "E-NP-plural"]]);
    }

    #[test]
    fn chunk_type_runs_across_a_second_begin() {
        // getChunkType only stops at a token that is neither B-NP nor I-NP (line 107), so the
        // plural reading of the second phrase makes the first plural too.
        assert_eq!(
            run(&[("B-NP", false), ("B-NP", true), ("O", false)]),
            [
                vec!["B-NP-plural", "E-NP-plural"],
                vec!["B-NP-plural", "E-NP-plural"],
                vec!["O"],
            ]
        );
    }

    #[test]
    fn singular_end_overrides_a_plural_start() {
        // Line 46: endOfNounPhraseIsSingular counts from the phrase's last token (lines 73-80),
        // so a plural word before a singular head gives a singular phrase.
        assert_eq!(
            run(&[("B-NP", true), ("I-NP", false), ("O", false)]),
            [vec!["B-NP-singular"], vec!["E-NP-singular"], vec!["O"]]
        );
    }

    #[test]
    fn stray_inside_tag_keeps_its_raw_tag() {
        // An I-NP with no open phrase gets no new tag and keeps its raw one (lines 60, 63-67).
        assert_eq!(
            run(&[
                ("I-NP", false),
                ("B-NP", false),
                ("I-NP", false),
                ("B-VP", false)
            ]),
            [
                vec!["I-NP"],
                vec!["B-NP-singular"],
                vec!["E-NP-singular"],
                vec!["B-VP"],
            ]
        );
    }
}
