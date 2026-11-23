#![no_main]

use libfuzzer_sys::fuzz_target;

// The disambiguation rules (disambig.rkyv), a downloaded artifact: rejected or loaded, and a loaded
// set is applied to the real engine's analysis of the text.
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    if let Ok(disambiguator) = rlt_core::Disambiguator::from_rkyv_bytes(s.blob)
        && let Some(mut analysis) = rlt_fuzz::analysis(s.lang, &s.text)
    {
        disambiguator.disambiguate(&mut analysis.tokens);
    }
});
