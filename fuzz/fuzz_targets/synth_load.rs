#![no_main]

use libfuzzer_sys::fuzz_target;
use rlt_core::Synthesizer as _;

// The German word-form synthesizer artifact (synth.rkyv), downloaded in the web and native
// libraries: loading must fail cleanly or give a synthesizer whose lookups return.
fuzz_target!(|data: &[u8]| {
    let Some(policy) = rlt_lang::config("de").and_then(|c| c.synth).map(|s| s.policy) else { return };
    if let Ok(synth) = rlt_native::DictSynthesizer::from_bytes(data, policy) {
        let _ = synth.synthesize("Haus", "SUB:DAT:PLU:NEU");
        let _ = synth.synthesize("", "");
    }
});
