use crate::{ContentError, ContentRef, Sha1Digest};
use base64::Engine;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Error)]
pub enum DigestManifestError {
    #[error("failed reading ContentDigests: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid SH3D archive: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("unsupported or missing ContentDigests-Version header: {0:?}")]
    UnsupportedVersion(String),
    #[error("SHA-1-Digest appeared without a preceding Name")]
    MissingEntryName,
    #[error("Name {0:?} isn't followed by SHA-1-Digest")]
    MissingDigest(String),
    #[error("invalid Base64 SHA-1 digest for {name:?}: {value:?}")]
    InvalidBase64 { name: String, value: String },
    #[error("digest for {name:?} has {actual} bytes; SHA-1 requires 20")]
    InvalidDigestLength { name: String, actual: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentDigestEntry {
    pub name: String,
    pub digest: Sha1Digest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentDigestManifest {
    pub version: String,
    pub entries: Vec<ContentDigestEntry>,
}

impl ContentDigestManifest {
    pub fn parse(reader: impl Read) -> Result<Self, DigestManifestError> {
        let mut lines = BufReader::new(reader).lines();
        let header = lines.next().transpose()?.unwrap_or_default();
        let trimmed = header.trim();
        let Some(version) = trimmed.strip_prefix("ContentDigests-Version:") else {
            return Err(DigestManifestError::UnsupportedVersion(header));
        };
        let version = version.trim().to_owned();
        if !version.starts_with('1') {
            return Err(DigestManifestError::UnsupportedVersion(header));
        }

        let mut entries = Vec::new();
        let mut pending_name: Option<String> = None;
        for line in lines {
            let line = line?;
            if let Some(name) = line.strip_prefix("Name:") {
                if let Some(previous) = pending_name.replace(name.trim().to_owned()) {
                    return Err(DigestManifestError::MissingDigest(previous));
                }
            } else if let Some(value) = line.strip_prefix("SHA-1-Digest:") {
                let name = pending_name
                    .take()
                    .ok_or(DigestManifestError::MissingEntryName)?;
                let value = value.trim();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(value)
                    .map_err(|_| DigestManifestError::InvalidBase64 {
                        name: name.clone(),
                        value: value.to_owned(),
                    })?;
                let digest = Sha1Digest::try_from_slice(&bytes).ok_or(
                    DigestManifestError::InvalidDigestLength {
                        name: name.clone(),
                        actual: bytes.len(),
                    },
                )?;
                entries.push(ContentDigestEntry { name, digest });
            }
        }
        if let Some(name) = pending_name {
            return Err(DigestManifestError::MissingDigest(name));
        }
        Ok(Self { version, entries })
    }

    pub fn from_archive(path: impl AsRef<Path>) -> Result<Option<Self>, DigestManifestError> {
        let path = path.as_ref();
        match ZipArchive::new(File::open(path)?) {
            Ok(mut archive) => match archive.by_name("ContentDigests") {
                Ok(entry) => Self::parse(entry).map(Some),
                Err(zip::result::ZipError::FileNotFound) => Ok(None),
                Err(error) => Err(error.into()),
            },
            // `DefaultHomeInputStream` also scans local headers when the
            // central directory is damaged. This fallback retains access to
            // ContentDigests for the same salvage workflow.
            Err(zip::result::ZipError::InvalidArchive(_)) => {
                let mut input = BufReader::new(File::open(path)?);
                while let Some(mut entry) = zip::read::read_zipfile_from_stream(&mut input)? {
                    if entry.name() == "ContentDigests" {
                        return Self::parse(entry).map(Some);
                    }
                    std::io::copy(&mut entry, &mut std::io::sink())?;
                }
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Returns the last digest for a name, matching Java `Map.put` behavior if
    /// a malformed manifest repeats an entry.
    pub fn digest_for(&self, name: &str) -> Option<Sha1Digest> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.name == name)
            .map(|entry| entry.digest)
    }

    pub fn validate_archive(&self, path: impl AsRef<Path>) -> DigestValidation {
        let path = path.as_ref();
        let entries = self
            .entries
            .iter()
            .map(|entry| {
                let content = ContentRef::home_entry(path, &entry.name);
                let status = match content.sha1() {
                    Ok(actual) if actual == entry.digest => DigestValidationStatus::Valid,
                    Ok(actual) => DigestValidationStatus::Mismatch {
                        expected: entry.digest,
                        actual,
                    },
                    Err(ContentError::MissingZipEntry { .. }) => DigestValidationStatus::Missing,
                    Err(error) => DigestValidationStatus::Unreadable(error.to_string()),
                };
                DigestEntryValidation {
                    name: entry.name.clone(),
                    status,
                }
            })
            .collect();
        DigestValidation { entries }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigestValidationStatus {
    Valid,
    Missing,
    Mismatch {
        expected: Sha1Digest,
        actual: Sha1Digest,
    },
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestEntryValidation {
    pub name: String,
    pub status: DigestValidationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestValidation {
    pub entries: Vec<DigestEntryValidation>,
}

impl DigestValidation {
    pub fn is_valid(&self) -> bool {
        self.entries
            .iter()
            .all(|entry| entry.status == DigestValidationStatus::Valid)
    }

    pub fn invalid_entries(&self) -> impl Iterator<Item = &DigestEntryValidation> {
        self.entries
            .iter()
            .filter(|entry| entry.status != DigestValidationStatus::Valid)
    }
}
