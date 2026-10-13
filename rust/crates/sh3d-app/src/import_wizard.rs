//! Source-derived furniture and texture import wizard state and persistence.

use glam::{Vec2, Vec3};
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage, imageops::FilterType};
use sh3d_catalog::{
    CatalogContent, CatalogContentLocator, CatalogItem, CatalogTexture, FileMutationError,
    FileUserPreferencesMutator, FileUserPreferencesPaths, ImportedAssetOutcome, ModelFlags,
    ModelRotation, PortablePreferences, UserPreferenceKey,
};
use sh3d_content::ContentRef;
use sh3d_core::{ContentProperty, DoorOrWindowData, FurnitureKind, HomePieceOfFurniture, ObjectId};
use sh3d_import::{
    ImportError, ImportOptions, ImportedGeometry, ImportedModel, ImportedShape, MeshVertex,
    import_3ds_archive_bytes, import_3ds_path, import_dae_archive_bytes, import_dae_path,
    import_lws_archive_bytes, import_lws_path, import_obj_archive_bytes, import_obj_path,
};
use sh3d_io::AssetProvenance;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::{Builder, NamedTempFile};
use thiserror::Error;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

const MIN_DIMENSION_CM: f32 = 0.001;
/// Edge of the square furniture icon, in pixels.
const ICON_EDGE: u32 = 128;
/// Textures are reduced to this edge before the icon samples them, because a
/// 128-pixel preview cannot show more and marketplace maps are often 4K.
const PREVIEW_TEXTURE_EDGE: u32 = 128;
const DEFAULT_TEXTURE_WIDTH_CM: f32 = 20.0;
const DEFAULT_TEXTURE_WIDTH_INCH_CM: f32 = 20.32;
const LARGE_TEXTURE_PIXEL_THRESHOLD: u64 = 640 * 640;
const TEXTURE_PREVIEW_MAX_SIZE: u32 = 512;
const REDUCED_TEXTURE_MAX_PIXELS: u64 =
    TEXTURE_PREVIEW_MAX_SIZE as u64 * TEXTURE_PREVIEW_MAX_SIZE as u64;
const MAX_PACKED_MODEL_ENTRIES: usize = 16_384;
const MAX_PACKED_MODEL_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnitureImportTarget {
    Catalog,
    Home,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnitureImportStep {
    Model,
    Rotation,
    Attributes,
    Icon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRotationAction {
    Default,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug)]
pub struct OwnedImportContent {
    locator: String,
    source: ContentRef,
    temporary_file: NamedTempFile,
    archive_entry: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportContentEntry {
    pub locator: String,
    pub name: String,
    pub bytes: Vec<u8>,
    pub selected: bool,
}

impl OwnedImportContent {
    #[must_use]
    pub fn locator(&self) -> &str {
        &self.locator
    }

    #[must_use]
    pub fn source(&self) -> ContentRef {
        self.source.clone()
    }

    #[must_use]
    pub fn backing_path(&self) -> &Path {
        self.temporary_file.path()
    }

    #[must_use]
    pub fn archive_entry(&self) -> Option<&str> {
        self.archive_entry.as_deref()
    }

    pub fn selected_bytes(&self) -> Result<Vec<u8>, FurnitureImportError> {
        if let Some(entry) = self.archive_entry.as_deref() {
            let mut archive = ZipArchive::new(File::open(self.temporary_file.path())?)?;
            let mut selected = archive.by_name(entry)?;
            let mut bytes = Vec::with_capacity(selected.size().try_into().unwrap_or(0));
            std::io::Read::read_to_end(&mut selected, &mut bytes)?;
            Ok(bytes)
        } else {
            fs::read(self.temporary_file.path()).map_err(Into::into)
        }
    }

    pub fn embedded_entries(&self) -> Result<Vec<ImportContentEntry>, FurnitureImportError> {
        match self.archive_entry.as_deref() {
            Some(selected) => {
                archive_content_entries(self.temporary_file.path(), selected, &self.locator)
            }
            None => Ok(vec![ImportContentEntry {
                locator: self.locator.clone(),
                name: self
                    .temporary_file
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "asset".to_owned()),
                bytes: fs::read(self.temporary_file.path())?,
                selected: true,
            }]),
        }
    }
}

#[derive(Debug, Default)]
pub struct TemporaryImportContentStore {
    entries: BTreeMap<String, OwnedImportContent>,
}

impl TemporaryImportContentStore {
    pub fn insert(&mut self, content: OwnedImportContent) {
        self.entries.insert(content.locator.clone(), content);
    }

    pub fn extend(&mut self, contents: impl IntoIterator<Item = OwnedImportContent>) {
        for content in contents {
            self.insert(content);
        }
    }

    #[must_use]
    pub fn contains(&self, locator: &str) -> bool {
        self.entries.contains_key(locator)
    }

    #[must_use]
    pub fn get(&self, locator: &str) -> Option<&OwnedImportContent> {
        self.entries.get(locator)
    }

    #[must_use]
    pub fn sources(&self) -> BTreeMap<String, ContentRef> {
        self.entries
            .iter()
            .map(|(locator, content)| (locator.clone(), content.source()))
            .collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug)]
struct PreparedModel {
    content: OwnedImportContent,
    imported: ImportedModel,
    palette: PreviewPalette,
}

#[derive(Debug)]
pub struct FurnitureImportController {
    target: FurnitureImportTarget,
    step: FurnitureImportStep,
    model: Option<PreparedModel>,
    pub name: String,
    pub creator: String,
    pub category: String,
    pub add_to_catalog: bool,
    pub width: f32,
    pub depth: f32,
    pub height: f32,
    pub elevation: f32,
    pub movable: bool,
    pub door_or_window: bool,
    pub staircase: bool,
    pub color: Option<u32>,
    pub back_face_shown: bool,
    pub edge_color_material_hidden: bool,
    pub icon_yaw: f32,
    pub icon_pitch: f32,
    pub icon_scale: f32,
    pub proportional: bool,
    pub error: Option<String>,
    model_rotation: [[f32; 3]; 3],
}

impl FurnitureImportController {
    #[must_use]
    pub fn new(target: FurnitureImportTarget, user_category: impl Into<String>) -> Self {
        Self {
            target,
            step: FurnitureImportStep::Model,
            model: None,
            name: String::new(),
            creator: String::new(),
            category: user_category.into(),
            add_to_catalog: target == FurnitureImportTarget::Catalog,
            width: 0.0,
            depth: 0.0,
            height: 0.0,
            elevation: 0.0,
            movable: true,
            door_or_window: false,
            staircase: false,
            color: None,
            back_face_shown: false,
            edge_color_material_hidden: false,
            icon_yaw: std::f32::consts::PI / 8.0,
            icon_pitch: -std::f32::consts::PI / 16.0,
            icon_scale: 1.0,
            proportional: true,
            error: None,
            model_rotation: identity_rotation(),
        }
    }

    #[must_use]
    pub const fn target(&self) -> FurnitureImportTarget {
        self.target
    }

    #[must_use]
    pub const fn step(&self) -> FurnitureImportStep {
        self.step
    }

    #[must_use]
    pub fn model_preview(&self) -> Option<&ImportedModel> {
        self.model.as_ref().map(|model| &model.imported)
    }

    pub fn model_content_bytes(&self) -> Result<Option<Vec<u8>>, FurnitureImportError> {
        self.model
            .as_ref()
            .map(|model| model.content.selected_bytes())
            .transpose()
    }

    #[must_use]
    pub const fn model_rotation(&self) -> [[f32; 3]; 3] {
        self.model_rotation
    }

    #[must_use]
    pub fn model_path(&self) -> Option<&Path> {
        self.model
            .as_ref()
            .map(|model| model.content.backing_path())
    }

    #[must_use]
    pub fn preview_image(&self) -> Option<RgbaImage> {
        self.model.as_ref().map(|model| {
            render_furniture_icon(
                &model.imported,
                &model.palette,
                self.model_rotation,
                self.icon_yaw,
                self.icon_pitch,
                self.icon_scale,
                self.color,
            )
        })
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.step != FurnitureImportStep::Model
    }

    #[must_use]
    pub fn can_go_next(&self) -> bool {
        match self.step {
            FurnitureImportStep::Model => self.model.is_some(),
            FurnitureImportStep::Rotation | FurnitureImportStep::Icon => true,
            FurnitureImportStep::Attributes => {
                !self.name.trim().is_empty()
                    && self.width.is_finite()
                    && self.depth.is_finite()
                    && self.height.is_finite()
                    && self.elevation.is_finite()
                    && (!self.add_to_catalog || !self.category.trim().is_empty())
            }
        }
    }

    #[must_use]
    pub fn is_last_step(&self) -> bool {
        self.step == FurnitureImportStep::Icon
    }

    pub fn go_back(&mut self) -> bool {
        self.step = match self.step {
            FurnitureImportStep::Model => return false,
            FurnitureImportStep::Rotation => FurnitureImportStep::Model,
            FurnitureImportStep::Attributes => FurnitureImportStep::Rotation,
            FurnitureImportStep::Icon => FurnitureImportStep::Attributes,
        };
        true
    }

    pub fn go_next(&mut self) -> bool {
        if !self.can_go_next() {
            return false;
        }
        self.step = match self.step {
            FurnitureImportStep::Model => FurnitureImportStep::Rotation,
            FurnitureImportStep::Rotation => FurnitureImportStep::Attributes,
            FurnitureImportStep::Attributes => FurnitureImportStep::Icon,
            FurnitureImportStep::Icon => return false,
        };
        true
    }

    pub fn load_model(&mut self, path: impl AsRef<Path>) -> Result<(), FurnitureImportError> {
        let path = path.as_ref();
        let prepared = prepare_model(path)?;
        let bounds = prepared
            .imported
            .bounds
            .ok_or(FurnitureImportError::EmptyModel)?;
        self.name = presentation_name(path);
        self.creator.clear();
        self.width = bounds.size.x.max(MIN_DIMENSION_CM);
        self.depth = bounds.size.z.max(MIN_DIMENSION_CM);
        self.height = bounds.size.y.max(MIN_DIMENSION_CM);
        self.elevation = 0.0;
        self.movable = true;
        self.door_or_window = false;
        self.staircase = false;
        self.color = None;
        self.back_face_shown = false;
        self.edge_color_material_hidden = prepared
            .imported
            .materials
            .iter()
            .any(|material| material.name.starts_with("edge_color"));
        self.model_rotation = identity_rotation();
        self.icon_yaw = std::f32::consts::PI / 8.0;
        self.icon_pitch = -std::f32::consts::PI / 16.0;
        self.icon_scale = 1.0;
        self.proportional = true;
        self.model = Some(prepared);
        self.error = None;
        Ok(())
    }

    pub fn rotate(&mut self, action: ModelRotationAction, fine: bool) {
        let degrees = match action {
            ModelRotationAction::Default => {
                self.model_rotation = identity_rotation();
                if let Some(bounds) = self.model_preview().and_then(|model| model.bounds) {
                    self.width = bounds.size.x.max(MIN_DIMENSION_CM);
                    self.depth = bounds.size.z.max(MIN_DIMENSION_CM);
                    self.height = bounds.size.y.max(MIN_DIMENSION_CM);
                }
                return;
            }
            ModelRotationAction::Left => -if fine { 1.0 } else { 90.0 },
            ModelRotationAction::Right => {
                if fine {
                    1.0
                } else {
                    90.0
                }
            }
            ModelRotationAction::Up => -if fine { 1.0 } else { 90.0 },
            ModelRotationAction::Down => {
                if fine {
                    1.0
                } else {
                    90.0
                }
            }
        };
        let delta = match action {
            ModelRotationAction::Left | ModelRotationAction::Right => rotation_y(degrees),
            ModelRotationAction::Up | ModelRotationAction::Down => rotation_x(degrees),
            ModelRotationAction::Default => unreachable!(),
        };
        self.model_rotation = multiply_matrix(delta, self.model_rotation);
        let size = [self.width, self.height, self.depth];
        let rotated = transformed_box_size(delta, size);
        self.width = rotated[0].max(MIN_DIMENSION_CM);
        self.height = rotated[1].max(MIN_DIMENSION_CM);
        self.depth = rotated[2].max(MIN_DIMENSION_CM);
    }

    pub fn set_width(&mut self, width: f32) {
        self.set_dimension(0, width);
    }

    pub fn set_depth(&mut self, depth: f32) {
        self.set_dimension(2, depth);
    }

    pub fn set_height(&mut self, height: f32) {
        self.set_dimension(1, height);
    }

    fn set_dimension(&mut self, axis: usize, value: f32) {
        let value = finite_dimension(value);
        let old = [self.width, self.height, self.depth][axis].max(MIN_DIMENSION_CM);
        let ratio = value / old;
        match axis {
            0 => self.width = value,
            1 => self.height = value,
            2 => self.depth = value,
            _ => unreachable!(),
        }
        if self.proportional && ratio.is_finite() {
            if axis != 0 {
                self.width = finite_dimension(self.width * ratio);
            }
            if axis != 1 {
                self.height = finite_dimension(self.height * ratio);
            }
            if axis != 2 {
                self.depth = finite_dimension(self.depth * ratio);
            }
        }
    }

    pub fn set_door_or_window(&mut self, enabled: bool) {
        self.door_or_window = enabled;
        if enabled {
            self.staircase = false;
            self.movable = false;
        }
    }

    pub fn set_staircase(&mut self, enabled: bool) {
        self.staircase = enabled;
        if enabled {
            self.door_or_window = false;
            self.movable = false;
        }
    }

    pub fn finish(
        mut self,
        home_piece_id: impl Into<ObjectId>,
        catalog_index: usize,
    ) -> Result<FurnitureImportResult, FurnitureImportError> {
        if !self.is_last_step() || !self.can_go_next() {
            return Err(FurnitureImportError::InvalidState);
        }
        let model = self
            .model
            .take()
            .ok_or(FurnitureImportError::InvalidState)?;
        let icon = prepare_furniture_icon(
            &model.imported,
            &model.palette,
            self.model_rotation,
            self.icon_yaw,
            self.icon_pitch,
            self.icon_scale,
            self.color,
        )?;
        let model_locator = model.content.locator.clone();
        let icon_locator = icon.locator.clone();
        let flags = (i32::from(self.back_face_shown) * ModelFlags::SHOW_BACK_FACE)
            | (i32::from(self.edge_color_material_hidden) * ModelFlags::HIDE_EDGE_COLOR_MATERIAL);
        let rotation = flatten_rotation(self.model_rotation);
        let mut piece = HomePieceOfFurniture::new(
            home_piece_id,
            self.name.trim(),
            self.width,
            self.depth,
            self.height,
        );
        piece.creator = nonempty(&self.creator);
        piece.elevation = self.elevation.max(0.0);
        piece.movable = self.movable;
        piece.model = Some(ContentProperty(model_locator.clone()));
        piece.icon = Some(ContentProperty(icon_locator.clone()));
        piece.model_rotation = rotation;
        piece.back_face_shown = self.back_face_shown;
        piece.model_flags = (flags != 0).then_some(flags);
        piece.model_size = Some(model.content.source.size().unwrap_or(0));
        piece.door_or_window = self.door_or_window;
        piece.staircase_cut_out_shape = self.staircase.then(|| "M0,0 v1 h1 v-1 z".to_owned());
        piece.color = self.color;
        piece.deformable = true;
        if self.door_or_window {
            piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
        }

        let add_to_catalog = self.target == FurnitureImportTarget::Catalog || self.add_to_catalog;
        let catalog_item = add_to_catalog.then(|| CatalogItem {
            index: catalog_index,
            id: None,
            name: self.name.trim().to_owned(),
            category: self.category.trim().to_owned(),
            description: None,
            information: None,
            tags: Vec::new(),
            creation_date: None,
            grade: None,
            width: self.width,
            depth: self.depth,
            height: self.height,
            elevation: self.elevation.max(0.0),
            drop_on_top_elevation_ratio: 1.0,
            movable: self.movable,
            door_or_window: self.door_or_window,
            door_or_window_properties: None,
            light_properties: None,
            shelf_properties: None,
            staircase_cut_out_shape: piece.staircase_cut_out_shape.clone(),
            icon: content_from_owned(&icon, false),
            plan_icon: None,
            model: content_from_owned(&model.content, true),
            model_size: piece.model_size,
            multi_part_model: true,
            model_rotation: Some(ModelRotation(self.model_rotation)),
            model_transformation_presets: Vec::new(),
            model_flags: ModelFlags(flags),
            creator: piece.creator.clone(),
            license: None,
            color: self.color,
            icon_yaw: self.icon_yaw,
            icon_pitch: self.icon_pitch,
            icon_scale: self.icon_scale,
            proportional: self.proportional,
            resizable: true,
            deformable: true,
            texturable: true,
            horizontally_rotatable: true,
            price: None,
            value_added_tax_percentage: None,
            currency: None,
        });
        Ok(FurnitureImportResult {
            home_piece: (self.target == FurnitureImportTarget::Home).then_some(piece),
            catalog_item,
            contents: vec![model.content, icon],
        })
    }
}

#[derive(Debug)]
pub struct FurnitureImportResult {
    pub home_piece: Option<HomePieceOfFurniture>,
    pub catalog_item: Option<CatalogItem>,
    pub contents: Vec<OwnedImportContent>,
}

#[derive(Debug, Error)]
pub enum FurnitureImportError {
    #[error("unsupported model type {0:?}")]
    UnsupportedModel(PathBuf),
    #[error("the selected model contains no geometry")]
    EmptyModel,
    #[error("the furniture wizard isn't on a valid finish state")]
    InvalidState,
    #[error("can't import model: {0}")]
    Import(#[from] ImportError),
    #[error("can't access model content: {0}")]
    Io(#[from] std::io::Error),
    #[error("can't read model archive: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("can't create furniture icon: {0}")]
    Icon(#[from] image::ImageError),
    #[error("model content exceeds the bounded import package")]
    ContentLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureImportStep {
    Image,
    Attributes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LargeTextureChoice {
    Reduce,
    KeepUnchanged,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeTexturePrompt {
    pub original: (u32, u32),
    pub reduced: (u32, u32),
}

#[derive(Debug)]
pub enum TexturePrepareOutcome {
    Prepared,
    NeedsChoice(LargeTexturePrompt),
    Cancelled,
}

#[derive(Debug)]
struct PreparedTexture {
    content: OwnedImportContent,
    image: RgbaImage,
}

#[derive(Debug)]
pub struct TextureImportController {
    step: TextureImportStep,
    prepared: Option<PreparedTexture>,
    pending_large_path: Option<PathBuf>,
    pub name: String,
    pub category: String,
    pub creator: String,
    pub width: f32,
    pub height: f32,
    pub error: Option<String>,
}

impl TextureImportController {
    #[must_use]
    pub fn new(user_category: impl Into<String>) -> Self {
        Self {
            step: TextureImportStep::Image,
            prepared: None,
            pending_large_path: None,
            name: String::new(),
            category: user_category.into(),
            creator: String::new(),
            width: 0.0,
            height: 0.0,
            error: None,
        }
    }

    #[must_use]
    pub const fn step(&self) -> TextureImportStep {
        self.step
    }

    #[must_use]
    pub fn preview(&self) -> Option<&RgbaImage> {
        self.prepared.as_ref().map(|prepared| &prepared.image)
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.step == TextureImportStep::Attributes
    }

    #[must_use]
    pub fn can_go_next(&self) -> bool {
        match self.step {
            TextureImportStep::Image => self.prepared.is_some(),
            TextureImportStep::Attributes => {
                !self.name.trim().is_empty()
                    && !self.category.trim().is_empty()
                    && self.width.is_finite()
                    && self.width > 0.0
                    && self.height.is_finite()
                    && self.height > 0.0
            }
        }
    }

    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.step = TextureImportStep::Image;
        true
    }

    pub fn go_next(&mut self) -> bool {
        if self.step != TextureImportStep::Image || !self.can_go_next() {
            return false;
        }
        self.step = TextureImportStep::Attributes;
        true
    }

    pub fn choose_image(
        &mut self,
        path: impl AsRef<Path>,
        metric: bool,
    ) -> Result<TexturePrepareOutcome, TextureImportError> {
        let path = path.as_ref();
        let bytes = fs::read(path)?;
        let image = image::load_from_memory(&bytes)?;
        let (width, height) = image.dimensions();
        if u64::from(width) * u64::from(height) > LARGE_TEXTURE_PIXEL_THRESHOLD {
            let reduced = reduced_texture_dimensions(width, height);
            self.pending_large_path = Some(path.to_owned());
            return Ok(TexturePrepareOutcome::NeedsChoice(LargeTexturePrompt {
                original: (width, height),
                reduced,
            }));
        }
        self.install_image(path, image, metric, false)?;
        Ok(TexturePrepareOutcome::Prepared)
    }

    pub fn resolve_large_image(
        &mut self,
        choice: LargeTextureChoice,
        metric: bool,
    ) -> Result<TexturePrepareOutcome, TextureImportError> {
        let path = self
            .pending_large_path
            .take()
            .ok_or(TextureImportError::NoPendingLargeImage)?;
        if choice == LargeTextureChoice::Cancel {
            return Ok(TexturePrepareOutcome::Cancelled);
        }
        let image = image::open(&path)?;
        self.install_image(&path, image, metric, choice == LargeTextureChoice::Reduce)?;
        Ok(TexturePrepareOutcome::Prepared)
    }

    fn install_image(
        &mut self,
        path: &Path,
        mut image: DynamicImage,
        metric: bool,
        reduce: bool,
    ) -> Result<(), TextureImportError> {
        if reduce {
            let (width, height) = image.dimensions();
            let (reduced_width, reduced_height) = reduced_texture_dimensions(width, height);
            image = image.resize_exact(reduced_width, reduced_height, FilterType::CatmullRom);
        }
        let rgba = image.to_rgba8();
        let mut temporary = Builder::new()
            .prefix("texture-")
            .suffix(".png")
            .tempfile()?;
        DynamicImage::ImageRgba8(rgba.clone())
            .write_to(temporary.as_file_mut(), ImageFormat::Png)?;
        temporary.as_file_mut().flush()?;
        let locator = temporary.path().to_string_lossy().into_owned();
        let content = OwnedImportContent {
            source: ContentRef::file(temporary.path()),
            locator,
            temporary_file: temporary,
            archive_entry: None,
        };
        self.name = presentation_name(path);
        self.creator.clear();
        self.width = if metric {
            DEFAULT_TEXTURE_WIDTH_CM
        } else {
            DEFAULT_TEXTURE_WIDTH_INCH_CM
        };
        self.height = self.width / rgba.width() as f32 * rgba.height() as f32;
        self.prepared = Some(PreparedTexture {
            content,
            image: rgba,
        });
        self.error = None;
        Ok(())
    }

    pub fn set_width(&mut self, width: f32) {
        let width = finite_dimension(width);
        let ratio = width / self.width.max(MIN_DIMENSION_CM);
        self.width = width;
        self.height = finite_dimension(self.height * ratio);
    }

    pub fn set_height(&mut self, height: f32) {
        let height = finite_dimension(height);
        let ratio = height / self.height.max(MIN_DIMENSION_CM);
        self.height = height;
        self.width = finite_dimension(self.width * ratio);
    }

    pub fn finish(mut self, index: usize) -> Result<TextureImportResult, TextureImportError> {
        if self.step != TextureImportStep::Attributes || !self.can_go_next() {
            return Err(TextureImportError::InvalidState);
        }
        let prepared = self
            .prepared
            .take()
            .ok_or(TextureImportError::InvalidState)?;
        let texture = CatalogTexture {
            index,
            id: None,
            name: self.name.trim().to_owned(),
            category: self.category.trim().to_owned(),
            image: content_from_owned(&prepared.content, false),
            width: self.width,
            height: self.height,
            creator: nonempty(&self.creator),
        };
        Ok(TextureImportResult {
            texture,
            content: prepared.content,
        })
    }
}

#[derive(Debug)]
pub struct TextureImportResult {
    pub texture: CatalogTexture,
    pub content: OwnedImportContent,
}

#[derive(Debug, Error)]
pub enum TextureImportError {
    #[error("can't access texture image: {0}")]
    Io(#[from] std::io::Error),
    #[error("the selected file isn't a supported image: {0}")]
    Image(#[from] image::ImageError),
    #[error("there is no pending large texture image choice")]
    NoPendingLargeImage,
    #[error("the texture wizard isn't on a valid finish state")]
    InvalidState,
}

#[derive(Debug, Default)]
pub struct UserCatalogEntries {
    pub furniture: Vec<CatalogItem>,
    pub textures: Vec<CatalogTexture>,
    pub furniture_provenance: BTreeMap<String, AssetProvenance>,
    pub texture_provenance: BTreeMap<String, AssetProvenance>,
}

#[derive(Debug, Error)]
pub enum UserCatalogPersistenceError {
    #[error(transparent)]
    Mutation(#[from] FileMutationError),
    #[error("can't persist user catalog preferences: {0}")]
    Preferences(#[from] sh3d_catalog::PreferencesError),
    #[error("catalog content isn't backed by a local file")]
    UnsupportedContent,
    #[error("can't encode catalog Asset Provenance: {0}")]
    Provenance(#[from] serde_json::Error),
}

pub fn persist_user_furniture(
    paths: &FileUserPreferencesPaths,
    preferences: &PortablePreferences,
    item: &CatalogItem,
) -> Result<(CatalogItem, PortablePreferences), UserCatalogPersistenceError> {
    persist_user_furniture_with_provenance(paths, preferences, item, None)
}

pub fn persist_user_furniture_with_provenance(
    paths: &FileUserPreferencesPaths,
    preferences: &PortablePreferences,
    item: &CatalogItem,
    provenance: Option<&AssetProvenance>,
) -> Result<(CatalogItem, PortablePreferences), UserCatalogPersistenceError> {
    let mut preferences = preferences.clone();
    let index = next_preference_index(&preferences, "furnitureName#");
    let mutator = FileUserPreferencesMutator::new(paths.clone())?;
    let icon = install_catalog_content(
        &mutator,
        &mut preferences,
        UserPreferenceKey::FurnitureIcon,
        index,
        &item.icon,
    )?;
    let model = install_catalog_content(
        &mutator,
        &mut preferences,
        UserPreferenceKey::FurnitureModel,
        index,
        &item.model,
    )?;
    insert_furniture_preferences(&mut preferences, index, item);
    if let Some(provenance) = provenance {
        preferences.insert(
            format!("furnitureAssetProvenance#{index}"),
            serde_json::to_string(provenance)?,
        );
    }
    preferences.write_folder_atomic(&paths.preferences_folder)?;
    let mut stored = item.clone();
    stored.icon = stored_content(&icon, false);
    stored.model = stored_content(&model, true);
    Ok((stored, preferences))
}

pub fn persist_user_texture(
    paths: &FileUserPreferencesPaths,
    preferences: &PortablePreferences,
    texture: &CatalogTexture,
) -> Result<(CatalogTexture, PortablePreferences), UserCatalogPersistenceError> {
    persist_user_texture_with_provenance(paths, preferences, texture, None)
}

pub fn persist_user_texture_with_provenance(
    paths: &FileUserPreferencesPaths,
    preferences: &PortablePreferences,
    texture: &CatalogTexture,
    provenance: Option<&AssetProvenance>,
) -> Result<(CatalogTexture, PortablePreferences), UserCatalogPersistenceError> {
    let mut preferences = preferences.clone();
    let index = next_preference_index(&preferences, "textureName#");
    let mutator = FileUserPreferencesMutator::new(paths.clone())?;
    let image = install_catalog_content(
        &mutator,
        &mut preferences,
        UserPreferenceKey::TextureImage,
        index,
        &texture.image,
    )?;
    preferences.insert(format!("textureName#{index}"), &texture.name);
    preferences.insert(format!("textureCategory#{index}"), &texture.category);
    preferences.insert(format!("textureWidth#{index}"), java_float(texture.width));
    preferences.insert(format!("textureHeight#{index}"), java_float(texture.height));
    insert_optional(
        &mut preferences,
        format!("textureCreator#{index}"),
        texture.creator.as_deref(),
    );
    if let Some(provenance) = provenance {
        preferences.insert(
            format!("textureAssetProvenance#{index}"),
            serde_json::to_string(provenance)?,
        );
    }
    preferences.write_folder_atomic(&paths.preferences_folder)?;
    let mut stored = texture.clone();
    stored.index = index;
    stored.image = stored_content(&image, false);
    Ok((stored, preferences))
}

/// Remove a catalog entry while retaining image files referenced by saved homes.
/// Java's numbered preference records must remain contiguous after deletion.
pub fn without_user_texture(
    preferences: &PortablePreferences,
    index: usize,
) -> PortablePreferences {
    let mut updated = preferences.clone();
    for (key, _) in preferences.properties() {
        if let Some((prefix, suffix)) = key.rsplit_once('#')
            && prefix.starts_with("texture")
            && suffix.parse::<usize>().is_ok_and(|number| number >= index)
        {
            updated.remove(key);
        }
    }
    for (key, value) in preferences.properties() {
        if let Some((prefix, suffix)) = key.rsplit_once('#')
            && prefix.starts_with("texture")
            && let Ok(number) = suffix.parse::<usize>()
            && number > index
        {
            updated.insert(format!("{prefix}#{}", number - 1), value);
        }
    }
    updated
}

pub fn load_user_catalog(
    preferences: &PortablePreferences,
    preferences_folder: &Path,
) -> UserCatalogEntries {
    let mut entries = UserCatalogEntries::default();
    for index in 1.. {
        let Some(name) = preferences.get(&format!("furnitureName#{index}")) else {
            break;
        };
        let Some(icon) = preferences
            .get(&format!("furnitureIcon#{index}"))
            .and_then(|value| preference_content(value, preferences_folder, false))
        else {
            continue;
        };
        let Some(model) = preferences
            .get(&format!("furnitureModel#{index}"))
            .and_then(|value| preference_content(value, preferences_folder, true))
        else {
            continue;
        };
        let rotation = parse_rotation(
            preferences
                .get(&format!("furnitureModelRotation#{index}"))
                .unwrap_or("1 0 0 0 1 0 0 0 1"),
        );
        let flags = parse_or(
            preferences.get(&format!("furnitureModelFlags#{index}")),
            i32::from(java_bool(
                preferences.get(&format!("furnitureBackFaceShown#{index}")),
                false,
            )),
        );
        entries.furniture.push(CatalogItem {
            index,
            id: None,
            name: name.to_owned(),
            category: preferences
                .get(&format!("furnitureCategory#{index}"))
                .unwrap_or("")
                .to_owned(),
            description: None,
            information: None,
            tags: Vec::new(),
            creation_date: None,
            grade: None,
            width: parse_or(preferences.get(&format!("furnitureWidth#{index}")), 0.1),
            depth: parse_or(preferences.get(&format!("furnitureDepth#{index}")), 0.1),
            height: parse_or(preferences.get(&format!("furnitureHeight#{index}")), 0.1),
            elevation: parse_or(preferences.get(&format!("furnitureElevation#{index}")), 0.0),
            drop_on_top_elevation_ratio: 1.0,
            movable: java_bool(preferences.get(&format!("furnitureMovable#{index}")), false),
            door_or_window: java_bool(
                preferences.get(&format!("furnitureDoorOrWindow#{index}")),
                false,
            ),
            door_or_window_properties: None,
            light_properties: None,
            shelf_properties: None,
            staircase_cut_out_shape: preferences
                .get(&format!("furnitureStaircaseCutOutShape#{index}"))
                .map(str::to_owned),
            icon,
            plan_icon: None,
            model,
            model_size: preferences
                .get(&format!("furnitureModelSize#{index}"))
                .and_then(|value| value.parse().ok()),
            multi_part_model: true,
            model_rotation: Some(ModelRotation(rotation)),
            model_transformation_presets: Vec::new(),
            model_flags: ModelFlags(flags),
            creator: preferences
                .get(&format!("furnitureCreator#{index}"))
                .map(str::to_owned),
            license: None,
            color: preferences
                .get(&format!("furnitureColor#{index}"))
                .and_then(|value| value.parse().ok()),
            icon_yaw: parse_or(preferences.get(&format!("furnitureIconYaw#{index}")), 0.0),
            icon_pitch: parse_or(
                preferences.get(&format!("furnitureIconPitch#{index}")),
                -std::f32::consts::PI / 16.0,
            ),
            icon_scale: parse_or(preferences.get(&format!("furnitureIconScale#{index}")), 1.0),
            proportional: java_bool(
                preferences.get(&format!("furnitureProportional#{index}")),
                true,
            ),
            resizable: true,
            deformable: true,
            texturable: true,
            horizontally_rotatable: true,
            price: None,
            value_added_tax_percentage: None,
            currency: None,
        });
        if let Some(encoded) = preferences.get(&format!("furnitureAssetProvenance#{index}"))
            && let Ok(provenance) = serde_json::from_str(encoded)
        {
            let resource = entries.furniture.last().unwrap().model.resource.clone();
            entries.furniture_provenance.insert(resource, provenance);
        }
    }
    for index in 1.. {
        let Some(name) = preferences.get(&format!("textureName#{index}")) else {
            break;
        };
        let Some(image) = preferences
            .get(&format!("textureImage#{index}"))
            .and_then(|value| preference_content(value, preferences_folder, false))
        else {
            continue;
        };
        entries.textures.push(CatalogTexture {
            index,
            id: None,
            name: name.to_owned(),
            category: preferences
                .get(&format!("textureCategory#{index}"))
                .unwrap_or("")
                .to_owned(),
            image,
            width: parse_or(preferences.get(&format!("textureWidth#{index}")), 0.1),
            height: parse_or(preferences.get(&format!("textureHeight#{index}")), 0.1),
            creator: preferences
                .get(&format!("textureCreator#{index}"))
                .map(str::to_owned),
        });
        if let Some(encoded) = preferences.get(&format!("textureAssetProvenance#{index}"))
            && let Ok(provenance) = serde_json::from_str(encoded)
        {
            let resource = entries.textures.last().unwrap().image.resource.clone();
            entries.texture_provenance.insert(resource, provenance);
        }
    }
    entries
}

fn prepare_model(path: &Path) -> Result<PreparedModel, FurnitureImportError> {
    let extension = extension(path);
    let options = ImportOptions::default();
    if matches!(extension.as_str(), "zip" | "kmz") {
        let bytes = fs::read(path)?;
        let (entry, imported) = import_first_archive_model(&bytes, &options)?;
        let mut temporary = Builder::new()
            .prefix("furniture-model-")
            .suffix(".zip")
            .tempfile()?;
        temporary.write_all(&bytes)?;
        temporary.flush()?;
        let locator = format!(
            "jar:file:{}!/{}",
            temporary.path().display(),
            entry.replace('\\', "/")
        );
        let content = OwnedImportContent {
            source: ContentRef::archive_entry(temporary.path(), &entry),
            locator,
            temporary_file: temporary,
            archive_entry: Some(entry),
        };
        return Ok(PreparedModel {
            content,
            palette: PreviewPalette::from_model(&imported),
            imported,
        });
    }
    let imported = match extension.as_str() {
        "obj" => import_obj_path(path, &options)?,
        "dae" => import_dae_path(path, &options)?,
        "3ds" => import_3ds_path(path, &options)?,
        "lws" => import_lws_path(path, &options)?,
        _ => return Err(FurnitureImportError::UnsupportedModel(path.to_owned())),
    };
    let selected = path
        .file_name()
        .ok_or_else(|| FurnitureImportError::UnsupportedModel(path.to_owned()))?
        .to_string_lossy()
        .into_owned();
    let temporary = pack_model_directory(path)?;
    let locator = format!(
        "jar:file:{}!/{}",
        temporary.path().display(),
        selected.replace('\\', "/")
    );
    let content = OwnedImportContent {
        source: ContentRef::archive_entry(temporary.path(), &selected),
        locator,
        temporary_file: temporary,
        archive_entry: Some(selected),
    };
    Ok(PreparedModel {
        content,
        palette: PreviewPalette::from_model(&imported),
        imported,
    })
}

fn import_first_archive_model(
    bytes: &[u8],
    options: &ImportOptions,
) -> Result<(String, ImportedModel), FurnitureImportError> {
    let mut archive = ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if !entry.is_dir() {
            names.push(entry.name().to_owned());
        }
    }
    drop(archive);
    for name in names {
        let imported = match extension(Path::new(&name)).as_str() {
            "obj" => import_obj_archive_bytes(bytes, Some(&name), options),
            "dae" => import_dae_archive_bytes(bytes, Some(&name), options),
            "3ds" => import_3ds_archive_bytes(bytes, Some(&name), options),
            "lws" => import_lws_archive_bytes(bytes, Some(&name), options),
            _ => continue,
        };
        if let Ok(imported) = imported
            && imported.bounds.is_some()
        {
            return Ok((name, imported));
        }
    }
    Err(FurnitureImportError::EmptyModel)
}

fn pack_model_directory(path: &Path) -> Result<NamedTempFile, FurnitureImportError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut files = Vec::new();
    collect_regular_files(parent, parent, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let total_size = files.iter().try_fold(0_u64, |total, (_, path)| {
        fs::metadata(path)
            .ok()
            .and_then(|metadata| total.checked_add(metadata.len()))
    });
    if files.len() > MAX_PACKED_MODEL_ENTRIES
        || total_size.is_none_or(|total| total > MAX_PACKED_MODEL_BYTES)
    {
        return Err(FurnitureImportError::ContentLimit);
    }
    let mut temporary = Builder::new()
        .prefix("furniture-model-")
        .suffix(".zip")
        .tempfile()?;
    {
        let mut writer = zip::ZipWriter::new(temporary.as_file_mut());
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);
        for (name, source) in files {
            writer.start_file(name, options)?;
            let mut input = File::open(source)?;
            std::io::copy(&mut input, &mut writer)?;
        }
        writer.finish()?;
    }
    temporary.as_file_mut().flush()?;
    Ok(temporary)
}

fn collect_regular_files(
    root: &Path,
    directory: &Path,
    output: &mut Vec<(String, PathBuf)>,
) -> Result<(), FurnitureImportError> {
    let mut entries = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let metadata = entry.file_type()?;
        if metadata.is_symlink() {
            continue;
        }
        let path = entry.path();
        if metadata.is_dir() {
            collect_regular_files(root, &path, output)?;
        } else if metadata.is_file() {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !relative.is_empty() {
                output.push((relative, path));
            }
        }
        if output.len() > MAX_PACKED_MODEL_ENTRIES {
            return Err(FurnitureImportError::ContentLimit);
        }
    }
    Ok(())
}

fn prepare_furniture_icon(
    model: &ImportedModel,
    palette: &PreviewPalette,
    model_rotation: [[f32; 3]; 3],
    yaw: f32,
    pitch: f32,
    scale: f32,
    color: Option<u32>,
) -> Result<OwnedImportContent, FurnitureImportError> {
    let image = render_furniture_icon(model, palette, model_rotation, yaw, pitch, scale, color);
    let mut temporary = Builder::new()
        .prefix("furniture-icon-")
        .suffix(".png")
        .tempfile()?;
    DynamicImage::ImageRgba8(image).write_to(temporary.as_file_mut(), ImageFormat::Png)?;
    temporary.as_file_mut().flush()?;
    let locator = temporary.path().to_string_lossy().into_owned();
    Ok(OwnedImportContent {
        source: ContentRef::file(temporary.path()),
        locator,
        temporary_file: temporary,
        archive_entry: None,
    })
}

fn render_furniture_icon(
    model: &ImportedModel,
    palette: &PreviewPalette,
    model_rotation: [[f32; 3]; 3],
    yaw: f32,
    pitch: f32,
    scale: f32,
    color: Option<u32>,
) -> RgbaImage {
    let view = multiply_matrix(rotation_x(pitch.to_degrees()), rotation_y(yaw.to_degrees()));
    let transform = multiply_matrix(view, model_rotation);

    let mut bounds: Option<([f32; 2], [f32; 2])> = None;
    for shape in visible_shapes(model) {
        let ImportedGeometry::Triangles(mesh) = &shape.geometry else {
            continue;
        };
        for vertex in &mesh.vertices {
            let position = vertex.position;
            let point = transform_point(transform, [position.x, position.y, position.z]);
            let (minimum, maximum) =
                bounds.get_or_insert(([point[0], point[1]], [point[0], point[1]]));
            minimum[0] = minimum[0].min(point[0]);
            minimum[1] = minimum[1].min(point[1]);
            maximum[0] = maximum[0].max(point[0]);
            maximum[1] = maximum[1].max(point[1]);
        }
    }

    let mut image = RgbaImage::from_pixel(ICON_EDGE, ICON_EDGE, Rgba([245, 245, 245, 0]));
    let Some((minimum, maximum)) = bounds else {
        return image;
    };
    let extent = (maximum[0] - minimum[0])
        .max(maximum[1] - minimum[1])
        .max(0.001);
    let half = ICON_EDGE as f32 / 2.0;
    let draw_scale = (ICON_EDGE as f32 - 24.0) / extent * scale.clamp(0.1, 5.0);
    let center = [
        (minimum[0] + maximum[0]) * 0.5,
        (minimum[1] + maximum[1]) * 0.5,
    ];
    let project = |position: Vec3| {
        let point = transform_point(transform, [position.x, position.y, position.z]);
        [
            half + (point[0] - center[0]) * draw_scale,
            // Screen rows grow downwards while the model's Y grows upwards.
            half - (point[1] - center[1]) * draw_scale,
            point[2],
        ]
    };

    let tint = color.map(|color| {
        [
            ((color >> 16) & 0xFF) as f32 / 255.0,
            ((color >> 8) & 0xFF) as f32 / 255.0,
            (color & 0xFF) as f32 / 255.0,
        ]
    });
    let mut depth = vec![f32::NEG_INFINITY; (ICON_EDGE * ICON_EDGE) as usize];
    for shape in visible_shapes(model) {
        let ImportedGeometry::Triangles(mesh) = &shape.geometry else {
            continue;
        };
        let material = palette.material(&shape.material);
        if material.is_invisible() {
            continue;
        }
        for triangle in mesh.indices.chunks_exact(3) {
            let corners: [_; 3] =
                std::array::from_fn(|corner| mesh.vertices[triangle[corner] as usize]);
            let screen = corners.map(|vertex| project(vertex.position));
            rasterize_triangle(
                &mut image, &mut depth, screen, corners, transform, material, tint,
            );
        }
    }
    image
}

/// Fills one projected triangle, shading each covered pixel from the material
/// and depth-testing so nearer surfaces win.
///
/// The projection is orthographic, so barycentric interpolation of depth and
/// texture coordinates is exact and no perspective divide is needed.
fn rasterize_triangle(
    image: &mut RgbaImage,
    depth: &mut [f32],
    screen: [[f32; 3]; 3],
    corners: [MeshVertex; 3],
    transform: [[f32; 3]; 3],
    material: &PreviewMaterial,
    tint: Option<[f32; 3]>,
) {
    let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    let area = edge(screen[0], screen[1], screen[2][0], screen[2][1]);
    if area.abs() < 1e-6 {
        return;
    }
    let limit = ICON_EDGE as f32 - 1.0;
    let min_x = screen
        .iter()
        .fold(f32::INFINITY, |value, point| value.min(point[0]));
    let max_x = screen
        .iter()
        .fold(f32::NEG_INFINITY, |value, point| value.max(point[0]));
    let min_y = screen
        .iter()
        .fold(f32::INFINITY, |value, point| value.min(point[1]));
    let max_y = screen
        .iter()
        .fold(f32::NEG_INFINITY, |value, point| value.max(point[1]));
    if max_x < 0.0 || max_y < 0.0 || min_x > limit || min_y > limit {
        return;
    }
    // A face normal covers meshes whose vertex normals are missing or
    // degenerate, which is common in marketplace exports.
    let face_normal = face_normal(corners, transform);

    for y in min_y.max(0.0).floor() as u32..=max_y.min(limit).ceil() as u32 {
        for x in min_x.max(0.0).floor() as u32..=max_x.min(limit).ceil() as u32 {
            let (sample_x, sample_y) = (x as f32 + 0.5, y as f32 + 0.5);
            let weights = [
                edge(screen[1], screen[2], sample_x, sample_y) / area,
                edge(screen[2], screen[0], sample_x, sample_y) / area,
                edge(screen[0], screen[1], sample_x, sample_y) / area,
            ];
            if weights.iter().any(|weight| *weight < 0.0) {
                continue;
            }
            let z = (0..3)
                .map(|corner| weights[corner] * screen[corner][2])
                .sum();
            let pixel = (y * ICON_EDGE + x) as usize;
            if z <= depth[pixel] {
                continue;
            }
            depth[pixel] = z;

            let mut normal = Vec3::ZERO;
            let mut coordinate = Vec2::ZERO;
            let mut textured = true;
            for corner in 0..3 {
                normal += corners[corner].normal * weights[corner];
                match corners[corner].texture_coordinate {
                    Some(value) => coordinate += value * weights[corner],
                    None => textured = false,
                }
            }
            let normal = transform_normal(transform, normal).unwrap_or(face_normal);
            let base = tint.unwrap_or_else(|| material.base_color(textured.then_some(coordinate)));
            let shade = surface_shade(normal);
            image.put_pixel(
                x,
                y,
                Rgba([
                    channel(base[0] * shade),
                    channel(base[1] * shade),
                    channel(base[2] * shade),
                    255,
                ]),
            );
        }
    }
}

/// The geometric normal of a triangle, used when vertex normals are unusable.
fn face_normal(corners: [MeshVertex; 3], transform: [[f32; 3]; 3]) -> Vec3 {
    let point = |vertex: MeshVertex| {
        let position = vertex.position;
        Vec3::from(transform_point(
            transform,
            [position.x, position.y, position.z],
        ))
    };
    let (a, b, c) = (point(corners[0]), point(corners[1]), point(corners[2]));
    (b - a).cross(c - a).normalize_or(Vec3::Z)
}

fn transform_normal(transform: [[f32; 3]; 3], normal: Vec3) -> Option<Vec3> {
    if normal.length_squared() < 1e-8 {
        return None;
    }
    // The transform is a rotation, so it carries normals without an inverse
    // transpose.
    let rotated = Vec3::from(transform_point(transform, [normal.x, normal.y, normal.z]));
    (rotated.length_squared() > 1e-8).then(|| rotated.normalize())
}

/// Lambert shading from a key light over the viewer's shoulder, plus fill.
///
/// Shading is two-sided because imported meshes routinely disagree about
/// winding, and a one-sided model would render as the black silhouette this
/// preview exists to avoid.
fn surface_shade(normal: Vec3) -> f32 {
    const AMBIENT: f32 = 0.34;
    let facing = if normal.z < 0.0 { -normal } else { normal };
    let key = Vec3::new(-0.35, 0.5, 0.79).normalize();
    let fill = Vec3::new(0.5, 0.1, 0.86).normalize();
    let lit = 0.55 * facing.dot(key).max(0.0) + 0.2 * facing.dot(fill).max(0.0);
    (AMBIENT + lit).clamp(0.0, 1.0)
}

fn channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn visible_shapes(model: &ImportedModel) -> impl Iterator<Item = &ImportedShape> {
    model.groups.iter().flat_map(|group| &group.shapes)
}

/// The appearance the icon rasteriser samples, resolved once when a model is
/// loaded because decoding a marketplace texture on every preview frame would
/// stall the wizard.
#[derive(Clone, Debug, Default)]
pub struct PreviewPalette {
    materials: BTreeMap<String, PreviewMaterial>,
}

impl PreviewPalette {
    fn from_model(model: &ImportedModel) -> Self {
        let materials = model
            .materials
            .iter()
            .map(|material| {
                let texture = material.diffuse_map.as_ref().and_then(|map| {
                    let decoded = image::load_from_memory(&map.bytes).ok()?;
                    Some(
                        decoded
                            .thumbnail(PREVIEW_TEXTURE_EDGE, PREVIEW_TEXTURE_EDGE)
                            .to_rgba8(),
                    )
                });
                (
                    material.name.clone(),
                    PreviewMaterial {
                        diffuse: material.diffuse,
                        opacity: material.opacity,
                        texture,
                    },
                )
            })
            .collect();
        Self { materials }
    }

    fn material(&self, name: &str) -> &PreviewMaterial {
        self.materials
            .get(name)
            .unwrap_or(&DEFAULT_PREVIEW_MATERIAL)
    }
}

static DEFAULT_PREVIEW_MATERIAL: PreviewMaterial = PreviewMaterial {
    diffuse: [0.72, 0.71, 0.68],
    opacity: 1.0,
    texture: None,
};

#[derive(Clone, Debug)]
struct PreviewMaterial {
    diffuse: [f32; 3],
    opacity: f32,
    texture: Option<RgbaImage>,
}

impl PreviewMaterial {
    /// Whether the surface is too faint to be worth drawing. Glass and other
    /// translucent materials are otherwise drawn solid, since sorting
    /// transparency in a 128-pixel icon buys nothing.
    fn is_invisible(&self) -> bool {
        self.opacity < 0.15
    }

    fn base_color(&self, coordinate: Option<Vec2>) -> [f32; 3] {
        let (Some(texture), Some(coordinate)) = (self.texture.as_ref(), coordinate) else {
            return self.diffuse;
        };
        let wrap = |value: f32, size: u32| {
            let scaled = (value.rem_euclid(1.0) * size as f32) as u32;
            scaled.min(size.saturating_sub(1))
        };
        // Model formats put V at the bottom of the image, decoders at the top.
        let pixel = texture.get_pixel(
            wrap(coordinate.x, texture.width()),
            wrap(1.0 - coordinate.y, texture.height()),
        );
        std::array::from_fn(|channel| self.diffuse[channel] * f32::from(pixel[channel]) / 255.0)
    }
}

fn content_from_owned(content: &OwnedImportContent, multi_part: bool) -> CatalogContent {
    let locator = content.archive_entry.as_ref().map_or_else(
        || CatalogContentLocator::SourceFile(content.backing_path().to_owned()),
        |entry| CatalogContentLocator::ArchiveEntry {
            archive_path: content.backing_path().to_owned(),
            entry: entry.clone(),
        },
    );
    CatalogContent {
        resource: content.locator.clone(),
        source_path: (content.archive_entry.is_none()).then(|| content.backing_path().to_owned()),
        locator,
        digest_base64: None,
        digest: None,
        multi_part,
    }
}

pub fn catalog_content_entries(
    content: &CatalogContent,
) -> Result<Vec<ImportContentEntry>, FurnitureImportError> {
    match &content.locator {
        CatalogContentLocator::ArchiveEntry {
            archive_path,
            entry,
        } => {
            // SH3F properties use archive-relative names, while the Home Model
            // uses a full jar URL. Manifest identities must use that same URL.
            let locator = sh3d_content::jar_entry_url(archive_path, entry)
                .map_err(|_| FurnitureImportError::InvalidState)?;
            let mut entries = archive_content_entries(archive_path, entry, &locator)?;
            // Match the content writer's scope: a multipart library model owns
            // its containing directory, not every furniture in the SH3F.
            let directory = entry
                .rsplit_once('/')
                .map(|(parent, _)| format!("{parent}/"));
            entries.retain(|part| {
                part.selected
                    || (content.multi_part
                        && directory
                            .as_ref()
                            .is_some_and(|prefix| part.name.starts_with(prefix)))
            });
            Ok(entries)
        }
        CatalogContentLocator::SourceFile(path) => Ok(vec![ImportContentEntry {
            locator: content.resource.clone(),
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned()),
            bytes: fs::read(path)?,
            selected: true,
        }]),
        CatalogContentLocator::Url(_) => Err(FurnitureImportError::UnsupportedModel(
            PathBuf::from(&content.resource),
        )),
    }
}

fn archive_content_entries(
    path: &Path,
    selected: &str,
    selected_locator: &str,
) -> Result<Vec<ImportContentEntry>, FurnitureImportError> {
    let mut archive = ZipArchive::new(File::open(path)?)?;
    if archive.len() > MAX_PACKED_MODEL_ENTRIES {
        return Err(FurnitureImportError::ContentLimit);
    }
    let locator_prefix = selected_locator
        .rsplit_once("!/")
        .map(|(prefix, _)| format!("{prefix}!/"));
    let normalized_selected = selected.replace('\\', "/");
    let mut total = 0_u64;
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        total = total.saturating_add(entry.size());
        if total > MAX_PACKED_MODEL_BYTES {
            return Err(FurnitureImportError::ContentLimit);
        }
        let name = entry.name().replace('\\', "/");
        let mut bytes = Vec::with_capacity(entry.size().try_into().unwrap_or(0));
        std::io::Read::read_to_end(&mut entry, &mut bytes)?;
        let locator = locator_prefix
            .as_ref()
            .map_or_else(|| name.clone(), |prefix| format!("{prefix}{name}"));
        entries.push(ImportContentEntry {
            locator,
            selected: name == normalized_selected,
            name,
            bytes,
        });
    }
    if !entries.iter().any(|entry| entry.selected) {
        return Err(FurnitureImportError::InvalidState);
    }
    Ok(entries)
}

fn install_catalog_content(
    mutator: &FileUserPreferencesMutator,
    preferences: &mut PortablePreferences,
    key: UserPreferenceKey,
    index: usize,
    content: &CatalogContent,
) -> Result<ImportedAssetOutcome, UserCatalogPersistenceError> {
    let (path, entry) = match &content.locator {
        CatalogContentLocator::SourceFile(path) => (path.as_path(), None),
        CatalogContentLocator::ArchiveEntry {
            archive_path,
            entry,
        } => (archive_path.as_path(), Some(entry.as_str())),
        CatalogContentLocator::Url(_) => {
            return Err(UserCatalogPersistenceError::UnsupportedContent);
        }
    };
    Ok(mutator.install_preference_asset(preferences, key, index, path, entry)?)
}

fn stored_content(outcome: &ImportedAssetOutcome, multi_part: bool) -> CatalogContent {
    let locator = if let Some((_, entry)) = outcome.stored_value.split_once("!/") {
        CatalogContentLocator::ArchiveEntry {
            archive_path: outcome.asset_path.clone(),
            entry: entry.to_owned(),
        }
    } else {
        CatalogContentLocator::SourceFile(outcome.asset_path.clone())
    };
    CatalogContent {
        resource: outcome.stored_value.clone(),
        source_path: matches!(locator, CatalogContentLocator::SourceFile(_))
            .then(|| outcome.asset_path.clone()),
        locator,
        digest_base64: None,
        digest: None,
        multi_part,
    }
}

fn insert_furniture_preferences(
    preferences: &mut PortablePreferences,
    index: usize,
    item: &CatalogItem,
) {
    preferences.insert(format!("furnitureName#{index}"), &item.name);
    preferences.insert(format!("furnitureCategory#{index}"), &item.category);
    preferences.insert(format!("furnitureWidth#{index}"), java_float(item.width));
    preferences.insert(format!("furnitureDepth#{index}"), java_float(item.depth));
    preferences.insert(format!("furnitureHeight#{index}"), java_float(item.height));
    preferences.insert(
        format!("furnitureElevation#{index}"),
        java_float(item.elevation),
    );
    preferences.insert(
        format!("furnitureMovable#{index}"),
        item.movable.to_string(),
    );
    preferences.insert(
        format!("furnitureDoorOrWindow#{index}"),
        item.door_or_window.to_string(),
    );
    insert_optional(
        preferences,
        format!("furnitureStaircaseCutOutShape#{index}"),
        item.staircase_cut_out_shape.as_deref(),
    );
    insert_optional(
        preferences,
        format!("furnitureColor#{index}"),
        item.color.map(|color| color.to_string()).as_deref(),
    );
    let rotation = item
        .model_rotation
        .unwrap_or(ModelRotation(identity_rotation()))
        .0;
    preferences.insert(
        format!("furnitureModelRotation#{index}"),
        rotation
            .into_iter()
            .flatten()
            .map(java_float)
            .collect::<Vec<_>>()
            .join(" "),
    );
    preferences.insert(
        format!("furnitureModelFlags#{index}"),
        item.model_flags.0.to_string(),
    );
    preferences.insert(
        format!("furnitureBackFaceShown#{index}"),
        item.model_flags
            .contains(ModelFlags::SHOW_BACK_FACE)
            .to_string(),
    );
    insert_optional(
        preferences,
        format!("furnitureModelSize#{index}"),
        item.model_size.map(|size| size.to_string()).as_deref(),
    );
    insert_optional(
        preferences,
        format!("furnitureCreator#{index}"),
        item.creator.as_deref(),
    );
    preferences.insert(
        format!("furnitureIconYaw#{index}"),
        java_float(item.icon_yaw),
    );
    preferences.insert(
        format!("furnitureIconPitch#{index}"),
        java_float(item.icon_pitch),
    );
    preferences.insert(
        format!("furnitureIconScale#{index}"),
        java_float(item.icon_scale),
    );
    preferences.insert(
        format!("furnitureProportional#{index}"),
        item.proportional.to_string(),
    );
}

fn preference_content(
    value: &str,
    preferences_folder: &Path,
    multi_part: bool,
) -> Option<CatalogContent> {
    let (locator, source_path) = if let Some(rest) = value.strip_prefix("jar:file:") {
        let (archive, entry) = rest.split_once("!/")?;
        let archive = resolve_preference_path(archive, preferences_folder);
        (
            CatalogContentLocator::ArchiveEntry {
                archive_path: archive,
                entry: entry.to_owned(),
            },
            None,
        )
    } else {
        let path = value.strip_prefix("file:")?;
        let path = resolve_preference_path(path, preferences_folder);
        (CatalogContentLocator::SourceFile(path.clone()), Some(path))
    };
    Some(CatalogContent {
        resource: value.to_owned(),
        source_path,
        locator,
        digest_base64: None,
        digest: None,
        multi_part,
    })
}

fn resolve_preference_path(value: &str, preferences_folder: &Path) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        preferences_folder.join(path)
    }
}

fn next_preference_index(preferences: &PortablePreferences, prefix: &str) -> usize {
    (1..)
        .find(|index| preferences.get(&format!("{prefix}{index}")).is_none())
        .expect("a finite preferences map always has a free index")
}

fn insert_optional(preferences: &mut PortablePreferences, key: String, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        preferences.insert(key, value);
    } else {
        preferences.remove(&key);
    }
}

fn presentation_name(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".to_owned())
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn finite_dimension(value: f32) -> f32 {
    if value.is_finite() {
        value.max(MIN_DIMENSION_CM)
    } else {
        MIN_DIMENSION_CM
    }
}

fn reduced_texture_dimensions(width: u32, height: u32) -> (u32, u32) {
    let ratio = width as f64 / height.max(1) as f64;
    let factor = if !(0.5..=2.0).contains(&ratio) {
        (REDUCED_TEXTURE_MAX_PIXELS as f64 / (u64::from(width) * u64::from(height)) as f64).sqrt()
    } else if ratio < 1.0 {
        f64::from(TEXTURE_PREVIEW_MAX_SIZE) / f64::from(height)
    } else {
        f64::from(TEXTURE_PREVIEW_MAX_SIZE) / f64::from(width)
    };
    (
        (f64::from(width) * factor).round().max(1.0) as u32,
        (f64::from(height) * factor).round().max(1.0) as u32,
    )
}

fn identity_rotation() -> [[f32; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

fn rotation_x(degrees: f32) -> [[f32; 3]; 3] {
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();
    [[1.0, 0.0, 0.0], [0.0, cos, -sin], [0.0, sin, cos]]
}

fn rotation_y(degrees: f32) -> [[f32; 3]; 3] {
    let radians = degrees.to_radians();
    let (sin, cos) = radians.sin_cos();
    [[cos, 0.0, sin], [0.0, 1.0, 0.0], [-sin, 0.0, cos]]
}

fn multiply_matrix(left: [[f32; 3]; 3], right: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut result = [[0.0; 3]; 3];
    for row in 0..3 {
        for column in 0..3 {
            result[row][column] = (0..3)
                .map(|index| left[row][index] * right[index][column])
                .sum();
        }
    }
    result
}

fn transform_point(matrix: [[f32; 3]; 3], point: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * point[0] + row[1] * point[1] + row[2] * point[2])
}

fn transformed_box_size(matrix: [[f32; 3]; 3], size: [f32; 3]) -> [f32; 3] {
    let mut minimum = [f32::INFINITY; 3];
    let mut maximum = [f32::NEG_INFINITY; 3];
    for x in [-0.5, 0.5] {
        for y in [-0.5, 0.5] {
            for z in [-0.5, 0.5] {
                let point = transform_point(matrix, [size[0] * x, size[1] * y, size[2] * z]);
                for axis in 0..3 {
                    minimum[axis] = minimum[axis].min(point[axis]);
                    maximum[axis] = maximum[axis].max(point[axis]);
                }
            }
        }
    }
    [
        maximum[0] - minimum[0],
        maximum[1] - minimum[1],
        maximum[2] - minimum[2],
    ]
}

fn flatten_rotation(rotation: [[f32; 3]; 3]) -> [f32; 9] {
    [
        rotation[0][0],
        rotation[0][1],
        rotation[0][2],
        rotation[1][0],
        rotation[1][1],
        rotation[1][2],
        rotation[2][0],
        rotation[2][1],
        rotation[2][2],
    ]
}

fn java_float(value: f32) -> String {
    if value.abs() < 1E-6 {
        "0".to_owned()
    } else if (value - 1.0).abs() < 1E-6 {
        "1".to_owned()
    } else if (value + 1.0).abs() < 1E-6 {
        "-1".to_owned()
    } else {
        value.to_string()
    }
}

fn parse_rotation(value: &str) -> [[f32; 3]; 3] {
    let values = value
        .split_whitespace()
        .filter_map(|value| value.parse::<f32>().ok())
        .collect::<Vec<_>>();
    if values.len() != 9 || values.iter().any(|value| !value.is_finite()) {
        identity_rotation()
    } else {
        [
            [values[0], values[1], values[2]],
            [values[3], values[4], values[5]],
            [values[6], values[7], values[8]],
        ]
    }
}

fn parse_or<T: std::str::FromStr + Copy>(value: Option<&str>, default: T) -> T {
    value
        .and_then(|value| value.parse::<T>().ok())
        .unwrap_or(default)
}

fn java_bool(value: Option<&str>, default: bool) -> bool {
    value.map_or(default, |value| value.eq_ignore_ascii_case("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_texture_keeps_numbered_records_contiguous_and_preserves_other_preferences() {
        let mut preferences = PortablePreferences::new();
        preferences.insert("language", "en");
        for index in 1..=3 {
            preferences.insert(format!("textureName#{index}"), format!("Texture {index}"));
            preferences.insert(format!("textureImage#{index}"), format!("image{index}.png"));
        }
        let edited = without_user_texture(&preferences, 2);
        assert_eq!(edited.get("textureName#1"), Some("Texture 1"));
        assert_eq!(edited.get("textureName#2"), Some("Texture 3"));
        assert_eq!(edited.get("textureImage#2"), Some("image3.png"));
        assert_eq!(edited.get("textureName#3"), None);
        assert_eq!(edited.get("language"), Some("en"));
        assert_eq!(preferences.get("textureName#2"), Some("Texture 2"));
    }
    use sh3d_catalog::PreferenceDefaults;

    fn write_obj(path: &Path) {
        fs::write(
            path,
            b"o box\n\
              v 0 0 0\nv 40 0 0\nv 40 80 0\nv 0 80 0\n\
              v 0 0 20\nv 40 0 20\nv 40 80 20\nv 0 80 20\n\
              f 1 2 3\nf 1 3 4\nf 5 7 6\nf 5 8 7\n",
        )
        .unwrap();
    }

    #[test]
    fn a_dense_model_previews_as_a_shaded_surface_rather_than_a_silhouette() {
        let directory = tempfile::tempdir().unwrap();
        write_textured_cube(directory.path());
        let mut controller = FurnitureImportController::new(FurnitureImportTarget::Catalog, "User");
        controller
            .load_model(directory.path().join("cube.obj"))
            .unwrap();

        let preview = controller.preview_image().unwrap();
        let filled = preview
            .pixels()
            .filter(|pixel| pixel[3] == 255)
            .collect::<Vec<_>>();
        assert!(
            filled.len() > 1_000,
            "the cube's faces should be filled in, not traced as edges: {} pixels",
            filled.len()
        );
        assert!(
            filled
                .iter()
                .all(|pixel| pixel[1] > pixel[0] && pixel[1] > pixel[2]),
            "the base colour texture should reach the preview"
        );
        let shades = filled
            .iter()
            .map(|pixel| pixel[1])
            .collect::<std::collections::BTreeSet<_>>();
        assert!(
            shades.len() > 1,
            "faces pointing different ways should be lit differently"
        );
        assert!(
            filled.iter().any(|pixel| pixel[1] > 90),
            "a lit face should not be as dark as the old wireframe silhouette"
        );
    }

    #[test]
    fn a_colour_override_repaints_the_preview_without_flattening_its_shading() {
        let directory = tempfile::tempdir().unwrap();
        write_textured_cube(directory.path());
        let mut controller = FurnitureImportController::new(FurnitureImportTarget::Catalog, "User");
        controller
            .load_model(directory.path().join("cube.obj"))
            .unwrap();
        controller.color = Some(0xC0_20_20);

        let preview = controller.preview_image().unwrap();
        let filled = preview
            .pixels()
            .filter(|pixel| pixel[3] == 255)
            .collect::<Vec<_>>();
        assert!(!filled.is_empty());
        assert!(
            filled
                .iter()
                .all(|pixel| pixel[0] > pixel[1] && pixel[0] > pixel[2]),
            "the chosen colour should replace the texture"
        );
        let shades = filled
            .iter()
            .map(|pixel| pixel[0])
            .collect::<std::collections::BTreeSet<_>>();
        assert!(
            shades.len() > 1,
            "shading should survive the colour override"
        );
    }

    /// Writes a cube carrying normals, texture coordinates, and a green base
    /// colour map, which is the shape a downloaded model arrives in.
    fn write_textured_cube(directory: &Path) {
        image::RgbaImage::from_pixel(4, 4, Rgba([40, 200, 60, 255]))
            .save(directory.join("surface.png"))
            .unwrap();
        fs::write(
            directory.join("cube.mtl"),
            b"newmtl painted\nKd 1 1 1\nd 1\nmap_Kd surface.png\n",
        )
        .unwrap();
        fs::write(
            directory.join("cube.obj"),
            b"mtllib cube.mtl\no cube\n\
              v 0 0 0\nv 40 0 0\nv 40 40 0\nv 0 40 0\n\
              v 0 0 40\nv 40 0 40\nv 40 40 40\nv 0 40 40\n\
              vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
              vn 0 0 1\nvn 0 0 -1\nvn 1 0 0\nvn -1 0 0\nvn 0 1 0\nvn 0 -1 0\n\
              usemtl painted\n\
              f 5/1/1 6/2/1 7/3/1 8/4/1\n\
              f 2/1/2 1/2/2 4/3/2 3/4/2\n\
              f 6/1/3 2/2/3 3/3/3 7/4/3\n\
              f 1/1/4 5/2/4 8/3/4 4/4/4\n\
              f 8/1/5 7/2/5 3/3/5 4/4/5\n\
              f 1/1/6 2/2/6 6/3/6 5/4/6\n",
        )
        .unwrap();
    }

    #[test]
    fn furniture_steps_defaults_rotation_proportions_and_finish_match_java_contract() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("reading-chair.obj");
        write_obj(&path);
        let mut controller = FurnitureImportController::new(FurnitureImportTarget::Home, "User");
        assert_eq!(controller.step(), FurnitureImportStep::Model);
        assert!(!controller.can_go_next());
        controller.load_model(&path).unwrap();
        assert_eq!(controller.name, "reading-chair");
        assert_eq!(controller.category, "User");
        assert!(!controller.add_to_catalog);
        assert!(controller.can_go_next());
        assert!(controller.go_next());
        let old = (controller.width, controller.height, controller.depth);
        controller.rotate(ModelRotationAction::Right, false);
        assert!((controller.width - old.2).abs() < 0.001);
        assert!((controller.depth - old.0).abs() < 0.001);
        assert!(controller.go_next());
        let old_height = controller.height;
        controller.set_width(controller.width * 2.0);
        assert!((controller.height - old_height * 2.0).abs() < 0.001);
        controller.set_door_or_window(true);
        assert!(!controller.movable && !controller.staircase);
        assert!(controller.go_next());
        let result = controller.finish("imported", 1000).unwrap();
        assert!(result.catalog_item.is_none());
        let piece = result.home_piece.unwrap();
        assert!(piece.door_or_window);
        assert!(matches!(piece.kind, FurnitureKind::DoorOrWindow(_)));
        assert!(piece.model.is_some() && piece.icon.is_some());
        assert_eq!(result.contents.len(), 2);
    }

    #[test]
    fn catalog_target_finishes_without_home_and_persists_java_keys_and_assets() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("desk.obj");
        write_obj(&path);
        let mut controller = FurnitureImportController::new(FurnitureImportTarget::Catalog, "User");
        controller.load_model(&path).unwrap();
        controller.go_next();
        controller.go_next();
        controller.color = Some(0x12_34_56);
        controller.go_next();
        let result = controller.finish("unused", 900).unwrap();
        assert!(result.home_piece.is_none());
        let item = result.catalog_item.unwrap();
        let paths = FileUserPreferencesPaths::new(
            directory.path().join("preferences"),
            [directory.path().join("application")],
        );
        let provenance = AssetProvenance {
            source_url: Some("https://example.test/desk".to_owned()),
            ue_only: true,
            ..AssetProvenance::default()
        };
        let (stored, preferences) = persist_user_furniture_with_provenance(
            &paths,
            &PortablePreferences::new(),
            &item,
            Some(&provenance),
        )
        .unwrap();
        assert_eq!(preferences.get("furnitureName#1"), Some("desk"));
        assert_eq!(preferences.get("furnitureCategory#1"), Some("User"));
        assert_eq!(preferences.get("furnitureColor#1"), Some("1193046"));
        assert_eq!(
            preferences.get("furnitureModelRotation#1"),
            Some("1 0 0 0 1 0 0 0 1")
        );
        assert!(stored.model.source_path.is_none());
        let loaded = load_user_catalog(&preferences, &paths.preferences_folder);
        assert_eq!(loaded.furniture.len(), 1);
        assert_eq!(loaded.furniture[0].name, "desk");
        assert_eq!(loaded.furniture[0].color, Some(0x12_34_56));
        assert_eq!(
            loaded
                .furniture_provenance
                .get(&loaded.furniture[0].model.resource),
            Some(&provenance)
        );
        assert!(matches!(
            loaded.furniture[0].model.locator,
            CatalogContentLocator::ArchiveEntry { .. }
        ));
        assert_eq!(
            PortablePreferences::read_folder(&paths.preferences_folder)
                .unwrap()
                .state(&PreferenceDefaults::for_language("en_US"))
                .language,
            "en"
        );
    }

    #[test]
    fn texture_import_preserves_ratio_validates_steps_and_persists() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("blue-fabric.png");
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(40, 20, Rgba([10, 20, 200, 255])))
            .save(&path)
            .unwrap();
        let mut controller = TextureImportController::new("User");
        assert!(matches!(
            controller.choose_image(&path, true).unwrap(),
            TexturePrepareOutcome::Prepared
        ));
        assert_eq!(controller.name, "blue-fabric");
        assert!((controller.width - 20.0).abs() < 0.001);
        assert!((controller.height - 10.0).abs() < 0.001);
        controller.set_height(5.0);
        assert!((controller.width - 10.0).abs() < 0.001);
        assert!(controller.go_next());
        let result = controller.finish(1).unwrap();
        let paths = FileUserPreferencesPaths::new(
            directory.path().join("preferences"),
            [directory.path().join("application")],
        );
        let provenance = AssetProvenance {
            source_url: Some("https://example.test/fabric".to_owned()),
            ..AssetProvenance::default()
        };
        let (stored, preferences) = persist_user_texture_with_provenance(
            &paths,
            &PortablePreferences::new(),
            &result.texture,
            Some(&provenance),
        )
        .unwrap();
        assert_eq!(stored.name, "blue-fabric");
        assert_eq!(preferences.get("textureWidth#1"), Some("10"));
        let loaded = load_user_catalog(&preferences, &paths.preferences_folder);
        assert_eq!(loaded.textures.len(), 1);
        assert_eq!(
            loaded
                .texture_provenance
                .get(&loaded.textures[0].image.resource),
            Some(&provenance)
        );

        let large_path = directory.path().join("large.png");
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(641, 640, Rgba([10, 20, 200, 255])))
            .save(&large_path)
            .unwrap();
        let mut large = TextureImportController::new("User");
        let TexturePrepareOutcome::NeedsChoice(prompt) =
            large.choose_image(&large_path, true).unwrap()
        else {
            panic!("641 × 640 must cross Java's 640 × 640 prompt threshold");
        };
        assert_eq!(
            prompt,
            LargeTexturePrompt {
                original: (641, 640),
                reduced: (512, 511),
            }
        );
        assert!(matches!(
            large
                .resolve_large_image(LargeTextureChoice::Cancel, true)
                .unwrap(),
            TexturePrepareOutcome::Cancelled
        ));
        assert!(large.preview().is_none());
    }

    #[test]
    fn archive_uses_first_readable_model_and_copies_source_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("models.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        writer
            .start_file("notes.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"not a model").unwrap();
        writer
            .start_file("chair.obj", SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(b"o chair\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n")
            .unwrap();
        writer.finish().unwrap();
        let prepared = prepare_model(&path).unwrap();
        assert_eq!(prepared.content.archive_entry(), Some("chair.obj"));
        let embedded = prepared.content.source.embedded_content().unwrap();
        assert!(
            embedded
                .entries
                .iter()
                .any(|entry| entry.suffix == "/chair.obj")
        );
    }

    #[test]
    fn implementation_is_pinned_to_original_wizard_oracle() {
        let furniture = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/viewcontroller/ImportedFurnitureWizardController.java"
        ));
        for fragment in [
            "public enum Step {MODEL, ROTATION, ATTRIBUTES, ICON}",
            "setNextStepEnabled(getModel() != null)",
            "setDepth(proportionalDepth * ratio, true)",
            "setLastStep(true)",
            "undoImportFurnitureName",
        ] {
            assert!(furniture.contains(fragment), "missing {fragment}");
        }
        let texture = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/viewcontroller/ImportedTextureWizardController.java"
        ));
        for fragment in [
            "public enum Step {IMAGE, ATTRIBUTES}",
            "setNextStepEnabled(getImage() != null)",
            "setHeight(getHeight() * ratio)",
            "catalog.add(this.category, newTexture)",
        ] {
            assert!(texture.contains(fragment), "missing {fragment}");
        }
        let furniture_pane = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/ImportedFurnitureWizardStepsPanel.java"
        ));
        for fragment in ["shiftPressed = ev.isShiftDown();", "? -90", "? 90"] {
            assert!(furniture_pane.contains(fragment), "missing {fragment}");
        }
        let texture_pane = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/swing/ImportedTextureWizardStepsPanel.java"
        ));
        for fragment in [
            "LARGE_IMAGE_PIXEL_COUNT_THRESHOLD = 640 * 640",
            "IMAGE_PREFERRED_MAX_SIZE = 512",
            "float defaultWidth = 20;",
            "defaultWidth = LengthUnit.inchToCentimeter(8);",
            "new Object [] {reduceSize, keepUnchanged, cancel}",
        ] {
            assert!(texture_pane.contains(fragment), "missing {fragment}");
        }
        let preferences = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/",
            "sweethome3d/io/FileUserPreferences.java"
        ));
        for fragment in [
            "FURNITURE_CONTENT_PREFIX                  = \"Furniture-3-\"",
            "TEXTURE_CONTENT_PREFIX                    = \"Texture-3-\"",
            "writeModifiableFurnitureCatalog(preferences);",
            "writeRecentAndModifiableTexturesCatalog(preferences);",
        ] {
            assert!(preferences.contains(fragment), "missing {fragment}");
        }
    }
}
