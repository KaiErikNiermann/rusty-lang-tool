//! Where artifacts are read from: a directory, or an http(s) host.

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{Error, ErrorKind, Result};

/// One place artifacts can come from. Sources are tried in order for every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactSource {
    /// A directory holding the compressed files under their asset names (a copy of a release).
    Dir(PathBuf),
    /// A base URL the asset name is appended to, or a template containing `{asset}`. Needs the
    /// `http` feature.
    Url(String),
}

const PLACEHOLDER: &str = "{asset}";

impl ArtifactSource {
    /// A URL source, checked for an http(s) scheme.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidOptions`] for anything but an `http://` or `https://` URL.
    pub fn url(url: impl Into<String>) -> Result<Self> {
        let url = url.into();
        if url.starts_with("https://") || url.starts_with("http://") {
            Ok(Self::Url(url))
        } else {
            Err(Error::new(
                ErrorKind::InvalidOptions,
                format!("source {url:?} is not an http(s) URL"),
            ))
        }
    }

    /// Where `asset` lives on this source, for messages.
    #[must_use]
    pub fn locate(&self, asset: &str) -> String {
        match self {
            Self::Dir(dir) => dir.join(asset).display().to_string(),
            Self::Url(u) if u.contains(PLACEHOLDER) => u.replace(PLACEHOLDER, asset),
            Self::Url(u) if u.ends_with('/') => format!("{u}{asset}"),
            Self::Url(u) => format!("{u}/{asset}"),
        }
    }

    /// Read `asset`, at most `limit` bytes; more than that is an error (the manifest says how big
    /// the file is, so a longer answer is wrong and is not read to the end).
    pub(crate) fn fetch(
        &self,
        asset: &str,
        limit: u64,
        cancel: &CancelToken,
        progress: &dyn Fn(u64),
    ) -> std::result::Result<Vec<u8>, String> {
        match self {
            Self::Dir(_) => {
                let path = self.locate(asset);
                let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
                read_capped(file, limit, cancel, progress)
            }
            Self::Url(_) => fetch_url(&self.locate(asset), limit, cancel, progress),
        }
    }
}

#[cfg(feature = "http")]
fn fetch_url(
    url: &str,
    limit: u64,
    cancel: &CancelToken,
    progress: &dyn Fn(u64),
) -> std::result::Result<Vec<u8>, String> {
    let response = ureq::get(url).call().map_err(|e| e.to_string())?;
    read_capped(response.into_body().into_reader(), limit, cancel, progress)
}

#[cfg(not(feature = "http"))]
fn fetch_url(
    url: &str,
    _limit: u64,
    _cancel: &CancelToken,
    _progress: &dyn Fn(u64),
) -> std::result::Result<Vec<u8>, String> {
    Err(format!("{url}: built without the `http` feature"))
}

/// Read `reader` to the end in chunks, reporting each chunk, stopping on cancel or past `limit`.
fn read_capped(
    mut reader: impl Read,
    limit: u64,
    cancel: &CancelToken,
    progress: &dyn Fn(u64),
) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(usize::try_from(limit).unwrap_or(0).min(1 << 26));
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() as u64 > limit {
            return Err(format!(
                "longer than the {limit} bytes the manifest records"
            ));
        }
        progress(n as u64);
    }
}

/// Cancels a load (or the wait before a retry) from another thread.
///
/// Clones share the flag. [`linked`](Self::linked) makes a token that is also cancelled by another.
#[derive(Debug, Clone)]
pub struct CancelToken {
    /// `flags[0]` is this token's own; the rest come from tokens it is linked to.
    flags: Vec<Arc<AtomicBool>>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self {
            flags: vec![Arc::new(AtomicBool::new(false))],
        }
    }

    /// Cancel this token, and every token linked to it.
    pub fn cancel(&self) {
        self.flags[0].store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flags.iter().any(|f| f.load(Ordering::SeqCst))
    }

    /// A new token, cancelled by its own `cancel`, by `self`'s, or by `other`'s.
    #[must_use]
    pub(crate) fn linked(&self, other: &Self) -> Self {
        let mut flags = vec![Arc::new(AtomicBool::new(false))];
        flags.extend(self.flags.iter().cloned());
        flags.extend(other.flags.iter().cloned());
        Self { flags }
    }

    /// `Err(Cancelled)` once cancelled.
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::cancelled())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_assets_on_each_kind_of_source() {
        let base = ArtifactSource::url("https://h/a/").expect("url");
        let no_slash = ArtifactSource::url("https://h/a").expect("url");
        let tpl = ArtifactSource::url("https://h/get?f={asset}&v=1").expect("url");
        assert_eq!(base.locate("x.gz"), "https://h/a/x.gz");
        assert_eq!(no_slash.locate("x.gz"), "https://h/a/x.gz");
        assert_eq!(tpl.locate("x.gz"), "https://h/get?f=x.gz&v=1");
        assert_eq!(
            ArtifactSource::url("ftp://h").map_err(|e| e.kind()),
            Err(ErrorKind::InvalidOptions)
        );
    }

    #[test]
    fn stops_reading_past_the_limit() {
        let data = vec![7u8; 1000];
        let none = CancelToken::new();
        assert_eq!(
            read_capped(&data[..], 1000, &none, &|_| {}).map(|v| v.len()),
            Ok(1000)
        );
        assert!(read_capped(&data[..], 999, &none, &|_| {}).is_err());
        none.cancel();
        assert_eq!(
            read_capped(&data[..], 1000, &none, &|_| {}),
            Err("cancelled".into())
        );
    }

    #[test]
    fn a_linked_token_follows_both_parents_but_not_the_reverse() {
        let (a, b) = (CancelToken::new(), CancelToken::new());
        let both = a.linked(&b);
        assert!(!both.is_cancelled());
        b.cancel();
        assert!(both.is_cancelled() && !a.is_cancelled());
        let child = a.linked(&CancelToken::new());
        child.cancel();
        assert!(!a.is_cancelled());
    }
}
