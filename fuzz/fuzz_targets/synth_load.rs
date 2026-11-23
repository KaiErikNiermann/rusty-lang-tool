#![no_main]

use libfuzzer_sys::fuzz_target;
use rlt_core::Synthesizer as _;

// The word-form synthesis artifact (synth.rkyv), downloaded in the web and native libraries:
// rejected or loaded, and a loaded one is asked for the forms of each `lemma<TAB>tag` line of the
// text, under the policy of the language the first byte picks (German when that one has none).
// Input: `[language] text NUL artifact` (rlt_fuzz::split_seeded); `cargo xtask fuzz-seeds` writes
// seeds that pair small slices of the real artifacts with text that uses them, so mutations start
// from archives that validate instead of from random bytes rkyv rejects.
fuzz_target!(|data: &[u8]| {
    let Some(s) = rlt_fuzz::split_seeded(data) else {
        return;
    };
    let policy = rlt_lang::config(rlt_fuzz::codes()[s.lang])
        .and_then(|c| c.synth)
        .or_else(|| rlt_lang::config("de").and_then(|c| c.synth))
        .map(|c| c.policy);
    let Some(policy) = policy else { return };
    if let Ok(synth) = rlt_native::DictSynthesizer::from_bytes(s.blob, policy) {
        for line in s.text.lines() {
            let (lemma, tag) = line.split_once('\t').unwrap_or((line, ""));
            let _ = synth.synthesize(lemma, tag);
        }
    }
});
