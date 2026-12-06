//! The word lookups LanguageTool's Java rule filters make outside the sentence being checked.
//!
//! Filters such as `FindSuggestionsFilter` tag a word on its own (`getTagger().tag(List.of(word))`)
//! and ask a speller for similar words. [`Lexicon`] is the seam to the data that answers them,
//! loaded by the engine; a matcher without one skips the rules whose filter needs it.

/// Word lookups for one language, as LT's rule filters make them.
///
/// Implementations are read-only after construction, so one value can serve every matcher thread.
pub trait Lexicon: Send + Sync {
    /// The POS tags the language's tagger gives `word` on its own, without sentence context (LT
    /// `language.getTagger().tag(Collections.singletonList(word))`).
    ///
    /// Empty if the tagger does not know the word.
    fn word_tags(&self, word: &str) -> Vec<String>;

    /// The words of the POS dictionary one edit from `word`, in morfologik's order (LT
    /// `new MorfologikSpeller(posDict).findSimilarWords(word)`, as `FindSuggestionsFilter` calls it).
    ///
    /// `None` if this lexicon has no speller over the POS dictionary.
    fn similar_words(&self, word: &str) -> Option<Vec<String>>;
}
