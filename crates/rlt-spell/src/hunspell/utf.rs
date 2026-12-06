//! Hunspell's UTF-8/UTF-16 conversions and case mappings (`csutil.cxx`).
//!
//! Hunspell works on UTF-16 code units it calls `w_char` and on byte strings it converts by hand;
//! both conversions differ from a standard one at the edges (no characters outside the BMP), so
//! they are ported as they are.

use super::case_table::{LOWER, UPPER};

/// The code unit Hunspell writes for a conversion error (`u2.h = 0xff; u2.l = 0xfd`).
const BAD: u16 = 0xFFFD;

/// `u8_u16` (`csutil.cxx:172-264`): the UTF-16 units of `src`, and `false` where Hunspell returns
/// -1. A four-byte sequence ends the conversion with [`BAD`]; a stray continuation byte or a
/// missing one becomes [`BAD`].
pub(super) fn u8_u16(src: &[u8]) -> (Vec<u16>, bool) {
    let mut out = Vec::with_capacity(src.len());
    let at = |i: usize| src.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while i < src.len() {
        let b = src[i];
        let unit = match b & 0xf0 {
            0x00..=0x70 => u16::from(b),
            0x80..=0xb0 => BAD,
            0xc0 | 0xd0 => {
                if at(i + 1) & 0xc0 == 0x80 {
                    let h = u16::from((b & 0x1f) >> 2);
                    let l = u16::from((b << 6).wrapping_add(at(i + 1) & 0x3f));
                    i += 1;
                    (h << 8) | l
                } else {
                    BAD
                }
            }
            0xe0 => {
                if at(i + 1) & 0xc0 == 0x80 {
                    let h = u16::from(((b & 0x0f) << 4).wrapping_add((at(i + 1) & 0x3f) >> 2));
                    i += 1;
                    if at(i + 1) & 0xc0 == 0x80 {
                        let l = u16::from((src[i] << 6).wrapping_add(at(i + 1) & 0x3f));
                        i += 1;
                        (h << 8) | l
                    } else {
                        BAD
                    }
                } else {
                    BAD
                }
            }
            _ => {
                out.push(BAD);
                return (out, false);
            }
        };
        out.push(unit);
        i += 1;
    }
    (out, true)
}

/// `u16_u8` (`csutil.cxx:135-170`): every unit as one, two or three bytes (surrogates included).
pub(super) fn u16_u8(src: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() * 2);
    for &u in src {
        let [h, l] = u.to_be_bytes();
        if h != 0 {
            if h >= 0x08 {
                out.push(0xe0 + (h >> 4));
                out.push(0x80 + ((h & 0xf) << 2) + (l >> 6));
                out.push(0x80 + (l & 0x3f));
            } else {
                out.push(0xc0 + (h << 2) + (l >> 6));
                out.push(0x80 + (l & 0x3f));
            }
        } else if l & 0x80 != 0 {
            out.push(0xc0 + (l >> 6));
            out.push(0x80 + (l & 0x3f));
        } else {
            out.push(l);
        }
    }
    out
}

fn lookup(table: &[(u16, u16)], c: u16) -> u16 {
    table
        .binary_search_by_key(&c, |&(k, _)| k)
        .map_or(c, |i| table[i].1)
}

/// `unicodetoupper` without ICU (`csutil.cxx:2453-2468`); `LANG` is unset, so no Turkic rule.
pub(super) fn upper(c: u16) -> u16 {
    lookup(&UPPER, c)
}

/// `unicodetolower` (`csutil.cxx:2470-2485`).
pub(super) fn lower(c: u16) -> u16 {
    lookup(&LOWER, c)
}

/// `mkallsmall_utf`.
pub(super) fn all_small(u: &mut [u16]) {
    for c in u {
        *c = lower(*c);
    }
}

/// `mkinitcap_utf`.
pub(super) fn init_cap(u: &mut [u16]) {
    if let Some(c) = u.first_mut() {
        *c = upper(*c);
    }
}

/// Capitalisation classes (`csutil.hxx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names, reason = "Hunspell's names")]
pub(super) enum CapType {
    NoCap,
    InitCap,
    AllCap,
    HuhCap,
    HuhInitCap,
}

/// `get_captype_utf8` (`csutil.cxx:2528-2561`).
pub(super) fn captype(word: &[u16]) -> CapType {
    let mut ncap = 0;
    let mut nneutral = 0;
    for &c in word {
        let lw = lower(c);
        if c != lw {
            ncap += 1;
        }
        if upper(c) == lw {
            nneutral += 1;
        }
    }
    let firstcap = ncap > 0 && word[0] != lower(word[0]);
    if ncap == 0 {
        CapType::NoCap
    } else if ncap == 1 && firstcap {
        CapType::InitCap
    } else if ncap == word.len() || ncap + nneutral == word.len() {
        CapType::AllCap
    } else if ncap > 1 && firstcap {
        CapType::HuhInitCap
    } else {
        CapType::HuhCap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip_the_bmp() {
        let s = "Straße ÄÖÜ €";
        let (u, ok) = u8_u16(s.as_bytes());
        assert!(ok);
        assert_eq!(u, s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(u16_u8(&u), s.as_bytes());
    }

    #[test]
    fn a_four_byte_character_ends_the_conversion() {
        let (u, ok) = u8_u16("a😀b".as_bytes());
        assert!(!ok);
        assert_eq!(u, [u16::from(b'a'), BAD]);
    }

    #[test]
    fn captypes_follow_hunspell() {
        let ct = |s: &str| captype(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(ct("haus"), CapType::NoCap);
        assert_eq!(ct("Haus"), CapType::InitCap);
        assert_eq!(ct("HAUS"), CapType::AllCap);
        assert_eq!(ct("E-MAIL"), CapType::AllCap);
        assert_eq!(ct("McDonald"), CapType::HuhInitCap);
        assert_eq!(ct("iPhone"), CapType::HuhCap);
        // `ß` has no upper case in the table, so it is neutral.
        assert_eq!(ct("STRAßE"), CapType::AllCap);
    }
}
