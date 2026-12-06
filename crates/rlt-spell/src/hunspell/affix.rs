//! Affix and compound checks: `AffixMgr::prefix_check`, `suffix_check`, their two-suffix
//! variants, `affix_check` and `compound_check` (`affixmgr.cxx`), with `PfxEntry`/`SfxEntry`
//! `checkword` and `test_condition` (`affentry.cxx`), all Hunspell 1.7.1.
//!
//! `compound_check` is ported for the compounding directives `de_DE.aff` uses (`COMPOUNDBEGIN`,
//! `COMPOUNDMIDDLE`, `COMPOUNDEND`, `COMPOUNDPERMITFLAG`, `ONLYINCOMPOUND`, `COMPOUNDMIN`); the
//! affix parser rejects the others (`COMPOUNDFLAG`, `COMPOUNDRULE`, `CHECKCOMPOUND*`,
//! `COMPOUNDROOT`, `FORCEUCASE`, `COMPOUNDWORDMAX`, `SIMPLIFIEDTRIPLE`, `COMPOUNDMORESUFFIXES`,
//! `COMPOUNDFORBIDFLAG`), so their branches are left out. Hunspell also gives up on a compound
//! after `TIMELIMIT` of CPU time (`affixmgr.cxx:1603-1611`, tested at 1636-1637); the port gives
//! up after a fixed number of split positions instead (`COMPOUND_STEPS` in the parent module).

use super::aff::{AffEntry, is_rev_subset, is_subset};
use super::dic::Entry;
use super::{Flag, Hunspell, ONLYUPCASE, Work};

/// `in_compound` values (`affixmgr.hxx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InCpd {
    Not,
    Begin,
    End,
}

/// The affix manager's mutable fields `pfx` and `sfx`, which `compound_check` reads after a check
/// ("BUG: pfx not stateless" in Hunspell's comments), and the `spell` call's budget for
/// `compound_check`, which stands in for Hunspell's `timelimit` (see `COMPOUND_STEPS`).
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct St {
    pub pfx: Option<usize>,
    pub sfx: Option<usize>,
    pub work: Work,
}

/// `TESTAFF` on a sorted flag list.
fn testaff(flags: &[Flag], flag: Flag) -> bool {
    flags.binary_search(&flag).is_ok()
}

/// `PfxEntry::test_condition` (`affentry.cxx:125-206`), byte by byte.
fn pfx_condition(e: &AffEntry, s: &[u8]) -> bool {
    if e.numconds == 0 {
        return true;
    }
    let c = &e.cond;
    let next = |p: usize| (p + 1 < c.len()).then_some(p + 1);
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut st = 0usize;
    let mut pos: Option<usize> = None;
    let mut neg = false;
    let mut ingroup = false;
    let mut p = Some(0usize);
    while let Some(pi) = p {
        match c[pi] {
            b'[' => {
                neg = false;
                ingroup = false;
                p = next(pi);
                pos = Some(st);
            }
            b'^' => {
                p = next(pi);
                neg = true;
            }
            b']' => {
                if neg == ingroup {
                    return false;
                }
                pos = None;
                p = next(pi);
                if !ingroup && st < s.len() {
                    st += 1;
                    while st < s.len() && s[st] & 0xc0 == 0x80 {
                        st += 1;
                    }
                }
                if st == s.len() && p.is_some() {
                    return false;
                }
            }
            b'.' if pos.is_none() => {
                p = next(pi);
                st += 1;
                while st < s.len() && s[st] & 0xc0 == 0x80 {
                    st += 1;
                }
                if st == s.len() && p.is_some() {
                    return false;
                }
            }
            ch => {
                if st < s.len() && s[st] == ch {
                    st += 1;
                    p = next(pi);
                    if at(st - 1) & 0x80 != 0 {
                        while let Some(q) = p {
                            if c[q] & 0xc0 != 0x80 {
                                break;
                            }
                            if c[q] != at(st) {
                                let Some(back) = pos else { return false };
                                st = back;
                                break;
                            }
                            p = next(q);
                            st += 1;
                        }
                        if pos.is_some_and(|ps| st != ps) {
                            ingroup = true;
                            p = skip_to_bracket(c, p);
                        }
                    } else if pos.is_some() {
                        ingroup = true;
                        p = skip_to_bracket(c, p);
                    }
                } else if pos.is_some() {
                    p = next(pi);
                } else {
                    return false;
                }
            }
        }
    }
    true
}

/// `while (p && *p != ']' && ((p = nextchar(p)) != NULL)) {}`.
fn skip_to_bracket(c: &[u8], mut p: Option<usize>) -> Option<usize> {
    while let Some(q) = p {
        if c[q] == b']' {
            break;
        }
        p = (q + 1 < c.len()).then_some(q + 1);
    }
    p
}

/// `SfxEntry::test_condition` (`affentry.cxx:488-608`): the reversed condition against the word
/// read backwards from its end. `st` is a signed index into `w` (it may step to -1).
#[allow(
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "a line-by-line port, keeping the C++ names"
)]
fn sfx_condition(e: &AffEntry, w: &[u8]) -> bool {
    if e.numconds == 0 {
        return true;
    }
    let c = &e.cond;
    let next = |p: usize| (p + 1 < c.len()).then_some(p + 1);
    let byte = |i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| w.get(i).copied())
            .unwrap_or(0)
    };
    let mut st: isize = isize::try_from(w.len()).unwrap_or(isize::MAX) - 1;
    let mut pos: Option<isize> = None;
    let mut neg = false;
    let mut ingroup = false;
    let mut i = 1usize;
    let mut p = Some(0usize);
    while let Some(pi) = p {
        match c[pi] {
            b'[' => {
                p = next(pi);
                pos = Some(st);
            }
            b'^' => {
                p = next(pi);
                neg = true;
            }
            b']' => {
                if !neg && !ingroup {
                    return false;
                }
                i += 1;
                if !ingroup {
                    while st >= 0 && byte(st) & 0xc0 == 0x80 {
                        st -= 1;
                    }
                    st -= 1;
                }
                pos = None;
                neg = false;
                ingroup = false;
                p = next(pi);
                if st < 0 && p.is_some() {
                    return false;
                }
            }
            b'.' if pos.is_none() => {
                p = next(pi);
                st -= 1;
                while st >= 0 && byte(st) & 0xc0 == 0x80 {
                    st -= 1;
                }
                if st < 0 {
                    return p.is_none();
                }
                if byte(st) & 0x80 != 0 {
                    st -= 1;
                    if st < 0 {
                        return p.is_none();
                    }
                }
            }
            ch => {
                if byte(st) == ch {
                    p = next(pi);
                    if byte(st) & 0x80 != 0 {
                        st -= 1;
                        while let Some(q) = p {
                            if st < 0 {
                                break;
                            }
                            if c[q] != byte(st) {
                                let Some(back) = pos else { return false };
                                st = back;
                                break;
                            }
                            if c[q] & 0xc0 != 0x80 {
                                break;
                            }
                            p = next(q);
                            st -= 1;
                        }
                        if pos.is_some_and(|ps| st != ps) {
                            if neg {
                                return false;
                            } else if i == e.numconds {
                                return true;
                            }
                            ingroup = true;
                            p = skip_to_bracket(c, p);
                            st -= 1;
                        }
                        if let Some(q) = p {
                            if c[q] != b']' {
                                p = next(q);
                            }
                        }
                    } else if pos.is_some() {
                        if neg {
                            return false;
                        } else if i == e.numconds {
                            return true;
                        }
                        ingroup = true;
                        p = skip_to_bracket(c, p);
                        st -= 1;
                    }
                    if pos.is_none() {
                        i += 1;
                        st -= 1;
                    }
                    if st < 0 && p.is_some_and(|q| c[q] != b']') {
                        return false;
                    }
                } else if pos.is_some() {
                    p = next(pi);
                } else {
                    return false;
                }
            }
        }
    }
    true
}

impl Hunspell {
    fn pfx(&self, i: usize) -> &AffEntry {
        &self.aff.prefixes.entries[i]
    }

    fn sfx(&self, i: usize) -> &AffEntry {
        &self.aff.suffixes.entries[i]
    }

    /// Whether some homonym from `he` on passes `ok` (the `do { … } while (he)` loops).
    fn homonyms(&self, mut he: Option<Entry>, ok: impl Fn(&[Flag]) -> bool) -> Option<Entry> {
        while let Some(e) = he {
            if ok(self.dic.flags(e)) {
                return Some(e);
            }
            he = self.dic.homonym(e);
        }
        None
    }

    /// `PfxEntry::checkword` (`affentry.cxx:209-266`); `word` is the part being checked.
    fn pfx_checkword(
        &self,
        ei: usize,
        word: &[u8],
        in_cpd: InCpd,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        let e = self.pfx(ei);
        if word.len() <= e.appnd.len() {
            return None;
        }
        let mut tmp = e.strip.clone();
        tmp.extend_from_slice(&word[e.appnd.len()..]);
        if !pfx_condition(e, &tmp) {
            return None;
        }
        let need_affix = self.aff.need_affix;
        let found = self.homonyms(self.dic.lookup(&tmp), |f| {
            testaff(f, e.flag)
                && !testaff(&e.cont, need_affix)
                && (needflag == 0 || testaff(f, needflag) || testaff(&e.cont, needflag))
        });
        if found.is_some() {
            return found;
        }
        if e.xproduct {
            return self.suffix_check(&tmp, true, Some(ei), 0, needflag, in_cpd, st);
        }
        None
    }

    /// `PfxEntry::check_twosfx` (`affentry.cxx:269-313`).
    fn pfx_check_twosfx(
        &self,
        ei: usize,
        word: &[u8],
        in_cpd: InCpd,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        let e = self.pfx(ei);
        if word.len() <= e.appnd.len() || word.len() - e.appnd.len() + e.strip.len() < e.numconds {
            return None;
        }
        let mut tmp = e.strip.clone();
        tmp.extend_from_slice(&word[e.appnd.len()..]);
        if !pfx_condition(e, &tmp) {
            return None;
        }
        if e.xproduct && in_cpd != InCpd::Begin {
            return self.suffix_check_twosfx(&tmp, true, Some(ei), needflag, st);
        }
        None
    }

    /// `SfxEntry::checkword` (`affentry.cxx:611-689`).
    #[allow(clippy::too_many_arguments, reason = "the C++ signature")]
    fn sfx_checkword(
        &self,
        ei: usize,
        word: &[u8],
        xproduct_opt: bool,
        ppfx: Option<usize>,
        cclass: Flag,
        needflag: Flag,
        badflag: Flag,
    ) -> Option<Entry> {
        let e = self.sfx(ei);
        if xproduct_opt && !e.xproduct {
            return None;
        }
        if word.len() <= e.appnd.len() {
            return None;
        }
        let tmpl = word.len() - e.appnd.len();
        if tmpl + e.strip.len() < e.numconds {
            return None;
        }
        let mut tmp = word[..tmpl].to_vec();
        tmp.extend_from_slice(&e.strip);
        if !sfx_condition(e, &tmp) {
            return None;
        }
        let ep = ppfx.map(|p| self.pfx(p));
        self.homonyms(self.dic.lookup(&tmp), |f| {
            (testaff(f, e.flag) || ep.is_some_and(|p| testaff(&p.cont, e.flag)))
                && (!xproduct_opt
                    || ep.is_some_and(|p| testaff(f, p.flag))
                    || ep.is_some_and(|p| testaff(&e.cont, p.flag)))
                && (cclass == 0 || testaff(&e.cont, cclass))
                && (badflag == 0 || !testaff(f, badflag))
                && (needflag == 0 || testaff(f, needflag) || testaff(&e.cont, needflag))
        })
    }

    /// `SfxEntry::check_twosfx` (`affentry.cxx:692-752`).
    fn sfx_check_twosfx(
        &self,
        ei: usize,
        word: &[u8],
        xproduct_opt: bool,
        ppfx: Option<usize>,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        let e = self.sfx(ei);
        if xproduct_opt && !e.xproduct {
            return None;
        }
        if word.len() <= e.appnd.len() {
            return None;
        }
        let tmpl = word.len() - e.appnd.len();
        if tmpl + e.strip.len() < e.numconds {
            return None;
        }
        let mut tmp = word[..tmpl].to_vec();
        tmp.extend_from_slice(&e.strip);
        if !sfx_condition(e, &tmp) {
            return None;
        }
        match ppfx {
            Some(p) if !testaff(&e.cont, self.pfx(p).flag) => {
                self.suffix_check(&tmp, xproduct_opt, ppfx, e.flag, needflag, InCpd::Not, st)
            }
            _ => self.suffix_check(&tmp, false, None, e.flag, needflag, InCpd::Not, st),
        }
    }

    /// `AffixMgr::prefix_check` (`affixmgr.cxx:1077-1139`).
    pub(super) fn prefix_check(
        &self,
        word: &[u8],
        in_cpd: InCpd,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        st.pfx = None;
        let a = &self.aff;
        let allowed = |e: &AffEntry| {
            (in_cpd != InCpd::Not || !testaff(&e.cont, a.only_in_compound))
                && (in_cpd != InCpd::End || testaff(&e.cont, a.compound_permit))
        };
        for &i in &a.prefixes.start0 {
            if allowed(self.pfx(i)) {
                if let Some(rv) = self.pfx_checkword(i, word, in_cpd, needflag, st) {
                    st.pfx = Some(i);
                    return Some(rv);
                }
            }
        }
        let mut p = word.first().and_then(|&b| a.prefixes.start[usize::from(b)]);
        while let Some(i) = p {
            if is_subset(&self.pfx(i).key, word) {
                if allowed(self.pfx(i)) {
                    if let Some(rv) = self.pfx_checkword(i, word, in_cpd, needflag, st) {
                        st.pfx = Some(i);
                        return Some(rv);
                    }
                }
                p = a.prefixes.next_eq[i];
            } else {
                p = a.prefixes.next_ne[i];
            }
        }
        None
    }

    /// `AffixMgr::prefix_check_twosfx` (`affixmgr.cxx:1142-1180`).
    pub(super) fn prefix_check_twosfx(
        &self,
        word: &[u8],
        in_cpd: InCpd,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        st.pfx = None;
        let a = &self.aff;
        for &i in &a.prefixes.start0 {
            if let Some(rv) = self.pfx_check_twosfx(i, word, in_cpd, needflag, st) {
                return Some(rv);
            }
        }
        let mut p = word.first().and_then(|&b| a.prefixes.start[usize::from(b)]);
        while let Some(i) = p {
            if is_subset(&self.pfx(i).key, word) {
                if let Some(rv) = self.pfx_check_twosfx(i, word, in_cpd, needflag, st) {
                    st.pfx = Some(i);
                    return Some(rv);
                }
                p = a.prefixes.next_eq[i];
            } else {
                p = a.prefixes.next_ne[i];
            }
        }
        None
    }

    /// The flag conditions `suffix_check` puts on an entry before trying it (both loops).
    fn sfx_allowed(&self, se: &AffEntry, ppfx: Option<usize>, cclass: Flag, in_cpd: InCpd) -> bool {
        let a = &self.aff;
        let ep_cont: &[Flag] = ppfx.map_or(&[], |p| &self.pfx(p).cont);
        let ep_circ = ppfx.is_some() && testaff(ep_cont, a.circumfix);
        let se_circ = testaff(&se.cont, a.circumfix);
        (in_cpd != InCpd::Begin || (a.compound_permit != 0 && testaff(&se.cont, a.compound_permit)))
            && (a.circumfix == 0 || (!ep_circ && !se_circ) || (ep_circ && se_circ))
            && (in_cpd != InCpd::Not || !testaff(&se.cont, a.only_in_compound))
            && (cclass != 0
                || !testaff(&se.cont, a.need_affix)
                || (ppfx.is_some() && !testaff(ep_cont, a.need_affix)))
    }

    /// `AffixMgr::suffix_check` (`affixmgr.cxx:2724-2842`).
    #[allow(clippy::too_many_arguments, reason = "the C++ signature")]
    pub(super) fn suffix_check(
        &self,
        word: &[u8],
        xproduct_opt: bool,
        ppfx: Option<usize>,
        cclass: Flag,
        needflag: Flag,
        in_cpd: InCpd,
        st: &mut St,
    ) -> Option<Entry> {
        let a = &self.aff;
        let badflag = if in_cpd == InCpd::Not {
            a.only_in_compound
        } else {
            0
        };
        for &i in &a.suffixes.start0 {
            let se = self.sfx(i);
            if (cclass == 0 || !se.cont.is_empty()) && self.sfx_allowed(se, ppfx, cclass, in_cpd) {
                if let Some(rv) =
                    self.sfx_checkword(i, word, xproduct_opt, ppfx, cclass, needflag, badflag)
                {
                    st.sfx = Some(i);
                    return Some(rv);
                }
            }
        }
        let &last = word.last()?;
        let mut p = a.suffixes.start[usize::from(last)];
        while let Some(i) = p {
            let se = self.sfx(i);
            if is_rev_subset(&se.key, word) {
                if self.sfx_allowed(se, ppfx, cclass, in_cpd)
                    && (in_cpd != InCpd::End
                        || ppfx.is_some()
                        || !testaff(&se.cont, a.only_in_compound))
                {
                    if let Some(rv) =
                        self.sfx_checkword(i, word, xproduct_opt, ppfx, cclass, needflag, badflag)
                    {
                        st.sfx = Some(i);
                        return Some(rv);
                    }
                }
                p = a.suffixes.next_eq[i];
            } else {
                p = a.suffixes.next_ne[i];
            }
        }
        None
    }

    /// `AffixMgr::suffix_check_twosfx` (`affixmgr.cxx:2845-2887`).
    pub(super) fn suffix_check_twosfx(
        &self,
        word: &[u8],
        xproduct_opt: bool,
        ppfx: Option<usize>,
        needflag: Flag,
        st: &mut St,
    ) -> Option<Entry> {
        let a = &self.aff;
        for &i in &a.suffixes.start0 {
            if a.contclasses[usize::from(self.sfx(i).flag)] {
                if let Some(rv) = self.sfx_check_twosfx(i, word, xproduct_opt, ppfx, needflag, st) {
                    return Some(rv);
                }
            }
        }
        let &last = word.last()?;
        let mut p = a.suffixes.start[usize::from(last)];
        while let Some(i) = p {
            if is_rev_subset(&self.sfx(i).key, word) {
                if a.contclasses[usize::from(self.sfx(i).flag)] {
                    if let Some(rv) =
                        self.sfx_check_twosfx(i, word, xproduct_opt, ppfx, needflag, st)
                    {
                        return Some(rv);
                    }
                }
                p = a.suffixes.next_eq[i];
            } else {
                p = a.suffixes.next_ne[i];
            }
        }
        None
    }

    /// `AffixMgr::affix_check` (`affixmgr.cxx:3113-3142`).
    pub(super) fn affix_check(
        &self,
        word: &[u8],
        needflag: Flag,
        in_cpd: InCpd,
        st: &mut St,
    ) -> Option<Entry> {
        if let Some(rv) = self.prefix_check(word, in_cpd, needflag, st) {
            return Some(rv);
        }
        let rv = self.suffix_check(word, false, None, 0, needflag, in_cpd, st);
        if !self.aff.have_cont_class {
            return rv;
        }
        st.sfx = None;
        st.pfx = None;
        if rv.is_some() {
            return rv;
        }
        if let Some(rv) = self.suffix_check_twosfx(word, false, None, needflag, st) {
            return Some(rv);
        }
        self.prefix_check_twosfx(word, InCpd::Not, needflag, st)
    }

    /// Whether the entry the last check found came through an affix whose continuation classes
    /// hold `flag` (`pfx->getCont()` / `sfx->getCont()` tests in `compound_check`).
    fn affix_cont_has(&self, st: St, flag: Flag) -> bool {
        st.pfx.is_some_and(|p| testaff(&self.pfx(p).cont, flag))
            || st.sfx.is_some_and(|s| testaff(&self.sfx(s).cont, flag))
    }

    /// `FORBIDDENWORD` or `ONLYUPCASE` on a compound part. (`is_sug` is never set on the paths
    /// LanguageTool takes: only `SuggestMgr::checkword` with `cpdsuggest >= 1` sets it.)
    fn bad_part(&self, e: Entry) -> bool {
        self.dic.test(e, self.aff.forbidden) || self.dic.test(e, ONLYUPCASE)
    }

    /// `AffixMgr::candidate_check` (`affixmgr.cxx:1504-1517`).
    fn candidate_check(&self, word: &[u8], st: &mut St) -> bool {
        self.dic.lookup(word).is_some() || self.affix_check(word, 0, InCpd::Not, st).is_some()
    }

    /// `AffixMgr::cpdwordpair_check` (`affixmgr.cxx:1297-1312`): the compound is two words of
    /// the dictionary written with a space.
    fn cpdwordpair_check(&self, word: &[u8], st: &mut St) -> bool {
        if word.len() <= 2 {
            return false;
        }
        (1..word.len())
            .filter(|&i| word[i] & 0xc0 != 0x80)
            .any(|i| {
                let mut c = word[..i].to_vec();
                c.push(b' ');
                c.extend_from_slice(&word[i..]);
                self.candidate_check(&c, st)
            })
    }

    /// `AffixMgr::compound_check` (`affixmgr.cxx:1567-2175`) for `de_DE.aff`'s directives, with
    /// no `words` buffer, `hu_mov_rule` and `is_sug` 0 and `maxwordnum` 100. The rest of the
    /// word may be a compound itself (`SPELL_COMPOUND_2`, which limits a compound to two parts, is
    /// new in 1.7.2).
    ///
    /// Hunspell works on a copy `st` of the word and writes a NUL at a split position while it
    /// checks the part before it, putting the byte back afterwards; `s` is that copy.
    pub(super) fn compound_check(&self, word: &[u8], wordnum: i16, st: &mut St) -> Option<Entry> {
        let (cmin, cmax) = setcminmax(word, self.aff.cpdmin);
        let mut s = word.to_vec();
        let mut i = cmin;
        while i < cmax {
            while s.get(i).is_some_and(|&b| b & 0xc0 == 0x80) {
                i += 1;
            }
            if i >= cmax {
                return None;
            }
            // `if (timelimit == 0) return 0;` (`affixmgr.cxx:1636-1637`), with a count of
            // iterations in place of the clock.
            if st.work.steps_left == 0 {
                return None;
            }
            st.work.steps_left -= 1;
            st.work.steps = st.work.steps.saturating_add(1);
            let ch = s[i];
            if let Step::Done(found) = self.compound_at(word, &mut s, i, wordnum, st) {
                return found;
            }
            s[i] = ch;
            i += 1;
        }
        None
    }

    /// The first part of `compound_check` at split position `i` (`affixmgr.cxx:1619-1856`).
    fn compound_at(&self, word: &[u8], s: &mut [u8], i: usize, wordnum: i16, st: &mut St) -> Step {
        let a = &self.aff;
        let (begin, middle, end) = (a.compound_begin, a.compound_middle, a.compound_end);
        let ch = s[i];
        s[i] = 0;
        st.sfx = None;
        st.pfx = None;
        let first = &s[..i];
        let mut rv = self.homonyms(self.dic.lookup(first), |f| {
            !((a.need_affix != 0 && testaff(f, a.need_affix))
                || !((begin != 0 && wordnum == 0 && testaff(f, begin))
                    || (middle != 0 && wordnum != 0 && testaff(f, middle))))
        });
        let mut checked_prefix = false;
        if let Some(e) = rv {
            if self.dic.test(e, a.forbidden)
                || self.dic.test(e, a.need_affix)
                || self.dic.test(e, ONLYUPCASE)
            {
                return Step::Next;
            }
        } else {
            let flag = if wordnum == 0 { begin } else { middle };
            if flag != 0 {
                rv = self
                    .suffix_check(first, false, None, 0, flag, InCpd::Begin, st)
                    .or_else(|| self.prefix_check(first, InCpd::Begin, flag, st));
                checked_prefix = rv.is_some();
            }
        }
        if rv.is_some() && !checked_prefix && end != 0 && self.affix_cont_has(*st, end) {
            rv = None;
        }
        if rv.is_some()
            && !checked_prefix
            && wordnum == 0
            && middle != 0
            && self.affix_cont_has(*st, middle)
        {
            rv = None;
        }
        let Some(rv_first) = rv else {
            return Step::Next;
        };
        if self.bad_part(rv_first) {
            return Step::Done(None);
        }
        let first_ok = checked_prefix
            || (wordnum == 0 && begin != 0 && self.dic.test(rv_first, begin))
            || (wordnum > 0 && middle != 0 && self.dic.test(rv_first, middle));
        if !first_ok {
            return Step::Next;
        }
        s[i] = ch;
        self.compound_rest(word, s, i, rv_first, wordnum, st)
    }

    /// The "NEXT WORD(S)" part of `compound_check` (`affixmgr.cxx:1859-2137`).
    #[allow(clippy::too_many_arguments, reason = "compound_check's state")]
    fn compound_rest(
        &self,
        word: &[u8],
        s: &mut [u8],
        i: usize,
        rv_first: Entry,
        wordnum: i16,
        st: &mut St,
    ) -> Step {
        let a = &self.aff;
        let end = a.compound_end;
        // The second part as a dictionary word.
        let rv = self.homonyms(self.dic.lookup(&s[i..]), |f| {
            !((a.need_affix != 0 && testaff(f, a.need_affix)) || !(end != 0 && testaff(f, end)))
        });
        if let Some(e) = rv {
            if self.bad_part(e) {
                return Step::Done(None);
            }
            if end != 0 && self.dic.test(e, end) {
                return Step::Done((!self.cpdwordpair_check(word, st)).then_some(rv_first));
            }
        }
        // The second part with affixes.
        st.sfx = None;
        let mut rv = None;
        if end != 0 {
            st.sfx = None;
            st.pfx = None;
            if i < word.len() {
                rv = self.affix_check(&word[i..], end, InCpd::End, st);
            }
        }
        if let Some(e) = rv {
            if self.bad_part(e) {
                return Step::Done(None);
            }
            return Step::Done((!self.cpdwordpair_check(word, st)).then_some(rv_first));
        }
        // The rest as a compound of its own.
        let rv = if wordnum + 2 < MAXWORDNUM {
            let rest = s[i..].to_vec();
            self.compound_check(&rest, wordnum + 1, st)
        } else {
            None
        };
        let Some(rv) = rv else {
            return Step::Next;
        };
        if self.cpdwordpair_check(word, st) {
            return Step::Done(None);
        }
        // `forbiddenword` is never 0, so this check always runs.
        let part = self.dic.entry_word(rv);
        if i < word.len() && word[i..].starts_with(part) {
            // Hunspell writes a NUL at `r_at` (`affixmgr.cxx:2113-2114`), which can be the string's
            // own terminator, so the two checks below see `st` cut there. The slice does that
            // here: `cpdwordpair_check` copies up to the NUL (line 1299) and `strncmp` reads only
            // the first `r_at` bytes, none of which is a NUL (`compound_at` put `s[i]` back).
            let r_at = i + part.len();
            if self.cpdwordpair_check(&s[..r_at], st) {
                // `continue` in the striple loop, which ends it (`affixmgr.cxx:2116-2120`).
                return Step::Next;
            }
            let rv2 = self
                .dic
                .lookup(word)
                .or_else(|| self.affix_check(word, 0, InCpd::Not, st));
            if rv2.is_some_and(|e| {
                self.dic.test(e, a.forbidden)
                    && strncmp_eq(self.dic.entry_word(e), &s[..r_at], r_at)
            }) {
                return Step::Done(None);
            }
        }
        Step::Done(Some(rv_first))
    }
}

/// What one split position of `compound_check` decided.
enum Step {
    /// `compound_check` returns this.
    Done(Option<Entry>),
    /// Go on with the next split position.
    Next,
}

/// `maxwordnum` as `HunspellImpl::checkword` passes it.
const MAXWORDNUM: i16 = 100;

/// `strncmp(a, b, n) == 0` for a NUL-free `a` and a `b` that may hold NULs, both read as
/// NUL-terminated.
fn strncmp_eq(a: &[u8], b: &[u8], n: usize) -> bool {
    for k in 0..n {
        let x = a.get(k).copied().unwrap_or(0);
        if x != b.get(k).copied().unwrap_or(0) {
            return false;
        }
        if x == 0 {
            return true;
        }
    }
    true
}

/// `AffixMgr::setcminmax` for UTF-8 (`affixmgr.cxx:1548-1563`): the first split position after
/// `cpdmin` characters, and the start of the last `cpdmin - 1` characters.
fn setcminmax(word: &[u8], cpdmin: usize) -> (usize, usize) {
    let len = word.len();
    let mut cmin = 0;
    let mut n = 0;
    while n < cpdmin && cmin < len {
        cmin += 1;
        while cmin < len && word[cmin] & 0xc0 == 0x80 {
            cmin += 1;
        }
        n += 1;
    }
    let mut cmax = isize::try_from(len).unwrap_or(isize::MAX);
    let mut n = 0;
    while n + 1 < cpdmin && cmax >= 0 {
        cmax -= 1;
        while cmax >= 0
            && usize::try_from(cmax)
                .ok()
                .and_then(|c| word.get(c))
                .is_some_and(|&b| b & 0xc0 == 0x80)
        {
            cmax -= 1;
        }
        n += 1;
    }
    (cmin, usize::try_from(cmax).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(cond: &[u8], prefix: bool) -> AffEntry {
        let mut c = cond.to_vec();
        if !prefix {
            c.reverse();
            // No brackets in these conditions, so reverse_condition changes nothing.
        }
        AffEntry {
            strip: Vec::new(),
            appnd: Vec::new(),
            key: Vec::new(),
            numconds: cond.iter().filter(|&&b| b & 0xc0 != 0x80).count(),
            cond: c,
            flag: 1,
            xproduct: false,
            cont: Vec::new(),
        }
    }

    #[test]
    fn prefix_conditions_match_the_word_start() {
        assert!(pfx_condition(&entry(b"ab", true), b"abc"));
        assert!(!pfx_condition(&entry(b"ab", true), b"acb"));
        assert!(pfx_condition(&entry(b"[ab]c", true), b"bcd"));
        assert!(!pfx_condition(&entry(b"[^ab]c", true), b"bcd"));
        assert!(pfx_condition(
            &entry("ä.".as_bytes(), true),
            "äx".as_bytes()
        ));
    }

    #[test]
    fn suffix_conditions_match_the_word_end() {
        assert!(sfx_condition(&entry(b"e", false), b"Hase"));
        assert!(!sfx_condition(&entry(b"e", false), b"Haus"));
        assert!(sfx_condition(
            &entry("ß".as_bytes(), false),
            "Fuß".as_bytes()
        ));
        let mut grp = entry(b"[^e]", false);
        grp.cond = b"[^e]".to_vec();
        grp.numconds = 1;
        assert!(sfx_condition(&grp, b"Haus"));
        assert!(!sfx_condition(&grp, b"Hase"));
    }

    #[test]
    fn compound_split_bounds_count_characters() {
        // cpdmin 2: the first part has at least two characters, the second at least two.
        assert_eq!(setcminmax(b"abcdef", 2), (2, 5));
        assert_eq!(setcminmax("äbcd".as_bytes(), 2), (3, 4));
    }
}
