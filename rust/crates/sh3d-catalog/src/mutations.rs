//! Safe mutations for installed libraries and imported preference content.
//!
//! Java `FileUserPreferences` copies a library under its original basename
//! into the first application folder's type-specific subfolder and overwrites
//! an existing file. This module retains that observable naming behavior while
//! replacing delete-then-copy with atomic replacement and direct deletion with
//! recoverable quarantine moves.

use crate::{
    CatalogLibraryKind, FileUserPreferencesPaths, ImportedContentBookkeeping, PortablePreferences,
    PreferenceContentLocator, PreferencesError, UserPreferenceKey, version_sorted_files,
};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::Builder;
use thiserror::Error;

static NEXT_ASSET_NAME: AtomicU64 = AtomicU64::new(0);

const QUARANTINE_FOLDER: &str = ".sh3d-quarantine";
const LIBRARY_QUARANTINE_FOLDER: &str = "libraries";
const CONTENT_QUARANTINE_FOLDER: &str = "content";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledLibraryKind {
    Furniture,
    Textures,
    Language,
}

impl InstalledLibraryKind {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Furniture => "sh3f",
            Self::Textures => "sh3t",
            Self::Language => "sh3l",
        }
    }

    pub const fn folder_name(self) -> &'static str {
        match self {
            Self::Furniture => crate::FURNITURE_LIBRARY_FOLDER,
            Self::Textures => crate::TEXTURES_LIBRARY_FOLDER,
            Self::Language => crate::LANGUAGE_LIBRARY_FOLDER,
        }
    }

    pub const fn catalog_kind(self) -> CatalogLibraryKind {
        match self {
            Self::Furniture => CatalogLibraryKind::Furniture,
            Self::Textures => CatalogLibraryKind::Textures,
            Self::Language => CatalogLibraryKind::Language,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryOverwritePolicy {
    /// Java-compatible behavior: replace a library with the same basename.
    Replace,
    /// Fail without changing the installed file.
    Refuse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryInstallOutcome {
    pub destination: PathBuf,
    pub replaced_existing: bool,
    pub source_was_installed_file: bool,
    pub bytes_copied: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceAssetKind {
    Furniture,
    Texture,
}

impl PreferenceAssetKind {
    const fn prefix(self) -> &'static str {
        match self {
            Self::Furniture => "Furniture-3-",
            Self::Texture => "Texture-3-",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedAssetOutcome {
    pub preference_key: String,
    pub asset_path: PathBuf,
    pub stored_value: String,
    pub bytes_copied: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuarantinedFileKind {
    Library(InstalledLibraryKind),
    ImportedContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantinedFile {
    pub original_path: PathBuf,
    pub quarantine_path: PathBuf,
    pub kind: QuarantinedFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanCleanupPlan {
    pub preferences_root: PathBuf,
    pub candidates: Vec<PathBuf>,
}

#[derive(Debug, Error)]
pub enum FileMutationError {
    #[error("all preference and application roots must be explicit absolute paths: {path}")]
    RootNotAbsolute { path: PathBuf },
    #[error("filesystem roots are too broad for preference mutations: {path}")]
    RootTooBroad { path: PathBuf },
    #[error("at least one application root is required for library mutations")]
    MissingApplicationRoot,
    #[error("path {path} is outside the configured root {root}")]
    OutsideRoot { path: PathBuf, root: PathBuf },
    #[error("symbolic links aren't accepted for mutation target {path}")]
    SymbolicLink { path: PathBuf },
    #[error("expected a regular file at {path}")]
    NotAFile { path: PathBuf },
    #[error("expected a directory at {path}")]
    NotADirectory { path: PathBuf },
    #[error("library {path} must have .{expected_extension} extension")]
    WrongLibraryExtension {
        path: PathBuf,
        expected_extension: &'static str,
    },
    #[error("installed library already exists at {path}")]
    AlreadyExists { path: PathBuf },
    #[error("no installed library exists at {path}")]
    NotFound { path: PathBuf },
    #[error("target isn't writable: {path}")]
    NotWritable { path: PathBuf },
    #[error("invalid indexed preference content key {key:?}")]
    InvalidPreferenceKey { key: String },
    #[error("archive entry is unsafe: {entry:?}")]
    UnsafeArchiveEntry { entry: String },
    #[error("orphan cleanup plan is stale and must be rebuilt")]
    StaleCleanupPlan,
    #[error("failed to {operation} {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Preferences(#[from] PreferencesError),
    #[error(transparent)]
    Catalog(#[from] crate::LibraryCatalogError),
}

/// Mutation service rooted only in explicitly injected folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileUserPreferencesMutator {
    paths: FileUserPreferencesPaths,
}

impl FileUserPreferencesMutator {
    pub fn new(paths: FileUserPreferencesPaths) -> Result<Self, FileMutationError> {
        validate_absolute_root(&paths.preferences_folder)?;
        if paths.application_folders.is_empty() {
            return Err(FileMutationError::MissingApplicationRoot);
        }
        for root in &paths.application_folders {
            validate_absolute_root(root)?;
        }
        Ok(Self { paths })
    }

    pub fn paths(&self) -> &FileUserPreferencesPaths {
        &self.paths
    }

    /// Returns whether the first application folder already contains a
    /// library with the source basename, matching Java's existence checks.
    pub fn library_exists(
        &self,
        kind: InstalledLibraryKind,
        source_or_name: impl AsRef<Path>,
    ) -> Result<bool, FileMutationError> {
        let file_name = safe_file_name(source_or_name.as_ref())?;
        let folder = self.library_folder(0, kind, false)?;
        let target = folder.join(file_name);
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                Err(FileMutationError::SymbolicLink { path: target })
            }
            Ok(_) => Ok(true),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(source) => Err(io_error("inspect", target, source)),
        }
    }

    /// Lists installed regular files in Java processing order: application
    /// roots in caller order and reverse filename-version order within each.
    pub fn installed_library_paths(
        &self,
        kind: InstalledLibraryKind,
    ) -> Result<Vec<PathBuf>, FileMutationError> {
        let mut installed = Vec::new();
        for index in 0..self.paths.application_folders.len() {
            let folder = self.library_folder(index, kind, false)?;
            if !folder.exists() {
                continue;
            }
            installed.extend(version_sorted_files(&folder)?);
        }
        Ok(installed)
    }

    /// Atomically installs a library under its original basename in the first
    /// type-specific application subfolder.
    pub fn install_library(
        &self,
        kind: InstalledLibraryKind,
        source: impl AsRef<Path>,
        policy: LibraryOverwritePolicy,
    ) -> Result<LibraryInstallOutcome, FileMutationError> {
        let source = source.as_ref();
        validate_library_source(source, kind)?;
        let source_canonical = canonical_file(source)?;
        let folder = self.library_folder(0, kind, true)?;
        let destination = folder.join(safe_file_name(source)?);
        validate_direct_child(&folder, &destination)?;
        let destination_status = existing_regular_file(&destination)?;
        if let Some(destination_canonical) = destination_status.as_ref()
            && *destination_canonical == source_canonical
        {
            return Ok(LibraryInstallOutcome {
                destination,
                replaced_existing: true,
                source_was_installed_file: true,
                bytes_copied: 0,
            });
        }
        if destination_status.is_some() && policy == LibraryOverwritePolicy::Refuse {
            return Err(FileMutationError::AlreadyExists { path: destination });
        }
        let bytes_copied = atomic_copy(
            &source_canonical,
            &destination,
            policy == LibraryOverwritePolicy::Replace,
        )?;
        Ok(LibraryInstallOutcome {
            destination,
            replaced_existing: destination_status.is_some(),
            source_was_installed_file: false,
            bytes_copied,
        })
    }

    /// Tests Java-style deletability without mutating the file. Unlike
    /// `File.canWrite`, this also refuses paths outside configured folders.
    pub fn is_library_deletable(
        &self,
        kind: InstalledLibraryKind,
        installed_path: impl AsRef<Path>,
    ) -> Result<bool, FileMutationError> {
        let installed_path = installed_path.as_ref();
        let (_, canonical_path) = self.installed_library_path(kind, installed_path)?;
        let metadata = fs::metadata(&canonical_path)
            .map_err(|source| io_error("inspect", canonical_path.clone(), source))?;
        Ok(metadata.is_file() && !metadata.permissions().readonly())
    }

    /// Moves an installed library to a same-root quarantine instead of
    /// deleting it permanently.
    pub fn remove_library(
        &self,
        kind: InstalledLibraryKind,
        installed_path: impl AsRef<Path>,
    ) -> Result<QuarantinedFile, FileMutationError> {
        let (application_root, canonical_path) =
            self.installed_library_path(kind, installed_path.as_ref())?;
        if !self.is_library_deletable(kind, &canonical_path)? {
            return Err(FileMutationError::NotWritable {
                path: canonical_path,
            });
        }
        let quarantine = application_root
            .join(QUARANTINE_FOLDER)
            .join(LIBRARY_QUARANTINE_FOLDER)
            .join(kind.folder_name());
        let quarantine = ensure_confined_directory(&application_root, &quarantine)?;
        let quarantine_path = move_to_quarantine(
            &canonical_path,
            &quarantine,
            canonical_path
                .file_name()
                .expect("validated installed path has a filename"),
        )?;
        Ok(QuarantinedFile {
            original_path: canonical_path,
            quarantine_path,
            kind: QuarantinedFileKind::Library(kind),
        })
    }

    /// Restores a previously quarantined library or content asset. Existing
    /// destinations are never overwritten.
    pub fn restore_quarantined(
        &self,
        quarantined: &QuarantinedFile,
    ) -> Result<(), FileMutationError> {
        self.validate_quarantine_record(quarantined)?;
        match fs::symlink_metadata(&quarantined.original_path) {
            Ok(_) => {
                return Err(FileMutationError::AlreadyExists {
                    path: quarantined.original_path.clone(),
                });
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(io_error(
                    "inspect",
                    quarantined.original_path.clone(),
                    source,
                ));
            }
        }
        let parent =
            quarantined
                .original_path
                .parent()
                .ok_or_else(|| FileMutationError::OutsideRoot {
                    path: quarantined.original_path.clone(),
                    root: self.paths.preferences_folder.clone(),
                })?;
        ensure_existing_directory_not_symlink(parent)?;
        atomic_copy(
            &quarantined.quarantine_path,
            &quarantined.original_path,
            false,
        )?;
        fs::remove_file(&quarantined.quarantine_path).map_err(|source| {
            let _ = fs::remove_file(&quarantined.original_path);
            io_error(
                "finish restore",
                quarantined.quarantine_path.clone(),
                source,
            )
        })
    }

    /// Atomically copies a file into the preferences folder with Java's
    /// `Furniture-3-*.pref` / `Texture-3-*.pref` naming and updates one known
    /// content preference key without disturbing unknown XML properties.
    pub fn install_preference_asset(
        &self,
        preferences: &mut PortablePreferences,
        key: UserPreferenceKey,
        index: usize,
        source: impl AsRef<Path>,
        archive_entry: Option<&str>,
    ) -> Result<ImportedAssetOutcome, FileMutationError> {
        let asset_kind =
            preference_asset_kind(key).ok_or_else(|| FileMutationError::InvalidPreferenceKey {
                key: key.prefix().to_owned(),
            })?;
        if index == 0 {
            return Err(FileMutationError::InvalidPreferenceKey {
                key: format!("{}0", key.prefix()),
            });
        }
        let preference_key = key
            .indexed(index)
            .expect("validated content preference key is indexed");
        let archive_entry = archive_entry.map(validate_archive_entry).transpose()?;
        let source = canonical_file(source.as_ref())?;
        reject_symlink(source.as_path())?;
        let root = self.preferences_root(true)?;
        let asset_path = allocate_asset_path(&root, asset_kind)?;
        let bytes_copied = atomic_copy(&source, &asset_path, false)?;
        let file_name = asset_path
            .file_name()
            .expect("allocated asset path has a filename")
            .to_string_lossy();
        let stored_value = archive_entry.as_ref().map_or_else(
            || format!("file:{file_name}"),
            |entry| format!("jar:file:{file_name}!/{entry}"),
        );
        preferences.insert(&preference_key, &stored_value);
        Ok(ImportedAssetOutcome {
            preference_key,
            asset_path,
            stored_value,
            bytes_copied,
        })
    }

    pub fn plan_orphan_cleanup(
        &self,
        preferences: &PortablePreferences,
    ) -> Result<OrphanCleanupPlan, FileMutationError> {
        let root = self.preferences_root(false)?;
        let bookkeeping = preferences.imported_content_bookkeeping(&root)?;
        Ok(OrphanCleanupPlan {
            preferences_root: root,
            candidates: bookkeeping.obsolete_preference_files,
        })
    }

    /// Executes a previously created cleanup plan by quarantining every still
    /// valid orphan. The plan is revalidated for root containment, basename
    /// prefixes, regular-file type, and symlinks before each move.
    pub fn execute_orphan_cleanup(
        &self,
        preferences: &PortablePreferences,
        plan: &OrphanCleanupPlan,
    ) -> Result<Vec<QuarantinedFile>, FileMutationError> {
        let root = self.preferences_root(true)?;
        if plan.preferences_root != root {
            return Err(FileMutationError::OutsideRoot {
                path: plan.preferences_root.clone(),
                root,
            });
        }
        let current_plan = self.plan_orphan_cleanup(preferences)?;
        if current_plan != *plan {
            return Err(FileMutationError::StaleCleanupPlan);
        }
        let quarantine = ensure_confined_directory(
            &root,
            &root.join(QUARANTINE_FOLDER).join(CONTENT_QUARANTINE_FOLDER),
        )?;
        let mut validated_candidates = Vec::new();
        for candidate in &plan.candidates {
            validate_direct_child(&root, candidate)?;
            validate_pref_asset_basename(candidate)?;
            let canonical = canonical_file(candidate)?;
            ensure_path_within(&canonical, &root)?;
            reject_symlink(candidate)?;
            validated_candidates.push(canonical);
        }
        let mut quarantined = Vec::new();
        for canonical in validated_candidates {
            let target = move_to_quarantine(
                &canonical,
                &quarantine,
                canonical
                    .file_name()
                    .expect("validated orphan path has a filename"),
            )?;
            quarantined.push(QuarantinedFile {
                original_path: canonical,
                quarantine_path: target,
                kind: QuarantinedFileKind::ImportedContent,
            });
        }
        Ok(quarantined)
    }

    fn preferences_root(&self, create: bool) -> Result<PathBuf, FileMutationError> {
        ensure_root(&self.paths.preferences_folder, create)
    }

    fn library_folder(
        &self,
        root_index: usize,
        kind: InstalledLibraryKind,
        create: bool,
    ) -> Result<PathBuf, FileMutationError> {
        let application_root = self
            .paths
            .application_folders
            .get(root_index)
            .ok_or(FileMutationError::MissingApplicationRoot)?;
        let application_root = ensure_root(application_root, create)?;
        let folder = application_root.join(kind.folder_name());
        if create {
            ensure_confined_directory(&application_root, &folder)
        } else if folder.exists() {
            ensure_existing_directory_not_symlink(&folder)?;
            let canonical = fs::canonicalize(&folder)
                .map_err(|source| io_error("canonicalize", folder.clone(), source))?;
            ensure_path_within(&canonical, &application_root)?;
            Ok(canonical)
        } else {
            Ok(folder)
        }
    }

    fn installed_library_path(
        &self,
        kind: InstalledLibraryKind,
        path: &Path,
    ) -> Result<(PathBuf, PathBuf), FileMutationError> {
        reject_symlink(path)?;
        let canonical = match fs::canonicalize(path) {
            Ok(path) => path,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                return Err(FileMutationError::NotFound {
                    path: path.to_owned(),
                });
            }
            Err(source) => return Err(io_error("canonicalize", path.to_owned(), source)),
        };
        let metadata = fs::metadata(&canonical)
            .map_err(|source| io_error("inspect", canonical.clone(), source))?;
        if !metadata.is_file() {
            return Err(FileMutationError::NotAFile { path: canonical });
        }
        for index in 0..self.paths.application_folders.len() {
            let application_root = ensure_root(&self.paths.application_folders[index], false)?;
            let folder = self.library_folder(index, kind, false)?;
            if folder.exists() && canonical.parent() == Some(folder.as_path()) {
                return Ok((application_root, canonical));
            }
        }
        Err(FileMutationError::OutsideRoot {
            path: canonical,
            root: self.paths.application_folders[0].clone(),
        })
    }

    fn validate_quarantine_record(
        &self,
        quarantined: &QuarantinedFile,
    ) -> Result<(), FileMutationError> {
        reject_symlink(&quarantined.quarantine_path)?;
        let quarantine = canonical_file(&quarantined.quarantine_path)?;
        let (root, expected_folder) = match quarantined.kind {
            QuarantinedFileKind::ImportedContent => {
                let root = self.preferences_root(false)?;
                let expected = root.join(QUARANTINE_FOLDER).join(CONTENT_QUARANTINE_FOLDER);
                (root, expected)
            }
            QuarantinedFileKind::Library(kind) => {
                let mut matched = None;
                for application_root in &self.paths.application_folders {
                    let root = ensure_root(application_root, false)?;
                    let expected = root
                        .join(QUARANTINE_FOLDER)
                        .join(LIBRARY_QUARANTINE_FOLDER)
                        .join(kind.folder_name());
                    if quarantine.parent() == Some(expected.as_path()) {
                        matched = Some((root, expected));
                        break;
                    }
                }
                matched.ok_or_else(|| FileMutationError::OutsideRoot {
                    path: quarantine.clone(),
                    root: self.paths.application_folders[0].clone(),
                })?
            }
        };
        let expected_folder = fs::canonicalize(&expected_folder)
            .map_err(|source| io_error("canonicalize", expected_folder.clone(), source))?;
        ensure_path_within(&expected_folder, &root)?;
        if quarantine.parent() != Some(expected_folder.as_path()) {
            return Err(FileMutationError::OutsideRoot {
                path: quarantine,
                root: expected_folder,
            });
        }
        match quarantined.kind {
            QuarantinedFileKind::ImportedContent => {
                validate_direct_child(&root, &quarantined.original_path)?;
                validate_pref_asset_basename(&quarantined.original_path)?;
            }
            QuarantinedFileKind::Library(kind) => {
                let folder = root.join(kind.folder_name());
                validate_direct_child(&folder, &quarantined.original_path)?;
            }
        }
        Ok(())
    }
}

fn validate_absolute_root(path: &Path) -> Result<(), FileMutationError> {
    if !path.is_absolute() {
        return Err(FileMutationError::RootNotAbsolute {
            path: path.to_owned(),
        });
    }
    if path.parent().is_none() {
        return Err(FileMutationError::RootTooBroad {
            path: path.to_owned(),
        });
    }
    Ok(())
}

fn ensure_root(path: &Path, create: bool) -> Result<PathBuf, FileMutationError> {
    validate_absolute_root(path)?;
    if path.exists() {
        ensure_existing_directory_not_symlink(path)?;
    } else if create {
        fs::create_dir_all(path)
            .map_err(|source| io_error("create directory", path.to_owned(), source))?;
        ensure_existing_directory_not_symlink(path)?;
    } else {
        return Ok(path.to_owned());
    }
    fs::canonicalize(path).map_err(|source| io_error("canonicalize", path.to_owned(), source))
}

fn ensure_confined_directory(root: &Path, directory: &Path) -> Result<PathBuf, FileMutationError> {
    ensure_path_within_lexical(directory, root)?;
    let relative = directory
        .strip_prefix(root)
        .expect("lexically confined directory has the root prefix");
    let mut current = root.to_owned();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err(FileMutationError::OutsideRoot {
                path: directory.to_owned(),
                root: root.to_owned(),
            });
        };
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(FileMutationError::SymbolicLink { path: current });
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(FileMutationError::NotADirectory { path: current });
            }
            Ok(_) => {}
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)
                    .map_err(|source| io_error("create directory", current.clone(), source))?;
            }
            Err(source) => return Err(io_error("inspect", current, source)),
        }
        let canonical = fs::canonicalize(&current)
            .map_err(|source| io_error("canonicalize", current.clone(), source))?;
        ensure_path_within(&canonical, root)?;
        current = canonical;
    }
    Ok(current)
}

fn ensure_existing_directory_not_symlink(path: &Path) -> Result<(), FileMutationError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|source| io_error("inspect", path.to_owned(), source))?;
    if metadata.file_type().is_symlink() {
        Err(FileMutationError::SymbolicLink {
            path: path.to_owned(),
        })
    } else if !metadata.is_dir() {
        Err(FileMutationError::NotADirectory {
            path: path.to_owned(),
        })
    } else {
        Ok(())
    }
}

fn reject_symlink(path: &Path) -> Result<(), FileMutationError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(FileMutationError::SymbolicLink {
            path: path.to_owned(),
        }),
        Ok(_) => Ok(()),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(io_error("inspect", path.to_owned(), source)),
    }
}

fn safe_file_name(path: &Path) -> Result<&std::ffi::OsStr, FileMutationError> {
    path.file_name()
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .ok_or_else(|| FileMutationError::NotAFile {
            path: path.to_owned(),
        })
}

fn validate_library_source(
    path: &Path,
    kind: InstalledLibraryKind,
) -> Result<(), FileMutationError> {
    reject_symlink(path)?;
    let extension_matches = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(kind.extension()));
    if !extension_matches {
        return Err(FileMutationError::WrongLibraryExtension {
            path: path.to_owned(),
            expected_extension: kind.extension(),
        });
    }
    canonical_file(path).map(|_| ())
}

fn canonical_file(path: &Path) -> Result<PathBuf, FileMutationError> {
    reject_symlink(path)?;
    let canonical = fs::canonicalize(path)
        .map_err(|source| io_error("canonicalize", path.to_owned(), source))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|source| io_error("inspect", canonical.clone(), source))?;
    if metadata.is_file() {
        Ok(canonical)
    } else {
        Err(FileMutationError::NotAFile { path: canonical })
    }
}

fn existing_regular_file(path: &Path) -> Result<Option<PathBuf>, FileMutationError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(FileMutationError::SymbolicLink {
            path: path.to_owned(),
        }),
        Ok(metadata) if !metadata.is_file() => Err(FileMutationError::NotAFile {
            path: path.to_owned(),
        }),
        Ok(_) => fs::canonicalize(path)
            .map(Some)
            .map_err(|source| io_error("canonicalize", path.to_owned(), source)),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io_error("inspect", path.to_owned(), source)),
    }
}

fn validate_direct_child(parent: &Path, path: &Path) -> Result<(), FileMutationError> {
    ensure_path_within_lexical(path, parent)?;
    if path.parent() == Some(parent) {
        Ok(())
    } else {
        Err(FileMutationError::OutsideRoot {
            path: path.to_owned(),
            root: parent.to_owned(),
        })
    }
}

fn ensure_path_within(path: &Path, root: &Path) -> Result<(), FileMutationError> {
    if path.starts_with(root) {
        Ok(())
    } else {
        Err(FileMutationError::OutsideRoot {
            path: path.to_owned(),
            root: root.to_owned(),
        })
    }
}

fn ensure_path_within_lexical(path: &Path, root: &Path) -> Result<(), FileMutationError> {
    if path.starts_with(root)
        && !path
            .strip_prefix(root)
            .expect("starts_with guarantees strip_prefix")
            .components()
            .any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
    {
        Ok(())
    } else {
        Err(FileMutationError::OutsideRoot {
            path: path.to_owned(),
            root: root.to_owned(),
        })
    }
}

fn atomic_copy(
    source: &Path,
    destination: &Path,
    overwrite: bool,
) -> Result<u64, FileMutationError> {
    let parent = destination
        .parent()
        .ok_or_else(|| FileMutationError::OutsideRoot {
            path: destination.to_owned(),
            root: destination.to_owned(),
        })?;
    ensure_existing_directory_not_symlink(parent)?;
    let mut input = File::open(source)
        .map_err(|source_error| io_error("open source", source.to_owned(), source_error))?;
    let mut temporary = Builder::new()
        .prefix(".sh3d-copy-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|source_error| {
            io_error("create temporary file", parent.to_owned(), source_error)
        })?;
    let copied = std::io::copy(&mut input, &mut temporary)
        .and_then(|bytes| {
            temporary.flush()?;
            temporary.as_file().sync_all()?;
            Ok(bytes)
        })
        .map_err(|source_error| io_error("copy", destination.to_owned(), source_error))?;
    let persist_result = if overwrite {
        temporary.persist(destination).map(|_| ())
    } else {
        temporary.persist_noclobber(destination).map(|_| ())
    };
    persist_result.map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            FileMutationError::AlreadyExists {
                path: destination.to_owned(),
            }
        } else {
            io_error("replace", destination.to_owned(), error.error)
        }
    })?;
    Ok(copied)
}

fn preference_asset_kind(key: UserPreferenceKey) -> Option<PreferenceAssetKind> {
    match key {
        UserPreferenceKey::FurnitureIcon | UserPreferenceKey::FurnitureModel => {
            Some(PreferenceAssetKind::Furniture)
        }
        UserPreferenceKey::TextureImage | UserPreferenceKey::RecentTextureImage => {
            Some(PreferenceAssetKind::Texture)
        }
        _ => None,
    }
}

fn allocate_asset_path(
    root: &Path,
    kind: PreferenceAssetKind,
) -> Result<PathBuf, FileMutationError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    for _ in 0..1024 {
        let sequence = NEXT_ASSET_NAME.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(
            "{}{timestamp}-{}-{sequence}.pref",
            kind.prefix(),
            std::process::id()
        ));
        if !path.exists() {
            validate_direct_child(root, &path)?;
            return Ok(path);
        }
    }
    Err(FileMutationError::AlreadyExists {
        path: root.join(format!("{}*.pref", kind.prefix())),
    })
}

fn validate_archive_entry(entry: &str) -> Result<String, FileMutationError> {
    if entry.is_empty()
        || entry.contains('\\')
        || entry.contains('\0')
        || entry.starts_with('/')
        || entry
            .split('/')
            .any(|component| component.is_empty() || matches!(component, "." | ".."))
    {
        Err(FileMutationError::UnsafeArchiveEntry {
            entry: entry.to_owned(),
        })
    } else {
        Ok(entry.to_owned())
    }
}

fn validate_pref_asset_basename(path: &Path) -> Result<(), FileMutationError> {
    let name = safe_file_name(path)?.to_string_lossy();
    if (name.starts_with("Furniture-3-") || name.starts_with("Texture-3-"))
        && name.ends_with(".pref")
    {
        Ok(())
    } else {
        Err(FileMutationError::InvalidPreferenceKey {
            key: name.into_owned(),
        })
    }
}

fn move_to_quarantine(
    source: &Path,
    quarantine: &Path,
    file_name: &std::ffi::OsStr,
) -> Result<PathBuf, FileMutationError> {
    let base = file_name.to_string_lossy();
    for suffix in 0..=u32::MAX {
        let name = if suffix == 0 {
            format!("{base}.removed")
        } else {
            format!("{base}.removed-{suffix}")
        };
        let path = quarantine.join(name);
        validate_direct_child(quarantine, &path)?;
        match atomic_copy(source, &path, false) {
            Ok(_) => {
                if let Err(source_error) = fs::remove_file(source) {
                    let _ = fs::remove_file(&path);
                    return Err(io_error(
                        "finish quarantine",
                        source.to_owned(),
                        source_error,
                    ));
                }
                return Ok(path);
            }
            Err(FileMutationError::AlreadyExists { .. }) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(FileMutationError::AlreadyExists {
        path: quarantine.join(base.as_ref()),
    })
}

fn io_error(operation: &'static str, path: PathBuf, source: std::io::Error) -> FileMutationError {
    FileMutationError::Io {
        operation,
        path,
        source,
    }
}

/// Returns the local files currently referenced by preferences. This helper is
/// useful to audit an orphan plan without granting mutation authority.
pub fn referenced_local_preference_files(
    bookkeeping: &ImportedContentBookkeeping,
) -> &BTreeSet<PathBuf> {
    &bookkeeping.referenced_preference_files
}

/// Resolves the physical local file for a typed preference-content locator.
pub fn preference_locator_file(locator: &PreferenceContentLocator) -> Option<&Path> {
    match locator {
        PreferenceContentLocator::File(path) => Some(path),
        PreferenceContentLocator::ArchiveEntry { archive_path, .. } => Some(archive_path),
        PreferenceContentLocator::Url(_) | PreferenceContentLocator::Malformed => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    struct Fixture {
        _temporary: TempDir,
        preferences_root: PathBuf,
        primary_application_root: PathBuf,
        secondary_application_root: PathBuf,
        source_root: PathBuf,
        mutator: FileUserPreferencesMutator,
    }

    impl Fixture {
        fn new() -> Self {
            let temporary = tempdir().unwrap();
            let preferences_root = temporary.path().join("preferences");
            let primary_application_root = temporary.path().join("application-primary");
            let secondary_application_root = temporary.path().join("application-secondary");
            let source_root = temporary.path().join("sources");
            fs::create_dir(&source_root).unwrap();
            let mutator = FileUserPreferencesMutator::new(FileUserPreferencesPaths::new(
                &preferences_root,
                [&primary_application_root, &secondary_application_root],
            ))
            .unwrap();
            Self {
                _temporary: temporary,
                preferences_root,
                primary_application_root,
                secondary_application_root,
                source_root,
                mutator,
            }
        }

        fn source(&self, folder: &str, name: &str, contents: &[u8]) -> PathBuf {
            let folder = self.source_root.join(folder);
            fs::create_dir_all(&folder).unwrap();
            let path = folder.join(name);
            fs::write(&path, contents).unwrap();
            path
        }
    }

    #[test]
    fn roots_must_be_absolute_and_an_application_root_is_required() {
        assert!(matches!(
            FileUserPreferencesMutator::new(FileUserPreferencesPaths::new(
                "relative-preferences",
                [PathBuf::from("C:/application")]
            )),
            Err(FileMutationError::RootNotAbsolute { .. })
        ));
        let directory = tempdir().unwrap();
        let filesystem_root = directory.path().ancestors().last().unwrap();
        assert!(matches!(
            FileUserPreferencesMutator::new(FileUserPreferencesPaths::new(
                filesystem_root,
                [directory.path().join("application")]
            )),
            Err(FileMutationError::RootTooBroad { .. })
        ));
        assert!(matches!(
            FileUserPreferencesMutator::new(FileUserPreferencesPaths::new(
                directory.path(),
                std::iter::empty::<PathBuf>()
            )),
            Err(FileMutationError::MissingApplicationRoot)
        ));
    }

    #[test]
    fn library_install_uses_original_name_atomic_replace_and_refuse_policy() {
        let fixture = Fixture::new();
        let first = fixture.source("first", "chairs-2.sh3f", b"version two");
        let outcome = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Furniture,
                &first,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap();
        assert_eq!(
            outcome.destination,
            fs::canonicalize(&fixture.primary_application_root)
                .unwrap()
                .join(crate::FURNITURE_LIBRARY_FOLDER)
                .join("chairs-2.sh3f")
        );
        assert!(!outcome.replaced_existing);
        assert_eq!(outcome.bytes_copied, 11);
        assert_eq!(fs::read(&outcome.destination).unwrap(), b"version two");
        assert!(
            fixture
                .mutator
                .library_exists(InstalledLibraryKind::Furniture, &first)
                .unwrap()
        );

        let second = fixture.source("second", "chairs-2.sh3f", b"replacement");
        assert!(matches!(
            fixture.mutator.install_library(
                InstalledLibraryKind::Furniture,
                &second,
                LibraryOverwritePolicy::Refuse
            ),
            Err(FileMutationError::AlreadyExists { .. })
        ));
        assert_eq!(fs::read(&outcome.destination).unwrap(), b"version two");

        let replaced = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Furniture,
                &second,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap();
        assert!(replaced.replaced_existing);
        assert_eq!(fs::read(&replaced.destination).unwrap(), b"replacement");

        let self_import = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Furniture,
                &replaced.destination,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap();
        assert!(self_import.source_was_installed_file);
        assert_eq!(self_import.bytes_copied, 0);
        assert_eq!(fs::read(&replaced.destination).unwrap(), b"replacement");
    }

    #[test]
    fn library_types_and_java_version_listing_are_enforced() {
        let fixture = Fixture::new();
        let wrong = fixture.source("wrong", "wood.sh3t", b"texture");
        assert!(matches!(
            fixture.mutator.install_library(
                InstalledLibraryKind::Furniture,
                &wrong,
                LibraryOverwritePolicy::Replace
            ),
            Err(FileMutationError::WrongLibraryExtension { .. })
        ));

        for name in ["chairs-2.sh3f", "chairs-10.sh3f"] {
            let source = fixture.source("versions", name, name.as_bytes());
            fixture
                .mutator
                .install_library(
                    InstalledLibraryKind::Furniture,
                    source,
                    LibraryOverwritePolicy::Replace,
                )
                .unwrap();
        }
        let secondary = fixture
            .secondary_application_root
            .join(crate::FURNITURE_LIBRARY_FOLDER);
        fs::create_dir_all(&secondary).unwrap();
        fs::write(secondary.join("chairs-20.sh3f"), b"secondary").unwrap();

        assert_eq!(
            fixture
                .mutator
                .installed_library_paths(InstalledLibraryKind::Furniture)
                .unwrap()
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            ["chairs-10.sh3f", "chairs-2.sh3f", "chairs-20.sh3f"]
        );
    }

    #[test]
    fn installed_library_removal_is_quarantined_and_restorable() {
        let fixture = Fixture::new();
        let source = fixture.source("library", "translations.sh3l", b"language library");
        let installed = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Language,
                source,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap()
            .destination;
        assert!(
            fixture
                .mutator
                .is_library_deletable(InstalledLibraryKind::Language, &installed)
                .unwrap()
        );

        let removal = fixture
            .mutator
            .remove_library(InstalledLibraryKind::Language, &installed)
            .unwrap();
        assert!(!installed.exists());
        assert!(removal.quarantine_path.exists());
        assert!(
            removal.quarantine_path.starts_with(
                fs::canonicalize(&fixture.primary_application_root)
                    .unwrap()
                    .join(QUARANTINE_FOLDER)
            )
        );
        fixture.mutator.restore_quarantined(&removal).unwrap();
        assert_eq!(fs::read(&installed).unwrap(), b"language library");
        assert!(!removal.quarantine_path.exists());

        let outside = fixture.source("outside", "other.sh3l", b"external");
        assert!(matches!(
            fixture
                .mutator
                .remove_library(InstalledLibraryKind::Language, outside),
            Err(FileMutationError::OutsideRoot { .. })
        ));
    }

    #[test]
    fn readonly_installed_library_is_not_deletable() {
        let fixture = Fixture::new();
        let source = fixture.source("readonly", "locked.sh3t", b"locked");
        let installed = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Textures,
                source,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap()
            .destination;
        let original_permissions = fs::metadata(&installed).unwrap().permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&installed, permissions).unwrap();
        assert!(
            !fixture
                .mutator
                .is_library_deletable(InstalledLibraryKind::Textures, &installed)
                .unwrap()
        );
        assert!(matches!(
            fixture
                .mutator
                .remove_library(InstalledLibraryKind::Textures, &installed),
            Err(FileMutationError::NotWritable { .. })
        ));
        fs::set_permissions(&installed, original_permissions).unwrap();
    }

    #[test]
    fn preference_asset_copy_updates_only_the_requested_xml_key() {
        let fixture = Fixture::new();
        let icon = fixture.source("content", "icon.png", b"icon bytes");
        let archive = fixture.source("content", "textures.zip", b"archive bytes");
        let mut preferences = PortablePreferences::new();
        preferences.insert("unknown.future.key", "preserved");

        let furniture = fixture
            .mutator
            .install_preference_asset(
                &mut preferences,
                UserPreferenceKey::FurnitureIcon,
                1,
                icon,
                None,
            )
            .unwrap();
        assert!(
            furniture
                .asset_path
                .starts_with(fs::canonicalize(&fixture.preferences_root).unwrap())
        );
        assert!(
            furniture
                .asset_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Furniture-3-")
        );
        assert!(furniture.stored_value.starts_with("file:Furniture-3-"));
        assert_eq!(fs::read(&furniture.asset_path).unwrap(), b"icon bytes");

        let texture = fixture
            .mutator
            .install_preference_asset(
                &mut preferences,
                UserPreferenceKey::TextureImage,
                3,
                archive,
                Some("images/wood.png"),
            )
            .unwrap();
        assert!(texture.stored_value.starts_with("jar:file:Texture-3-"));
        assert!(texture.stored_value.ends_with("!/images/wood.png"));
        assert_eq!(preferences.get("unknown.future.key"), Some("preserved"));
        assert_eq!(
            preferences.get("furnitureIcon#1"),
            Some(furniture.stored_value.as_str())
        );
        assert_eq!(
            preferences.get("textureImage#3"),
            Some(texture.stored_value.as_str())
        );
    }

    #[test]
    fn unsafe_content_keys_entries_and_zero_indices_are_rejected() {
        let fixture = Fixture::new();
        let source = fixture.source("content", "asset.bin", b"asset");
        let mut preferences = PortablePreferences::new();
        assert!(matches!(
            fixture.mutator.install_preference_asset(
                &mut preferences,
                UserPreferenceKey::Language,
                1,
                &source,
                None
            ),
            Err(FileMutationError::InvalidPreferenceKey { .. })
        ));
        assert!(matches!(
            fixture.mutator.install_preference_asset(
                &mut preferences,
                UserPreferenceKey::FurnitureModel,
                0,
                &source,
                None
            ),
            Err(FileMutationError::InvalidPreferenceKey { .. })
        ));
        assert!(matches!(
            fixture.mutator.install_preference_asset(
                &mut preferences,
                UserPreferenceKey::FurnitureModel,
                1,
                source,
                Some("../escape.obj")
            ),
            Err(FileMutationError::UnsafeArchiveEntry { .. })
        ));
        assert!(preferences.properties().is_empty());
        assert!(!fixture.preferences_root.exists());
    }

    #[test]
    fn orphan_plan_quarantines_only_unreferenced_pref_assets_and_can_restore() {
        let fixture = Fixture::new();
        let source = fixture.source("content", "asset.bin", b"asset");
        let mut preferences = PortablePreferences::new();
        let live = fixture
            .mutator
            .install_preference_asset(
                &mut preferences,
                UserPreferenceKey::FurnitureIcon,
                1,
                &source,
                None,
            )
            .unwrap();
        let orphan = fixture
            .mutator
            .install_preference_asset(
                &mut preferences,
                UserPreferenceKey::FurnitureModel,
                1,
                source,
                None,
            )
            .unwrap();
        preferences.remove("furnitureModel#1");
        fs::write(fixture.preferences_root.join("unrelated.pref"), b"keep").unwrap();

        let plan = fixture.mutator.plan_orphan_cleanup(&preferences).unwrap();
        assert_eq!(
            plan.candidates.as_slice(),
            std::slice::from_ref(&orphan.asset_path)
        );
        preferences.insert("furnitureModel#1", &orphan.stored_value);
        assert!(matches!(
            fixture.mutator.execute_orphan_cleanup(&preferences, &plan),
            Err(FileMutationError::StaleCleanupPlan)
        ));
        assert!(orphan.asset_path.exists());
        preferences.remove("furnitureModel#1");
        let plan = fixture.mutator.plan_orphan_cleanup(&preferences).unwrap();
        let quarantined = fixture
            .mutator
            .execute_orphan_cleanup(&preferences, &plan)
            .unwrap();
        assert_eq!(quarantined.len(), 1);
        assert!(!orphan.asset_path.exists());
        assert!(live.asset_path.exists());
        assert!(fixture.preferences_root.join("unrelated.pref").exists());
        fixture
            .mutator
            .restore_quarantined(&quarantined[0])
            .unwrap();
        assert_eq!(fs::read(&orphan.asset_path).unwrap(), b"asset");

        let outside_plan = OrphanCleanupPlan {
            preferences_root: fixture.source_root.clone(),
            candidates: vec![fixture.source_root.join("outside.pref")],
        };
        assert!(matches!(
            fixture
                .mutator
                .execute_orphan_cleanup(&preferences, &outside_plan),
            Err(FileMutationError::OutsideRoot { .. })
        ));
    }

    #[test]
    fn symlink_sources_and_installed_targets_are_rejected_when_supported() {
        let fixture = Fixture::new();
        let source = fixture.source("links", "real.sh3f", b"real");
        let link = fixture.source_root.join("links").join("linked.sh3f");
        if create_file_symlink(&source, &link).is_err() {
            return;
        }
        assert!(matches!(
            fixture.mutator.install_library(
                InstalledLibraryKind::Furniture,
                link,
                LibraryOverwritePolicy::Replace
            ),
            Err(FileMutationError::SymbolicLink { .. })
        ));

        let library_folder = fixture
            .primary_application_root
            .join(crate::FURNITURE_LIBRARY_FOLDER);
        fs::create_dir_all(&library_folder).unwrap();
        let installed_link = library_folder.join("linked.sh3f");
        if create_file_symlink(&source, &installed_link).is_ok() {
            assert!(matches!(
                fixture
                    .mutator
                    .remove_library(InstalledLibraryKind::Furniture, installed_link),
                Err(FileMutationError::SymbolicLink { .. })
            ));
        }
    }

    #[test]
    fn symlinked_quarantine_component_is_rejected_before_writing_outside_root() {
        let fixture = Fixture::new();
        let source = fixture.source("links", "real.sh3f", b"real");
        let installed = fixture
            .mutator
            .install_library(
                InstalledLibraryKind::Furniture,
                source,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap()
            .destination;
        let outside = fixture.source_root.join("outside-quarantine");
        fs::create_dir(&outside).unwrap();
        let quarantine_link = fixture.primary_application_root.join(QUARANTINE_FOLDER);
        if create_directory_symlink(&outside, &quarantine_link).is_err() {
            return;
        }
        assert!(matches!(
            fixture
                .mutator
                .remove_library(InstalledLibraryKind::Furniture, &installed),
            Err(FileMutationError::SymbolicLink { .. })
        ));
        assert!(installed.exists());
        assert!(!outside.join(LIBRARY_QUARANTINE_FOLDER).exists());
    }

    #[cfg(unix)]
    fn create_file_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(source, target)
    }

    #[cfg(unix)]
    fn create_directory_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(source, target)
    }

    #[cfg(windows)]
    fn create_file_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_file(source, target)
    }

    #[cfg(windows)]
    fn create_directory_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_dir(source, target)
    }
}
