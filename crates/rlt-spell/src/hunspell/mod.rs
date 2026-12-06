//! A port of the parts of Hunspell 1.7.1 that `Hunspell::spell` runs for LanguageTool's German
//! dictionary (`de_DE.aff`/`de_DE.dic`), as the `hunspell` native library in LanguageTool 6.8
//! runs them.
//!
//! LanguageTool reaches Hunspell through `hunspell-2.1.2.jar` (JNA), which bundles a
//! `libhunspell` built in January 2023. On all 135,107 probe words that library gives the same
//! verdicts as Hunspell 1.7.0 and 1.7.1 built from source, and differs from 1.7.2 on 136 (1.7.2
//! rejects some compounds of three or more parts) and from 1.7.5 on 163, so this port follows
//! 1.7.1. JNA prefers a `libhunspell.so` on the system library path over the bundled one, so
//! LanguageTool on a machine with another Hunspell installed answers differently.
//!
//! The port follows the C++ closely, down to its byte strings, its own UTF-8/UTF-16 conversion
//! and case table, its hash table and homonym chains, and the order it tries affixes in, since
//! each of these decides some verdicts. Directives `de_DE.aff` does not use are rejected when the
//! affix file is read, so a dictionary that needs more of Hunspell fails to load instead of being
//! checked differently. Hunspell's CPU-time limit in compound checking (`TIMELIMIT`) becomes a
//! fixed count of split positions per `spell` call ([`COMPOUND_STEPS`]), so verdicts do not depend
//! on the machine and a long word of short parts cannot keep the search going for long.
//!
//! Hunspell is licensed MPL-1.1 OR GPL-2.0-or-later OR LGPL-2.1-or-later; this module and its
//! submodules are a derived work of `src/hunspell/{hunspell,affixmgr,affentry,hashmgr,csutil}.cxx`
//! and `utf_info.hxx` of Hunspell 1.7.1 and carry the same licence. Line numbers cited in them are
//! of Hunspell 1.7.1 (<https://github.com/hunspell/hunspell/tree/v1.7.1/src/hunspell>).

mod aff;
mod affix;
mod case_table;
mod dic;
mod utf;

use aff::Aff;
use affix::{InCpd, St};
use dic::{Dic, Entry};
use utf::CapType;

use crate::SpellError;

/// An affix flag (`FLAG` is `unsigned short`; the dictionary uses one byte per flag).
type Flag = u16;

/// `ONLYUPCASEFLAG` (`csutil.hxx:126`): marks the capitalised forms `add_hidden_capitalized_word`
/// adds.
const ONLYUPCASE: Flag = 65511;

/// `SPELL_XML` (`hunspell.hxx:79`).
const SPELL_XML: &[u8] = b"<?xml?>";

/// `MAXWORDUTF8LEN` (`hunspell.cxx:85`).
const MAXWORDUTF8LEN: usize = 300;

/// `MAXSHARPS` (`hunspell.hxx:85`).
const MAXSHARPS: usize = 5;

/// The `info` bits `spell` and `checkword` pass around and read (`SPELL_FORBIDDEN`,
/// `SPELL_INITCAP`); the others are only written. `work` rides along so `checkword` can charge
/// its compound search to the whole `spell` call.
#[derive(Debug, Default, Clone, Copy)]
struct Info {
    forbidden: bool,
    initcap: bool,
    work: Work,
}

/// How many split positions one `spell` call may try in `compound_check`, over every case
/// variant and every `BREAK` sub-word it checks.
///
/// Hunspell bounds the search by CPU time instead: a top-level `compound_check` call
/// (`wordnum == 0`) starts a clock, a nested call past `TIMELIMIT` (1/20 s, `atypes.hxx:104`)
/// clears it (`affixmgr.cxx:1603-1611`), and every split-loop iteration then returns NULL
/// (lines 1636-1637), so the word is not a compound. A time limit makes verdicts depend on the
/// machine, so the port counts the iterations it tests at instead, and gives the same answer
/// once the count is spent. The count is per `spell` call rather than per top-level
/// `compound_check`, so the up to nine `BREAK` splits `check_breaks` tries cannot multiply it.
///
/// The largest count measured (2026-12-06) was 1,318 (`MAX_STEPS_SEEN` in the tests): 1,235 over the 135,107
/// German probe words, and 1,318 over every `de_DE.dic` stem and word-list entry in three cases
/// (1,176,182 words, `Dr.-K.-E.-Zachariae-von-Lingenthal-Straße`). The cap is about 76 times
/// that. Without it, a word of overlapping parts such as `Einbau` + `einbau`×k + `xq` takes 4
/// times as many steps for every 12 bytes (9.4 s at 128 bytes in a release build); with it,
/// such a word stops after the cap, in tens of milliseconds.
const COMPOUND_STEPS: u32 = 100_000;

/// What a `spell` call has spent.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Work {
    /// Split positions `compound_check` may still try.
    pub(crate) steps_left: u32,
    /// Split positions tried.
    pub(crate) steps: u32,
    /// `spell_internal` calls, the word itself and every `BREAK` part.
    pub(crate) calls: u32,
}

/// A loaded dictionary.
#[derive(Debug)]
pub(crate) struct Hunspell {
    aff: Aff,
    dic: Dic,
}

impl Hunspell {
    /// Reads the affix and dictionary files (`AffixMgr::parse_file`, `HashMgr::load_tables`).
    pub(crate) fn new(aff: &[u8], dic: &[u8]) -> Result<Self, SpellError> {
        let aff = Aff::parse(aff)?;
        let dic = Dic::load(dic, aff.forbidden)?;
        Ok(Self { aff, dic })
    }

    /// `Hunspell_spell` and `HunspellImpl::spell` (`hunspell.cxx:437-450`). The Java binding
    /// passes the word as a NUL-terminated UTF-8 string, so a NUL ends it.
    pub(crate) fn spell(&self, word: &str) -> bool {
        self.spell_budgeted(word, COMPOUND_STEPS).0
    }

    /// [`Hunspell::spell`] with `steps` split positions to spend, and what it spent.
    pub(crate) fn spell_budgeted(&self, word: &str, steps: u32) -> (bool, Work) {
        let bytes = word.as_bytes();
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let mut spent = Work {
            steps_left: steps,
            ..Work::default()
        };
        let ok = self.spell_internal(&bytes[..end], &mut spent);
        #[cfg(test)]
        tests::MOST_WORK.with(|cell| {
            let mut most = cell.get();
            most.steps = most.steps.max(spent.steps);
            most.calls = most.calls.max(spent.calls);
            cell.set(most);
        });
        (ok, spent)
    }

    /// `HunspellImpl::spell_internal` (`hunspell.cxx:452-770`).
    fn spell_internal(&self, word: &[u8], spent: &mut Work) -> bool {
        spent.calls = spent.calls.saturating_add(1);
        if word == SPELL_XML {
            return true;
        }
        if word.len() >= MAXWORDUTF8LEN {
            return false;
        }
        let Some(mut w) = cleanword2(word) else {
            return true;
        };
        if is_number(&w.scw) {
            return true;
        }
        let mut info = Info {
            work: *spent,
            ..Info::default()
        };
        let rv = self.check_cases(&mut w, &mut info);
        *spent = info.work;
        if rv.is_some() {
            // `WARN` is not set in `de_DE.aff`, so a hit is always correct.
            return true;
        }
        if self.aff.breaks.is_empty() || info.forbidden {
            return false;
        }
        self.check_breaks(&mut w.scw, spent)
    }

    /// The `switch (captype)` of `spell_internal` (`hunspell.cxx:521-660`).
    fn check_cases(&self, w: &mut Cleaned, info: &mut Info) -> Option<Entry> {
        let captype = w.captype;
        match captype {
            CapType::HuhCap | CapType::HuhInitCap | CapType::NoCap => {
                let rv = self.checkword(&w.scw, info);
                if rv.is_none() && w.abbv > 0 {
                    return self.checkword(&with_dot(&w.scw), info);
                }
                rv
            }
            CapType::AllCap => self
                .check_allcap(w, info)
                .or_else(|| self.check_initcap(w, info, captype)),
            CapType::InitCap => self.check_initcap(w, info, captype),
        }
    }

    /// The `ALLCAP` case before it falls through to `INITCAP` (`hunspell.cxx:533-600`).
    fn check_allcap(&self, w: &mut Cleaned, info: &mut Info) -> Option<Entry> {
        if let Some(rv) = self.checkword(&w.scw, info) {
            return Some(rv);
        }
        if w.abbv > 0 {
            if let Some(rv) = self.checkword(&with_dot(&w.scw), info) {
                return Some(rv);
            }
        }
        if let Some(apos) = w.scw.iter().position(|&b| b == b'\'') {
            w.all_small();
            if apos + 1 < w.scw.len() {
                let (mut part1u, _) = utf::u8_u16(&w.scw[..=apos]);
                let (mut part2u, _) = utf::u8_u16(&w.scw[apos + 1..]);
                utf::init_cap(&mut part2u);
                let mut scw = w.scw[..=apos].to_vec();
                scw.extend_from_slice(&utf::u16_u8(&part2u));
                part1u.append(&mut part2u);
                w.scw = scw;
                w.sunicw = part1u;
                if let Some(rv) = self.checkword(&w.scw, info) {
                    return Some(rv);
                }
                w.init_cap();
                if let Some(rv) = self.checkword(&w.scw, info) {
                    return Some(rv);
                }
            }
        }
        if self.aff.checksharps && find(&w.scw, b"SS", 0).is_some() {
            w.all_small();
            let mut u8buffer = w.scw.clone();
            let mut rv = self.spellsharps(&mut u8buffer, 0, 0, 0, info);
            if rv.is_none() {
                w.init_cap();
                rv = self.spellsharps(&mut w.scw, 0, 0, 0, info);
            }
            if w.abbv > 0 && rv.is_none() {
                u8buffer.push(b'.');
                rv = self.spellsharps(&mut u8buffer, 0, 0, 0, info);
                if rv.is_none() {
                    let mut dotted = with_dot(&w.scw);
                    rv = self.spellsharps(&mut dotted, 0, 0, 0, info);
                }
            }
            if rv.is_some() {
                return rv;
            }
        }
        None
    }

    /// The `INITCAP` case, also reached from `ALLCAP` (`hunspell.cxx:602-659`).
    fn check_initcap(&self, w: &mut Cleaned, info: &mut Info, captype: CapType) -> Option<Entry> {
        let allcap = captype == CapType::AllCap;
        let initcap = captype == CapType::InitCap;
        let idot = w.scw.first() == Some(&0xc4) && w.scw.get(1) == Some(&0xb0);
        if allcap {
            w.all_small();
            w.init_cap();
            if idot {
                w.scw.splice(0..1, [0xc4, 0xb0]);
            }
        }
        info.initcap = initcap;
        let mut rv = self.checkword(&w.scw, info);
        info.initcap = false;
        if info.forbidden {
            return None;
        }
        if rv.is_some_and(|e| self.is_keepcase(e)) && allcap {
            rv = None;
        }
        // `langnum` is not Turkic (no `LANG` line), so a dotted capital I ends the search.
        if rv.is_some() || idot {
            return rv;
        }
        w.all_small();
        let mut u8buffer = w.scw.clone();
        w.init_cap();
        rv = self.checkword(&u8buffer, info);
        if w.abbv > 0 && rv.is_none() {
            u8buffer.push(b'.');
            rv = self.checkword(&u8buffer, info);
            if rv.is_none() {
                u8buffer = with_dot(&w.scw);
                info.initcap = initcap;
                rv = self.checkword(&u8buffer, info);
                info.initcap = false;
                if rv.is_some_and(|e| self.is_keepcase(e)) && allcap {
                    rv = None;
                }
                return rv;
            }
        }
        if rv.is_some_and(|e| self.is_keepcase(e))
            && (allcap || !(self.aff.checksharps && find(&u8buffer, "ß".as_bytes(), 0).is_some()))
        {
            rv = None;
        }
        rv
    }

    /// `HunspellImpl::is_keepcase` (`hunspell.cxx:427-430`).
    fn is_keepcase(&self, e: Entry) -> bool {
        self.aff.keepcase != 0 && self.dic.test(e, self.aff.keepcase)
    }

    /// `HunspellImpl::spellsharps` (`hunspell.cxx:400-425`): every way of writing the `ss` in
    /// `base` as `ß`, up to `MAXSHARPS` of them.
    fn spellsharps(
        &self,
        base: &mut Vec<u8>,
        n_pos: usize,
        n: usize,
        repnum: usize,
        info: &mut Info,
    ) -> Option<Entry> {
        match find(base, b"ss", n_pos) {
            Some(pos) if n < MAXSHARPS => {
                base[pos] = 0xc3;
                base[pos + 1] = 0x9f;
                if let Some(h) = self.spellsharps(base, pos + 2, n + 1, repnum + 1, info) {
                    return Some(h);
                }
                base[pos] = b's';
                base[pos + 1] = b's';
                self.spellsharps(base, pos + 2, n + 1, repnum, info)
            }
            _ if repnum > 0 => self.checkword(base, info),
            _ => None,
        }
    }

    /// The `BREAK` handling at the end of `spell_internal` (`hunspell.cxx:674-767`). Every
    /// `BREAK` entry is one byte (the parser refuses others), so the `^`/`$` patterns of
    /// `hunspell.cxx:691-709` never apply and the LANG_hu dash rule is off.
    fn check_breaks(&self, scw: &mut Vec<u8>, spent: &mut Work) -> bool {
        let breaks = &self.aff.breaks;
        #[allow(clippy::naive_bytecount, reason = "words are short")]
        let nbr: usize = breaks
            .iter()
            .map(|j| scw.iter().filter(|&&b| b == j[0]).count())
            .sum();
        if nbr >= 10 {
            return false;
        }
        let wl = scw.len();
        for second in [true, false] {
            for j in breaks {
                let plen = j.len();
                let Some(mut found) = find(scw, j, 0) else {
                    continue;
                };
                if found == 0 || found >= wl - plen {
                    continue;
                }
                if second {
                    // Try to break at the second occurrence, to find dictionary words that
                    // hold the break character.
                    if let Some(found2) = find(scw, j, found + 1) {
                        if found2 < wl - plen {
                            found = found2;
                        }
                    }
                }
                if !self.spell_internal(&scw[found + plen..], spent) {
                    continue;
                }
                let suffix = scw.split_off(found);
                if self.spell_internal(scw, spent) {
                    return true;
                }
                scw.extend_from_slice(&suffix);
            }
        }
        false
    }

    /// `HunspellImpl::checkword` (`hunspell.cxx:772-885`).
    fn checkword(&self, word: &[u8], info: &mut Info) -> Option<Entry> {
        if word.is_empty() {
            return None;
        }
        let a = &self.aff;
        let mut he = self.dic.lookup(word);
        if he.is_some_and(|e| self.dic.test(e, a.forbidden)) {
            info.forbidden = true;
            return None;
        }
        while let Some(e) = he {
            let skip = self.dic.test(e, a.need_affix)
                || self.dic.test(e, a.only_in_compound)
                || (info.initcap && self.dic.test(e, ONLYUPCASE));
            if !skip {
                break;
            }
            he = self.dic.homonym(e);
        }
        if he.is_some() {
            return he;
        }
        let mut st = St::default();
        let he = self.affix_check(word, 0, InCpd::Not, &mut st).filter(|&e| {
            !(self.dic.test(e, a.only_in_compound)
                || (info.initcap && self.dic.test(e, ONLYUPCASE)))
        });
        if let Some(e) = he {
            if self.dic.test(e, a.forbidden) {
                info.forbidden = true;
                return None;
            }
            return Some(e);
        }
        if a.compound_begin == 0 {
            return None;
        }
        // One call, any number of parts (`hunspell.cxx:859-861`). Hunspell 1.7.2 first tries
        // two parts only and rejects a longer compound that has a simple suggestion; the library
        // LanguageTool bundles does not.
        st.work = info.work;
        let he = self.compound_check(word, 0, &mut st);
        info.work = st.work;
        he
    }
}

/// `cleanword2`'s results (`hunspell.cxx:253-294`).
#[derive(Debug)]
struct Cleaned {
    /// The cleaned word (`scw`).
    scw: Vec<u8>,
    /// Its UTF-16 units (`sunicw`), cut short where `u8_u16` stopped.
    sunicw: Vec<u16>,
    captype: CapType,
    /// The number of trailing dots removed.
    abbv: usize,
}

impl Cleaned {
    /// `mkallsmall2`: lower-cases `sunicw` and rewrites `scw` from it.
    fn all_small(&mut self) {
        utf::all_small(&mut self.sunicw);
        self.scw = utf::u16_u8(&self.sunicw);
    }

    /// `mkinitcap2`.
    fn init_cap(&mut self) {
        utf::init_cap(&mut self.sunicw);
        self.scw = utf::u16_u8(&self.sunicw);
    }
}

/// `HunspellImpl::cleanword2`: leading spaces and trailing dots removed; `None` when nothing is
/// left.
fn cleanword2(src: &[u8]) -> Option<Cleaned> {
    let start = src.iter().take_while(|&&b| b == b' ').count();
    let rest = &src[start..];
    let end = rest.len() - rest.iter().rev().take_while(|&&b| b == b'.').count();
    if end == 0 {
        return None;
    }
    let scw = rest[..end].to_vec();
    let (sunicw, _) = utf::u8_u16(&scw);
    let captype = utf::captype(&sunicw);
    Some(Cleaned {
        scw,
        sunicw,
        captype,
        abbv: rest.len() - end,
    })
}

/// The number rule of `spell_internal` (`hunspell.cxx:503-518`): digits with single `.`, `,` or
/// `-` between them, starting and ending with a digit.
fn is_number(scw: &[u8]) -> bool {
    let mut num = false;
    let mut sep = false;
    for (i, &b) in scw.iter().enumerate() {
        if b.is_ascii_digit() {
            num = true;
            sep = false;
        } else if matches!(b, b',' | b'.' | b'-') {
            if sep || i == 0 {
                return false;
            }
            num = false;
            sep = true;
        } else {
            return false;
        }
    }
    num
}

fn with_dot(s: &[u8]) -> Vec<u8> {
    let mut v = s.to_vec();
    v.push(b'.');
    v
}

/// `std::string::find(needle, from)`.
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_single_separators_between_digits() {
        assert!(is_number(b"1.000,50"));
        assert!(is_number(b"2-3"));
        assert!(!is_number(b"1..2"));
        assert!(!is_number(b"-1"));
        assert!(!is_number(b"1-"));
        assert!(!is_number(b"1a"));
    }

    #[test]
    fn cleaning_strips_leading_spaces_and_trailing_dots() {
        let c = cleanword2(b"  usw..").unwrap();
        assert_eq!(c.scw, b"usw");
        assert_eq!(c.abbv, 2);
        assert!(cleanword2(b" ...").is_none());
    }

    /// A small dictionary exercising affixes, compounds, `KEEPCASE` and `CHECKSHARPS`.
    const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmph\nCHECKSHARPS\nCOMPOUNDBEGIN x\n\
        COMPOUNDMIDDLE y\nCOMPOUNDEND z\nCOMPOUNDPERMITFLAG c\nFORBIDDENWORD d\n\
        ONLYINCOMPOUND o\nNEEDAFFIX h\nKEEPCASE w\nCOMPOUNDMIN 2\nBREAK 2\nBREAK -\nBREAK .\n\
        SFX S Y 1\nSFX S 0 s .\nSFX E Y 1\nSFX E 0 e [^e]\n";
    const DIC: &str = "6\nHaus/Sx\nTür/x\ntür/z\nStraße/w\nBoot/Sx\nVerboten/d\n";

    fn hun() -> Hunspell {
        Hunspell::new(AFF.as_bytes(), DIC.as_bytes()).unwrap()
    }

    #[test]
    fn words_affixes_and_cases() {
        let h = hun();
        assert!(h.spell("Haus"));
        // `S` appends `s`; `Haus` has no `E`.
        assert!(h.spell("Hauss"));
        assert!(!h.spell("Hause"));
        // All caps falls through to the capitalised form (`hunspell.cxx:602-621`).
        assert!(h.spell("HAUS"));
        assert!(!h.spell("haus"));
        // A FORBIDDENWORD sets SPELL_FORBIDDEN, which also skips BREAK (`hunspell.cxx:674`).
        assert!(!h.spell("Verboten"));
        assert!(h.spell("12.000"));
        assert!(h.spell(""));
        assert!(h.spell("Haus\0Tür"));
    }

    #[test]
    fn sharp_s_and_keepcase() {
        let h = hun();
        assert!(h.spell("Straße"));
        // KEEPCASE rejects the all-caps form, but CHECKSHARPS finds `Straße` through `ss` → `ß`
        // before that (`hunspell.cxx:580-599`).
        assert!(h.spell("STRASSE"));
        assert!(!h.spell("STRAßE"));
    }

    /// A middle part whose dictionary root is longer than its surface and covers the rest of
    /// the word: `cd` is `cdef` with `ef` stripped by an empty suffix, so `abcdef` is `ab` +
    /// (`cd` + `ef`), and the forbidden-word check after the recursive `compound_check`
    /// (`affixmgr.cxx:2109-2130`) compares a root that ends exactly at the end of the word.
    /// Hunspell reads the string's NUL terminator there. The bundled native library accepts
    /// `abcdef` and rejects `abcdefx`.
    #[test]
    fn compound_root_reaching_the_word_end() {
        let aff = "SET UTF-8\nCOMPOUNDBEGIN x\nCOMPOUNDMIDDLE y\nCOMPOUNDEND z\n\
            COMPOUNDPERMITFLAG c\nCOMPOUNDMIN 2\nBREAK 0\nSFX A Y 1\nSFX A ef 0/c ef\n";
        let dic = "3\nab/x\ncdef/Ay\nef/z\n";
        let h = Hunspell::new(aff.as_bytes(), dic.as_bytes()).unwrap();
        assert!(h.spell("abcdef"));
        assert!(!h.spell("abcdefx"));
        assert!(h.spell("cdef"));
        assert!(!h.spell("abcd"));
    }

    /// The most split positions any word measured needed (see [`COMPOUND_STEPS`]).
    const MAX_STEPS_SEEN: u32 = 1318;

    thread_local! {
        /// The largest `steps` and `calls` any `spell` call on this thread has used.
        pub(super) static MOST_WORK: std::cell::Cell<Work> = std::cell::Cell::new(Work::default());
    }

    /// The most work any German probe word takes, through `GermanSpellerRule`'s path (which
    /// asks Hunspell about derived forms too) and through the bare dictionary. It must stay
    /// within [`MAX_STEPS_SEEN`], the number [`COMPOUND_STEPS`] was chosen against.
    #[test]
    fn de_probe_words_stay_within_the_compound_budget() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let artifact = root.join("resources/de/spell.rkyv");
        let words = root.join("target/spell-probe/de/words.java.jsonl");
        let (Ok(bytes), Ok(lines)) = (std::fs::read(&artifact), std::fs::read_to_string(&words))
        else {
            eprintln!(
                "skip: {} or {} is missing",
                artifact.display(),
                words.display()
            );
            return;
        };
        let spelling = crate::LtSpelling::from_bytes(&bytes).unwrap();
        let data = crate::artifact::from_bytes(&bytes).unwrap();
        let file = |p: &str| data.file(p).unwrap();
        let h = Hunspell::new(file(crate::german::AFF), file(crate::german::DIC)).unwrap();
        MOST_WORK.with(|m| m.set(Work::default()));
        let mut n = 0;
        for line in lines.lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            let word = row["w"].as_str().unwrap();
            let _ = spelling.is_misspelled(word);
            let _ = h.spell(word);
            n += 1;
        }
        let most = MOST_WORK.with(std::cell::Cell::get);
        eprintln!(
            "de compound budget: {n} words, most split positions {}, most spell_internal calls {}",
            most.steps, most.calls
        );
        assert!(
            most.steps <= MAX_STEPS_SEEN,
            "{} > {MAX_STEPS_SEEN}",
            most.steps
        );
    }

    /// Parts that overlap (`ein`, `bau`, `einbau`) give a word of k repeats 2^k splits; with
    /// no end part the search tries them all, as Hunspell would until `TIMELIMIT`.
    const OVERLAP_AFF: &str = "SET UTF-8\nCOMPOUNDBEGIN x\nCOMPOUNDMIDDLE y\nCOMPOUNDEND z\n\
        COMPOUNDMIN 2\nBREAK 2\nBREAK -\nBREAK .\n";
    const OVERLAP_DIC: &str = "4\nein/xy\nbau/xy\neinbau/xy\nhaus/xyz\n";

    #[test]
    fn compound_search_stops_at_the_budget() {
        let h = Hunspell::new(OVERLAP_AFF.as_bytes(), OVERLAP_DIC.as_bytes()).unwrap();
        // Well within the budget, the search still finds a compound.
        let (ok, spent) = h.spell_budgeted(&format!("{}haus", "einbau".repeat(3)), COMPOUND_STEPS);
        assert!(ok);
        assert!(spent.steps < COMPOUND_STEPS);
        // 296 bytes, just under `MAXWORDUTF8LEN`: about 2^49 splits, cut off by the budget.
        let word = format!("{}xq", "einbau".repeat(49));
        let start = std::time::Instant::now();
        let (ok, spent) = h.spell_budgeted(&word, COMPOUND_STEPS);
        eprintln!(
            "{} bytes: {:?}, {} steps",
            word.len(),
            start.elapsed(),
            spent.steps
        );
        assert!(!ok);
        assert_eq!(spent.steps, COMPOUND_STEPS);
        assert_eq!(spent.calls, 1);
    }

    /// `check_breaks` checks the parts around each `BREAK` with `spell` again, so a costly part
    /// is searched once per split it ends up in; the budget is shared by all of them.
    #[test]
    fn break_parts_share_the_budget() {
        let h = Hunspell::new(OVERLAP_AFF.as_bytes(), OVERLAP_DIC.as_bytes()).unwrap();
        let word = format!("{}{}xq", "haus-".repeat(8), "einbau".repeat(19));
        let start = std::time::Instant::now();
        let (ok, spent) = h.spell_budgeted(&word, COMPOUND_STEPS);
        eprintln!(
            "{} bytes: {:?}, {} steps over {} spell_internal calls",
            word.len(),
            start.elapsed(),
            spent.steps,
            spent.calls
        );
        assert!(!ok);
        assert!(spent.calls > 1);
        assert_eq!(spent.steps, COMPOUND_STEPS);
        assert!(h.spell(&"haus-".repeat(8)[..39]));
    }

    /// The port against the native library LanguageTool 6.8 bundles, word by word:
    /// `target/spell-probe/de/words.hunspell.jsonl` holds the bare dictionary's `spell` verdicts
    /// that `tools/spell-probe/SpellProbe.java` writes (`just spell-probe de`), checked against
    /// `resources/de/spell.rkyv`.
    #[test]
    fn de_agrees_with_native_hunspell() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let artifact = root.join("resources/de/spell.rkyv");
        let verdicts = root.join("target/spell-probe/de/words.hunspell.jsonl");
        let (Ok(bytes), Ok(lines)) = (std::fs::read(&artifact), std::fs::read_to_string(&verdicts))
        else {
            eprintln!(
                "skip: {} or {} is missing",
                artifact.display(),
                verdicts.display()
            );
            return;
        };
        let data = crate::artifact::from_bytes(&bytes).unwrap();
        let file = |p: &str| data.file(p).unwrap();
        let h = Hunspell::new(file(crate::german::AFF), file(crate::german::DIC)).unwrap();
        let mut total = 0;
        let mut differ = Vec::new();
        for line in lines.lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            let word = row["w"].as_str().unwrap();
            let native = row["ok"].as_bool().unwrap();
            total += 1;
            if h.spell(word) != native {
                differ.push(format!("{word:?} native={native}"));
            }
        }
        eprintln!("de native Hunspell: {} of {total} differ", differ.len());
        for d in &differ {
            eprintln!("  {d}");
        }
        assert_eq!(differ, [] as [String; 0]);
    }

    #[test]
    fn compounds_and_breaks() {
        let h = hun();
        // COMPOUNDBEGIN `x` + COMPOUNDEND `z`.
        assert!(h.spell("Haustür"));
        // `Boots` is a suffixed form, and suffixes need COMPOUNDPERMITFLAG at a compound's
        // start (`affixmgr.cxx:2740-2744`).
        assert!(!h.spell("Bootstür"));
        assert!(h.spell("Boottür"));
        // BREAK at `-` and `.` checks both sides (`hunspell.cxx:712-767`).
        assert!(h.spell("Haus-Tür"));
        assert!(h.spell("Haus.Tür"));
        assert!(!h.spell("Haus-Tühr"));
    }
}
