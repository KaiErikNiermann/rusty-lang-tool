//! Java semantics the port depends on: `Character` predicates, `StrictMath`, `Double.compare`.
//!
//! OpenNLP and LanguageTool work on Java strings, so text is handled as UTF-16 code units here.

use std::cmp::Ordering;

use crate::java_chars;

/// A Java string: UTF-16 code units, possibly with unpaired surrogates.
pub(crate) type JString = Vec<u16>;

fn in_table(table: &[(u16, u16)], c: u16) -> bool {
    table
        .binary_search_by(|&(lo, hi)| {
            if hi < c {
                Ordering::Less
            } else if lo > c {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

/// `Character.isLetter(char)`.
pub(crate) fn is_letter(c: u16) -> bool {
    in_table(java_chars::IS_LETTER, c)
}

/// `Character.isUpperCase(char)`.
pub(crate) fn is_upper_case(c: u16) -> bool {
    in_table(java_chars::IS_UPPER_CASE, c)
}

/// `Character.isDigit(char)`.
pub(crate) fn is_digit(c: u16) -> bool {
    in_table(java_chars::IS_DIGIT, c)
}

/// `Character.isSpaceChar(char)`.
pub(crate) fn is_space_char(c: u16) -> bool {
    in_table(java_chars::IS_SPACE_CHAR, c)
}

/// OpenNLP's `StringUtil.isWhitespace(char)` (StringUtil.java:39-42): Java whitespace or a space
/// separator, so no-break spaces count.
pub(crate) fn is_opennlp_whitespace(c: u16) -> bool {
    in_table(java_chars::IS_WHITESPACE, c) || in_table(java_chars::IS_SPACE_SEPARATOR, c)
}

/// Whether Java's `String.trim()` leaves nothing: every code unit is at most U+0020.
pub(crate) fn trims_to_empty(s: &[u16]) -> bool {
    s.iter().all(|&c| c <= 0x20)
}

pub(crate) use crate::fdlibm::{exp, log};

/// `Double.doubleToLongBits`: the raw bits, with every NaN collapsed to the canonical one.
fn double_to_long_bits(x: f64) -> i64 {
    if x.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        i64::from_ne_bytes(x.to_ne_bytes())
    }
}

/// `Double.compare(a, b)`.
pub(crate) fn double_compare(a: f64, b: f64) -> Ordering {
    if a < b {
        Ordering::Less
    } else if a > b {
        Ordering::Greater
    } else {
        double_to_long_bits(a).cmp(&double_to_long_bits(b))
    }
}

/// Decodes a Java string for display; unpaired surrogates become U+FFFD.
pub(crate) fn lossy(s: &[u16]) -> String {
    String::from_utf16_lossy(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_predicates_follow_java() {
        assert!(is_letter(u16::from(b'a')));
        assert!(!is_letter(0xD83D), "a surrogate code unit is no letter");
        assert!(is_upper_case(u16::from(b'Q')));
        assert!(!is_upper_case(u16::from(b'q')));
        assert!(is_digit(0x0663), "ARABIC-INDIC DIGIT THREE is Nd");
        assert!(!is_digit(0x00B2), "SUPERSCRIPT TWO is No, not a digit");
        assert!(
            is_opennlp_whitespace(0x00A0),
            "OpenNLP adds the no-break space"
        );
        assert!(!is_opennlp_whitespace(0xFEFF));
        assert!(is_space_char(0x00A0));
        assert!(!is_space_char(u16::from(b'\t')));
    }

    /// `exp` and `log` bit for bit against Java's `StrictMath`, on the values
    /// `OpenNlpProbe.java math` printed into `$RLT_CHUNK_CORPUS_DIR/strictmath.txt`.
    #[test]
    fn exp_and_log_match_strictmath() {
        let Some(dir) = std::env::var_os("RLT_CHUNK_CORPUS_DIR") else {
            eprintln!("skip: RLT_CHUNK_CORPUS_DIR not set");
            return;
        };
        let Ok(text) = std::fs::read_to_string(std::path::Path::new(&dir).join("strictmath.txt"))
        else {
            eprintln!("skip: strictmath.txt missing");
            return;
        };
        let bits = |s: &str| f64::from_bits(u64::from_str_radix(s, 16).unwrap());
        let mut n = 0;
        for line in text.lines() {
            let [x, e, l] = line.split(' ').map(bits).collect::<Vec<_>>()[..] else {
                panic!("bad line {line}");
            };
            assert_eq!(exp(x).to_bits(), e.to_bits(), "exp({x:e})");
            assert_eq!(log(x).to_bits(), l.to_bits(), "log({x:e})");
            n += 1;
        }
        eprintln!("exp/log identical to StrictMath on {n} inputs");
    }

    #[test]
    fn double_compare_orders_signed_zero_and_nan_like_java() {
        assert_eq!(double_compare(-0.0, 0.0), Ordering::Less);
        assert_eq!(double_compare(f64::NAN, f64::INFINITY), Ordering::Greater);
        assert_eq!(double_compare(f64::NAN, -f64::NAN), Ordering::Equal);
        assert_eq!(double_compare(1.0, 2.0), Ordering::Less);
    }
}
