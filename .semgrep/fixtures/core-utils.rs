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

fn first_letters(s: &str) -> (String, String) {
    let mut chars = s.chars();
    let c = chars.next().unwrap_or_default();
    // ruleid: use-string-tools-first-char-case
    let upper = c.to_uppercase().collect::<String>() + chars.as_str();
    // ruleid: use-string-tools-first-char-case
    let lower: String = c.to_lowercase().chain(chars).collect();
    // ok: use-string-tools-first-char-case
    let whole = s.to_uppercase();
    (upper + &whole, lower)
}

fn read_triple_file(text: &str) -> Vec<Triple> {
    // ruleid: use-parse-manual-entries
    text.lines().filter(|l| !l.starts_with('#')).filter_map(split_triple).collect()
}

fn load_words(text: &str) -> Vec<Word> {
    // ok: use-parse-manual-entries
    text.lines().filter(|l| !l.starts_with('#')).filter_map(word_of).collect()
}

// ruleid: use-langconfig-artifact-paths
const DEFAULT_BLOB: &str = "resources/en/grammar.rkyv";

fn load_default() -> Vec<u8> {
    // ruleid: use-langconfig-artifact-paths
    std::fs::read("resources/de/tagger.rkyv").unwrap_or_default()
}

fn fetch(dest: &str, url: &str) -> Result<()> {
    // ruleid: use-xtask-download
    run("curl", &["--fail", "-sSL", "-o", dest, url])
}

fn probe(url: &str) -> Command {
    // ruleid: use-xtask-download
    Command::new("curl").arg(url)
}

fn download(dest: &str, url: &str) -> Result<()> {
    // ok: use-xtask-download
    run("curl", &["--fail", "-o", dest, url])
}

#[cfg(test)]
mod tests {
    #[test]
    fn german_artifact() {
        // ok: use-langconfig-artifact-paths
        let _ = std::fs::read("resources/de/spell.rkyv");
    }
}
