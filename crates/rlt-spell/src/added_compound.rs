//! `CompoundCheckFilter`'s list of German compounds (`rules/de/addedCompound.txt`).
//!
//! Ported from LT v6.8, `languagetool-language-modules/de/src/main/java/org/languagetool/rules/de/
//! CompoundCheckFilter.java`: one compound per line as `first; last`, compared in lower case.

use crate::SpellError;

/// The list's path in the artifact.
pub(crate) const FILE: &str = "rules/de/addedCompound.txt";

/// The listed compounds, as sorted `first;last` keys in lower case (100,000 of them, so one
/// string each rather than a map of lists).
pub(crate) struct AddedCompounds(Vec<Box<str>>);

impl AddedCompounds {
    /// Read the list as `loadWords` does: `#` starts a comment, blank lines are skipped, and every
    /// other line has two parts.
    pub(crate) fn new(bytes: &[u8]) -> Result<Self, SpellError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|e| SpellError::Dictionary(format!("{FILE}: {e}")))?;
        let mut keys = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            match line.split(';').collect::<Vec<_>>()[..] {
                [first, last] => keys.push(key(first.trim(), last.trim())),
                _ => {
                    return Err(SpellError::Dictionary(format!(
                        "{FILE}:{}: expected 2 semicolon-separated parts: {line:?}",
                        i + 1
                    )));
                }
            }
        }
        keys.sort_unstable();
        keys.dedup();
        Ok(Self(keys))
    }

    /// Whether `first` and `last` are listed as one compound's parts.
    pub(crate) fn contains(&self, first: &str, last: &str) -> bool {
        self.0.binary_search(&key(first, last)).is_ok()
    }
}

fn key(first: &str, last: &str) -> Box<str> {
    format!("{};{}", first.to_lowercase(), last.to_lowercase()).into()
}

#[cfg(test)]
mod tests {
    use super::AddedCompounds;

    #[test]
    fn parts_are_compared_in_lower_case() {
        let list = AddedCompounds::new("# comment\nBlumen; läden\n\nüber; Haupt # x\n".as_bytes())
            .expect("valid list");
        assert!(list.contains("Blumen", "Läden"));
        assert!(list.contains("über", "haupt"));
        assert!(!list.contains("Läden", "Blumen"));
        assert!(!list.contains("Blumen", "Haupt"));
    }

    #[test]
    fn a_line_without_two_parts_is_an_error() {
        assert!(AddedCompounds::new(b"Blumen\n").is_err());
    }
}
