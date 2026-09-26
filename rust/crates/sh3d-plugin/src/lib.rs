//! Inspection and lifecycle foundations for legacy Sweet Home 3D `.sh3p`
//! application plug-ins.
//!
//! The original format is executable Java bytecode. This crate deliberately
//! separates deterministic archive/metadata/class validation from execution:
//! metadata and install ordering can be matched without silently claiming that
//! arbitrary Java plug-ins can execute in a Rust process.

use java_properties::PropertiesIter;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::ZipArchive;

mod bridge;
mod java_bridge;

pub use bridge::{
    BridgeDiagnostic, BridgeDiagnosticKind, BridgeDiagnosticStage, BridgeDirectoryDiscovery,
    BridgeDiscovery, BridgeLimits, DesktopPluginHost, LegacyJavaBoundary, PluginActionHandle,
    PluginActionRegistration, PluginBridgeAction, PluginBridgeCommand, PluginBridgeError,
    PluginBridgePlugin, PluginBridgeRuntime, PluginHomeSnapshot, PluginHostAccess,
    PluginInvocation, PluginInvocationKind, PluginResource, PluginRuntimeError,
    discover_plugin_bridge_directory, discover_plugin_bridges, legacy_java_execution_boundary,
};
pub use java_bridge::{
    ControlledJavaPlugin, JavaActionHandle, JavaBridgeCall, JavaBridgeEvent, JavaBridgeEventKind,
    JavaBridgeLimits, JavaDesktopState, JavaExecutionError, JavaHomeMutation,
    JavaNativeLibraryApproval, JavaPluginAction, JavaPluginCapabilities, JavaPluginHostConfig,
    JavaPluginInfo, JavaPluginSession, JavaPreferences, JavaRemoteError, JavaUndoState,
};

pub const CURRENT_APPLICATION_VERSION: u64 = 7400;
pub const REFERENCE_JAVA_VERSION: &str = "1.8.0_502";
pub const PLUGIN_LIBRARY_TYPE: &str = "Plugin";
pub const APPLICATION_PLUGIN_FAMILY: &str = "ApplicationPlugin";
pub const LEGACY_PLUGIN_RUNTIME_GAP: &str = "Legacy Java plug-ins may be executed only through the explicit ControlledJavaPlugin out-of-process host, which supplies real Sweet Home 3D Home, HomeController, UserPreferences, and UndoableEditSupport objects and synchronizes Home XML/object IDs over bounded capability-authenticated loopback IPC. Separately approved trusted capabilities provide Swing EDT/window lifecycle and digest-pinned native library deployment. The child process cannot become a native child of an arbitrary Rust HWND through public AWT APIs; embedded JVM execution and unapproved archives remain unsupported.";

const BASE_PROPERTIES_NAME: &str = "ApplicationPlugin.properties";
const PLUGIN_SUPER_CLASS: &str = "com/eteks/sweethome3d/plugin/Plugin";
const CLASS_MAGIC: u32 = 0xCAFE_BABE;
const ACC_PUBLIC: u16 = 0x0001;
const ACC_ABSTRACT: u16 = 0x0400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginLimits {
    pub max_archive_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_metadata_bytes: usize,
    pub max_class_bytes: usize,
    pub max_class_hierarchy_depth: usize,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            max_archive_entries: 100_000,
            max_entry_bytes: 16 * 1024 * 1024,
            max_total_metadata_bytes: 64 * 1024 * 1024,
            max_class_bytes: 16 * 1024 * 1024,
            max_class_hierarchy_depth: 64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMetadata {
    pub location: PathBuf,
    pub properties_entry: String,
    pub family: String,
    pub id: Option<String>,
    pub name: String,
    pub class_name: String,
    pub description: String,
    pub version: String,
    pub license: String,
    pub provider: String,
    pub application_minimum_version: String,
    pub java_minimum_version: String,
    pub application_compatible: bool,
    pub reference_java_compatible: bool,
    pub class_validation: PluginClassValidation,
    pub runtime_support: PluginRuntimeSupport,
}

impl PluginMetadata {
    pub fn java_reference_loadable(&self) -> bool {
        self.application_compatible
            && self.reference_java_compatible
            && self.class_validation == PluginClassValidation::Valid
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginRuntimeSupport {
    LegacyJavaRequiresJvm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginClassValidation {
    Valid,
    MissingClass { entry: String },
    MalformedClass { message: String },
    NameMismatch { expected: String, actual: String },
    NotPublic,
    Abstract,
    MissingPublicNoArgConstructor,
    NotPluginSubclass { terminal_super: String },
    HierarchyCycle,
    HierarchyTooDeep { limit: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginIssue {
    pub entry: Option<String>,
    pub kind: PluginIssueKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginIssueKind {
    MalformedProperties { message: String },
    MissingProperty { key: &'static str },
    IncompatibleApplicationVersion { required: String },
    IncompatibleJavaVersion { required: String, available: String },
    InvalidClass(PluginClassValidation),
    DuplicateName { name: String },
    EntryTooLarge { size: u64, limit: usize },
    MetadataLimitExceeded { limit: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginArchiveInspection {
    pub location: PathBuf,
    pub plugins: Vec<PluginMetadata>,
    pub issues: Vec<PluginIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDirectoryInspection {
    pub archives: Vec<PluginArchiveInspection>,
    /// Matches the Java manager's `TreeMap<String, PluginLibrary>`: the first
    /// compatible plug-in found in reverse filename-version order wins by name,
    /// and the exposed collection is alphabetically ordered by name.
    pub java_reference_libraries: Vec<PluginMetadata>,
    pub unreadable_files: Vec<(PathBuf, String)>,
}

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("failed to read plug-in archive {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid plug-in ZIP {path}: {source}")]
    Zip {
        path: PathBuf,
        #[source]
        source: zip::result::ZipError,
    },
    #[error("plug-in archive {path} has {count} entries, limit is {limit}")]
    EntryCount {
        path: PathBuf,
        count: usize,
        limit: usize,
    },
    #[error("failed to enumerate plug-in directory {path}: {source}")]
    Directory {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginReplacePolicy {
    Refuse,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginInstallOutcome {
    Installed {
        destination: PathBuf,
    },
    Replaced {
        destination: PathBuf,
        previous: QuarantinedPlugin,
    },
    Unchanged {
        destination: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantinedPlugin {
    pub original_path: PathBuf,
    pub quarantine_path: PathBuf,
}

#[derive(Debug, Error)]
pub enum PluginStoreError {
    #[error("at least one absolute plug-in folder is required")]
    MissingRoot,
    #[error("plug-in folder must be absolute: {0}")]
    RelativeRoot(PathBuf),
    #[error("source has no usable file name: {0}")]
    MissingFileName(PathBuf),
    #[error("plug-in path isn't a direct child of a configured folder: {0}")]
    OutsideRoot(PathBuf),
    #[error("symbolic links aren't accepted in the plug-in store: {0}")]
    Symlink(PathBuf),
    #[error("plug-in destination already exists: {0}")]
    AlreadyExists(PathBuf),
    #[error("plug-in restore destination already exists: {0}")]
    RestoreConflict(PathBuf),
    #[error("plug-in file operation failed for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to persist plug-in temporary file at {path}: {source}")]
    Persist {
        path: PathBuf,
        #[source]
        source: tempfile::PersistError,
    },
}

/// Filesystem lifecycle matching `PluginManager`'s first-folder/basename rule,
/// with atomic copies and recoverable quarantine moves.
#[derive(Debug, Clone)]
pub struct PluginStore {
    roots: Vec<PathBuf>,
}

impl PluginStore {
    pub fn new(roots: impl IntoIterator<Item = PathBuf>) -> Result<Self, PluginStoreError> {
        let roots = roots.into_iter().collect::<Vec<_>>();
        if roots.is_empty() {
            return Err(PluginStoreError::MissingRoot);
        }
        if let Some(relative) = roots.iter().find(|root| !root.is_absolute()) {
            return Err(PluginStoreError::RelativeRoot(relative.clone()));
        }
        Ok(Self { roots })
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub fn plugin_exists(
        &self,
        source_or_name: impl AsRef<Path>,
    ) -> Result<bool, PluginStoreError> {
        let name = source_or_name
            .as_ref()
            .file_name()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| PluginStoreError::MissingFileName(source_or_name.as_ref().to_owned()))?;
        match std::fs::symlink_metadata(&self.roots[0]) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(source) => {
                return Err(PluginStoreError::Io {
                    path: self.roots[0].clone(),
                    source,
                });
            }
            Ok(_) => {}
        }
        let root = self.prepare_root(&self.roots[0])?;
        let destination = root.join(name);
        self.validate_direct_child(&root, &destination)?;
        Ok(destination.exists())
    }

    pub fn install(
        &self,
        source: impl AsRef<Path>,
        policy: PluginReplacePolicy,
    ) -> Result<PluginInstallOutcome, PluginStoreError> {
        let source = source.as_ref();
        reject_symlink(source)?;
        let source = canonical_file(source)?;
        let name = source
            .file_name()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| PluginStoreError::MissingFileName(source.clone()))?;
        let root = self.prepare_root(&self.roots[0])?;
        let destination = root.join(name);
        self.validate_direct_child(&root, &destination)?;
        if destination.exists() {
            reject_symlink(&destination)?;
            if canonical_file(&destination)? == source {
                return Ok(PluginInstallOutcome::Unchanged { destination });
            }
            if policy == PluginReplacePolicy::Refuse {
                return Err(PluginStoreError::AlreadyExists(destination));
            }
        }

        let mut temporary =
            tempfile::NamedTempFile::new_in(&root).map_err(|source| PluginStoreError::Io {
                path: root.clone(),
                source,
            })?;
        let mut input = File::open(&source).map_err(|error| PluginStoreError::Io {
            path: source.clone(),
            source: error,
        })?;
        std::io::copy(&mut input, &mut temporary).map_err(|source| PluginStoreError::Io {
            path: destination.clone(),
            source,
        })?;
        temporary.flush().map_err(|source| PluginStoreError::Io {
            path: destination.clone(),
            source,
        })?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|source| PluginStoreError::Io {
                path: destination.clone(),
                source,
            })?;

        let previous = if destination.exists() {
            Some(self.quarantine_validated(&root, &destination)?)
        } else {
            None
        };
        match temporary.persist(&destination) {
            Ok(_) => match previous {
                Some(previous) => Ok(PluginInstallOutcome::Replaced {
                    destination,
                    previous,
                }),
                None => Ok(PluginInstallOutcome::Installed { destination }),
            },
            Err(source) => {
                if let Some(previous) = &previous {
                    let _ = std::fs::rename(&previous.quarantine_path, &previous.original_path);
                }
                Err(PluginStoreError::Persist {
                    path: destination,
                    source,
                })
            }
        }
    }

    pub fn remove(
        &self,
        installed: impl AsRef<Path>,
    ) -> Result<QuarantinedPlugin, PluginStoreError> {
        let installed = installed.as_ref();
        reject_symlink(installed)?;
        let (root, installed) = self.configured_direct_child(installed)?;
        self.quarantine_validated(&root, &installed)
    }

    pub fn restore(&self, removal: &QuarantinedPlugin) -> Result<(), PluginStoreError> {
        reject_symlink(&removal.quarantine_path)?;
        let (root, original) = self.configured_direct_child_parent(&removal.original_path)?;
        let quarantine = self.prepare_quarantine(&root)?;
        let canonical_quarantine = canonical_file(&removal.quarantine_path)?;
        if canonical_quarantine.parent() != Some(quarantine.as_path()) {
            return Err(PluginStoreError::OutsideRoot(
                removal.quarantine_path.clone(),
            ));
        }
        if original.exists() {
            return Err(PluginStoreError::RestoreConflict(original));
        }
        std::fs::rename(&canonical_quarantine, &original).map_err(|source| PluginStoreError::Io {
            path: original,
            source,
        })
    }

    fn configured_direct_child(&self, path: &Path) -> Result<(PathBuf, PathBuf), PluginStoreError> {
        let canonical = canonical_file(path)?;
        for configured in &self.roots {
            let root = self.prepare_root(configured)?;
            if canonical.parent() == Some(root.as_path()) {
                return Ok((root, canonical));
            }
        }
        Err(PluginStoreError::OutsideRoot(path.to_owned()))
    }

    fn configured_direct_child_parent(
        &self,
        path: &Path,
    ) -> Result<(PathBuf, PathBuf), PluginStoreError> {
        for configured in &self.roots {
            let root = self.prepare_root(configured)?;
            let candidate = root.join(
                path.file_name()
                    .ok_or_else(|| PluginStoreError::MissingFileName(path.to_owned()))?,
            );
            if candidate == path {
                self.validate_direct_child(&root, &candidate)?;
                return Ok((root, candidate));
            }
        }
        Err(PluginStoreError::OutsideRoot(path.to_owned()))
    }

    fn quarantine_validated(
        &self,
        root: &Path,
        installed: &Path,
    ) -> Result<QuarantinedPlugin, PluginStoreError> {
        self.validate_direct_child(root, installed)?;
        let quarantine = self.prepare_quarantine(root)?;
        let name = installed
            .file_name()
            .ok_or_else(|| PluginStoreError::MissingFileName(installed.to_owned()))?;
        for suffix in 0u32..=u32::MAX {
            let candidate = if suffix == 0 {
                quarantine.join(name)
            } else {
                quarantine.join(format!("{suffix}-{}", name.to_string_lossy()))
            };
            self.validate_direct_child(&quarantine, &candidate)?;
            if !candidate.exists() {
                std::fs::rename(installed, &candidate).map_err(|source| PluginStoreError::Io {
                    path: installed.to_owned(),
                    source,
                })?;
                return Ok(QuarantinedPlugin {
                    original_path: installed.to_owned(),
                    quarantine_path: candidate,
                });
            }
        }
        unreachable!("u32 quarantine namespace exhausted")
    }

    fn prepare_root(&self, configured: &Path) -> Result<PathBuf, PluginStoreError> {
        match std::fs::symlink_metadata(configured) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(PluginStoreError::Symlink(configured.to_owned()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(configured).map_err(|source| PluginStoreError::Io {
                    path: configured.to_owned(),
                    source,
                })?;
            }
            Err(source) => {
                return Err(PluginStoreError::Io {
                    path: configured.to_owned(),
                    source,
                });
            }
        }
        configured
            .canonicalize()
            .map_err(|source| PluginStoreError::Io {
                path: configured.to_owned(),
                source,
            })
    }

    fn prepare_quarantine(&self, root: &Path) -> Result<PathBuf, PluginStoreError> {
        let quarantine = root.join(".sh3d-plugin-quarantine");
        match std::fs::symlink_metadata(&quarantine) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(PluginStoreError::Symlink(quarantine));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&quarantine).map_err(|source| PluginStoreError::Io {
                    path: quarantine.clone(),
                    source,
                })?;
            }
            Err(source) => {
                return Err(PluginStoreError::Io {
                    path: quarantine,
                    source,
                });
            }
        }
        let quarantine = quarantine
            .canonicalize()
            .map_err(|source| PluginStoreError::Io {
                path: quarantine.clone(),
                source,
            })?;
        if quarantine.parent() != Some(root) {
            return Err(PluginStoreError::OutsideRoot(quarantine));
        }
        Ok(quarantine)
    }

    fn validate_direct_child(&self, root: &Path, path: &Path) -> Result<(), PluginStoreError> {
        if path.parent() != Some(root) {
            Err(PluginStoreError::OutsideRoot(path.to_owned()))
        } else {
            Ok(())
        }
    }
}

fn reject_symlink(path: &Path) -> Result<(), PluginStoreError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|source| PluginStoreError::Io {
        path: path.to_owned(),
        source,
    })?;
    if metadata.file_type().is_symlink() {
        Err(PluginStoreError::Symlink(path.to_owned()))
    } else {
        Ok(())
    }
}

fn canonical_file(path: &Path) -> Result<PathBuf, PluginStoreError> {
    path.canonicalize().map_err(|source| PluginStoreError::Io {
        path: path.to_owned(),
        source,
    })
}

pub fn inspect_plugin_archive(
    path: impl AsRef<Path>,
    locale: &str,
    limits: PluginLimits,
) -> Result<PluginArchiveInspection, PluginError> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| PluginError::Io {
        path: path.to_owned(),
        source,
    })?;
    inspect_plugin_reader(file, path, locale, limits)
}

pub fn inspect_plugin_bytes(
    bytes: &[u8],
    location: impl Into<PathBuf>,
    locale: &str,
    limits: PluginLimits,
) -> Result<PluginArchiveInspection, PluginError> {
    let location = location.into();
    inspect_plugin_reader(Cursor::new(bytes), &location, locale, limits)
}

pub fn inspect_plugin_directory(
    path: impl AsRef<Path>,
    locale: &str,
    limits: PluginLimits,
) -> Result<PluginDirectoryInspection, PluginError> {
    let path = path.as_ref();
    let entries = std::fs::read_dir(path).map_err(|source| PluginError::Directory {
        path: path.to_owned(),
        source,
    })?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| PluginError::Directory {
            path: path.to_owned(),
            source,
        })?;
        let file_type = entry.file_type().map_err(|source| PluginError::Directory {
            path: path.to_owned(),
            source,
        })?;
        if file_type.is_file() {
            files.push(entry.path());
        }
    }
    files.sort_by(|left, right| file_version_compare(right, left));

    let mut archives = Vec::new();
    let mut unreadable_files = Vec::new();
    let mut by_name = BTreeMap::new();
    for file in files {
        match inspect_plugin_archive(&file, locale, limits) {
            Ok(mut inspection) => {
                for plugin in &inspection.plugins {
                    if plugin.java_reference_loadable() {
                        if by_name.contains_key(&plugin.name) {
                            inspection.issues.push(PluginIssue {
                                entry: Some(plugin.properties_entry.clone()),
                                kind: PluginIssueKind::DuplicateName {
                                    name: plugin.name.clone(),
                                },
                            });
                        } else {
                            by_name.insert(plugin.name.clone(), plugin.clone());
                        }
                    }
                }
                archives.push(inspection);
            }
            Err(error) => unreadable_files.push((file, error.to_string())),
        }
    }
    Ok(PluginDirectoryInspection {
        archives,
        java_reference_libraries: by_name.into_values().collect(),
        unreadable_files,
    })
}

pub fn application_version_compatible(minimum: &str, current_version: u64) -> bool {
    let parts = minimum
        .split(|value: char| value == '.' || value == '_' || value.is_whitespace())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let Some(first) = parts.first().and_then(|value| value.parse::<u64>().ok()) else {
        return false;
    };
    let current_major = current_version / 1000;
    if current_major > first {
        true
    } else if current_major == first && parts.len() >= 2 {
        parts[1]
            .parse::<u64>()
            .is_ok_and(|minor| (current_version / 100) % 10 >= minor)
    } else {
        false
    }
}

fn inspect_plugin_reader<R: Read + Seek>(
    reader: R,
    location: &Path,
    locale: &str,
    limits: PluginLimits,
) -> Result<PluginArchiveInspection, PluginError> {
    let mut archive = ZipArchive::new(reader).map_err(|source| PluginError::Zip {
        path: location.to_owned(),
        source,
    })?;
    if archive.len() > limits.max_archive_entries {
        return Err(PluginError::EntryCount {
            path: location.to_owned(),
            count: archive.len(),
            limit: limits.max_archive_entries,
        });
    }

    let mut properties_entries = BTreeMap::<String, Vec<u8>>::new();
    let mut classes = BTreeMap::<String, Vec<u8>>::new();
    let mut families = BTreeSet::new();
    let mut issues = Vec::new();
    let mut total_metadata = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|source| PluginError::Zip {
            path: location.to_owned(),
            source,
        })?;
        if entry.is_dir() {
            continue;
        }
        let name = normalize_entry_name(entry.name());
        let relevant_properties = is_application_properties(&name);
        let relevant_class = name.ends_with(".class");
        if !relevant_properties && !relevant_class {
            continue;
        }
        let size = entry.size();
        let entry_limit = if relevant_class {
            limits.max_class_bytes
        } else {
            limits.max_entry_bytes
        };
        if size > entry_limit as u64 {
            issues.push(PluginIssue {
                entry: Some(name),
                kind: PluginIssueKind::EntryTooLarge {
                    size,
                    limit: entry_limit,
                },
            });
            continue;
        }
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        let Some(next_total) = total_metadata.checked_add(size) else {
            issues.push(PluginIssue {
                entry: Some(name),
                kind: PluginIssueKind::MetadataLimitExceeded {
                    limit: limits.max_total_metadata_bytes,
                },
            });
            continue;
        };
        if next_total > limits.max_total_metadata_bytes {
            issues.push(PluginIssue {
                entry: Some(name),
                kind: PluginIssueKind::MetadataLimitExceeded {
                    limit: limits.max_total_metadata_bytes,
                },
            });
            continue;
        }
        let mut bytes = Vec::with_capacity(size);
        entry
            .read_to_end(&mut bytes)
            .map_err(|source| PluginError::Io {
                path: location.to_owned(),
                source,
            })?;
        total_metadata = next_total;
        if relevant_properties {
            if let Some(family) = base_family(&name) {
                families.insert(family);
            }
            properties_entries.insert(name, bytes);
        } else {
            classes.insert(name.trim_end_matches(".class").to_owned(), bytes);
        }
    }

    let mut plugins = Vec::new();
    let mut names = HashSet::new();
    for family in families {
        let base_entry = format!("{family}.properties");
        let Some(base_bytes) = properties_entries.get(&base_entry) else {
            continue;
        };
        let mut properties = match parse_properties(base_bytes) {
            Ok(properties) => properties,
            Err(message) => {
                issues.push(PluginIssue {
                    entry: Some(base_entry),
                    kind: PluginIssueKind::MalformedProperties { message },
                });
                continue;
            }
        };
        for candidate in localized_entries(&family, locale) {
            if let Some(bytes) = properties_entries.get(&candidate) {
                match parse_properties(bytes) {
                    Ok(overlay) => properties.extend(overlay),
                    Err(message) => issues.push(PluginIssue {
                        entry: Some(candidate),
                        kind: PluginIssueKind::MalformedProperties { message },
                    }),
                }
            }
        }

        let required = [
            "name",
            "class",
            "description",
            "version",
            "license",
            "provider",
            "applicationMinimumVersion",
            "javaMinimumVersion",
        ];
        let mut missing = false;
        for key in required {
            if !properties.contains_key(key) {
                issues.push(PluginIssue {
                    entry: Some(base_entry.clone()),
                    kind: PluginIssueKind::MissingProperty { key },
                });
                missing = true;
            }
        }
        if missing {
            continue;
        }
        let name = properties["name"].clone();
        if !names.insert(name.clone()) {
            issues.push(PluginIssue {
                entry: Some(base_entry),
                kind: PluginIssueKind::DuplicateName { name },
            });
            continue;
        }
        let class_name = properties["class"].clone();
        let application_minimum_version = properties["applicationMinimumVersion"].clone();
        let java_minimum_version = properties["javaMinimumVersion"].clone();
        let application_compatible = application_version_compatible(
            &application_minimum_version,
            CURRENT_APPLICATION_VERSION,
        );
        let reference_java_compatible =
            compare_versions(&java_minimum_version, REFERENCE_JAVA_VERSION) != Ordering::Greater;
        let class_validation =
            validate_plugin_class(&class_name, &classes, limits.max_class_hierarchy_depth);
        if !application_compatible {
            issues.push(PluginIssue {
                entry: Some(base_entry.clone()),
                kind: PluginIssueKind::IncompatibleApplicationVersion {
                    required: application_minimum_version.clone(),
                },
            });
        }
        if !reference_java_compatible {
            issues.push(PluginIssue {
                entry: Some(base_entry.clone()),
                kind: PluginIssueKind::IncompatibleJavaVersion {
                    required: java_minimum_version.clone(),
                    available: REFERENCE_JAVA_VERSION.to_owned(),
                },
            });
        }
        if class_validation != PluginClassValidation::Valid {
            issues.push(PluginIssue {
                entry: Some(base_entry.clone()),
                kind: PluginIssueKind::InvalidClass(class_validation.clone()),
            });
        }
        plugins.push(PluginMetadata {
            location: location.to_owned(),
            properties_entry: base_entry,
            family,
            id: properties.get("id").cloned(),
            name,
            class_name,
            description: properties["description"].clone(),
            version: properties["version"].clone(),
            license: properties["license"].clone(),
            provider: properties["provider"].clone(),
            application_minimum_version,
            java_minimum_version,
            application_compatible,
            reference_java_compatible,
            class_validation,
            runtime_support: PluginRuntimeSupport::LegacyJavaRequiresJvm,
        });
    }

    Ok(PluginArchiveInspection {
        location: location.to_owned(),
        plugins,
        issues,
    })
}

pub(crate) fn normalize_entry_name(value: &str) -> String {
    value.replace('\\', "/").trim_start_matches('/').to_owned()
}

fn is_application_properties(name: &str) -> bool {
    name.rsplit('/').next().is_some_and(|file| {
        file == BASE_PROPERTIES_NAME
            || file.starts_with("ApplicationPlugin_") && file.ends_with(".properties")
    })
}

fn base_family(entry: &str) -> Option<String> {
    entry
        .strip_suffix(BASE_PROPERTIES_NAME)
        .map(|folder| format!("{folder}{APPLICATION_PLUGIN_FAMILY}"))
}

pub(crate) fn localized_entries(family: &str, locale: &str) -> Vec<String> {
    let parts = locale
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let mut entries = Vec::new();
    if let Some(language) = parts.first() {
        entries.push(format!("{family}_{language}.properties"));
        if let Some(country) = parts.get(1) {
            entries.push(format!(
                "{family}_{language}_{}.properties",
                country.to_ascii_uppercase()
            ));
        }
    }
    entries
}

pub(crate) fn parse_properties(bytes: &[u8]) -> Result<HashMap<String, String>, String> {
    // Java 8 PropertyResourceBundle reads ISO-8859-1 and relies on \u escapes.
    // Mapping each byte to the same Unicode scalar before parsing preserves that
    // behavior while using the UTF-8-oriented Rust parser.
    let mapped = bytes
        .iter()
        .map(|byte| char::from(*byte))
        .collect::<String>();
    let mut properties = HashMap::new();
    PropertiesIter::new(mapped.as_bytes())
        .read_into(|key, value| {
            properties.insert(key, value);
        })
        .map_err(|error| match error.line_number() {
            Some(line) => format!("line {line}: {error}"),
            None => error.to_string(),
        })?;
    Ok(properties)
}

fn validate_plugin_class(
    class_name: &str,
    classes: &BTreeMap<String, Vec<u8>>,
    max_depth: usize,
) -> PluginClassValidation {
    let expected = class_name.replace('.', "/");
    let mut current = expected.clone();
    let mut seen = HashSet::new();
    for depth in 0..=max_depth {
        if current == PLUGIN_SUPER_CLASS {
            return PluginClassValidation::Valid;
        }
        if !seen.insert(current.clone()) {
            return PluginClassValidation::HierarchyCycle;
        }
        let Some(bytes) = classes.get(&current) else {
            return if depth == 0 {
                PluginClassValidation::MissingClass {
                    entry: format!("{current}.class"),
                }
            } else {
                PluginClassValidation::NotPluginSubclass {
                    terminal_super: current,
                }
            };
        };
        let parsed = match parse_class(bytes) {
            Ok(parsed) => parsed,
            Err(message) => return PluginClassValidation::MalformedClass { message },
        };
        if depth == 0 {
            if parsed.name != expected {
                return PluginClassValidation::NameMismatch {
                    expected,
                    actual: parsed.name,
                };
            }
            if parsed.access & ACC_PUBLIC == 0 {
                return PluginClassValidation::NotPublic;
            }
            if parsed.access & ACC_ABSTRACT != 0 {
                return PluginClassValidation::Abstract;
            }
            if !parsed.public_no_arg_constructor {
                return PluginClassValidation::MissingPublicNoArgConstructor;
            }
        }
        current = parsed.super_name;
    }
    PluginClassValidation::HierarchyTooDeep { limit: max_depth }
}

#[derive(Debug)]
struct ParsedClass {
    name: String,
    super_name: String,
    access: u16,
    public_no_arg_constructor: bool,
}

#[derive(Debug, Clone)]
enum ConstantPoolEntry {
    Empty,
    Utf8(String),
    Class(u16),
    Other,
}

fn parse_class(bytes: &[u8]) -> Result<ParsedClass, String> {
    let mut reader = ClassReader { bytes, offset: 0 };
    if reader.u32()? != CLASS_MAGIC {
        return Err("invalid class-file magic".to_owned());
    }
    reader.u16()?;
    reader.u16()?;
    let constant_count = usize::from(reader.u16()?);
    if constant_count == 0 {
        return Err("invalid zero constant-pool count".to_owned());
    }
    let mut constants = vec![ConstantPoolEntry::Empty; constant_count];
    let mut index = 1usize;
    while index < constant_count {
        let tag = reader.u8()?;
        constants[index] = match tag {
            1 => {
                let length = usize::from(reader.u16()?);
                let value = decode_modified_utf8(reader.bytes(length)?)?;
                ConstantPoolEntry::Utf8(value)
            }
            7 => ConstantPoolEntry::Class(reader.u16()?),
            3 | 4 => {
                reader.skip(4)?;
                ConstantPoolEntry::Other
            }
            5 | 6 => {
                reader.skip(8)?;
                index += 1;
                if index < constant_count {
                    constants[index] = ConstantPoolEntry::Empty;
                }
                ConstantPoolEntry::Other
            }
            8 | 16 | 19 | 20 => {
                reader.skip(2)?;
                ConstantPoolEntry::Other
            }
            9 | 10 | 11 | 12 | 17 | 18 => {
                reader.skip(4)?;
                ConstantPoolEntry::Other
            }
            15 => {
                reader.skip(3)?;
                ConstantPoolEntry::Other
            }
            other => return Err(format!("unsupported constant-pool tag {other}")),
        };
        index += 1;
    }
    let access = reader.u16()?;
    let this_class = reader.u16()?;
    let super_class = reader.u16()?;
    let name = class_name(&constants, this_class)?;
    let super_name = class_name(&constants, super_class)?;
    let interfaces = usize::from(reader.u16()?);
    reader.skip(
        interfaces
            .checked_mul(2)
            .ok_or("interface count overflow")?,
    )?;
    let fields = usize::from(reader.u16()?);
    for _ in 0..fields {
        skip_member(&mut reader)?;
    }
    let methods = usize::from(reader.u16()?);
    let mut public_no_arg_constructor = false;
    for _ in 0..methods {
        let member_access = reader.u16()?;
        let name_index = reader.u16()?;
        let descriptor_index = reader.u16()?;
        let member_name = utf8(&constants, name_index)?;
        let descriptor = utf8(&constants, descriptor_index)?;
        if member_access & ACC_PUBLIC != 0 && member_name == "<init>" && descriptor == "()V" {
            public_no_arg_constructor = true;
        }
        skip_attributes(&mut reader)?;
    }
    skip_attributes(&mut reader)?;
    if reader.offset != bytes.len() {
        return Err("trailing bytes after class file".to_owned());
    }
    Ok(ParsedClass {
        name,
        super_name,
        access,
        public_no_arg_constructor,
    })
}

fn decode_modified_utf8(bytes: &[u8]) -> Result<String, String> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut offset = 0usize;
    while offset < bytes.len() {
        let first = bytes[offset];
        match first {
            0x01..=0x7F => {
                units.push(u16::from(first));
                offset += 1;
            }
            0xC0..=0xDF => {
                let second = *bytes.get(offset + 1).ok_or("truncated modified UTF-8")?;
                if second & 0xC0 != 0x80 {
                    return Err("invalid modified UTF-8 continuation byte".to_owned());
                }
                let value = (u16::from(first & 0x1F) << 6) | u16::from(second & 0x3F);
                if value == 0 {
                    if first != 0xC0 || second != 0x80 {
                        return Err("invalid modified UTF-8 null encoding".to_owned());
                    }
                } else if value < 0x80 {
                    return Err("overlong modified UTF-8 sequence".to_owned());
                }
                units.push(value);
                offset += 2;
            }
            0xE0..=0xEF => {
                let second = *bytes.get(offset + 1).ok_or("truncated modified UTF-8")?;
                let third = *bytes.get(offset + 2).ok_or("truncated modified UTF-8")?;
                if second & 0xC0 != 0x80 || third & 0xC0 != 0x80 {
                    return Err("invalid modified UTF-8 continuation byte".to_owned());
                }
                let value = (u16::from(first & 0x0F) << 12)
                    | (u16::from(second & 0x3F) << 6)
                    | u16::from(third & 0x3F);
                if value < 0x800 {
                    return Err("overlong modified UTF-8 sequence".to_owned());
                }
                units.push(value);
                offset += 3;
            }
            _ => return Err("invalid modified UTF-8 leading byte".to_owned()),
        }
    }
    String::from_utf16(&units).map_err(|_| "unpaired surrogate in modified UTF-8".to_owned())
}

fn class_name(constants: &[ConstantPoolEntry], index: u16) -> Result<String, String> {
    let name_index = match constants.get(usize::from(index)) {
        Some(ConstantPoolEntry::Class(name)) => *name,
        _ => return Err(format!("constant {index} isn't a class")),
    };
    Ok(utf8(constants, name_index)?.to_owned())
}

fn utf8(constants: &[ConstantPoolEntry], index: u16) -> Result<&str, String> {
    match constants.get(usize::from(index)) {
        Some(ConstantPoolEntry::Utf8(value)) => Ok(value),
        _ => Err(format!("constant {index} isn't UTF-8")),
    }
}

fn skip_member(reader: &mut ClassReader<'_>) -> Result<(), String> {
    reader.skip(6)?;
    skip_attributes(reader)
}

fn skip_attributes(reader: &mut ClassReader<'_>) -> Result<(), String> {
    let count = usize::from(reader.u16()?);
    for _ in 0..count {
        reader.u16()?;
        let length = usize::try_from(reader.u32()?)
            .map_err(|_| "class attribute length doesn't fit usize".to_owned())?;
        reader.skip(length)?;
    }
    Ok(())
}

struct ClassReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl ClassReader<'_> {
    fn bytes(&mut self, length: usize) -> Result<&[u8], String> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or("class offset overflow")?;
        let value = self
            .bytes
            .get(self.offset..end)
            .ok_or("truncated class file")?;
        self.offset = end;
        Ok(value)
    }

    fn skip(&mut self, length: usize) -> Result<(), String> {
        self.bytes(length).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
    }
}

fn file_version_compare(left: &Path, right: &Path) -> Ordering {
    let mut left = left
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    let mut right = right
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    let left_extension = left.rfind('.').map(|index| left[index..].to_owned());
    let right_extension = right.rfind('.').map(|index| right[index..].to_owned());
    if left_extension.is_some() && left_extension == right_extension {
        left.truncate(left.rfind('.').unwrap());
        right.truncate(right.rfind('.').unwrap());
    }
    compare_versions(&left, &right).then_with(|| left.cmp(&right))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VersionPart {
    Number(VersionNumber),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VersionNumber {
    Negative(u8),
    NonNegative(String),
}

impl VersionNumber {
    fn zero() -> Self {
        Self::NonNegative("0".to_owned())
    }

    fn is_positive(&self) -> bool {
        matches!(self, Self::NonNegative(value) if value != "0")
    }
}

impl Ord for VersionNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Negative(left), Self::Negative(right)) => left.cmp(right),
            (Self::Negative(_), Self::NonNegative(_)) => Ordering::Less,
            (Self::NonNegative(_), Self::Negative(_)) => Ordering::Greater,
            (Self::NonNegative(left), Self::NonNegative(right)) => {
                left.len().cmp(&right.len()).then_with(|| left.cmp(right))
            }
        }
    }
}

impl PartialOrd for VersionNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_versions(left: &str, right: &str) -> Ordering {
    let left = split_version(left);
    let right = split_version(right);
    for index in 0..left.len().max(right.len()) {
        let left_part = left
            .get(index)
            .cloned()
            .map(convert_pre_release)
            .unwrap_or_else(|| VersionPart::Number(VersionNumber::zero()));
        let right_part = right
            .get(index)
            .cloned()
            .map(convert_pre_release)
            .unwrap_or_else(|| VersionPart::Number(VersionNumber::zero()));
        let ordering = match (&left_part, &right_part) {
            (VersionPart::Number(left), VersionPart::Number(right)) => left.cmp(right),
            (VersionPart::Text(left), VersionPart::Text(right)) => left.cmp(right),
            (VersionPart::Text(_), VersionPart::Number(right)) => {
                if right.is_positive() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (VersionPart::Number(left), VersionPart::Text(_)) => {
                if left.is_positive() {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn split_version(value: &str) -> Vec<VersionPart> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut digits = None;
    for character in value.chars() {
        if !character.is_ascii_alphanumeric() {
            if !current.is_empty() {
                parts.push(version_part(&current, digits.unwrap_or(false)));
                current.clear();
            }
            digits = None;
            continue;
        }
        let next_digits = character.is_ascii_digit();
        if digits.is_some_and(|value| value != next_digits) && !current.is_empty() {
            parts.push(version_part(&current, digits.unwrap()));
            current.clear();
        }
        current.push(character.to_ascii_lowercase());
        digits = Some(next_digits);
    }
    if !current.is_empty() {
        parts.push(version_part(&current, digits.unwrap_or(false)));
    }
    parts
}

fn version_part(value: &str, digits: bool) -> VersionPart {
    if digits {
        let normalized = value.trim_start_matches('0');
        VersionPart::Number(VersionNumber::NonNegative(if normalized.is_empty() {
            "0".to_owned()
        } else {
            normalized.to_owned()
        }))
    } else {
        VersionPart::Text(value.to_owned())
    }
}

fn convert_pre_release(part: VersionPart) -> VersionPart {
    match part {
        VersionPart::Text(value) if value.eq_ignore_ascii_case("alpha") => {
            VersionPart::Number(VersionNumber::Negative(1))
        }
        VersionPart::Text(value) if value.eq_ignore_ascii_case("beta") => {
            VersionPart::Number(VersionNumber::Negative(2))
        }
        VersionPart::Text(value) if value.eq_ignore_ascii_case("rc") => {
            VersionPart::Number(VersionNumber::Negative(3))
        }
        value => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::Command;
    use zip::write::SimpleFileOptions;

    fn push_u16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn class_bytes(name: &str, super_name: &str, access: u16, constructor_access: u16) -> Vec<u8> {
        // A minimal structurally valid class file with one public no-arg method.
        let mut bytes = Vec::new();
        push_u32(&mut bytes, CLASS_MAGIC);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 52);
        push_u16(&mut bytes, 8);
        for value in [name, super_name, "<init>", "()V"] {
            bytes.push(1);
            push_u16(&mut bytes, value.len() as u16);
            bytes.extend_from_slice(value.as_bytes());
        }
        bytes.push(7);
        push_u16(&mut bytes, 1);
        bytes.push(7);
        push_u16(&mut bytes, 2);
        bytes.push(1);
        push_u16(&mut bytes, 4);
        bytes.extend_from_slice(b"Code");
        push_u16(&mut bytes, access);
        push_u16(&mut bytes, 5);
        push_u16(&mut bytes, 6);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 1);
        push_u16(&mut bytes, constructor_access);
        push_u16(&mut bytes, 3);
        push_u16(&mut bytes, 4);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        bytes
    }

    fn plugin_zip(name: &str, localized_name: Option<&str>, app_minimum: &str) -> Vec<u8> {
        let mut output = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(Cursor::new(&mut output));
            let options = SimpleFileOptions::default();
            writer
                .start_file("demo/ApplicationPlugin.properties", options)
                .unwrap();
            write!(
                writer,
                "id=demo\nname={name}\nclass=demo.Plugin\ndescription=Demo\nversion=1.0\nlicense=GPL\nprovider=eTeks\napplicationMinimumVersion={app_minimum}\njavaMinimumVersion=1.8\n"
            )
            .unwrap();
            if let Some(localized_name) = localized_name {
                writer
                    .start_file("demo/ApplicationPlugin_fr.properties", options)
                    .unwrap();
                write!(writer, "name={localized_name}\ndescription=D\\u00e9mo\n").unwrap();
            }
            writer.start_file("demo/Plugin.class", options).unwrap();
            writer
                .write_all(&class_bytes(
                    "demo/Plugin",
                    PLUGIN_SUPER_CLASS,
                    ACC_PUBLIC,
                    ACC_PUBLIC,
                ))
                .unwrap();
            writer.finish().unwrap();
        }
        output
    }

    #[test]
    fn application_version_comparison_matches_plugin_manager_edge_cases() {
        assert!(application_version_compatible("1.5", 7400));
        assert!(application_version_compatible("7.4", 7400));
        assert!(!application_version_compatible("7.5", 7400));
        assert!(!application_version_compatible("7", 7400));
        assert!(!application_version_compatible("8.0", 7400));
        assert!(!application_version_compatible("bad", 7400));
    }

    #[test]
    fn operating_system_version_comparator_examples_match_source() {
        for (left, right) in [
            ("", "1"),
            ("0", "1.0"),
            ("1.2beta", "1.2"),
            ("1.2beta", "1.2beta2"),
            ("1.2beta", "1.2.0"),
            ("1.2beta4", "1.2beta10"),
            ("1.2beta4", "1.2"),
            ("1.2beta4", "1.2rc"),
            ("1.2alpha", "1.2beta"),
            ("1.2beta", "1.2rc"),
            ("1.2rc", "1.2"),
            ("1.2rc", "1.2a"),
            ("1.2", "1.2a"),
            ("1.2.0", "1.2a"),
            ("1.2a", "1.2b"),
            ("1.2a", "1.2.1"),
            ("1.7.0_11", "1.7.0_12"),
            ("1.7.0_11rc1", "1.7.0_11rc2"),
            ("1.7.0_11rc", "1.7.0_11"),
            ("1.7.0_9", "1.7.0_11rc"),
            ("1.2", "1.2.1"),
            ("1.2", "1.2.0.1"),
        ] {
            assert_eq!(
                compare_versions(left, right),
                Ordering::Less,
                "{left} < {right}"
            );
        }
        for (left, right) in [
            ("1.2", "1.2.0.0"),
            ("1.2beta4", "1.2 beta-4"),
            ("1.2beta4", "1,2,beta,4"),
        ] {
            assert_eq!(
                compare_versions(left, right),
                Ordering::Equal,
                "{left} = {right}"
            );
        }
    }

    #[test]
    fn archive_metadata_locale_and_class_contract_are_validated() {
        let bytes = plugin_zip("Demo", Some("D\\u00e9monstration"), "7.4");
        let inspection =
            inspect_plugin_bytes(&bytes, "demo.sh3p", "fr_FR", PluginLimits::default()).unwrap();
        assert!(inspection.issues.is_empty(), "{:?}", inspection.issues);
        assert_eq!(inspection.plugins.len(), 1);
        let plugin = &inspection.plugins[0];
        assert_eq!(plugin.name, "Démonstration");
        assert_eq!(plugin.description, "Démo");
        assert_eq!(plugin.id.as_deref(), Some("demo"));
        assert!(plugin.java_reference_loadable());
        assert_eq!(
            plugin.runtime_support,
            PluginRuntimeSupport::LegacyJavaRequiresJvm
        );
    }

    #[test]
    fn malformed_class_and_incompatible_application_are_reported() {
        let mut bytes = plugin_zip("Demo", None, "8.0");
        // The synthetic class is valid; incompatibility alone prevents Java load.
        let inspection =
            inspect_plugin_bytes(&bytes, "demo.sh3p", "en", PluginLimits::default()).unwrap();
        assert!(!inspection.plugins[0].java_reference_loadable());
        assert!(inspection.issues.iter().any(|issue| matches!(
            issue.kind,
            PluginIssueKind::IncompatibleApplicationVersion { .. }
        )));

        bytes[0] = 0;
        assert!(
            inspect_plugin_bytes(&bytes, "broken.sh3p", "en", PluginLimits::default()).is_err()
        );
    }

    #[test]
    fn directory_uses_reverse_file_version_and_first_name_wins() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("demo-2.sh3p"),
            plugin_zip("Demo", None, "7.4"),
        )
        .unwrap();
        std::fs::write(
            directory.path().join("demo-10.sh3p"),
            plugin_zip("Demo", None, "7.4"),
        )
        .unwrap();
        let inspection =
            inspect_plugin_directory(directory.path(), "en", PluginLimits::default()).unwrap();
        assert_eq!(inspection.java_reference_libraries.len(), 1);
        assert!(
            inspection.java_reference_libraries[0]
                .location
                .ends_with("demo-10.sh3p")
        );
        assert!(
            inspection.archives[1]
                .issues
                .iter()
                .any(|issue| matches!(issue.kind, PluginIssueKind::DuplicateName { .. }))
        );
    }

    #[test]
    fn plugin_store_uses_first_folder_basename_and_recoverable_quarantine() {
        let fixture = tempfile::tempdir().unwrap();
        let source_folder = fixture.path().join("sources");
        let plugin_folder = fixture.path().join("plugins");
        std::fs::create_dir(&source_folder).unwrap();
        let source = source_folder.join("demo.sh3p");
        std::fs::write(&source, b"first").unwrap();
        let absent_folder = fixture.path().join("absent-plugins");
        let absent_store = PluginStore::new([absent_folder.clone()]).unwrap();
        assert!(!absent_store.plugin_exists(&source).unwrap());
        assert!(!absent_folder.exists());
        let store = PluginStore::new([plugin_folder.clone()]).unwrap();
        let installed = store.install(&source, PluginReplacePolicy::Refuse).unwrap();
        let destination = match installed {
            PluginInstallOutcome::Installed { destination } => destination,
            other => panic!("unexpected install outcome {other:?}"),
        };
        assert_eq!(
            destination,
            plugin_folder.canonicalize().unwrap().join("demo.sh3p")
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"first");
        assert!(store.plugin_exists(&source).unwrap());
        assert!(matches!(
            store
                .install(&destination, PluginReplacePolicy::Replace)
                .unwrap(),
            PluginInstallOutcome::Unchanged { .. }
        ));

        std::fs::write(&source, b"second").unwrap();
        let previous = match store
            .install(&source, PluginReplacePolicy::Replace)
            .unwrap()
        {
            PluginInstallOutcome::Replaced { previous, .. } => previous,
            other => panic!("unexpected replacement outcome {other:?}"),
        };
        assert_eq!(std::fs::read(&destination).unwrap(), b"second");
        assert_eq!(std::fs::read(&previous.quarantine_path).unwrap(), b"first");
        assert!(matches!(
            store.restore(&previous),
            Err(PluginStoreError::RestoreConflict(_))
        ));

        let current = store.remove(&destination).unwrap();
        assert!(!destination.exists());
        store.restore(&previous).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"first");
        assert!(current.quarantine_path.exists());
        assert!(matches!(
            store.remove(source_folder.join("demo.sh3p")),
            Err(PluginStoreError::OutsideRoot(_))
        ));
    }

    #[test]
    fn java_source_contract_is_pinned() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let source = std::fs::read_to_string(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/plugin/PluginManager.java",
        ))
        .unwrap();
        for fragment in [
            "APPLICATION_PLUGIN_FAMILY   = \"ApplicationPlugin\"",
            "Collections.reverseOrder(OperatingSystem.getFileVersionComparator())",
            "String javaMinimumVersion = resource.getString(JAVA_MINIMUM_VERSION)",
            "String applicationMinimumVersion = resource.getString(APPLICATION_MINIMUM_VERSION)",
            "if (this.pluginLibraries.get(name) == null)",
            "pluginClass.getConstructor(new Class [0])",
        ] {
            assert!(
                source.contains(fragment),
                "missing source fragment {fragment}"
            );
        }
        let plugin_source = std::fs::read_to_string(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/plugin/Plugin.java",
        ))
        .unwrap();
        for fragment in [
            "private UserPreferences     userPreferences;",
            "private Home                home;",
            "private HomeController      homeController;",
            "private UndoableEditSupport undoableEditSupport;",
            "public void init()",
            "public void destroy()",
            "public abstract PluginAction [] getActions();",
        ] {
            assert!(
                plugin_source.contains(fragment),
                "missing bytecode-boundary source fragment {fragment}"
            );
        }
    }

    #[test]
    fn compiled_plugin_matches_original_java_manager_oracle() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar =
            root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !sweet_home_jar.exists() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let classes = directory.path().join("classes");
        std::fs::create_dir(&classes).unwrap();
        let java_sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java");
        let compile = Command::new(&javac)
            .arg("-cp")
            .arg(&sweet_home_jar)
            .arg("-d")
            .arg(&classes)
            .arg(java_sources.join("DemoPlugin.java"))
            .arg(java_sources.join("InspectApplicationPlugin.java"))
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class = std::fs::read(classes.join("demo/DemoPlugin.class")).unwrap();
        let plugin_path = directory.path().join("Demo-1.0.sh3p");
        {
            let file = File::create(&plugin_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = SimpleFileOptions::default();
            writer
                .start_file("ApplicationPlugin.properties", options)
                .unwrap();
            writer
                .write_all(
                    b"id=demo\nname=Demo plug-in\nclass=demo.DemoPlugin\ndescription=Oracle\nversion=1.0\nlicense=GPL\nprovider=eTeks\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n",
                )
                .unwrap();
            writer
                .start_file("ApplicationPluginBridge.properties", options)
                .unwrap();
            writer
                .write_all(
                    b"bridgeVersion=1\nactions=REPORT\nREPORT.resourceBundle=DemoActions\nREPORT.command=home.setProperty\nREPORT.argument.name=demo.report\nREPORT.argument.value=${plugin.name}:${home.furnitureCount}\n",
                )
                .unwrap();
            writer
                .start_file("DemoActions.properties", options)
                .unwrap();
            writer
                .write_all(
                    b"REPORT.NAME=Report home\nREPORT.SHORT_DESCRIPTION=Reports the current home\nREPORT.MENU=Tools\nREPORT.ENABLED=true\n",
                )
                .unwrap();
            writer.start_file("demo/DemoPlugin.class", options).unwrap();
            writer.write_all(&class).unwrap();
            writer.finish().unwrap();
        }

        let inspection =
            inspect_plugin_archive(&plugin_path, "en", PluginLimits::default()).unwrap();
        assert_eq!(inspection.plugins.len(), 1);
        assert!(inspection.plugins[0].java_reference_loadable());
        assert!(inspection.issues.is_empty(), "{:?}", inspection.issues);
        let bridge = discover_plugin_bridges(&plugin_path, "en", BridgeLimits::default()).unwrap();
        assert_eq!(bridge.plugins.len(), 1);
        assert_eq!(bridge.plugins[0].actions.len(), 1);
        assert_eq!(
            bridge.plugins[0].actions[0].name.as_deref(),
            Some("Report home")
        );
        assert!(bridge.diagnostics.is_empty(), "{:?}", bridge.diagnostics);

        let class_path = format!("{};{}", sweet_home_jar.display(), classes.display());
        let opened = Command::new(java)
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.plugin.tests.InspectApplicationPlugin")
            .arg(&plugin_path)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java PluginManager failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            "1:Demo plug-in:1.0:demo"
        );
    }
}
