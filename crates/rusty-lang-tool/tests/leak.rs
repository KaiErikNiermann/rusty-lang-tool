//! Memory-leak test: build, use and drop a checker repeatedly, and require the live heap to stop
//! growing. Its own test binary, so the counting allocator sees only this test.
//!
//! Uses the demo's staged English artifacts (`web/static/`); skipped when they are absent.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use rusty_lang_tool::{ArtifactSource, Checker};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to `System` unchanged; only counts the sizes it hands out and takes back.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc` is passed through to `System`.
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size(), Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` was allocated by `System` through `alloc` above with layout `l`.
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        // SAFETY: as for `dealloc`, and `n` is the caller's new size.
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            LIVE.fetch_add(n, Relaxed);
            LIVE.fetch_sub(l.size(), Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

const CYCLES: usize = 20;
/// Allowed growth from the first cycle to the last, in bytes. Measured 2026-11-23 (release, en):
/// the live heap was 0.02 MB after every one of 20 cycles, so this is headroom over zero growth.
const LIMIT: usize = 256 << 10;

#[test]
fn building_checking_and_dropping_checkers_does_not_leak() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/static");
    if !dir.join("artifacts/en-tagger.rkyv.gz").is_file() {
        eprintln!("skip: web/static has no staged artifacts");
        return;
    }
    let mut after = Vec::with_capacity(CYCLES);
    for _ in 0..CYCLES {
        let checker = Checker::builder()
            .manifest_path(dir.join("web-artifacts.json"))
            .source(ArtifactSource::Dir(dir.join("artifacts")))
            .no_cache()
            .languages(["en"])
            .build()
            .expect("builds");
        checker.load("en").expect("loads");
        for _ in 0..50 {
            let r = checker
                .check("Your going to recieve to many msgs. Größe 😀 teh.")
                .expect("checks");
            assert_ne!(r.diagnostics, []);
        }
        drop(checker);
        after.push(LIVE.load(Relaxed));
    }
    let (first, last) = (after[0], after[CYCLES - 1]);
    let mb = |b: usize| f64::from(u32::try_from(b / 1024).unwrap_or(u32::MAX)) / 1024.0;
    eprintln!(
        "live heap after each cycle: first {:.2} MB, last {:.2} MB, max {:.2} MB",
        mb(first),
        mb(last),
        mb(after.iter().copied().max().unwrap_or(0))
    );
    assert!(
        last <= first + LIMIT,
        "live heap grew {} bytes over {CYCLES} cycles: {after:?}",
        last.saturating_sub(first)
    );
}
