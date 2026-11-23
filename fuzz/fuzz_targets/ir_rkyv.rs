#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use rlt_core::{Analysis, GrammarChecker as _};

// The runtime loads the converter's rkyv rule blob (`resources/en.rkyv`) at startup — in a web
// deployment from a URL, i.e. a potentially untrusted source. Malformed bytes must be rejected by
// rkyv's validation (`from_bytes`), never panic or read out of bounds. `from_rkyv_bytes` runs that
// validated deserialize and then compiles the rules, so this also fuzzes rule compilation
// (regex building, suggestion pre-compilation) on hostile-but-structurally-valid archives.
// A blob that loads is also used, on an arbitrary token analysis read from the front of the input:
// a target that only loads misses what goes wrong later (the tagger's out-of-range indices, e7b22cd).
fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok((analysis, text)) = <(Analysis, String)>::arbitrary(&mut u) else { return };
    if let Ok(matcher) = rlt_core::IrMatcher::from_rkyv_bytes(u.take_rest()) {
        let _ = matcher.grammar_diagnostics(&text, &analysis);
    }
});
