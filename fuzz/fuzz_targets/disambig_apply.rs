#![no_main]

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use rlt_core::{Disambiguator, Token};
use rlt_ir::DisambigRule;

#[derive(Arbitrary, Debug)]
struct Input {
    rules: Vec<DisambigRule>,
    tokens: Vec<Token>,
}

// Compile the disambiguator from arbitrary rules (regex compilation, marker resolution) and run it
// over arbitrary tokens. Stresses the match loop (min/max/skip positions), unification, and the actions
// that change the readings of the matched tokens.
fuzz_target!(|input: Input| {
    let disambiguator = Disambiguator::new(&input.rules);
    let mut tokens = input.tokens;
    disambiguator.disambiguate(&mut tokens);
});
