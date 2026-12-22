//! Tagging one word as the language's LanguageTool tagger does, shared by the engine (for each
//! token of a sentence) and by [`NativeLexicon`] (for a word on its own, as LT's rule filters tag
//! one).

use std::borrow::Cow;
use std::sync::Arc;

use rlt_core::{Lexicon, Span, Token, push_unique};
use rlt_lang::{Compounding, Normalization, WordTagger, WordTokenizer};
use rlt_morfologik::Dictionary;
use rlt_morfologik::speller::Speller;
use rlt_spell::LtSpelling;

use crate::tagger::Tagger;
use crate::{case, compound, is_combining_mark};

/// The lexical half of the engine: the dictionary and how a word is looked up in it.
#[derive(Clone)]
pub(crate) struct WordAnalyzer {
    pub(crate) tagger: Arc<Tagger>,
    pub(crate) word_tagger: WordTagger,
    /// Compound-word splitting rules, if the language compounds (German); `None` otherwise.
    pub(crate) compounds: Option<&'static Compounding>,
    /// How surface forms are normalized to their dictionary-lookup key (Arabic strips tashkeel; the
    /// default `None` is a no-op, so en/de/ru stay byte-identical).
    pub(crate) normalization: Normalization,
}

impl WordAnalyzer {
    /// Add `token`'s readings: the dictionary's, as the language's tagger looks the word up; with
    /// `add_lowercase` (German at sentence start), its lower-case form's too; and, for an unknown
    /// word in a compounding language, those of its compound split.
    pub(crate) fn tag(&self, token: &mut Token, add_lowercase: bool) {
        // Tag by the normalized lookup key (Arabic: tashkeel stripped) while preserving the
        // token's surface text/span. en/de/ru + unvocalized input take the existing zero-alloc
        // `tag_token` path; only marked input allocates a stripped key.
        match (self.word_tagger, self.lookup_key(&token.text)) {
            (WordTagger::English, _) => self.en_tag_token(token),
            (WordTagger::Lookup, Cow::Borrowed(_)) => self.tagger.tag_token(token),
            (WordTagger::Lookup, Cow::Owned(key)) => self.tagger.tag_token_as(token, &key),
        }
        if add_lowercase {
            self.add_lowercase_analyses(token);
        }
        // Out-of-lexicon word + a compounding language → try a compound split, taking the head
        // constituent's analyses (so e.g. German `Haustür` is tagged, not flagged unknown).
        if token.tags.is_empty() {
            if let Some(rules) = self.compounds {
                // LT's GermanTagger tries a compound split first and only then a
                // dash-linked word's last part.
                if let Some(analyses) = compound::analyze_compound(&token.text, &self.tagger, rules)
                    .or_else(|| compound::analyze_hyphenated(&token.text, &self.tagger, rules))
                {
                    for wd in &analyses {
                        push_unique(&mut token.tags, &wd.tag);
                        push_unique(&mut token.lemmas, &wd.lemma);
                    }
                }
            }
        }
    }

    /// Whether `word` is in the lexicon, directly or as a compound.
    pub(crate) fn is_known(&self, word: &str) -> bool {
        let key = self.lookup_key(word);
        self.tagger.is_known(&key)
            || self
                .compounds
                .is_some_and(|rules| compound::is_compound(&key, &self.tagger, rules))
    }

    /// Whether LT's `EnglishTagger.tag` gives `word` a reading (v6.8, `EnglishTagger.java` lines
    /// 58-100): the word itself; its lower-case form unless it is lower-case or mixed-case; for an
    /// all-upper-case word, its capitalised form; for a word ending in `in'`, the `ing` form.
    pub(crate) fn en_is_tagged(&self, word: &str) -> bool {
        en_tagger_lookups(word, |key| self.tagger.is_known_exact(key))
    }

    /// Tag `token` as LT's `EnglishTagger.tag` does (see [`en_tagger_lookups`]).
    fn en_tag_token(&self, token: &mut Token) {
        let word = token.text.clone();
        en_tagger_lookups(&word, |key| self.tagger.tag_token_exact(token, key));
    }

    /// Add the analyses of `token`'s lower-case form when it differs ("Ich" also gets "ich").
    fn add_lowercase_analyses(&self, token: &mut Token) {
        let lower = token.text.to_lowercase();
        if lower == token.text {
            return;
        }
        if let Some(analyses) = self.tagger.analyses(&lower) {
            for wd in &analyses {
                push_unique(&mut token.tags, &wd.tag);
                push_unique(&mut token.lemmas, &wd.lemma);
            }
        }
    }

    /// The dictionary-lookup key for a surface form under this engine's normalization. For
    /// `StripCombiningMarks`, drop every nonspacing mark; otherwise borrow the surface unchanged
    /// (zero-cost for en/de/ru, and for Arabic input that carries no tashkeel).
    fn lookup_key<'a>(&self, surface: &'a str) -> Cow<'a, str> {
        if self.normalization == Normalization::StripCombiningMarks
            && surface.chars().any(is_combining_mark)
        {
            Cow::Owned(surface.chars().filter(|c| !is_combining_mark(*c)).collect())
        } else {
            Cow::Borrowed(surface)
        }
    }
}

/// The dictionary lookups of LT's `EnglishTagger.tag` (v6.8, `EnglishTagger.java` lines 58-89), in
/// order: `word`; its lower-case form when `word` is capitalised or all upper-case (not lower-case,
/// not mixed-case), *in addition to* the word's own readings; if neither had any, the capitalised form
/// of an all-upper-case word (`FRANCE` → `France`); if still none, for a word ending in `in'`, the
/// form ending in `ing` (and its lower-case form, under the same condition as above). `lookup(key)`
/// looks `key` up exactly, adding its readings if it is tagging, and says whether it had any; the
/// return value is whether any lookup did.
fn en_tagger_lookups(word: &str, mut lookup: impl FnMut(&str) -> bool) -> bool {
    let lower = word.to_lowercase();
    let all_upper = case::is_all_uppercase(word);
    let add_lower = lower != word && !case::is_mixed_case(word);
    let mut tagged = lookup(word);
    if add_lower {
        tagged |= lookup(&lower);
    }
    if !tagged && all_upper {
        let mut chars = lower.chars();
        let first_upper: String = chars
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(chars)
            .collect();
        tagged = lookup(&first_upper);
    }
    if !tagged && lower.ends_with("in'") {
        let g = if all_upper { "G" } else { "g" };
        let corrected = format!("{}{g}", &word[..word.len() - 1]);
        tagged = lookup(&corrected);
        if add_lower {
            tagged |= lookup(&corrected.to_lowercase());
        }
    }
    tagged
}

/// The word lookups LT's rule filters make, over the engine's dictionary and, when it has one, the
/// language's speller (see [`rlt_core::Lexicon`]).
pub struct NativeLexicon {
    words: WordAnalyzer,
    /// The engine's word tokenizer and elision clitics, for splitting a phrase as LT's
    /// `language.getWordTokenizer()` does.
    word_tokenizer: WordTokenizer,
    elision: &'static [&'static str],
    /// Add the lower-case form's readings, as the engine does for a sentence's first word: a word
    /// tagged alone is its list's first (German: `GermanTagger.java:295-299`, `pos == 0`).
    first_word_lowercase: bool,
    /// The POS dictionary as a morfologik automaton, for `findSimilarWords`.
    pos_dict: Option<Dictionary>,
    /// The language's spelling rule and multi-word speller.
    spelling: Option<Arc<LtSpelling>>,
}

/// What [`NativeLexicon`] holds besides the engine's own word analysis.
pub(crate) struct LexiconParts {
    pub(crate) word_tokenizer: WordTokenizer,
    pub(crate) elision: &'static [&'static str],
    pub(crate) first_word_lowercase: bool,
    pub(crate) pos_dict: Option<Dictionary>,
    pub(crate) spelling: Option<Arc<LtSpelling>>,
}

impl NativeLexicon {
    pub(crate) fn new(words: WordAnalyzer, parts: LexiconParts) -> Self {
        Self {
            words,
            word_tokenizer: parts.word_tokenizer,
            elision: parts.elision,
            first_word_lowercase: parts.first_word_lowercase,
            pos_dict: parts.pos_dict,
            spelling: parts.spelling,
        }
    }
}

impl Lexicon for NativeLexicon {
    fn word_tags(&self, word: &str) -> Vec<String> {
        let mut token = Token {
            text: word.to_owned(),
            span: Span {
                start: 0,
                end: word.len(),
            },
            tags: Vec::new(),
            lemmas: Vec::new(),
            chunks: None,
            immunized: false,
        };
        self.words.tag(&mut token, self.first_word_lowercase);
        token.tags
    }

    /// LT's `FindSuggestionsFilter` keeps one `MorfologikSpeller` with edit distance 1 (its
    /// default, `MorfologikSpeller.java` constructor with one argument) over the POS dictionary,
    /// for the whole process. This builds a new [`Speller`] per call instead. morfologik never
    /// resets the speller's `hMatrix` between searches (`Speller.java:118`, morfologik 2.1.9), and
    /// LT notes that reusing a speller can change its output (`MorfologikSpeller.getSuggestions`),
    /// so LT's words may depend on what the process looked up before; a fresh speller gives the
    /// words of a first lookup. Not measured.
    fn similar_words(&self, word: &str) -> Option<Vec<String>> {
        let mut speller = Speller::new(self.pos_dict.as_ref()?, 1).ok()?;
        Some(speller.find_similar_words(word))
    }

    fn is_misspelled(&self, word: &str) -> Option<bool> {
        Some(self.spelling.as_ref()?.is_misspelled(word))
    }

    /// LT's word tokenizers return each whitespace character as a token of its own, and the
    /// filters check those too; ours make no whitespace tokens, so the text between tokens is
    /// checked one character at a time.
    fn is_phrase_misspelled(&self, text: &str) -> Option<bool> {
        let spelling = self.spelling.as_ref()?;
        let mut tokens = Vec::new();
        crate::tokenize_words(
            self.word_tokenizer,
            self.elision,
            &self.words,
            text,
            0,
            &mut tokens,
        );
        let mut pos = 0;
        let mut pieces: Vec<&str> = Vec::with_capacity(2 * tokens.len() + 1);
        for token in &tokens {
            chars_of(text, pos, token.span.start, &mut pieces);
            pieces.push(&token.text);
            pos = pos.max(token.span.end);
        }
        chars_of(text, pos, text.len(), &mut pieces);
        Some(pieces.iter().any(|p| spelling.is_misspelled(p)))
    }

    fn is_listed_compound(&self, first: &str, last: &str) -> Option<bool> {
        self.spelling.as_ref()?.is_listed_compound(first, last)
    }

    fn multitoken_suggestions(&self, text: &str, accepted: bool) -> Option<Vec<String>> {
        Some(
            self.spelling
                .as_ref()?
                .multitoken_suggestions(text, accepted),
        )
    }
}

/// Each character of `text[from..to]`, as its own piece.
fn chars_of<'t>(text: &'t str, from: usize, to: usize, pieces: &mut Vec<&'t str>) {
    if let Some(g) = text.get(from..to) {
        pieces.extend(g.char_indices().map(|(i, c)| &g[i..i + c.len_utf8()]));
    }
}
