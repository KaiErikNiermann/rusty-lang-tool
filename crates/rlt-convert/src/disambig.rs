//! Lower LanguageTool's `disambiguation.xml` into [`rlt_ir::DisambigRule`]s.
//!
//! `disambiguation.xml` uses the same pattern vocabulary as `grammar.xml`, but it has no XSD (LT
//! validates it against a DTD), so the generated `lt_schema` bindings don't cover its `<disambig>`
//! tag-action element. Rather than codegen a schema, we deserialize it with a small hand-written
//! `serde` model (via quick-xml) and lower it to the shared IR — reusing [`rlt_ir::Construct`] /
//! [`rlt_ir::TokenPat`] so the runtime matcher can run these rules with the exact same engine it uses
//! for grammar rules.
//!
//! Rules keep the order of the file, which is the order LT runs them in, and languages whose LT
//! disambiguator asks for it get the rules of `disambiguation-global.xml` after their own
//! (`XmlRuleDisambiguator`, v6.8, lines 53-72).
//!
//! A rule with something we can't run faithfully becomes [`TagAction::Unsupported`]: it is kept and
//! named but does nothing, so coverage stays a computed number and not a silent drop.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use rlt_ir::{
    BackRef, BackRefSynth, Case, ChunkPat, Construct, DisambigRule, ExceptionPat, ExceptionScope,
    NewReading, RefToken, TagAction, TagSelect, TokenPat, UnifyFeature,
};
use serde::Deserialize;

use crate::expand_entities;

/// Default location of LT's English `disambiguation.xml` after `cargo xtask fetch-lt`.
pub const DEFAULT_DISAMBIGUATION: &str = rlt_lang::lt_resource_path!("en", "disambiguation.xml");

/// Summary of a disambiguation lowering run.
#[derive(Debug, Clone)]
pub struct DisambigReport {
    /// Every lowered rule (including the inert [`TagAction::Unsupported`] tail).
    pub rules: Vec<DisambigRule>,
    /// How many rules carry an applicable (non-`Unsupported`) action.
    pub applicable: usize,
}

impl DisambigReport {
    fn new(rules: Vec<DisambigRule>) -> Self {
        let applicable = rules.iter().filter(|r| !r.action.is_unsupported()).count();
        Self { rules, applicable }
    }
}

/// A feature's values, each with the token test a reading having it passes, in file order.
type Values = Vec<(String, TokenPat)>;

/// Parse and lower `disambiguation.xml` at `path` into IR rules.
///
/// # Errors
/// Returns an error if the file cannot be read or the XML cannot be parsed.
pub fn lower_disambiguation(path: &std::path::Path) -> Result<DisambigReport> {
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let xml = expand_entities(&raw, path.parent())
        .with_context(|| format!("expanding entities in {}", path.display()))?;
    let rules = lower_xml(&xml).with_context(|| format!("deserializing {}", path.display()))?;
    Ok(DisambigReport::new(rules))
}

/// Lower a `<rules>` document whose entities are expanded.
fn lower_xml(xml: &str) -> Result<Vec<DisambigRule>, quick_xml::DeError> {
    let parsed: XRules = quick_xml::de::from_str(xml)?;
    let mut rules = Vec::new();
    let mut unification: HashMap<String, Values> = HashMap::new();
    for item in &parsed.items {
        match item {
            XItem::Unification(u) => {
                let values = u
                    .equivalence
                    .iter()
                    .filter_map(|e| Some((e.r#type.clone(), lower_token(&e.token, false)?)));
                unification
                    .entry(u.feature.clone())
                    .or_default()
                    .extend(values);
            }
            XItem::Rulegroup(group) => {
                let shared = &group.antipattern;
                for (i, rule) in group.rule.iter().enumerate() {
                    let id = group.id.as_deref();
                    // The group's antipatterns come before its first rule.
                    let before = rule.antipattern.last().or(shared.last().filter(|_| i == 0));
                    rules.push(lower_rule(rule, id, shared, before, &unification));
                }
            }
            XItem::Rule(rule) => {
                let before = rule.antipattern.last();
                rules.push(lower_rule(rule, None, &[], before, &unification));
            }
        }
    }
    Ok(rules)
}

/// Lower `disambiguation.xml`, then `global` (`disambiguation-global.xml`) if given, and serialize
/// the rules with the phrase lists `multiwords` to an rkyv artifact at `out`.
///
/// # Errors
/// Returns an error if the XML can't be parsed or the artifact can't be written.
pub fn convert_disambiguation(
    disambig_path: &std::path::Path,
    global: Option<&std::path::Path>,
    multiwords: Vec<rlt_ir::MultiwordList>,
    out: &std::path::Path,
) -> Result<DisambigReport> {
    let mut rules = lower_disambiguation(disambig_path)?.rules;
    if let Some(global) = global {
        rules.extend(lower_disambiguation(global)?.rules);
    }
    let report = DisambigReport::new(rules);
    let disambiguation = rlt_ir::Disambiguation {
        multiwords,
        rules: report.rules.clone(),
    };
    let bytes = rlt_ir::serialize_disambig(&disambiguation)
        .map_err(|e| anyhow!("serializing disambiguation rules: {e}"))?;
    std::fs::write(out, &bytes).with_context(|| format!("writing {}", out.display()))?;
    Ok(report)
}

/// Lower one `<rule>`, with the antipatterns its group shares, into a [`DisambigRule`]. The action is
/// [`TagAction::Unsupported`] if the pattern or the `<disambig>` element holds something we don't run.
///
/// `before` is the antipattern LT reads just before the rule's pattern. If that one is
/// case-sensitive, so is the pattern: LT's reader sets the flag at a `<pattern>` but clears it only
/// after the rule (`DisambiguationRuleHandler.java`, v6.8, lines 135-142 and 325).
fn lower_rule(
    rule: &XRule,
    group_id: Option<&str>,
    shared_antipatterns: &[XPattern],
    before: Option<&XPattern>,
    unification: &HashMap<String, Values>,
) -> DisambigRule {
    let id = rule
        .id
        .as_deref()
        .or(group_id)
        .unwrap_or("DISAMBIG")
        .to_owned();
    // `<pattern case_sensitive="yes">` applies to the pattern's tokens unless a token says
    // otherwise (98 such patterns in en, 284 in de).
    let sensitive = |p: &XPattern| is_yes(p.case_sensitive.as_deref());
    let lower_as = |p: &XPattern, case_sensitive: bool| {
        let mut lowerer = PatternLowerer {
            case_sensitive,
            unification,
            out: Vec::new(),
        };
        (lowerer.items(&p.items).is_some() && !lowerer.out.is_empty()).then_some(lowerer.out)
    };
    let lower = |p: &XPattern| lower_as(p, sensitive(p));
    let carried = before.is_some_and(sensitive);
    let pattern = rule.pattern.as_ref();
    let pattern = pattern.and_then(|p| lower_as(p, carried || sensitive(p)));
    let action = match (&pattern, &rule.disambig) {
        (Some(_), Some(d)) => lower_action(d),
        _ => TagAction::Unsupported,
    };
    let mut pattern = pattern.unwrap_or_default();
    // The filter goes last, as in a grammar rule; the matcher applies the ones it ports and leaves a
    // rule with any other inert.
    if let Some(f) = &rule.filter {
        pattern.push(Construct::Opaque {
            class: f.class.clone(),
            args: f.args.clone(),
        });
    }
    // Antipatterns suppress the action in excluded contexts. Drop (don't fail the rule for) any with an
    // unmatchable token — a missing antipattern only costs precision, mirroring the grammar matcher.
    let antipatterns = shared_antipatterns
        .iter()
        .chain(&rule.antipattern)
        .filter_map(lower)
        .collect();
    DisambigRule {
        id,
        pattern,
        antipatterns,
        action,
    }
}

/// Lowers a pattern's items into constructs, in order.
struct PatternLowerer<'a> {
    /// The enclosing pattern's `case_sensitive`.
    case_sensitive: bool,
    unification: &'a HashMap<String, Values>,
    out: Vec<Construct>,
}

impl PatternLowerer<'_> {
    /// Lower `items`; `None` if any is unsupported, in which case the rule must not run.
    fn items(&mut self, items: &[XPatItem]) -> Option<()> {
        for item in items {
            match item {
                XPatItem::Token(t) => {
                    let token = lower_token(t, self.case_sensitive)?;
                    self.out.push(match t.r#match.as_slice() {
                        [] => Construct::Token(token),
                        [m] => lower_ref_token(token, m)?,
                        _ => return None,
                    });
                }
                XPatItem::Marker(m) => {
                    self.region(Construct::MarkerStart, &m.items, Construct::MarkerEnd)?;
                }
                XPatItem::And(g) => {
                    let alts = self.group(g)?;
                    self.out.push(Construct::And(alts));
                }
                XPatItem::Or(g) => {
                    let alts = self.group(g)?;
                    self.out.push(Construct::Or(alts));
                }
                XPatItem::Unify(u) => {
                    let start = Construct::UnifyStart {
                        features: self.features(&u.items)?,
                        negate: is_yes(u.negate.as_deref()),
                    };
                    self.region(start, &u.items, Construct::UnifyEnd)?;
                }
                XPatItem::UnifyIgnore(u) => self.region(
                    Construct::UnifyIgnoreStart,
                    &u.items,
                    Construct::UnifyIgnoreEnd,
                )?,
                XPatItem::Feature(_) => {} // read by `features`
            }
        }
        Some(())
    }

    fn region(&mut self, start: Construct, items: &[XPatItem], end: Construct) -> Option<()> {
        self.out.push(start);
        self.items(items)?;
        self.out.push(end);
        Some(())
    }

    /// Lower an `<and>`/`<or>` group's tokens.
    fn group(&self, g: &XGroup) -> Option<Vec<TokenPat>> {
        let alts: Option<Vec<TokenPat>> = g
            .token
            .iter()
            .map(|t| {
                t.r#match
                    .is_empty()
                    .then(|| lower_token(t, self.case_sensitive))?
            })
            .collect();
        alts.filter(|a| !a.is_empty())
    }

    /// The `<feature>`s among a `<unify>`'s children, with the values each asks for: the `<type>`s
    /// it names, or all of the feature's. `None` if one is not defined.
    fn features(&self, items: &[XPatItem]) -> Option<Vec<UnifyFeature>> {
        items
            .iter()
            .filter_map(|i| match i {
                XPatItem::Feature(f) => Some(f),
                _ => None,
            })
            .map(|f| {
                let all = self.unification.get(&f.id)?;
                let values = if f.r#type.is_empty() {
                    all.clone()
                } else {
                    f.r#type
                        .iter()
                        .map(|t| all.iter().find(|(name, _)| *name == t.id).cloned())
                        .collect::<Option<_>>()?
                };
                Some(UnifyFeature {
                    name: f.id.clone(),
                    values,
                })
            })
            .collect()
    }
}

/// `token` with its `<match no="N"/>` child `m`; `None` for `setpos="yes"`, which would replace the
/// token's POS test (`PatternToken.doCompile`).
fn lower_ref_token(mut token: TokenPat, m: &XMatch) -> Option<Construct> {
    if is_yes(m.setpos.as_deref()) {
        return None;
    }
    let no = m.no?;
    // LT appends the placeholder to the token's text (`DisambiguationRuleHandler`, `MATCH`).
    token.text = Some(format!("{}\\{no}", token.text.unwrap_or_default()));
    let back_ref = BackRef {
        no,
        case: case_conversion(m.case_conversion.as_deref())?,
        transform: m.regexp_match.clone().zip(m.regexp_replace.clone()),
        synth: m.postag.as_ref().map(|postag| BackRefSynth {
            postag: postag.clone(),
            postag_regexp: is_yes(m.postag_regexp.as_deref()),
            postag_replace: m.postag_replace.clone(),
        }),
    };
    Some(Construct::RefToken(Box::new(RefToken { token, back_ref })))
}

/// LT's `Match.CaseConversion` by its XML name; `None` for an unknown one.
fn case_conversion(name: Option<&str>) -> Option<Case> {
    Some(match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("none") => Case::Keep,
        Some("startlower") => Case::StartLower,
        Some("startupper") => Case::StartUpper,
        Some("firstupper") => Case::FirstUpper,
        Some("allupper") => Case::Upper,
        Some("alllower") => Case::Lower,
        Some("preserve") => Case::Preserve,
        Some(_) => return None,
    })
}

/// Lower a `<token>`'s own attributes to a [`TokenPat`]. `pattern_case_sensitive` is the enclosing
/// pattern's `case_sensitive`.
fn lower_token(t: &XToken, pattern_case_sensitive: bool) -> Option<TokenPat> {
    let int = |v: &Option<String>| -> Option<Option<i32>> {
        match v {
            Some(v) => v.trim().parse().ok().map(Some),
            None => Some(None),
        }
    };
    let mut token = TokenPat {
        text: trimmed(t.text.as_deref()),
        postag: t.postag.clone(),
        regexp: is_yes(t.regexp.as_deref()),
        postag_regexp: is_yes(t.postag_regexp.as_deref()),
        negate_pos: is_yes(t.negate_pos.as_deref()),
        negate: is_yes(t.negate.as_deref()),
        inflected: is_yes(t.inflected.as_deref()),
        min: int(&t.min)?,
        max: int(&t.max)?,
        skip: int(&t.skip)?,
        case_sensitive: false, // resolved below
        space_before: space_before(t.spacebefore.as_deref()),
        exceptions: t.exception.iter().map(lower_exception).collect(),
        chunk: t
            .chunk
            .clone()
            .map(|tag| (tag, false))
            .or_else(|| t.chunk_re.clone().map(|tag| (tag, true)))
            .map(|(tag, regexp)| Box::new(ChunkPat { tag, regexp })),
    };
    let explicit = |v: Option<&str>| v.map(|v| is_yes(Some(v)));
    let exceptions_explicit: Vec<Option<bool>> = t
        .exception
        .iter()
        .map(|e| explicit(e.case_sensitive.as_deref()))
        .collect();
    crate::resolve_case(
        &mut token,
        pattern_case_sensitive,
        explicit(t.case_sensitive.as_deref()),
        &exceptions_explicit,
    );
    Some(token)
}

/// LT's `spacebefore` (`yes`/`no`/`ignore`) as an optional whitespace constraint.
fn space_before(s: Option<&str>) -> Option<bool> {
    match s {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}

fn lower_exception(e: &XException) -> ExceptionPat {
    ExceptionPat {
        text: trimmed(e.text.as_deref()),
        postag: e.postag.clone(),
        regexp: is_yes(e.regexp.as_deref()),
        postag_regexp: is_yes(e.postag_regexp.as_deref()),
        negate_pos: is_yes(e.negate_pos.as_deref()),
        inflected: is_yes(e.inflected.as_deref()),
        negate: is_yes(e.negate.as_deref()),
        case_sensitive: is_yes(e.case_sensitive.as_deref()),
        scope: match e.scope.as_deref() {
            Some("next") => ExceptionScope::Next,
            Some("previous") => ExceptionScope::Previous,
            _ => ExceptionScope::Current,
        },
        space_before: space_before(e.spacebefore.as_deref()),
    }
}

/// Lower a `<disambig>` element into a [`TagAction`], as `DisambiguationRuleHandler` reads it and
/// `DisambiguationPatternRuleReplacer.executeAction` (v6.8) uses it: which of the `postag`, the
/// `<wd>`s and the `<match>` counts depends on the action.
fn lower_action(d: &XDisambig) -> TagAction {
    let readings: Vec<NewReading> =
        d.wd.iter()
            .map(|wd| NewReading {
                text: wd.text.clone().filter(|t| !t.is_empty()),
                lemma: wd.lemma.clone(),
                tag: wd.pos.clone(),
            })
            .collect();
    let select = || {
        // Only the last `<match>` counts (`posSelector`). None of LT's uses more than its tags.
        let m = d.r#match.last()?;
        let plain = m.setpos.is_none()
            && m.case_conversion.is_none()
            && m.regexp_match.is_none()
            && trimmed(m.text.as_deref()).is_none();
        Some(TagSelect {
            postag: m.postag.clone().filter(|_| plain)?,
            regexp: is_yes(m.postag_regexp.as_deref()),
            replace: m.postag_replace.clone(),
        })
    };
    let has_match = !d.r#match.is_empty();
    let action = d.action.as_deref().unwrap_or("replace");
    match (action, d.postag.clone()) {
        ("filter", Some(postag)) if !has_match => TagAction::Filter(postag),
        ("replace", _) if !readings.is_empty() => TagAction::Replace(readings),
        ("replace" | "filter", _) if has_match => {
            select().map_or(TagAction::Unsupported, TagAction::Select)
        }
        ("replace", postag) => TagAction::ReplaceTag(postag),
        ("add", _) => TagAction::Add(readings),
        ("addchunk", _) => {
            TagAction::AddChunk(readings.into_iter().filter_map(|r| r.tag).collect())
        }
        ("remove", _) if !readings.is_empty() => TagAction::Remove(readings),
        ("remove", Some(postag)) if !postag.is_empty() => TagAction::RemoveTag(postag),
        ("filterall", _) => TagAction::FilterAll,
        ("unify", _) => TagAction::Unify,
        ("immunize", _) => TagAction::Immunize,
        ("ignore_spelling", _) => TagAction::IgnoreSpelling,
        _ => TagAction::Unsupported,
    }
}

/// A trimmed, non-empty string.
fn trimmed(text: Option<&str>) -> Option<String> {
    text.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// LT's `yes`/`no` attribute → bool (absent = false).
fn is_yes(v: Option<&str>) -> bool {
    v.is_some_and(|s| s.eq_ignore_ascii_case("yes"))
}

// ---- The serde model mirroring disambiguation.xml (only the bits we lower) --------------------

#[derive(Debug, Deserialize)]
struct XRules {
    #[serde(rename = "$value", default)]
    items: Vec<XItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum XItem {
    Unification(XUnification),
    Rulegroup(XRulegroup),
    Rule(XRule),
}

/// `<unification feature="number">`: the values of a feature that `<unify>` compares.
#[derive(Debug, Deserialize)]
struct XUnification {
    #[serde(rename = "@feature")]
    feature: String,
    #[serde(default)]
    equivalence: Vec<XEquivalence>,
}

#[derive(Debug, Deserialize)]
struct XEquivalence {
    #[serde(rename = "@type")]
    r#type: String,
    token: XToken,
}

#[derive(Debug, Deserialize)]
struct XRulegroup {
    #[serde(rename = "@id")]
    id: Option<String>,
    #[serde(default)]
    antipattern: Vec<XPattern>,
    #[serde(default)]
    rule: Vec<XRule>,
}

#[derive(Debug, Deserialize)]
struct XRule {
    #[serde(rename = "@id")]
    id: Option<String>,
    pattern: Option<XPattern>,
    #[serde(default)]
    antipattern: Vec<XPattern>,
    filter: Option<XFilter>,
    disambig: Option<XDisambig>,
}

/// A rule's `<filter class="…" args="…"/>`.
#[derive(Debug, Deserialize)]
struct XFilter {
    #[serde(rename = "@class")]
    class: String,
    #[serde(rename = "@args", default)]
    args: String,
}

#[derive(Debug, Deserialize)]
struct XPattern {
    #[serde(rename = "@case_sensitive")]
    case_sensitive: Option<String>,
    #[serde(rename = "$value", default)]
    items: Vec<XPatItem>,
}

#[derive(Debug, Deserialize)]
#[allow(
    clippy::large_enum_variant,
    reason = "transient parse type; boxing would complicate the serde derive for no runtime benefit"
)]
enum XPatItem {
    #[serde(rename = "token")]
    Token(XToken),
    #[serde(rename = "marker")]
    Marker(XMarker),
    #[serde(rename = "and")]
    And(XGroup),
    #[serde(rename = "or")]
    Or(XGroup),
    #[serde(rename = "unify")]
    Unify(XUnify),
    #[serde(rename = "unify-ignore")]
    UnifyIgnore(XMarker),
    #[serde(rename = "feature")]
    Feature(XFeature),
}

/// `<unify>`: its `<feature>`s, then the pattern items that must agree in them.
#[derive(Debug, Deserialize)]
struct XUnify {
    #[serde(rename = "@negate")]
    negate: Option<String>,
    #[serde(rename = "$value", default)]
    items: Vec<XPatItem>,
}

#[derive(Debug, Deserialize)]
struct XFeature {
    #[serde(rename = "@id")]
    id: String,
    #[serde(default)]
    r#type: Vec<XType>,
}

#[derive(Debug, Deserialize)]
struct XType {
    #[serde(rename = "@id")]
    id: String,
}

/// A `<match>`, in a token or in a `<disambig>`.
#[derive(Debug, Deserialize)]
struct XMatch {
    #[serde(rename = "@no")]
    no: Option<usize>,
    #[serde(rename = "@postag")]
    postag: Option<String>,
    #[serde(rename = "@postag_regexp")]
    postag_regexp: Option<String>,
    #[serde(rename = "@postag_replace")]
    postag_replace: Option<String>,
    #[serde(rename = "@regexp_match")]
    regexp_match: Option<String>,
    #[serde(rename = "@regexp_replace")]
    regexp_replace: Option<String>,
    #[serde(rename = "@case_conversion")]
    case_conversion: Option<String>,
    #[serde(rename = "@setpos")]
    setpos: Option<String>,
    #[serde(rename = "$text")]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XMarker {
    #[serde(rename = "$value", default)]
    items: Vec<XPatItem>,
}

#[derive(Debug, Deserialize)]
struct XGroup {
    #[serde(default)]
    token: Vec<XToken>,
}

#[derive(Debug, Default, Deserialize)]
struct XToken {
    #[serde(rename = "@postag")]
    postag: Option<String>,
    #[serde(rename = "@postag_regexp")]
    postag_regexp: Option<String>,
    #[serde(rename = "@spacebefore")]
    spacebefore: Option<String>,
    #[serde(rename = "@negate_pos")]
    negate_pos: Option<String>,
    #[serde(rename = "@regexp")]
    regexp: Option<String>,
    #[serde(rename = "@negate")]
    negate: Option<String>,
    #[serde(rename = "@inflected")]
    inflected: Option<String>,
    #[serde(rename = "@min")]
    min: Option<String>,
    #[serde(rename = "@max")]
    max: Option<String>,
    #[serde(rename = "@skip")]
    skip: Option<String>,
    #[serde(rename = "@case_sensitive")]
    case_sensitive: Option<String>,
    #[serde(rename = "@chunk")]
    chunk: Option<String>,
    #[serde(rename = "@chunk_re")]
    chunk_re: Option<String>,
    #[serde(rename = "$text")]
    text: Option<String>,
    #[serde(default)]
    exception: Vec<XException>,
    #[serde(default, rename = "match")]
    r#match: Vec<XMatch>,
}

#[derive(Debug, Default, Deserialize)]
struct XException {
    #[serde(rename = "@postag")]
    postag: Option<String>,
    #[serde(rename = "@postag_regexp")]
    postag_regexp: Option<String>,
    #[serde(rename = "@negate_pos")]
    negate_pos: Option<String>,
    #[serde(rename = "@regexp")]
    regexp: Option<String>,
    #[serde(rename = "@negate")]
    negate: Option<String>,
    #[serde(rename = "@inflected")]
    inflected: Option<String>,
    #[serde(rename = "@case_sensitive")]
    case_sensitive: Option<String>,
    #[serde(rename = "@spacebefore")]
    spacebefore: Option<String>,
    #[serde(rename = "@scope")]
    scope: Option<String>,
    #[serde(rename = "$text")]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XDisambig {
    #[serde(rename = "@action")]
    action: Option<String>,
    #[serde(rename = "@postag")]
    postag: Option<String>,
    #[serde(default)]
    wd: Vec<XWd>,
    #[serde(default, rename = "match")]
    r#match: Vec<XMatch>,
}

#[derive(Debug, Deserialize)]
struct XWd {
    #[serde(rename = "@pos")]
    pos: Option<String>,
    #[serde(rename = "@lemma")]
    lemma: Option<String>,
    #[serde(rename = "$text")]
    text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules of `body`, the inside of a `<rules>` element.
    fn lower(body: &str) -> Vec<DisambigRule> {
        lower_xml(&format!("<rules>{body}</rules>")).expect("lower")
    }

    fn only(body: &str) -> DisambigRule {
        let mut rules = lower(body);
        assert_eq!(rules.len(), 1);
        rules.remove(0)
    }

    /// LT runs the rules in the order of the file, whether or not they are in a group, and a
    /// group's antipatterns apply to each of its rules.
    #[test]
    fn rules_keep_the_order_of_the_file() {
        let rule = |id: &str| {
            format!(
                "<rule id=\"{id}\"><pattern><token>x</token></pattern><disambig postag=\"NN\"/></rule>"
            )
        };
        let rules = lower(&format!(
            "{}<rulegroup id=\"G\"><antipattern><token>y</token></antipattern>{}{}</rulegroup>{}",
            rule("A"),
            rule("B"),
            rule("C"),
            rule("D")
        ));
        let seen: Vec<(&str, usize)> = rules
            .iter()
            .map(|r| (r.id.as_str(), r.antipatterns.len()))
            .collect();
        assert_eq!(seen, [("A", 0), ("B", 1), ("C", 1), ("D", 0)]);
    }

    #[test]
    fn a_case_sensitive_antipattern_makes_the_pattern_after_it_so() {
        let sensitive = |rule: &DisambigRule| match &rule.pattern[0] {
            Construct::Token(t) => t.case_sensitive,
            other => panic!("{other:?}"),
        };
        let rule = "<pattern><token>x</token></pattern><disambig postag=\"NN\"/></rule>";
        let anti = "<antipattern case_sensitive=\"yes\"><token>Y</token></antipattern>";
        assert!(sensitive(&only(&format!("<rule>{anti}{rule}"))));
        assert!(!sensitive(&only(&format!(
            "<rule>{anti}<antipattern><token>z</token></antipattern>{rule}"
        ))));
        // A group's reaches only its first rule.
        let group = lower(&format!(
            "<rulegroup id=\"G\">{anti}<rule>{rule}<rule>{rule}</rulegroup>"
        ));
        assert_eq!(
            group.iter().map(sensitive).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn unify_carries_the_values_of_its_features() {
        let rule = only(
            "<unification feature=\"number\">\
             <equivalence type=\"sg\"><token postag=\".*:SIN\" postag_regexp=\"yes\"/></equivalence>\
             <equivalence type=\"pl\"><token postag=\".*:PLU\" postag_regexp=\"yes\"/></equivalence>\
             </unification>\
             <rule id=\"U\"><pattern><unify><feature id=\"number\"/><token>a</token>\
             <unify-ignore><token>b</token></unify-ignore><token>c</token></unify></pattern>\
             <disambig action=\"unify\"/></rule>",
        );
        assert!(matches!(rule.action, TagAction::Unify));
        let [
            Construct::UnifyStart {
                features,
                negate: false,
            },
            Construct::Token(_),
            Construct::UnifyIgnoreStart,
            Construct::Token(_),
            Construct::UnifyIgnoreEnd,
            Construct::Token(_),
            Construct::UnifyEnd,
        ] = rule.pattern.as_slice()
        else {
            panic!("{:?}", rule.pattern);
        };
        let values: Vec<&str> = features[0].values.iter().map(|v| v.0.as_str()).collect();
        assert_eq!(
            (features[0].name.as_str(), values),
            ("number", vec!["sg", "pl"])
        );
    }

    /// What each `<disambig>` element of LT's files turns into.
    #[test]
    fn actions_follow_lt() {
        let action = |disambig: &str| {
            only(&format!(
                "<rule><pattern><token>x</token></pattern>{disambig}</rule>"
            ))
            .action
        };
        let wd = NewReading {
            text: Some("t".to_owned()),
            lemma: Some("l".to_owned()),
            tag: Some("P".to_owned()),
        };
        let wd_xml = "<wd lemma=\"l\" pos=\"P\">t</wd>";
        assert!(matches!(action("<disambig postag=\"NN\"/>"),
            TagAction::ReplaceTag(Some(t)) if t == "NN"));
        assert!(matches!(action(&format!("<disambig>{wd_xml}</disambig>")),
            TagAction::Replace(r) if r == [wd.clone()]));
        assert!(
            matches!(action(&format!("<disambig action=\"add\">{wd_xml}</disambig>")),
            TagAction::Add(r) if r == [wd.clone()])
        );
        assert!(
            matches!(action(&format!("<disambig action=\"remove\">{wd_xml}</disambig>")),
            TagAction::Remove(r) if r == [wd.clone()])
        );
        assert!(
            matches!(action("<disambig action=\"remove\" postag=\"V.*\"/>"),
            TagAction::RemoveTag(t) if t == "V.*")
        );
        assert!(
            matches!(action("<disambig action=\"filter\" postag=\"V.*\"/>"),
            TagAction::Filter(t) if t == "V.*")
        );
        assert!(matches!(
            action("<disambig action=\"filter\"><match no=\"1\" postag=\"V.*\" postag_regexp=\"yes\"/></disambig>"),
            TagAction::Select(s) if s.postag == "V.*" && s.regexp));
        assert!(matches!(
            action("<disambig action=\"filterall\"/>"),
            TagAction::FilterAll
        ));
        assert!(matches!(
            action("<disambig action=\"ignore_spelling\"/>"),
            TagAction::IgnoreSpelling
        ));
        // LT adds nothing for an `add` without `<wd>` (SECOND_LARGEST_JJS, en).
        assert!(
            matches!(action("<disambig action=\"add\" postag=\"JJS\"/>"),
            TagAction::Add(r) if r.is_empty())
        );
        assert!(action("<disambig action=\"unknown\"/>").is_unsupported());
    }

    /// `chunk` and `chunk_re` are lowered on plain tokens and inside `<and>` (E_NP_VBP, en).
    #[test]
    fn chunk_constraints_are_lowered() {
        let xml = "<rule id=\"X\"><pattern>\
                   <and><token chunk=\"E-NP-plural\"/><token postag=\"NNS\"/></and>\
                   <marker><token chunk_re=\"B-VP|I-VP\"/></marker></pattern>\
                   <disambig postag=\"VBP\"/></rule>";
        let rule = only(xml);
        let chunks: Vec<Option<(String, bool)>> = rule
            .pattern
            .iter()
            .flat_map(|c| match c {
                Construct::Token(t) => vec![t],
                Construct::And(ts) => ts.iter().collect(),
                _ => vec![],
            })
            .map(|t| t.chunk.as_ref().map(|c| (c.tag.clone(), c.regexp)))
            .collect();
        assert_eq!(
            chunks,
            [
                Some(("E-NP-plural".to_owned(), false)),
                None,
                Some(("B-VP|I-VP".to_owned(), true)),
            ]
        );
        assert!(!matches!(rule.action, TagAction::Unsupported));
    }

    /// A rule's `<filter>` is kept as the pattern's last construct (IGNORE_ENGLISH_WORDS2, de).
    #[test]
    fn filters_are_kept() {
        let xml = "<rule id=\"X\"><pattern><token postag=\"_english_ignore_\"/>\
                   <marker><token regexp=\"yes\">[a-z]+</token></marker></pattern>\
                   <filter class=\"org.languagetool.rules.IsEnglishWordFilter\" \
                   args=\"formPositions:2\"/>\
                   <disambig action=\"add\"><wd pos=\"_english_ignore_\"/></disambig></rule>";
        let rule = only(xml);
        assert!(matches!(
            rule.pattern.last(),
            Some(Construct::Opaque { class, args })
                if class == "org.languagetool.rules.IsEnglishWordFilter" && args == "formPositions:2"
        ));
        assert!(!matches!(rule.action, TagAction::Unsupported));
    }

    /// Regression: `<pattern case_sensitive="yes">` in disambiguation.xml must make its tokens
    /// case-sensitive (98 such patterns in en, 284 in de) — else uppercase regexes mis-tag.
    #[test]
    fn pattern_case_sensitive_propagates_in_disambig() {
        let xml = "<rule id=\"X\"><pattern case_sensitive=\"yes\">\
                   <token regexp=\"yes\">[A-Z]+</token></pattern>\
                   <disambig postag=\"NNP\"/></rule>";
        let rule = only(xml);
        assert!(
            rule.pattern
                .iter()
                .any(|c| matches!(c, Construct::Token(t) if t.case_sensitive)),
            "disambig pattern-level case_sensitive was not propagated to the token",
        );
    }

    /// `negate_pos`, `scope` and `spacebefore` on tokens and exceptions must survive lowering;
    /// dropping them inverts or misplaces the constraint.
    #[test]
    fn negate_pos_scope_and_spacebefore_are_lowered() {
        let xml = "<rule id=\"X\"><pattern>\
                   <token postag=\"V.*\" postag_regexp=\"yes\" negate_pos=\"yes\" spacebefore=\"no\">\
                   <exception postag=\"N\" negate_pos=\"yes\" scope=\"next\" spacebefore=\"yes\"/>\
                   </token></pattern>\
                   <disambig postag=\"NNP\"/></rule>";
        let rule = only(xml);
        let Some(Construct::Token(t)) = rule.pattern.first() else {
            panic!("expected a token, got {:?}", rule.pattern);
        };
        assert!(t.negate_pos, "token negate_pos dropped");
        let [e] = t.exceptions.as_slice() else {
            panic!("expected one exception, got {:?}", t.exceptions);
        };
        assert!(e.negate_pos, "exception negate_pos dropped");
        assert_eq!(e.scope, ExceptionScope::Next);
        assert_eq!(t.space_before, Some(false), "token spacebefore dropped");
        assert_eq!(e.space_before, Some(true), "exception spacebefore dropped");
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "lowers LT's full disambiguation.xml; far too slow under miri"
    )]
    fn lowers_real_disambiguation_xml() {
        let path = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../"))
            .join(DEFAULT_DISAMBIGUATION);
        if !path.exists() {
            eprintln!("skip: {} not fetched", path.display());
            return;
        }
        let report = lower_disambiguation(&path).expect("lower disambiguation.xml");
        // The file has ~1061 <disambig> actions; most should lower to an applicable action.
        let n = report.rules.len();
        let applied = report.applicable;
        eprintln!("disambig: {n} rules, {applied} applicable");
        assert!(n > 800, "expected ~1000 rules, got {n}");
        assert_eq!(applied, n, "a rule of LT's file is not run");
    }
}
