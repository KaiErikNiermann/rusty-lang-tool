//! Store tests on a made-up language whose files are small byte strings, served from directories.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;
use crate::manifest::LanguageEntry;

struct Fixture {
    manifest: Manifest,
    /// `asset name -> compressed bytes`.
    bodies: BTreeMap<String, Vec<u8>>,
}

fn gz(raw: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(raw).expect("compress");
    e.finish().expect("compress")
}

fn fixture() -> Fixture {
    let mut bodies = BTreeMap::new();
    let mut make = |asset: &str, raw: &str| {
        let body = gz(raw.as_bytes());
        let a = Artifact {
            gzip: Variant {
                asset: asset.into(),
                sha256: sha256_hex(&body),
                bytes: body.len() as u64,
            },
            brotli: None,
            raw_bytes: raw.len() as u64,
        };
        bodies.insert(asset.to_owned(), body);
        a
    };
    let shared = BTreeMap::from([(SEGMENT_SRX.to_owned(), make("segment.srx.gz", "<srx/>"))]);
    let files = BTreeMap::from([
        (
            "tagger.rkyv".to_owned(),
            make("xx-tagger.rkyv.gz", "tagger"),
        ),
        (
            "grammar.rkyv".to_owned(),
            make("xx-grammar.rkyv.gz", "grammar"),
        ),
    ]);
    let manifest = Manifest {
        schema_version: 2,
        lt_version: "test".into(),
        shared,
        languages: BTreeMap::from([(
            "xx".to_owned(),
            LanguageEntry {
                label: "Test".into(),
                total_bytes: 0,
                files,
            },
        )]),
    };
    Fixture { manifest, bodies }
}

/// A directory serving the fixture's files, each changed by `f` (`None`: absent).
fn serve(dir: &Path, fx: &Fixture, f: impl Fn(&[u8]) -> Option<Vec<u8>>) -> ArtifactSource {
    std::fs::create_dir_all(dir).expect("mkdir");
    for (asset, body) in &fx.bodies {
        if let Some(b) = f(body) {
            std::fs::write(dir.join(asset), b).expect("write");
        }
    }
    ArtifactSource::Dir(dir.to_owned())
}

fn store(
    fx: &Fixture,
    sources: Vec<ArtifactSource>,
    cache: Option<&Path>,
) -> (Store, Arc<Mutex<Vec<CheckerEvent>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let s = Store {
        manifest: Arc::new(fx.manifest.clone()),
        sources,
        attempts: 2,
        cache_dir: cache.map(Path::to_owned),
        codec: Codec::Gzip,
        events: Arc::new(move |e: &CheckerEvent| sink.lock().expect("lock").push(e.clone())),
        backoff: |_| Duration::ZERO,
    };
    (s, seen)
}

fn load(s: &Store) -> Result<LanguageBytes> {
    s.language("xx", &CancelToken::new(), &|_| {})
}

#[test]
fn downloads_verifies_and_inflates_every_file() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let (s, _) = store(
        &fx,
        vec![serve(&tmp.path().join("a"), &fx, |b| Some(b.to_vec()))],
        None,
    );
    let b = load(&s).expect("loads");
    assert_eq!(
        (b.segment_srx.as_str(), &b.tagger[..], &b.grammar[..]),
        ("<srx/>", &b"tagger"[..], &b"grammar"[..])
    );
    assert_eq!(b.disambig, Vec::<u8>::new());
}

#[test]
fn falls_back_past_missing_and_corrupt_sources() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let missing = serve(&tmp.path().join("missing"), &fx, |_| None);
    let corrupt = serve(&tmp.path().join("corrupt"), &fx, |b| {
        Some(b.iter().map(|x| x ^ 0xff).collect())
    });
    let good = serve(&tmp.path().join("good"), &fx, |b| Some(b.to_vec()));
    let (s, seen) = store(&fx, vec![missing, corrupt, good], None);
    assert_eq!(load(&s).expect("loads").tagger, b"tagger");
    let failed = seen
        .lock()
        .expect("lock")
        .iter()
        .filter(|e| matches!(e, CheckerEvent::SourceFailed { .. }))
        .count();
    assert_eq!(failed, 6, "two failing sources for each of three files");
}

#[test]
fn fails_with_artifact_unavailable_when_no_source_has_a_file() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let (s, _) = store(&fx, vec![serve(&tmp.path().join("a"), &fx, |_| None)], None);
    let err = load(&s).expect_err("fails");
    assert_eq!(
        (err.kind(), err.is_retryable()),
        (ErrorKind::ArtifactUnavailable, true)
    );
}

#[test]
fn refuses_a_file_longer_than_the_manifest_says() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let (s, seen) = store(
        &fx,
        vec![serve(&tmp.path().join("a"), &fx, |b| {
            Some([b, &[0u8; 64][..]].concat())
        })],
        None,
    );
    assert_eq!(
        load(&s).map(|_| ()).map_err(|e| e.kind()),
        Err(ErrorKind::ArtifactUnavailable)
    );
    let longer = seen.lock().expect("lock").iter().any(
        |e| matches!(e, CheckerEvent::SourceFailed { message, .. } if message.contains("longer")),
    );
    assert!(longer);
}

#[test]
fn serves_from_the_cache_and_refetches_a_changed_entry() {
    let tmp = tempfile::tempdir().expect("tmp");
    let cache = tmp.path().join("cache");
    let fx = fixture();
    let (s, _) = store(
        &fx,
        vec![serve(&tmp.path().join("a"), &fx, |b| Some(b.to_vec()))],
        Some(&cache),
    );
    load(&s).expect("first load");

    // No source at all: everything must come from the cache.
    let (offline, _) = store(
        &fx,
        vec![ArtifactSource::Dir(tmp.path().join("nowhere"))],
        Some(&cache),
    );
    assert_eq!(load(&offline).expect("cached").grammar, b"grammar");

    // A tampered cache entry is noticed, deleted and fetched again.
    let tagger = &fx.manifest.languages["xx"].files["tagger.rkyv"].gzip;
    std::fs::write(cache.join(&tagger.sha256), b"tampered").expect("tamper");
    assert_eq!(
        load(&offline).map(|_| ()).map_err(|e| e.kind()),
        Err(ErrorKind::ArtifactUnavailable)
    );
    assert!(!cache.join(&tagger.sha256).exists());
    assert_eq!(load(&s).expect("refetched").tagger, b"tagger");
}

#[test]
fn stops_when_cancelled() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let (s, _) = store(
        &fx,
        vec![serve(&tmp.path().join("a"), &fx, |b| Some(b.to_vec()))],
        None,
    );
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = s.language("xx", &cancel, &|_| {}).expect_err("cancelled");
    assert_eq!(err.kind(), ErrorKind::Cancelled);
}

#[test]
fn reports_progress_up_to_the_total() {
    let tmp = tempfile::tempdir().expect("tmp");
    let fx = fixture();
    let (s, _) = store(
        &fx,
        vec![serve(&tmp.path().join("a"), &fx, |b| Some(b.to_vec()))],
        None,
    );
    let last = Mutex::new(None);
    // Files finish on several threads, so keep the furthest report rather than the last one.
    s.language("xx", &CancelToken::new(), &|p| {
        let mut last = last.lock().expect("lock");
        if last
            .as_ref()
            .is_none_or(|l: &Progress| p.loaded >= l.loaded)
        {
            *last = Some(p);
        }
    })
    .expect("loads");
    let p = last.into_inner().expect("lock").expect("progress reported");
    assert_eq!(p.loaded, p.total);
    assert!(p.total > 0);
}
