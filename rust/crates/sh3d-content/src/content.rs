use crate::Sha1Digest;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use sha1::{Digest, Sha1};
use std::fs::File;
use std::hash::Hash;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use thiserror::Error;
use url::Url;
use zip::ZipArchive;

/// Characters `java.net.URL` keeps out of a `jar:` entry path. `/` stays
/// literal because it separates the entry's own path segments.
const JAR_ENTRY_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Formats the `file:` URL for a filesystem path. Unlike hand-built strings it
/// drops Windows verbatim (`\\?\`) prefixes and percent-encodes the path, so
/// the result can be read back by [`ContentRef::parse_url`].
pub fn file_url(path: impl AsRef<Path>) -> Result<String, ContentError> {
    let path = path.as_ref();
    Url::from_file_path(path)
        .map(|url| url.to_string())
        .map_err(|()| ContentError::InvalidUrl(path.to_string_lossy().into_owned()))
}

/// Formats the `jar:file:...!/entry` URL that addresses one entry of a ZIP or
/// JAR archive, exactly as [`ContentRef::parse_url`] expects to read it back.
pub fn jar_entry_url(archive: impl AsRef<Path>, entry: &str) -> Result<String, ContentError> {
    let archive = file_url(archive)?;
    let entry = utf8_percent_encode(entry.trim_start_matches('/'), JAR_ENTRY_ENCODE_SET);
    Ok(format!("jar:{archive}!/{entry}"))
}

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("failed to access content: {0}")]
    Io(#[from] io::Error),
    #[error("invalid ZIP content: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("invalid content URL {0:?}")]
    InvalidUrl(String),
    #[error("URL scheme {scheme:?} isn't supported by the local content layer: {url}")]
    UnsupportedUrlScheme { scheme: String, url: String },
    #[error("ZIP entry {entry:?} doesn't exist in {archive}")]
    MissingZipEntry { archive: PathBuf, entry: String },
    #[error("scope {scope:?} isn't valid for {locator:?}")]
    InvalidScope {
        locator: ContentLocator,
        scope: ContentScope,
    },
    #[error("content {kind} limit exceeded: {actual} > {limit}")]
    Limit {
        kind: &'static str,
        limit: u64,
        actual: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentReadLimits {
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for ContentReadLimits {
    fn default() -> Self {
        Self {
            max_entries: 16_384,
            max_entry_bytes: 256 * 1024 * 1024,
            max_total_bytes: 512 * 1024 * 1024,
        }
    }
}

/// Where the bytes addressed by a content object originate.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentLocator {
    File(PathBuf),
    Url(Url),
    ZipEntry { archive: PathBuf, entry: String },
}

/// Rules used by Java's concrete `URLContent` subclasses for logical size and
/// digest. Opening always returns only the selected file or ZIP entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContentScope {
    /// `SimpleURLContent` and ordinary non-ZIP content.
    Single,
    /// An ordinary non-simple ZIP `URLContent`: all entries participate.
    WholeArchive,
    /// `HomeURLContent`: the first path segment participates when present.
    HomeTopLevelDirectory,
    /// Multipart `ResourceURLContent`: siblings in the containing directory.
    ContainingDirectory,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceIdentity(ContentLocator);

impl SourceIdentity {
    pub fn locator(&self) -> &ContentLocator {
        &self.0
    }
}

/// An immutable content reference. Rust equality includes both source and
/// multipart semantics; [`ContentRef::same_source`] exposes Java URL identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentRef {
    locator: ContentLocator,
    scope: ContentScope,
}

/// One file that must be copied when a content reference is embedded in a
/// `.sh3d` archive. Multipart resources contain more than one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedContentEntry {
    /// Suffix appended to the deterministic numeric content directory/name.
    /// It is empty for single-file content and begins with `/` otherwise.
    pub suffix: String,
    pub bytes: Vec<u8>,
}

/// Java-compatible physical content payload for one logical content object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedContent {
    /// Suffix appended to the numeric allocation in `Home.xml`.
    pub selected_suffix: String,
    /// Entries in the same deterministic order as Java's content writer.
    pub entries: Vec<EmbeddedContentEntry>,
}

impl ContentRef {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            locator: ContentLocator::File(path.into()),
            scope: ContentScope::Single,
        }
    }

    pub fn multipart_file(path: impl Into<PathBuf>) -> Self {
        Self {
            locator: ContentLocator::File(path.into()),
            scope: ContentScope::ContainingDirectory,
        }
    }

    pub fn url(url: Url) -> Self {
        Self {
            locator: ContentLocator::Url(url),
            scope: ContentScope::Single,
        }
    }

    pub fn parse_url(value: &str) -> Result<Self, ContentError> {
        if let Some(jar) = value.strip_prefix("jar:") {
            let (archive_url, encoded_entry) = jar
                .split_once("!/")
                .ok_or_else(|| ContentError::InvalidUrl(value.to_owned()))?;
            let archive_url =
                Url::parse(archive_url).map_err(|_| ContentError::InvalidUrl(value.to_owned()))?;
            let archive = file_url_path(&archive_url)?;
            let entry = percent_decode_str(encoded_entry)
                .decode_utf8()
                .map_err(|_| ContentError::InvalidUrl(value.to_owned()))?
                .into_owned();
            Ok(Self::simple_zip_entry(archive, entry))
        } else {
            let url = Url::parse(value).map_err(|_| ContentError::InvalidUrl(value.to_owned()))?;
            Ok(Self::url(url))
        }
    }

    pub fn zip_entry(
        archive: impl Into<PathBuf>,
        entry: impl Into<String>,
        scope: ContentScope,
    ) -> Self {
        Self {
            locator: ContentLocator::ZipEntry {
                archive: archive.into(),
                entry: entry.into(),
            },
            scope,
        }
    }

    pub fn simple_zip_entry(archive: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self::zip_entry(archive, entry, ContentScope::Single)
    }

    pub fn archive_entry(archive: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self::zip_entry(archive, entry, ContentScope::WholeArchive)
    }

    pub fn home_entry(archive: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self::zip_entry(archive, entry, ContentScope::HomeTopLevelDirectory)
    }

    pub fn multipart_zip_entry(archive: impl Into<PathBuf>, entry: impl Into<String>) -> Self {
        Self::zip_entry(archive, entry, ContentScope::ContainingDirectory)
    }

    pub fn locator(&self) -> &ContentLocator {
        &self.locator
    }

    pub fn scope(&self) -> ContentScope {
        self.scope
    }

    pub fn source_identity(&self) -> SourceIdentity {
        SourceIdentity(self.locator.clone())
    }

    pub fn same_source(&self, other: &Self) -> bool {
        self.locator == other.locator
    }

    /// Opens the exact selected bytes. ZIP entries are buffered so the returned
    /// reader owns its data rather than borrowing a `ZipArchive`.
    pub fn open(&self) -> Result<ContentStream, ContentError> {
        match &self.locator {
            ContentLocator::File(path) => Ok(ContentStream::new(File::open(path)?)),
            ContentLocator::Url(url) => {
                let path = file_url_path(url)?;
                Ok(ContentStream::new(File::open(path)?))
            }
            ContentLocator::ZipEntry { archive, entry } => {
                let bytes = read_zip_entry(archive, entry)?;
                Ok(ContentStream::new(Cursor::new(bytes)))
            }
        }
    }

    pub fn read_bytes(&self) -> Result<Vec<u8>, ContentError> {
        let mut bytes = Vec::new();
        self.open()?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Reads selected bytes with a pre-allocation and streaming hard limit.
    /// Unlike `open`, ZIP content isn't first buffered without a bound.
    pub fn read_bytes_bounded(&self, limit: u64) -> Result<Vec<u8>, ContentError> {
        match &self.locator {
            ContentLocator::File(path) => read_file_bounded(path, limit),
            ContentLocator::Url(url) => read_file_bounded(&file_url_path(url)?, limit),
            ContentLocator::ZipEntry { archive, entry } => {
                read_zip_entry_bounded(archive, entry, limit)
            }
        }
    }

    /// Returns Java-compatible logical content size. Multipart sizes include
    /// `LICENSE.TXT`, even though multipart SHA-1 deliberately excludes it.
    pub fn size(&self) -> Result<u64, ContentError> {
        match &self.locator {
            ContentLocator::File(path) => self.file_size(path),
            ContentLocator::Url(url) => self.file_size(&file_url_path(url)?),
            ContentLocator::ZipEntry { archive, entry } => self.zip_size(archive, entry),
        }
    }

    pub fn sha1(&self) -> Result<Sha1Digest, ContentError> {
        match &self.locator {
            ContentLocator::File(path) => self.file_digest(path),
            ContentLocator::Url(url) => self.file_digest(&file_url_path(url)?),
            ContentLocator::ZipEntry { archive, entry } => self.zip_digest(archive, entry),
        }
    }

    /// Collects the exact entry set written for this logical content by
    /// `DefaultHomeOutputStream`, before a numeric prefix is allocated.
    pub fn embedded_content(&self) -> Result<EmbeddedContent, ContentError> {
        match &self.locator {
            ContentLocator::File(path) => self.embedded_file(path),
            ContentLocator::Url(url) => self.embedded_file(&file_url_path(url)?),
            ContentLocator::ZipEntry { archive, entry } => self.embedded_zip(archive, entry),
        }
    }

    /// Bounded multipart collection with metadata preflight and payload
    /// postflight. This is intended for untrusted SH3D/catalog model assets.
    pub fn embedded_content_bounded(
        &self,
        limits: ContentReadLimits,
    ) -> Result<EmbeddedContent, ContentError> {
        let logical_size = self.size()?;
        if logical_size > limits.max_total_bytes {
            return Err(ContentError::Limit {
                kind: "logical bytes",
                limit: limits.max_total_bytes,
                actual: logical_size,
            });
        }
        let embedded = self.embedded_content()?;
        if embedded.entries.len() > limits.max_entries {
            return Err(ContentError::Limit {
                kind: "entry count",
                limit: limits.max_entries as u64,
                actual: embedded.entries.len() as u64,
            });
        }
        let mut total = 0_u64;
        for entry in &embedded.entries {
            let length = entry.bytes.len() as u64;
            if length > limits.max_entry_bytes {
                return Err(ContentError::Limit {
                    kind: "entry bytes",
                    limit: limits.max_entry_bytes,
                    actual: length,
                });
            }
            total = total.checked_add(length).ok_or(ContentError::Limit {
                kind: "total bytes",
                limit: limits.max_total_bytes,
                actual: u64::MAX,
            })?;
        }
        if total > limits.max_total_bytes {
            return Err(ContentError::Limit {
                kind: "total bytes",
                limit: limits.max_total_bytes,
                actual: total,
            });
        }
        Ok(embedded)
    }

    fn embedded_file(&self, path: &Path) -> Result<EmbeddedContent, ContentError> {
        match self.scope {
            ContentScope::Single => Ok(EmbeddedContent {
                selected_suffix: String::new(),
                entries: vec![EmbeddedContentEntry {
                    suffix: String::new(),
                    bytes: std::fs::read(path)?,
                }],
            }),
            ContentScope::ContainingDirectory => {
                let parent = path.parent().ok_or_else(|| ContentError::InvalidScope {
                    locator: self.locator.clone(),
                    scope: self.scope,
                })?;
                let selected_name = path.file_name().ok_or_else(|| ContentError::InvalidScope {
                    locator: self.locator.clone(),
                    scope: self.scope,
                })?;
                let mut siblings = parent.read_dir()?.collect::<Result<Vec<_>, _>>()?;
                siblings.sort_by(|left, right| {
                    java_string_cmp(
                        &left.path().to_string_lossy(),
                        &right.path().to_string_lossy(),
                    )
                });
                let mut entries = Vec::new();
                for sibling in siblings {
                    if sibling.file_type()?.is_file() {
                        entries.push(EmbeddedContentEntry {
                            suffix: format!("/{}", sibling.file_name().to_string_lossy()),
                            bytes: std::fs::read(sibling.path())?,
                        });
                    }
                }
                Ok(EmbeddedContent {
                    selected_suffix: format!("/{}", selected_name.to_string_lossy()),
                    entries,
                })
            }
            _ => Err(ContentError::InvalidScope {
                locator: self.locator.clone(),
                scope: self.scope,
            }),
        }
    }

    fn embedded_zip(
        &self,
        archive_path: &Path,
        selected: &str,
    ) -> Result<EmbeddedContent, ContentError> {
        let mut archive = ZipArchive::new(File::open(archive_path)?)?;
        ensure_zip_entry(&mut archive, archive_path, selected)?;

        let (selected_suffix, prefix, strip_at, whole_archive) = match self.scope {
            ContentScope::Single => (String::new(), None, None, false),
            ContentScope::WholeArchive => (format!("/{selected}"), None, Some(0_usize), true),
            ContentScope::HomeTopLevelDirectory => match selected.find('/') {
                Some(index) if index > 0 => (
                    selected[index..].to_owned(),
                    Some(selected[..=index].to_owned()),
                    Some(index),
                    false,
                ),
                _ => (String::new(), None, None, false),
            },
            ContentScope::ContainingDirectory => match selected.rfind('/') {
                Some(index) => (
                    selected[index..].to_owned(),
                    Some(selected[..=index].to_owned()),
                    Some(index),
                    false,
                ),
                None => (String::new(), None, None, false),
            },
        };

        if strip_at.is_none() {
            return Ok(EmbeddedContent {
                selected_suffix,
                entries: vec![EmbeddedContentEntry {
                    suffix: String::new(),
                    bytes: read_zip_entry(archive_path, selected)?,
                }],
            });
        }

        let mut matching = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index)?;
            let name = entry.name().to_owned();
            if whole_archive
                || prefix
                    .as_ref()
                    .is_some_and(|prefix| name.starts_with(prefix))
            {
                matching.push((name, index));
            }
        }
        matching
            .sort_by(|left, right| java_string_cmp(&left.0, &right.0).then(left.1.cmp(&right.1)));

        let strip_at = strip_at.expect("multipart ZIP content has a strip position");
        let mut entries = Vec::with_capacity(matching.len());
        for (name, index) in matching {
            let mut entry = archive.by_index(index)?;
            let mut bytes = Vec::with_capacity(entry.size().try_into().unwrap_or(0));
            entry.read_to_end(&mut bytes)?;
            entries.push(EmbeddedContentEntry {
                suffix: format!("/{}", name[strip_at..].trim_start_matches('/')),
                bytes,
            });
        }
        Ok(EmbeddedContent {
            selected_suffix,
            entries,
        })
    }

    fn file_size(&self, path: &Path) -> Result<u64, ContentError> {
        match self.scope {
            ContentScope::Single => Ok(path.metadata()?.len()),
            ContentScope::ContainingDirectory => {
                let parent = path.parent().ok_or_else(|| ContentError::InvalidScope {
                    locator: self.locator.clone(),
                    scope: self.scope,
                })?;
                let mut size = 0;
                for sibling in parent.read_dir()? {
                    let sibling = sibling?;
                    if sibling.file_type()?.is_file() {
                        size += sibling.metadata()?.len();
                    }
                }
                Ok(size)
            }
            _ => Err(ContentError::InvalidScope {
                locator: self.locator.clone(),
                scope: self.scope,
            }),
        }
    }

    fn file_digest(&self, path: &Path) -> Result<Sha1Digest, ContentError> {
        match self.scope {
            ContentScope::Single => Ok(Sha1Digest::of_reader(File::open(path)?)?),
            ContentScope::ContainingDirectory => {
                // Opening the selected resource is Java's validity check.
                File::open(path)?;
                let parent = path.parent().ok_or_else(|| ContentError::InvalidScope {
                    locator: self.locator.clone(),
                    scope: self.scope,
                })?;
                let mut siblings = parent.read_dir()?.collect::<Result<Vec<_>, _>>()?;
                siblings.sort_by(|left, right| {
                    java_string_cmp(
                        &left.path().to_string_lossy(),
                        &right.path().to_string_lossy(),
                    )
                });
                let mut hasher = Sha1::new();
                for sibling in siblings {
                    if sibling.file_type()?.is_file()
                        && is_significant(&sibling.file_name().to_string_lossy())
                    {
                        update_digest(&mut hasher, File::open(sibling.path())?)?;
                    }
                }
                Ok(Sha1Digest::from_bytes(hasher.finalize().into()))
            }
            _ => Err(ContentError::InvalidScope {
                locator: self.locator.clone(),
                scope: self.scope,
            }),
        }
    }

    fn zip_size(&self, archive_path: &Path, selected: &str) -> Result<u64, ContentError> {
        let mut archive = ZipArchive::new(File::open(archive_path)?)?;
        ensure_zip_entry(&mut archive, archive_path, selected)?;
        match self.scope {
            ContentScope::Single => Ok(find_zip_entry_size(&mut archive, selected)?),
            ContentScope::WholeArchive => {
                let mut size = 0;
                for index in 0..archive.len() {
                    size += archive.by_index(index)?.size();
                }
                Ok(size)
            }
            ContentScope::HomeTopLevelDirectory => {
                let Some(prefix) = home_directory_prefix(selected) else {
                    return find_zip_entry_size(&mut archive, selected);
                };
                sum_zip_prefix(&mut archive, prefix)
            }
            ContentScope::ContainingDirectory => {
                let Some(prefix) = containing_directory_prefix(selected) else {
                    return find_zip_entry_size(&mut archive, selected);
                };
                sum_zip_prefix(&mut archive, prefix)
            }
        }
    }

    fn zip_digest(&self, archive_path: &Path, selected: &str) -> Result<Sha1Digest, ContentError> {
        let mut archive = ZipArchive::new(File::open(archive_path)?)?;
        ensure_zip_entry(&mut archive, archive_path, selected)?;
        if self.scope == ContentScope::Single {
            return Ok(Sha1Digest::of_reader(zip_entry_by_name(
                &mut archive,
                selected,
            )?)?);
        }

        let prefix = match self.scope {
            ContentScope::WholeArchive => None,
            ContentScope::HomeTopLevelDirectory => home_directory_prefix(selected),
            ContentScope::ContainingDirectory => containing_directory_prefix(selected),
            ContentScope::Single => unreachable!(),
        };
        if prefix.is_none() && self.scope != ContentScope::WholeArchive {
            return Ok(Sha1Digest::of_reader(zip_entry_by_name(
                &mut archive,
                selected,
            )?)?);
        }

        let mut entries = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index)?;
            let name = entry.name().to_owned();
            if !entry.is_dir()
                && prefix.is_none_or(|prefix| name.starts_with(prefix))
                && prefix.is_none_or(|prefix| name != prefix)
                && is_significant(&name)
            {
                entries.push((name, index));
            }
        }
        entries
            .sort_by(|left, right| java_string_cmp(&left.0, &right.0).then(left.1.cmp(&right.1)));

        let mut hasher = Sha1::new();
        for (_, index) in entries {
            update_digest(&mut hasher, archive.by_index(index)?)?;
        }
        Ok(Sha1Digest::from_bytes(hasher.finalize().into()))
    }
}

pub struct ContentStream {
    inner: Box<dyn Read + Send>,
}

impl ContentStream {
    fn new(reader: impl Read + Send + 'static) -> Self {
        Self {
            inner: Box::new(reader),
        }
    }
}

impl Read for ContentStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buffer)
    }
}

fn file_url_path(url: &Url) -> Result<PathBuf, ContentError> {
    if url.scheme() != "file" {
        return Err(ContentError::UnsupportedUrlScheme {
            scheme: url.scheme().to_owned(),
            url: url.to_string(),
        });
    }
    url.to_file_path()
        .map_err(|()| ContentError::InvalidUrl(url.to_string()))
}

fn read_zip_entry(archive_path: &Path, name: &str) -> Result<Vec<u8>, ContentError> {
    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let mut entry = zip_entry_by_name(&mut archive, name).map_err(|error| match error {
        ContentError::Zip(zip::result::ZipError::FileNotFound) => ContentError::MissingZipEntry {
            archive: archive_path.to_owned(),
            entry: name.to_owned(),
        },
        other => other,
    })?;
    let mut bytes = Vec::with_capacity(entry.size().try_into().unwrap_or(0));
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read_file_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, ContentError> {
    let length = path.metadata()?.len();
    if length > limit {
        return Err(ContentError::Limit {
            kind: "selected bytes",
            limit,
            actual: length,
        });
    }
    let mut bytes = Vec::with_capacity(length.try_into().unwrap_or(0));
    File::open(path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ContentError::Limit {
            kind: "selected bytes",
            limit,
            actual: bytes.len() as u64,
        });
    }
    Ok(bytes)
}

fn read_zip_entry_bounded(
    archive_path: &Path,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, ContentError> {
    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let entry = zip_entry_by_name(&mut archive, name).map_err(|error| match error {
        ContentError::Zip(zip::result::ZipError::FileNotFound) => ContentError::MissingZipEntry {
            archive: archive_path.to_owned(),
            entry: name.to_owned(),
        },
        other => other,
    })?;
    if entry.size() > limit {
        return Err(ContentError::Limit {
            kind: "selected bytes",
            limit,
            actual: entry.size(),
        });
    }
    let mut bytes = Vec::with_capacity(entry.size().try_into().unwrap_or(0));
    entry
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(ContentError::Limit {
            kind: "selected bytes",
            limit,
            actual: bytes.len() as u64,
        });
    }
    Ok(bytes)
}

fn zip_entry_by_name<'a>(
    archive: &'a mut ZipArchive<File>,
    name: &str,
) -> Result<zip::read::ZipFile<'a, File>, ContentError> {
    Ok(archive.by_name(name)?)
}

fn ensure_zip_entry(
    archive: &mut ZipArchive<File>,
    archive_path: &Path,
    selected: &str,
) -> Result<(), ContentError> {
    match archive.by_name(selected) {
        Ok(_) => Ok(()),
        Err(zip::result::ZipError::FileNotFound) => Err(ContentError::MissingZipEntry {
            archive: archive_path.to_owned(),
            entry: selected.to_owned(),
        }),
        Err(error) => Err(error.into()),
    }
}

fn find_zip_entry_size(
    archive: &mut ZipArchive<File>,
    selected: &str,
) -> Result<u64, ContentError> {
    Ok(archive.by_name(selected)?.size())
}

fn sum_zip_prefix(archive: &mut ZipArchive<File>, prefix: &str) -> Result<u64, ContentError> {
    let mut size = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.name().starts_with(prefix) {
            size += entry.size();
        }
    }
    Ok(size)
}

fn home_directory_prefix(entry: &str) -> Option<&str> {
    entry
        .find('/')
        .filter(|index| *index > 0)
        .map(|index| &entry[..=index])
}

fn containing_directory_prefix(entry: &str) -> Option<&str> {
    entry.rfind('/').map(|index| &entry[..=index])
}

fn is_significant(entry_name: &str) -> bool {
    let uppercase = entry_name.to_uppercase();
    uppercase != "LICENSE.TXT" && !uppercase.ends_with("/LICENSE.TXT")
}

fn update_digest(hasher: &mut Sha1, mut reader: impl Read) -> Result<(), io::Error> {
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(())
}

fn java_string_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}
