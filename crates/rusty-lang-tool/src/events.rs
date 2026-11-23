//! Progress and events, reported through callbacks.

use std::sync::Arc;

/// Download progress of a load, summed over its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub language: String,
    /// Compressed bytes in so far (cache hits count as loaded).
    pub loaded: u64,
    pub total: u64,
}

/// Things worth knowing that do not fail an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckerEvent {
    /// A language became usable.
    Loaded { language: String },
    /// A source failed for a file; the next source is tried.
    SourceFailed {
        asset: String,
        /// Where the file was looked for.
        source: String,
        message: String,
    },
    /// The disk cache could not be written; the verified bytes are used anyway.
    CacheUnavailable { message: String },
}

/// Receives [`CheckerEvent`]s; may be called from download threads.
pub(crate) type EventSink = Arc<dyn Fn(&CheckerEvent) + Send + Sync>;
