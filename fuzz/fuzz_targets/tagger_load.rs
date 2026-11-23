#![no_main]

use libfuzzer_sys::fuzz_target;

// The native engine loads its POS tagger artifact (`tagger.rkyv`) at startup — in a web deployment
// from a URL, i.e. a potentially untrusted source. Malformed bytes must be rejected by rkyv's
// validation inside `from_bytes` (and the embedded fst's own validation), never panic or read out of
// bounds.
//
// A tagger that loads is also used: an earlier version of this target only loaded, so it never hit
// the out-of-range analysis indices that panicked on lookup (fixed in e7b22cd).
fuzz_target!(|data: &[u8]| {
    if let Ok(tagger) = rlt_native::Tagger::from_bytes(data) {
        for word in ["a", "the", "Haus", "", "\u{fc}ber"] {
            let _ = tagger.analyses(word);
        }
    }
});
