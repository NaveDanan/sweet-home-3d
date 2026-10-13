//! Sweet Home 3D content sources, multipart hashing, and digest validation.

mod content;
mod context;
mod digest;
mod manifest;

pub use content::{
    ContentError, ContentLocator, ContentReadLimits, ContentRef, ContentScope, ContentStream,
    EmbeddedContent, EmbeddedContentCache, EmbeddedContentEntry, SourceIdentity, file_url,
    jar_entry_url,
};
pub use context::{ContentLookup, HomeContentContext, LookupStatus};
pub use digest::{DeduplicatedContent, Sha1Digest, content_equal, deduplicate};
pub use manifest::{
    ContentDigestEntry, ContentDigestManifest, DigestEntryValidation, DigestManifestError,
    DigestValidation, DigestValidationStatus,
};
