//! Sentence segmentation by the rules of LanguageTool's `segment.srx`.
//!
//! A port of `SrxTextIterator`, `RuleMatcher` and `RuleManager` of the library LT uses
//! (`net.loomchild:segment` 2.0.3), with the parser cut down to what `segment.srx` has. A break rule
//! proposes a position where its `beforebreak` ends and its `afterbreak` starts; the position holds
//! unless one of the no-break rules before it matches there, with a `beforebreak` that ends and an
//! `afterbreak` that starts at that position, wherever else they may match.
//!
//! LT asks for the rules of `<code>_two`, which is "two line breaks end a paragraph" in the file
//! (`SRXSentenceTokenizer.java`, v6.8, `setSingleLineBreaksMarksParagraph(false)`).
//!
//! One difference is left: the library limits `*` and `+` in a no-break rule's `beforebreak` to 100
//! repetitions, since Java's look-behind must be finite; here they are unlimited.

use std::ops::Range;

use fancy_regex::Regex as FancyRegex;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use regex::Regex;
use rlt_core::java_regex;

use crate::NativeError;

/// The rules of one language, compiled.
pub struct Segmenter {
    /// The no-break rules, in the order of the file.
    exceptions: Vec<Exception>,
    breaks: Vec<Break>,
}

/// A rule with `break="yes"`.
struct Break {
    before: Regex,
    /// Anchored to the start; `None` if any text may follow.
    after: Option<Regex>,
    /// How many of the exceptions come before it, and so may overrule it.
    exceptions: usize,
}

/// A rule with `break="no"`.
struct Exception {
    /// What follows the position, anchored to the start: the quicker test, so it is made first.
    after: Option<Regex>,
    /// `(?<=beforebreak)`; `None` if any text may come before.
    before: Option<FancyRegex>,
}

impl Segmenter {
    /// Build from the contents of `segment.srx`, compiling the rules for `lang` (e.g. `"en"`).
    ///
    /// # Errors
    /// Returns [`NativeError::Srx`] if the XML or one of the language's rules does not parse.
    pub fn from_srx(srx_xml: &str, lang: &str) -> Result<Self, NativeError> {
        let document = Document::parse(srx_xml)?;
        let mut out = Self {
            exceptions: Vec::new(),
            breaks: Vec::new(),
        };
        for rule in document.rules_for(&format!("{lang}_two"))? {
            let after = (!rule.after.is_empty())
                .then(|| compile(&format!("^(?:{})", java(&rule.after))))
                .transpose()?;
            if rule.breaks {
                out.breaks.push(Break {
                    before: compile(&java(&rule.before))?,
                    after,
                    exceptions: out.exceptions.len(),
                });
            } else {
                let before = (!rule.before.is_empty()).then(|| {
                    FancyRegex::new(&format!("(?<={})", look_arounds(&java(&rule.before))))
                });
                let before = before
                    .transpose()
                    .map_err(|e| NativeError::Srx(format!("rule {:?}: {e}", rule.before)))?;
                out.exceptions.push(Exception { after, before });
            }
        }
        Ok(out)
    }

    /// Byte ranges of the sentences in `text`, which they cover without gaps.
    #[must_use]
    pub fn sentence_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut finders: Vec<Finder> = self.breaks.iter().filter_map(|b| b.find(text)).collect();
        while let Some(next) = finders.iter().min_by_key(|f| f.position) {
            let end = next.position;
            if end > start && end < text.len() && !self.is_excepted(next.rule, text, end) {
                out.push(start..end);
                start = end;
                // `cutMatchers`: a rule does not look back into the sentence before.
                finders.retain_mut(|f| f.start >= end || f.restart(end));
            }
            finders.retain_mut(|f| f.position > end || f.advance_past(end));
        }
        if start < text.len() {
            out.push(start..text.len());
        }
        out
    }

    /// `isException`, the other way round: whether a no-break rule before `rule` matches at `at`.
    fn is_excepted(&self, rule: &Break, text: &str, at: usize) -> bool {
        // The look-behind is tried at `at`; one more character is enough for a `\b` there, and keeps
        // the search from going through the rest of the text.
        let next = text[at..].chars().next().map_or(0, char::len_utf8);
        let upto = &text[..at + next];
        self.exceptions[..rule.exceptions].iter().any(|e| {
            (e.after.as_ref()).is_none_or(|a| a.is_match(&text[at..]))
                && (e.before.as_ref()).is_none_or(|b| {
                    // An error is the backtracking limit; the position then holds.
                    let found = b.find_from_pos(upto, at);
                    found.is_ok_and(|m| m.is_some_and(|m| m.start() == at))
                })
        })
    }
}

impl Break {
    /// The rule's first match in `text`.
    fn find<'a>(&'a self, text: &'a str) -> Option<Finder<'a>> {
        let mut finder = Finder {
            rule: self,
            text,
            region: 0,
            next: 0,
            start: 0,
            position: 0,
        };
        finder.advance().then_some(finder)
    }
}

/// `RuleMatcher`: a break rule's matches in a text, one after another.
struct Finder<'a> {
    rule: &'a Break,
    text: &'a str,
    /// Where the text begins for this rule (Java's region, whose bounds are opaque and anchoring).
    region: usize,
    /// Where to look for the next match, within the region.
    next: usize,
    /// Where the match starts.
    start: usize,
    /// Where the `beforebreak` ends: the proposed break.
    position: usize,
}

impl Finder<'_> {
    /// Go to the next match; `false` if there is none.
    fn advance(&mut self) -> bool {
        let text = &self.text[self.region..];
        while self.next <= text.len() {
            let Some(m) = self.rule.before.find_at(text, self.next) else {
                return false;
            };
            self.next = if m.is_empty() {
                let step = text[m.end()..].chars().next().map_or(1, char::len_utf8);
                m.end() + step
            } else {
                m.end()
            };
            let after = self.rule.after.as_ref();
            if after.is_none_or(|a| a.is_match(&text[m.end()..])) {
                self.start = self.region + m.start();
                self.position = self.region + m.end();
                return true;
            }
        }
        false
    }

    /// Go to the first match whose position is after `at`.
    fn advance_past(&mut self, at: usize) -> bool {
        loop {
            if !self.advance() {
                return false;
            }
            if self.position > at {
                return true;
            }
        }
    }

    /// Go to the first match in the text from `at` on.
    fn restart(&mut self, at: usize) -> bool {
        self.region = at;
        self.next = 0;
        self.advance()
    }
}

/// A rule as the file has it.
struct Rule {
    breaks: bool,
    before: String,
    after: String,
}

/// The rule sets of the file by name, and which languages use them.
#[derive(Default)]
struct Document {
    cascade: bool,
    sets: Vec<(String, Vec<Rule>)>,
    /// `languagepattern` and the name of the rule set.
    maps: Vec<(String, String)>,
}

impl Document {
    fn parse(xml: &str) -> Result<Self, NativeError> {
        let mut reader = Reader::from_str(xml);
        let mut out = Self::default();
        loop {
            let at = reader.buffer_position();
            let failed =
                |e: quick_xml::Error| NativeError::Srx(format!("segment.srx at byte {at}: {e}"));
            let element = match reader.read_event().map_err(failed)? {
                Event::Start(e) | Event::Empty(e) => e,
                Event::Eof => return Ok(out),
                _ => continue,
            };
            match element.local_name().as_ref() {
                "header" => {
                    out.cascade = attribute(&element, "cascade")?.as_deref() == Some("yes");
                }
                "languagerule" => {
                    let name = attribute(&element, "languagerulename")?.unwrap_or_default();
                    out.sets.push((name, Vec::new()));
                }
                "rule" => {
                    let breaks = attribute(&element, "break")?.as_deref() != Some("no");
                    if let Some((_, rules)) = out.sets.last_mut() {
                        rules.push(Rule {
                            breaks,
                            before: String::new(),
                            after: String::new(),
                        });
                    }
                }
                part @ ("beforebreak" | "afterbreak") => {
                    let before = part == "beforebreak";
                    let raw = reader.read_text(element.name()).map_err(failed)?;
                    let text = quick_xml::escape::unescape(&raw)
                        .map_err(|e| NativeError::Srx(format!("segment.srx at byte {at}: {e}")))?;
                    if let Some(rule) = out.sets.last_mut().and_then(|(_, r)| r.last_mut()) {
                        let part = if before {
                            &mut rule.before
                        } else {
                            &mut rule.after
                        };
                        *part = text.into_owned();
                    }
                }
                "languagemap" => out.maps.push((
                    attribute(&element, "languagepattern")?.unwrap_or_default(),
                    attribute(&element, "languagerulename")?.unwrap_or_default(),
                )),
                _ => {}
            }
        }
    }

    /// The rules for a language code: those of each rule set whose map matches the whole code, or of
    /// the first alone if the file does not cascade.
    fn rules_for(&self, code: &str) -> Result<Vec<&Rule>, NativeError> {
        let mut out = Vec::new();
        for (pattern, name) in &self.maps {
            if compile(&format!("^(?:{})$", java(pattern)))?.is_match(code) {
                let set = self.sets.iter().find(|(n, _)| n == name);
                out.extend(set.into_iter().flat_map(|(_, rules)| rules));
                if !self.cascade {
                    break;
                }
            }
        }
        Ok(out)
    }
}

fn attribute(element: &BytesStart<'_>, key: &str) -> Result<Option<String>, NativeError> {
    let failed = |e: String| NativeError::Srx(format!("segment.srx attribute: {e}"));
    for a in element.attributes() {
        let a = a.map_err(|e| failed(e.to_string()))?;
        if a.key.as_ref() == key {
            let value = a.normalized_value(XmlVersion::Implicit1_0);
            return Ok(Some(value.map_err(|e| failed(e.to_string()))?.into_owned()));
        }
    }
    Ok(None)
}

/// A Java pattern in `regex`'s syntax, with Java's character classes.
fn java(pattern: &str) -> String {
    java_regex::java_classes(&java_regex::translate(pattern)).into_owned()
}

/// `pattern` for `fancy-regex`, which has no ASCII mode for a part of a pattern.
fn look_arounds(pattern: &str) -> String {
    let boundary = "(?:(?<=[0-9A-Za-z_])(?![0-9A-Za-z_])|(?<![0-9A-Za-z_])(?=[0-9A-Za-z_]))";
    pattern.replace(java_regex::ASCII_BOUNDARY, boundary)
}

fn compile(pattern: &str) -> Result<Regex, NativeError> {
    Regex::new(pattern).map_err(|e| NativeError::Srx(format!("segment.srx pattern: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<srx xmlns="http://www.lisa.org/srx20" version="2.0">
<header segmentsubflows="yes" cascade="yes"></header>
<body>
<languagerules>
<languagerule languagerulename="Lines"><rule break="yes"><beforebreak>\n\n</beforebreak></rule></languagerule>
<languagerule languagerulename="English">
<!-- <rule break="yes"><beforebreak>a</beforebreak></rule> -->
<rule break="no"><beforebreak>\b(Mr|L(ieu)?t)\.\s</beforebreak><afterbreak></afterbreak></rule>
<rule break="no"><beforebreak>[.\s](?!(on|it))\p{L}{1,2}\.\s</beforebreak><afterbreak>[\p{N}\p{Ll}]</afterbreak></rule>
</languagerule>
<languagerule languagerulename="German"><rule break="no"><beforebreak>Hr\.\s</beforebreak></rule></languagerule>
<languagerule languagerulename="Default">
<rule break="yes"><beforebreak>[.?]\s</beforebreak><afterbreak></afterbreak></rule>
<rule break="yes"><beforebreak></beforebreak><afterbreak>&lt;0</afterbreak></rule>
</languagerule>
</languagerules>
<maprules>
<languagemap languagepattern="[a-z]{2,3}_two" languagerulename="Lines"></languagemap>
<languagemap languagepattern="(EN|en).*" languagerulename="English"></languagemap>
<languagemap languagepattern="(DE|de).*" languagerulename="German"></languagemap>
<languagemap languagepattern=".*" languagerulename="Default"></languagemap>
</maprules>
</body>
</srx>"#;

    fn split<'a>(xml: &str, lang: &str, text: &'a str) -> Vec<&'a str> {
        let segmenter = Segmenter::from_srx(xml, lang).expect("rules");
        let ranges = segmenter.sentence_ranges(text);
        ranges.into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn a_language_has_its_own_exceptions() {
        let text = "Mr. Smith left. Hr. Meier came.";
        assert_eq!(
            split(SRX, "en", text),
            ["Mr. Smith left. ", "Hr. ", "Meier came."]
        );
        assert_eq!(
            split(SRX, "de", text),
            ["Mr. ", "Smith left. ", "Hr. Meier came."]
        );
        assert_eq!(split(SRX, "en", "Yes, Lt. Smith."), ["Yes, Lt. Smith."]);
    }

    #[test]
    fn blank_lines_end_a_sentence() {
        assert_eq!(
            split(SRX, "en", "Title\n\nText\nmore."),
            ["Title\n\n", "Text\nmore."]
        );
    }

    #[test]
    fn an_exception_holds_wherever_its_matches_overlap() {
        // " e. " and " g. " share their space.
        assert_eq!(
            split(SRX, "en", "So e. g. this. No."),
            ["So e. g. this. ", "No."]
        );
        // The look-ahead keeps the exception from words.
        assert_eq!(
            split(SRX, "en", "Look at it. 3 left."),
            ["Look at it. ", "3 left."]
        );
    }

    #[test]
    fn an_empty_beforebreak_breaks_where_the_rest_follows() {
        assert_eq!(split(SRX, "en", "ä<0é<0"), ["ä", "<0é", "<0"]);
        assert_eq!(split(SRX, "en", ""), [""; 0]);
    }

    #[test]
    fn without_cascade_the_first_map_is_the_only_one() {
        let xml = SRX.replace(r#"cascade="yes""#, r#"cascade="no""#);
        assert_eq!(
            split(&xml, "en", "One. Two.\n\nThree."),
            ["One. Two.\n\n", "Three."]
        );
    }

    #[test]
    fn malformed_files_are_errors() {
        for (from, to) in [("</srx>", "</x>"), ("[.?]", "[.?"), ("(?!(on|it))", "(?!")] {
            let xml = SRX.replace(from, to);
            assert!(Segmenter::from_srx(&xml, "en").is_err(), "{to}");
        }
    }

    #[test]
    fn every_language_compiles_its_rules_of_the_real_file() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        for cfg in rlt_lang::LANGUAGES {
            let segmenter = Segmenter::from_srx(&xml, cfg.code).expect(cfg.code);
            assert!(segmenter.breaks.len() > 5 && segmenter.exceptions.len() > 5);
        }
    }
}
