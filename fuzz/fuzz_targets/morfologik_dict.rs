#![no_main]

use libfuzzer_sys::fuzz_target;

// German synthesis looks words up in a morfologik automaton that arrives inside synth.rkyv, a
// downloaded artifact. Whatever the bytes, loading either fails or yields a dictionary whose lookups
// return (no panic, no endless walk); the first byte picks CFSA2 or FSA5 so both readers are hit.
fuzz_target!(|input: (bool, Vec<u8>, String)| {
    let (fsa5, body, key) = input;
    let header: &[u8] = if fsa5 { b"\\fsa\x05\x00+\x01" } else { b"\\fsa\xc6\x00\x00" };
    let meta = rlt_morfologik::parse_info("fsa.dict.separator=+\nfsa.dict.encoder=SUFFIX\n").expect("meta");
    if let Ok(dict) = rlt_morfologik::Dictionary::new([header, &body[..]].concat(), meta) {
        let _ = dict.lookup(&key);
        let _ = dict.lookup("a");
    }
});
