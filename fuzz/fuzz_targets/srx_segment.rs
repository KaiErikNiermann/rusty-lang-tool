#![no_main]

use libfuzzer_sys::fuzz_target;

// segment.srx is a downloaded artifact. Cutting arbitrary XML to one language and splitting
// arbitrary text with what is left must not panic, and sentence ranges must stay inside the text on
// character boundaries.
fuzz_target!(|input: (String, String, u8)| {
    let (xml, text, pick) = input;
    let langs = rlt_fuzz::codes();
    let lang = langs[usize::from(pick) % langs.len()];
    let Ok(segmenter) = rlt_native::Segmenter::from_srx(&xml, lang) else {
        return;
    };
    for r in segmenter.sentence_ranges(&text) {
        assert!(
            r.start <= r.end && r.end <= text.len(),
            "range {r:?} outside the text"
        );
        assert!(
            text.is_char_boundary(r.start) && text.is_char_boundary(r.end),
            "range {r:?} splits a character"
        );
    }
});
