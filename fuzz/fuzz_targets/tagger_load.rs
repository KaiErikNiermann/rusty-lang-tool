#![no_main]

use libfuzzer_sys::fuzz_target;

// The tagger artifact (tagger.rkyv), downloaded in the web and native libraries: rejected or
// loaded, and a loaded tagger looks up every word of the text. An earlier version only loaded, so it
// never hit the out-of-range analysis indices fixed in e7b22cd.
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    if let Ok(tagger) = rlt_native::Tagger::from_bytes(s.blob) {
        for word in s.text.split_whitespace().chain([""]) {
            let _ = tagger.analyses(word);
        }
    }
});
