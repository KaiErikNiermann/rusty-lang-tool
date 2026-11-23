#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use rlt_core::Analysis;

// The native engine loads its disambiguation artifact (`disambig.rkyv`) from a potentially untrusted
// source (a URL in the browser). `from_rkyv_bytes` runs rkyv's validated deserialize and then compiles
// the rules (regex building), so this fuzzes both rejection of malformed archives and rule compilation
// over hostile-but-structurally-valid ones.
// A blob that loads is also used, on an arbitrary token analysis read from the front of the input:
// a target that only loads misses what goes wrong later (the tagger's out-of-range indices, e7b22cd).
fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(mut analysis) = Analysis::arbitrary(&mut u) else { return };
    if let Ok(disambiguator) = rlt_core::Disambiguator::from_rkyv_bytes(u.take_rest()) {
        disambiguator.disambiguate(&mut analysis.tokens);
    }
});
