//! The word list: `HashMgr` (`hashmgr.cxx`), its hash table and homonym chains.
//!
//! Which entry a lookup returns, and which homonyms follow it, decides the flags the checks see,
//! and `HashMgr::add_word` links homonyms differently depending on where a word sits in its hash
//! bucket. The table is therefore rebuilt as Hunspell builds it: same hash function, same size,
//! same chains.

use super::aff::{atoi, lines};
use super::utf::{self, CapType};
use super::{Flag, ONLYUPCASE};
use crate::SpellError;

const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Node {
    word_at: u32,
    word_len: u8,
    flags_at: u32,
    flags_len: u16,
    /// `next` in the bucket chain.
    next: u32,
    /// `next_homonym`.
    homonym: u32,
}

/// A dictionary entry as the checks see it (`hentry`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry(u32);

#[derive(Debug, Default)]
pub(super) struct Dic {
    table: Vec<u32>,
    nodes: Vec<Node>,
    words: Vec<u8>,
    flags: Vec<Flag>,
}

/// `USERWORD` (`htypes.hxx`): room `load_tables` adds for words added at run time.
const USERWORD: usize = 1000;

impl Dic {
    /// `HashMgr::load_tables` (`hashmgr.cxx:570-702`).
    pub(super) fn load(bytes: &[u8], forbidden: Flag) -> Result<Self, SpellError> {
        let bad = |what: &str| SpellError::Dictionary(format!("dictionary: {what}"));
        let all = lines(bytes);
        let (first, rest) = all.split_first().ok_or_else(|| bad("empty"))?;
        let first = first.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(first);
        let size = usize::try_from(atoi(first))
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| bad("bad size line"))?;
        let mut size = size + 5 + USERWORD;
        if size % 2 == 0 {
            size += 1;
        }
        let mut dic = Self {
            table: vec![NONE; size],
            ..Self::default()
        };
        for &line in rest {
            let (word, flags) = split_line(line);
            let mut flags: Vec<Flag> = flags.iter().map(|&b| Flag::from(b)).collect();
            flags.sort_unstable();
            let (units, _) = utf::u8_u16(&word);
            let captype = utf::captype(&units);
            dic.add_word(&word, &flags, false)
                .map_err(|()| bad("word longer than 255 bytes"))?;
            dic.add_hidden_capitalized(&units, &flags, captype, forbidden)
                .map_err(|()| bad("word longer than 255 bytes"))?;
        }
        Ok(dic)
    }

    /// `HashMgr::hash` (`hashmgr.cxx:706-715`): `char` is signed, so bytes from 0x80 are
    /// sign-extended into the 64-bit `unsigned long`.
    fn hash(&self, word: &[u8]) -> usize {
        let ext = |b: u8| u64::from_ne_bytes(i64::from(i8::from_ne_bytes([b])).to_ne_bytes());
        let mut hv: u64 = 0;
        for &b in word.iter().take(4) {
            hv = (hv << 8) | ext(b);
        }
        for &b in word.iter().skip(4) {
            hv = (hv << 5) | ((hv >> 27) & 31);
            hv ^= ext(b);
        }
        let len = u64::try_from(self.table.len()).unwrap_or(u64::MAX);
        usize::try_from(hv % len).unwrap_or(0)
    }

    fn word(&self, n: &Node) -> &[u8] {
        let at = n.word_at as usize;
        &self.words[at..at + usize::from(n.word_len)]
    }

    /// `HashMgr::add_word` (`hashmgr.cxx:181-420`) without morphological data, which this
    /// dictionary does not use for checking.
    fn add_word(&mut self, word: &[u8], flags: &[Flag], only_upcase: bool) -> Result<(), ()> {
        let word_len = u8::try_from(word.len()).map_err(|_| ())?;
        let flags_len = u16::try_from(flags.len())
            .ok()
            .filter(|&l| l <= 0x7fff)
            .ok_or(())?;
        let id = u32::try_from(self.nodes.len()).map_err(|_| ())?;
        let node = Node {
            word_at: u32::try_from(self.words.len()).map_err(|_| ())?,
            word_len,
            flags_at: u32::try_from(self.flags.len()).map_err(|_| ())?,
            flags_len,
            next: NONE,
            homonym: NONE,
        };
        let bucket = self.hash(word);
        let mut dp = self.table[bucket];
        if dp == NONE {
            self.push(node, word, flags);
            self.table[bucket] = id;
            return Ok(());
        }
        let mut upcase_homonym = false;
        loop {
            let cur = self.nodes[dp as usize];
            let last = cur.next == NONE;
            // In the middle of the chain only a word without a homonym yet takes one; the last
            // node of the chain always does (Hunspell's two branches differ in exactly this).
            if (last || cur.homonym == NONE) && self.word(&cur) == word {
                if only_upcase {
                    upcase_homonym = true;
                } else if self.has(cur, ONLYUPCASE) {
                    // Replace the hidden capitalised form's flags with the real word's.
                    let at = u32::try_from(self.flags.len()).map_err(|_| ())?;
                    self.flags.extend_from_slice(flags);
                    let n = &mut self.nodes[dp as usize];
                    n.flags_at = at;
                    n.flags_len = flags_len;
                    return Ok(());
                } else {
                    self.nodes[dp as usize].homonym = id;
                }
            }
            if last {
                break;
            }
            dp = cur.next;
        }
        if !upcase_homonym {
            self.push(node, word, flags);
            self.nodes[dp as usize].next = id;
        }
        Ok(())
    }

    fn push(&mut self, node: Node, word: &[u8], flags: &[Flag]) {
        self.words.extend_from_slice(word);
        self.flags.extend_from_slice(flags);
        self.nodes.push(node);
    }

    /// `HashMgr::add_hidden_capitalized_word` (`hashmgr.cxx:422-461`): a mixed-case word, or an
    /// all-caps one with flags, also gets a capitalised form that only upper-case input reaches.
    fn add_hidden_capitalized(
        &mut self,
        units: &[u16],
        flags: &[Flag],
        captype: CapType,
        forbidden: Flag,
    ) -> Result<(), ()> {
        let eligible = matches!(captype, CapType::HuhCap | CapType::HuhInitCap)
            || (captype == CapType::AllCap && !flags.is_empty());
        if !eligible || flags.binary_search(&forbidden).is_ok() {
            return Ok(());
        }
        let mut flags2 = flags.to_vec();
        flags2.push(ONLYUPCASE);
        flags2.sort_unstable();
        let mut w = units.to_vec();
        utf::all_small(&mut w);
        utf::init_cap(&mut w);
        self.add_word(&utf::u16_u8(&w), &flags2, true)
    }

    fn has(&self, n: Node, flag: Flag) -> bool {
        let at = n.flags_at as usize;
        self.flags[at..at + usize::from(n.flags_len)]
            .binary_search(&flag)
            .is_ok()
    }

    /// `HashMgr::lookup`: the first node of the chain spelled `word`.
    pub(super) fn lookup(&self, word: &[u8]) -> Option<Entry> {
        let mut dp = self.table[self.hash(word)];
        while dp != NONE {
            let n = self.nodes[dp as usize];
            if self.word(&n) == word {
                return Some(Entry(dp));
            }
            dp = n.next;
        }
        None
    }

    /// `next_homonym`.
    pub(super) fn homonym(&self, e: Entry) -> Option<Entry> {
        let h = self.nodes[e.0 as usize].homonym;
        (h != NONE).then_some(Entry(h))
    }

    /// The entry's flags (`astr`), sorted.
    pub(super) fn flags(&self, e: Entry) -> &[Flag] {
        let n = self.nodes[e.0 as usize];
        let at = n.flags_at as usize;
        &self.flags[at..at + usize::from(n.flags_len)]
    }

    /// `TESTAFF(he->astr, flag, he->alen)`.
    pub(super) fn test(&self, e: Entry, flag: Flag) -> bool {
        self.flags(e).binary_search(&flag).is_ok()
    }

    /// The entry's word (`he->word`, `he->blen` bytes).
    pub(super) fn entry_word(&self, e: Entry) -> &[u8] {
        self.word(&self.nodes[e.0 as usize])
    }
}

/// The word and flag bytes of one `.dic` line, as `load_tables` splits it: morphological fields
/// start at a tab or at a `xx:` field after white space; `/` starts the flags unless escaped.
fn split_line(line: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut ts = line.to_vec();
    let mut dp: Option<usize> = None;
    let mut pos = 0;
    while let Some(off) = ts[pos..].iter().position(|&b| b == b':') {
        let p = pos + off;
        if p > 3 && (ts[p - 3] == b' ' || ts[p - 3] == b'\t') {
            let mut q = p - 3;
            while q > 0 && (ts[q - 1] == b' ' || ts[q - 1] == b'\t') {
                q -= 1;
            }
            dp = (q != 0).then_some(q + 1);
            break;
        }
        pos = p + 1;
    }
    if let Some(tab) = ts.iter().position(|&b| b == b'\t') {
        if dp.is_none_or(|d| tab < d) {
            dp = Some(tab + 1);
        }
    }
    if let Some(d) = dp {
        ts.truncate(d - 1);
    }
    let find = |ts: &[u8], from: usize| {
        ts.iter()
            .skip(from)
            .position(|&b| b == b'/')
            .map(|i| i + from)
    };
    let mut ap = find(&ts, 0);
    while let Some(a) = ap {
        if a == 0 {
            // `++ap_pos; continue;`: the next round tests the byte before position 1, the `/`
            // itself, which is no backslash, so the flags start after position 1 whatever it
            // holds (`hashmgr.cxx:647-657`).
            ap = Some(1);
            break;
        }
        if ts[a - 1] != b'\\' {
            break;
        }
        ts.remove(a - 1);
        ap = find(&ts, a);
    }
    match ap {
        Some(a) if a != ts.len() => {
            let flags = ts[a + 1..].to_vec();
            ts.truncate(a);
            (ts, flags)
        }
        _ => (ts, Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_into_word_and_flags() {
        assert_eq!(split_line(b"Haus/SN"), (b"Haus".to_vec(), b"SN".to_vec()));
        assert_eq!(split_line(b"#\tcomment"), (b"#".to_vec(), Vec::new()));
        assert_eq!(split_line(b"a\\/b/X"), (b"a/b".to_vec(), b"X".to_vec()));
        assert_eq!(split_line(b"word po:noun"), (b"word".to_vec(), Vec::new()));
    }

    #[test]
    fn homonyms_and_hidden_capitals_follow_hashmgr() {
        let dic = Dic::load(b"3\nUSA/X\nfoo/A\nfoo/B\n", 0).unwrap();
        let foo = dic.lookup(b"foo").unwrap();
        assert_eq!(dic.flags(foo), [Flag::from(b'A')]);
        let h = dic.homonym(foo).unwrap();
        assert_eq!(dic.flags(h), [Flag::from(b'B')]);
        // "USA" (all caps with flags) also adds "Usa" with ONLYUPCASE.
        let usa = dic.lookup(b"Usa").unwrap();
        assert!(dic.test(usa, ONLYUPCASE));
    }
}
