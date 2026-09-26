//! External SH3F furniture and SH3T texture library loading.
//!
//! The projection follows `ResourceBundleTools.getBundle`: the unqualified
//! properties file is overlaid by language and then language-country entries.
//! Library arrays follow the Java constructors too: files are processed in
//! caller order (or newest-file-version first for directories), the first
//! occurrence of an ID wins, and each processed library is inserted at index
//! zero in the returned metadata list.

use super::{
    CatalogContent, CatalogContentLocator, CatalogError, CatalogItem, CatalogLibrary,
    CatalogLibraryKind, CatalogLocale, CatalogTexture, FurnitureLibraryCatalog, TextureCategory,
    TextureLibraryCatalog, TexturePropertyKey, group_categories, has_url_scheme, java_boolean,
    optional, optional_owned, parse_item, required, required_f32, unsupported_prefixes,
};
use encoding_rs::UTF_8;
use java_properties::PropertiesIter;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::ZipArchive;
use zip::result::ZipError;

const FURNITURE_FAMILY: &str = "PluginFurnitureCatalog";
const TEXTURES_FAMILY: &str = "PluginTexturesCatalog";

/// A failure while opening or projecting an external catalog library.
#[derive(Debug, Error)]
pub enum LibraryCatalogError {
    #[error("failed to access catalog library {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid catalog library archive {path}: {source}")]
    Archive {
        path: PathBuf,
        #[source]
        source: ZipError,
    },
    #[error("catalog library {path} has no {family} resource bundle for the requested locale")]
    MissingBundle { path: PathBuf, family: &'static str },
    #[error("invalid catalog data in library {path}: {source}")]
    Catalog {
        path: PathBuf,
        #[source]
        source: CatalogError,
    },
}

/// Loads one SH3F furniture library.
pub fn load_furniture_library(
    path: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<FurnitureLibraryCatalog, LibraryCatalogError> {
    load_furniture_paths(vec![path.as_ref().to_owned()], locale, false)
}

/// Loads SH3F libraries in caller order. The first occurrence of an ID wins.
pub fn load_furniture_libraries<I, P>(
    paths: I,
    locale: &CatalogLocale,
) -> Result<FurnitureLibraryCatalog, LibraryCatalogError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    load_furniture_paths(
        paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect(),
        locale,
        false,
    )
}

/// Loads all regular files in a furniture plugin directory. As in Java,
/// filenames are processed in reverse version order, regardless of extension.
pub fn load_furniture_library_directory(
    directory: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<FurnitureLibraryCatalog, LibraryCatalogError> {
    load_furniture_paths(version_sorted_files(directory.as_ref())?, locale, true)
}

fn load_furniture_paths(
    paths: Vec<PathBuf>,
    locale: &CatalogLocale,
    ignore_unreadable_archives: bool,
) -> Result<FurnitureLibraryCatalog, LibraryCatalogError> {
    let mut libraries = Vec::new();
    let mut items = Vec::new();
    let mut identified = HashSet::new();
    let mut unsupported_property_prefixes = BTreeSet::new();

    for path in paths {
        let properties = match read_archive_bundle(&path, FURNITURE_FAMILY, locale) {
            Ok(properties) => properties,
            Err(error) if ignore_unreadable_archives && is_unreadable_library(&error) => continue,
            Err(error) => return Err(error),
        };
        let location = canonical_location(&path);
        libraries.insert(
            0,
            library_metadata(&location, CatalogLibraryKind::Furniture, &properties),
        );
        unsupported_property_prefixes.extend(unsupported_prefixes(&properties));

        let mut index = 1;
        loop {
            if optional(&properties, "ignored", index).is_some_and(java_boolean) {
                index += 1;
                continue;
            }
            if optional(&properties, "name", index).is_none() {
                break;
            }
            let mut item = parse_item(Path::new(""), &properties, index).map_err(|source| {
                LibraryCatalogError::Catalog {
                    path: path.clone(),
                    source,
                }
            })?;
            bind_furniture_content(&mut item, &location);
            if item
                .id
                .as_ref()
                .is_none_or(|id| identified.insert(id.clone()))
            {
                items.push(item);
            }
            index += 1;
        }
    }

    let categories = group_categories(&items);
    Ok(FurnitureLibraryCatalog {
        libraries,
        items,
        categories,
        unsupported_property_prefixes,
    })
}

/// Loads one SH3T texture library.
pub fn load_textures_library(
    path: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<TextureLibraryCatalog, LibraryCatalogError> {
    load_texture_paths(vec![path.as_ref().to_owned()], locale, false)
}

/// Alias with singular `texture`, matching the SH3T file's purpose.
pub fn load_texture_library(
    path: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<TextureLibraryCatalog, LibraryCatalogError> {
    load_textures_library(path, locale)
}

/// Loads SH3T libraries in caller order. The first occurrence of an ID wins.
pub fn load_textures_libraries<I, P>(
    paths: I,
    locale: &CatalogLocale,
) -> Result<TextureLibraryCatalog, LibraryCatalogError>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    load_texture_paths(
        paths
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect(),
        locale,
        false,
    )
}

/// Loads all regular files in a textures plugin directory in reverse Java
/// file-version order.
pub fn load_textures_library_directory(
    directory: impl AsRef<Path>,
    locale: &CatalogLocale,
) -> Result<TextureLibraryCatalog, LibraryCatalogError> {
    load_texture_paths(version_sorted_files(directory.as_ref())?, locale, true)
}

fn load_texture_paths(
    paths: Vec<PathBuf>,
    locale: &CatalogLocale,
    ignore_unreadable_archives: bool,
) -> Result<TextureLibraryCatalog, LibraryCatalogError> {
    let mut libraries = Vec::new();
    let mut textures = Vec::new();
    let mut identified = HashSet::new();
    let mut unsupported_property_prefixes = BTreeSet::new();

    for path in paths {
        let properties = match read_archive_bundle(&path, TEXTURES_FAMILY, locale) {
            Ok(properties) => properties,
            Err(error) if ignore_unreadable_archives && is_unreadable_library(&error) => continue,
            Err(error) => return Err(error),
        };
        let location = canonical_location(&path);
        libraries.insert(
            0,
            library_metadata(&location, CatalogLibraryKind::Textures, &properties),
        );
        unsupported_property_prefixes.extend(texture_unsupported_prefixes(&properties));

        let mut index = 1;
        loop {
            if optional(&properties, "ignored", index).is_some_and(java_boolean) {
                index += 1;
                continue;
            }
            if optional(&properties, TexturePropertyKey::Name.prefix(), index).is_none() {
                break;
            }
            let texture = parse_texture(&properties, index, &location).map_err(|source| {
                LibraryCatalogError::Catalog {
                    path: path.clone(),
                    source,
                }
            })?;
            if texture
                .id
                .as_ref()
                .is_none_or(|id| identified.insert(id.clone()))
            {
                textures.push(texture);
            }
            index += 1;
        }
    }

    let categories = group_texture_categories(&textures);
    Ok(TextureLibraryCatalog {
        libraries,
        textures,
        categories,
        unsupported_property_prefixes,
    })
}

fn parse_texture(
    properties: &HashMap<String, String>,
    index: usize,
    archive_path: &Path,
) -> Result<CatalogTexture, CatalogError> {
    let name = required(properties, TexturePropertyKey::Name.prefix(), index)?.to_owned();
    let image_resource = required(properties, TexturePropertyKey::Image.prefix(), index)?;
    let width = required_f32(properties, TexturePropertyKey::Width.prefix(), index)?;
    let height = required_f32(properties, TexturePropertyKey::Height.prefix(), index)?;
    let category = required(properties, TexturePropertyKey::Category.prefix(), index)?.to_owned();
    let digest = optional(properties, TexturePropertyKey::ImageDigest.prefix(), index);

    Ok(CatalogTexture {
        index,
        id: optional_owned(properties, TexturePropertyKey::Id.prefix(), index),
        name,
        category,
        image: archive_content(archive_path, image_resource, digest, false),
        width,
        height,
        creator: optional_owned(properties, TexturePropertyKey::Creator.prefix(), index),
    })
}

fn bind_furniture_content(item: &mut CatalogItem, archive_path: &Path) {
    bind_archive_content(&mut item.icon, archive_path);
    if let Some(plan_icon) = &mut item.plan_icon {
        bind_archive_content(plan_icon, archive_path);
    }
    bind_archive_content(&mut item.model, archive_path);
}

fn bind_archive_content(content: &mut CatalogContent, archive_path: &Path) {
    if has_url_scheme(&content.resource) {
        content.source_path = None;
        content.locator = CatalogContentLocator::Url(content.resource.clone());
    } else {
        content.source_path = None;
        content.locator = CatalogContentLocator::ArchiveEntry {
            archive_path: archive_path.to_owned(),
            entry: archive_entry_name(&content.resource),
        };
    }
}

fn archive_content(
    archive_path: &Path,
    resource: &str,
    digest: Option<&str>,
    multi_part: bool,
) -> CatalogContent {
    let mut content = super::content(Path::new(""), resource, digest, multi_part);
    bind_archive_content(&mut content, archive_path);
    content
}

fn archive_entry_name(resource: &str) -> String {
    resource.trim_start_matches(['/', '\\']).replace('\\', "/")
}

fn library_metadata(
    location: &Path,
    kind: CatalogLibraryKind,
    properties: &HashMap<String, String>,
) -> CatalogLibrary {
    CatalogLibrary {
        location: location.to_owned(),
        kind,
        id: plain_optional(properties, "id"),
        name: plain_optional(properties, "name"),
        description: plain_optional(properties, "description"),
        version: plain_optional(properties, "version"),
        license: plain_optional(properties, "license"),
        provider: plain_optional(properties, "provider"),
    }
}

fn plain_optional(properties: &HashMap<String, String>, key: &str) -> Option<String> {
    properties.get(key).cloned()
}

pub(crate) fn read_archive_bundle(
    path: &Path,
    family: &'static str,
    locale: &CatalogLocale,
) -> Result<HashMap<String, String>, LibraryCatalogError> {
    let file = File::open(path).map_err(|source| LibraryCatalogError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut archive = ZipArchive::new(file).map_err(|source| LibraryCatalogError::Archive {
        path: path.to_owned(),
        source,
    })?;
    let mut properties = HashMap::new();
    let mut found = false;
    let entries = [
        format!("{family}.properties"),
        format!("{family}_{}.properties", locale.language),
        locale
            .country
            .as_ref()
            .map(|country| format!("{family}_{}_{}.properties", locale.language, country))
            .unwrap_or_default(),
    ];

    for entry in entries.into_iter().filter(|entry| !entry.is_empty()) {
        let mut bytes = Vec::new();
        match archive.by_name(&entry) {
            Ok(mut file) => {
                file.read_to_end(&mut bytes)
                    .map_err(|source| LibraryCatalogError::Io {
                        path: path.to_owned(),
                        source,
                    })?;
            }
            Err(ZipError::FileNotFound) => continue,
            Err(source) => {
                return Err(LibraryCatalogError::Archive {
                    path: path.to_owned(),
                    source,
                });
            }
        }
        found = true;
        let layer = parse_properties_bytes(path, &entry, &bytes)?;
        properties.extend(layer);
    }

    if found {
        Ok(properties)
    } else {
        Err(LibraryCatalogError::MissingBundle {
            path: path.to_owned(),
            family,
        })
    }
}

fn parse_properties_bytes(
    archive_path: &Path,
    entry: &str,
    bytes: &[u8],
) -> Result<HashMap<String, String>, LibraryCatalogError> {
    // PropertyResourceBundle(InputStream) in current Java first attempts UTF-8
    // and falls back to the legacy single-byte properties encoding.
    let legacy_bytes;
    let input = if std::str::from_utf8(bytes).is_ok() {
        bytes
    } else {
        // ISO-8859-1 maps every byte directly to the same Unicode code point.
        // This intentionally differs from the WHATWG windows-1252 alias for
        // bytes 80..9F and matches PropertyResourceBundle's legacy fallback.
        legacy_bytes = bytes
            .iter()
            .map(|byte| char::from(*byte))
            .collect::<String>()
            .into_bytes();
        legacy_bytes.as_slice()
    };
    let mut properties = HashMap::new();
    let mut parser = PropertiesIter::new_with_encoding(input, UTF_8);
    parser
        .read_into(|key, value| {
            properties.insert(key, value);
        })
        .map_err(|error| LibraryCatalogError::Catalog {
            path: archive_path.to_owned(),
            source: CatalogError::Properties {
                path: PathBuf::from(format!("{}!/{entry}", archive_path.display())),
                line: error.line_number(),
                message: error.to_string(),
            },
        })?;
    Ok(properties)
}

fn is_unreadable_library(error: &LibraryCatalogError) -> bool {
    matches!(
        error,
        LibraryCatalogError::Io { .. }
            | LibraryCatalogError::Archive { .. }
            | LibraryCatalogError::MissingBundle { .. }
            | LibraryCatalogError::Catalog {
                source: CatalogError::Properties { .. },
                ..
            }
    )
}

fn canonical_location(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

pub(crate) fn version_sorted_files(directory: &Path) -> Result<Vec<PathBuf>, LibraryCatalogError> {
    let entries = fs::read_dir(directory).map_err(|source| LibraryCatalogError::Io {
        path: directory.to_owned(),
        source,
    })?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| LibraryCatalogError::Io {
            path: directory.to_owned(),
            source,
        })?;
        let file_type = entry
            .file_type()
            .map_err(|source| LibraryCatalogError::Io {
                path: entry.path(),
                source,
            })?;
        if file_type.is_file() {
            files.push(entry.path());
        }
    }
    files.sort_by(|left, right| file_version_compare(right, left));
    Ok(files)
}

fn file_version_compare(left: &Path, right: &Path) -> Ordering {
    let mut left = left
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let mut right = right
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let left_extension = left.rsplit_once('.').map(|(_, extension)| extension);
    let right_extension = right.rsplit_once('.').map(|(_, extension)| extension);
    if left_extension.is_some() && left_extension == right_extension {
        left = left.rsplit_once('.').map_or(left, |(stem, _)| stem);
        right = right.rsplit_once('.').map_or(right, |(stem, _)| stem);
    }
    compare_versions(left, right)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VersionPart {
    Number(i128),
    Text(String),
}

fn compare_versions(left: &str, right: &str) -> Ordering {
    let left = split_version(left);
    let right = split_version(right);
    let length = left.len().max(right.len());
    for index in 0..length {
        let left = left.get(index).cloned().unwrap_or(VersionPart::Number(0));
        let right = right.get(index).cloned().unwrap_or(VersionPart::Number(0));
        let ordering = match (pre_release(left), pre_release(right)) {
            (VersionPart::Number(left), VersionPart::Number(right)) => left.cmp(&right),
            (VersionPart::Text(left), VersionPart::Text(right)) => left.cmp(&right),
            (VersionPart::Text(_), VersionPart::Number(right)) => {
                if right > 0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (VersionPart::Number(left), VersionPart::Text(_)) => {
                if left > 0 {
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
    let mut result = Vec::new();
    for token in
        value.split(|character: char| character.is_ascii_punctuation() || character.is_whitespace())
    {
        let mut start = 0;
        let characters = token.char_indices().collect::<Vec<_>>();
        while start < characters.len() {
            let digits = characters[start].1.is_ascii_digit();
            let mut end = start + 1;
            while end < characters.len() && characters[end].1.is_ascii_digit() == digits {
                end += 1;
            }
            let byte_start = characters[start].0;
            let byte_end = characters
                .get(end)
                .map_or(token.len(), |(offset, _)| *offset);
            let part = &token[byte_start..byte_end];
            if digits {
                result.push(VersionPart::Number(part.parse().unwrap_or(i128::MAX)));
            } else {
                result.push(VersionPart::Text(part.to_owned()));
            }
            start = end;
        }
    }
    result
}

fn pre_release(part: VersionPart) -> VersionPart {
    match part {
        VersionPart::Text(value) if value.eq_ignore_ascii_case("alpha") => VersionPart::Number(-3),
        VersionPart::Text(value) if value.eq_ignore_ascii_case("beta") => VersionPart::Number(-2),
        VersionPart::Text(value) if value.eq_ignore_ascii_case("rc") => VersionPart::Number(-1),
        other => other,
    }
}

pub(crate) fn group_texture_categories(textures: &[CatalogTexture]) -> Vec<TextureCategory> {
    let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (position, texture) in textures.iter().enumerate() {
        grouped
            .entry(texture.category.clone())
            .or_default()
            .push(position);
    }
    grouped
        .into_iter()
        .map(|(name, mut texture_positions)| {
            texture_positions.sort_by(|left, right| {
                textures[*left]
                    .name
                    .to_ascii_lowercase()
                    .cmp(&textures[*right].name.to_ascii_lowercase())
                    .then_with(|| textures[*left].index.cmp(&textures[*right].index))
            });
            TextureCategory {
                name,
                texture_positions,
            }
        })
        .collect()
}

fn texture_unsupported_prefixes(properties: &HashMap<String, String>) -> BTreeSet<String> {
    properties
        .keys()
        .filter_map(|property_key| {
            let (prefix, suffix) = property_key.rsplit_once('#')?;
            let index = suffix.split_once(':').map_or(suffix, |(index, _)| index);
            index.trim().parse::<usize>().ok()?;
            (prefix != "ignored" && TexturePropertyKey::from_prefix(prefix).is_none())
                .then(|| prefix.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let suffix = NEXT_TEMP.fetch_add(1, AtomicOrdering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("sh3d-catalog-{}-{suffix}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn write_archive(path: &Path, entries: &[(&str, &str)]) {
        let file = File::create(path).unwrap();
        let mut archive = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, body) in entries {
            archive.start_file(*name, options).unwrap();
            archive.write_all(body.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
    }

    fn furniture_properties(library_name: &str, item_id: &str, item_name: &str) -> String {
        format!(
            "id=library-{library_name}\n\
             name={library_name}\n\
             description=Test library\n\
             version=1.2\n\
             license=GPL\n\
             provider=eTeks\n\
             id#1={item_id}\n\
             name#1={item_name}\n\
             category#1=Furniture\n\
             icon#1=/icons/chair.png\n\
             iconDigest#1=AQIDBA==\n\
             planIcon#1=/plans/chair.png\n\
             model#1=/models/chair.obj\n\
             modelDigest#1=BQYHCA==\n\
             multiPartModel#1=true\n\
             width#1=100\n\
             depth#1=50\n\
             height#1=75\n\
             movable#1=true\n\
             doorOrWindow#1=false\n"
        )
    }

    fn texture_properties(library_name: &str, texture_id: &str, texture_name: &str) -> String {
        format!(
            "name={library_name}\n\
             id#1={texture_id}\n\
             name#1={texture_name}\n\
             category#1=Fabric\n\
             image#1=/images/fabric.png\n\
             imageDigest#1=CQoLDA==\n\
             width#1=25.5\n\
             height#1=40\n\
             creator#1=Designer\n"
        )
    }

    #[test]
    fn furniture_overlays_unicode_continuations_and_archive_content_match_java() {
        let temp = TestDirectory::new();
        let path = temp.join("localized.sh3f");
        let base = furniture_properties("Base library", "chair", "Base chair");
        write_archive(
            &path,
            &[
                (FURNITURE_FAMILY.to_owned() + ".properties", base.as_str()),
                (
                    format!("{FURNITURE_FAMILY}_en.properties"),
                    "name=English library\nname#1=Café \\\n                       chair\n",
                ),
                (
                    format!("{FURNITURE_FAMILY}_en_US.properties"),
                    "name=US library\ncategory#1=Living room\n",
                ),
            ]
            .iter()
            .map(|(name, body)| (name.as_str(), *body))
            .collect::<Vec<_>>(),
        );

        let catalog = load_furniture_library(&path, &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.libraries.len(), 1);
        assert_eq!(
            catalog.libraries[0].id.as_deref(),
            Some("library-Base library")
        );
        assert_eq!(catalog.libraries[0].name.as_deref(), Some("US library"));
        assert_eq!(
            catalog.libraries[0].description.as_deref(),
            Some("Test library")
        );
        assert_eq!(catalog.libraries[0].version.as_deref(), Some("1.2"));
        assert_eq!(catalog.libraries[0].license.as_deref(), Some("GPL"));
        assert_eq!(catalog.libraries[0].provider.as_deref(), Some("eTeks"));

        let item = &catalog.items[0];
        assert_eq!(item.name, "Café chair");
        assert_eq!(item.category, "Living room");
        assert_eq!(item.icon.digest.as_deref(), Some([1, 2, 3, 4].as_slice()));
        assert_eq!(item.model.digest.as_deref(), Some([5, 6, 7, 8].as_slice()));
        assert!(!item.icon.multi_part);
        assert!(!item.plan_icon.as_ref().unwrap().multi_part);
        assert!(item.model.multi_part);
        assert_eq!(item.icon.source_path, None);
        assert_eq!(
            item.icon.locator,
            CatalogContentLocator::ArchiveEntry {
                archive_path: fs::canonicalize(&path).unwrap(),
                entry: "icons/chair.png".to_owned(),
            }
        );
    }

    #[test]
    fn language_only_texture_bundle_supports_complete_schema_and_unicode() {
        let temp = TestDirectory::new();
        let path = temp.join("unicode.sh3t");
        let language = texture_properties("Textūras", "fabric", "Tissu bleu");
        write_archive(
            &path,
            &[(
                &format!("{TEXTURES_FAMILY}_fr.properties"),
                language.as_str(),
            )],
        );

        let locale = CatalogLocale::new("fr", Some("FR")).unwrap();
        let catalog = load_textures_library(&path, &locale).unwrap();
        assert_eq!(catalog.libraries[0].name.as_deref(), Some("Textūras"));
        assert_eq!(catalog.libraries[0].kind, CatalogLibraryKind::Textures);
        assert_eq!(catalog.textures.len(), 1);
        let texture = &catalog.textures[0];
        assert_eq!(texture.id.as_deref(), Some("fabric"));
        assert_eq!(texture.name, "Tissu bleu");
        assert_eq!(texture.category, "Fabric");
        assert_eq!(texture.width, 25.5);
        assert_eq!(texture.height, 40.0);
        assert_eq!(texture.creator.as_deref(), Some("Designer"));
        assert_eq!(
            texture.image.digest.as_deref(),
            Some([9, 10, 11, 12].as_slice())
        );
        assert!(!texture.image.multi_part);
        assert_eq!(catalog.categories[0].texture_positions, [0]);
        assert!(catalog.unsupported_property_prefixes.is_empty());
    }

    #[test]
    fn malformed_required_texture_field_is_typed() {
        let temp = TestDirectory::new();
        let path = temp.join("broken.sh3t");
        write_archive(
            &path,
            &[(
                "PluginTexturesCatalog.properties",
                "name#1=Broken\ncategory#1=Fabric\nwidth#1=10\nheight#1=10\n",
            )],
        );

        let error = load_textures_library(&path, &CatalogLocale::en_us()).unwrap_err();
        assert!(matches!(
            error,
            LibraryCatalogError::Catalog {
                source: CatalogError::MissingProperty { index: 1, ref key },
                ..
            } if key == "image#1"
        ));
    }

    #[test]
    fn caller_order_controls_duplicate_precedence_and_library_order_is_reversed() {
        let temp = TestDirectory::new();
        let first = temp.join("first.sh3f");
        let second = temp.join("second.sh3f");
        let first_properties = furniture_properties("First", "duplicate", "First item");
        let second_properties = furniture_properties("Second", "duplicate", "Second item");
        write_archive(
            &first,
            &[("PluginFurnitureCatalog.properties", &first_properties)],
        );
        write_archive(
            &second,
            &[("PluginFurnitureCatalog.properties", &second_properties)],
        );

        let catalog = load_furniture_libraries([&first, &second], &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.items.len(), 1);
        assert_eq!(catalog.items[0].name, "First item");
        assert_eq!(
            catalog
                .libraries
                .iter()
                .map(|library| library.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Second", "First"]
        );
    }

    #[test]
    fn directory_uses_java_file_version_order_before_duplicate_filtering() {
        let temp = TestDirectory::new();
        let older = temp.join("chairs-2.sh3f");
        let newer = temp.join("chairs-10.sh3f");
        fs::write(
            temp.join("not-a-library.txt"),
            b"ignored by Java folder loading",
        )
        .unwrap();
        let older_properties = furniture_properties("Version 2", "chair", "Old chair");
        let newer_properties = furniture_properties("Version 10", "chair", "New chair");
        write_archive(
            &older,
            &[("PluginFurnitureCatalog.properties", &older_properties)],
        );
        write_archive(
            &newer,
            &[("PluginFurnitureCatalog.properties", &newer_properties)],
        );

        let catalog = load_furniture_library_directory(&temp.0, &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.items.len(), 1);
        assert_eq!(catalog.items[0].name, "New chair");
        assert_eq!(
            catalog
                .libraries
                .iter()
                .map(|library| library.name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Version 2", "Version 10"]
        );
    }

    #[test]
    fn ignored_indices_continue_and_id_less_textures_are_not_deduplicated() {
        let temp = TestDirectory::new();
        let path = temp.join("indices.sh3t");
        write_archive(
            &path,
            &[(
                "PluginTexturesCatalog.properties",
                "ignored#1=true\n\
                 name#2=First\ncategory#2=Z\nimage#2=/a.png\nwidth#2=1\nheight#2=2\n\
                 name#3=Second\ncategory#3=Z\nimage#3=/b.png\nwidth#3=3\nheight#3=4\n",
            )],
        );

        let catalog = load_texture_library(&path, &CatalogLocale::en_us()).unwrap();
        assert_eq!(catalog.textures.len(), 2);
        assert_eq!(catalog.textures[0].index, 2);
        assert_eq!(catalog.textures[1].index, 3);
        assert_eq!(catalog.categories[0].texture_positions, [0, 1]);
    }

    #[test]
    fn version_comparison_matches_java_examples_used_for_plugin_files() {
        assert_eq!(compare_versions("1.2beta4", "1.2rc1"), Ordering::Less);
        assert_eq!(compare_versions("1.2", "1.2.0.0"), Ordering::Equal);
        assert_eq!(compare_versions("chairs-10", "chairs-2"), Ordering::Greater);
        assert_eq!(compare_versions("1.2rc", "1.2"), Ordering::Less);
    }

    #[test]
    fn invalid_utf8_falls_back_to_iso_8859_1_like_property_resource_bundle() {
        let properties = parse_properties_bytes(
            Path::new("legacy.sh3t"),
            "PluginTexturesCatalog.properties",
            b"name#1=Caf\xe9\n",
        )
        .unwrap();
        assert_eq!(properties.get("name#1").map(String::as_str), Some("Café"));
    }
}
