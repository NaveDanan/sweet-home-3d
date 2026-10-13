use crate::{
    ASSET_LICENCE_MANIFEST_ENTRY, AssetLicenceManifest, Sh3dError,
    current_java::write_home_java_object, export::write_home_xml_with_content_names,
};
use sh3d_content::{ContentRef, EmbeddedContent, Sha1Digest};
use sh3d_core::{
    Baseboard, ContentProperty, FurnitureKind, Home, HomeMaterial, HomeObject,
    HomePieceOfFurniture, HomeTexture, PropertyValue,
};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::Path;
use tempfile::Builder;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Compression applied to every ZIP entry.
///
/// Sweet Home 3D uses DEFLATE even at level zero. `Stored` is exposed as an
/// explicit Rust extension for callers that need an uncompressed archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sh3dCompression {
    Deflated(u8),
    Stored,
}

impl Default for Sh3dCompression {
    fn default() -> Self {
        Self::Deflated(0)
    }
}

/// Controls whether content locators remain external or are embedded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Sh3dContentMode {
    /// Equivalent to Java `INCLUDE_NO_CONTENT`: locators are written unchanged
    /// and neither `ContentDigests` nor physical content entries are emitted.
    #[default]
    IncludeNoContent,
    /// Embed every content locator referenced by the model. The map keys are
    /// locator strings from the model; missing keys are rejected rather than
    /// producing a silently damaged archive.
    IncludeAllContent(BTreeMap<String, ContentRef>),
    /// Equivalent to Java `INCLUDE_TEMPORARY_CONTENT` when the caller supplies
    /// the temporary/home/simple subset. Referenced locators absent from this
    /// explicit map remain external.
    IncludeTemporaryContent(BTreeMap<String, ContentRef>),
}

/// Options for current `.sh3d` archives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sh3dWriteOptions {
    pub compression: Sh3dCompression,
    pub content: Sh3dContentMode,
}

struct PreparedContent {
    xml_names: HashMap<String, String>,
    manifest_names: HashMap<String, String>,
    manifest: Vec<(String, Sha1Digest)>,
    payloads: Vec<(usize, EmbeddedContent)>,
}

/// Writes the Java-compatible binary `Home` entry followed by `Home.xml`.
pub fn write_sh3d<W: Write + Seek>(
    writer: W,
    home: &Home,
    options: &Sh3dWriteOptions,
) -> Result<W, Sh3dError> {
    write_sh3d_inner(writer, home, options, true, None).map_err(Sh3dError::normalize_interrupted)
}

/// Writes only `Home.xml`, retaining the previous XML-only interoperability
/// mode for callers that intentionally don't want a binary compatibility entry.
pub fn write_sh3d_xml_only<W: Write + Seek>(
    writer: W,
    home: &Home,
    options: &Sh3dWriteOptions,
) -> Result<W, Sh3dError> {
    write_sh3d_inner(writer, home, options, false, None).map_err(Sh3dError::normalize_interrupted)
}

pub(crate) fn write_sh3d_inner<W: Write + Seek>(
    writer: W,
    home: &Home,
    options: &Sh3dWriteOptions,
    serialized_home: bool,
    asset_licence_manifest: Option<&AssetLicenceManifest>,
) -> Result<W, Sh3dError> {
    let prepared = prepare_content(home, &options.content, asset_licence_manifest)?;
    let asset_licence_manifest = asset_licence_manifest
        .map(|manifest| manifest.remap_archive_entries(&prepared.manifest_names));
    if let Some(manifest) = asset_licence_manifest.as_ref() {
        manifest.validate_entries(|name| {
            prepared.payloads.iter().find_map(|(allocation, content)| {
                content.entries.iter().find_map(|entry| {
                    (format!("{allocation}{}", entry.suffix) == name)
                        .then_some(entry.bytes.as_slice())
                })
            })
        })?;
    }
    let xml = write_home_xml_with_content_names(home, Some(&prepared.xml_names))?;
    let binary = serialized_home
        .then(|| write_home_java_object(home, Some(&prepared.xml_names)))
        .transpose()?;
    let file_options = file_options(options.compression)?;
    let mut archive = ZipWriter::new(writer);

    if let Some(binary) = binary {
        archive.start_file("Home", file_options)?;
        archive.write_all(&binary)?;
    }
    archive.start_file("Home.xml", file_options)?;
    archive.write_all(&xml)?;

    if !prepared.manifest.is_empty() {
        archive.start_file("ContentDigests", file_options)?;
        archive.write_all(b"ContentDigests-Version: 1.0\n\n")?;
        for (name, digest) in &prepared.manifest {
            writeln!(archive, "Name: {name}")?;
            writeln!(archive, "SHA-1-Digest: {}\n", digest.to_base64())?;
        }

        for (allocation, content) in prepared.payloads {
            for entry in content.entries {
                archive.start_file(format!("{allocation}{}", entry.suffix), file_options)?;
                archive.write_all(&entry.bytes)?;
            }
        }
    }

    if let Some(manifest) = asset_licence_manifest.as_ref() {
        archive.start_file(ASSET_LICENCE_MANIFEST_ENTRY, file_options)?;
        archive.write_all(
            &serde_json::to_vec_pretty(manifest)
                .map_err(|error| Sh3dError::AssetLicenceManifest(error.to_string()))?,
        )?;
    }

    Ok(archive.finish()?)
}

/// Saves through a sibling temporary file, verifies its ZIP prefix and central
/// directory, checks destination disk space, atomically replaces the target,
/// then re-reads the installed prefix.
pub fn save_sh3d(
    path: impl AsRef<Path>,
    home: &Home,
    options: &Sh3dWriteOptions,
) -> Result<(), Sh3dError> {
    save_sh3d_inner(path.as_ref(), home, options, true, None)
        .map_err(Sh3dError::normalize_interrupted)
}

/// Atomically saves an XML-only archive.
pub fn save_sh3d_xml_only(
    path: impl AsRef<Path>,
    home: &Home,
    options: &Sh3dWriteOptions,
) -> Result<(), Sh3dError> {
    save_sh3d_inner(path.as_ref(), home, options, false, None)
        .map_err(Sh3dError::normalize_interrupted)
}

pub(crate) fn save_sh3d_inner(
    path: &Path,
    home: &Home,
    options: &Sh3dWriteOptions,
    serialized_home: bool,
    asset_licence_manifest: Option<&AssetLicenceManifest>,
) -> Result<(), Sh3dError> {
    if path.exists() && path.metadata()?.permissions().readonly() {
        return Err(Sh3dError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("can't overwrite read-only file {}", path.display()),
        )));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = Builder::new()
        .prefix(".sh3d-save-")
        .suffix(".tmp")
        .tempfile_in(parent)?;

    write_sh3d_inner(
        temporary.as_file_mut(),
        home,
        options,
        serialized_home,
        asset_licence_manifest,
    )?;
    temporary.as_file_mut().flush()?;
    temporary.as_file().sync_all()?;
    verify_archive(temporary.path())?;

    let temporary_size = temporary.as_file().metadata()?.len();
    let existing_size = path.metadata().map_or(0, |metadata| metadata.len());
    // The sibling temporary already consumes its bytes on this filesystem.
    // Add them back to reconstruct the usable space before this save began.
    let usable_before_save = fs2::available_space(parent)?.saturating_add(temporary_size);
    if let Some(missing_bytes) = missing_space(usable_before_save, temporary_size, existing_size) {
        return Err(Sh3dError::NotEnoughSpace {
            path: path.to_owned(),
            missing_bytes,
        });
    }

    temporary
        .persist(path)
        .map_err(|error| Sh3dError::Io(error.error))?;
    verify_prefix(path)?;
    Ok(())
}

fn missing_space(usable: u64, temporary_size: u64, existing_size: u64) -> Option<u64> {
    let required = temporary_size.saturating_sub(existing_size);
    if usable != 0 && usable < required {
        Some(required - usable)
    } else {
        None
    }
}

/// Builds the `IncludeAllContent` source map for a home just read from an
/// existing `.sh3d`. The source archive remains read-only.
pub fn content_sources_from_archive(
    home: &Home,
    archive_path: impl AsRef<Path>,
) -> Result<BTreeMap<String, ContentRef>, Sh3dError> {
    let archive_path = archive_path.as_ref();
    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let mut names = std::collections::HashSet::new();
    for index in 0..archive.len() {
        names.insert(archive.by_index(index)?.name().to_owned());
    }

    let mut sources = BTreeMap::new();
    for locator in referenced_content_locators(home) {
        if names.contains(&locator) {
            sources
                .entry(locator.clone())
                .or_insert_with(|| ContentRef::home_entry(archive_path, locator));
        }
    }
    Ok(sources)
}

/// Builds source references for manifest assets even when the Home Model uses
/// quarantine placeholders and no longer names their archive entries directly.
pub fn asset_manifest_sources_from_archive(
    manifest: &AssetLicenceManifest,
    archive_path: impl AsRef<Path>,
) -> BTreeMap<String, ContentRef> {
    let archive_path = archive_path.as_ref();
    manifest
        .assets
        .iter()
        .map(|asset| {
            (
                asset.archive_entry.clone(),
                ContentRef::home_entry(archive_path, asset.archive_entry.clone()),
            )
        })
        .collect()
}

fn prepare_content(
    home: &Home,
    mode: &Sh3dContentMode,
    asset_licence_manifest: Option<&AssetLicenceManifest>,
) -> Result<PreparedContent, Sh3dError> {
    let mut prepared = PreparedContent {
        xml_names: HashMap::new(),
        manifest_names: HashMap::new(),
        manifest: Vec::new(),
        payloads: Vec::new(),
    };
    let (sources, require_every_source) = match mode {
        Sh3dContentMode::IncludeNoContent => return Ok(prepared),
        Sh3dContentMode::IncludeAllContent(sources) => (sources, true),
        Sh3dContentMode::IncludeTemporaryContent(sources) => (sources, false),
    };

    let home_locators = referenced_content_locators(home)
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let mut content_locators = home_locators.clone();
    if let Some(manifest) = asset_licence_manifest {
        content_locators.extend(
            manifest
                .assets
                .iter()
                .map(|asset| asset.archive_entry.clone())
                .filter(|locator| sources.contains_key(locator)),
        );
    }

    let mut digest_prefixes = HashMap::<Sha1Digest, String>::new();
    for locator in content_locators {
        if let Some(name) = prepared.manifest_names.get(&locator) {
            // A previous multipart allocation may already have embedded this
            // sibling. Every model reference still needs its XML/Java remap.
            if home_locators.contains(&locator) {
                prepared.xml_names.insert(locator, name.clone());
            }
            continue;
        }
        let Some(source) = sources.get(&locator) else {
            if require_every_source {
                return Err(Sh3dError::MissingContentSource(locator));
            }
            continue;
        };
        let digest = source.sha1()?;
        let content = source.embedded_content()?;
        if let Some(allocation_prefix) = digest_prefixes.get(&digest) {
            let selected_name = format!("{allocation_prefix}{}", content.selected_suffix);
            record_manifest_names(
                &mut prepared.manifest_names,
                &locator,
                &content,
                &selected_name,
            );
            if home_locators.contains(&locator) {
                prepared.xml_names.insert(locator, selected_name);
            }
            continue;
        }

        let allocation = prepared.payloads.len();
        let name = format!("{allocation}{}", content.selected_suffix);
        record_manifest_names(&mut prepared.manifest_names, &locator, &content, &name);
        digest_prefixes.insert(digest, allocation.to_string());
        if home_locators.contains(&locator) {
            prepared.xml_names.insert(locator, name.clone());
        }
        prepared.manifest.push((name, digest));
        prepared.payloads.push((allocation, content));
    }
    Ok(prepared)
}

fn record_manifest_names(
    names: &mut HashMap<String, String>,
    locator: &str,
    content: &EmbeddedContent,
    selected_name: &str,
) {
    let allocation_prefix = selected_name
        .strip_suffix(&content.selected_suffix)
        .unwrap_or(selected_name);
    for entry in &content.entries {
        let logical_name =
            logical_multipart_entry_name(locator, &content.selected_suffix, &entry.suffix);
        names.insert(logical_name, format!("{allocation_prefix}{}", entry.suffix));
    }
    names.insert(locator.to_owned(), selected_name.to_owned());
}

fn logical_multipart_entry_name(
    selected_locator: &str,
    selected_suffix: &str,
    entry_suffix: &str,
) -> String {
    let entry = entry_suffix.trim_start_matches('/');
    if let Some((prefix, selected_entry)) = selected_locator.rsplit_once("!/") {
        let selected = selected_suffix.trim_start_matches('/');
        let directory = selected_entry.strip_suffix(selected).unwrap_or("");
        return format!("{prefix}!/{directory}{entry}");
    }
    let selected = selected_suffix.trim_start_matches('/');
    selected_locator.strip_suffix(selected).map_or_else(
        || selected_locator.to_owned(),
        |prefix| format!("{prefix}{entry}"),
    )
}

fn file_options(compression: Sh3dCompression) -> Result<SimpleFileOptions, Sh3dError> {
    match compression {
        Sh3dCompression::Deflated(level) if level <= 9 => {
            // zip's flate2 backend rejects level 0 even though Java's Deflater
            // accepts it. Keep the required DEFLATED method and use its fastest
            // supported level for that Java setting.
            let backend_level = level.max(1);
            Ok(SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(Some(i64::from(backend_level))))
        }
        Sh3dCompression::Deflated(level) => Err(Sh3dError::InvalidCompressionLevel(level)),
        Sh3dCompression::Stored => {
            Ok(SimpleFileOptions::default().compression_method(CompressionMethod::Stored))
        }
    }
}

fn verify_prefix(path: &Path) -> Result<(), Sh3dError> {
    let mut prefix = [0_u8; 2];
    let mut file = File::open(path)?;
    if file.read_exact(&mut prefix).is_err() || prefix != *b"PK" {
        return Err(Sh3dError::InvalidSavedPrefix(path.to_owned()));
    }
    Ok(())
}

fn verify_archive(path: &Path) -> Result<(), Sh3dError> {
    verify_prefix(path)?;
    let mut archive = ZipArchive::new(File::open(path)?)?;
    archive.by_name("Home.xml")?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        std::io::copy(&mut entry, &mut std::io::sink())?;
    }
    Ok(())
}

pub(crate) fn referenced_content_locators(home: &Home) -> Vec<String> {
    let mut locators = Vec::new();
    push_properties(&mut locators, &home.environment);
    for camera in &home.environment.camera_path {
        push_properties(&mut locators, camera);
    }
    push_texture(&mut locators, home.environment.ground_texture.as_ref());
    push_texture(&mut locators, home.environment.sky_texture.as_ref());
    push_content(
        &mut locators,
        home.background_image.as_ref().map(|image| &image.image),
    );
    push_properties(&mut locators, &home.compass);
    push_properties(&mut locators, &home.observer_camera);
    push_properties(&mut locators, &home.top_camera);
    for camera in &home.stored_cameras {
        push_properties(&mut locators, camera);
    }
    for level in &home.levels {
        push_properties(&mut locators, level);
        push_content(
            &mut locators,
            level.background_image.as_ref().map(|image| &image.image),
        );
    }
    for piece in &home.furniture {
        push_piece(&mut locators, piece);
    }
    for wall in &home.walls {
        push_properties(&mut locators, wall);
        push_texture(&mut locators, wall.left_side_texture.as_ref());
        push_texture(&mut locators, wall.right_side_texture.as_ref());
        push_baseboard(&mut locators, wall.left_side_baseboard.as_ref());
        push_baseboard(&mut locators, wall.right_side_baseboard.as_ref());
    }
    for room in &home.rooms {
        push_properties(&mut locators, room);
        push_texture(&mut locators, room.floor_texture.as_ref());
        push_texture(&mut locators, room.ceiling_texture.as_ref());
    }
    for polyline in &home.polylines {
        push_properties(&mut locators, polyline);
    }
    for dimension_line in &home.dimension_lines {
        push_properties(&mut locators, dimension_line);
    }
    for label in &home.labels {
        push_properties(&mut locators, label);
    }
    locators
}

/// Restores archive-assigned content names when undo returns to the saved model.
/// Both homes must have the same ordered content slots. Only references change;
/// view state and non-undoable edits remain intact. No archive I/O is performed.
pub fn restore_saved_content_locators(home: &mut Home, saved: &Home) -> bool {
    let current = referenced_content_locators(home);
    let target = referenced_content_locators(saved);
    if current.len() != target.len() {
        return false;
    }
    let mut names = BTreeMap::new();
    for (old, new) in current.iter().zip(&target) {
        if names
            .insert(old.clone(), new.clone())
            .is_some_and(|previous| previous != *new)
        {
            return false;
        }
    }
    // Two phases also handle swaps of numeric archive entry names.
    let mut pending = Vec::new();
    for (index, (old, new)) in names
        .into_iter()
        .filter(|(old, new)| old != new)
        .enumerate()
    {
        let mut temporary = format!("sh3d:undo-content:{index}");
        while current.contains(&temporary) || target.contains(&temporary) {
            temporary.push('_');
        }
        replace_content_locator(home, &old, &ContentProperty(temporary.clone()));
        pending.push((temporary, ContentProperty(new)));
    }
    for (temporary, replacement) in pending {
        replace_content_locator(home, &temporary, &replacement);
    }
    true
}

/// Rebinds every occurrence of one content locator in a Home Model.
pub fn replace_content_locator(home: &mut Home, original: &str, replacement: &ContentProperty) {
    replace_properties(&mut home.environment, original, replacement);
    for camera in &mut home.environment.camera_path {
        replace_properties(camera, original, replacement);
    }
    replace_texture(
        home.environment.ground_texture.as_mut(),
        original,
        replacement,
    );
    replace_texture(home.environment.sky_texture.as_mut(), original, replacement);
    if let Some(image) = &mut home.background_image {
        replace_content(&mut image.image, original, replacement);
    }
    replace_properties(&mut home.compass, original, replacement);
    replace_properties(&mut home.observer_camera, original, replacement);
    replace_properties(&mut home.top_camera, original, replacement);
    for camera in &mut home.stored_cameras {
        replace_properties(camera, original, replacement);
    }
    for level in &mut home.levels {
        replace_properties(level, original, replacement);
        if let Some(image) = &mut level.background_image {
            replace_content(&mut image.image, original, replacement);
        }
    }
    for piece in &mut home.furniture {
        replace_piece(piece, original, replacement);
    }
    for wall in &mut home.walls {
        replace_properties(wall, original, replacement);
        replace_texture(wall.left_side_texture.as_mut(), original, replacement);
        replace_texture(wall.right_side_texture.as_mut(), original, replacement);
        replace_baseboard(wall.left_side_baseboard.as_mut(), original, replacement);
        replace_baseboard(wall.right_side_baseboard.as_mut(), original, replacement);
    }
    for room in &mut home.rooms {
        replace_properties(room, original, replacement);
        replace_texture(room.floor_texture.as_mut(), original, replacement);
        replace_texture(room.ceiling_texture.as_mut(), original, replacement);
    }
    for polyline in &mut home.polylines {
        replace_properties(polyline, original, replacement);
    }
    for dimension_line in &mut home.dimension_lines {
        replace_properties(dimension_line, original, replacement);
    }
    for label in &mut home.labels {
        replace_properties(label, original, replacement);
    }
}

fn replace_piece(piece: &mut HomePieceOfFurniture, original: &str, replacement: &ContentProperty) {
    if let Some(content) = &mut piece.model {
        replace_content(content, original, replacement);
    }
    if let Some(content) = &mut piece.icon {
        replace_content(content, original, replacement);
    }
    if let Some(content) = &mut piece.plan_icon {
        replace_content(content, original, replacement);
    }
    for child in &mut piece.children {
        replace_piece(child, original, replacement);
    }
    replace_properties(piece, original, replacement);
    replace_texture(piece.texture.as_mut(), original, replacement);
    for material in &mut piece.materials {
        replace_texture(material.texture.as_mut(), original, replacement);
    }
}

fn replace_baseboard(
    baseboard: Option<&mut Baseboard>,
    original: &str,
    replacement: &ContentProperty,
) {
    if let Some(baseboard) = baseboard {
        replace_texture(baseboard.texture.as_mut(), original, replacement);
    }
}

fn replace_texture(
    texture: Option<&mut HomeTexture>,
    original: &str,
    replacement: &ContentProperty,
) {
    if let Some(texture) = texture {
        replace_content(&mut texture.image, original, replacement);
    }
}

fn replace_properties(object: &mut impl HomeObject, original: &str, replacement: &ContentProperty) {
    for value in object.properties_mut().values_mut() {
        if let PropertyValue::Content(content) = value {
            replace_content(content, original, replacement);
        }
    }
}

fn replace_content(content: &mut ContentProperty, original: &str, replacement: &ContentProperty) {
    if content.0 == original {
        *content = replacement.clone();
    }
}

fn push_piece(locators: &mut Vec<String>, piece: &HomePieceOfFurniture) {
    push_content(locators, piece.model.as_ref());
    push_content(locators, piece.icon.as_ref());
    push_content(locators, piece.plan_icon.as_ref());
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &piece.children {
            push_piece(locators, child);
        }
    }
    push_properties(locators, piece);
    push_texture(locators, piece.texture.as_ref());
    for material in &piece.materials {
        push_material(locators, material);
    }
}

fn push_material(locators: &mut Vec<String>, material: &HomeMaterial) {
    push_texture(locators, material.texture.as_ref());
}

fn push_baseboard(locators: &mut Vec<String>, baseboard: Option<&Baseboard>) {
    if let Some(baseboard) = baseboard {
        push_texture(locators, baseboard.texture.as_ref());
    }
}

fn push_texture(locators: &mut Vec<String>, texture: Option<&HomeTexture>) {
    push_content(locators, texture.map(|texture| &texture.image));
}

fn push_properties(locators: &mut Vec<String>, object: &impl HomeObject) {
    for value in object.properties().values() {
        if let PropertyValue::Content(content) = value {
            push_content(locators, Some(content));
        }
    }
}

fn push_content(locators: &mut Vec<String>, content: Option<&ContentProperty>) {
    if let Some(content) = content {
        locators.push(content.0.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HomeSource, read_home};
    use glam::Vec2;
    use sh3d_content::{ContentDigestManifest, DigestValidationStatus};
    use sh3d_core::{
        BackgroundImage, Camera, CameraKind, CameraLens, DimensionLine, DoorOrWindowData,
        FurnitureKind, HomeMaterial, HomePieceOfFurniture, HomePrint, HomeTexture, Label, Level,
        LightData, LightSource, ObjectId, PaperOrientation, Polyline, PolylineArrowStyle,
        PolylineCapStyle, PolylineDashStyle, PolylineJoinStyle, PropertyValue, Room, Sash, Shelf,
        ShelfUnitData, TextAlignment, TextStyle, Transformation, Wall,
    };
    use std::io::{Cursor, Error, ErrorKind, Read, SeekFrom};
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_INDEX: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn saved_content_rebinding_handles_swapped_names_without_restoring_view_state() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 10.0, 10.0, 10.0);
        piece.model = Some(ContentProperty("0".into()));
        piece.icon = Some(ContentProperty("1".into()));
        home.furniture.push(piece);
        let mut saved = home.clone();
        saved.furniture[0].model = Some(ContentProperty("1".into()));
        saved.furniture[0].icon = Some(ContentProperty("0".into()));
        home.properties.insert("PlanScale".into(), "2.5".into());
        home.top_camera.x = 123.0;
        assert!(restore_saved_content_locators(&mut home, &saved));
        assert_eq!(home.furniture, saved.furniture);
        assert_eq!(home.properties["PlanScale"], "2.5");
        assert_eq!(home.top_camera.x, 123.0);
        saved.furniture[0].plan_icon = Some(ContentProperty("2".into()));
        let unchanged = home.clone();
        assert!(!restore_saved_content_locators(&mut home, &saved));
        assert_eq!(home.furniture, unchanged.furniture);
    }

    fn temporary_directory() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sh3d-archive-test-{}-{}",
            std::process::id(),
            TEMP_INDEX.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    struct InterruptedWriter {
        cursor: Cursor<Vec<u8>>,
        interrupt_next_seek: bool,
    }

    impl Write for InterruptedWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.cursor.write(buffer)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.cursor.flush()
        }
    }

    impl Seek for InterruptedWriter {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            if self.interrupt_next_seek {
                self.interrupt_next_seek = false;
                Err(Error::new(ErrorKind::Interrupted, "cancelled"))
            } else {
                self.cursor.seek(position)
            }
        }
    }

    #[test]
    fn recorder_error_mapping_matches_java_source() {
        assert!(matches!(
            write_sh3d(
                InterruptedWriter {
                    cursor: Cursor::new(Vec::new()),
                    interrupt_next_seek: true,
                },
                &Home::new(250.0),
                &Sh3dWriteOptions::default()
            ),
            Err(Sh3dError::Interrupted)
        ));
        assert_eq!(missing_space(50, 100, 20), Some(30));
        assert_eq!(missing_space(50, 100, 90), None);
        assert_eq!(missing_space(0, 100, 20), None);

        let source = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(
                "../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/HomeFileRecorder.java",
            ),
        )
        .unwrap();
        assert!(source.contains("catch (InterruptedIOException ex)"));
        assert!(source.contains("usableSpace < requiredSpace"));
        assert!(source.contains("requiredSpace - usableSpace"));
    }

    fn assert_java_opens(output: &Path, expected_summary: &str) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar =
            root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !sweet_home_jar.exists() {
            return;
        }
        let classes = output.parent().unwrap();
        let oracle = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenXmlOnlyHome.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&sweet_home_jar)
            .arg("-d")
            .arg(classes)
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", classes.display(), sweet_home_jar.display());
        let opened = Command::new(java)
            .arg("-cp")
            .arg(class_path)
            .arg("OpenXmlOnlyHome")
            .arg(output)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java failed to open Rust archive: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            expected_summary
        );
    }

    fn assert_java_opens_dual_entry(
        output: &Path,
        expected_summary: &str,
        validate_full_graph: bool,
    ) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar =
            root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !sweet_home_jar.exists() {
            return;
        }
        let classes = output.parent().unwrap();
        let oracle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenDualEntryHome.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&sweet_home_jar)
            .arg("-d")
            .arg(classes)
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", classes.display(), sweet_home_jar.display());
        let mut command = Command::new(java);
        command
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.io.tests.OpenDualEntryHome")
            .arg(output);
        if validate_full_graph {
            command.arg("full");
        }
        let opened = command.output().unwrap();
        assert!(
            opened.status.success(),
            "Java failed to open Rust binary Home entry: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            expected_summary
        );
    }

    fn assert_java_binary_recorder_opens(output: &Path, expected_summary: &str) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar =
            root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !sweet_home_jar.exists() {
            return;
        }
        let classes = output.parent().unwrap();
        let oracle =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenArchiveBinaryRecorder.java");
        let compile = Command::new(javac)
            .arg("-cp")
            .arg(&sweet_home_jar)
            .arg("-d")
            .arg(classes)
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", classes.display(), sweet_home_jar.display());
        let opened = Command::new(java)
            .arg("-Djava.awt.headless=true")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.io.tests.OpenArchiveBinaryRecorder")
            .arg(output)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "Java binary recorder failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&opened.stdout).trim(),
            expected_summary
        );
    }

    fn assert_java_model_oracle(output: &Path, expected_fragments: &[&str]) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar =
            root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !sweet_home_jar.exists() {
            return;
        }
        let classes = output.parent().unwrap();
        let oracle = root.join("rust/oracle/java/src/sh3d/oracle/HomeOracle.java");
        let compile = Command::new(javac)
            .arg("-encoding")
            .arg("UTF-8")
            .arg("-source")
            .arg("8")
            .arg("-target")
            .arg("8")
            .arg("-cp")
            .arg(&sweet_home_jar)
            .arg("-d")
            .arg(classes)
            .arg(oracle)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "HomeOracle javac failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let class_path = format!("{};{}", classes.display(), sweet_home_jar.display());
        let opened = Command::new(java)
            .arg("-Djava.awt.headless=true")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.oracle.HomeOracle")
            .arg("file")
            .arg(output)
            .output()
            .unwrap();
        assert!(
            opened.status.success(),
            "HomeOracle failed: {}",
            String::from_utf8_lossy(&opened.stderr)
        );
        let json = String::from_utf8(opened.stdout).unwrap();
        for fragment in expected_fragments {
            assert!(
                json.contains(fragment),
                "HomeOracle output missed {fragment:?}: {json}"
            );
        }
    }

    fn sample_texture(locator: &str) -> HomeTexture {
        HomeTexture {
            catalog_id: Some("texture-catalog".to_owned()),
            name: "Oak".to_owned(),
            creator: Some("Rust".to_owned()),
            image: ContentProperty(locator.to_owned()),
            width: 20.0,
            height: 10.0,
            x_offset: 0.1,
            y_offset: 0.2,
            angle: 0.3,
            scale: 1.25,
            fitting_area: true,
            left_to_right_oriented: false,
        }
    }

    fn nontrivial_home() -> Home {
        let mut home = Home::new(275.0);
        home.name = Some("Rust dual entry".to_owned());
        let lower = Level {
            id: "level-lower".into(),
            properties: BTreeMap::from([(
                "note".to_owned(),
                PropertyValue::String("lower".to_owned()),
            )]),
            name: "Lower".to_owned(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 260.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        let upper = Level {
            id: "level-upper".into(),
            properties: BTreeMap::new(),
            name: "Upper".to_owned(),
            elevation: 260.0,
            floor_thickness: 10.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        home.levels = vec![lower, upper];
        home.selected_level_id = Some("level-upper".into());
        home.active_camera = CameraKind::Observer;
        home.stored_cameras = vec![Camera {
            id: "camera-stored".into(),
            properties: BTreeMap::new(),
            kind: CameraKind::Top,
            x: 10.0,
            y: 20.0,
            z: 30.0,
            yaw: 0.4,
            pitch: 0.5,
            field_of_view: 0.6,
            name: Some("Stored".to_owned()),
            time: 1234,
            lens: CameraLens::Fisheye,
            renderer: Some("Yafaray".to_owned()),
            fixed_size: false,
        }];
        home.environment.camera_path = vec![Camera {
            id: "camera-path".into(),
            properties: BTreeMap::new(),
            kind: CameraKind::Observer,
            x: 11.0,
            y: 22.0,
            z: 33.0,
            yaw: 0.7,
            pitch: 0.8,
            field_of_view: 0.9,
            name: Some("Path".to_owned()),
            time: 5678,
            lens: CameraLens::Spherical,
            renderer: None,
            fixed_size: true,
        }];
        home.environment.ground_texture = Some(sample_texture("asset"));
        home.environment.properties.insert(
            "asset".to_owned(),
            PropertyValue::Content(ContentProperty("asset".to_owned())),
        );
        home.compass.time_zone = Some("Europe/Paris".to_owned());
        home.background_image = Some(BackgroundImage {
            image: ContentProperty("asset".to_owned()),
            scale_distance: 100.0,
            scale_distance_x_start: 1.0,
            scale_distance_y_start: 2.0,
            scale_distance_x_end: 101.0,
            scale_distance_y_end: 2.0,
            x_origin: 3.0,
            y_origin: 4.0,
            visible: true,
        });
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::Landscape,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 10.0,
            paper_left_margin: 11.0,
            paper_bottom_margin: 12.0,
            paper_right_margin: 13.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: Some(vec!["level-upper".into()]),
            view_3d_printed: true,
            plan_scale: Some(0.02),
            header_format: Some("Header".to_owned()),
            footer_format: Some("Footer".to_owned()),
        });

        let mut door = HomePieceOfFurniture::new("door", "Door", 90.0, 12.0, 210.0);
        door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            sashes: vec![Sash {
                x_axis: 0.1,
                y_axis: 0.2,
                width: 0.5,
                start_angle: 0.0,
                end_angle: 1.57,
            }],
            ..DoorOrWindowData::default()
        });
        door.door_or_window = true;
        door.horizontally_rotatable = false;
        door.level_id = Some("level-lower".into());

        let mut light = HomePieceOfFurniture::new("light", "Light", 30.0, 30.0, 20.0);
        light.kind = FurnitureKind::Light(LightData {
            power: 0.8,
            light_sources: vec![LightSource {
                x: 0.5,
                y: 0.5,
                z: 1.0,
                color: 0xFFEECC,
                diameter: Some(0.25),
            }],
            light_source_material_names: vec!["bulb".to_owned()],
        });

        let mut shelf = HomePieceOfFurniture::new("shelf", "Shelf", 100.0, 40.0, 180.0);
        shelf.kind = FurnitureKind::ShelfUnit(ShelfUnitData {
            shelves: vec![
                Shelf {
                    elevation: Some(0.5),
                    x_lower: None,
                    y_lower: None,
                    z_lower: None,
                    x_upper: None,
                    y_upper: None,
                    z_upper: None,
                },
                Shelf {
                    elevation: None,
                    x_lower: Some(0.1),
                    y_lower: Some(0.2),
                    z_lower: Some(0.3),
                    x_upper: Some(0.9),
                    y_upper: Some(0.8),
                    z_upper: Some(0.7),
                },
            ],
        });

        let mut priced = HomePieceOfFurniture::new("priced", "Priced", 80.0, 60.0, 70.0);
        priced.level_id = Some("level-lower".into());
        priced.model = Some(ContentProperty("asset".to_owned()));
        priced.icon = Some(ContentProperty("asset".to_owned()));
        priced.price = Some("123.450".to_owned());
        priced.value_added_tax_percentage = Some("20.0".to_owned());
        priced.currency = Some("EUR".to_owned());
        priced.materials = vec![HomeMaterial {
            name: "Body".to_owned(),
            key: Some("body".to_owned()),
            color: Some(0xFF112233),
            texture: Some(sample_texture("asset")),
            shininess: Some(0.4),
        }];
        priced.transformations = vec![Transformation {
            name: "move".to_owned(),
            matrix: [1.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0],
        }];
        priced.properties.insert(
            "asset".to_owned(),
            PropertyValue::Content(ContentProperty("asset".to_owned())),
        );

        let mut group = HomePieceOfFurniture::new("group", "Group", 300.0, 100.0, 220.0);
        group.kind = FurnitureKind::Group;
        group.children = vec![door, light, shelf, priced];
        home.furniture = vec![
            group,
            HomePieceOfFurniture::new("chair", "Chair", 50.0, 50.0, 90.0),
        ];

        home.walls = vec![
            Wall {
                id: "wall-1".into(),
                properties: BTreeMap::new(),
                x_start: 0.0,
                y_start: 0.0,
                x_end: 300.0,
                y_end: 0.0,
                thickness: 10.0,
                height: Some(275.0),
                height_at_end: None,
                arc_extent: None,
                level_id: Some("level-lower".into()),
                wall_at_start_id: None,
                wall_at_end_id: Some("wall-2".into()),
                left_side_color: Some(0xFF778899),
                left_side_texture: Some(sample_texture("asset")),
                left_side_shininess: 0.2,
                left_side_baseboard: Some(Baseboard {
                    thickness: 1.0,
                    height: 8.0,
                    color: Some(0xFF334455),
                    texture: Some(sample_texture("asset")),
                }),
                right_side_color: None,
                right_side_texture: None,
                right_side_shininess: 0.1,
                right_side_baseboard: None,
                symmetric: true,
                pattern: Some("hatchUp".to_owned()),
                top_color: Some(0xFF000000),
            },
            Wall {
                id: "wall-2".into(),
                properties: BTreeMap::new(),
                x_start: 300.0,
                y_start: 0.0,
                x_end: 300.0,
                y_end: 300.0,
                thickness: 10.0,
                height: Some(275.0),
                height_at_end: Some(250.0),
                arc_extent: Some(0.2),
                level_id: Some("level-lower".into()),
                wall_at_start_id: Some("wall-1".into()),
                wall_at_end_id: None,
                left_side_color: None,
                left_side_texture: None,
                left_side_shininess: 0.0,
                left_side_baseboard: None,
                right_side_color: None,
                right_side_texture: None,
                right_side_shininess: 0.0,
                right_side_baseboard: None,
                symmetric: true,
                pattern: None,
                top_color: None,
            },
        ];

        let style = TextStyle {
            font_name: Some("Arial".to_owned()),
            font_size: 14.0,
            bold: true,
            italic: false,
            alignment: TextAlignment::Right,
        };
        home.rooms = vec![Room {
            id: "room".into(),
            properties: BTreeMap::new(),
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(300.0, 0.0),
                Vec2::new(300.0, 300.0),
                Vec2::new(0.0, 300.0),
            ],
            name: Some("Room".to_owned()),
            name_x_offset: 1.0,
            name_y_offset: 2.0,
            name_style: Some(style.clone()),
            name_angle: 0.1,
            area_visible: true,
            area_x_offset: 3.0,
            area_y_offset: 4.0,
            area_style: Some(style.clone()),
            area_angle: 0.2,
            floor_visible: true,
            floor_color: Some(0xFFABCDEF),
            floor_texture: Some(sample_texture("asset")),
            floor_shininess: 0.3,
            ceiling_visible: true,
            ceiling_color: Some(0xFF123456),
            ceiling_texture: Some(sample_texture("asset")),
            ceiling_shininess: 0.4,
            ceiling_flat: true,
            level_id: Some("level-lower".into()),
        }];
        home.polylines = vec![Polyline {
            id: "polyline".into(),
            properties: BTreeMap::new(),
            points: vec![Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)],
            thickness: 2.0,
            cap_style: PolylineCapStyle::Round,
            join_style: PolylineJoinStyle::Curved,
            dash_style: PolylineDashStyle::Customized,
            dash_pattern: Some(vec![1.0, 2.0]),
            dash_offset: 0.5,
            start_arrow_style: PolylineArrowStyle::Delta,
            end_arrow_style: PolylineArrowStyle::Disc,
            closed_path: false,
            color: 0xFF112233,
            elevation: Some(5.0),
            level_id: Some("level-lower".into()),
        }];
        home.dimension_lines = vec![DimensionLine {
            id: "dimension".into(),
            properties: BTreeMap::new(),
            x_start: 0.0,
            y_start: 0.0,
            elevation_start: 1.0,
            x_end: 100.0,
            y_end: 100.0,
            elevation_end: 2.0,
            offset: 10.0,
            end_mark_size: 5.0,
            pitch: 0.3,
            length_style: Some(style.clone()),
            color: Some(0xFF556677),
            visible_in_3d: true,
            level_id: Some("level-lower".into()),
        }];
        home.labels = vec![Label {
            id: "label".into(),
            properties: BTreeMap::new(),
            text: "Label".to_owned(),
            x: 10.0,
            y: 20.0,
            style: Some(style),
            color: Some(0xFF102030),
            outline_color: Some(0xFF405060),
            angle: 0.4,
            pitch: Some(0.5),
            elevation: 6.0,
            level_id: Some("level-lower".into()),
        }];
        home.properties
            .insert("project".to_owned(), "dual".to_owned());
        home
    }

    #[test]
    fn xml_only_archive_has_java_entry_order_and_reads_back() {
        let home = Home::new(250.0);
        let options = Sh3dWriteOptions::default();
        let cursor = write_sh3d_xml_only(Cursor::new(Vec::new()), &home, &options).unwrap();
        let bytes = cursor.into_inner();

        let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(archive.len(), 1);
        {
            let first = archive.by_index(0).unwrap();
            assert_eq!(first.name(), "Home.xml");
            assert_eq!(first.compression(), CompressionMethod::Deflated);
        }
        assert!(archive.by_name("Home").is_err());
        drop(archive);

        let result = read_home(Cursor::new(bytes)).unwrap();
        assert_eq!(result.source, HomeSource::Sh3dArchiveXml);
        assert_eq!(result.home.wall_height, 250.0);
    }

    #[test]
    fn content_is_numbered_deduplicated_and_manifest_validates() {
        let directory = temporary_directory();
        let first = directory.join("first.bin");
        let duplicate = directory.join("duplicate.bin");
        fs::write(&first, b"same bytes").unwrap();
        fs::write(&duplicate, b"same bytes").unwrap();

        let mut home = Home::new(250.0);
        home.background_image = Some(BackgroundImage {
            image: ContentProperty("first".to_owned()),
            scale_distance: 10.0,
            scale_distance_x_start: 0.0,
            scale_distance_y_start: 0.0,
            scale_distance_x_end: 10.0,
            scale_distance_y_end: 0.0,
            x_origin: 0.0,
            y_origin: 0.0,
            visible: true,
        });
        let mut level = Level {
            id: ObjectId::from("level"),
            properties: BTreeMap::new(),
            name: "Level".to_owned(),
            elevation: 0.0,
            floor_thickness: 10.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        level.background_image = home.background_image.clone();
        level.background_image.as_mut().unwrap().image = ContentProperty("duplicate".to_owned());
        home.levels.push(level);

        let sources = BTreeMap::from([
            ("first".to_owned(), ContentRef::file(&first)),
            ("duplicate".to_owned(), ContentRef::file(&duplicate)),
        ]);
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Deflated(6),
            content: Sh3dContentMode::IncludeAllContent(sources),
        };
        let path = directory.join("saved.sh3d");
        save_sh3d(&path, &home, &options).unwrap();

        let mut archive = ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let names = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Home", "Home.xml", "ContentDigests", "0"]);
        let mut xml = String::new();
        archive
            .by_name("Home.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert_eq!(xml.matches("image='0'").count(), 2);
        drop(archive);

        let manifest = ContentDigestManifest::from_archive(&path).unwrap().unwrap();
        assert_eq!(manifest.entries.len(), 1);
        assert!(manifest.validate_archive(&path).is_valid());
        let read_back = read_home(File::open(&path).unwrap()).unwrap();
        assert_eq!(read_back.home.background_image.unwrap().image.0, "0");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failed_atomic_save_does_not_replace_existing_destination() {
        let directory = temporary_directory();
        let destination = directory.join("existing.sh3d");
        fs::write(&destination, b"original bytes").unwrap();
        let mut home = Home::new(250.0);
        home.background_image = Some(BackgroundImage {
            image: ContentProperty("missing".to_owned()),
            scale_distance: 10.0,
            scale_distance_x_start: 0.0,
            scale_distance_y_start: 0.0,
            scale_distance_x_end: 10.0,
            scale_distance_y_end: 0.0,
            x_origin: 0.0,
            y_origin: 0.0,
            visible: true,
        });
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Deflated(6),
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::new()),
        };
        assert!(matches!(
            save_sh3d(&destination, &home, &options),
            Err(Sh3dError::MissingContentSource(locator)) if locator == "missing"
        ));
        assert_eq!(fs::read(&destination).unwrap(), b"original bytes");

        save_sh3d(
            &destination,
            &Home::new(275.0),
            &Sh3dWriteOptions::default(),
        )
        .unwrap();
        let replaced = read_home(File::open(&destination).unwrap()).unwrap();
        assert_eq!(replaced.home.wall_height, 275.0);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn temporary_content_mode_leaves_unselected_locators_external() {
        let mut home = Home::new(250.0);
        home.background_image = Some(BackgroundImage {
            image: ContentProperty("external-image".to_owned()),
            scale_distance: 10.0,
            scale_distance_x_start: 0.0,
            scale_distance_y_start: 0.0,
            scale_distance_x_end: 10.0,
            scale_distance_y_end: 0.0,
            x_origin: 0.0,
            y_origin: 0.0,
            visible: true,
        });
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Stored,
            content: Sh3dContentMode::IncludeTemporaryContent(BTreeMap::new()),
        };
        let cursor = write_sh3d_xml_only(Cursor::new(Vec::new()), &home, &options).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(cursor.into_inner())).unwrap();
        assert_eq!(archive.len(), 1);
        let mut xml = String::new();
        let mut entry = archive.by_name("Home.xml").unwrap();
        assert_eq!(entry.compression(), CompressionMethod::Stored);
        entry.read_to_string(&mut xml).unwrap();
        assert!(xml.contains("image='external-image'"));
    }

    #[test]
    fn shared_archive_model_siblings_all_remap_on_save_and_reopen() {
        let directory = temporary_directory();
        let source = directory.join("source.sh3d");
        let mut archive = ZipWriter::new(File::create(&source).unwrap());
        for entry in ["models/door.obj", "models/window.obj", "models/box/box.obj"] {
            archive
                .start_file(entry, SimpleFileOptions::default())
                .unwrap();
            archive
                .write_all(format!("# {entry}\nv 0 0 0\n").as_bytes())
                .unwrap();
        }
        archive.finish().unwrap();
        let mut home = Home::new(250.0);
        for (index, entry) in ["models/door.obj", "models/window.obj", "models/box/box.obj"]
            .into_iter()
            .enumerate()
        {
            let mut piece =
                HomePieceOfFurniture::new(format!("piece-{index}"), "Piece", 90.0, 12.0, 210.0);
            piece.model = Some(ContentProperty(entry.to_owned()));
            home.furniture.push(piece);
        }
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Stored,
            content: Sh3dContentMode::IncludeAllContent(
                content_sources_from_archive(&home, &source).unwrap(),
            ),
        };
        let output = directory.join("saved.sh3d");
        save_sh3d(&output, &home, &options).unwrap();
        let reopened = read_home(File::open(&output).unwrap()).unwrap();
        assert_eq!(reopened.home.furniture.len(), 3);
        let mut archive = ZipArchive::new(File::open(&output).unwrap()).unwrap();
        for piece in &reopened.home.furniture {
            let name = &piece.model.as_ref().unwrap().0;
            assert!(name.starts_with("0/"), "unmapped sibling: {name}");
            assert!(archive.by_name(name).is_ok());
        }
        drop(archive);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn multipart_home_content_keeps_siblings_and_hash() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let source = root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/holes.sh3d",
        );
        let mut home = Home::new(250.0);
        home.background_image = Some(BackgroundImage {
            image: ContentProperty("model".to_owned()),
            scale_distance: 10.0,
            scale_distance_x_start: 0.0,
            scale_distance_y_start: 0.0,
            scale_distance_x_end: 10.0,
            scale_distance_y_end: 0.0,
            x_origin: 0.0,
            y_origin: 0.0,
            visible: true,
        });
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Deflated(0),
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::from([(
                "model".to_owned(),
                ContentRef::home_entry(&source, "1/box_invisible.obj"),
            )])),
        };
        let cursor = write_sh3d(Cursor::new(Vec::new()), &home, &options).unwrap();
        let bytes = cursor.into_inner();
        let directory = temporary_directory();
        let output = directory.join("multipart.sh3d");
        fs::write(&output, bytes).unwrap();

        let mut archive = ZipArchive::new(File::open(&output).unwrap()).unwrap();
        let names = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_owned())
            .collect::<Vec<_>>();
        assert!(names.contains(&"0/box_invisible.obj".to_owned()));
        assert!(names.contains(&"0/box_invisible.mtl".to_owned()));
        drop(archive);
        let manifest = ContentDigestManifest::from_archive(&output)
            .unwrap()
            .unwrap();
        assert_eq!(manifest.entries[0].name, "0/box_invisible.obj");
        let validation = manifest.validate_archive(&output);
        assert!(validation.is_valid(), "{validation:?}");
        assert!(matches!(
            validation.entries[0].status,
            DigestValidationStatus::Valid
        ));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn java_opens_rust_xml_only_archive_when_xml_handler_is_enabled() {
        let directory = temporary_directory();
        let output = directory.join("java-open.sh3d");
        save_sh3d_xml_only(&output, &Home::new(250.0), &Sh3dWriteOptions::default()).unwrap();
        assert_java_opens(&output, "7400:0:0");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn dual_entry_archive_roundtrips_full_current_graph_and_java_opens_binary() {
        let directory = temporary_directory();
        let content = directory.join("asset.bin");
        fs::write(&content, b"shared archive content").unwrap();
        let home = nontrivial_home();
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Deflated(1),
            content: Sh3dContentMode::IncludeAllContent(BTreeMap::from([(
                "asset".to_owned(),
                ContentRef::file(&content),
            )])),
        };
        let output = directory.join("dual-entry.sh3d");
        save_sh3d(&output, &home, &options).unwrap();

        let mut archive = ZipArchive::new(File::open(&output).unwrap()).unwrap();
        let names = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Home", "Home.xml", "ContentDigests", "0"]);
        let mut first_binary = Vec::new();
        archive
            .by_name("Home")
            .unwrap()
            .read_to_end(&mut first_binary)
            .unwrap();
        drop(archive);

        let cursor = write_sh3d(Cursor::new(Vec::new()), &home, &options).unwrap();
        let mut second_archive = ZipArchive::new(Cursor::new(cursor.into_inner())).unwrap();
        let mut second_binary = Vec::new();
        second_archive
            .by_name("Home")
            .unwrap()
            .read_to_end(&mut second_binary)
            .unwrap();
        assert_eq!(first_binary, second_binary);

        let read_back = read_home(File::open(&output).unwrap()).unwrap();
        let mut expected = home.clone();
        replace_content_locator(&mut expected, "asset", &ContentProperty("0".to_owned()));
        assert_eq!(read_back.home, expected);
        let manifest = ContentDigestManifest::from_archive(&output)
            .unwrap()
            .unwrap();
        assert_eq!(manifest.entries.len(), 1);
        assert!(manifest.validate_archive(&output).is_valid());
        assert_java_opens_dual_entry(&output, "7400:2:2:4:2:1:1:1:0", true);
        assert_java_binary_recorder_opens(&output, "7400:2:2");
        assert_java_model_oracle(
            &output,
            &[
                "\"version\":7400",
                "\"name\":\"Rust dual entry\"",
                "\"selectedLevelId\":\"level-upper\"",
                "\"activeCameraId\":\"observerCamera-homeObserverCamera\"",
                "\"furnitureTopLevel\":2",
                "\"furnitureRecursive\":6",
                "\"walls\":2",
                "\"rooms\":1",
                "\"polylines\":1",
                "\"dimensionLines\":1",
                "\"labels\":1",
                "\"parentGroupId\":\"group\"",
                "\"wallAtEndId\":\"wall-2\"",
            ],
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn real_fixture_is_repacked_only_to_a_temporary_output() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.exists() {
            return;
        }
        let original_hash = Sha1Digest::of_reader(File::open(source).unwrap()).unwrap();
        let original_length = source.metadata().unwrap().len();
        let first = read_home(File::open(source).unwrap()).unwrap();
        let sources = content_sources_from_archive(&first.home, source).unwrap();
        let options = Sh3dWriteOptions {
            compression: Sh3dCompression::Deflated(1),
            content: Sh3dContentMode::IncludeAllContent(sources),
        };
        let directory = temporary_directory();
        let output = directory.join("real-repacked.sh3d");
        save_sh3d(&output, &first.home, &options).unwrap();

        assert_eq!(source.metadata().unwrap().len(), original_length);
        assert_eq!(
            Sha1Digest::of_reader(File::open(source).unwrap()).unwrap(),
            original_hash
        );
        let manifest = ContentDigestManifest::from_archive(&output)
            .unwrap()
            .unwrap();
        let source_manifest = ContentDigestManifest::from_archive(source)
            .unwrap()
            .unwrap();
        assert_eq!(manifest.entries.len(), source_manifest.entries.len());
        assert!(manifest.validate_archive(&output).is_valid());
        let second = read_home(File::open(&output).unwrap()).unwrap();
        assert_eq!(second.home.furniture.len(), first.home.furniture.len());
        assert_eq!(second.home.walls.len(), first.home.walls.len());
        assert_eq!(second.home.rooms.len(), first.home.rooms.len());
        assert_eq!(
            second.home.environment.camera_path.len(),
            first.home.environment.camera_path.len()
        );

        let mut archive = ZipArchive::new(File::open(&output).unwrap()).unwrap();
        assert_eq!(archive.by_index(0).unwrap().name(), "Home");
        assert_eq!(archive.by_index(1).unwrap().name(), "Home.xml");
        assert_eq!(archive.by_index(2).unwrap().name(), "ContentDigests");
        drop(archive);
        let expected = format!(
            "{}:{}:{}",
            first.home.version,
            first.home.walls.len(),
            first.home.furniture.len()
        );
        assert_java_opens(&output, &expected);
        assert_java_opens_dual_entry(&output, &expected, false);
        assert_java_binary_recorder_opens(&output, &expected);
        fs::remove_dir_all(directory).unwrap();
    }
}
