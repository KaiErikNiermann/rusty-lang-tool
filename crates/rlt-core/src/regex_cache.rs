//! Compile each distinct regex once per rule-set build.
//!
//! LanguageTool's rules repeat the same token patterns many times: English's grammar compiles
//! 45 307 regexes of which 8 493 are distinct, and compiling each occurrence on its own took about
//! 658 MB natively (about 480 MB of wasm memory) against about 137 MB for the distinct set.
//! Handing out one shared `Arc<Regex>` per source string matches identically and costs one
//! program. Not `Regex::clone`: each clone gets its own cache pool, about 3 KB natively, which over
//! 45 000 uses came to 130 MB.
//!
//! The cache is active only inside [`scoped`], so it holds nothing once a build returns: dropping a
//! matcher frees its regexes, as before.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use regex::{Regex, RegexBuilder};

/// The most memory one regex may use for its lazily built automaton. A pattern whose automaton does
/// not fit is matched by a much slower engine: German's two lists of names (120 kB each) took about
/// 60 µs per word with the default 2 MB, and 8 ns with this. Smaller patterns use no more than before.
const AUTOMATON_LIMIT: usize = 8 << 20;

/// The regexes built so far in a [`scoped`] build, by source.
#[derive(Default)]
struct Cache {
    plain: HashMap<String, Option<Arc<Regex>>>,
    backtracking: HashMap<String, Option<Arc<fancy_regex::Regex>>>,
}

thread_local! {
    /// Present only while a [`scoped`] build runs on this thread.
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// Empties the cache when dropped, so a build that panics leaves none behind.
struct ClearOnDrop;

impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        CACHE.with(|c| *c.borrow_mut() = None);
    }
}

/// Run `build` with a fresh cache, so that [`compile`] calls inside it share regexes.
///
/// Nested calls reuse the outer cache.
pub(crate) fn scoped<T>(build: impl FnOnce() -> T) -> T {
    if CACHE.with(|c| c.borrow().is_some()) {
        return build();
    }
    CACHE.with(|c| *c.borrow_mut() = Some(Cache::default()));
    let _clear = ClearOnDrop;
    build()
}

fn build(src: &str) -> Option<Arc<Regex>> {
    RegexBuilder::new(src)
        .dfa_size_limit(AUTOMATON_LIMIT)
        .build()
        .ok()
        .map(Arc::new)
}

/// The regex for `src`, if it compiles, shared with earlier calls for the same `src` inside [`scoped`].
pub(crate) fn compile(src: &str) -> Option<Arc<Regex>> {
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        let Some(cache) = cache.as_mut() else {
            return build(src);
        };
        if let Some(hit) = cache.plain.get(src) {
            return hit.clone();
        }
        let re = build(src);
        cache.plain.insert(src.to_owned(), re.clone());
        re
    })
}

/// The look-around engine's regex for `src`, shared with earlier calls inside [`scoped`].
pub(crate) fn compile_backtracking(src: &str) -> Option<Arc<fancy_regex::Regex>> {
    let build = || {
        fancy_regex::RegexBuilder::new(&crate::java_regex::for_backtracking(src))
            .backtrack_limit(crate::lookaround::BACKTRACK_LIMIT)
            .build()
            .ok()
            .map(Arc::new)
    };
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        let Some(cache) = cache.as_mut() else {
            return build();
        };
        if let Some(hit) = cache.backtracking.get(src) {
            return hit.clone();
        }
        let re = build();
        cache.backtracking.insert(src.to_owned(), re.clone());
        re
    })
}

#[cfg(test)]
mod tests {
    use super::{compile, scoped};

    #[test]
    fn shares_one_program_inside_a_scope() {
        let (a, b) = scoped(|| (compile("^a+$"), compile("^a+$")));
        let (a, b) = (a.expect("compiles"), b.expect("compiles"));
        assert!(a.is_match("aaa") && b.is_match("aaa"));
        assert!(std::sync::Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn remembers_invalid_patterns_as_none() {
        let (a, b) = scoped(|| (compile("("), compile("(")));
        assert!(a.is_none() && b.is_none());
    }

    #[test]
    fn compiles_without_a_scope() {
        assert!(compile("^b$").is_some_and(|r| r.is_match("b")));
    }
}
