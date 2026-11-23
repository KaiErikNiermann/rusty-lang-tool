#![no_main]

use libfuzzer_sys::fuzz_target;

// The morfologik automaton inside synth.rkyv (CFSA2 or FSA5): whatever the bytes, loading fails or
// gives a dictionary whose lookups return, with no panic and no endless walk. The text's
// `fsa.dict.*` lines are the dictionary's .info; its other lines are the keys looked up.
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    let (info, keys): (Vec<&str>, Vec<&str>) =
        s.text.lines().partition(|l| l.starts_with("fsa.dict."));
    let info = if info.is_empty() {
        "fsa.dict.separator=+\nfsa.dict.encoder=SUFFIX".to_owned()
    } else {
        info.join("\n")
    };
    let Ok(meta) = rlt_morfologik::parse_info(&info) else {
        return;
    };
    if let Ok(dict) = rlt_morfologik::Dictionary::new(s.blob.to_vec(), meta) {
        for key in keys.iter().copied().chain(["", "a"]) {
            let _ = dict.lookup(key);
        }
    }
});
