//! Inspection of Sweet Home 3D SH3L language-library archives.

use crate::{
    CatalogLibrary, CatalogLibraryKind, CatalogLocale, LibraryCatalogError, read_archive_bundle,
    version_sorted_files,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::ZipArchive;

const LANGUAGE_LIBRARY_FAMILY: &str = "PluginLanguageLibrary";

/// How SH3L metadata was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageLibraryMetadataSource {
    ResourceBundle,
    FileNameFallback,
}

/// Renderer- and class-loader-neutral inspection of an SH3L archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageLibraryInspection {
    pub library: CatalogLibrary,
    /// Languages in first archive-entry occurrence order, like Java's
    /// `LinkedHashSet` scan.
    pub languages: Vec<String>,
    pub metadata_source: LanguageLibraryMetadataSource,
    pub property_entries: Vec<String>,
    pub archive_entry_count: usize,
}

/// Directory-level language libraries in Java's two observable orders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageLibraryCollection {
    /// Successfully inspected archives, newest filename version first.
    pub inspections: Vec<LanguageLibraryInspection>,
    /// Metadata order returned by Java's `getLibraries`: every processed
    /// library is inserted at index zero.
    pub libraries: Vec<CatalogLibrary>,
    /// Java `TreeSet` ordering over built-in and plugin languages.
    pub supported_languages: BTreeSet<String>,
}

#[derive(Debug, Error)]
pub enum LanguageLibraryError {
    #[error("failed to access language library {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid language library archive {path}: {message}")]
    Archive { path: PathBuf, message: String },
    #[error("language library {path} contains no localized .properties entries")]
    NoLanguages { path: PathBuf },
    #[error(transparent)]
    Catalog(#[from] LibraryCatalogError),
}

/// Inspects an SH3L ZIP/JAR and reads optional `PluginLanguageLibrary`
/// metadata using the same locale overlay order as Java `ResourceBundle`.
pub fn inspect_language_library(
    path: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<LanguageLibraryInspection, LanguageLibraryError> {
    let path = path.as_ref();
    let file = File::open(path).map_err(|source| LanguageLibraryError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut archive = ZipArchive::new(file).map_err(|source| LanguageLibraryError::Archive {
        path: path.to_owned(),
        message: source.to_string(),
    })?;
    let archive_entry_count = archive.len();
    let mut languages = Vec::new();
    let mut identified_languages = HashSet::new();
    let mut property_entries = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|source| LanguageLibraryError::Archive {
                path: path.to_owned(),
                message: source.to_string(),
            })?;
        let entry_name = entry.name().to_owned();
        if entry_name.contains(".properties") {
            property_entries.push(entry_name.clone());
        }
        if let Some(language) = language_from_entry(&entry_name)
            && identified_languages.insert(language.clone())
        {
            languages.push(language);
        }
    }
    if languages.is_empty() {
        return Err(LanguageLibraryError::NoLanguages {
            path: path.to_owned(),
        });
    }

    let location = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let (metadata, metadata_source) =
        match read_archive_bundle(path, LANGUAGE_LIBRARY_FAMILY, locale) {
            Ok(properties) => (
                metadata_from_properties(&location, &properties),
                LanguageLibraryMetadataSource::ResourceBundle,
            ),
            Err(LibraryCatalogError::MissingBundle { .. }) => (
                fallback_metadata(&location, &languages),
                LanguageLibraryMetadataSource::FileNameFallback,
            ),
            Err(error) => return Err(error.into()),
        };

    Ok(LanguageLibraryInspection {
        library: metadata,
        languages,
        metadata_source,
        property_entries,
        archive_entry_count,
    })
}

/// Inspects all regular files in an SH3L plugin folder. Malformed and
/// language-less files are skipped like `FileUserPreferences`.
pub fn inspect_language_library_directory(
    directory: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<LanguageLibraryCollection, LanguageLibraryError> {
    let paths = version_sorted_files(directory.as_ref()).map_err(LanguageLibraryError::Catalog)?;
    let mut inspections = Vec::new();
    let mut libraries = Vec::new();
    let mut supported_languages = crate::DEFAULT_SUPPORTED_LANGUAGES
        .iter()
        .map(|language| (*language).to_owned())
        .collect::<BTreeSet<_>>();
    for path in paths {
        match inspect_language_library(&path, locale) {
            Ok(inspection) => {
                supported_languages.extend(inspection.languages.iter().cloned());
                libraries.insert(0, inspection.library.clone());
                inspections.push(inspection);
            }
            Err(LanguageLibraryError::Io { .. })
            | Err(LanguageLibraryError::Archive { .. })
            | Err(LanguageLibraryError::NoLanguages { .. }) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(LanguageLibraryCollection {
        inspections,
        libraries,
        supported_languages,
    })
}

fn language_from_entry(entry_name: &str) -> Option<String> {
    let underscore = entry_name.find('_')?;
    let extension = entry_name.rfind(".properties")?;
    if underscore >= extension.saturating_sub(2) {
        return None;
    }
    let language = &entry_name[underscore + 1..extension];
    let country_separator = language.find('_');
    ((country_separator == Some(2) && language.len() == 5) || language.len() == 2)
        .then(|| language.to_owned())
}

fn metadata_from_properties(
    location: &Path,
    properties: &HashMap<String, String>,
) -> CatalogLibrary {
    CatalogLibrary {
        location: location.to_owned(),
        kind: CatalogLibraryKind::Language,
        id: properties.get("id").cloned(),
        name: properties.get("name").cloned(),
        description: properties.get("description").cloned(),
        version: properties.get("version").cloned(),
        license: properties.get("license").cloned(),
        provider: properties.get("provider").cloned(),
    }
}

fn fallback_metadata(location: &Path, languages: &[String]) -> CatalogLibrary {
    CatalogLibrary {
        location: location.to_owned(),
        kind: CatalogLibraryKind::Language,
        id: None,
        name: Some(default_language_library_name(languages)),
        description: None,
        version: default_version(location),
        license: None,
        provider: None,
    }
}

fn default_version(path: &Path) -> Option<String> {
    let file_name = path.file_name()?.to_str()?;
    let hyphen = file_name.rfind('-')?;
    if hyphen == 0 {
        return None;
    }
    let point = file_name.rfind('.').unwrap_or(file_name.len());
    if point <= hyphen + 1 {
        return None;
    }
    let version = &file_name[hyphen + 1..point];
    version
        .chars()
        .all(|character| character.is_ascii_digit() || character == '.')
        .then(|| version.to_owned())
}

fn default_language_library_name(languages: &[String]) -> String {
    let mut description = languages
        .iter()
        .map(|language| {
            let (language, country) = language
                .split_once('_')
                .map_or((language.as_str(), None), |(language, country)| {
                    (language, Some(country))
                });
            let mut display = english_language_name(language).to_owned();
            if let Some(country) = country {
                display.push_str(" (");
                display.push_str(english_country_name(country));
                display.push(')');
            }
            display
        })
        .collect::<Vec<_>>()
        .join(", ");
    if languages.len() > 1 {
        description.push_str(" languages support");
    } else {
        description.push_str(" language support");
    }
    description
}

fn english_language_name(code: &str) -> &str {
    match code {
        "bg" => "Bulgarian",
        "cs" => "Czech",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "es" => "Spanish",
        "fr" => "French",
        "hu" => "Hungarian",
        "it" => "Italian",
        "ja" => "Japanese",
        "nl" => "Dutch",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "sv" => "Swedish",
        "vi" => "Vietnamese",
        "zh" => "Chinese",
        _ => code,
    }
}

fn english_country_name(code: &str) -> &str {
    match code {
        "BR" => "Brazil",
        "CN" => "China",
        "TW" => "Taiwan",
        "US" => "United States",
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn write_archive(path: &Path, entries: &[(&str, &str)]) {
        let file = File::create(path).unwrap();
        let mut archive = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, content) in entries {
            archive.start_file(*name, options).unwrap();
            archive.write_all(content.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
    }

    #[test]
    fn inspects_languages_in_archive_order_and_localized_default_library_metadata() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("translations-9.1.sh3l");
        write_archive(
            &path,
            &[
                ("com/example/Messages_fr.properties", "hello=Bonjour\n"),
                ("com/example/Other_pt_BR.properties", "hello=Olá\n"),
                ("com/example/Duplicate_fr.properties", "hello=Salut\n"),
                ("com/example/Invalid_eng.properties", "hello=No\n"),
                (
                    "PluginLanguageLibrary.properties",
                    "id=translations\nname=Translations\nversion=9.0\nprovider=eTeks\n",
                ),
                (
                    "PluginLanguageLibrary_fr.properties",
                    "name=Traductions\ndescription=Interface française\n",
                ),
            ],
        );

        let locale = CatalogLocale::new("fr", Some("FR")).unwrap();
        let inspection = inspect_language_library(&path, &locale).unwrap();
        // The localized metadata bundle itself is a Java-detected language
        // resource, in addition to application bundles.
        assert_eq!(inspection.languages, ["fr", "pt_BR"]);
        assert_eq!(
            inspection.metadata_source,
            LanguageLibraryMetadataSource::ResourceBundle
        );
        assert_eq!(inspection.library.kind, CatalogLibraryKind::Language);
        assert_eq!(inspection.library.id.as_deref(), Some("translations"));
        assert_eq!(inspection.library.name.as_deref(), Some("Traductions"));
        assert_eq!(
            inspection.library.description.as_deref(),
            Some("Interface française")
        );
        assert_eq!(inspection.library.version.as_deref(), Some("9.0"));
        assert_eq!(inspection.library.provider.as_deref(), Some("eTeks"));
        assert_eq!(inspection.archive_entry_count, 6);
        assert_eq!(inspection.property_entries.len(), 6);
    }

    #[test]
    fn missing_metadata_uses_java_filename_and_english_language_fallbacks() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("community-languages-7.2.sh3l");
        write_archive(
            &path,
            &[
                ("Messages_fr.properties", "hello=Bonjour\n"),
                ("Messages_pt_BR.properties", "hello=Olá\n"),
            ],
        );

        let inspection = inspect_language_library(&path, &CatalogLocale::en_us()).unwrap();
        assert_eq!(
            inspection.metadata_source,
            LanguageLibraryMetadataSource::FileNameFallback
        );
        assert_eq!(inspection.languages, ["fr", "pt_BR"]);
        assert_eq!(
            inspection.library.name.as_deref(),
            Some("French, Portuguese (Brazil) languages support")
        );
        assert_eq!(inspection.library.version.as_deref(), Some("7.2"));
        assert_eq!(inspection.library.id, None);
    }

    #[test]
    fn archive_without_supported_language_suffix_is_rejected() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("broken.sh3l");
        write_archive(&path, &[("Messages_english.properties", "hello=Hello\n")]);

        assert!(matches!(
            inspect_language_library(&path, &CatalogLocale::en_us()),
            Err(LanguageLibraryError::NoLanguages { .. })
        ));
    }

    #[test]
    fn malformed_zip_is_typed() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("broken.sh3l");
        fs::write(&path, b"not a zip").unwrap();
        assert!(matches!(
            inspect_language_library(&path, &CatalogLocale::en_us()),
            Err(LanguageLibraryError::Archive { .. })
        ));
    }

    #[test]
    fn directory_uses_newest_first_processing_and_reverse_library_metadata_order() {
        let directory = tempdir().unwrap();
        let older = directory.path().join("translations-2.sh3l");
        let newer = directory.path().join("translations-10.sh3l");
        write_archive(
            &older,
            &[
                ("Messages_fr.properties", "hello=Bonjour\n"),
                ("PluginLanguageLibrary.properties", "name=Version 2\n"),
            ],
        );
        write_archive(
            &newer,
            &[
                ("Messages_de.properties", "hello=Hallo\n"),
                ("PluginLanguageLibrary.properties", "name=Version 10\n"),
            ],
        );
        fs::write(directory.path().join("notes.txt"), b"not an archive").unwrap();

        let collection =
            inspect_language_library_directory(directory.path(), &CatalogLocale::en_us()).unwrap();
        assert_eq!(collection.inspections.len(), 2);
        assert_eq!(
            collection
                .inspections
                .iter()
                .map(|inspection| inspection.library.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Version 10", "Version 2"]
        );
        assert_eq!(
            collection
                .libraries
                .iter()
                .map(|library| library.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Version 2", "Version 10"]
        );
        assert!(collection.supported_languages.contains("de"));
        assert!(collection.supported_languages.contains("fr"));
        assert!(collection.supported_languages.contains("zh_TW"));
    }
}
