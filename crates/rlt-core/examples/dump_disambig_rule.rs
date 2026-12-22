//! Prints the lowered disambiguation rules with a given id from a `disambig.rkyv` artifact.
//!
//! Usage: `cargo run -p rlt-core --example dump_disambig_rule -- resources/en/disambig.rkyv ID`
#![allow(clippy::print_stdout)]

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(path), Some(id)) = (args.next(), args.next()) else {
        return Err("usage: dump_disambig_rule ARTIFACT RULE_ID".into());
    };
    let rules = rlt_ir::deserialize_disambig(&std::fs::read(path)?)?.rules;
    for rule in rules.iter().filter(|r| r.id == id) {
        println!("{rule:#?}");
    }
    Ok(())
}
