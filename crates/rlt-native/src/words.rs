//! Tagging one word as the language's LanguageTool tagger does, shared by the engine (for each
//! token of a sentence) and by [`NativeLexicon`] (for a word on its own, as LT's rule filters tag
//! one).

use std::borrow::Cow;
use std::sync::Arc;

use rlt_core::{Lexicon, Span, Token, push_unique};
use rlt_lang::{Normalization, WordTagger, WordTokenizer};
use rlt_morfologik::Dictionary;
use rlt_morfologik::speller::Speller;
use rlt_spell::LtSpelling;

use crate::german::Sentence;
use crate::tagger::Tagger;
use crate::{case, is_combining_mark};

/// The lexical half of the engine: the dictionary and how a word is looked up in it.
#[derive(Clone)]
pub(crate) struct WordAnalyzer {
    pub(crate) tagger: Arc<Tagger>,
    pub(crate) word_tagger: WordTagger,
    /// How surface forms are normalized to their dictionary-lookup key (Arabic strips tashkeel; the
    /// default `None` is a no-op, so en/de/ru stay byte-identical).
    pub(crate) normalization: Normalization,
}

impl WordAnalyzer {
    /// Add the readings of a sentence's `tokens`, as the language's tagger gives them. `text` is the
    /// sentence, which starts at byte `base` of the document.
    pub(crate) fn tag(&self, text: &str, base: usize, tokens: &mut [Token]) {
        match (self.word_tagger, &self.tagger.german) {
            (WordTagger::German, Some(german)) => {
                let (pieces, places) = with_whitespace(text, base, tokens);
                let sentence = Sentence::new(&pieces, &self.tagger, german);
                let mut readings = vec![Vec::new(); places.len()];
                let mut next = 0;
                sentence.tag(|piece, found| {
                    if places.get(next) == Some(&piece) {
                        readings[next] = found;
                        next += 1;
                    }
                });
                for (token, found) in tokens.iter_mut().zip(readings) {
                    for reading in found {
                        token.add_reading(reading);
                    }
                }
            }
            (WordTagger::English, _) => {
                for token in tokens {
                    self.en_tag_token(token);
                }
            }
            (WordTagger::Lookup | WordTagger::German, _) => {
                for token in tokens {
                    let text = token.text.clone();
                    self.tagger.tag_token_as(token, &self.lookup_key(&text));
                }
            }
        }
    }

    /// Whether `word` is in the lexicon, directly or as a compound.
    pub(crate) fn is_known(&self, word: &str) -> bool {
        let key = self.lookup_key(word);
        self.tagger.is_known(&key)
            || (self.tagger.german.as_ref()).is_some_and(|g| g.splitter.split(&key).len() > 1)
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
        tagged = lookup(&case::uppercase_first_char(&lower));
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
    /// The POS dictionary as a morfologik automaton, for `findSimilarWords`.
    pos_dict: Option<Dictionary>,
    /// The language's spelling rule and multi-word speller.
    spelling: Option<Arc<LtSpelling>>,
}

/// What [`NativeLexicon`] holds besides the engine's own word analysis.
pub(crate) struct LexiconParts {
    pub(crate) word_tokenizer: WordTokenizer,
    pub(crate) elision: &'static [&'static str],
    pub(crate) pos_dict: Option<Dictionary>,
    pub(crate) spelling: Option<Arc<LtSpelling>>,
}

impl NativeLexicon {
    pub(crate) fn new(words: WordAnalyzer, parts: LexiconParts) -> Self {
        Self {
            words,
            word_tokenizer: parts.word_tokenizer,
            elision: parts.elision,
            pos_dict: parts.pos_dict,
            spelling: parts.spelling,
        }
    }
}

impl Lexicon for NativeLexicon {
    fn word_tags(&self, word: &str) -> Vec<String> {
        let end = word.len();
        let mut token = Token::new(word, Span { start: 0, end });
        self.words.tag(word, 0, std::slice::from_mut(&mut token));
        let mut tags = Vec::new();
        for tag in token.tags() {
            push_unique(&mut tags, tag);
        }
        tags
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

    /// For German, `GermanSpellerRule.match` on the word; for other languages `isMisspelled`.
    fn is_reported(&self, word: &str) -> Option<bool> {
        let spelling = self.spelling.as_ref()?;
        Some(match (spelling.german(), &self.words.tagger.german) {
            (Some(speller), Some(german)) => {
                crate::german::reports(speller, &self.words, german, word)
            }
            _ => spelling.is_misspelled(word),
        })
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
        let (pieces, _) = with_whitespace(text, 0, &tokens);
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

/// The tokens' texts with each character between them as a piece of its own, as LT's word tokenizers
/// give them, and where the tokens are among the pieces. `text` starts at byte `base` of the
/// document the tokens' spans refer to.
fn with_whitespace<'t>(
    text: &'t str,
    base: usize,
    tokens: &'t [Token],
) -> (Vec<&'t str>, Vec<usize>) {
    let mut pieces = Vec::with_capacity(2 * tokens.len() + 1);
    let mut places = Vec::with_capacity(tokens.len());
    let mut pos = 0;
    for token in tokens {
        chars_of(text, pos, token.span.start - base, &mut pieces);
        places.push(pieces.len());
        pieces.push(token.text.as_str());
        pos = pos.max(token.span.end - base);
    }
    chars_of(text, pos, text.len(), &mut pieces);
    (pieces, places)
}

/// Each character of `text[from..to]`, as its own piece.
fn chars_of<'t>(text: &'t str, from: usize, to: usize, pieces: &mut Vec<&'t str>) {
    if let Some(g) = text.get(from..to) {
        pieces.extend(g.char_indices().map(|(i, c)| &g[i..i + c.len_utf8()]));
    }
}
