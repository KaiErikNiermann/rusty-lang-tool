//! Tests for the speller port: hand-checked edit-distance cases, morfologik's own `SpellerTest`
//! and `HMatrixTest` cases on its test dictionaries, and the differential test against the Java
//! library on LanguageTool's English dictionaries.
//!
//! The dictionaries in `src/testdata/morfologik-speller/` are morfologik 2.1.9's speller test
//! resources (`morfologik-speller/src/test/resources/morfologik/speller/`, BSD licence, copied with
//! its `LICENSE.txt`).

use std::fmt::Write as _;
use std::path::PathBuf;

use super::{Candidate, HMatrix, Speller};
use crate::{Dictionary, parse_info};

fn dictionary(entries: &[&[u8]], info: &str) -> Dictionary {
    let meta = parse_info(info).expect("info");
    Dictionary::new(crate::tests::tiny_fsa5(entries), meta).expect("valid FSA5")
}

/// `word+F` entries, frequency byte last, as LanguageTool's speller dictionaries store them.
const FREQ_INFO: &str = "fsa.dict.separator=+\nfsa.dict.encoding=utf-8\nfsa.dict.encoder=NONE\n\
                         fsa.dict.frequency-included=true\nfsa.dict.speller.ignore-diacritics=false\n";
const CATS: &[&[u8]] = &[b"cat+Z", b"coat+B", b"cart+A", b"act+K"];

fn candidates(list: &[Candidate]) -> Vec<(&str, i32, i32)> {
    list.iter()
        .map(|c| (c.word.as_str(), c.distance, c.edit_distance))
        .collect()
}

#[test]
fn hmatrix_starts_with_the_band_edges_and_the_first_row_and_column() {
    // Distance 1, words up to 120: rows of 122 cells, 5 diagonals.
    let h = HMatrix::new(1, 120);
    // H(i, 0) = i and H(0, j) = j inside the band, distance + 1 = 2 on the guard diagonals.
    assert_eq!(
        [h.get(0, 0), h.get(1, 0), h.get(2, 0)],
        [0, 1, 2],
        "first column"
    );
    assert_eq!([h.get(0, 1), h.get(0, 2)], [1, 2], "first row");
    // Guard diagonals far along the word stay "too far".
    assert_eq!([h.get(50, 48), h.get(48, 50)], [2, 2]);
    // H(-1, -1) reads the last cell of the row before, as the Java array index does.
    assert_eq!(h.get(-1, -1), h.p[2 * 122 - 1]);
}

/// `HMatrixTest.stressTestInit`.
#[test]
fn hmatrix_initialises_for_every_small_distance() {
    for distance in 0..10 {
        assert_eq!(
            HMatrix::new(distance, 120).get(1, 1),
            0,
            "distance {distance}"
        );
    }
}

/// `SpellerTest.getEditDistance`: fill the matrix along the candidate, as the search does.
fn edit_distance(speller: &mut Speller<'_>, word: &str, candidate: &str) -> i32 {
    speller.set_word_and_candidate(word, candidate);
    let max = speller.effect_edit_distance;
    let word_len = speller.word_len;
    let mut ed = 0;
    for i in 0..i32::try_from(candidate.encode_utf16().count()).expect("short") {
        if speller.cuted(i, i, i) <= max && (word_len - 1 - i).abs() <= max {
            ed = speller.ed(word_len - 1, i, word_len - 1, i);
        }
    }
    ed
}

/// `SpellerTest.getCutOffDistance`.
fn cut_off_distance(speller: &mut Speller<'_>, word: &str, candidate: &str) -> i32 {
    speller.set_word_and_candidate(word, candidate);
    let extra = i32::try_from(speller.candidate.len()).expect("short") - speller.word_len;
    (0..extra)
        .map(|i| {
            let at = speller.word_len + i;
            speller.cuted(at, at, at)
        })
        .min()
        .unwrap_or(0)
}

fn slownik() -> Dictionary {
    fixture("slownik")
}

fn fixture(name: &str) -> Dictionary {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/testdata/morfologik-speller"
    ));
    let info = std::fs::read_to_string(dir.join(format!("{name}.info"))).expect("fixture info");
    let bytes = std::fs::read(dir.join(format!("{name}.dict"))).expect("fixture dict");
    Dictionary::new(bytes, parse_info(&info).expect("parses")).expect("valid")
}

/// `SpellerTest.testEditDistanceCalculation` (Oflazer's examples) and
/// `testCutOffEditDistance`.
#[test]
fn edit_distance_matches_oflazers_examples() {
    let dict = slownik();
    let mut spell = Speller::new(&dict, 5).expect("speller");
    for (word, candidate, distance) in [
        ("recoginze", "recognize", 1),
        ("sailn", "failing", 3),
        ("abc", "abcd", 1),
        ("abc", "abcde", 2),
        ("abka", "abaka", 1),
        ("abka", "abakan", 2),
        ("abka", "abaką", 2),
        ("abka", "abaki", 2),
    ] {
        assert_eq!(
            edit_distance(&mut spell, word, candidate),
            distance,
            "{word} -> {candidate}"
        );
    }
    let mut spell2 = Speller::new(&dict, 2).expect("speller");
    assert_eq!(cut_off_distance(&mut spell2, "repo", "reprter"), 1);
    assert_eq!(cut_off_distance(&mut spell2, "reporter", "reporter"), 0);
}

#[test]
fn a_transposition_costs_one_edit() {
    let dict = slownik();
    let mut spell = Speller::new(&dict, 1).expect("speller");
    assert_eq!(edit_distance(&mut spell, "abdc", "abcd"), 1);
    // The last cell written is H(len, len); the one before it on the diagonal kept 0.
    assert_eq!([spell.h_matrix.get(4, 4), spell.h_matrix.get(2, 2)], [1, 0]);
    assert_eq!(edit_distance(&mut spell, "abcd", "abcd"), 0);
}

#[test]
fn suggestions_are_sorted_by_edit_distance_then_frequency() {
    let dict = dictionary(CATS, FREQ_INFO);
    let mut spell = Speller::new(&dict, 1).expect("speller");
    assert!(spell.is_in_dictionary("cat"));
    assert!(!spell.is_in_dictionary("ca"));
    assert!(!spell.is_in_dictionary("cat+"));
    assert_eq!([spell.frequency("cat"), spell.frequency("cart")], [25, 0]);
    // One edit each; distance = 1 * 26 + 25 - frequency (cat Z = 25, coat B = 1, cart A = 0).
    assert_eq!(
        candidates(&spell.find_replacement_candidates("caat")),
        [("cat", 26, 1), ("coat", 50, 1), ("cart", 51, 1)]
    );
    // A word in the dictionary has no replacements, but similar words: `act` by transposition.
    assert_eq!(spell.find_replacements("cat"), [] as [String; 0]);
    assert_eq!(spell.find_similar_words("cat"), ["act", "coat", "cart"]);
    // Two edits away from everything.
    assert_eq!(spell.find_replacements("kart"), ["cart"]);
    assert_eq!(spell.find_replacements("xyz"), [] as [String; 0]);
}

#[test]
fn a_replacement_pair_makes_its_target_free() {
    let plain = dictionary(CATS, FREQ_INFO);
    let mut spell = Speller::new(&plain, 1).expect("speller");
    assert_eq!(
        candidates(&spell.find_replacement_candidates("kat")),
        [("cat", 26, 1)]
    );
    // `k c`: a `k` in the word may stand for `c` in a candidate (`replacementsAnyToOne`), at no
    // cost, so `cat` is at edit distance 0 and `coat` comes within reach.
    let pairs = format!("{FREQ_INFO}fsa.dict.speller.replacement-pairs=k c\n");
    let with_pair = dictionary(CATS, &pairs);
    let mut spell = Speller::new(&with_pair, 1).expect("speller");
    assert_eq!(
        candidates(&spell.find_replacement_candidates("kat")),
        [("cat", 0, 0), ("coat", 50, 1), ("cart", 51, 1)]
    );
}

#[test]
fn an_edit_distance_beyond_the_longest_word_is_rejected() {
    let dict = dictionary(CATS, FREQ_INFO);
    assert!(Speller::new(&dict, 120).is_ok());
    let err = Speller::new(&dict, 121).expect_err("too large");
    assert!(err.to_string().contains("exceeds"), "{err}");
}

/// `SpellerTest.testRunonWords` (the parts on dictionaries the port reads).
#[test]
fn run_on_words_split_into_two_dictionary_words() {
    let dict = slownik();
    let mut spell = Speller::new(&dict, 1).expect("speller");
    assert_eq!(spell.replace_run_on_words("abaka"), [] as [String; 0]);
    for (joined, split) in [
        ("abakaabace", "abaka abace"),
        ("Abakaabace", "Abaka abace"),
        ("AbakaAbace", "Abaka Abace"),
        ("abakaAbace", "abaka Abace"),
    ] {
        assert!(
            spell
                .replace_run_on_words(joined)
                .iter()
                .any(|s| s == split),
            "{joined}"
        );
    }
    let dict = fixture("single-char-word");
    let mut spell = Speller::new(&dict, 1).expect("speller");
    for (joined, split) in [
        ("alot", "a lot"),
        ("Alot", "A lot"),
        ("ALot", "A Lot"),
        ("LotAmusement", "Lot Amusement"),
        ("aalot", "aa lot"),
        ("aamusement", "a amusement"),
    ] {
        assert!(
            spell
                .replace_run_on_words(joined)
                .iter()
                .any(|s| s == split),
            "{joined}"
        );
    }
    assert_eq!(spell.replace_run_on_words("clot"), [] as [String; 0]);
    assert_eq!(spell.replace_run_on_words("foobar"), [] as [String; 0]);
}

/// `SpellerTest.testIsMisspelled` and `testCamelCase` (the parts on dictionaries the port reads).
#[test]
fn misspelled_words_follow_the_ignore_rules() {
    let dict = fixture("test-utf-spell");
    let mut spell = Speller::new(&dict, 1).expect("speller");
    assert!(!spell.is_misspelled("Paragraf22"));
    assert!(!spell.is_misspelled("!"));
    assert!(spell.is_misspelled("dziekie"));
    assert!(!spell.is_misspelled("SłowozGarbem"));
    assert!(!spell.is_misspelled("Ćwikła"));
    assert!(!spell.is_misspelled("TOJESTTEST"));
    let dict = slownik();
    let mut old_style = Speller::new(&dict, 1).expect("speller");
    assert!(old_style.is_misspelled("Paragraf22"));
    assert!(old_style.is_misspelled("!"));
    assert!(old_style.is_misspelled("Abaka"));
    assert!(old_style.is_camel_case("CamelCase"));
    for word in ["Camel", "CAMEL", "camel", "cAmel", "CAmel", ""] {
        assert!(!old_style.is_camel_case(word), "{word}");
    }
}

/// `SpellerTest.testFindReplacements` (the parts on dictionaries the port reads).
#[test]
fn replacements_on_morfologiks_polish_test_dictionary() {
    let dict = slownik();
    let mut spell = Speller::new(&dict, 1).expect("speller");
    assert!(spell.find_replacements("abka").iter().any(|s| s == "abak"));
    for word in spell.find_replacements("bak") {
        assert!(spell.is_in_dictionary(&word), "{word}");
    }
    assert_eq!(spell.find_replacements("abka~~"), [] as [String; 0]);
    assert!(
        !spell
            .find_replacements("Rezkunia")
            .iter()
            .any(|s| s == "Rzekunia")
    );
}

/// `SpellerTest.testFindReplacementsInUTF` and `testIsInDictionary`: equivalent characters,
/// diacritics and replacement pairs.
#[test]
fn replacements_use_diacritics_equivalent_chars_and_pairs() {
    let dict = fixture("test-utf-spell");
    let mut spell = Speller::new(&dict, 1).expect("speller");
    for word in [
        "jaźń",
        "zażółć",
        "żółwiową",
        "ćwikła",
        "Żebrowski",
        "Święto",
        "Świerczewski",
        "abc",
    ] {
        assert!(spell.is_in_dictionary(word), "{word}");
    }
    for (word, expected) in [
        ("gęslą", "gęślą"),
        ("ćwikla", "ćwikła"),
        ("Swierczewski", "Świerczewski"),
        ("zółwiową", "żółwiową"),
        ("Żebrowsk", "Żebrowski"),
        ("święto", "Święto"),
        ("gesla", "gęślą"),
        ("swieto", "Święto"),
        ("zolwiowa", "żółwiową"),
        ("jexn", "jaźń"),
        ("zażulv", "zażółć"),
        ("zarzulv", "zażółć"),
        ("Rzebrowski", "Żebrowski"),
        ("rzółw", "żółw"),
        ("Świento", "Święto"),
    ] {
        let found = spell.find_replacements(word);
        assert!(found.iter().any(|s| s == expected), "{word}: {found:?}");
    }
    assert_eq!(spell.find_replacements("zArzółć")[0], "zażółć");
}

/// `SpellerTest.testFindReplacementsUsingFrequency`, `testFindSimilarWords` and
/// `testConcurrentReplacements`, on an ISO-8859-2 dictionary with frequencies.
#[test]
fn frequencies_order_equally_distant_suggestions() {
    let dict = fixture("dict-with-freq");
    let mut spell = Speller::new(&dict, 1).expect("speller");
    let reps = spell.find_replacements("jist");
    assert_eq!(
        reps[..7],
        ["just", "list", "fist", "mist", "jest", "dist", "gist"]
    );
    for word in &reps {
        assert!(spell.is_in_dictionary(word), "{word}");
    }
    for (word, similar) in [
        (
            "fist",
            &["list", "mist", "dist", "gist", "wist", "hist"][..],
        ),
        (
            "mist",
            &["list", "fist", "dist", "gist", "wist", "hist"][..],
        ),
        (
            "Fist",
            &["fist", "list", "mist", "dist", "gist", "wist", "hist"][..],
        ),
        (
            "licit",
            &["list", "fist", "mist", "dist", "gist", "wist", "hist"][..],
        ),
    ] {
        assert_eq!(spell.find_similar_words(word), similar, "{word}");
    }
    let all = spell.all_replacements("teached");
    assert!(all.iter().any(|s| s == "teached"));
    assert!(all.iter().any(|s| s == "taught"));
    assert!(!all.iter().any(|s| s == "tgheached"));
    let iso = fixture("test_freq_iso");
    let mut spell = Speller::new(&iso, 1).expect("speller");
    assert!(spell.is_in_dictionary("a"));
    assert!(!spell.is_in_dictionary("aõh"));
}

/// `SpellerTest.testReplacementsAndDistance2` and `testIssue94`.
#[test]
fn replacement_pairs_at_edit_distance_three() {
    let dict = fixture("reps_dist2");
    let mut speller = Speller::new(&dict, 3).expect("speller");
    for (word, first) in [
        ("Rytmus", &["Rhythmus", "Mitmuss"][..]),
        ("Walt", &["Wald", "Band"][..]),
        ("yout", &["youd", "ijond", "ijo"][..]),
        ("yousut", &["ijoussud", "ijousod", "ijoussuud", "youd"][..]),
        ("yo", &["ijo", "ij"][..]),
        (
            "Clarkem",
            &["Ciarkę", "Clarke", "Clarkiem", "Clarkom", "Czarkę"][..],
        ),
    ] {
        let reps = speller.find_replacements(word);
        assert_eq!(reps[..first.len()], *first, "{word}: {reps:?}");
    }
    let dict = fixture("issue94");
    let mut speller = Speller::new(&dict, 1).expect("speller");
    assert_eq!(
        speller.find_replacements("schänken")[..2],
        ["Schänken", "schenken"]
    );
}

// --- Differential test against the Java library -------------------------------------------------

/// The probe's word list and the SHA-256 of its expected output, committed next to `Probe.java`.
const WORDS: &str = include_str!("../../../../tools/morfologik-probe/words.txt");
const EXPECTED_SHA256: &str = include_str!("../../../../tools/morfologik-probe/expected.sha256");

/// Where LanguageTool's English dictionaries are: `$RLT_RESOURCES/en`, else `resources/en` in
/// this checkout.
fn resources_en() -> PathBuf {
    std::env::var_os("RLT_RESOURCES").map_or_else(
        || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/en")),
        |dir| PathBuf::from(dir).join("en"),
    )
}

/// A dictionary from `dir`, or `None` (with a skip note) when it has not been fetched.
fn real_dictionary(dir: &std::path::Path, name: &str) -> Option<Dictionary> {
    let dict = dir.join(format!("{name}.dict"));
    let info = dir.join(format!("{name}.info"));
    let (Ok(bytes), Ok(info)) = (std::fs::read(&dict), std::fs::read_to_string(&info)) else {
        eprintln!("skip: {} or its .info not present", dict.display());
        return None;
    };
    Some(Dictionary::new(bytes, parse_info(&info).expect("info parses")).expect("valid"))
}

/// `Probe.esc`: printable ASCII as is, everything else as backslash-u code units.
fn esc(s: &str) -> String {
    let mut out = String::new();
    for unit in s.encode_utf16() {
        match u8::try_from(unit) {
            Ok(b) if (0x20..=0x7e).contains(&b) && b != b'\\' => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

fn esc_candidates(list: &[Candidate]) -> String {
    list.iter().fold(String::new(), |mut out, c| {
        let _ = write!(out, "\t{}/{}", esc(&c.word), c.distance);
        out
    })
}

fn esc_words(list: &[String]) -> String {
    list.iter().fold(String::new(), |mut out, w| {
        let _ = write!(out, "\t{}", esc(w));
        out
    })
}

/// What `Probe.java` prints for one dictionary, call for call; also the most arcs one search
/// visited and the most replacement variants one word expanded to.
fn probe(label: &str, dict: &Dictionary, ed: u32) -> (String, usize, usize) {
    let words: Vec<&str> = WORDS.lines().filter(|w| !w.is_empty()).collect();
    let mut out = format!("# dict {label} ed {ed}\n");
    let (mut work, mut variants) = (0, 0);
    let mut shared = Speller::new(dict, ed).expect("speller");
    for w in &words {
        let in_dict = u8::from(shared.is_in_dictionary(w));
        let misspelled = u8::from(shared.is_misspelled(w));
        let freq = shared.frequency(w);
        let _ = writeln!(out, "W\t{}\t{in_dict}\t{misspelled}\t{freq}", esc(w));
        let _ = writeln!(out, "S{}", esc_words(&shared.find_similar_words(w)));
        work = work.max(shared.last_search_work());
        let _ = writeln!(
            out,
            "R{}",
            esc_candidates(&shared.find_replacement_candidates(w))
        );
        work = work.max(shared.last_search_work());
        let _ = writeln!(out, "O{}", esc_words(&shared.replace_run_on_words(w)));
        variants = variants.max(shared.all_replacements(w).len());
    }
    for w in &words {
        let mut fresh = Speller::new(dict, ed).expect("speller");
        let _ = writeln!(
            out,
            "F{}",
            esc_candidates(&fresh.find_replacement_candidates(w))
        );
    }
    (out, work, variants)
}

/// Agreement of our output with the Java output, per `(dictionary, line kind)`, and the first
/// disagreements.
fn compare(ours: &str, java: &str) -> (Vec<(String, usize, usize)>, Vec<String>) {
    let mut tally: Vec<(String, usize, usize)> = Vec::new();
    let mut diffs = Vec::new();
    let mut header = String::new();
    let mut word = String::new();
    for (o, j) in ours.lines().zip(java.lines()) {
        if j.starts_with('#') {
            header = j.to_owned();
            continue;
        }
        let kind = j.get(..1).unwrap_or("");
        if kind == "W" {
            word = j.split('\t').nth(1).unwrap_or("").to_owned();
        }
        let key = format!("{header} {kind}");
        let at = tally
            .iter()
            .position(|(k, _, _)| *k == key)
            .unwrap_or_else(|| {
                tally.push((key, 0, 0));
                tally.len() - 1
            });
        tally[at].2 += 1;
        if o == j {
            tally[at].1 += 1;
        } else if diffs.len() < 20 {
            diffs.push(format!("{header} [{word}]\n  java: {j}\n  rust: {o}"));
        }
    }
    (tally, diffs)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// The port answers exactly as morfologik-speller 2.1.9 does on LanguageTool's English POS and
/// `en_US` speller dictionaries, for every call `tools/morfologik-probe/Probe.java` makes.
///
/// Needs `resources/en/{pos,speller-en-US}.{dict,info}` and the probe's output as
/// `resources/en/speller-probe-expected.txt` (recipe in `Probe.java`); skips without them.
#[test]
fn speller_matches_java() {
    let dir = resources_en();
    let expected_path = dir.join("speller-probe-expected.txt");
    let Ok(java) = std::fs::read_to_string(&expected_path) else {
        eprintln!("skip: {} not present", expected_path.display());
        return;
    };
    let (Some(pos), Some(us)) = (
        real_dictionary(&dir, "pos"),
        real_dictionary(&dir, "speller-en-US"),
    ) else {
        return;
    };
    assert_eq!(
        sha256_hex(java.as_bytes()),
        EXPECTED_SHA256.split_whitespace().next().unwrap_or(""),
        "{} is not the committed probe output: regenerate it with Probe.java",
        expected_path.display()
    );
    let mut ours = String::new();
    for (label, dict, ed) in [("pos", &pos, 1), ("en-US", &us, 1), ("en-US", &us, 2)] {
        ours.push_str(&probe(label, dict, ed).0);
    }
    assert_eq!(ours.lines().count(), java.lines().count(), "line count");
    let (tally, diffs) = compare(&ours, &java);
    for (key, agree, total) in &tally {
        eprintln!("{key}: {agree}/{total} identical");
    }
    assert_eq!(
        diffs,
        [] as [String; 0],
        "disagreements with the Java library"
    );
}

/// The most work one search did on the probe words, against [`super::SEARCH_BUDGET`] and
/// [`super::VARIANT_BUDGET`]. Sets both, with at least 16 times headroom.
#[test]
fn search_work_on_the_real_dictionaries() {
    let dir = resources_en();
    let (Some(pos), Some(us)) = (
        real_dictionary(&dir, "pos"),
        real_dictionary(&dir, "speller-en-US"),
    ) else {
        return;
    };
    let (mut work, mut variants) = (0, 0);
    for (label, dict, ed) in [("pos", &pos, 1), ("en-US", &us, 1), ("en-US", &us, 2)] {
        let (_, w, v) = probe(label, dict, ed);
        eprintln!("{label} ed {ed}: most arcs one search visited {w}, most variants {v}");
        work = work.max(w);
        variants = variants.max(v);
    }
    assert!(work * 16 <= super::SEARCH_BUDGET, "{work} arcs");
    assert!(
        variants * 16 <= super::VARIANT_BUDGET,
        "{variants} variants"
    );
}
