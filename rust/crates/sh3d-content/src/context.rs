use crate::{ContentDigestManifest, ContentRef, DigestManifestError, Sha1Digest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupStatus {
    Valid,
    Deduplicated,
    Missing,
    DigestMismatch {
        expected: Sha1Digest,
        actual: Sha1Digest,
    },
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentLookup {
    /// The source named by Home.xml.
    pub requested: ContentRef,
    /// The first equal valid source, or `requested` when it isn't deduplicated.
    pub resolved: ContentRef,
    pub status: LookupStatus,
}

/// Stateful counterpart of Java `HomeContentContext` without preferences-based
/// repair. It validates declared digests and deduplicates older archives that
/// have no `ContentDigests` entry.
#[derive(Debug)]
pub struct HomeContentContext {
    archive: PathBuf,
    manifest: Option<ContentDigestManifest>,
    valid_by_digest: BTreeMap<Sha1Digest, ContentRef>,
    invalid_contents: Vec<ContentRef>,
}

impl HomeContentContext {
    pub fn open(archive: impl Into<PathBuf>) -> Result<Self, DigestManifestError> {
        let archive = archive.into();
        let manifest = ContentDigestManifest::from_archive(&archive)?;
        Ok(Self {
            archive,
            manifest,
            valid_by_digest: BTreeMap::new(),
            invalid_contents: Vec::new(),
        })
    }

    pub fn archive(&self) -> &Path {
        &self.archive
    }

    pub fn manifest(&self) -> Option<&ContentDigestManifest> {
        self.manifest.as_ref()
    }

    pub fn lookup_content(&mut self, entry_name: &str) -> ContentLookup {
        let requested = ContentRef::home_entry(&self.archive, entry_name);
        let actual = match requested.sha1() {
            Ok(actual) => actual,
            Err(crate::ContentError::MissingZipEntry { .. }) => {
                self.invalid_contents.push(requested.clone());
                return ContentLookup {
                    requested: requested.clone(),
                    resolved: requested,
                    status: LookupStatus::Missing,
                };
            }
            Err(error) => {
                self.invalid_contents.push(requested.clone());
                return ContentLookup {
                    requested: requested.clone(),
                    resolved: requested,
                    status: LookupStatus::Unreadable(error.to_string()),
                };
            }
        };

        // Java checks already-seen valid content before consulting a digest
        // manifest, primarily to deduplicate homes written before version 4.4.
        if let Some(canonical) = self.valid_by_digest.get(&actual) {
            return ContentLookup {
                requested,
                resolved: canonical.clone(),
                status: LookupStatus::Deduplicated,
            };
        }

        if let Some(expected) = self
            .manifest
            .as_ref()
            .and_then(|manifest| manifest.digest_for(entry_name))
            && expected != actual
        {
            self.invalid_contents.push(requested.clone());
            return ContentLookup {
                requested: requested.clone(),
                resolved: requested,
                status: LookupStatus::DigestMismatch { expected, actual },
            };
        }

        self.valid_by_digest.insert(actual, requested.clone());
        ContentLookup {
            requested: requested.clone(),
            resolved: requested,
            status: LookupStatus::Valid,
        }
    }

    pub fn contains_checked_contents(&self) -> bool {
        self.manifest.is_some() && self.invalid_contents.is_empty()
    }

    pub fn contains_invalid_contents(&self) -> bool {
        !self.invalid_contents.is_empty()
    }

    pub fn invalid_contents(&self) -> &[ContentRef] {
        &self.invalid_contents
    }
}
