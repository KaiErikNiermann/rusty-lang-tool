#![no_main]

use libfuzzer_sys::fuzz_target;

// Checks through the public native library over arbitrary text, in every built language (the first
// byte picks one; RLT_FUZZ_LANG pins it). See `rlt_fuzz::fuzz_check` for the invariants.
fuzz_target!(|input: (u8, String)| rlt_fuzz::fuzz_check(input.0, &input.1));
