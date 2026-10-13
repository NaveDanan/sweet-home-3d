//! Explicit, browser-assisted import of downloaded neutral furniture assets.

use crate::import_wizard::{
    FurnitureImportController, FurnitureImportTarget, TextureImportController,
    TexturePrepareOutcome,
};
use image::GenericImageView;
use sh3d_io::AssetProvenance;
use sh3d_workshop::{
    BundleOptions, DecodedGltf, GltfLimits, GltfTextureBinding, GltfTextureRole,
    decode_gltf_with_external_files, write_bundle,
};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Fab's GLB and GLTF checkboxes also include its converted downloads.
/// Verified against the public search UI; keep authentication in the browser.
pub const DEFAULT_FAB_URL: &str = "https://www.fab.com/search?q=furniture&listing_types=3d-model&asset_formats=glb&asset_formats=converted-files&asset_formats=gltf";
pub const FAB_DOWNLOAD_GUIDANCE: &str = "Download the GLB or GLTF version from Fab, then choose Workshop > Import downloaded asset. You can select the ZIP directly. Unreal Engine packages cannot be imported.";
const MAX_PROVENANCE_SIDECAR_BYTES: u64 = 256 * 1024;
/// Entry and byte ceilings applied while unpacking a downloaded archive, which
/// arrives from a marketplace rather than from anything this app produced.
const MAX_ARCHIVE_ENTRIES: usize = 8_192;
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ARCHIVE_PATH_BYTES: usize = 512;

/// Model containers the workflow knows how to decode.
const MODEL_EXTENSIONS: &[&str] = &["glb", "gltf"];
/// Buffer files a `.gltf` document splits its geometry into.
const BUFFER_EXTENSIONS: &[&str] = &["bin"];
/// Image formats both the decoder and the texture catalog can read.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "webp"];

/// Filename fragments that mark an image as a technical map rather than a
/// surface a user would pick, used only to order and default the choices.
const TECHNICAL_MAP_MARKERS: &[&str] = &[
    "normal",
    "roughness",
    "metallic",
    "metalness",
    "occlusion",
    "ambientocclusion",
    "_ao",
    "-ao",
    "orm",
    "height",
    "displacement",
    "bump",
    "specular",
    "opacity",
    "emissive",
    "emission",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FurniturePickerRequest {
    pub title: &'static str,
    pub extensions: &'static [&'static str],
}

impl Default for FurniturePickerRequest {
    fn default() -> Self {
        Self {
            title: "Import downloaded asset",
            extensions: &["glb", "gltf", "zip"],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FabFurnitureImportWorkflow {
    fab_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogTextureCandidate {
    pub name: String,
    pub pixel_size: (u32, u32),
    pub content_digest: [u8; 32],
    pub provenance: Option<AssetProvenance>,
    /// Where the image came from, which decides whether it is offered ticked.
    pub origin: TextureCandidateOrigin,
    /// Whether the import will add this image to the Textures Catalog. The
    /// user owns this from the wizard; only the default depends on the origin.
    pub selected: bool,
    bytes: Vec<u8>,
}

/// How a candidate surface image reached the import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureCandidateOrigin {
    /// The model binds it as a base colour, so it is the piece's own surface.
    ModelBaseColor,
    /// It sat beside the model in the archive without being referenced, so it
    /// is offered but never added unless the user asks for it.
    ArchiveImage,
}

impl TextureCandidateOrigin {
    /// Whether a candidate of this origin starts out ticked.
    #[must_use]
    const fn selected_by_default(self) -> bool {
        matches!(self, Self::ModelBaseColor)
    }
}

impl CatalogTextureCandidate {
    /// The encoded image, for rendering a thumbnail in the wizard.
    #[must_use]
    pub fn image_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_import_controller(
        self,
        category: impl Into<String>,
        metric: bool,
    ) -> Result<TextureImportController, FabImportError> {
        let suffix = format!(
            ".{}",
            sh3d_workshop::WorkshopTexture::detected_extension(&self.bytes)
        );
        let mut temporary = tempfile::Builder::new()
            .prefix("sh3d-catalog-surface-")
            .suffix(&suffix)
            .tempfile()?;
        temporary.write_all(&self.bytes)?;
        temporary.flush()?;
        let mut controller = TextureImportController::new(category);
        match controller.choose_image(temporary.path(), metric)? {
            TexturePrepareOutcome::Prepared => {}
            TexturePrepareOutcome::NeedsChoice(_) => {
                controller.resolve_large_image(
                    crate::import_wizard::LargeTextureChoice::KeepUnchanged,
                    metric,
                )?;
            }
            TexturePrepareOutcome::Cancelled => unreachable!("the workflow never cancels here"),
        }
        controller.name = self.name;
        Ok(controller)
    }
}

#[derive(Debug)]
pub struct PreparedFabFurniture {
    pub furniture: FurnitureImportController,
    pub catalog_textures: Vec<CatalogTextureCandidate>,
    pub pbr_texture_bindings: Vec<GltfTextureBinding>,
    pub visual_asset_content_digest: [u8; 32],
    pub provenance: AssetProvenance,
    /// Source objects offered as individual entries in a furniture library.
    pub library_parts: Vec<PreparedFabFurniture>,
}

impl PreparedFabFurniture {
    /// Entries offered for library conversion, including a single model.
    pub fn library_entries(&self) -> &[Self] {
        if self.library_parts.is_empty() {
            std::slice::from_ref(self)
        } else {
            &self.library_parts
        }
    }

    pub fn library_entries_mut(&mut self) -> &mut [Self] {
        if self.library_parts.is_empty() {
            std::slice::from_mut(self)
        } else {
            &mut self.library_parts
        }
    }
}

impl Default for FabFurnitureImportWorkflow {
    fn default() -> Self {
        Self::new(DEFAULT_FAB_URL)
    }
}

impl FabFurnitureImportWorkflow {
    #[must_use]
    pub fn new(fab_url: impl Into<String>) -> Self {
        Self {
            fab_url: fab_url.into(),
        }
    }

    pub fn open_fab<E>(&self, open_browser: impl FnOnce(&str) -> Result<(), E>) -> Result<(), E> {
        open_browser(&self.fab_url)
    }

    pub fn choose_furniture(
        &self,
        choose_file: impl FnOnce(FurniturePickerRequest) -> Option<PathBuf>,
        target: FurnitureImportTarget,
        user_category: impl Into<String>,
    ) -> Result<Option<FurnitureImportController>, FabImportError> {
        let Some(path) = choose_file(FurniturePickerRequest::default()) else {
            return Ok(None);
        };
        self.prepare_selected_furniture(path, target, user_category)
            .map(Some)
    }

    pub fn prepare_selected_furniture(
        &self,
        path: impl AsRef<Path>,
        target: FurnitureImportTarget,
        user_category: impl Into<String>,
    ) -> Result<FurnitureImportController, FabImportError> {
        Ok(self
            .prepare_selected_asset(path, target, user_category)?
            .furniture)
    }

    pub fn prepare_selected_asset(
        &self,
        path: impl AsRef<Path>,
        target: FurnitureImportTarget,
        user_category: impl Into<String>,
    ) -> Result<PreparedFabFurniture, FabImportError> {
        self.prepare_selected_asset_inner(path.as_ref(), target, user_category.into(), None)
    }

    pub fn prepare_selected_asset_with_provenance(
        &self,
        path: impl AsRef<Path>,
        target: FurnitureImportTarget,
        user_category: impl Into<String>,
        provenance: AssetProvenance,
    ) -> Result<PreparedFabFurniture, FabImportError> {
        self.prepare_selected_asset_inner(
            path.as_ref(),
            target,
            user_category.into(),
            Some(provenance),
        )
    }

    fn prepare_selected_asset_inner(
        &self,
        path: &Path,
        target: FurnitureImportTarget,
        user_category: String,
        user_provenance: Option<AssetProvenance>,
    ) -> Result<PreparedFabFurniture, FabImportError> {
        let extension = file_extension(path);
        if !MODEL_EXTENSIONS.contains(&extension.as_str()) {
            return Err(FabImportError::UnsupportedType(path.to_owned()));
        }

        let limits = GltfLimits::default();
        let source_bytes = read_bounded_model_file(path, limits.max_input_bytes)?;
        let provenance = merge_provenance(read_asset_provenance_sidecar(path)?, user_provenance);
        let root = path.canonicalize()?.parent().unwrap().to_owned();
        let decoded = decode_downloaded_model(&source_bytes, &|relative| {
            // The decoder rejects URI traversal. Canonicalization also prevents
            // a sibling symlink or Windows junction from escaping the selection.
            let sibling = root.join(relative).canonicalize().ok()?;
            if !sibling.starts_with(&root) {
                return None;
            }
            let extension = file_extension(&sibling);
            let maximum = if BUFFER_EXTENSIONS.contains(&extension.as_str()) {
                limits.max_input_bytes
            } else if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
                limits.asset.max_texture_bytes
            } else {
                return None;
            };
            read_bounded_model_file(&sibling, maximum).ok()
        })?;
        let display_name = presentation_name(path);
        prepare_decoded(
            decoded,
            display_name,
            provenance,
            target,
            user_category,
            Vec::new(),
        )
    }

    /// Unpacks a downloaded `.zip` so the models inside it can be listed and
    /// then imported.
    ///
    /// Marketplace downloads arrive zipped, carrying the model beside the
    /// `.bin` buffer and texture folder it references, so the archive has to be
    /// unpacked before any of it can be decoded.
    pub fn open_downloaded_archive(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<DownloadedArchive, FabImportError> {
        self.open_downloaded_archive_with_provenance(path, None)
    }

    pub fn open_downloaded_archive_with_provenance(
        &self,
        path: impl AsRef<Path>,
        user_provenance: Option<AssetProvenance>,
    ) -> Result<DownloadedArchive, FabImportError> {
        let path = path.as_ref();
        if file_extension(path) != "zip" {
            return Err(FabImportError::UnsupportedType(path.to_owned()));
        }
        let unpacked = unpack_archive(path)?;
        let provenance = merge_provenance(
            match read_asset_provenance_sidecar(path)? {
                Some(sidecar) => Some(sidecar),
                None => unpacked.provenance.clone(),
            },
            user_provenance,
        );
        let models = unpacked
            .files
            .iter()
            .filter(|file| MODEL_EXTENSIONS.contains(&file.extension.as_str()))
            .map(|file| ArchiveModel {
                display_name: presentation_name(Path::new(&file.archive_path)),
                archive_path: file.archive_path.clone(),
                bytes: file.bytes,
                // A self-contained GLB is preferred over a document that has
                // to reassemble itself from sibling files.
                self_contained: file.extension == "glb",
            })
            .collect::<Vec<_>>();
        if models.is_empty() {
            return Err(FabImportError::NoModelInArchive(path.to_owned()));
        }
        let mut models = models;
        let mut rejected_models = Vec::new();
        models.retain(|model| match unpacked.decode_model(&model.archive_path) {
            Ok(_) => true,
            Err(error) => {
                rejected_models.push(RejectedArchiveModel {
                    archive_path: model.archive_path.clone(),
                    reason: error.to_string(),
                });
                false
            }
        });
        if models.is_empty() {
            return Err(FabImportError::NoUsableModelInArchive {
                path: path.to_owned(),
                reason: rejected_models[0].reason.clone(),
            });
        }
        // A self-contained GLB is the safer default, so it heads the list the
        // user chooses from.
        models.sort_by(|first, second| {
            second
                .self_contained
                .cmp(&first.self_contained)
                .then_with(|| first.archive_path.cmp(&second.archive_path))
        });
        Ok(DownloadedArchive {
            unpacked,
            models,
            rejected_models,
            provenance,
            source: path.to_owned(),
        })
    }
}

/// A downloaded archive unpacked into a temporary directory, holding the
/// models it offers until one of them is imported.
#[derive(Debug)]
pub struct DownloadedArchive {
    unpacked: UnpackedArchive,
    models: Vec<ArchiveModel>,
    rejected_models: Vec<RejectedArchiveModel>,
    provenance: AssetProvenance,
    source: PathBuf,
}

/// A model the user can choose from inside a downloaded archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveModel {
    /// The path inside the archive, shown so packs with repeated file names
    /// stay distinguishable.
    pub archive_path: String,
    /// The stem the imported piece is named after.
    pub display_name: String,
    pub bytes: u64,
    self_contained: bool,
}

/// An incompatible model omitted from the archive chooser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedArchiveModel {
    pub archive_path: String,
    pub reason: String,
}

impl DownloadedArchive {
    /// Models that passed the importer checks, best candidate first.
    #[must_use]
    pub fn models(&self) -> &[ArchiveModel] {
        &self.models
    }

    #[must_use]
    pub fn rejected_models(&self) -> &[RejectedArchiveModel] {
        &self.rejected_models
    }

    /// The archive the models were unpacked from.
    #[must_use]
    pub fn source(&self) -> &Path {
        &self.source
    }

    /// Whether the archive offers a single model, which needs no choosing.
    #[must_use]
    pub fn is_unambiguous(&self) -> bool {
        self.models.len() == 1
    }

    /// Prepares the chosen model for the furniture import wizard, resolving any
    /// buffers and images it references from the rest of the archive.
    pub fn prepare(
        &self,
        index: usize,
        target: FurnitureImportTarget,
        user_category: impl Into<String>,
    ) -> Result<PreparedFabFurniture, FabImportError> {
        let model = self
            .models
            .get(index)
            .ok_or(FabImportError::NoSuchArchiveModel(index))?;
        let (decoded, referenced) = self.unpacked.decode_model(&model.archive_path)?;
        let mut spare_images = Vec::new();
        for file in &self.unpacked.files {
            if !IMAGE_EXTENSIONS.contains(&file.extension.as_str())
                || referenced.contains(&file.archive_path)
            {
                continue;
            }
            let bytes = self.unpacked.read(&file.archive_path)?;
            // An unrelated corrupt image must not prevent a usable model from
            // importing or appear as a selectable catalog texture.
            if image::load_from_memory(&bytes).is_ok() {
                spare_images.push((file.archive_path.clone(), bytes));
            }
        }
        // Technical maps sort last so the surfaces a user is looking for are
        // the first thing the wizard shows.
        spare_images.sort_by_key(|(path, _)| (looks_technical(path), path.clone()));

        prepare_decoded(
            decoded,
            model.display_name.clone(),
            self.provenance.clone(),
            target,
            user_category.into(),
            spare_images,
        )
    }
}

fn read_bounded_model_file(path: &Path, maximum: usize) -> Result<Vec<u8>, FabImportError> {
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > maximum as u64 {
        return Err(sh3d_workshop::GltfError::Limit("input bytes").into());
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err(sh3d_workshop::GltfError::Limit("input bytes").into());
    }
    Ok(bytes)
}

/// Use the same compatibility checks for archive choices and direct imports.
fn decode_downloaded_model(
    bytes: &[u8],
    files: sh3d_workshop::GltfExternalFiles<'_>,
) -> Result<DecodedGltf, FabImportError> {
    let decoded = decode_gltf_with_external_files(bytes, &GltfLimits::default(), files)?;
    if decoded.diagnostics.dropped_images > 0 {
        return Err(FabImportError::UnsupportedContent(
            "missing or unsupported texture images",
        ));
    }
    if decoded.diagnostics.skipped_non_triangle_primitives > 0
        || decoded.diagnostics.skipped_positionless_primitives > 0
    {
        return Err(FabImportError::UnsupportedContent(
            "unsupported model geometry",
        ));
    }
    for texture in &decoded.asset.textures {
        image::load_from_memory(&texture.bytes)?;
    }
    Ok(decoded)
}

/// Converts a decoded model and any spare archive images into the payload the
/// furniture import wizard consumes.
fn prepare_decoded(
    mut decoded: sh3d_workshop::DecodedGltf,
    display_name: String,
    provenance: AssetProvenance,
    target: FurnitureImportTarget,
    user_category: String,
    spare_images: Vec<(String, Vec<u8>)>,
) -> Result<PreparedFabFurniture, FabImportError> {
    let library_parts = decoded
        .separate_groups()
        .into_iter()
        .map(|(name, part)| {
            prepare_decoded(
                part,
                name,
                provenance.clone(),
                FurnitureImportTarget::Catalog,
                user_category.clone(),
                Vec::new(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = BTreeSet::new();
    let mut catalog_textures = Vec::new();
    for binding in decoded
        .texture_bindings
        .iter()
        .filter(|binding| binding.role == GltfTextureRole::BaseColor)
    {
        let Some(texture) = decoded.asset.textures.get(binding.texture_index) else {
            continue;
        };
        let name = Path::new(&texture.name)
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Imported surface".to_owned());
        push_texture_candidate(
            &mut catalog_textures,
            &mut seen,
            name,
            &texture.bytes,
            TextureCandidateOrigin::ModelBaseColor,
            &provenance,
        )?;
    }
    for (archive_path, bytes) in spare_images {
        let name = Path::new(&archive_path)
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Included image".to_owned());
        push_texture_candidate(
            &mut catalog_textures,
            &mut seen,
            name,
            &bytes,
            TextureCandidateOrigin::ArchiveImage,
            &provenance,
        )?;
    }

    // glTF coordinates are meters; the OBJ import wizard and Home Model use
    // centimeters. Convert geometry too, so resetting orientation keeps scale.
    for mesh in &mut decoded.asset.meshes {
        for position in &mut mesh.positions {
            *position *= 100.0;
        }
    }
    let bundle = write_bundle(
        &decoded.asset,
        &BundleOptions {
            name: display_name.clone(),
            header: "Imported from a user-selected glTF static model".to_owned(),
            include_normals: true,
        },
    )?;
    let visual_asset_content_digest = Sha256::digest(bundle.to_zip()?).into();
    let staging = tempfile::Builder::new()
        .prefix("sh3d-downloaded-furniture-")
        .tempdir()?;
    for (name, bytes) in &bundle.files {
        fs::write(staging.path().join(name), bytes)?;
    }

    let mut controller = FurnitureImportController::new(target, user_category);
    controller.load_model(staging.path().join(&bundle.model_name))?;
    controller.name = display_name;
    if let Some(creator) = provenance.source_metadata.get("creator") {
        controller.creator.clone_from(creator);
    }
    Ok(PreparedFabFurniture {
        furniture: controller,
        catalog_textures,
        pbr_texture_bindings: decoded.texture_bindings,
        visual_asset_content_digest,
        provenance,
        library_parts,
    })
}

/// Adds one candidate surface image, skipping bytes already offered.
fn push_texture_candidate(
    candidates: &mut Vec<CatalogTextureCandidate>,
    seen: &mut BTreeSet<[u8; 32]>,
    name: String,
    bytes: &[u8],
    origin: TextureCandidateOrigin,
    provenance: &AssetProvenance,
) -> Result<(), FabImportError> {
    let content_digest: [u8; 32] = Sha256::digest(bytes).into();
    if !seen.insert(content_digest) {
        return Ok(());
    }
    let image = image::load_from_memory(bytes)?;
    candidates.push(CatalogTextureCandidate {
        name,
        pixel_size: image.dimensions(),
        content_digest,
        provenance: Some(provenance.clone()),
        origin,
        selected: origin.selected_by_default(),
        bytes: bytes.to_vec(),
    });
    Ok(())
}

/// Combines a provenance sidecar with anything the caller supplied, letting the
/// caller's explicit values win.
fn merge_provenance(
    sidecar: Option<AssetProvenance>,
    user_provenance: Option<AssetProvenance>,
) -> AssetProvenance {
    let mut provenance = sidecar.unwrap_or_default();
    if let Some(user_provenance) = user_provenance {
        if user_provenance.source_url.is_some() {
            provenance.source_url = user_provenance.source_url;
        }
        provenance
            .source_metadata
            .extend(user_provenance.source_metadata);
        if user_provenance.licence.is_some() {
            provenance.licence = user_provenance.licence;
        }
        provenance.ue_only |= user_provenance.ue_only;
    }
    provenance
}

fn file_extension(path: &Path) -> String {
    path.extension()
        .map(|value| value.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn presentation_name(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported furniture".to_owned())
}

/// Whether an image's name marks it as a technical map rather than a surface.
fn looks_technical(archive_path: &str) -> bool {
    let lowered = archive_path.to_ascii_lowercase();
    TECHNICAL_MAP_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

/// One file taken out of a downloaded archive.
#[derive(Clone, Debug)]
struct ExtractedFile {
    /// The path as the archive spelled it, normalised to forward slashes.
    archive_path: String,
    /// Where the bytes were written, always inside the unpack directory.
    path: PathBuf,
    extension: String,
    bytes: u64,
}

/// A downloaded archive's supported files, unpacked into a temporary directory
/// that is deleted when this is dropped.
#[derive(Debug)]
struct UnpackedArchive {
    root: tempfile::TempDir,
    files: Vec<ExtractedFile>,
    provenance: Option<AssetProvenance>,
}

impl UnpackedArchive {
    fn decode_model(
        &self,
        archive_path: &str,
    ) -> Result<(DecodedGltf, BTreeSet<String>), FabImportError> {
        let bytes = self.read(archive_path)?;
        let base = archive_path
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        let referenced = RefCell::new(BTreeSet::new());
        let decoded = decode_downloaded_model(&bytes, &|relative| {
            let full = if base.is_empty() {
                relative.to_owned()
            } else {
                format!("{base}/{relative}")
            };
            let resolved = self.find(&full)?;
            referenced
                .borrow_mut()
                .insert(resolved.archive_path.clone());
            self.read(&resolved.archive_path).ok()
        })?;
        Ok((decoded, referenced.into_inner()))
    }

    /// Finds an entry by archive path, falling back to a case-insensitive match
    /// because exporters and archivers disagree about case more often than they
    /// disagree about spelling.
    fn find(&self, archive_path: &str) -> Option<&ExtractedFile> {
        self.files
            .iter()
            .find(|file| file.archive_path == archive_path)
            .or_else(|| {
                self.files
                    .iter()
                    .find(|file| file.archive_path.eq_ignore_ascii_case(archive_path))
            })
    }

    fn read(&self, archive_path: &str) -> Result<Vec<u8>, FabImportError> {
        let file = self
            .find(archive_path)
            .ok_or_else(|| FabImportError::MissingArchiveEntry(archive_path.to_owned()))?;
        // Every extracted path was built by joining a checked relative path onto
        // the unpack root, so this cannot reach outside it.
        debug_assert!(file.path.starts_with(self.root.path()));
        Ok(fs::read(&file.path)?)
    }
}

/// Unpacks the supported files out of a downloaded archive under fixed limits.
///
/// Entry names are taken only from `enclosed_name`, which refuses absolute
/// paths and `..` segments, so a hostile archive cannot write outside the
/// temporary directory. Bytes are counted while they are streamed rather than
/// trusted from the entry header, so a declared size cannot hide a decompression
/// bomb. Anything outside the supported extensions — an Unreal package, a
/// script, an executable — is skipped instead of being written to disk at all.
fn unpack_archive(path: &Path) -> Result<UnpackedArchive, FabImportError> {
    let root = tempfile::Builder::new()
        .prefix("sh3d-downloaded-archive-")
        .tempdir()?;
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)
        .map_err(|source| FabImportError::Archive { source })?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(FabImportError::ArchiveTooLarge);
    }
    let mut files = Vec::new();
    let mut provenance = None;
    let mut remaining = MAX_ARCHIVE_BYTES;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|source| FabImportError::Archive { source })?;
        if entry.is_dir() {
            continue;
        }
        // A name that will not enclose is a traversal attempt or is otherwise
        // unusable, and either way there is nothing safe to do with it.
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let archive_path = relative.to_string_lossy().replace('\\', "/");
        if archive_path.len() > MAX_ARCHIVE_PATH_BYTES {
            continue;
        }
        let extension = file_extension(&relative);
        let is_provenance = archive_path.ends_with(".asset-provenance.json");
        if !is_provenance
            && !MODEL_EXTENSIONS.contains(&extension.as_str())
            && !BUFFER_EXTENSIONS.contains(&extension.as_str())
            && !IMAGE_EXTENSIONS.contains(&extension.as_str())
        {
            continue;
        }

        // Reading one byte past the remaining budget is what turns an
        // overlong entry into a refusal instead of an allocation.
        let mut bytes = Vec::new();
        entry.by_ref().take(remaining + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > remaining {
            return Err(FabImportError::ArchiveTooLarge);
        }
        remaining -= bytes.len() as u64;

        if is_provenance {
            if provenance.is_none() && bytes.len() as u64 <= MAX_PROVENANCE_SIDECAR_BYTES {
                provenance = serde_json::from_slice(&bytes).ok();
            }
            continue;
        }

        let destination = root.path().join(&relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&destination, &bytes)?;
        files.push(ExtractedFile {
            archive_path,
            path: destination,
            extension,
            bytes: bytes.len() as u64,
        });
    }
    Ok(UnpackedArchive {
        root,
        files,
        provenance,
    })
}

pub fn read_asset_provenance_sidecar(
    path: &Path,
) -> Result<Option<AssetProvenance>, FabImportError> {
    let mut appended = path.as_os_str().to_os_string();
    appended.push(".asset-provenance.json");
    let appended = PathBuf::from(appended);
    let stem = path.file_stem().map(|stem| {
        path.with_file_name(format!("{}.asset-provenance.json", stem.to_string_lossy()))
    });
    for candidate in std::iter::once(appended).chain(stem) {
        if candidate.is_file() {
            let file = fs::File::open(&candidate)?;
            if file.metadata()?.len() > MAX_PROVENANCE_SIDECAR_BYTES {
                return Err(FabImportError::ProvenanceSidecarTooLarge {
                    path: candidate,
                    maximum: MAX_PROVENANCE_SIDECAR_BYTES,
                });
            }
            let mut bytes = Vec::new();
            file.take(MAX_PROVENANCE_SIDECAR_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_PROVENANCE_SIDECAR_BYTES {
                return Err(FabImportError::ProvenanceSidecarTooLarge {
                    path: candidate,
                    maximum: MAX_PROVENANCE_SIDECAR_BYTES,
                });
            }
            return serde_json::from_slice(&bytes).map(Some).map_err(|source| {
                FabImportError::ProvenanceSidecar {
                    path: candidate,
                    source,
                }
            });
        }
    }
    Ok(None)
}

#[derive(Debug, Error)]
pub enum FabImportError {
    #[error(
        "unsupported downloaded asset type {0:?}; choose a GLB or glTF static model, or the zip one was downloaded in"
    )]
    UnsupportedType(PathBuf),
    #[error("can't read the downloaded archive: {source}")]
    Archive { source: zip::result::ZipError },
    #[error(
        "the downloaded archive is larger than the supported {MAX_ARCHIVE_BYTES} bytes or {MAX_ARCHIVE_ENTRIES} entries"
    )]
    ArchiveTooLarge,
    #[error(
        "{0:?} holds no GLB or glTF model; Unreal Engine only downloads can't be imported, so choose a listing that includes glTF"
    )]
    NoModelInArchive(PathBuf),
    #[error(
        "{path:?} has no usable static GLB or glTF model: {reason}. Download another GLB/GLTF version from Fab."
    )]
    NoUsableModelInArchive { path: PathBuf, reason: String },
    #[error("the downloaded model contains {0}; choose a complete static GLB or glTF model")]
    UnsupportedContent(&'static str),
    #[error("the downloaded archive has no model at position {0}")]
    NoSuchArchiveModel(usize),
    #[error("the downloaded archive is missing the file {0:?} its model refers to")]
    MissingArchiveEntry(String),
    #[error("can't read or stage the selected model: {0}")]
    Io(#[from] std::io::Error),
    #[error("the selected model isn't safe supported static glTF: {0}")]
    Gltf(#[from] sh3d_workshop::GltfError),
    #[error("can't package the selected model: {0}")]
    Bundle(#[from] sh3d_workshop::BundleError),
    #[error("can't hand the selected model to the furniture import workflow: {0}")]
    Furniture(#[from] crate::import_wizard::FurnitureImportError),
    #[error("an embedded catalog surface image is unsupported: {0}")]
    Image(#[from] image::ImageError),
    #[error("an embedded catalog surface image couldn't enter the texture workflow: {0}")]
    Texture(#[from] crate::import_wizard::TextureImportError),
    #[error("asset provenance sidecar {path:?} is malformed: {source}")]
    ProvenanceSidecar {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("asset provenance sidecar {path:?} exceeds the {maximum}-byte limit")]
    ProvenanceSidecarTooLarge { path: PathBuf, maximum: u64 },
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_io::AssetLicenceIdentity;
    use sh3d_workshop::testing::TriangleGlb;
    use std::cell::RefCell;
    use std::fs;

    /// Writes a zip whose entries are exactly the pairs given, without going
    /// through any of the safety checks the importer applies when reading.
    fn write_archive(path: &Path, entries: &[(&str, Vec<u8>)]) {
        let file = fs::File::create(path).expect("archive is creatable");
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer
                .start_file(*name, options)
                .expect("entry is writable");
            writer.write_all(bytes).expect("entry bytes are writable");
        }
        writer.finish().expect("archive finishes");
    }

    fn textured_glb() -> Vec<u8> {
        TriangleGlb::default()
            .with_texture(sh3d_workshop::testing::solid_png(4, 4, [190, 150, 110]))
            .build()
    }

    #[test]
    fn imported_metallic_base_color_texture_remains_visible_in_the_wizard() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("textured-metal.glb");
        fs::write(
            &path,
            TriangleGlb::default()
                .with_material([1.0; 4], 1.0, 1.0)
                .with_texture_coordinates()
                .with_texture(sh3d_workshop::testing::solid_png(4, 4, [40, 200, 60]))
                .build(),
        )
        .unwrap();
        let prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset(&path, FurnitureImportTarget::Catalog, "User")
            .unwrap();
        let preview = prepared.furniture.preview_image().unwrap();
        let visible = preview
            .pixels()
            .filter(|pixel| pixel[3] == 255)
            .collect::<Vec<_>>();
        assert!(!visible.is_empty(), "the imported triangle must be visible");
        assert!(
            visible
                .iter()
                .any(|pixel| pixel[1] > 90 && u16::from(pixel[1]) > u16::from(pixel[0]) * 2),
            "the green base-color texture must not become a black silhouette"
        );
    }

    #[test]
    fn downloaded_gltf_meters_become_home_centimeters() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("meter-scale.glb");
        fs::write(
            &path,
            TriangleGlb::default().with_scale([2.0, 3.0, 1.0]).build(),
        )
        .unwrap();
        let mut prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset(&path, FurnitureImportTarget::Home, "User")
            .unwrap();
        assert!((prepared.furniture.width - 200.0).abs() < 0.01);
        assert!((prepared.furniture.height - 300.0).abs() < 0.01);
        prepared
            .furniture
            .rotate(crate::import_wizard::ModelRotationAction::Default, false);
        assert!(
            (prepared.furniture.width - 200.0).abs() < 0.01,
            "resetting orientation must preserve units"
        );
        while prepared.furniture.go_next() {}
        let result = prepared.furniture.finish("unit-test", 0).unwrap();
        assert!((result.home_piece.unwrap().width - 200.0).abs() < 0.01);
    }

    #[test]
    fn archive_choices_exclude_models_the_app_cannot_use() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("mixed-pack.zip");
        let mut animated: serde_json::Value =
            serde_json::from_str(&TriangleGlb::default().build_json_with_data_uri()).unwrap();
        animated["animations"] = serde_json::json!([{}]);
        write_archive(
            &archive_path,
            &[
                ("chair.glb", textured_glb()),
                ("broken.glb", b"not a model".to_vec()),
                ("animated.gltf", serde_json::to_vec(&animated).unwrap()),
                (
                    "missing-buffer.gltf",
                    TriangleGlb::default()
                        .build_unpacked()
                        .document
                        .into_bytes(),
                ),
                ("unreal.uasset", b"unreal package".to_vec()),
            ],
        );

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .unwrap();
        assert_eq!(
            archive
                .models()
                .iter()
                .map(|model| model.archive_path.as_str())
                .collect::<Vec<_>>(),
            ["chair.glb"]
        );
        assert!(archive.is_unambiguous());
        assert_eq!(archive.rejected_models().len(), 3);
        assert!(
            archive
                .prepare(0, FurnitureImportTarget::Catalog, "User")
                .is_ok()
        );
    }

    #[test]
    fn selected_gltf_loads_sibling_geometry_and_textures() {
        let directory = tempfile::tempdir().unwrap();
        let unpacked = TriangleGlb::default()
            .with_texture(sh3d_workshop::testing::solid_png(4, 2, [120, 60, 30]))
            .build_unpacked();
        let path = directory.path().join("chair.gltf");
        fs::write(&path, unpacked.document).unwrap();
        for (name, bytes) in unpacked.files {
            let destination = directory.path().join(name);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, bytes).unwrap();
        }
        let prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset(&path, FurnitureImportTarget::Catalog, "User")
            .expect("the same glTF must import zipped or already extracted");
        assert!(prepared.furniture.model_preview().is_some());
        assert_eq!(prepared.catalog_textures.len(), 1);
        assert_eq!(prepared.catalog_textures[0].pixel_size, (4, 2));
    }

    #[test]
    fn archive_with_no_usable_model_explains_why() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("broken.zip");
        write_archive(&archive_path, &[("chair.glb", b"not a model".to_vec())]);
        let error = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .unwrap_err();
        assert!(matches!(
            error,
            FabImportError::NoUsableModelInArchive { .. }
        ));
        assert!(
            error
                .to_string()
                .contains("no usable static GLB or glTF model")
        );
        assert!(
            error
                .to_string()
                .contains("Download another GLB/GLTF version")
        );
    }

    #[test]
    fn archive_choices_exclude_missing_or_corrupt_model_textures() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("textures.zip");
        let unpacked = TriangleGlb::default()
            .with_texture(sh3d_workshop::testing::solid_png(2, 2, [120, 60, 30]))
            .build_unpacked();
        let mut entries = vec![
            ("good.glb", textured_glb()),
            ("missing-texture.gltf", unpacked.document.into_bytes()),
            (
                "broken-texture.glb",
                TriangleGlb::default()
                    .with_texture(b"broken image".to_vec())
                    .build(),
            ),
            ("unrelated.png", b"broken image".to_vec()),
        ];
        entries.extend(
            unpacked
                .files
                .iter()
                .filter(|(name, _)| name.ends_with(".bin"))
                .map(|(name, bytes)| (name.as_str(), bytes.clone())),
        );
        write_archive(&archive_path, &entries);
        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .unwrap();
        assert_eq!(archive.models().len(), 1);
        assert_eq!(archive.models()[0].archive_path, "good.glb");
        assert_eq!(archive.rejected_models().len(), 2);
        let prepared = archive
            .prepare(0, FurnitureImportTarget::Catalog, "User")
            .unwrap();
        assert_eq!(
            prepared.catalog_textures.len(),
            1,
            "a corrupt spare image is never offered"
        );
    }

    #[test]
    fn selected_gltf_cannot_read_files_outside_its_directory() {
        let directory = tempfile::tempdir().unwrap();
        let model_directory = directory.path().join("model");
        fs::create_dir(&model_directory).unwrap();
        let unpacked = TriangleGlb::default().build_unpacked();
        for (name, bytes) in &unpacked.files {
            fs::write(directory.path().join(name), bytes).unwrap();
        }
        let buffer_name = sh3d_workshop::testing::EXTERNAL_BUFFER_NAME;
        for uri in [
            format!("../{buffer_name}"),
            format!("%2e%2e/{buffer_name}"),
            format!("file:///{}", directory.path().join(buffer_name).display()),
            format!("https://example.test/{buffer_name}"),
        ] {
            let mut document: serde_json::Value = serde_json::from_str(&unpacked.document).unwrap();
            document["buffers"][0]["uri"] = serde_json::json!(uri);
            let path = model_directory.join("chair.gltf");
            fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
            assert!(matches!(
                FabFurnitureImportWorkflow::default().prepare_selected_asset(
                    &path,
                    FurnitureImportTarget::Catalog,
                    "User"
                ),
                Err(FabImportError::Gltf(
                    sh3d_workshop::GltfError::ExternalBuffer(0)
                ))
            ));
        }
    }

    #[test]
    fn selected_model_file_is_bounded_before_reading() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("huge.glb");
        fs::File::create(&path)
            .unwrap()
            .set_len(GltfLimits::default().max_input_bytes as u64 + 1)
            .unwrap();
        assert!(matches!(
            FabFurnitureImportWorkflow::default().prepare_selected_asset(
                &path,
                FurnitureImportTarget::Catalog,
                "User"
            ),
            Err(FabImportError::Gltf(sh3d_workshop::GltfError::Limit(
                "input bytes"
            )))
        ));
    }

    #[test]
    fn a_downloaded_zip_holding_one_model_needs_no_choice_and_imports() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("reading-chair.zip");
        write_archive(
            &archive_path,
            &[
                ("reading-chair/chair.glb", textured_glb()),
                ("reading-chair/readme.txt", b"ignored".to_vec()),
            ],
        );

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive opens");

        assert!(archive.is_unambiguous());
        assert_eq!(archive.models()[0].display_name, "chair");
        let prepared = archive
            .prepare(0, FurnitureImportTarget::Catalog, "User")
            .expect("the model prepares");
        assert_eq!(prepared.furniture.name, "chair");
        assert!(prepared.furniture.model_preview().is_some());
        // The base colour the model binds is offered ready to add.
        let surface = prepared
            .catalog_textures
            .iter()
            .find(|candidate| candidate.origin == TextureCandidateOrigin::ModelBaseColor)
            .expect("the bound base colour is offered");
        assert!(surface.selected);
    }

    #[test]
    fn an_unpacked_gltf_resolves_the_buffer_and_textures_beside_it() {
        let unpacked = TriangleGlb::default()
            .with_texture(sh3d_workshop::testing::solid_png(8, 8, [120, 90, 60]))
            .build_unpacked();
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("desk.zip");
        let mut entries = vec![("desk/desk.gltf", unpacked.document.into_bytes())];
        let owned = unpacked
            .files
            .iter()
            .map(|(name, bytes)| (format!("desk/{name}"), bytes.clone()))
            .collect::<Vec<_>>();
        entries.extend(
            owned
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.clone())),
        );
        write_archive(&archive_path, &entries);

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive opens");
        let prepared = archive
            .prepare(0, FurnitureImportTarget::Catalog, "User")
            .expect("the unpacked document prepares");

        assert!(prepared.furniture.model_preview().is_some());
        // The texture was referenced, so it arrives as the piece's surface
        // rather than as a spare image.
        assert_eq!(
            prepared
                .catalog_textures
                .iter()
                .map(|candidate| candidate.origin)
                .collect::<Vec<_>>(),
            [TextureCandidateOrigin::ModelBaseColor]
        );
    }

    #[test]
    fn included_images_the_model_never_binds_are_offered_but_left_unticked() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("sofa.zip");
        write_archive(
            &archive_path,
            &[
                ("sofa.glb", textured_glb()),
                (
                    "textures/linen_basecolor.png",
                    sh3d_workshop::testing::solid_png(4, 4, [10, 120, 200]),
                ),
                (
                    "textures/linen_normal.png",
                    sh3d_workshop::testing::solid_png(4, 4, [128, 128, 255]),
                ),
            ],
        );

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive opens");
        let prepared = archive
            .prepare(0, FurnitureImportTarget::Catalog, "User")
            .expect("the model prepares");

        let spare = prepared
            .catalog_textures
            .iter()
            .filter(|candidate| candidate.origin == TextureCandidateOrigin::ArchiveImage)
            .collect::<Vec<_>>();
        assert_eq!(spare.len(), 2, "both included images are offered");
        assert!(
            spare.iter().all(|candidate| !candidate.selected),
            "an image the model never binds is never added on its own"
        );
        // The surface reads before the technical map so the useful choice leads.
        assert_eq!(spare[0].name, "linen_basecolor");
        assert_eq!(spare[1].name, "linen_normal");
    }

    #[test]
    fn several_models_are_listed_for_the_user_with_self_contained_ones_first() {
        let unpacked = TriangleGlb::default().build_unpacked();
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("pack.zip");
        let mut entries = vec![
            ("pack/table.gltf", unpacked.document.into_bytes()),
            ("pack/stool.glb", textured_glb()),
            ("pack/chair.glb", textured_glb()),
        ];
        let owned = unpacked
            .files
            .iter()
            .map(|(name, bytes)| (format!("pack/{name}"), bytes.clone()))
            .collect::<Vec<_>>();
        entries.extend(
            owned
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.clone())),
        );
        write_archive(&archive_path, &entries);

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive opens");

        assert!(!archive.is_unambiguous());
        assert_eq!(
            archive
                .models()
                .iter()
                .map(|model| model.archive_path.as_str())
                .collect::<Vec<_>>(),
            ["pack/chair.glb", "pack/stool.glb", "pack/table.gltf"]
        );
        assert!(
            archive
                .prepare(1, FurnitureImportTarget::Catalog, "User")
                .is_ok(),
            "the user's choice is the model that gets imported"
        );
        assert!(matches!(
            archive.prepare(9, FurnitureImportTarget::Catalog, "User"),
            Err(FabImportError::NoSuchArchiveModel(9))
        ));
    }

    #[test]
    fn an_unreal_only_download_is_refused_with_a_reason() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("free-furniture-pack.zip");
        write_archive(
            &archive_path,
            &[
                ("Content/Meshes/SM_Chair.uasset", b"unreal package".to_vec()),
                ("Content/Chair.uexp", b"unreal export".to_vec()),
                ("install.exe", b"MZ".to_vec()),
            ],
        );

        assert!(matches!(
            FabFurnitureImportWorkflow::default().open_downloaded_archive(&archive_path),
            Err(FabImportError::NoModelInArchive(rejected)) if rejected == archive_path
        ));
    }

    #[test]
    fn archive_entries_never_escape_the_unpack_directory() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("hostile.zip");
        let outside = directory.path().join("escaped.glb");
        write_archive(
            &archive_path,
            &[
                ("../escaped.glb", textured_glb()),
                ("../../escaped.png", vec![0u8; 8]),
                ("chair.glb", textured_glb()),
            ],
        );

        let archive = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive still opens on its safe entries");

        assert_eq!(
            archive
                .models()
                .iter()
                .map(|model| model.archive_path.as_str())
                .collect::<Vec<_>>(),
            ["chair.glb"],
            "traversing entries are dropped rather than unpacked"
        );
        assert!(!outside.exists(), "nothing was written beside the archive");
    }

    #[test]
    fn a_model_reference_that_climbs_out_of_the_archive_is_refused() {
        let document = TriangleGlb::default().build_unpacked().document.replace(
            &format!(
                "\"uri\":\"{}\"",
                sh3d_workshop::testing::EXTERNAL_BUFFER_NAME
            ),
            "\"uri\":\"../../../../secrets.bin\"",
        );
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("hostile-reference.zip");
        write_archive(
            &archive_path,
            &[
                ("model.gltf", document.into_bytes()),
                (sh3d_workshop::testing::EXTERNAL_BUFFER_NAME, vec![0u8; 128]),
            ],
        );

        assert!(matches!(
            FabFurnitureImportWorkflow::default().open_downloaded_archive(&archive_path),
            Err(FabImportError::NoUsableModelInArchive { reason, .. })
                if reason.contains("buffer 0")
        ));
    }

    #[test]
    fn a_decompression_bomb_is_refused_before_it_is_written_out() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("bomb.zip");
        // Highly compressible zeroes stand in for a bomb: the entry is tiny on
        // disk and enormous once expanded.
        write_archive(
            &archive_path,
            &[("huge.bin", vec![0u8; (MAX_ARCHIVE_BYTES + 1) as usize])],
        );

        assert!(matches!(
            FabFurnitureImportWorkflow::default().open_downloaded_archive(&archive_path),
            Err(FabImportError::ArchiveTooLarge)
        ));
    }

    #[test]
    fn a_provenance_sidecar_inside_the_archive_reaches_the_import() {
        let directory = tempfile::tempdir().unwrap();
        let archive_path = directory.path().join("chair.zip");
        let provenance = serde_json::to_vec(&AssetProvenance {
            source_url: Some("https://www.fab.com/listings/zipped-chair".to_owned()),
            ..AssetProvenance::default()
        })
        .unwrap();
        write_archive(
            &archive_path,
            &[
                ("chair.glb", textured_glb()),
                ("chair.asset-provenance.json", provenance),
            ],
        );

        let prepared = FabFurnitureImportWorkflow::default()
            .open_downloaded_archive(&archive_path)
            .expect("the archive opens")
            .prepare(0, FurnitureImportTarget::Catalog, "User")
            .expect("the model prepares");

        assert_eq!(
            prepared.provenance.source_url.as_deref(),
            Some("https://www.fab.com/listings/zipped-chair")
        );
    }

    #[test]
    fn only_archives_reach_the_archive_workflow() {
        let directory = tempfile::tempdir().unwrap();
        let model_path = directory.path().join("chair.glb");
        fs::write(&model_path, textured_glb()).unwrap();

        assert!(matches!(
            FabFurnitureImportWorkflow::default().open_downloaded_archive(&model_path),
            Err(FabImportError::UnsupportedType(rejected)) if rejected == model_path
        ));
    }

    #[test]
    fn default_browser_search_offers_downloadable_neutral_models() {
        FabFurnitureImportWorkflow::default()
            .open_fab(|url| {
                let query = url.split_once('?').unwrap().1;
                let parameters = query.split('&').collect::<Vec<_>>();
                assert!(parameters.contains(&"listing_types=3d-model"));
                assert!(parameters.contains(&"asset_formats=glb"));
                assert!(parameters.contains(&"asset_formats=gltf"));
                assert!(parameters.contains(&"asset_formats=converted-files"));
                assert!(!parameters.contains(&"asset_formats=unreal-engine"));
                Ok::<_, ()>(())
            })
            .unwrap();
    }

    #[test]
    fn browser_action_opens_only_the_configured_fab_page() {
        let opened = RefCell::new(Vec::new());
        let workflow = FabFurnitureImportWorkflow::new("https://www.fab.com/channels/home-living");

        workflow
            .open_fab(|url| {
                opened.borrow_mut().push(url.to_owned());
                Ok::<_, ()>(())
            })
            .unwrap();

        assert_eq!(
            opened.into_inner(),
            ["https://www.fab.com/channels/home-living"]
        );
    }

    #[test]
    fn cancelled_explicit_selection_does_not_start_an_import() {
        let workflow = FabFurnitureImportWorkflow::default();
        let request = RefCell::new(None);

        let controller = workflow
            .choose_furniture(
                |picker| {
                    *request.borrow_mut() = Some(picker);
                    None
                },
                FurnitureImportTarget::Catalog,
                "User",
            )
            .unwrap();

        assert!(controller.is_none());
        assert_eq!(
            request.into_inner(),
            Some(FurniturePickerRequest::default())
        );
    }

    #[test]
    fn selected_glb_enters_the_existing_preview_and_dimensions_workflow() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reading-chair.glb");
        fs::write(&path, TriangleGlb::default().build()).unwrap();

        let controller = FabFurnitureImportWorkflow::default()
            .prepare_selected_furniture(&path, FurnitureImportTarget::Catalog, "Downloaded")
            .unwrap();

        assert_eq!(controller.name, "reading-chair");
        assert_eq!(controller.category, "Downloaded");
        assert!(controller.model_preview().is_some());
        assert!(controller.preview_image().is_some());
        assert!(controller.width > 0.0);
        assert!(controller.depth > 0.0);
        assert!(controller.height > 0.0);
    }

    #[test]
    fn embedded_base_color_is_exposed_as_one_catalog_surface_texture() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upholstered-chair.glb");
        fs::write(
            &path,
            TriangleGlb::default()
                .with_texture(sh3d_workshop::testing::solid_png(4, 2, [120, 60, 30]))
                .build(),
        )
        .unwrap();

        let prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset(&path, FurnitureImportTarget::Catalog, "Downloaded")
            .unwrap();

        assert_eq!(prepared.catalog_textures.len(), 1);
        assert_eq!(prepared.catalog_textures[0].name, "albedo");
        assert_eq!(prepared.catalog_textures[0].pixel_size, (4, 2));
    }

    #[test]
    fn technical_or_unreferenced_images_never_become_catalog_surface_choices() {
        let directory = tempfile::tempdir().unwrap();
        let source = TriangleGlb::default()
            .with_texture(sh3d_workshop::testing::solid_png(2, 2, [128, 128, 255]))
            .build_json_with_data_uri();
        for field in ["normalTexture", "occlusionTexture", "emissiveTexture"] {
            let mut document: serde_json::Value = serde_json::from_str(&source).unwrap();
            let material = &mut document["materials"][0];
            material["pbrMetallicRoughness"]
                .as_object_mut()
                .unwrap()
                .remove("baseColorTexture");
            material[field] = serde_json::json!({"index": 0});
            let path = directory.path().join(format!("{field}.gltf"));
            fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();

            let prepared = FabFurnitureImportWorkflow::default()
                .prepare_selected_asset(&path, FurnitureImportTarget::Catalog, "Downloaded")
                .unwrap();
            assert!(prepared.catalog_textures.is_empty());
            assert_eq!(prepared.pbr_texture_bindings.len(), 1);
        }
    }

    #[test]
    fn active_or_arbitrary_file_types_are_rejected_before_decoding() {
        let directory = tempfile::tempdir().unwrap();
        for name in [
            "payload.exe",
            "payload.ps1",
            "payload.uasset",
            "payload.uplugin",
            "payload.blueprint",
        ] {
            let path = directory.path().join(name);
            fs::write(&path, b"active content").unwrap();
            assert!(matches!(
                FabFurnitureImportWorkflow::default().prepare_selected_furniture(
                    &path,
                    FurnitureImportTarget::Catalog,
                    "User"
                ),
                Err(FabImportError::UnsupportedType(rejected)) if rejected == path
            ));
        }
    }

    #[test]
    fn malformed_selected_model_fails_without_producing_a_controller() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("broken.glb");
        fs::write(&path, b"not a model").unwrap();

        assert!(
            FabFurnitureImportWorkflow::default()
                .prepare_selected_furniture(&path, FurnitureImportTarget::Catalog, "User")
                .is_err()
        );
    }

    #[test]
    fn importer_preserves_full_partial_and_missing_provenance_sidecars() {
        let directory = tempfile::tempdir().unwrap();
        let workflow = FabFurnitureImportWorkflow::default();

        let full = directory.path().join("full.glb");
        fs::write(&full, TriangleGlb::default().build()).unwrap();
        fs::write(
            directory.path().join("full.glb.asset-provenance.json"),
            serde_json::to_vec(&AssetProvenance {
                source_url: Some("https://www.fab.com/listings/full".to_owned()),
                source_metadata: std::collections::BTreeMap::from([(
                    "creator".to_owned(),
                    "Example Artist".to_owned(),
                )]),
                licence: Some(AssetLicenceIdentity {
                    label: "Fab Standard License".to_owned(),
                    version: Some("2026-01".to_owned()),
                    url: Some("https://www.fab.com/eula".to_owned()),
                }),
                ue_only: true,
            })
            .unwrap(),
        )
        .unwrap();
        let full_prepared = workflow
            .prepare_selected_asset(&full, FurnitureImportTarget::Catalog, "Downloaded")
            .unwrap();
        assert_eq!(
            full_prepared.provenance.source_url.as_deref(),
            Some("https://www.fab.com/listings/full")
        );
        assert_eq!(
            full_prepared
                .provenance
                .licence
                .as_ref()
                .unwrap()
                .version
                .as_deref(),
            Some("2026-01")
        );
        assert!(full_prepared.provenance.ue_only);

        let partial = directory.path().join("partial.glb");
        fs::write(&partial, TriangleGlb::default().build()).unwrap();
        fs::write(
            directory.path().join("partial.asset-provenance.json"),
            br#"{"sourceUrl":"https://example.test/source"}"#,
        )
        .unwrap();
        let partial_prepared = workflow
            .prepare_selected_asset(&partial, FurnitureImportTarget::Catalog, "Downloaded")
            .unwrap();
        assert_eq!(
            partial_prepared.provenance.source_url.as_deref(),
            Some("https://example.test/source")
        );
        assert!(partial_prepared.provenance.licence.is_none());

        let missing = directory.path().join("missing.glb");
        fs::write(&missing, TriangleGlb::default().build()).unwrap();
        let missing_prepared = workflow
            .prepare_selected_asset(&missing, FurnitureImportTarget::Catalog, "Downloaded")
            .unwrap();
        assert!(missing_prepared.provenance.is_unknown());
        let repeated = workflow
            .prepare_selected_asset(&missing, FurnitureImportTarget::Catalog, "User")
            .unwrap();
        assert_eq!(
            missing_prepared.visual_asset_content_digest,
            repeated.visual_asset_content_digest,
        );
    }

    #[test]
    fn user_supplied_provenance_is_preserved_over_partial_sidecar_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chair.glb");
        fs::write(&path, TriangleGlb::default().build()).unwrap();
        fs::write(
            directory.path().join("chair.asset-provenance.json"),
            br#"{"sourceMetadata":{"creator":"Sidecar Artist"}}"#,
        )
        .unwrap();

        let prepared = FabFurnitureImportWorkflow::default()
            .prepare_selected_asset_with_provenance(
                &path,
                FurnitureImportTarget::Catalog,
                "Downloaded",
                AssetProvenance {
                    source_url: Some("https://user.example/chair".to_owned()),
                    source_metadata: std::collections::BTreeMap::from([(
                        "notes".to_owned(),
                        "supplied during import".to_owned(),
                    )]),
                    licence: None,
                    ue_only: false,
                },
            )
            .unwrap();

        assert_eq!(
            prepared.provenance.source_url.as_deref(),
            Some("https://user.example/chair")
        );
        assert_eq!(
            prepared
                .provenance
                .source_metadata
                .get("creator")
                .map(String::as_str),
            Some("Sidecar Artist")
        );
        assert_eq!(
            prepared
                .provenance
                .source_metadata
                .get("notes")
                .map(String::as_str),
            Some("supplied during import")
        );
    }

    #[test]
    fn provenance_sidecar_read_is_bounded() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chair.glb");
        fs::write(&path, TriangleGlb::default().build()).unwrap();
        fs::write(
            directory.path().join("chair.asset-provenance.json"),
            vec![b' '; MAX_PROVENANCE_SIDECAR_BYTES as usize + 1],
        )
        .unwrap();

        assert!(matches!(
            read_asset_provenance_sidecar(&path),
            Err(FabImportError::ProvenanceSidecarTooLarge { .. })
        ));
    }
}
