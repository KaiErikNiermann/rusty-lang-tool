//! The one error type the crate returns.

use std::fmt;

/// Every way the checker can fail, as a closed set.
///
/// The same codes as the `rusty-lang-tool` npm package, minus the browser-only ones; the table in
/// The docs site's native API page (`/docs/using/native-api`) says when each one happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The options are malformed (no sources, a zero limit, an unparseable URL).
    InvalidOptions,
    /// No manifest location could be read.
    ManifestUnavailable,
    /// The manifest does not match the schema.
    ManifestInvalid,
    /// The language is not in the manifest, or not in the configured allow-list.
    UnknownLanguage,
    /// Every source failed for a file.
    ArtifactUnavailable,
    /// A file matched its hash but did not decode, or the engine rejected it.
    ArtifactInvalid,
    /// `check` before any `load`.
    NotLoaded,
    /// The text is longer than the configured limit.
    InputTooLarge,
    /// The caller's cancel token fired, or a newer load replaced this one.
    Cancelled,
}

impl ErrorKind {
    /// Whether trying the same call again can succeed (a network or host problem).
    #[must_use]
    pub fn is_retryable(self) -> bool {
        matches!(self, Self::ManifestUnavailable | Self::ArtifactUnavailable)
    }

    /// The kebab-case code the npm package uses for the same failure.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidOptions => "invalid-options",
            Self::ManifestUnavailable => "manifest-unavailable",
            Self::ManifestInvalid => "manifest-invalid",
            Self::UnknownLanguage => "unknown-language",
            Self::ArtifactUnavailable => "artifact-unavailable",
            Self::ArtifactInvalid => "artifact-invalid",
            Self::NotLoaded => "not-loaded",
            Self::InputTooLarge => "input-too-large",
            Self::Cancelled => "aborted",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A failure with its [`ErrorKind`] and a message saying what failed.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{kind}: {message}")]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// What kind of failure this is.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The message, without the kind.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Shorthand for `self.kind().is_retryable()`.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.kind.is_retryable()
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "the operation was cancelled")
    }
}

/// `Result` with this crate's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
