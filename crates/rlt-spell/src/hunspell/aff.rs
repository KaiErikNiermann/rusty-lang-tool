//! The affix file: `AffixMgr::parse_file` and the affix lists it builds (`affixmgr.cxx`).
//!
//! Only the directives LanguageTool's `de_DE.aff` uses are read; any other directive is an error,
//! so a dictionary needing more of Hunspell fails to load instead of being checked wrongly.

use super::Flag;
use crate::SpellError;

/// `MAXCONDLEN` is irrelevant here: conditions are kept whole, and `nextchar` walks them in order.
#[derive(Debug, Clone)]
pub(super) struct AffEntry {
    /// The stripped string (`strip`).
    pub strip: Vec<u8>,
    /// The added string (`appnd`).
    pub appnd: Vec<u8>,
    /// The list key: `appnd` for a prefix, `appnd` reversed for a suffix (`rappnd`).
    pub key: Vec<u8>,
    /// The encoded condition (`c.conds`): for a suffix reversed byte-wise and bracket-swapped.
    pub cond: Vec<u8>,
    /// `numconds` (`condlen`).
    pub numconds: usize,
    /// The affix flag (`aflag`).
    pub flag: Flag,
    /// `opts & aeXPRODUCT`: the header said `Y`.
    pub xproduct: bool,
    /// The continuation classes, sorted (`contclass`).
    pub cont: Vec<Flag>,
}

/// One kind of affix (prefixes or suffixes) in the lists `AffixMgr` walks: `pStart[0]` (empty
/// keys, newest first) and per first key byte a list sorted by key with `nextEQ`/`nextNE` links.
#[derive(Debug, Default)]
pub(super) struct AffixList {
    pub entries: Vec<AffEntry>,
    /// `pStart[0]`/`sStart[0]` followed by `getNext()`.
    pub start0: Vec<usize>,
    /// `pStart[c]`/`sStart[c]`.
    pub start: Vec<Option<usize>>,
    pub next_eq: Vec<Option<usize>>,
    pub next_ne: Vec<Option<usize>>,
}

/// `AffixMgr::isSubset`: `s1` is a prefix of `s2`, `.` in `s1` matching any byte.
pub(super) fn is_subset(s1: &[u8], s2: &[u8]) -> bool {
    let mut i = 0;
    while i < s1.len() && i < s2.len() && (s1[i] == s2[i] || s1[i] == b'.') {
        i += 1;
    }
    i == s1.len()
}

/// `AffixMgr::isRevSubset`: `s1` read forwards matches `s2` read backwards from its end.
pub(super) fn is_rev_subset(s1: &[u8], s2: &[u8]) -> bool {
    let mut i = 0;
    while i < s2.len() && i < s1.len() && (s1[i] == s2[s2.len() - 1 - i] || s1[i] == b'.') {
        i += 1;
    }
    i == s1.len()
}

impl AffixList {
    /// `build_pfxtree`/`build_sfxtree`, `process_*_tree_to_list` and `process_*_order`
    /// (`affixmgr.cxx:757-1013`).
    fn build(entries: Vec<AffEntry>) -> Self {
        let n = entries.len();
        let mut list = Self {
            start0: Vec::new(),
            start: vec![None; 256],
            next_eq: vec![None; n],
            next_ne: vec![None; n],
            entries,
        };
        // Empty keys are pushed to the head of `pStart[0]`.
        list.start0 = (0..n)
            .rev()
            .filter(|&i| list.entries[i].key.is_empty())
            .collect();
        for first in 1..=255u8 {
            // The tree puts a key `<=` an earlier one to its left, and the in-order walk turns it
            // into a list sorted by key with later-inserted equal keys first.
            let mut members: Vec<usize> = (0..n)
                .filter(|&i| list.entries[i].key.first() == Some(&first))
                .collect();
            members.sort_by(|&a, &b| {
                list.entries[a]
                    .key
                    .cmp(&list.entries[b].key)
                    .then(b.cmp(&a))
            });
            list.start[usize::from(first)] = members.first().copied();
            list.order(&members);
        }
        list
    }

    /// `process_pfx_order` for one list.
    fn order(&mut self, members: &[usize]) {
        let key = |s: &Self, i: usize| s.entries[members[i]].key.clone();
        for a in 0..members.len() {
            let ka = key(self, a);
            let ne = (a + 1..members.len()).find(|&b| !is_subset(&ka, &key(self, b)));
            self.next_ne[members[a]] = ne.map(|b| members[b]);
            self.next_eq[members[a]] = (a + 1 < members.len() && is_subset(&ka, &key(self, a + 1)))
                .then(|| members[a + 1]);
        }
        for a in 0..members.len() {
            let ka = key(self, a);
            let last = (a + 1..members.len())
                .take_while(|&b| is_subset(&ka, &key(self, b)))
                .last();
            if let Some(m) = last {
                self.next_ne[members[m]] = None;
            }
        }
    }
}

/// The parsed affix file.
#[derive(Debug, Default)]
pub(super) struct Aff {
    pub prefixes: AffixList,
    pub suffixes: AffixList,
    /// `contclasses[flag]` for every flag that is some affix's continuation class.
    pub contclasses: Vec<bool>,
    /// `havecontclass`.
    pub have_cont_class: bool,
    pub checksharps: bool,
    pub compound_begin: Flag,
    pub compound_middle: Flag,
    pub compound_end: Flag,
    pub compound_permit: Flag,
    pub forbidden: Flag,
    pub only_in_compound: Flag,
    pub need_affix: Flag,
    pub keepcase: Flag,
    pub circumfix: Flag,
    /// `cpdmin`.
    pub cpdmin: usize,
    /// `wordbreak` (the `BREAK` table).
    pub breaks: Vec<Vec<u8>>,
}

/// `FORBIDDENWORD`'s default (`atypes.hxx`).
const DEFAULT_FORBIDDEN: Flag = 65510;

/// `mystrsep` over the whole line: the fields between spaces and tabs.
fn fields(line: &[u8]) -> Vec<&[u8]> {
    line.split(|&b| b == b' ' || b == b'\t')
        .filter(|f| !f.is_empty())
        .collect()
}

/// `FileMgr::getline` (`std::getline`) + `mychomp` (`csutil.cxx:313-321`): lines split at `\n`,
/// then a trailing `\r` removed, and one byte more when the byte before the last is a `\r`.
pub(super) fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out: Vec<&[u8]> = bytes.split(|&b| b == b'\n').collect();
    if bytes.ends_with(b"\n") {
        out.pop();
    }
    out.into_iter()
        .map(|l| {
            let k = l.len();
            let mut n = k;
            if k > 0 && l[k - 1] == b'\r' {
                n -= 1;
            }
            if k > 1 && l[k - 2] == b'\r' {
                n -= 1;
            }
            &l[..n]
        })
        .collect()
}

fn bad(what: &str) -> SpellError {
    SpellError::Dictionary(format!("affix file: {what}"))
}

/// `AffixMgr::condlen` for UTF-8.
fn condlen(s: &[u8]) -> usize {
    let mut l = 0;
    let mut group = false;
    for &c in s {
        if c == b'[' {
            group = true;
            l += 1;
        } else if c == b']' {
            group = false;
        } else if !group && (c & 0x80 == 0 || c & 0xc0 == 0x80) {
            l += 1;
        }
    }
    l
}

/// `AffixMgr::reverse_condition` (`affixmgr.cxx:4346-4380`), walking backwards; `*(k - 1)` is
/// the byte after `k`.
fn reverse_condition(piece: &mut [u8]) {
    let mut neg = false;
    for k in (0..piece.len()).rev() {
        match piece[k] {
            b'[' => {
                if neg {
                    piece[k + 1] = b'[';
                } else {
                    piece[k] = b']';
                }
            }
            b']' => {
                piece[k] = b'[';
                if neg {
                    piece[k + 1] = b'^';
                }
                neg = false;
            }
            b'^' => {
                if piece.get(k + 1) == Some(&b']') {
                    neg = true;
                } else if neg {
                    piece[k + 1] = piece[k];
                }
            }
            c => {
                if neg {
                    piece[k + 1] = c;
                }
            }
        }
    }
}

/// `redundant_condition` for UTF-8 (`affixmgr.cxx:4757-4849`): only an exact match counts.
fn redundant(prefix: bool, strip: &[u8], cond: &[u8]) -> bool {
    if prefix {
        strip.len() >= cond.len() && &strip[..cond.len()] == cond
    } else {
        strip.ends_with(cond)
    }
}

impl Aff {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, SpellError> {
        let mut aff = Self {
            contclasses: vec![false; 65536],
            forbidden: DEFAULT_FORBIDDEN,
            ..Self::default()
        };
        let mut cpdmin: Option<i64> = None;
        let mut saw_break = false;
        let mut pfx: Vec<AffEntry> = Vec::new();
        let mut sfx: Vec<AffEntry> = Vec::new();
        let all = lines(bytes);
        let mut it = all.into_iter();
        let mut first = true;
        while let Some(raw) = it.next() {
            let line = if first {
                first = false;
                raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(raw)
            } else {
                raw
            };
            let f = fields(line);
            let Some(&name) = f.first() else { continue };
            if name.starts_with(b"#") {
                continue;
            }
            let arg = || {
                f.get(1)
                    .copied()
                    .ok_or_else(|| bad("directive without argument"))
            };
            let flag = || arg().map(|a| Flag::from(a[0]));
            match name {
                b"SET" => {
                    if arg()? != b"UTF-8" {
                        return Err(bad("only SET UTF-8 is supported"));
                    }
                }
                // Directives that only shape suggestions (`TRY`, `NOSUGGEST`, `REP` without
                // `CHECKCOMPOUNDREP`) or tokenizing (`WORDCHARS`); `spell` never reads them.
                b"TRY" | b"WORDCHARS" | b"NOSUGGEST" => {}
                b"CHECKSHARPS" => aff.checksharps = true,
                b"COMPOUNDBEGIN" => aff.compound_begin = flag()?,
                b"COMPOUNDMIDDLE" => aff.compound_middle = flag()?,
                b"COMPOUNDEND" => aff.compound_end = flag()?,
                b"COMPOUNDPERMITFLAG" => aff.compound_permit = flag()?,
                b"FORBIDDENWORD" => aff.forbidden = flag()?,
                b"ONLYINCOMPOUND" => aff.only_in_compound = flag()?,
                b"NEEDAFFIX" => aff.need_affix = flag()?,
                b"KEEPCASE" => aff.keepcase = flag()?,
                b"CIRCUMFIX" => aff.circumfix = flag()?,
                b"COMPOUNDMIN" => cpdmin = Some(atoi(arg()?)),
                b"BREAK" => {
                    saw_break = true;
                    for _ in 0..atoi(arg()?) {
                        let l = it.next().ok_or_else(|| bad("BREAK table ends early"))?;
                        let lf = fields(l);
                        if lf.first() != Some(&b"BREAK".as_slice()) {
                            return Err(bad("BREAK table line"));
                        }
                        // `spell_internal` treats longer entries, and `^`/`$` anchors, in ways
                        // the port leaves out.
                        let entry = lf.get(1).copied().unwrap_or_default();
                        if entry.len() != 1 || entry == b"^" || entry == b"$" {
                            return Err(bad("only single-character BREAK entries are supported"));
                        }
                        aff.breaks.push(entry.to_vec());
                    }
                }
                b"REP" => {
                    for _ in 0..atoi(arg()?) {
                        it.next().ok_or_else(|| bad("REP table ends early"))?;
                    }
                }
                b"PFX" | b"SFX" => {
                    let prefix = name == b"PFX";
                    let entries = parse_affix(&f, &mut it, prefix, &mut aff)?;
                    if prefix {
                        pfx.extend(entries);
                    } else {
                        sfx.extend(entries);
                    }
                }
                other => {
                    return Err(bad(&format!(
                        "directive {:?} is not supported",
                        String::from_utf8_lossy(other)
                    )));
                }
            }
        }
        if !saw_break {
            // Hunspell then breaks at `-`, `^-` and `-$` (`affixmgr.cxx:743-749`), which the port
            // does not implement.
            return Err(bad("an affix file without a BREAK table is not supported"));
        }
        // `COMPOUNDMIN` below 1 means 1; unset means 3 (`parse_file`).
        aff.cpdmin = match cpdmin {
            None => 3,
            Some(n) => usize::try_from(n.max(1)).unwrap_or(1),
        };
        aff.prefixes = AffixList::build(pfx);
        aff.suffixes = AffixList::build(sfx);
        Ok(aff)
    }
}

/// C's `atoi`: an optional sign and leading digits, else 0.
pub(super) fn atoi(s: &[u8]) -> i64 {
    let (neg, digits) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let v = digits
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0i64, |v, &d| {
            v.saturating_mul(10).saturating_add(i64::from(d - b'0'))
        });
    if neg { -v } else { v }
}

/// `AffixMgr::parse_affix` (`affixmgr.cxx:4433-4755`) for single-character flags.
fn parse_affix<'a>(
    header: &[&[u8]],
    it: &mut impl Iterator<Item = &'a [u8]>,
    prefix: bool,
    aff: &mut Aff,
) -> Result<Vec<AffEntry>, SpellError> {
    let [_, flag, cross, numents] = header[..] else {
        return Err(bad("affix header needs four fields"));
    };
    let flag = Flag::from(flag[0]);
    let xproduct = cross.first() == Some(&b'Y');
    let n = atoi(numents);
    if n <= 0 {
        return Err(bad("affix count"));
    }
    let mut out = Vec::new();
    for _ in 0..n {
        let line = it.next().ok_or_else(|| bad("affix table ends early"))?;
        let f = fields(line);
        if f.len() < 4 || Flag::from(f[1][0]) != flag {
            return Err(bad("affix line"));
        }
        let strip = if f[2] == b"0" {
            Vec::new()
        } else {
            f[2].to_vec()
        };
        let (appnd, contclass) = match f[3].iter().position(|&b| b == b'/') {
            Some(slash) => {
                let mut classes: Vec<Flag> =
                    f[3][slash + 1..].iter().map(|&b| Flag::from(b)).collect();
                classes.sort_unstable();
                aff.have_cont_class = true;
                for &c in &classes {
                    aff.contclasses[usize::from(c)] = true;
                }
                (f[3][..slash].to_vec(), classes)
            }
            None => (f[3].to_vec(), Vec::new()),
        };
        let appnd = if appnd == b"0" { Vec::new() } else { appnd };
        let mut cond: Vec<u8> = match f.get(4) {
            Some(c) => c.to_vec(),
            // No condition field: `encodeit` never runs and `numconds` stays 0.
            None => b".".to_vec(),
        };
        if !strip.is_empty() && cond != b"." && redundant(prefix, &strip, &cond) {
            cond = b".".to_vec();
        }
        if !prefix {
            cond.reverse();
            reverse_condition(&mut cond);
        }
        let (cond, numconds) = if cond == b"." {
            (Vec::new(), 0)
        } else {
            let l = condlen(&cond);
            (cond, l)
        };
        let key = if prefix {
            appnd.clone()
        } else {
            appnd.iter().rev().copied().collect()
        };
        out.push(AffEntry {
            strip,
            appnd,
            key,
            cond,
            numconds,
            flag,
            xproduct,
            cont: contclass,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_conditions_are_reversed_with_their_brackets() {
        // "[^aeiou]y" for a suffix is stored byte-reversed with its groups turned back
        // round (`affixmgr.cxx:4674-4677`): "y[^uoiea]".
        let mut c = b"[^aeiou]y".to_vec();
        c.reverse();
        reverse_condition(&mut c);
        assert_eq!(c, b"y[^uoiea]");
    }

    #[test]
    fn lists_are_sorted_by_key_with_newer_equal_keys_first() {
        let e = |key: &[u8]| AffEntry {
            strip: Vec::new(),
            appnd: key.to_vec(),
            key: key.to_vec(),
            cond: Vec::new(),
            numconds: 0,
            flag: 1,
            xproduct: false,
            cont: Vec::new(),
        };
        let list = AffixList::build(vec![e(b"ab"), e(b"a"), e(b""), e(b"ab"), e(b"b"), e(b"")]);
        assert_eq!(list.start0, [5, 2]);
        // Sorted: a(1), ab(3), ab(0); "a" is a subset of both, so a -> ab via nextEQ.
        assert_eq!(list.start[usize::from(b'a')], Some(1));
        assert_eq!(list.next_eq[1], Some(3));
        assert_eq!(list.next_eq[3], Some(0));
        assert_eq!(list.next_ne[0], None);
    }

    #[test]
    fn subsets_treat_dot_as_a_wildcard() {
        assert!(is_subset(b"a.c", b"abcd"));
        assert!(!is_subset(b"abc", b"ab"));
        // A suffix key is the append string reversed: "ne" is keyed "en".
        assert!(is_rev_subset(b"en", b"bone"));
        assert!(!is_rev_subset(b"ne", b"bone"));
        assert!(is_rev_subset(b"e.", b"bone"));
    }
}
