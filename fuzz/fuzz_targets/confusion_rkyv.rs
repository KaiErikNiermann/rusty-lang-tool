#![no_main]

use libfuzzer_sys::fuzz_target;
use rlt_core::GrammarChecker as _;

// The confusion model (confusion.rkyv), a downloaded artifact: rejected or loaded, and a loaded one
// checks the real engine's analysis of the text.
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    if let Ok(checker) = rlt_core::ConfusionChecker::from_rkyv_bytes(s.blob)
        && let Some(analysis) = rlt_fuzz::analysis(s.lang, &s.text)
    {
        let _ = checker.grammar_diagnostics(&s.text, &analysis);
    }
});
