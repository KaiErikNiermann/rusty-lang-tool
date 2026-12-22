//! LanguageTool's rule filters: which `<filter>` classes run and what each does with a match. The
//! date filters are here; the suggestion and spelling filters are in [`crate::suggestion_filter`],
//! [`crate::spelling_filters`], [`crate::find_suggestions`] and [`crate::insert_comma`].
//!
//! A rule's `<filter class="…" args="…"/>` runs after its pattern matched and may reject the match
//! or rewrite it. The date filters are ported from LT v6.8 (`languagetool-core/.../rules/`:
//! `AbstractFutureDateFilter`, `AbstractNewYearDateFilter`, `AbstractDateCheckFilter`,
//! `AbstractDateCheckWithSuggestionsFilter`, `YMDDateHelper`, `DateRangeChecker`) with the classes
//! of each language that extend them. The languages differ in their month and weekday names
//! ([`crate::date_names`]), one message and how a day of the month is written back ([`Lang`]).
//!
//! The date they compare with comes from a [`Clock`](crate::Clock); see [`crate::clock`]. LT's
//! test-only shortcut (`TestHackHelper.isJUnitTest`, a fixed 2014 date) is not reproduced.
//!
//! A rule whose filter is not listed in `CompiledFilter::compile` is skipped.

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

use crate::clock::{Date, Weekday};
use crate::date_names::Lang;
use std::sync::Arc;

use crate::find_suggestions::{FindSuggestionsArgs, Found};
use crate::insert_comma::InsertComma;
use crate::spelling_filters::{self, SuppressMisspelled};
use crate::{Lexicon, Span, Token};

/// The filter classes this matcher implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    FutureDate,
    /// `AbstractDateCheckWithSuggestionsFilter`.
    DateCheck,
    /// `AbstractDateCheckFilter`, which only fills in the message.
    WeekdayCheck,
    NewYear,
    /// `YMDNewYearDateFilter`: the date is one `yyyy-mm-dd` argument.
    NewYearYmd,
    DateRange,
    OrdinalSuffix,
    Adverb,
    UnderlineSpaces,
    FindSuggestions,
    InsertComma,
    MultitokenSpeller,
    RemoveUnknownCompounds,
    PotentialCompound,
    CompoundCheck,
    ValidWord,
    NumberInWord,
    SuppressMisspelled,
}

/// A rule's filter: its class and its `args`, as written.
#[derive(Debug, Clone)]
pub(crate) struct CompiledFilter {
    kind: Kind,
    lang: Lang,
    /// `key:value` pairs in order; a value `\N` refers to the Nth pattern element.
    args: Vec<(String, String)>,
    /// `FindSuggestionsFilter`'s arguments, compiled.
    find_suggestions: Option<FindSuggestionsArgs>,
}

/// What a filter decided about a match.
#[derive(Debug)]
pub(crate) enum Verdict {
    /// The match is dropped.
    Reject,
    /// The match stands; each `(placeholder, value)` is replaced in its message and suggestions.
    Keep(Vec<(&'static str, String)>),
    /// The match stands; its suggestions or span are edited afterwards.
    Rewrite(Rewrite),
    /// The match is replaced by this one.
    Replace(Replacement),
}

/// An edit a filter makes to a match that stands, once its suggestions are rendered.
#[derive(Debug)]
pub(crate) enum Rewrite {
    /// The first suggestion, as the ordinal number of its digits, is the only one.
    OrdinalSuffix,
    /// This is the only suggestion.
    Suggestion(String),
    /// The span grows by the whitespace character before and/or after it.
    UnderlineSpaces { before: bool, after: bool },
    /// The speller's suggestions fill the rule's (see [`crate::find_suggestions::finish`]).
    FindSuggestions(Found),
    /// The rendered suggestions are rewritten by where a comma belongs (see
    /// [`crate::insert_comma`]).
    InsertComma(InsertComma),
    /// These are the suggestions, in place of the rule's.
    Suggestions(Vec<String>),
    /// The rendered suggestions the spelling rule rejects are dropped (see
    /// [`crate::spelling_filters::SuppressMisspelled`]).
    SuppressMisspelled(SuppressMisspelled),
}

/// A match a filter built in place of the original.
#[derive(Debug)]
pub(crate) struct Replacement {
    /// The text range of the new match.
    pub(crate) span: Span,
    /// The new message; `None` keeps the rule's rendered message.
    pub(crate) message: Option<String>,
    /// `(placeholder, value)` replaced in the message.
    pub(crate) subst: Vec<(&'static str, String)>,
    /// The suggestions, which replace the rule's own.
    pub(crate) suggestions: Vec<String>,
}

/// The matched tokens a filter reads (LT's `patternTokens` and `tokenPositions`).
pub(crate) struct Matched<'a> {
    pub(crate) tokens: &'a [Token],
    /// The index of the last token each pattern element matched, running over the elements before
    /// it (an element that matched nothing repeats the one before, none yet is `None`), so
    /// `lasts[n - 1]` is what LT's `getSkipCorrectedReference(tokenPositions, n)` reads.
    pub(crate) lasts: Vec<Option<usize>>,
    pub(crate) today: Option<Date>,
    /// Word lookups outside the sentence, if the matcher has them.
    pub(crate) lexicon: Option<&'a Arc<dyn Lexicon>>,
    /// The match's tokens, `tokens[range]` (LT's `patternTokens`).
    pub(crate) range: std::ops::Range<usize>,
    /// The match's first marker token (the match's first token if it has no marker).
    pub(crate) marker_start: usize,
    /// The text the match underlines (LT `RuleMatch.getOriginalErrorStr`).
    pub(crate) underlined: &'a str,
}

impl Matched<'_> {
    /// Whether `tokens[i]` is a sentence's zero-width start token.
    fn is_sentence_start(&self, i: usize) -> bool {
        self.tokens
            .get(i)
            .is_some_and(|t| t.text.is_empty() && t.span.start == t.span.end)
    }

    /// The token the pattern element `n` (1-based) matched last.
    fn element(&self, n: usize) -> Option<&Token> {
        self.tokens.get(self.element_index(i64::try_from(n).ok()?)?)
    }

    /// The index of that token, for `n >= 1`; `None` for LT's "no such argument" (a negative one).
    fn element_index(&self, n: i64) -> Option<usize> {
        self.lasts
            .get(usize::try_from(n).ok()?.checked_sub(1)?)
            .copied()
            .flatten()
    }
}

impl CompiledFilter {
    /// The filter for a rule's `class` and `args`, or `None` if this matcher does not implement it.
    pub(crate) fn compile(class: &str, args: &str) -> Option<Self> {
        let (kind, lang) = match class {
            "org.languagetool.rules.de.FutureDateFilter" => (Kind::FutureDate, Lang::De),
            "org.languagetool.rules.de.DateCheckFilter" => (Kind::DateCheck, Lang::De),
            "org.languagetool.rules.de.NewYearDateFilter" => (Kind::NewYear, Lang::De),
            "org.languagetool.rules.en.FutureDateFilter" => (Kind::FutureDate, Lang::En),
            "org.languagetool.rules.en.DateCheckFilter" => (Kind::DateCheck, Lang::En),
            "org.languagetool.rules.en.NewYearDateFilter" => (Kind::NewYear, Lang::En),
            "org.languagetool.rules.de.YMDNewYearDateFilter" => (Kind::NewYearYmd, Lang::De),
            "org.languagetool.rules.en.YMDNewYearDateFilter" => (Kind::NewYearYmd, Lang::En),
            "org.languagetool.rules.fr.DateCheckFilter" => (Kind::DateCheck, Lang::Fr),
            "org.languagetool.rules.fr.NewYearDateFilter" => (Kind::NewYear, Lang::Fr),
            "org.languagetool.rules.es.DateCheckFilter" => (Kind::DateCheck, Lang::Es),
            "org.languagetool.rules.es.NewYearDateFilter" => (Kind::NewYear, Lang::Es),
            "org.languagetool.rules.ru.DateCheckFilter" => (Kind::WeekdayCheck, Lang::Ru),
            "org.languagetool.rules.it.DateCheckFilter" => (Kind::WeekdayCheck, Lang::It),
            "org.languagetool.rules.ar.filters.ArabicDateCheckFilter" => {
                (Kind::WeekdayCheck, Lang::Ar)
            }
            "org.languagetool.rules.DateRangeChecker" => (Kind::DateRange, Lang::En),
            "org.languagetool.rules.en.OrdinalSuffixFilter" => (Kind::OrdinalSuffix, Lang::En),
            "org.languagetool.rules.en.AdverbFilter" => (Kind::Adverb, Lang::En),
            "org.languagetool.rules.UnderlineSpacesFilter" => (Kind::UnderlineSpaces, Lang::En),
            "org.languagetool.rules.en.FindSuggestionsFilter" => (Kind::FindSuggestions, Lang::En),
            "org.languagetool.rules.de.InsertCommaFilter" => (Kind::InsertComma, Lang::De),
            // Shared by the languages; no date tables are read, so the language does not matter.
            "org.languagetool.rules.spelling.multitoken.MultitokenSpellerFilter" => {
                (Kind::MultitokenSpeller, Lang::En)
            }
            "org.languagetool.rules.de.RemoveUnknownCompoundsFilter" => {
                (Kind::RemoveUnknownCompounds, Lang::De)
            }
            "org.languagetool.rules.de.PotentialCompoundFilter" => {
                (Kind::PotentialCompound, Lang::De)
            }
            "org.languagetool.rules.de.CompoundCheckFilter" => (Kind::CompoundCheck, Lang::De),
            "org.languagetool.rules.de.ValidWordFilter" => (Kind::ValidWord, Lang::De),
            "org.languagetool.rules.de.GermanNumberInWordFilter" => (Kind::NumberInWord, Lang::De),
            "org.languagetool.rules.en.EnglishNumberInWordFilter" => (Kind::NumberInWord, Lang::En),
            "org.languagetool.rules.en.EnglishSuppressMisspelledSuggestionsFilter" => {
                (Kind::SuppressMisspelled, Lang::En)
            }
            _ => return None,
        };
        let args = args
            .split_whitespace()
            .map(|a| a.split_once(':').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect::<Option<Vec<_>>>()?;
        let find_suggestions = match kind {
            Kind::FindSuggestions => Some(FindSuggestionsArgs::compile(&args)?),
            _ => None,
        };
        // `suppressMatch` is required (`getRequired`, line 47); `SuppressPostag` (line 48) needs a
        // tagger over the suggestions and is not ported, so a rule that sets it is skipped.
        if kind == Kind::SuppressMisspelled
            && (!args.iter().any(|(k, _)| k == "suppressMatch")
                || args.iter().any(|(k, _)| k == "SuppressPostag"))
        {
            return None;
        }
        Some(Self {
            kind,
            lang,
            args,
            find_suggestions,
        })
    }

    /// Whether the filter builds the suggestions itself, so that a rule without any can run.
    pub(crate) fn supplies_suggestions(&self) -> bool {
        matches!(
            self.kind,
            Kind::DateCheck
                | Kind::Adverb
                | Kind::FindSuggestions
                | Kind::MultitokenSpeller
                | Kind::PotentialCompound
                | Kind::NumberInWord
        )
    }

    /// Run the filter on a match.
    pub(crate) fn evaluate(&self, m: &Matched<'_>) -> Verdict {
        let result = match self.kind {
            Kind::FutureDate => self.future_date(m),
            Kind::NewYear => self.new_year(m),
            Kind::NewYearYmd => self.new_year_ymd(m),
            Kind::DateCheck => self.date_check(m),
            Kind::WeekdayCheck => self.weekday_check(m),
            Kind::DateRange => self.date_range(m),
            Kind::OrdinalSuffix => Some(Verdict::Rewrite(Rewrite::OrdinalSuffix)),
            Kind::Adverb => self.adverb(m),
            Kind::UnderlineSpaces => self.underline_spaces(),
            Kind::FindSuggestions => self.find_suggestions(m),
            Kind::InsertComma => insert_comma(m),
            Kind::MultitokenSpeller => multitoken_speller(m),
            Kind::RemoveUnknownCompounds => self.remove_unknown_compounds(m),
            Kind::PotentialCompound => self.potential_compound(m),
            Kind::CompoundCheck => self.compound_check(m),
            Kind::ValidWord => self.valid_word(m),
            Kind::NumberInWord => self.number_in_word(m),
            Kind::SuppressMisspelled => m.lexicon.map(|l| {
                Verdict::Rewrite(Rewrite::SuppressMisspelled(SuppressMisspelled::new(
                    Arc::clone(l),
                )))
            }),
        };
        // LT lets a malformed date crash only where it says so; elsewhere "another rule is
        // responsible". Either way no match is reported here.
        result.unwrap_or(Verdict::Reject)
    }

    /// An argument with `\N` resolved to the text of pattern element `N` (LT
    /// `RuleFilterEvaluator.getResolvedArguments`).
    fn resolved(&self, key: &str, m: &Matched<'_>) -> Option<String> {
        let (_, value) = self.args.iter().find(|(k, _)| k == key)?;
        match value.strip_prefix('\\') {
            Some(n) => Some(m.element(n.replace('\\', "").parse().ok()?)?.text.clone()),
            None => Some(value.clone()),
        }
    }

    fn raw(&self, key: &str) -> Option<&str> {
        self.args
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The date `year`, `month` and `day` arguments name: `None` if one is missing or unreadable.
    /// `NewYearDateFilter` drops soft hyphens from the day and month first, the others do not.
    fn date(&self, m: &Matched<'_>, soft_hyphens: bool) -> Option<Date> {
        let text = |key| {
            let value = self.resolved(key, m)?;
            Some(if soft_hyphens {
                value.replace('\u{AD}', "")
            } else {
                value
            })
        };
        let year = text("year")?.parse().ok()?;
        self.date_in(year, &text("month")?, &text("day")?)
    }

    /// The date with the month and day as written, or `None` if there is no such day.
    fn date_in(&self, year: i32, month: &str, day: &str) -> Option<Date> {
        let day = u8::try_from(day_number(day)?).ok()?;
        Date::new(year, month_number(self.lang, month)?, day)
    }

    /// `FindSuggestionsFilter`: the speller's words for the token `wordFrom` names (see
    /// [`crate::find_suggestions`]). Rejected without a lexicon, as the rule cannot run then.
    fn find_suggestions(&self, m: &Matched<'_>) -> Option<Verdict> {
        let args = self.find_suggestions.as_ref()?;
        let i = args.word_index(&m.range, m.marker_start, |i| m.is_sentence_start(i))?;
        let found = args.find(&m.tokens[i].text, m.lexicon?.as_ref())?;
        Some(Verdict::Rewrite(Rewrite::FindSuggestions(found)))
    }

    /// `RemoveUnknownCompoundsFilter`: see [`spelling_filters::keeps_unknown_compound`].
    fn remove_unknown_compounds(&self, m: &Matched<'_>) -> Option<Verdict> {
        let keep = spelling_filters::keeps_unknown_compound(
            m.lexicon?.as_ref(),
            &self.resolved("part1", m)?,
            &self.resolved("part2", m)?,
        )?;
        Some(keep_if(keep))
    }

    /// `CompoundCheckFilter`: keep two words LT lists as the parts of a compound.
    fn compound_check(&self, m: &Matched<'_>) -> Option<Verdict> {
        let (first, last) = (self.resolved("part1", m)?, self.resolved("part2", m)?);
        Some(keep_if(m.lexicon?.is_listed_compound(&first, &last)?))
    }

    /// `ValidWordFilter`: see [`spelling_filters::joins_to_no_word`].
    fn valid_word(&self, m: &Matched<'_>) -> Option<Verdict> {
        Some(keep_if(spelling_filters::joins_to_no_word(
            m.lexicon?.as_ref(),
            &self.resolved("word1", m)?,
            &self.resolved("word2", m)?,
        )?))
    }

    /// `AbstractNumberInWordFilter`: see [`spelling_filters::number_in_word`].
    fn number_in_word(&self, m: &Matched<'_>) -> Option<Verdict> {
        let word = self.resolved("word", m)?;
        let suggestions = spelling_filters::number_in_word(m.lexicon?.as_ref(), &word)?;
        Some(if suggestions.is_empty() {
            Verdict::Reject
        } else {
            Verdict::Rewrite(Rewrite::Suggestions(suggestions))
        })
    }

    /// `PotentialCompoundFilter`: see [`spelling_filters::potential_compound`].
    fn potential_compound(&self, m: &Matched<'_>) -> Option<Verdict> {
        let suggestions = spelling_filters::potential_compound(
            m.lexicon?.as_ref(),
            &self.resolved("part1", m)?,
            &self.resolved("part2", m)?,
        )?;
        Some(Verdict::Rewrite(Rewrite::Suggestions(suggestions)))
    }

    /// `AdverbFilter.acceptRuleMatch`: the suggestion is `adjective noun` for the adverb in the
    /// `adverb` argument and the word in `noun`.
    fn adverb(&self, m: &Matched<'_>) -> Option<Verdict> {
        let adverb = self.resolved("adverb", m)?;
        let noun = self.resolved("noun", m)?;
        Some(
            match crate::suggestion_filter::adverb_suggestion(&adverb, &noun) {
                Some(suggestion) => Verdict::Rewrite(Rewrite::Suggestion(suggestion)),
                None => Verdict::Keep(Vec::new()),
            },
        )
    }

    /// `UnderlineSpacesFilter.acceptRuleMatch`: `underlineSpaces` is `before`, `after` or `both`.
    fn underline_spaces(&self) -> Option<Verdict> {
        let which = self.raw("underlineSpaces")?;
        Some(Verdict::Rewrite(Rewrite::UnderlineSpaces {
            before: matches!(which, "before" | "both"),
            after: matches!(which, "after" | "both"),
        }))
    }

    /// `AbstractFutureDateFilter.acceptRuleMatch`: keep a match whose date lies after today.
    fn future_date(&self, m: &Matched<'_>) -> Option<Verdict> {
        let date = self.date(m, false)?;
        // LT compares midnight of that date with the current instant, so today itself is not ahead.
        Some(keep_if(date > m.today?))
    }

    /// `AbstractNewYearDateFilter.acceptRuleMatch`: in January, a date of last year that is not in
    /// December is probably meant for this year.
    fn new_year(&self, m: &Matched<'_>) -> Option<Verdict> {
        last_year(self.date(m, true)?, m.today?)
    }

    /// `YMDNewYearDateFilter.acceptRuleMatch`: the same for a `yyyy-mm-dd` date, whose correction
    /// (`YMDDateHelper.correctDate`) keeps the month and day as written.
    fn new_year_ymd(&self, m: &Matched<'_>) -> Option<Verdict> {
        let text = self.resolved("date", m)?;
        let (year, month, day) = split_ymd(&text)?;
        let date = self.date_in(year.parse().ok()?, month, day)?;
        let mut verdict = last_year(date, m.today?)?;
        if let Verdict::Keep(subst) = &mut verdict {
            subst.push(("{realDate}", format!("{}-{month}-{day}", date.year + 1)));
        }
        Some(verdict)
    }

    /// `DateRangeChecker.acceptRuleMatch`: keep a range whose start `x` is not before its end `y`.
    fn date_range(&self, m: &Matched<'_>) -> Option<Verdict> {
        let number = |key| self.resolved(key, m)?.parse::<i32>().ok();
        Some(keep_if(number("x")? >= number("y")?))
    }

    /// `AbstractDateCheckFilter.acceptRuleMatch`: a weekday that does not belong to the date next to
    /// it; the message names the right one. Without a `year` argument it is this year's date.
    fn weekday_check(&self, m: &Matched<'_>) -> Option<Verdict> {
        let claimed = self
            .lang
            .weekday(&self.resolved("weekDay", m)?.replace('\u{AD}', ""))?;
        let this_year = m.today?.year;
        let year = match self.raw("year") {
            Some(_) => self.resolved("year", m)?.parse().ok()?,
            None => this_year,
        };
        let date = self.date_in(year, &self.resolved("month", m)?, &self.resolved("day", m)?)?;
        let real = date.weekday()?;
        Some(if real == claimed {
            Verdict::Reject
        } else {
            Verdict::Keep(self.weekday_message(real, claimed, this_year))
        })
    }

    /// The placeholders of a weekday check's message: the date's weekday, the one written, and the
    /// current year.
    fn weekday_message(
        &self,
        real: Weekday,
        claimed: Weekday,
        this_year: i32,
    ) -> Vec<(&'static str, String)> {
        vec![
            ("{realDay}", self.lang.weekday_name(real).to_owned()),
            ("{day}", self.lang.weekday_name(claimed).to_owned()),
            ("{currentYear}", this_year.to_string()),
        ]
    }

    /// The token a pattern-element argument (`weekDay:1`) points at: `Some(None)` where the argument
    /// is absent or negative, `None` where it is not a number.
    #[allow(
        clippy::option_option,
        reason = "the two kinds of absence differ: a missing optional argument is fine, a broken one is not"
    )]
    fn element(&self, m: &Matched<'_>, key: &str, default: &str) -> Option<Option<usize>> {
        let n = self.raw(key).unwrap_or(default).parse::<i64>().ok()?;
        Some(m.element_index(n))
    }

    /// The tokens and strings a weekday check reads, from its `weekDay`, `date` or `day`, `month`
    /// and `year` arguments.
    fn operands(&self, m: &Matched<'_>) -> Option<Operands> {
        let week_pos = self.element(m, "weekDay", "")??;
        let week_text = m.tokens[week_pos].text.replace('\u{AD}', "");
        if let Some(at) = self.element(m, "date", "-1")? {
            // `yyyy-mm-dd` in one token.
            let mut parts = m.tokens[at].text.split('-');
            let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
            return Some(Operands {
                week_pos,
                week_text,
                day_pos: at,
                year_pos: Some(at),
                day_text: day.to_owned(),
                month_text: month.to_owned(),
                year_text: Some(year.to_owned()),
                full_date: true,
            });
        }
        let day_pos = self.element(m, "day", "")??;
        let month_pos = self.element(m, "month", "")??;
        let year_pos = self.element(m, "year", "-1")?;
        Some(Operands {
            week_pos,
            week_text,
            day_pos,
            year_pos,
            day_text: m.tokens[day_pos].text.clone(),
            month_text: m.tokens[month_pos].text.clone(),
            year_text: year_pos.map(|at| m.tokens[at].text.clone()),
            full_date: false,
        })
    }

    /// `AbstractDateCheckWithSuggestionsFilter.acceptRuleMatch`: a weekday that does not belong to
    /// the date written next to it, with suggestions that change the weekday, the day or the year.
    fn date_check(&self, m: &Matched<'_>) -> Option<Verdict> {
        let o = self.operands(m)?;
        let claimed = self.lang.weekday(&o.week_text)?;
        let day = u8::try_from(day_number(&o.day_text)?).ok()?;
        let month = month_number(self.lang, &o.month_text)?;
        let year: i32 = match &o.year_text {
            Some(y) => y.parse().ok()?,
            None => m.today?.year,
        };
        let weekday_in = |year| Date { year, month, day }.weekday();
        let real = weekday_in(year)?;
        if real == claimed {
            return Some(Verdict::Reject);
        }
        let this_year = m.today?.year;
        // The weekday would fit this year's date: suggest the year.
        if weekday_in(this_year) == Some(claimed) {
            let at = o.year_pos?;
            let suggestion = if o.full_date {
                format!("{this_year}-{}-{}", o.month_text, o.day_text)
            } else {
                this_year.to_string()
            };
            return Some(Verdict::Replace(Replacement {
                span: token_span(m, at, at),
                message: Some(self.lang.wrong_year_message(this_year)?),
                subst: Vec::new(),
                suggestions: vec![suggestion],
            }));
        }
        let (start, end) = (o.week_pos.min(o.day_pos), o.week_pos.max(o.day_pos));
        // The tokens from `start` to `end`, with the one at `replace_at` written as `with`.
        let rebuild = |replace_at: usize, with: &str| {
            let mut out = String::new();
            for j in start..=end {
                if j > start && has_space_before(m.tokens, j) {
                    out.push(' ');
                }
                out.push_str(if j == replace_at {
                    with
                } else {
                    &m.tokens[j].text
                });
            }
            self.lang.adjust_suggestion(out)
        };
        // Change the weekday...
        let mut suggestions = vec![rebuild(
            o.week_pos,
            &preserve_case(self.lang.weekday_name(real), &o.week_text),
        )];
        // ...or the day of the month, to the nearest one that fits the weekday.
        if let Some(new_day) = new_day_of_month(i64::from(day), month, year, claimed) {
            let written = if o.full_date {
                format!(
                    "{}-{}-{new_day}",
                    o.year_text.as_deref().unwrap_or_default(),
                    o.month_text
                )
            } else {
                self.lang.day_like_original(new_day, &o.day_text)
            };
            suggestions.push(rebuild(o.day_pos, &written));
        }
        Some(Verdict::Replace(Replacement {
            span: token_span(m, start, end),
            message: None,
            subst: self.weekday_message(real, claimed, this_year),
            suggestions,
        }))
    }
}

/// What a weekday check reads from the match.
struct Operands {
    week_pos: usize,
    week_text: String,
    day_pos: usize,
    /// The token holding the year, if the pattern has one.
    year_pos: Option<usize>,
    day_text: String,
    month_text: String,
    year_text: Option<String>,
    /// The date is one `yyyy-mm-dd` token.
    full_date: bool,
}

/// Keep the match as it is, or drop it.
fn keep_if(keep: bool) -> Verdict {
    if keep {
        Verdict::Keep(Vec::new())
    } else {
        Verdict::Reject
    }
}

/// `AbstractNewYearDateFilter`'s test: in January, a date of last year that is not in December.
#[allow(
    clippy::unnecessary_wraps,
    reason = "the filters' common result type, so callers can return it directly"
)]
fn last_year(date: Date, today: Date) -> Option<Verdict> {
    Some(
        if today.month == 1 && date.month != 12 && date.year + 1 == today.year {
            Verdict::Keep(vec![
                ("{year}", date.year.to_string()),
                ("{realYear}", today.year.to_string()),
            ])
        } else {
            Verdict::Reject
        },
    )
}

/// `YMDDateHelper.parseDate`: the three parts of `yyyy-mm-dd`.
fn split_ymd(text: &str) -> Option<(&str, &str, &str)> {
    let mut parts = text.split('-');
    let ymd = (parts.next()?, parts.next()?, parts.next()?);
    parts.next().is_none().then_some(ymd)
}

/// The text range of tokens `from..=to`.
fn token_span(m: &Matched<'_>, from: usize, to: usize) -> Span {
    Span {
        start: m.tokens[from].span.start,
        end: m.tokens[to].span.end,
    }
}

/// Whether whitespace precedes `tokens[k]` (LT `isWhitespaceBefore`).
fn has_space_before(tokens: &[Token], k: usize) -> bool {
    k > 0 && tokens[k].span.start > tokens[k - 1].span.end
}

/// `findNewDayOfMonth`: the nearest other day, up to six away and below the 32nd, that falls on
/// `claimed`; the earlier one wins at equal distance.
fn new_day_of_month(day: i64, month: u8, year: i32, claimed: Weekday) -> Option<i64> {
    let on = |d: i64| {
        let day = u8::try_from(d).ok()?;
        Date { year, month, day }
            .weekday()
            .filter(|w| *w == claimed)
    };
    (1..7).find_map(|difference| {
        let lower = day - difference;
        let upper = day + difference;
        if lower > 0 && on(lower).is_some() {
            return Some(lower);
        }
        (upper < 32 && on(upper).is_some()).then_some(upper)
    })
}

/// The day of the month at the start of `text` (`(\d+).*`), 0 where there is none (the German
/// filter has no spelled-out days).
fn day_number(text: &str) -> Option<i64> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return Some(0);
    }
    digits.parse().ok()
}

/// A month given as a number (`StringUtils.isNumeric`) or by its name or abbreviation.
fn month_number(lang: Lang, text: &str) -> Option<u8> {
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
        return text.parse().ok();
    }
    lang.month(&trim_special(text))
}

/// `StringTools.trimSpecialCharacters`: drop everything but letters, digits, punctuation and
/// spaces (soft hyphens and other format characters).
pub(crate) fn trim_special(text: &str) -> String {
    text.chars()
        .filter(|c| {
            c.is_whitespace()
                || c.is_alphanumeric()
                || c.general_category_group() == GeneralCategoryGroup::Punctuation
                || c.is_ascii_punctuation()
        })
        .collect()
}

impl Lang {
    /// `getDayStrLikeOriginal(day, original)`: the number as it is, but English adds the ordinal
    /// suffix unless `original` is numeric (en `DateCheckFilter.java:63-80`).
    fn day_like_original(self, day: i64, original: &str) -> String {
        match self {
            Self::En if !is_numeric(original) => format!("{day}{}", ordinal_suffix(day)),
            _ => day.to_string(),
        }
    }

    /// `adjustSuggestion`: German "So." and "Sonntag" take different commas; the other languages
    /// leave the suggestion as it is.
    fn adjust_suggestion(self, sugg: String) -> String {
        match self {
            Self::De => adjust_german_suggestion(&sugg),
            _ => sugg,
        }
    }
}

/// `StringTools.isNumeric`: `^[\d\s\.,]*\d$` (Java's `\d` is ASCII).
fn is_numeric(text: &str) -> bool {
    text.chars().next_back().is_some_and(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_whitespace() || c == '.' || c == ',')
}

/// The suffix of the ordinal number `n` (11 to 13 take `th`), as en `DateCheckFilter.java:67-79`.
fn ordinal_suffix(n: i64) -> &'static str {
    if (11..=13).contains(&n) {
        return "th";
    }
    match n % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

/// `StringTools.preserveCase(input, model)`: capitalised like a capitalised `model`, upper-case
/// like an upper-case one, else as is.
fn preserve_case(input: &str, model: &str) -> String {
    let mut chars = model.chars();
    let Some(first) = chars.next() else {
        return input.to_owned();
    };
    let capitalized = first.is_uppercase() && chars.all(|c| !c.is_alphabetic() || c.is_lowercase());
    if capitalized {
        return crate::string_tools::uppercase_first_char(&input.to_lowercase());
    }
    if model
        .chars()
        .all(|c| !(c.is_alphabetic() && c.is_lowercase()))
    {
        return input.to_uppercase();
    }
    input.to_owned()
}

/// `DateCheckFilter.adjustSuggestion` (de): "So." versus "Sonntag" take different commas.
fn adjust_german_suggestion(sugg: &str) -> String {
    let dot_comma = sugg.find(".,");
    if let Some(p) = dot_comma {
        let p = sugg[..p].chars().count();
        if p > 5 && p < 12 {
            return sugg.replace(".,", ",");
        }
    }
    if let Some(p) = sugg.find(',') {
        let p = sugg[..p].chars().count();
        if dot_comma.is_none() && p > 0 && p < 5 {
            return sugg.replace(',', ".,");
        }
    }
    sugg.to_owned()
}

/// `MultitokenSpellerFilter`: see [`spelling_filters::multitoken`]. LT's `patternTokenPos` is the
/// match's first token, counted from its sentence's start token.
fn multitoken_speller(m: &Matched<'_>) -> Option<Verdict> {
    // Lines 38-40.
    if m.tokens[m.range.clone()].iter().all(|t| t.ignore_spelling) {
        return Some(Verdict::Reject);
    }
    let start = m.range.start;
    let sentence = (0..=start).rev().find(|&i| m.is_sentence_start(i))?;
    let texts: Vec<&str> = m.tokens[sentence..=start]
        .iter()
        .map(|t| t.text.as_str())
        .collect();
    let first = spelling_filters::starts_sentence_words(&texts, start - sentence);
    let suggestions = spelling_filters::multitoken(m.lexicon?.as_ref(), m.underlined, first)?;
    Some(if suggestions.is_empty() {
        Verdict::Reject
    } else {
        Verdict::Rewrite(Rewrite::Suggestions(suggestions))
    })
}

/// `InsertCommaFilter`: what the filter reads about the match, kept for after rendering (see
/// [`crate::insert_comma`]). Rejected without a lexicon, as the rule cannot run then.
fn insert_comma(m: &Matched<'_>) -> Option<Verdict> {
    let lexicon = Arc::clone(m.lexicon?);
    let start = m.range.start;
    // `patternTokenPos`: the match's first token, counted from its sentence's start token.
    let sentence = (0..=start).rev().find(|&i| m.is_sentence_start(i))?;
    let has = |t: Option<&Token>, prefix: &str| {
        t.is_some_and(|t| t.tags().any(|tag| tag.starts_with(prefix)))
    };
    // For a one-token match LT's `patternTokens[1]` (`InsertCommaFilter.java:86`) throws, and
    // only when a four-word suggestion reaches that test; here that test is false instead.
    let second = (start + 1 < m.range.end).then(|| m.tokens[start + 1].text.clone());
    Some(Verdict::Rewrite(Rewrite::InsertComma(InsertComma::new(
        lexicon,
        start - sentence,
        has(m.tokens.get(sentence + 1), "ADV:"),
        has(m.tokens.get(start), "VER:"),
        second,
    ))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Span;

    #[test]
    fn a_phrase_the_speller_ignores_is_no_multitoken_error() {
        let verdict = |ignored: [bool; 2]| {
            let mut tokens = vec![
                Token::new("New", Span { start: 0, end: 3 }),
                Token::new("Yorck", Span { start: 4, end: 9 }),
            ];
            for (token, ignored) in tokens.iter_mut().zip(ignored) {
                token.ignore_spelling = ignored;
            }
            multitoken_speller(&Matched {
                tokens: &tokens,
                lasts: vec![Some(0), Some(1)],
                today: None,
                lexicon: None,
                range: 0..2,
                marker_start: 0,
                underlined: "New Yorck",
            })
        };
        assert!(matches!(verdict([true, true]), Some(Verdict::Reject)));
        // One word is not enough; then the filter asks the speller, which is missing here.
        assert!(verdict([true, false]).is_none());
    }
}
