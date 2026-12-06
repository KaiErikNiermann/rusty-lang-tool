//! Cut `segment.srx` down to the rule sets one language uses, before the `srx` crate parses it.
//!
//! `srx::SRX` compiles the regexes of every `<languagerule>` in the file when it parses, and only
//! then picks a language's rules (`language_rules`). LanguageTool's `segment.srx` has 1 651 rules in
//! 33 rule sets, of which English uses two. Compiling them all peaked at about 111 MB natively for
//! any language, and in wasm a peak stays allocated, since linear memory never shrinks.
//!
//! [`non_capturing_beforebreaks`] then works around an `srx` bug (see its docs).
//!
//! The selection mirrors `srx` 0.1.4 (`SRX::language_rules`): each `<languagemap>` whose
//! `languagepattern`, anchored as `^pattern$`, matches the language code adds its rule set, in
//! document order, stopping after the first match unless the header says `cascade="yes"`.

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use regex::Regex;

use crate::NativeError;

/// A `<languagerule>` or `<languagemap>` element: its rule-set name and its byte range in the file.
struct Element {
    name: String,
    range: std::ops::Range<usize>,
}

/// The parts of `segment.srx` the selection needs.
#[derive(Default)]
struct Outline {
    cascade: bool,
    rule_sets: Vec<Element>,
    /// With each map's `languagepattern`.
    maps: Vec<(String, Element)>,
}

fn attr(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Result<Option<String>, NativeError> {
    for a in e.attributes() {
        let a = a.map_err(|err| NativeError::Srx(format!("segment.srx attribute: {err}")))?;
        if a.key.as_ref() == key {
            let value = a
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|err| NativeError::Srx(format!("segment.srx attribute: {err}")))?;
            return Ok(Some(value.into_owned()));
        }
    }
    Ok(None)
}

fn outline(xml: &str) -> Result<Outline, NativeError> {
    let mut reader = Reader::from_str(xml);
    let mut out = Outline::default();
    // The element being read, with its name, pattern and start offset.
    let mut open: Option<(String, String, Option<String>, usize)> = None;
    loop {
        let start = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        let event = reader
            .read_event()
            .map_err(|err| NativeError::Srx(format!("segment.srx at byte {start}: {err}")))?;
        let end = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        match event {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "header" => {
                out.cascade = attr(&e, "cascade")?.as_deref() == Some("yes");
            }
            Event::Start(e)
                if matches!(e.local_name().as_ref(), "languagerule" | "languagemap") =>
            {
                let name = attr(&e, "languagerulename")?.unwrap_or_default();
                let pattern = attr(&e, "languagepattern")?;
                open = Some((e.local_name().as_ref().to_owned(), name, pattern, start));
            }
            Event::Empty(e) if e.local_name().as_ref() == "languagemap" => {
                let name = attr(&e, "languagerulename")?.unwrap_or_default();
                let pattern = attr(&e, "languagepattern")?.unwrap_or_default();
                out.maps.push((
                    pattern,
                    Element {
                        name,
                        range: start..end,
                    },
                ));
            }
            Event::End(e) => {
                if let Some((tag, name, pattern, from)) =
                    open.take_if(|o| o.0 == e.local_name().as_ref())
                {
                    let el = Element {
                        name,
                        range: from..end,
                    };
                    if tag == "languagerule" {
                        out.rule_sets.push(el);
                    } else {
                        out.maps.push((pattern.unwrap_or_default(), el));
                    }
                }
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// `xml` with only the rule sets (and maps) that `lang` selects; the `srx` crate then picks the
/// same rules from it as from the whole file.
///
/// # Errors
/// [`NativeError::Srx`] if the XML or a `languagepattern` does not parse.
pub(crate) fn subset(xml: &str, lang: &str) -> Result<String, NativeError> {
    let o = outline(xml)?;
    let mut keep: Vec<&str> = Vec::new();
    let mut keep_maps: Vec<&std::ops::Range<usize>> = Vec::new();
    for (pattern, map) in &o.maps {
        let re = Regex::new(&format!("^{pattern}$")).map_err(|err| {
            NativeError::Srx(format!("segment.srx languagepattern {pattern:?}: {err}"))
        })?;
        if re.is_match(lang) {
            keep.push(&map.name);
            keep_maps.push(&map.range);
            if !o.cascade {
                break;
            }
        }
    }
    let mut drop: Vec<&std::ops::Range<usize>> = o
        .rule_sets
        .iter()
        .filter(|r| !keep.contains(&r.name.as_str()))
        .map(|r| &r.range)
        .chain(
            o.maps
                .iter()
                .map(|(_, m)| &m.range)
                .filter(|r| !keep_maps.contains(r)),
        )
        .collect();
    drop.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(xml.len());
    let mut at = 0;
    for r in drop {
        // Ranges overlap only in a malformed file (an element nested in a dropped one); merge them
        // rather than slice backwards.
        if r.start >= at {
            out.push_str(&xml[at..r.start]);
        }
        at = at.max(r.end);
    }
    out.push_str(&xml[at..]);
    Ok(out)
}

/// `xml` with every capturing group in a `<beforebreak>` made non-capturing.
///
/// `srx` 0.1.4 compiles a rule as `beforebreak(afterbreak)` and takes the start of capture group 1
/// as the break position (`from_xml.rs:48-52`, `lib.rs:90-96`), so a group inside `beforebreak`
/// takes its place: the rule then marks the wrong position, or none when that group did not take
/// part, and the match is dropped. LanguageTool's English title rule
/// `\b(Atty|…|L(ieu)?t|…)\.[\s\u00A0]` (segment.srx) never applied, so `Mr. Smith` was split
/// after `Mr.`. A `beforebreak` that does not parse as a Rust regex (look-around) is left as it
/// is; `srx` drops that rule anyway.
pub(crate) fn non_capturing_beforebreaks(xml: &str) -> String {
    const OPEN: &str = "<beforebreak>";
    const CLOSE: &str = "</beforebreak>";
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = rest.find(OPEN) {
        let body_start = i + OPEN.len();
        let Some(len) = rest[body_start..].find(CLOSE) else {
            break;
        };
        out.push_str(&rest[..body_start]);
        let body = &rest[body_start..body_start + len];
        out.push_str(&rewrite_beforebreak(body).unwrap_or_else(|| body.to_owned()));
        rest = &rest[body_start + len..];
    }
    out.push_str(rest);
    out
}

/// The XML-escaped regex `body` with its capturing groups made non-capturing; `None` if it has
/// none or does not parse.
fn rewrite_beforebreak(body: &str) -> Option<String> {
    use regex_syntax::ast;
    let pattern = quick_xml::escape::unescape(body).ok()?;
    let mut tree = ast::parse::Parser::new().parse(&pattern).ok()?;
    if !uncapture(&mut tree) {
        return None;
    }
    let mut printed = String::new();
    ast::print::Printer::new().print(&tree, &mut printed).ok()?;
    Some(quick_xml::escape::escape(&printed).into_owned())
}

/// Make every capturing group in `tree` non-capturing; whether there was one.
fn uncapture(tree: &mut regex_syntax::ast::Ast) -> bool {
    use regex_syntax::ast::{Ast, Flags, GroupKind};
    match tree {
        Ast::Group(g) => {
            let was = matches!(
                g.kind,
                GroupKind::CaptureIndex(_) | GroupKind::CaptureName { .. }
            );
            if was {
                g.kind = GroupKind::NonCapturing(Flags {
                    span: g.span,
                    items: Vec::new(),
                });
            }
            uncapture(&mut g.ast) | was
        }
        Ast::Repetition(r) => uncapture(&mut r.ast),
        Ast::Alternation(a) => a.asts.iter_mut().fold(false, |any, t| uncapture(t) | any),
        Ast::Concat(c) => c.asts.iter_mut().fold(false, |any, t| uncapture(t) | any),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{non_capturing_beforebreaks, subset};

    const SRX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<srx xmlns="http://www.lisa.org/srx20" version="2.0">
<header segmentsubflows="yes" cascade="yes"></header>
<body>
<languagerules>
<languagerule languagerulename="English"><rule break="no"><beforebreak>Mr\.</beforebreak><afterbreak>\s</afterbreak></rule></languagerule>
<languagerule languagerulename="German"><rule break="no"><beforebreak>Hr\.</beforebreak><afterbreak>\s</afterbreak></rule></languagerule>
<languagerule languagerulename="Default"><rule break="yes"><beforebreak>\.</beforebreak><afterbreak>\s</afterbreak></rule></languagerule>
</languagerules>
<maprules>
<languagemap languagepattern="(EN|en).*" languagerulename="English"></languagemap>
<languagemap languagepattern="(DE|de).*" languagerulename="German"></languagemap>
<languagemap languagepattern=".*" languagerulename="Default"></languagemap>
</maprules>
</body>
</srx>"#;

    fn splits(xml: &str, lang: &str, text: &str) -> Vec<std::ops::Range<usize>> {
        let srx: srx::SRX = xml.parse().expect("parses");
        srx.language_rules(lang).split_ranges(text)
    }

    #[test]
    fn keeps_only_the_selected_rule_sets() {
        let en = subset(SRX, "en").expect("subset");
        assert!(
            en.contains(r#"languagerulename="English""#)
                && en.contains(r#"languagerulename="Default""#)
        );
        assert!(!en.contains("German") && !en.contains("Hr\\."));
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "segments with the whole SRX file's regexes; minutes under miri"
    )]
    fn splits_like_the_whole_file() {
        for (lang, text) in [
            ("en", "Mr. Smith left. Hr. Meier came."),
            ("de", "Hr. Meier kam. Mr. Smith ging."),
        ] {
            let sub = subset(SRX, lang).expect("subset");
            assert_eq!(splits(&sub, lang, text), splits(SRX, lang, text), "{lang}");
        }
    }

    #[test]
    fn real_segment_srx_subset_splits_like_the_whole_file() {
        // LanguageTool's segment.srx, fetched to resources/; skip if absent.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/segment.srx");
        let Ok(xml) = std::fs::read_to_string(path) else {
            eprintln!("skip: {path} not fetched");
            return;
        };
        // Abbreviations, numbers, quotes and several scripts, so most rule sets have work to do.
        let text = "Mr. Smith arrived at 5 p.m. on Jan. 3. He said: \"Fine.\" Dr. Müller kam z. B. am 3. Mai. \
                    Er ging. M. Dupont est arrivé. Il est parti ! El Sr. García llegó. ¿Vino? \
                    Г-н Иванов пришёл. Он ушёл. Il sig. Rossi è arrivato. È partito. \
                    وصل السيد أحمد. ثم غادر.";
        let whole: srx::SRX = xml.parse().expect("parses");
        for cfg in rlt_lang::LANGUAGES {
            let sub: srx::SRX = subset(&xml, cfg.code)
                .expect("subset")
                .parse()
                .expect("subset parses");
            assert_eq!(
                sub.language_rules(cfg.code).split_ranges(text),
                whole.language_rules(cfg.code).split_ranges(text),
                "{}",
                cfg.code
            );
        }
    }

    #[test]
    fn a_malformed_file_with_nested_elements_does_not_panic() {
        // segment.srx is a downloaded artifact: a broken one must fail or pass, never panic. The
        // self-closing map inside rule set A gives two dropped ranges, one inside the other.
        let nested = r#"<srx><header cascade="yes"/><body><languagerules>
<languagerule languagerulename="A"><languagemap languagepattern="zz" languagerulename="B"/></languagerule>
<languagerule languagerulename="B"></languagerule>
</languagerules><maprules><languagemap languagepattern="en" languagerulename="A"></languagemap></maprules></body></srx>"#;
        for lang in ["en", "zz", "de"] {
            let _ = subset(nested, lang);
        }
    }

    /// `srx` reads capture group 1 as the break position, so a group in `beforebreak` broke the
    /// rule; with the groups made non-capturing the no-break rule holds again.
    #[test]
    fn beforebreak_groups_do_not_move_the_break() {
        let xml = SRX.replace(
            r"<beforebreak>Mr\.</beforebreak>",
            r"<beforebreak>\b(Atty|L(ieu)?t|Mr)\.</beforebreak>",
        );
        let text = "Yes, Mr. Smith left. He came.";
        let fixed = non_capturing_beforebreaks(&xml);
        assert!(fixed.contains(r"<beforebreak>\b(?:Atty|L(?:ieu)?t|Mr)\.</beforebreak>"));
        assert_eq!(splits(&fixed, "en", text), [0..20, 20..29]);
        // The bug as `srx` 0.1.4 has it: the break after `Mr.` is kept.
        assert_eq!(splits(&xml, "en", text), [0..8, 8..20, 20..29]);
    }

    #[test]
    fn beforebreaks_without_groups_or_unparsable_stay_as_they_are() {
        let xml = "<r><beforebreak>[\\.!?]&lt;x</beforebreak>\
                   <beforebreak>a(?!b)</beforebreak><afterbreak>(c)</afterbreak></r>";
        assert_eq!(non_capturing_beforebreaks(xml), xml);
    }

    #[test]
    fn stops_at_the_first_match_without_cascade() {
        let xml = SRX.replace(r#"cascade="yes""#, r#"cascade="no""#);
        let en = subset(&xml, "en").expect("subset");
        assert!(en.contains("English") && !en.contains(r#"languagerulename="Default""#));
    }
}
