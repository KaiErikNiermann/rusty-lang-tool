#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use rlt_core::{Analysis, GrammarChecker as _};

// The L3 confusion model (`resources/confusion.rkyv`) is loaded at runtime via its compact
// columnar/varint codec (`rlt_ir::deserialize_confusion`). Malformed bytes must fail gracefully
// through the bounds-checked reader rather than crash the checker.
// A blob that loads is also used, on an arbitrary token analysis read from the front of the input:
// a target that only loads misses what goes wrong later (the tagger's out-of-range indices, e7b22cd).
fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok((analysis, text)) = <(Analysis, String)>::arbitrary(&mut u) else { return };
    if let Ok(checker) = rlt_core::ConfusionChecker::from_rkyv_bytes(u.take_rest()) {
        let _ = checker.grammar_diagnostics(&text, &analysis);
    }
});
