#![no_main]

use libfuzzer_sys::fuzz_target;
use rlt_core::GrammarChecker as _;

// The converter's rule blob (grammar.rkyv) arrives from a URL in the web and native libraries.
// Malformed bytes must be rejected by rkyv's validation, never panic; one that loads compiles its
// rules (regexes, suggestions) and runs them over the real engine's analysis of the text.
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    if let Ok(matcher) = rlt_core::IrMatcher::from_rkyv_bytes(s.blob)
        && let Some(analysis) = rlt_fuzz::analysis(s.lang, &s.text)
    {
        let _ = matcher.grammar_diagnostics(&s.text, &analysis);
    }
});
