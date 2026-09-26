//! Bounded resource sources shared by source trees, installed archives, and
//! language-library overlays.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::I18nError;

/// Read-only Java resource namespace. Logical paths use `/` and are relative
/// to the class path root.
pub trait I18nSource: Send + Sync {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, I18nError>;
    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, I18nError>;
}

#[derive(Debug, Clone)]
pub struct DirectoryI18nSource {
    root: PathBuf,
}

impl DirectoryI18nSource {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, I18nError> {
        let input = root.as_ref();
        let root = fs::canonicalize(input).map_err(|source| I18nError::Io {
            path: input.to_owned(),
            source,
        })?;
        if !root.is_dir() {
            return Err(I18nError::InvalidPath(root.display().to_string()));
        }
        Ok(Self { root })
    }

    fn target(&self, path: &str) -> Result<PathBuf, I18nError> {
        Ok(self.root.join(normalize_resource_path(path)?))
    }
}

impl I18nSource for DirectoryI18nSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, I18nError> {
        let target = self.target(path)?;
        let canonical = match fs::canonicalize(&target) {
            Ok(path) => path,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(I18nError::Io {
                    path: target,
                    source,
                });
            }
        };
        if !canonical.starts_with(&self.root) || !canonical.is_file() {
            return Err(I18nError::InvalidPath(path.to_owned()));
        }
        let length = fs::metadata(&canonical)
            .map_err(|source| I18nError::Io {
                path: canonical.clone(),
                source,
            })?
            .len();
        if length > max_bytes as u64 {
            return Err(I18nError::Limit("resource bytes"));
        }
        let bytes = fs::read(&canonical).map_err(|source| I18nError::Io {
            path: canonical,
            source,
        })?;
        if bytes.len() > max_bytes {
            Err(I18nError::Limit("resource bytes"))
        } else {
            Ok(Some(bytes))
        }
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, I18nError> {
        let target = if prefix.trim_matches(['/', '\\']).is_empty() {
            self.root.clone()
        } else {
            self.target(prefix)?
        };
        if !target.exists() {
            return Ok(Vec::new());
        }
        let canonical = fs::canonicalize(&target).map_err(|source| I18nError::Io {
            path: target,
            source,
        })?;
        if !canonical.starts_with(&self.root) {
            return Err(I18nError::InvalidPath(prefix.to_owned()));
        }
        let mut pending = vec![canonical];
        let mut output = Vec::new();
        let mut visited = 0_usize;
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).map_err(|source| I18nError::Io {
                path: directory.clone(),
                source,
            })? {
                visited = visited
                    .checked_add(1)
                    .ok_or(I18nError::Limit("resource entries"))?;
                if visited > max_entries {
                    return Err(I18nError::Limit("resource entries"));
                }
                let entry = entry.map_err(|source| I18nError::Io {
                    path: directory.clone(),
                    source,
                })?;
                let file_type = entry.file_type().map_err(|source| I18nError::Io {
                    path: entry.path(),
                    source,
                })?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    pending.push(entry.path());
                } else if file_type.is_file() {
                    output.push(
                        entry
                            .path()
                            .strip_prefix(&self.root)
                            .map_err(|_| I18nError::InvalidPath(prefix.to_owned()))?
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        output.sort();
        Ok(output)
    }
}

/// In-memory source suitable for a JAR/ZIP or installed language library.
#[derive(Debug, Clone, Default)]
pub struct ArchiveI18nSource {
    entries: BTreeMap<String, Arc<[u8]>>,
}

impl ArchiveI18nSource {
    pub fn from_entries(
        entries: impl IntoIterator<Item = (String, Vec<u8>)>,
        max_entries: usize,
        max_total_bytes: usize,
    ) -> Result<Self, I18nError> {
        let mut output = BTreeMap::new();
        let mut total = 0_usize;
        for (count, (path, bytes)) in entries.into_iter().enumerate() {
            if count >= max_entries {
                return Err(I18nError::Limit("archive entries"));
            }
            let path = normalize_resource_path(&path)?;
            total = total
                .checked_add(bytes.len())
                .ok_or(I18nError::Limit("archive bytes"))?;
            if total > max_total_bytes {
                return Err(I18nError::Limit("archive bytes"));
            }
            output.insert(path, Arc::from(bytes));
        }
        Ok(Self { entries: output })
    }

    pub fn from_zip<R: Read + Seek>(
        reader: R,
        root_prefix: &str,
        max_entries: usize,
        max_total_bytes: usize,
    ) -> Result<Self, I18nError> {
        let prefix = normalize_optional_prefix(root_prefix)?;
        let mut archive =
            zip::ZipArchive::new(reader).map_err(|error| I18nError::Archive(error.to_string()))?;
        let mut entries = Vec::new();
        let mut total = 0_usize;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| I18nError::Archive(error.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let enclosed = entry
                .enclosed_name()
                .ok_or_else(|| I18nError::InvalidPath(entry.name().to_owned()))?;
            let archive_path = enclosed.to_string_lossy().replace('\\', "/");
            let Some(logical) = archive_path.strip_prefix(&prefix) else {
                continue;
            };
            let logical = logical.trim_start_matches('/');
            if logical.is_empty() {
                continue;
            }
            if entries.len() >= max_entries {
                return Err(I18nError::Limit("archive entries"));
            }
            let declared_u64 = entry.size();
            let declared =
                usize::try_from(declared_u64).map_err(|_| I18nError::Limit("archive bytes"))?;
            total = total
                .checked_add(declared)
                .ok_or(I18nError::Limit("archive bytes"))?;
            if total > max_total_bytes {
                return Err(I18nError::Limit("archive bytes"));
            }
            let mut bytes = Vec::with_capacity(declared);
            entry
                .by_ref()
                .take(declared_u64.saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|error| I18nError::Archive(error.to_string()))?;
            if bytes.len() != declared {
                return Err(I18nError::Archive(format!(
                    "entry {archive_path} size changed while decoding"
                )));
            }
            entries.push((logical.to_owned(), bytes));
        }
        Self::from_entries(entries, max_entries, max_total_bytes)
    }
}

impl I18nSource for ArchiveI18nSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, I18nError> {
        let path = normalize_resource_path(path)?;
        self.entries.get(&path).map_or(Ok(None), |bytes| {
            if bytes.len() > max_bytes {
                Err(I18nError::Limit("resource bytes"))
            } else {
                Ok(Some(bytes.to_vec()))
            }
        })
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, I18nError> {
        let prefix = normalize_optional_prefix(prefix)?;
        let output = self
            .entries
            .keys()
            .filter(|path| path.starts_with(&prefix))
            .take(max_entries.saturating_add(1))
            .cloned()
            .collect::<Vec<_>>();
        if output.len() > max_entries {
            Err(I18nError::Limit("resource entries"))
        } else {
            Ok(output)
        }
    }
}

/// Ordered source set matching r9047's resource-class-loader precedence: for
/// each candidate bundle suffix, the first source containing that file wins.
#[derive(Clone, Default)]
pub struct LayeredI18nSource {
    sources: Vec<Arc<dyn I18nSource>>,
}

impl std::fmt::Debug for LayeredI18nSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LayeredI18nSource")
            .field("source_count", &self.sources.len())
            .finish()
    }
}

impl LayeredI18nSource {
    pub fn new(sources: Vec<Arc<dyn I18nSource>>) -> Result<Self, I18nError> {
        if sources.is_empty() {
            return Err(I18nError::NoSources);
        }
        Ok(Self { sources })
    }
}

impl I18nSource for LayeredI18nSource {
    fn read(&self, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, I18nError> {
        for source in &self.sources {
            if let Some(bytes) = source.read(path, max_bytes)? {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }

    fn list(&self, prefix: &str, max_entries: usize) -> Result<Vec<String>, I18nError> {
        let mut paths = BTreeSet::new();
        for source in &self.sources {
            for path in source.list(prefix, max_entries)? {
                paths.insert(path);
                if paths.len() > max_entries {
                    return Err(I18nError::Limit("resource entries"));
                }
            }
        }
        Ok(paths.into_iter().collect())
    }
}

fn normalize_resource_path(path: &str) -> Result<String, I18nError> {
    let path = path.trim_start_matches('/').replace('\\', "/");
    if path.is_empty() || path.contains('\0') {
        return Err(I18nError::InvalidPath(path));
    }
    let mut normalized = Vec::new();
    for component in Path::new(&path).components() {
        match component {
            Component::Normal(value) => normalized.push(value.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized.pop().is_none() {
                    return Err(I18nError::InvalidPath(path));
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(I18nError::InvalidPath(path));
            }
        }
    }
    if normalized.is_empty() {
        Err(I18nError::InvalidPath(path))
    } else {
        Ok(normalized.join("/"))
    }
}

fn normalize_optional_prefix(prefix: &str) -> Result<String, I18nError> {
    if prefix.trim_matches(['/', '\\']).is_empty() {
        Ok(String::new())
    } else {
        normalize_resource_path(prefix).map(|prefix| format!("{prefix}/"))
    }
}
