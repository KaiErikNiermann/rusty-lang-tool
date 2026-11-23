#![no_main]

use libfuzzer_sys::fuzz_target;

// The artifact manifest is the root of trust and can come from a URL; parsing arbitrary bytes must
// return a manifest or ManifestInvalid, never panic.
fuzz_target!(|data: &[u8]| {
    if let Ok(m) = rusty_lang_tool::Manifest::from_json(data) {
        let _ = m.language_infos();
    }
});
