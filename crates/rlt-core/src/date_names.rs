//! Month and weekday names for LanguageTool's date filters, per language.
//!
//! Each table is a chain of tests in the order LT v6.8 makes them (`if (day.startsWith("so"))
//! return SUNDAY; …`), from the language modules' `DateFilterHelper.java` (de, en, fr, es, ar) or
//! `DateCheckFilter.java` (ru, it), under `languagetool-language-modules/<lang>/src/main/java/org/
//! languagetool/rules/<lang>/`.

use crate::clock::Weekday::{self, Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday};
use crate::date_filter::trim_special;

/// The language a date filter reads its month and weekday names in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lang {
    De,
    En,
    Fr,
    Es,
    Ru,
    It,
    Ar,
}

/// One test of a name table.
#[derive(Clone, Copy)]
enum Name {
    /// The lower-cased text starts with this.
    Starts(&'static str),
    /// The lower-cased text is this.
    Is(&'static str),
    /// The text as written is this (the Russian Roman numerals, the Arabic names).
    Exactly(&'static str),
}

use Name::{Exactly, Is, Starts};

/// A name table: the first test that holds gives the value.
type Names<T> = &'static [(Name, T)];

fn lookup<T: Copy>(table: Names<T>, text: &str) -> Option<T> {
    let lower = text.to_lowercase();
    table
        .iter()
        .find(|(name, _)| match name {
            Starts(prefix) => lower.starts_with(prefix),
            Is(word) => lower == *word,
            Exactly(word) => text == *word,
        })
        .map(|&(_, value)| value)
}

impl Lang {
    /// `getDayOfWeek(String)`: the weekday a name or abbreviation stands for. German and English
    /// drop special characters first.
    pub(crate) fn weekday(self, text: &str) -> Option<Weekday> {
        match self {
            Self::De => lookup(DE_DAYS, &trim_special(text)),
            Self::En => lookup(EN_DAYS, &trim_special(text)),
            Self::Fr => lookup(FR_DAYS, text),
            Self::Es => lookup(ES_DAYS, text),
            Self::Ru => lookup(RU_DAYS, text),
            Self::It => lookup(IT_DAYS, text),
            Self::Ar => lookup(AR_DAYS, text),
        }
    }

    /// `getMonth(String)`: the month (1-12) a name or abbreviation stands for.
    pub(crate) fn month(self, text: &str) -> Option<u8> {
        let table = match self {
            Self::De => DE_MONTHS,
            Self::En => EN_MONTHS,
            Self::Fr => FR_MONTHS,
            Self::Es => ES_MONTHS,
            Self::Ru => RU_MONTHS,
            Self::It => IT_MONTHS,
            Self::Ar => AR_MONTHS,
        };
        lookup(table, text)
    }

    /// `getDayOfWeek(Calendar)`: the weekday's name as a suggestion or message shows it.
    ///
    /// Spanish and Italian have their own tables in LT; the others take the JDK's
    /// `Calendar.getDisplayName(DAY_OF_WEEK, LONG, locale)`, recorded here from JDK 21.
    pub(crate) fn weekday_name(self, day: Weekday) -> &'static str {
        let names = match self {
            Self::De => [
                "Sonntag",
                "Montag",
                "Dienstag",
                "Mittwoch",
                "Donnerstag",
                "Freitag",
                "Samstag",
            ],
            Self::En => [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ],
            Self::Fr => [
                "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
            ],
            Self::Es => [
                "domingo",
                "lunes",
                "martes",
                "miércoles",
                "jueves",
                "viernes",
                "sábado",
            ],
            Self::Ru => [
                "воскресенье",
                "понедельник",
                "вторник",
                "среда",
                "четверг",
                "пятница",
                "суббота",
            ],
            Self::It => [
                "domenica",
                "lunedì",
                "martedì",
                "mercoledì",
                "giovedì",
                "venerdì",
                "sabato",
            ],
            Self::Ar => [
                "الأحد",
                "الاثنين",
                "الثلاثاء",
                "الأربعاء",
                "الخميس",
                "الجمعة",
                "السبت",
            ],
        };
        names[day as usize]
    }

    /// `getErrorMessageWrongYear()` with `{currentYear}` filled in; `None` for the languages whose
    /// filter (`AbstractDateCheckFilter`) never suggests another year.
    pub(crate) fn wrong_year_message(self, year: i32) -> Option<String> {
        Some(match self {
            Self::De => {
                format!("Dieses Datum stimmt nicht mit dem Tag überein. Meinten Sie \"{year}\"?")
            }
            Self::En => format!("This date is wrong. Did you mean \"{year}\"?"),
            Self::Fr => {
                format!("Cette date est incorrecte. Faites-vous référence à l'année \"{year}\" ?")
            }
            // LT's wording, "Este fecha" included.
            Self::Es => format!("Este fecha no es correcta. ¿Se refería al año \"{year}\"?"),
            Self::Ru | Self::It | Self::Ar => return None,
        })
    }
}

/// `sonnabend` is tested before `so`.
const DE_DAYS: Names<Weekday> = &[
    (Starts("sonnabend"), Saturday),
    (Starts("so"), Sunday),
    (Starts("mo"), Monday),
    (Starts("di"), Tuesday),
    (Starts("mi"), Wednesday),
    (Starts("do"), Thursday),
    (Starts("fr"), Friday),
    (Starts("sa"), Saturday),
];

const DE_MONTHS: Names<u8> = &[
    (Starts("jän"), 1),
    (Starts("jan"), 1),
    (Starts("feb"), 2),
    (Starts("mär"), 3),
    (Starts("apr"), 4),
    (Starts("mai"), 5),
    (Starts("jun"), 6),
    (Starts("jul"), 7),
    (Starts("aug"), 8),
    (Starts("sep"), 9),
    (Starts("okt"), 10),
    (Starts("nov"), 11),
    (Starts("dez"), 12),
];

const EN_DAYS: Names<Weekday> = &[
    (Starts("su"), Sunday),
    (Starts("mo"), Monday),
    (Starts("tu"), Tuesday),
    (Starts("we"), Wednesday),
    (Starts("th"), Thursday),
    (Starts("fr"), Friday),
    (Starts("sa"), Saturday),
];

const EN_MONTHS: Names<u8> = &[
    (Starts("jan"), 1),
    (Starts("feb"), 2),
    (Starts("mar"), 3),
    (Starts("apr"), 4),
    (Starts("may"), 5),
    (Starts("jun"), 6),
    (Starts("jul"), 7),
    (Starts("aug"), 8),
    (Starts("sep"), 9),
    (Starts("oct"), 10),
    (Starts("nov"), 11),
    (Starts("dec"), 12),
];

const FR_DAYS: Names<Weekday> = &[
    (Starts("dim"), Sunday),
    (Starts("lun"), Monday),
    (Starts("mar"), Tuesday),
    (Starts("mer"), Wednesday),
    (Starts("jeu"), Thursday),
    (Starts("ven"), Friday),
    (Starts("sam"), Saturday),
];

/// "juin" and "juillet" are not cut to three letters, which would be ambiguous.
const FR_MONTHS: Names<u8> = &[
    (Starts("jan"), 1),
    (Starts("fév"), 2),
    (Starts("fev"), 2),
    (Starts("mar"), 3),
    (Starts("avr"), 4),
    (Starts("mai"), 5),
    (Starts("juin"), 6),
    (Starts("juil"), 7),
    (Starts("aou"), 8),
    (Starts("aoû"), 8),
    (Starts("sep"), 9),
    (Starts("oct"), 10),
    (Starts("nov"), 11),
    (Starts("déc"), 12),
    (Starts("dec"), 12),
];

const ES_DAYS: Names<Weekday> = &[
    (Is("do"), Sunday),
    (Is("domingo"), Sunday),
    (Is("lu"), Monday),
    (Is("lunes"), Monday),
    (Is("ma"), Tuesday),
    (Is("martes"), Tuesday),
    (Is("mi"), Wednesday),
    (Is("miércoles"), Wednesday),
    (Is("ju"), Thursday),
    (Is("jueves"), Thursday),
    (Is("vi"), Friday),
    (Is("viernes"), Friday),
    (Is("sa"), Saturday),
    (Is("sábado"), Saturday),
];

const ES_MONTHS: Names<u8> = &[
    (Starts("en"), 1),
    (Starts("fe"), 2),
    (Starts("mar"), 3),
    (Starts("mzo"), 3),
    (Starts("ab"), 4),
    (Starts("may"), 5),
    (Starts("my"), 5),
    (Starts("jun"), 6),
    (Is("jn"), 6),
    (Starts("jul"), 7),
    (Is("jl"), 7),
    (Starts("ag"), 8),
    (Starts("se"), 9),
    (Starts("oc"), 10),
    (Starts("no"), 11),
    (Starts("di"), 12),
];

const RU_DAYS: Names<Weekday> = &[
    (Starts("пн"), Monday),
    (Is("понедельник"), Monday),
    (Starts("вт"), Tuesday),
    (Starts("ср"), Wednesday),
    (Starts("чт"), Thursday),
    (Is("четверг"), Thursday),
    (Is("пт"), Friday),
    (Starts("пятниц"), Friday),
    (Starts("сб"), Saturday),
    (Starts("суббот"), Saturday),
    (Starts("вс"), Sunday),
    (Is("воскресенье"), Sunday),
];

const RU_MONTHS: Names<u8> = &[
    (Is("январь"), 1),
    (Exactly("I"), 1),
    (Is("января"), 1),
    (Is("янв"), 1),
    (Is("февраль"), 2),
    (Exactly("II"), 2),
    (Is("февраля"), 2),
    (Is("фев"), 2),
    (Is("март"), 3),
    (Exactly("III"), 3),
    (Is("марта"), 3),
    (Is("мар"), 3),
    (Is("апрель"), 4),
    (Exactly("IV"), 4),
    (Is("апреля"), 4),
    (Is("апр"), 4),
    (Is("май"), 5),
    (Exactly("V"), 5),
    (Is("мая"), 5),
    (Is("июнь"), 6),
    (Exactly("VI"), 6),
    (Is("июня"), 6),
    (Is("ин"), 6),
    (Is("июль"), 7),
    (Exactly("VII"), 7),
    (Is("июля"), 7),
    (Is("ил"), 7),
    (Is("август"), 8),
    (Exactly("VIII"), 8),
    (Is("августа"), 8),
    (Is("авг"), 8),
    (Is("сентябрь"), 9),
    (Exactly("IX"), 9),
    (Is("сентября"), 9),
    (Is("сен"), 9),
    (Is("октябрь"), 10),
    (Exactly("X"), 10),
    (Is("октября"), 10),
    (Is("окт"), 10),
    (Is("ноябрь"), 11),
    (Exactly("XI"), 11),
    (Is("ноября"), 11),
    (Is("ноя"), 11),
    (Is("декабрь"), 12),
    (Exactly("XII"), 12),
    (Is("декабря"), 12),
    (Is("дек"), 12),
];

/// LT also tests the full names (`day.equals("domenica")`), which the prefixes already cover.
const IT_DAYS: Names<Weekday> = &[
    (Starts("do"), Sunday),
    (Starts("lu"), Monday),
    (Starts("ma"), Tuesday),
    (Starts("me"), Wednesday),
    (Starts("gi"), Thursday),
    (Starts("ve"), Friday),
    (Starts("sa"), Saturday),
];

const IT_MONTHS: Names<u8> = &[
    (Starts("gen"), 1),
    (Starts("feb"), 2),
    (Starts("mar"), 3),
    (Starts("apr"), 4),
    (Starts("mag"), 5),
    (Starts("giu"), 6),
    (Starts("lug"), 7),
    (Starts("ago"), 8),
    (Starts("set"), 9),
    (Starts("ott"), 10),
    (Starts("nov"), 11),
    (Starts("dic"), 12),
];

const AR_DAYS: Names<Weekday> = &[
    (Exactly("السبت"), Saturday),
    (Exactly("الأحد"), Sunday),
    (Exactly("الإثنين"), Monday),
    (Exactly("الاثنين"), Monday),
    (Exactly("الثلاثاء"), Tuesday),
    (Exactly("الأربعاء"), Wednesday),
    (Exactly("الخميس"), Thursday),
    (Exactly("الجمعة"), Friday),
];

/// The Syriac names, then those taken from English and from French.
const AR_MONTHS: Names<u8> = &[
    (Exactly("كانون الثاني"), 1),
    (Exactly("كانون ثاني"), 1),
    (Exactly("شباط"), 2),
    (Exactly("آذار"), 3),
    (Exactly("نيسان"), 4),
    (Exactly("أيار"), 5),
    (Exactly("حزيران"), 6),
    (Exactly("تموز"), 7),
    (Exactly("آب"), 8),
    (Exactly("أيلول"), 9),
    (Exactly("تشرين الأول"), 10),
    (Exactly("تشرين الثاني"), 11),
    (Exactly("كانون الأول"), 12),
    (Exactly("تشرين ثاني"), 11),
    (Exactly("كانون أول"), 12),
    (Exactly("يناير"), 1),
    (Exactly("فبراير"), 2),
    (Exactly("مارس"), 3),
    (Exactly("أبريل"), 4),
    (Exactly("مايو"), 5),
    (Exactly("يونيو"), 6),
    (Exactly("يوليو"), 7),
    (Exactly("أغسطس"), 8),
    (Exactly("سبتمبر"), 9),
    (Exactly("أكتوبر"), 10),
    (Exactly("نوفمبر"), 11),
    (Exactly("ديسمبر"), 12),
    (Exactly("جانفي"), 1),
    (Exactly("جانفييه"), 1),
    (Exactly("فيفري"), 2),
    (Exactly("أفريل"), 4),
    (Exactly("ماي"), 5),
    (Exactly("جوان"), 6),
    (Exactly("جويلية"), 7),
    (Exactly("أوت"), 8),
];

#[cfg(test)]
mod tests {
    use super::Lang::{self, Ar, De, En, Es, Fr, It, Ru};
    use crate::clock::Weekday::{
        self, Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday,
    };

    const LANGS: [Lang; 7] = [De, En, Fr, Es, Ru, It, Ar];
    const DAYS: [Weekday; 7] = [
        Sunday, Monday, Tuesday, Wednesday, Thursday, Friday, Saturday,
    ];

    #[test]
    fn every_weekday_name_reads_back_as_its_day() {
        for lang in LANGS {
            for day in DAYS {
                assert_eq!(lang.weekday(lang.weekday_name(day)), Some(day), "{lang:?}");
            }
        }
    }

    #[test]
    fn months_are_read_in_lt_s_order_and_spelling() {
        for (lang, text, month) in [
            (Fr, "Juillet", Some(7)),
            (Fr, "juin", Some(6)),
            (Fr, "jui", None),
            (Es, "mzo", Some(3)),
            (Es, "jl", Some(7)),
            (Es, "jlo", None),
            (Ru, "Октября", Some(10)),
            (Ru, "октябре", None),
            (Ru, "XII", Some(12)),
            (Ru, "xii", None),
            (It, "ott", Some(10)),
            (Ar, "نيسان", Some(4)),
            (Ar, "كانون الثاني", Some(1)),
        ] {
            assert_eq!(lang.month(text), month, "{lang:?} {text}");
        }
    }

    #[test]
    fn spanish_weekdays_are_whole_words_and_french_ones_prefixes() {
        assert_eq!(Es.weekday("Lunes"), Some(Monday));
        assert_eq!(Es.weekday("lun"), None);
        assert_eq!(Fr.weekday("Ven"), Some(Friday));
    }
}
