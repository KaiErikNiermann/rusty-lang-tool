//! LanguageTool's `AbstractFindSuggestionsFilter`: suggestions from a speller, kept when the tagger
//! gives them a wanted POS tag.
//!
//! Ported from LT v6.8, `languagetool-core/src/main/java/org/languagetool/rules/
//! AbstractFindSuggestionsFilter.java` (line numbers below are into that file), as English's
//! `FindSuggestionsFilter` (`languagetool-language-modules/en/.../rules/en/FindSuggestionsFilter.java`)
//! configures it: the speller is `findSimilarWords` over the POS dictionary, and there is no
//! synthesizer (`getSynthesizer` returns `null`, lines 254-256), so the synthesizer branch (lines 143-167)
//! and the `replacements2` fallback it feeds (lines 217-224) never run and are not ported.
//! `Mode:diacritics` and `wordFrom:inmarker` are not ported either: a rule that uses them is not
//! compiled ([`FindSuggestionsArgs::compile`]).

use std::sync::Arc;

use regex::Regex;

use crate::Lexicon;
use crate::string_tools::{is_all_uppercase, is_capitalized_word, uppercase_first_char};

/// `MAX_SUGGESTIONS` (line 40).
const MAX_SUGGESTIONS: usize = 10;

/// Which matched token the filter reads (`wordFrom`, resolved by `RuleFilter.getPosition`).
#[derive(Debug, Clone, Copy)]
pub(crate) enum WordFrom {
    /// `marker`, `marker+N` or `marker-N`: the first marker token, moved by `N`.
    Marker(i64),
    /// `N`: the match's `N`-th token (1-based), counted over the match's tokens rather than over
    /// pattern elements (LT passes the matched token slice, `PatternRuleMatcher.java:191`).
    Token(i64),
}

/// The filter's arguments, compiled.
#[derive(Debug, Clone)]
pub(crate) struct FindSuggestionsArgs {
    word_from: WordFrom,
    /// `desiredPostag`, matched against a whole tag (`matchesPosTagRegex`, i.e. Java `matches`).
    desired: Arc<Regex>,
    /// `priorityPostag`: suggestions with such a tag go first, in their order.
    priority: Option<Arc<Regex>>,
    /// `removeSuggestionsRegexp`: suggestions matching it in full are dropped.
    remove: Option<Arc<Regex>>,
    /// `suppressMatch:true`: drop the match when nothing was found.
    suppress_match: bool,
}

/// What the filter found for one match, applied to the rendered suggestions by [`finish`].
#[derive(Debug)]
pub(crate) struct Found {
    replacements: Vec<String>,
    suppress_match: bool,
}

/// A Java regex that must match a whole string.
fn full_match(pattern: &str) -> Option<Arc<Regex>> {
    crate::regex_cache::compile(&format!("^(?:{})$", crate::java_regex::translate(pattern)))
}

impl FindSuggestionsArgs {
    /// Compile the arguments (lines 60-70), or `None` for a missing `wordFrom`/`desiredPostag`, an
    /// invalid regex, or an option this port does not cover.
    pub(crate) fn compile(args: &[(String, String)]) -> Option<Self> {
        let get = |key: &str| args.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        // An absent regex is `Some(None)`; one that does not compile is `None`.
        let optional = |p: Option<&str>| p.map_or(Some(None), |p| full_match(p).map(Some));
        if get("Mode").is_some() {
            return None;
        }
        let from = get("wordFrom")?;
        let word_from = match from.strip_prefix("marker") {
            Some("") => WordFrom::Marker(0),
            Some(offset) => WordFrom::Marker(offset.trim_start_matches('+').parse().ok()?),
            None => WordFrom::Token(from.parse().ok()?),
        };
        Some(Self {
            word_from,
            desired: full_match(get("desiredPostag")?)?,
            priority: optional(get("priorityPostag"))?,
            remove: optional(get("removeSuggestionsRegexp"))?,
            suppress_match: get("suppressMatch").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        })
    }

    /// The index in `tokens` of the token the filter reads, given the match's token range and its
    /// first marker token (`RuleFilter.getPosition`, `RuleFilter.java:87-107`, which skips the
    /// sentence start); `None` where LT throws for an index outside the match.
    pub(crate) fn word_index(
        &self,
        range: &std::ops::Range<usize>,
        marker_start: usize,
        is_sentence_start: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let base = match self.word_from {
            WordFrom::Marker(offset) => {
                let mut i = marker_start;
                while i < range.end && is_sentence_start(i) {
                    i += 1;
                }
                i64::try_from(i).ok()? + offset
            }
            WordFrom::Token(n) => i64::try_from(range.start).ok()? + n - 1,
        };
        let i = usize::try_from(base).ok()?;
        (range.start..range.end).contains(&i).then_some(i)
    }

    /// The speller's suggestions for `word` that the tagger gives a desired tag, cased like `word`
    /// (lines 86-142). `None` if the lexicon has no speller.
    pub(crate) fn find(&self, word: &str, lexicon: &dyn Lexicon) -> Option<Found> {
        let capitalized = is_capitalized_word(word);
        let all_upper = is_all_uppercase(word);
        let mut replacements: Vec<String> = Vec::new();
        let mut priority_pos = 0;
        for suggestion in lexicon.similar_words(word)? {
            // Lines 115-117: the `break` leaves the loop over this suggestion's readings, and every
            // later suggestion hits it too.
            if replacements.len() >= 2 * MAX_SUGGESTIONS {
                break;
            }
            let tags = lexicon.word_tags(&suggestion);
            let has = |re: &Regex| tags.iter().any(|t| re.is_match(t));
            // Lines 119-124: the duplicate test compares the suggestion as found, though what is
            // stored may have been re-cased.
            if suggestion == word
                || !has(&self.desired)
                || replacements.contains(&suggestion)
                || replacements.contains(&suggestion.to_lowercase())
                || self
                    .remove
                    .as_ref()
                    .is_some_and(|re| re.is_match(&suggestion))
            {
                continue;
            }
            let mut replacement = suggestion;
            if all_upper {
                replacement = replacement.to_uppercase();
            }
            if capitalized {
                replacement = uppercase_first_char(&replacement);
            }
            if self.priority.as_deref().is_some_and(has) {
                replacements.insert(priority_pos, replacement);
                priority_pos += 1;
            } else {
                replacements.push(replacement);
            }
        }
        Some(Found {
            replacements,
            suppress_match: self.suppress_match,
        })
    }
}

/// The match's final suggestions from its rendered ones (lines 173-239): `{suggestion}`,
/// `{Suggestion}` and `{SUGGESTION}` in a suggestion expand to each found word; without such a
/// placeholder the found words follow the rule's own suggestions. `original` (the matched text) is
/// removed once. `None` when the match is suppressed (lines 178-180).
pub(crate) fn finish(found: &Found, rendered: Vec<String>, original: &str) -> Option<Vec<String>> {
    let finished = rendered
        .iter()
        .any(|k| !k.to_lowercase().contains("{suggestion}"));
    if found.replacements.is_empty() && found.suppress_match && !finished {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    let mut used = false;
    for s in rendered {
        let placeholder = [
            ("{suggestion}", None),
            ("{Suggestion}", Some(true)),
            ("{SUGGESTION}", Some(false)),
        ]
        .into_iter()
        .find(|(p, _)| s.contains(p));
        let Some((placeholder, case)) = placeholder else {
            if !out.contains(&s) {
                out.push(s);
            }
            continue;
        };
        used = true;
        for word in &found.replacements {
            if out.len() >= MAX_SUGGESTIONS {
                break;
            }
            let word = match case {
                None => word.clone(),
                Some(true) => uppercase_first_char(word),
                Some(false) => word.to_uppercase(),
            };
            // Lines 196-208: the duplicate test is on the word, not on the expanded suggestion.
            if !out.contains(&word) {
                out.push(s.replace(placeholder, &word));
            }
        }
    }
    if !used {
        for word in &found.replacements {
            if out.len() >= MAX_SUGGESTIONS {
                break;
            }
            if !out.contains(word) {
                out.push(word.clone());
            }
        }
    }
    if let Some(i) = out.iter().position(|s| s == original) {
        out.remove(i);
    }
    let mut distinct: Vec<String> = Vec::with_capacity(out.len());
    for s in out {
        if !distinct.contains(&s) {
            distinct.push(s);
        }
    }
    Some(distinct)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lexicon over literal tables.
    struct Table {
        similar: Vec<(&'static str, Vec<&'static str>)>,
        tags: Vec<(&'static str, Vec<&'static str>)>,
    }

    impl Lexicon for Table {
        fn word_tags(&self, word: &str) -> Vec<String> {
            self.tags
                .iter()
                .find(|(w, _)| *w == word)
                .map(|(_, t)| t.iter().map(|&t| t.to_owned()).collect())
                .unwrap_or_default()
        }

        fn similar_words(&self, word: &str) -> Option<Vec<String>> {
            Some(
                self.similar
                    .iter()
                    .find(|(w, _)| *w == word)
                    .map(|(_, s)| s.iter().map(|&s| s.to_owned()).collect())
                    .unwrap_or_default(),
            )
        }
    }

    fn args(spec: &str) -> FindSuggestionsArgs {
        let args: Vec<(String, String)> = spec
            .split_whitespace()
            .filter_map(|a| a.split_once(':'))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        FindSuggestionsArgs::compile(&args).expect("compiles")
    }

    fn lexicon() -> Table {
        Table {
            similar: vec![(
                "compete",
                vec!["competed", "complete", "compote", "competes", "Compete"],
            )],
            tags: vec![
                ("competed", vec!["VBD", "VBN"]),
                ("complete", vec!["JJ", "VB"]),
                ("compote", vec!["NN:UN"]),
                ("competes", vec!["VBZ"]),
                ("Compete", vec!["VB"]),
            ],
        }
    }

    #[test]
    fn keeps_suggestions_with_a_desired_tag_and_expands_the_placeholder() {
        // A_INFINITIVE (`grammar.xml`): `a compete` → `a competed|a complete|a compote`.
        let found = args("wordFrom:2 desiredPostag:JJ.*|VBN|NN:UN?")
            .find("compete", &lexicon())
            .expect("speller");
        assert_eq!(found.replacements, ["competed", "complete", "compote"]);
        let out = finish(&found, vec!["a {suggestion}".to_owned()], "a compete");
        assert_eq!(
            out.expect("kept"),
            ["a competed", "a complete", "a compote"]
        );
    }

    #[test]
    fn priority_tags_go_first_and_the_removal_regex_drops_matches() {
        let found = args("wordFrom:2 desiredPostag:JJ.*|VBN|NN:UN? priorityPostag:NN:UN")
            .find("compete", &lexicon())
            .expect("speller");
        assert_eq!(found.replacements, ["compote", "competed", "complete"]);
        let found = args("wordFrom:2 desiredPostag:VB.* removeSuggestionsRegexp:[A-Z].*")
            .find("compete", &lexicon())
            .expect("speller");
        assert_eq!(found.replacements, ["competed", "complete", "competes"]);
    }

    #[test]
    fn the_word_case_carries_over() {
        let lex = Table {
            similar: vec![("COMPETE", vec!["complete"]), ("Compete", vec!["complete"])],
            tags: vec![("complete", vec!["JJ"])],
        };
        let a = args("wordFrom:1 desiredPostag:JJ");
        assert_eq!(a.find("COMPETE", &lex).unwrap().replacements, ["COMPLETE"]);
        assert_eq!(a.find("Compete", &lex).unwrap().replacements, ["Complete"]);
    }

    #[test]
    fn without_a_placeholder_the_found_words_follow_and_the_original_goes() {
        let found = Found {
            replacements: vec!["think".into(), "thick".into(), "trick".into()],
            suppress_match: false,
        };
        assert_eq!(
            finish(&found, Vec::new(), "thick").expect("kept"),
            ["think", "trick"],
            "line 235 removes the matched text"
        );
        let suppressed = Found {
            replacements: Vec::new(),
            suppress_match: true,
        };
        assert_eq!(
            finish(&suppressed, vec!["x {suggestion}".into()], "y"),
            None
        );
        assert_eq!(
            finish(&suppressed, vec!["kept".into()], "y").expect("kept"),
            ["kept"],
            "a finished suggestion keeps the match (line 178)"
        );
        let reported = Found {
            replacements: Vec::new(),
            suppress_match: false,
        };
        assert_eq!(
            finish(&reported, vec!["x {suggestion}".into()], "y").expect("kept"),
            [] as [String; 0],
            "without suppressMatch the match is reported with no suggestion"
        );
    }

    #[test]
    fn word_from_resolves_against_the_match_tokens() {
        let start = |i| i == 0;
        let a = args("wordFrom:marker desiredPostag:VB");
        assert_eq!(a.word_index(&(0..4), 0, start), Some(1));
        assert_eq!(a.word_index(&(2..5), 3, start), Some(3));
        let a = args("wordFrom:2 desiredPostag:VB");
        assert_eq!(a.word_index(&(2..5), 2, start), Some(3));
        assert_eq!(a.word_index(&(2..3), 2, start), None);
        let a = args("wordFrom:marker+1 desiredPostag:VB");
        assert_eq!(a.word_index(&(2..5), 3, start), Some(4));
    }
}
