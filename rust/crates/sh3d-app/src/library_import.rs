//! UI-neutral furniture and textures library import orchestration.
//!
//! `HomeController.importFurnitureLibrary` and `importTexturesLibrary` first
//! ask before replacing a same-named library, then delegate the copy to
//! `FileUserPreferences`.  This module keeps that decision outside the native
//! chooser so it is testable, and delegates all filesystem mutation to the
//! catalog crate's confined, atomic mutator.

use sh3d_catalog::{
    BuiltInCatalog, CatalogCategory, CatalogLocale, FileMutationError, FileUserPreferencesMutator,
    FileUserPreferencesPaths, FurnitureLibraryCatalog, InstalledLibraryKind, LibraryCatalogError,
    LibraryInstallOutcome, LibraryOverwritePolicy, TextureLibraryCatalog, load_furniture_libraries,
    load_furniture_library, load_textures_libraries, load_textures_library,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Optional environment override for the Rust port's isolated user-data root.
pub const USER_DATA_ROOT_ENV: &str = "SH3D_USER_DATA_ROOT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryImportKind {
    Furniture,
    Textures,
}

impl LibraryImportKind {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Furniture => "sh3f",
            Self::Textures => "sh3t",
        }
    }

    pub const fn chooser_title(self) -> &'static str {
        match self {
            Self::Furniture => "Import furniture library",
            Self::Textures => "Import textures library",
        }
    }

    pub const fn filter_name(self) -> &'static str {
        match self {
            Self::Furniture => "Furniture library",
            Self::Textures => "Textures library",
        }
    }

    const fn installed_kind(self) -> InstalledLibraryKind {
        match self {
            Self::Furniture => InstalledLibraryKind::Furniture,
            Self::Textures => InstalledLibraryKind::Textures,
        }
    }
}

#[derive(Debug)]
pub enum ImportedLibraryCatalog {
    Furniture(FurnitureLibraryCatalog),
    Textures(TextureLibraryCatalog),
}

impl ImportedLibraryCatalog {
    pub fn entry_count(&self) -> usize {
        match self {
            Self::Furniture(catalog) => catalog.items.len(),
            Self::Textures(catalog) => catalog.textures.len(),
        }
    }
}

#[derive(Debug)]
pub struct LibraryImportOutcome {
    pub install: LibraryInstallOutcome,
    /// The complete installed catalog of this type, refreshed after the
    /// atomic copy. Content locators therefore refer to installed archives.
    pub catalog: ImportedLibraryCatalog,
}

#[derive(Debug, Error)]
pub enum LibraryImportError {
    #[error("no user-data root is available; set {USER_DATA_ROOT_ENV} to an absolute directory")]
    UserDataRootUnavailable,
    #[error("can't inspect {kind:?} library {path}: {source}")]
    InvalidLibrary {
        kind: LibraryImportKind,
        path: PathBuf,
        #[source]
        source: Box<LibraryCatalogError>,
    },
    #[error(transparent)]
    Mutation(#[from] FileMutationError),
    #[error("can't refresh installed {kind:?} libraries: {source}")]
    Refresh {
        kind: LibraryImportKind,
        #[source]
        source: Box<LibraryCatalogError>,
    },
}

#[derive(Debug, Clone)]
pub struct LibraryImportController {
    mutator: FileUserPreferencesMutator,
    locale: CatalogLocale,
}

impl LibraryImportController {
    pub fn new(
        paths: FileUserPreferencesPaths,
        locale: CatalogLocale,
    ) -> Result<Self, LibraryImportError> {
        Ok(Self {
            mutator: FileUserPreferencesMutator::new(paths)?,
            locale,
        })
    }

    pub fn platform_default(locale: CatalogLocale) -> Result<Self, LibraryImportError> {
        Self::new(platform_default_paths()?, locale)
    }

    pub fn library_exists(
        &self,
        kind: LibraryImportKind,
        source: impl AsRef<Path>,
    ) -> Result<bool, LibraryImportError> {
        Ok(self.mutator.library_exists(kind.installed_kind(), source)?)
    }

    /// Validates the selected archive before any write, then installs it and
    /// reloads all installed libraries so replacements take effect at once.
    pub fn import(
        &self,
        kind: LibraryImportKind,
        source: impl AsRef<Path>,
        policy: LibraryOverwritePolicy,
    ) -> Result<LibraryImportOutcome, LibraryImportError> {
        let source = source.as_ref();
        self.validate(kind, source)?;
        let install = self
            .mutator
            .install_library(kind.installed_kind(), source, policy)?;
        let catalog = self.refresh(kind)?;
        Ok(LibraryImportOutcome { install, catalog })
    }

    pub fn refresh(
        &self,
        kind: LibraryImportKind,
    ) -> Result<ImportedLibraryCatalog, LibraryImportError> {
        let paths = self
            .mutator
            .installed_library_paths(kind.installed_kind())?;
        match kind {
            LibraryImportKind::Furniture => load_furniture_libraries(paths, &self.locale)
                .map(ImportedLibraryCatalog::Furniture)
                .map_err(|source| LibraryImportError::Refresh {
                    kind,
                    source: Box::new(source),
                }),
            LibraryImportKind::Textures => load_textures_libraries(paths, &self.locale)
                .map(ImportedLibraryCatalog::Textures)
                .map_err(|source| LibraryImportError::Refresh {
                    kind,
                    source: Box::new(source),
                }),
        }
    }

    fn validate(&self, kind: LibraryImportKind, path: &Path) -> Result<(), LibraryImportError> {
        let result = match kind {
            LibraryImportKind::Furniture => load_furniture_library(path, &self.locale).map(|_| ()),
            LibraryImportKind::Textures => load_textures_library(path, &self.locale).map(|_| ()),
        };
        result.map_err(|source| LibraryImportError::InvalidLibrary {
            kind,
            path: path.to_owned(),
            source: Box::new(source),
        })
    }
}

/// Replaces the displayed external furniture portion with a freshly loaded
/// installed catalog. Identified built-in pieces keep Java's first-ID-wins
/// precedence; id-less plugin pieces remain visible. Source indices are
/// remapped only for the app's selection key because separate libraries reuse
/// the same one-based indices.
#[cfg(test)]
pub fn replace_external_furniture(
    catalog: &mut BuiltInCatalog,
    built_in_item_count: usize,
    external: FurnitureLibraryCatalog,
) -> usize {
    replace_external_and_user_furniture(catalog, built_in_item_count, external, &[])
}

/// Refreshes immutable library furniture without dropping user-imported,
/// modifiable catalog entries.
pub fn replace_external_and_user_furniture(
    catalog: &mut BuiltInCatalog,
    built_in_item_count: usize,
    external: FurnitureLibraryCatalog,
    user_items: &[sh3d_catalog::CatalogItem],
) -> usize {
    catalog.items.truncate(built_in_item_count);
    let mut identified = catalog
        .items
        .iter()
        .filter_map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    let mut next_index = catalog
        .items
        .iter()
        .map(|item| item.index)
        .max()
        .unwrap_or(0)
        + 1;
    let mut added = 0;
    let external_count = external.items.len();
    for (position, mut item) in external
        .items
        .into_iter()
        .chain(user_items.iter().cloned())
        .enumerate()
    {
        if item
            .id
            .as_ref()
            .is_some_and(|id| !identified.insert(id.clone()))
        {
            continue;
        }
        item.index = next_index;
        next_index += 1;
        catalog.items.push(item);
        added += usize::from(position < external_count);
    }
    catalog
        .unsupported_property_prefixes
        .extend(external.unsupported_property_prefixes);
    catalog.categories = group_categories(&catalog.items);
    added
}

pub fn append_user_furniture(catalog: &mut BuiltInCatalog, mut item: sh3d_catalog::CatalogItem) {
    item.index = catalog
        .items
        .iter()
        .map(|item| item.index)
        .max()
        .unwrap_or(0)
        + 1;
    catalog.items.push(item);
    catalog.categories = group_categories(&catalog.items);
}

fn group_categories(items: &[sh3d_catalog::CatalogItem]) -> Vec<CatalogCategory> {
    let mut grouped = BTreeMap::<String, Vec<usize>>::new();
    for (position, item) in items.iter().enumerate() {
        grouped
            .entry(item.category.clone())
            .or_default()
            .push(position);
    }
    grouped
        .into_iter()
        .map(|(name, mut item_positions)| {
            item_positions.sort_by(|left, right| {
                items[*left]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&items[*right].name.to_ascii_lowercase())
                    .then_with(|| items[*left].index.cmp(&items[*right].index))
            });
            CatalogCategory {
                name,
                item_positions,
            }
        })
        .collect()
}

/// The default is deliberately separate from the Java application's folders:
/// the parity port can't accidentally overwrite an installation owned by the
/// Java app. Callers and tests may inject exact roots through `new`.
pub fn platform_default_paths() -> Result<FileUserPreferencesPaths, LibraryImportError> {
    let base = std::env::var_os(USER_DATA_ROOT_ENV)
        .map(PathBuf::from)
        .or_else(platform_config_home)
        .ok_or(LibraryImportError::UserDataRootUnavailable)?;
    let root = if std::env::var_os(USER_DATA_ROOT_ENV).is_some() {
        base
    } else {
        base.join("eTeks").join("Sweet Home 3D Rust")
    };
    Ok(FileUserPreferencesPaths::new(
        root.join("preferences"),
        [root.join("application")],
    ))
}

fn platform_config_home() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".config"))
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_catalog::{CatalogContentLocator, FURNITURE_LIBRARY_FOLDER, TEXTURES_LIBRARY_FOLDER};
    use std::fs::File;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn controller(temp: &TempDir) -> LibraryImportController {
        LibraryImportController::new(
            FileUserPreferencesPaths::new(
                temp.path().join("preferences"),
                [temp.path().join("application")],
            ),
            CatalogLocale::en_us(),
        )
        .unwrap()
    }

    fn write_archive(path: &Path, bundle: &str, properties: &str) {
        let mut archive = ZipWriter::new(File::create(path).unwrap());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        archive.start_file(bundle, options).unwrap();
        archive.write_all(properties.as_bytes()).unwrap();
        archive.finish().unwrap();
    }

    fn furniture_properties(name: &str) -> String {
        format!(
            "name=Test furniture library\n\
             id#1=test-chair\n\
             name#1={name}\n\
             category#1=Chairs\n\
             icon#1=/chair.png\n\
             model#1=/chair.obj\n\
             width#1=50\n\
             depth#1=45\n\
             height#1=90\n\
             movable#1=true\n\
             doorOrWindow#1=false\n"
        )
    }

    #[test]
    fn furniture_import_uses_only_injected_roots_and_refreshes_installed_content() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("chairs.sh3f");
        write_archive(
            &source,
            "PluginFurnitureCatalog.properties",
            &furniture_properties("Reading chair"),
        );
        let controller = controller(&temp);

        let outcome = controller
            .import(
                LibraryImportKind::Furniture,
                &source,
                LibraryOverwritePolicy::Refuse,
            )
            .unwrap();
        let expected = temp
            .path()
            .join("application")
            .join(FURNITURE_LIBRARY_FOLDER)
            .join("chairs.sh3f");
        assert_eq!(
            std::fs::canonicalize(&outcome.install.destination).unwrap(),
            std::fs::canonicalize(&expected).unwrap()
        );
        assert!(!outcome.install.replaced_existing);
        let ImportedLibraryCatalog::Furniture(catalog) = outcome.catalog else {
            panic!("expected furniture refresh");
        };
        assert_eq!(catalog.items[0].name, "Reading chair");
        assert_eq!(
            catalog.items[0].model.locator,
            CatalogContentLocator::ArchiveEntry {
                archive_path: std::fs::canonicalize(expected).unwrap(),
                entry: "chair.obj".to_owned(),
            }
        );

        let source_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let mut displayed =
            sh3d_catalog::load_builtin_catalog(&source_root, &CatalogLocale::en_us()).unwrap();
        let built_in_count = displayed.items.len();
        let built_in_max_index = displayed.items.iter().map(|item| item.index).max().unwrap();
        let mut duplicate = catalog.clone();
        duplicate.items[0].id = displayed.items.iter().find_map(|item| item.id.clone());
        assert_eq!(
            replace_external_furniture(&mut displayed, built_in_count, duplicate),
            0
        );
        assert_eq!(displayed.items.len(), built_in_count);
        assert_eq!(
            replace_external_furniture(&mut displayed, built_in_count, catalog.clone()),
            1
        );
        assert_eq!(displayed.items.len(), built_in_count + 1);
        assert!(displayed.items.last().unwrap().index > built_in_max_index);
        assert!(
            displayed
                .categories
                .iter()
                .flat_map(|category| category.item_positions.iter())
                .all(|position| *position < displayed.items.len())
        );
        let mut user = displayed.items[0].clone();
        user.id = None;
        user.name = "My chair".to_owned();
        user.category = "User".to_owned();
        assert_eq!(
            replace_external_and_user_furniture(&mut displayed, built_in_count, catalog, &[user],),
            1
        );
        assert_eq!(displayed.items.len(), built_in_count + 2);
        assert!(displayed.items.iter().any(|item| item.name == "My chair"));
    }

    #[test]
    fn textures_import_supports_java_style_confirm_then_replace() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("surfaces.sh3t");
        let controller = controller(&temp);
        let properties = |name: &str| {
            format!(
                "name=Test textures library\n\
                 id#1=test-texture\n\
                 name#1={name}\n\
                 category#1=Fabric\n\
                 image#1=/fabric.png\n\
                 width#1=25\n\
                 height#1=40\n"
            )
        };
        write_archive(
            &source,
            "PluginTexturesCatalog.properties",
            &properties("Blue fabric"),
        );
        controller
            .import(
                LibraryImportKind::Textures,
                &source,
                LibraryOverwritePolicy::Refuse,
            )
            .unwrap();
        assert!(
            controller
                .library_exists(LibraryImportKind::Textures, &source)
                .unwrap()
        );

        write_archive(
            &source,
            "PluginTexturesCatalog.properties",
            &properties("Green fabric"),
        );
        let error = controller
            .import(
                LibraryImportKind::Textures,
                &source,
                LibraryOverwritePolicy::Refuse,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            LibraryImportError::Mutation(FileMutationError::AlreadyExists { .. })
        ));
        let outcome = controller
            .import(
                LibraryImportKind::Textures,
                &source,
                LibraryOverwritePolicy::Replace,
            )
            .unwrap();
        assert!(outcome.install.replaced_existing);
        let ImportedLibraryCatalog::Textures(catalog) = outcome.catalog else {
            panic!("expected textures refresh");
        };
        assert_eq!(catalog.textures[0].name, "Green fabric");
        assert_eq!(
            std::fs::canonicalize(outcome.install.destination.parent().unwrap()).unwrap(),
            std::fs::canonicalize(
                temp.path()
                    .join("application")
                    .join(TEXTURES_LIBRARY_FOLDER)
            )
            .unwrap()
        );
    }

    #[test]
    fn malformed_archive_is_typed_and_never_installed() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("broken.sh3f");
        std::fs::write(&source, b"not a zip archive").unwrap();
        let controller = controller(&temp);

        let error = controller
            .import(
                LibraryImportKind::Furniture,
                &source,
                LibraryOverwritePolicy::Refuse,
            )
            .unwrap_err();
        assert!(matches!(
            error,
            LibraryImportError::InvalidLibrary {
                kind: LibraryImportKind::Furniture,
                ..
            }
        ));
        assert!(!temp.path().join("application").exists());
    }
}
