use crate::archive::replace_content_locator;
use crate::{HomeReadResult, Sh3dError};
use flate2::bufread::DeflateDecoder;
use sh3d_content::{ContentDigestManifest, Sha1Digest};
use sh3d_core::ContentProperty;
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{BufReader, Cursor, Read, Seek};
use zip::ZipArchive;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeReadLimits {
    pub max_archive_bytes: usize,
    pub max_entries: usize,
    pub max_entry_bytes: usize,
}

impl Default for HomeReadLimits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 512 * 1024 * 1024,
            max_entries: 100_000,
            max_entry_bytes: 256 * 1024 * 1024,
        }
    }
}

/// Catalog-independent hook matching Java's digest-based preference lookup.
///
/// Returned content is trusted to have the requested digest. The IO crate
/// deliberately doesn't depend on a catalog implementation or open external
/// resources behind this hook.
pub trait CatalogContentReplacement {
    fn replacement_for_digest(&self, digest: Sha1Digest) -> Option<ContentProperty>;
}

#[derive(Default)]
pub struct HomeReadOptions<'a> {
    pub limits: HomeReadLimits,
    pub catalog_replacement: Option<&'a dyn CatalogContentReplacement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveIssueKind {
    InvalidCentralDirectory,
    TruncatedZip,
    CorruptEntry,
    EntryTooLarge,
    EntryLimitExceeded,
    InvalidContentDigests,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveIssue {
    pub kind: ArchiveIssueKind,
    pub entry: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidContentReason {
    MissingEntry,
    CorruptEntry,
    DigestMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidContent {
    pub locator: String,
    pub reason: InvalidContentReason,
    pub expected_digest: Option<Sha1Digest>,
    pub actual_digest: Option<Sha1Digest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacedContent {
    pub original_locator: String,
    pub replacement: ContentProperty,
    pub digest: Sha1Digest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeRecovery {
    pub repaired: bool,
    pub archive_issues: Vec<ArchiveIssue>,
    pub replacements: Vec<ReplacedContent>,
}

#[derive(Debug)]
pub struct DamagedHomeError {
    pub partial: Box<HomeReadResult>,
    pub invalid_content: Vec<InvalidContent>,
}

impl fmt::Display for DamagedHomeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "damaged SH3D home contains {} invalid content reference(s)",
            self.invalid_content.len()
        )
    }
}

impl std::error::Error for DamagedHomeError {}

#[derive(Debug)]
pub struct UnrecoverableHomeError {
    pub archive_issues: Vec<ArchiveIssue>,
}

impl fmt::Display for UnrecoverableHomeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "SH3D archive has no readable Home.xml or Home entry"
        )
    }
}

impl std::error::Error for UnrecoverableHomeError {}

#[derive(Debug)]
pub(crate) struct CollectedArchive {
    entries: BTreeMap<String, Vec<u8>>,
    pub issues: Vec<ArchiveIssue>,
    pub structurally_damaged: bool,
}

impl CollectedArchive {
    pub fn entry(&self, name: &str) -> Option<&[u8]> {
        self.entries.get(name).map(Vec::as_slice)
    }
}

pub(crate) fn collect_archive(
    bytes: &[u8],
    limits: HomeReadLimits,
) -> Result<CollectedArchive, Sh3dError> {
    match ZipArchive::new(Cursor::new(bytes)) {
        Ok(mut archive) => {
            let mut collected = CollectedArchive {
                entries: BTreeMap::new(),
                issues: Vec::new(),
                structurally_damaged: false,
            };
            if archive.len() > limits.max_entries {
                collected.structurally_damaged = true;
                collected.issues.push(ArchiveIssue {
                    kind: ArchiveIssueKind::EntryLimitExceeded,
                    entry: None,
                    detail: format!(
                        "archive contains {} entries, limit is {}",
                        archive.len(),
                        limits.max_entries
                    ),
                });
            }
            for index in 0..archive.len().min(limits.max_entries) {
                let mut entry = match archive.by_index(index) {
                    Ok(entry) => entry,
                    Err(error) => {
                        collected.structurally_damaged = true;
                        collected.issues.push(ArchiveIssue {
                            kind: ArchiveIssueKind::CorruptEntry,
                            entry: None,
                            detail: error.to_string(),
                        });
                        continue;
                    }
                };
                let name = entry.name().to_owned();
                match read_entry_bounded(&mut entry, &name, limits.max_entry_bytes) {
                    Ok(bytes) => {
                        collected.entries.insert(name, bytes);
                    }
                    Err(issue) => {
                        collected.structurally_damaged = true;
                        collected.issues.push(issue);
                    }
                }
            }
            Ok(collected)
        }
        Err(error) => collect_streaming_archive(bytes, limits, error.to_string()),
    }
}

fn collect_streaming_archive(
    bytes: &[u8],
    limits: HomeReadLimits,
    central_error: String,
) -> Result<CollectedArchive, Sh3dError> {
    let mut collected = CollectedArchive {
        entries: BTreeMap::new(),
        issues: vec![ArchiveIssue {
            kind: ArchiveIssueKind::InvalidCentralDirectory,
            entry: None,
            detail: central_error,
        }],
        structurally_damaged: true,
    };
    let mut input = BufReader::new(Cursor::new(bytes));
    let mut entry_count = 0_usize;
    loop {
        if entry_count >= limits.max_entries {
            collected.issues.push(ArchiveIssue {
                kind: ArchiveIssueKind::EntryLimitExceeded,
                entry: None,
                detail: format!("entry count exceeds limit {}", limits.max_entries),
            });
            break;
        }
        let offset = input.stream_position()?;
        match read_local_entry(&mut input, limits.max_entry_bytes) {
            Ok(Some((name, entry_bytes))) => {
                entry_count += 1;
                collected.entries.insert(name, entry_bytes);
            }
            Ok(None) => break,
            Err(mut issue) => {
                issue.detail = format!("at byte {offset}: {}", issue.detail);
                collected.issues.push(issue);
                break;
            }
        }
    }
    Ok(collected)
}

fn read_local_entry(
    input: &mut BufReader<Cursor<&[u8]>>,
    max_entry_bytes: usize,
) -> Result<Option<(String, Vec<u8>)>, ArchiveIssue> {
    const LOCAL_HEADER: u32 = 0x0403_4B50;
    const CENTRAL_HEADER: u32 = 0x0201_4B50;
    const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4B50;
    const DATA_DESCRIPTOR: u32 = 0x0807_4B50;

    let signature = read_u32(input, None)?;
    if matches!(signature, CENTRAL_HEADER | END_OF_CENTRAL_DIRECTORY) {
        return Ok(None);
    }
    if signature != LOCAL_HEADER {
        return Err(ArchiveIssue {
            kind: ArchiveIssueKind::TruncatedZip,
            entry: None,
            detail: format!("invalid local-header signature 0x{signature:08X}"),
        });
    }

    let mut fixed = [0_u8; 26];
    input.read_exact(&mut fixed).map_err(|error| ArchiveIssue {
        kind: ArchiveIssueKind::TruncatedZip,
        entry: None,
        detail: format!("truncated local header: {error}"),
    })?;
    let flags = u16::from_le_bytes(fixed[2..4].try_into().unwrap());
    let method = u16::from_le_bytes(fixed[4..6].try_into().unwrap());
    let header_crc = u32::from_le_bytes(fixed[10..14].try_into().unwrap());
    let header_compressed_size = u32::from_le_bytes(fixed[14..18].try_into().unwrap());
    let header_uncompressed_size = u32::from_le_bytes(fixed[18..22].try_into().unwrap());
    let name_length = usize::from(u16::from_le_bytes(fixed[22..24].try_into().unwrap()));
    let extra_length = usize::from(u16::from_le_bytes(fixed[24..26].try_into().unwrap()));
    let mut name_bytes = vec![0_u8; name_length];
    input
        .read_exact(&mut name_bytes)
        .map_err(|error| ArchiveIssue {
            kind: ArchiveIssueKind::TruncatedZip,
            entry: None,
            detail: format!("truncated entry name: {error}"),
        })?;
    let name = String::from_utf8_lossy(&name_bytes).into_owned();
    let mut extra = vec![0_u8; extra_length];
    input.read_exact(&mut extra).map_err(|error| ArchiveIssue {
        kind: ArchiveIssueKind::TruncatedZip,
        entry: Some(name.clone()),
        detail: format!("truncated extra data: {error}"),
    })?;
    if flags & 1 != 0 {
        return Err(ArchiveIssue {
            kind: ArchiveIssueKind::CorruptEntry,
            entry: Some(name),
            detail: "encrypted entries aren't supported during salvage".to_owned(),
        });
    }

    let has_descriptor = flags & 8 != 0;
    let (bytes, expected_crc, expected_uncompressed_size) = if has_descriptor {
        if method != 8 {
            return Err(ArchiveIssue {
                kind: ArchiveIssueKind::CorruptEntry,
                entry: Some(name),
                detail: format!(
                    "compression method {method} with a data descriptor can't be safely salvaged"
                ),
            });
        }
        let data_start = input.stream_position().map_err(|error| ArchiveIssue {
            kind: ArchiveIssueKind::TruncatedZip,
            entry: Some(name.clone()),
            detail: error.to_string(),
        })?;
        let bytes = read_deflated_bounded(input, &name, max_entry_bytes)?;
        let data_end = input.stream_position().map_err(|error| ArchiveIssue {
            kind: ArchiveIssueKind::TruncatedZip,
            entry: Some(name.clone()),
            detail: error.to_string(),
        })?;
        let first = read_u32(input, Some(&name))?;
        let (crc, compressed, uncompressed) = if first == DATA_DESCRIPTOR {
            (
                read_u32(input, Some(&name))?,
                read_u32(input, Some(&name))?,
                read_u32(input, Some(&name))?,
            )
        } else {
            (
                first,
                read_u32(input, Some(&name))?,
                read_u32(input, Some(&name))?,
            )
        };
        let consumed = u32::try_from(data_end.saturating_sub(data_start)).unwrap_or(u32::MAX);
        if consumed != compressed {
            return Err(ArchiveIssue {
                kind: ArchiveIssueKind::CorruptEntry,
                entry: Some(name),
                detail: format!(
                    "data descriptor declares {compressed} compressed bytes, decoded {consumed}"
                ),
            });
        }
        (bytes, crc, uncompressed)
    } else {
        let compressed_size = usize::try_from(header_compressed_size).unwrap();
        let mut compressed = vec![0_u8; compressed_size];
        input
            .read_exact(&mut compressed)
            .map_err(|error| ArchiveIssue {
                kind: ArchiveIssueKind::CorruptEntry,
                entry: Some(name.clone()),
                detail: format!("truncated compressed data: {error}"),
            })?;
        let bytes = match method {
            0 if compressed.len() <= max_entry_bytes => compressed,
            0 => {
                return Err(ArchiveIssue {
                    kind: ArchiveIssueKind::EntryTooLarge,
                    entry: Some(name),
                    detail: format!("entry exceeds {max_entry_bytes} bytes"),
                });
            }
            8 => read_deflated_bounded(
                &mut BufReader::new(Cursor::new(compressed)),
                &name,
                max_entry_bytes,
            )?,
            _ => {
                return Err(ArchiveIssue {
                    kind: ArchiveIssueKind::CorruptEntry,
                    entry: Some(name),
                    detail: format!("unsupported compression method {method}"),
                });
            }
        };
        (bytes, header_crc, header_uncompressed_size)
    };

    if bytes.len() != usize::try_from(expected_uncompressed_size).unwrap() {
        return Err(ArchiveIssue {
            kind: ArchiveIssueKind::CorruptEntry,
            entry: Some(name),
            detail: format!(
                "entry declares {expected_uncompressed_size} bytes, decoded {}",
                bytes.len()
            ),
        });
    }
    let actual_crc = crc32fast::hash(&bytes);
    if actual_crc != expected_crc {
        return Err(ArchiveIssue {
            kind: ArchiveIssueKind::CorruptEntry,
            entry: Some(name),
            detail: format!("CRC mismatch: expected {expected_crc:08X}, found {actual_crc:08X}"),
        });
    }
    Ok(Some((name, bytes)))
}

fn read_deflated_bounded<R: std::io::BufRead>(
    input: &mut R,
    name: &str,
    max_entry_bytes: usize,
) -> Result<Vec<u8>, ArchiveIssue> {
    let mut bytes = Vec::new();
    DeflateDecoder::new(input)
        .take((max_entry_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| ArchiveIssue {
            kind: ArchiveIssueKind::CorruptEntry,
            entry: Some(name.to_owned()),
            detail: error.to_string(),
        })?;
    if bytes.len() > max_entry_bytes {
        Err(ArchiveIssue {
            kind: ArchiveIssueKind::EntryTooLarge,
            entry: Some(name.to_owned()),
            detail: format!("entry exceeds {max_entry_bytes} bytes"),
        })
    } else {
        Ok(bytes)
    }
}

fn read_u32(input: &mut impl Read, entry: Option<&str>) -> Result<u32, ArchiveIssue> {
    let mut bytes = [0_u8; 4];
    input.read_exact(&mut bytes).map_err(|error| ArchiveIssue {
        kind: ArchiveIssueKind::TruncatedZip,
        entry: entry.map(str::to_owned),
        detail: error.to_string(),
    })?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_entry_bounded(
    entry: &mut impl Read,
    name: &str,
    max_entry_bytes: usize,
) -> Result<Vec<u8>, ArchiveIssue> {
    let mut bytes = Vec::new();
    match entry
        .take((max_entry_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
    {
        Ok(_) if bytes.len() <= max_entry_bytes => Ok(bytes),
        Ok(_) => Err(ArchiveIssue {
            kind: ArchiveIssueKind::EntryTooLarge,
            entry: Some(name.to_owned()),
            detail: format!("entry exceeds {max_entry_bytes} bytes"),
        }),
        Err(error) => Err(ArchiveIssue {
            kind: ArchiveIssueKind::CorruptEntry,
            entry: Some(name.to_owned()),
            detail: error.to_string(),
        }),
    }
}

pub(crate) fn validate_and_repair_content(
    mut result: HomeReadResult,
    archive: &CollectedArchive,
    replacement_provider: Option<&dyn CatalogContentReplacement>,
) -> Result<HomeReadResult, Sh3dError> {
    let mut recovery = HomeRecovery {
        repaired: false,
        archive_issues: archive.issues.clone(),
        replacements: Vec::new(),
    };
    let manifest = match archive.entry("ContentDigests") {
        Some(bytes) => match ContentDigestManifest::parse(Cursor::new(bytes)) {
            Ok(manifest) => Some(manifest),
            Err(error) => {
                recovery.archive_issues.push(ArchiveIssue {
                    kind: ArchiveIssueKind::InvalidContentDigests,
                    entry: Some("ContentDigests".to_owned()),
                    detail: error.to_string(),
                });
                None
            }
        },
        None => None,
    };

    let mut invalid_content = Vec::new();
    let mut encountered_invalid_content = false;
    for locator in result.content_lookups.clone() {
        if sh3d_core::is_quarantined_asset_locator(&locator) {
            continue;
        }
        let expected = manifest
            .as_ref()
            .and_then(|manifest| manifest.digest_for(&locator));
        let validation = validate_locator(archive, &locator, expected);
        if let Err(invalid) = validation {
            encountered_invalid_content = true;
            if let (Some(provider), Some(digest)) = (replacement_provider, invalid.expected_digest)
                && let Some(replacement) = provider.replacement_for_digest(digest)
            {
                replace_content_locator(&mut result.home, &locator, &replacement);
                recovery.replacements.push(ReplacedContent {
                    original_locator: locator,
                    replacement,
                    digest,
                });
            } else {
                invalid_content.push(invalid);
            }
        }
    }

    let checked_contents = manifest.is_some() && invalid_content.is_empty();
    let damaged = archive.structurally_damaged || encountered_invalid_content;
    recovery.repaired = damaged && checked_contents;
    result.recovery = recovery;
    if !invalid_content.is_empty() || archive.structurally_damaged && !checked_contents {
        Err(DamagedHomeError {
            partial: Box::new(result),
            invalid_content,
        }
        .into())
    } else {
        Ok(result)
    }
}

fn validate_locator(
    archive: &CollectedArchive,
    locator: &str,
    expected: Option<Sha1Digest>,
) -> Result<Sha1Digest, InvalidContent> {
    let Some(selected) = archive.entry(locator) else {
        let reason = if archive
            .issues
            .iter()
            .any(|issue| issue.entry.as_deref() == Some(locator))
        {
            InvalidContentReason::CorruptEntry
        } else {
            InvalidContentReason::MissingEntry
        };
        return Err(InvalidContent {
            locator: locator.to_owned(),
            reason,
            expected_digest: expected,
            actual_digest: None,
        });
    };

    let actual = if let Some(index) = locator.find('/').filter(|index| *index > 0) {
        let prefix = &locator[..=index];
        let mut names = archive
            .entries
            .keys()
            .filter(|name| {
                name.starts_with(prefix) && name.as_str() != prefix && is_significant(name)
            })
            .collect::<Vec<_>>();
        names.sort_by(|left, right| java_string_cmp(left, right));
        let mut hasher = Sha1::new();
        for name in names {
            hasher.update(&archive.entries[name]);
        }
        Sha1Digest::from_bytes(hasher.finalize().into())
    } else {
        Sha1Digest::of_reader(Cursor::new(selected)).map_err(|_| InvalidContent {
            locator: locator.to_owned(),
            reason: InvalidContentReason::CorruptEntry,
            expected_digest: expected,
            actual_digest: None,
        })?
    };

    if expected.is_some_and(|expected| expected != actual) {
        Err(InvalidContent {
            locator: locator.to_owned(),
            reason: InvalidContentReason::DigestMismatch,
            expected_digest: expected,
            actual_digest: Some(actual),
        })
    } else {
        Ok(actual)
    }
}

fn is_significant(name: &str) -> bool {
    let uppercase = name.to_uppercase();
    uppercase != "LICENSE.TXT" && !uppercase.ends_with("/LICENSE.TXT")
}

fn java_string_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HomeSource, Sh3dError, read_home, read_home_with_options};
    use sh3d_core::{Home, HomePieceOfFurniture, ObjectId};
    use std::fs::File;
    use std::io::{Error, ErrorKind, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn damaged_fixture(name: &str) -> PathBuf {
        repository_root().join(format!(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/{name}"
        ))
    }

    #[test]
    fn official_damaged_fixtures_match_java_invalid_content_counts() {
        for (name, expected) in [
            ("damagedHomeWithContentDigests.sh3d", 5),
            (
                "damagedHomeInValidZipWithContentDigestsAndNoContent.sh3d",
                9,
            ),
        ] {
            let error = read_home(File::open(damaged_fixture(name)).unwrap()).unwrap_err();
            let Sh3dError::DamagedHome(error) = error else {
                panic!("{name} didn't produce damaged-home diagnostics: {error}");
            };
            assert_eq!(error.invalid_content.len(), expected, "{name}");
            assert_eq!(error.partial.source, HomeSource::Sh3dArchiveBinary);
            assert_eq!(error.partial.home.furniture.len(), 5);
            if expected == 5 {
                assert!(error.partial.recovery.archive_issues.iter().any(|issue| {
                    matches!(
                        issue.kind,
                        ArchiveIssueKind::InvalidCentralDirectory | ArchiveIssueKind::TruncatedZip
                    )
                }));
            }
        }

        let source = std::fs::read_to_string(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/HomeFileRecorderTest.java",
        ))
        .unwrap();
        assert!(
            source.contains("damagedHomeWithContentDigests.sh3d\").toURI()).getAbsolutePath(), 5")
        );
        assert!(source.contains("damagedHomeInValidZipWithContentDigestsAndNoContent.sh3d\").toURI()).getAbsolutePath(), 9"));
    }

    struct ReplacementProvider;

    impl CatalogContentReplacement for ReplacementProvider {
        fn replacement_for_digest(&self, digest: Sha1Digest) -> Option<ContentProperty> {
            Some(ContentProperty(format!("catalog:{digest}")))
        }
    }

    #[test]
    fn digest_hook_repairs_all_missing_official_content() {
        let options = HomeReadOptions {
            catalog_replacement: Some(&ReplacementProvider),
            ..HomeReadOptions::default()
        };
        let result = read_home_with_options(
            File::open(damaged_fixture(
                "damagedHomeInValidZipWithContentDigestsAndNoContent.sh3d",
            ))
            .unwrap(),
            &options,
        )
        .unwrap();
        assert!(result.recovery.repaired);
        assert_eq!(result.recovery.replacements.len(), 9);
        assert!(
            crate::archive::referenced_content_locators(&result.home)
                .iter()
                .all(|locator| locator.starts_with("catalog:"))
        );
    }

    #[test]
    fn missing_corrupt_and_digest_mismatch_are_distinguished() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new(ObjectId::from("piece"), "Piece", 1.0, 1.0, 1.0);
        piece.model = Some(ContentProperty("0".to_owned()));
        home.furniture.push(piece);
        let result = HomeReadResult {
            home,
            source: HomeSource::Sh3dArchiveXml,
            compatibility: Default::default(),
            recovery: Default::default(),
            content_lookups: vec!["0".to_owned()],
            asset_licence_manifest: None,
        };

        let missing = CollectedArchive {
            entries: BTreeMap::new(),
            issues: Vec::new(),
            structurally_damaged: false,
        };
        let Sh3dError::DamagedHome(error) =
            validate_and_repair_content(result.clone(), &missing, None).unwrap_err()
        else {
            panic!("missing content wasn't reported as a damaged home");
        };
        assert_eq!(
            error.invalid_content[0].reason,
            InvalidContentReason::MissingEntry
        );

        let corrupt = CollectedArchive {
            entries: BTreeMap::new(),
            issues: vec![ArchiveIssue {
                kind: ArchiveIssueKind::CorruptEntry,
                entry: Some("0".to_owned()),
                detail: "CRC mismatch".to_owned(),
            }],
            structurally_damaged: true,
        };
        let Sh3dError::DamagedHome(error) =
            validate_and_repair_content(result.clone(), &corrupt, None).unwrap_err()
        else {
            panic!("corrupt content wasn't reported as a damaged home");
        };
        assert_eq!(
            error.invalid_content[0].reason,
            InvalidContentReason::CorruptEntry
        );

        let expected = Sha1Digest::of_reader(Cursor::new(b"expected")).unwrap();
        let manifest = format!(
            "ContentDigests-Version: 1.0\n\nName: 0\nSHA-1-Digest: {}\n",
            expected.to_base64()
        );
        let mismatch = CollectedArchive {
            entries: BTreeMap::from([
                ("0".to_owned(), b"actual".to_vec()),
                ("ContentDigests".to_owned(), manifest.into_bytes()),
            ]),
            issues: Vec::new(),
            structurally_damaged: false,
        };
        let Sh3dError::DamagedHome(error) =
            validate_and_repair_content(result, &mismatch, None).unwrap_err()
        else {
            panic!("digest mismatch wasn't reported as a damaged home");
        };
        assert_eq!(
            error.invalid_content[0].reason,
            InvalidContentReason::DigestMismatch
        );
        assert_eq!(error.invalid_content[0].expected_digest, Some(expected));
        assert!(error.invalid_content[0].actual_digest.is_some());
    }

    struct InterruptedReader;

    impl Read for InterruptedReader {
        fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
            Err(Error::new(ErrorKind::Interrupted, "cancelled"))
        }
    }

    impl Seek for InterruptedReader {
        fn seek(&mut self, _position: SeekFrom) -> std::io::Result<u64> {
            Ok(0)
        }
    }

    #[test]
    fn interrupted_reads_use_recorder_semantics_and_input_is_bounded() {
        assert!(matches!(
            read_home(InterruptedReader),
            Err(Sh3dError::Interrupted)
        ));
        let options = HomeReadOptions {
            limits: HomeReadLimits {
                max_archive_bytes: 3,
                ..HomeReadLimits::default()
            },
            catalog_replacement: None,
        };
        assert!(matches!(
            read_home_with_options(Cursor::new(b"<home/>"), &options),
            Err(Sh3dError::InputTooLarge { limit: 3 })
        ));
    }

    #[test]
    fn archive_entry_count_and_size_are_bounded() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("Home.xml", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"<home version='7400'/>").unwrap();
        writer
            .start_file("extra", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"extra").unwrap();
        let bytes = writer.finish().unwrap().into_inner();

        let count_options = HomeReadOptions {
            limits: HomeReadLimits {
                max_entries: 1,
                ..HomeReadLimits::default()
            },
            catalog_replacement: None,
        };
        let Sh3dError::DamagedHome(error) =
            read_home_with_options(Cursor::new(&bytes), &count_options).unwrap_err()
        else {
            panic!("entry-count overflow didn't return the readable partial home");
        };
        assert!(
            error
                .partial
                .recovery
                .archive_issues
                .iter()
                .any(|issue| { issue.kind == ArchiveIssueKind::EntryLimitExceeded })
        );

        let size_options = HomeReadOptions {
            limits: HomeReadLimits {
                max_entry_bytes: 8,
                ..HomeReadLimits::default()
            },
            catalog_replacement: None,
        };
        let Sh3dError::UnrecoverableHome(error) =
            read_home_with_options(Cursor::new(bytes), &size_options).unwrap_err()
        else {
            panic!("oversized sole home entry wasn't rejected as unrecoverable");
        };
        assert!(error.archive_issues.iter().any(|issue| {
            issue.kind == ArchiveIssueKind::EntryTooLarge
                && issue.entry.as_deref() == Some("Home.xml")
        }));
    }
}
