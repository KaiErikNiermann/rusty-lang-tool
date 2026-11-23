// Planted cases for the Rust rules in core-utils.yml (`just semgrep-test`).
use regex::Regex;

fn cases(pattern: &str) {
    // ruleid: use-java-regex-translate
    let _ = Regex::new(pattern);
    // ruleid: use-java-regex-translate
    let _ = crate::regex_cache::compile(&format!("^(?:{pattern})$"));
    // ok: use-java-regex-translate
    let _ = crate::regex_cache::compile(&crate::java_regex::translate(pattern));
    // ok: use-java-regex-translate
    let _ = Regex::new(&format!("^(?:{})$", crate::java_regex::translate(pattern)));
    // ruleid: use-java-regex-translate
    let _ = crate::lookaround::compile(&format!("^(?:{pattern})$"));
    // ok: use-java-regex-translate
    let _ = crate::lookaround::compile(&crate::java_regex::translate(pattern));
    let translated = crate::java_regex::translate(pattern);
    // ok: use-java-regex-translate
    let _ = crate::regex_cache::compile(&translated);
    // ok: use-java-regex-translate
    let _ = crate::lookaround::compile(&translated);
}
