//! Bounded, cached raster assets used by Java-compatible 2D plan painting.
//!
//! `PlanComponent` prefers `planIcon` for top-view furniture, otherwise it
//! renders the model from above. Room floors use the same decoded image cache
//! with a different model-space texture transform. This module performs only
//! content resolution and deterministic raster preparation; display-list
//! placement remains in `plan_display_list`.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec4};
use image::{ImageReader, Limits};
use sh3d_content::{ContentLocator, ContentReadLimits, ContentRef};
use sh3d_core::{
    ContentProperty, FurnitureKind, Home, HomePieceOfFurniture, HomeTexture, ObjectId,
};
use sh3d_import::ResourceMap;
use sh3d_scene::{
    FurnitureModelOptions, ModelContentResolver, ResolvedModelContent, project_furniture_models,
};
use thiserror::Error;

use crate::{PlanContentSource, PlanImageLimits, RasterCullFace, RasterScene};

/// Java's offscreen furniture icon default in pixels.
pub const JAVA_FURNITURE_MODEL_ICON_SIZE: u32 = 128;

/// Current deterministic boundaries of the plan image projection.
pub const PLAN_ASSET_COMPATIBILITY_GAPS: &[&str] = &[
    "DAE, 3DS, LWS and KMZ model top views require their Java model loaders; the catalog icon is used when available",
    "model top views use deterministic orthographic software shading rather than Java 3D offscreen antialiasing",
    "animated image frames and SVG image content aren't decoded",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanAssetLimits {
    pub image: PlanImageLimits,
    pub max_model_logical_bytes: u64,
    pub max_model_entries: usize,
    pub max_cache_entries: usize,
    pub max_cache_decoded_bytes: u64,
    pub furniture_model_icon_size: u32,
}

impl Default for PlanAssetLimits {
    fn default() -> Self {
        Self {
            image: PlanImageLimits::default(),
            max_model_logical_bytes: 256 * 1024 * 1024,
            max_model_entries: 16_384,
            max_cache_entries: 4_096,
            max_cache_decoded_bytes: 256 * 1024 * 1024,
            furniture_model_icon_size: JAVA_FURNITURE_MODEL_ICON_SIZE,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FurniturePlanView {
    #[default]
    Top,
    CatalogIcon,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRasterImage {
    /// Stable model locator, not an absolute cache key.
    pub content_key: String,
    pub width_px: u32,
    pub height_px: u32,
    pub rgba8: Arc<[u8]>,
    pub semantic_hash64: u64,
}

impl PlanRasterImage {
    fn new(content_key: String, width_px: u32, height_px: u32, rgba8: Vec<u8>) -> Self {
        let semantic_hash64 = hash_image(width_px, height_px, &rgba8);
        Self {
            content_key,
            width_px,
            height_px,
            rgba8: rgba8.into(),
            semantic_hash64,
        }
    }

    /// Builds an image from already decoded, non-premultiplied RGBA8 pixels.
    ///
    /// # Panics
    /// Panics when `rgba8` doesn't hold exactly `width_px * height_px` pixels.
    #[must_use]
    pub fn from_rgba8(content_key: String, width_px: u32, height_px: u32, rgba8: Vec<u8>) -> Self {
        assert_eq!(
            rgba8.len(),
            width_px as usize * height_px as usize * 4,
            "rgba8 length must match {width_px}x{height_px}"
        );
        Self::new(content_key, width_px, height_px, rgba8)
    }

    #[must_use]
    pub fn decoded_bytes(&self) -> u64 {
        self.rgba8.len() as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FurniturePlanImageKind {
    PlanIcon,
    ModelTopView,
    CatalogIcon,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFurniturePlanImage {
    pub image: Arc<PlanRasterImage>,
    pub kind: FurniturePlanImageKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlanAssetIssueKind {
    Resolve,
    Decode,
    Limit,
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanAssetIssue {
    pub source_id: ObjectId,
    pub content_key: String,
    pub kind: PlanAssetIssueKind,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedPlanAssets {
    furniture: BTreeMap<ObjectId, ResolvedFurniturePlanImage>,
    room_floor_textures: BTreeMap<ObjectId, Arc<PlanRasterImage>>,
    pub issues: Vec<PlanAssetIssue>,
}

impl ResolvedPlanAssets {
    #[must_use]
    pub fn furniture(&self, id: &ObjectId) -> Option<&ResolvedFurniturePlanImage> {
        self.furniture.get(id)
    }

    #[must_use]
    pub fn room_floor_texture(&self, id: &ObjectId) -> Option<&Arc<PlanRasterImage>> {
        self.room_floor_textures.get(id)
    }

    pub fn furniture_images(
        &self,
    ) -> impl ExactSizeIterator<Item = (&ObjectId, &ResolvedFurniturePlanImage)> {
        self.furniture.iter()
    }

    pub fn room_floor_images(
        &self,
    ) -> impl ExactSizeIterator<Item = (&ObjectId, &Arc<PlanRasterImage>)> {
        self.room_floor_textures.iter()
    }

    #[must_use]
    pub fn canonical_hash64(&self) -> u64 {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"SH3D-PLAN-ASSETS\0\x01");
        for (id, resolved) in &self.furniture {
            hash_text(&mut bytes, id.as_str());
            bytes.push(resolved.kind as u8);
            bytes.extend_from_slice(&resolved.image.semantic_hash64.to_le_bytes());
        }
        for (id, image) in &self.room_floor_textures {
            hash_text(&mut bytes, id.as_str());
            bytes.extend_from_slice(&image.semantic_hash64.to_le_bytes());
        }
        for issue in &self.issues {
            hash_text(&mut bytes, issue.source_id.as_str());
            hash_text(&mut bytes, &issue.content_key);
            bytes.push(issue.kind as u8);
            hash_text(&mut bytes, &issue.message);
        }
        fnv1a(&bytes)
    }
}

#[derive(Debug, Error)]
pub enum PlanAssetError {
    #[error("content resolution failed: {0}")]
    Resolve(String),
    #[error("encoded content exceeds {limit} bytes")]
    EncodedLimit { limit: u64 },
    #[error("model logical content exceeds {limit} bytes")]
    ModelLimit { limit: u64 },
    #[error("model contains more than {limit} multipart entries")]
    ModelEntryLimit { limit: usize },
    #[error("image decode failed: {0}")]
    Decode(String),
    #[error("decoded image dimensions {width}x{height} exceed configured limits")]
    PixelLimit { width: u32, height: u32 },
    #[error("decoded cache limit exceeded")]
    CacheLimit,
    #[error("model top-view projection failed: {0}")]
    Model(String),
}

#[derive(Debug, Clone)]
enum CachedImage {
    Ready(Arc<PlanRasterImage>),
    Failed(PlanAssetIssueKind, String),
}

/// Stateful cache intended to live beside the application plan view.
///
/// All roots are explicitly injected through [`PlanContentSource`]. Repeated
/// calls reuse both successful decodes and stable failures.
#[derive(Debug, Clone)]
pub struct PlanAssetCache {
    source: PlanContentSource,
    limits: PlanAssetLimits,
    view: FurniturePlanView,
    decoded: BTreeMap<String, CachedImage>,
    styled: BTreeMap<String, CachedImage>,
    decoded_cache_bytes: u64,
}

impl PlanAssetCache {
    #[must_use]
    pub fn new(source: PlanContentSource) -> Self {
        Self {
            source,
            limits: PlanAssetLimits::default(),
            view: FurniturePlanView::Top,
            decoded: BTreeMap::new(),
            styled: BTreeMap::new(),
            decoded_cache_bytes: 0,
        }
    }

    #[must_use]
    pub fn with_limits(mut self, limits: PlanAssetLimits) -> Self {
        self.limits = limits;
        self
    }

    #[must_use]
    pub fn with_furniture_view(mut self, view: FurniturePlanView) -> Self {
        self.view = view;
        self
    }

    #[must_use]
    pub fn source(&self) -> &PlanContentSource {
        &self.source
    }

    #[must_use]
    pub fn cache_len(&self) -> usize {
        self.decoded.len() + self.styled.len()
    }

    #[must_use]
    pub fn decoded_cache_bytes(&self) -> u64 {
        self.decoded_cache_bytes
    }

    pub fn clear(&mut self) {
        self.decoded.clear();
        self.styled.clear();
        self.decoded_cache_bytes = 0;
    }

    /// Resolves every currently modeled room floor and recursive furniture
    /// leaf. Errors remain per-item issues so one corrupt catalog asset can't
    /// suppress the rest of the plan.
    #[must_use]
    pub fn resolve_for_home(&mut self, home: &Home) -> ResolvedPlanAssets {
        let mut result = ResolvedPlanAssets::default();
        for room in &home.rooms {
            let Some(texture) = room.floor_texture.as_ref() else {
                continue;
            };
            match self.resolve_image(&texture.image) {
                Ok(image) => {
                    result.room_floor_textures.insert(room.id.clone(), image);
                }
                Err(error) => result.issues.push(issue(
                    room.id.clone(),
                    &texture.image,
                    classify_error(&error),
                    error,
                )),
            }
        }
        for piece in furniture_leaves(&home.furniture) {
            match self.resolve_furniture(piece) {
                Ok(Some(image)) => {
                    result.furniture.insert(piece.id.clone(), image);
                }
                Ok(None) => {}
                Err(error) => {
                    let content = furniture_content(piece, self.view)
                        .map_or_else(String::new, |content| content.0.clone());
                    result.issues.push(PlanAssetIssue {
                        source_id: piece.id.clone(),
                        content_key: content,
                        kind: classify_error(&error),
                        message: error.to_string(),
                    });
                }
            }
        }
        result
    }

    pub fn resolve_furniture(
        &mut self,
        piece: &HomePieceOfFurniture,
    ) -> Result<Option<ResolvedFurniturePlanImage>, PlanAssetError> {
        match self.view {
            FurniturePlanView::CatalogIcon => piece
                .icon
                .as_ref()
                .map(|content| {
                    self.resolve_image(content)
                        .map(|image| ResolvedFurniturePlanImage {
                            image,
                            kind: FurniturePlanImageKind::CatalogIcon,
                        })
                })
                .transpose(),
            FurniturePlanView::Top => {
                // `PlanComponent.paintFurniture` always uses the symbolic wall
                // part + sash pass for doors/windows in top-view mode.
                if matches!(piece.kind, FurnitureKind::DoorOrWindow(_)) {
                    return Ok(None);
                }
                if let Some(plan_icon) = piece.plan_icon.as_ref() {
                    let image = self.resolve_styled_plan_icon(piece, plan_icon)?;
                    return Ok(Some(ResolvedFurniturePlanImage {
                        image,
                        kind: FurniturePlanImageKind::PlanIcon,
                    }));
                }
                if piece.model.is_some() {
                    match self.resolve_model_top_view(piece) {
                        Ok(image) => {
                            return Ok(Some(ResolvedFurniturePlanImage {
                                image,
                                kind: FurniturePlanImageKind::ModelTopView,
                            }));
                        }
                        Err(model_error) => {
                            if let Some(icon) = piece.icon.as_ref() {
                                return self.resolve_image(icon).map(|image| {
                                    Some(ResolvedFurniturePlanImage {
                                        image,
                                        kind: FurniturePlanImageKind::CatalogIcon,
                                    })
                                });
                            }
                            return Err(model_error);
                        }
                    }
                }
                piece
                    .icon
                    .as_ref()
                    .map(|content| {
                        self.resolve_image(content)
                            .map(|image| ResolvedFurniturePlanImage {
                                image,
                                kind: FurniturePlanImageKind::CatalogIcon,
                            })
                    })
                    .transpose()
            }
        }
    }

    fn resolve_image(
        &mut self,
        content: &ContentProperty,
    ) -> Result<Arc<PlanRasterImage>, PlanAssetError> {
        let key = content.0.clone();
        if let Some(cached) = self.decoded.get(&key) {
            return cached_result(cached);
        }
        self.reserve_cache_entry()?;
        let resolved = self.decode_image(content);
        let cached = match resolved {
            Ok(image) => {
                self.reserve_decoded_bytes(image.decoded_bytes())?;
                CachedImage::Ready(Arc::new(image))
            }
            Err(error) => CachedImage::Failed(classify_error(&error), error.to_string()),
        };
        self.decoded.insert(key, cached.clone());
        cached_result(&cached)
    }

    fn decode_image(&self, content: &ContentProperty) -> Result<PlanRasterImage, PlanAssetError> {
        let content_ref = self
            .source
            .resolve(content)
            .map_err(|error| PlanAssetError::Resolve(error.to_string()))?;
        let encoded = read_bounded(&content_ref, self.limits.image.max_encoded_bytes)?;
        let (width, height, rgba) = decode_bounded(&encoded, self.limits.image)?;
        Ok(PlanRasterImage::new(content.0.clone(), width, height, rgba))
    }

    fn resolve_styled_plan_icon(
        &mut self,
        piece: &HomePieceOfFurniture,
        plan_icon: &ContentProperty,
    ) -> Result<Arc<PlanRasterImage>, PlanAssetError> {
        let key = format!(
            "plan:{}:color={:?}:texture={:?}:{}x{}",
            plan_icon.0,
            piece.color,
            piece.texture,
            piece.width.to_bits(),
            piece.depth.to_bits()
        );
        if let Some(cached) = self.styled.get(&key) {
            return cached_result(cached);
        }
        let base = self.resolve_image(plan_icon)?;
        let styled = if let Some(color) = piece.color {
            recolor_plan_icon(&base, color)
        } else if let Some(texture) = piece.texture.as_ref() {
            let texture_image = self.resolve_image(&texture.image)?;
            texture_plan_icon(&base, &texture_image, texture, piece.width, piece.depth)
        } else {
            return Ok(base);
        };
        self.reserve_cache_entry()?;
        self.reserve_decoded_bytes(styled.decoded_bytes())?;
        let cached = CachedImage::Ready(Arc::new(styled));
        self.styled.insert(key, cached.clone());
        cached_result(&cached)
    }

    fn resolve_model_top_view(
        &mut self,
        piece: &HomePieceOfFurniture,
    ) -> Result<Arc<PlanRasterImage>, PlanAssetError> {
        let model = piece
            .model
            .as_ref()
            .ok_or_else(|| PlanAssetError::Model("furniture has no model".into()))?;
        let key = format!(
            "model:{}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{}:{}:{}:{}:{}:{}:{}",
            model.0,
            piece.model_rotation,
            piece.model_centered_at_origin,
            piece.back_face_shown,
            piece.model_flags,
            piece.color,
            piece.texture,
            piece.materials,
            piece.transformations,
            piece.shininess.map(f32::to_bits).unwrap_or_default(),
            piece.model_mirrored,
            piece.pitch.to_bits(),
            piece.roll.to_bits(),
            piece.width.to_bits(),
            piece.depth.to_bits(),
            piece.height.to_bits()
        );
        if let Some(cached) = self.styled.get(&key) {
            return cached_result(cached);
        }
        self.reserve_cache_entry()?;

        let mut normalized_piece = piece.clone();
        normalized_piece.x = 0.0;
        normalized_piece.y = 0.0;
        normalized_piece.elevation = 0.0;
        normalized_piece.angle = 0.0;
        normalized_piece.level_id = None;
        normalized_piece.children.clear();
        if normalized_piece.resizable && normalized_piece.roll == 0.0 {
            normalized_piece.model_mirrored = false;
        }
        let mut home = Home::default();
        home.furniture.push(normalized_piece);
        let resolver = PlanModelResolver {
            source: &self.source,
            limits: self.limits,
        };
        let models = project_furniture_models(&home, &resolver, &FurnitureModelOptions::default());
        if let Some(issue) = models.issues.first() {
            return Err(PlanAssetError::Model(issue.message.clone()));
        }
        let graph = sh3d_scene::SceneGraph::from_home(&home);
        let scene = RasterScene::from_scene(&graph, &models);
        let image = rasterize_model_top(&scene, self.limits.furniture_model_icon_size, &model.0)?;
        self.reserve_decoded_bytes(image.decoded_bytes())?;
        let cached = CachedImage::Ready(Arc::new(image));
        self.styled.insert(key, cached.clone());
        cached_result(&cached)
    }

    fn reserve_cache_entry(&self) -> Result<(), PlanAssetError> {
        if self.cache_len() >= self.limits.max_cache_entries {
            Err(PlanAssetError::CacheLimit)
        } else {
            Ok(())
        }
    }

    fn reserve_decoded_bytes(&mut self, bytes: u64) -> Result<(), PlanAssetError> {
        let next = self
            .decoded_cache_bytes
            .checked_add(bytes)
            .ok_or(PlanAssetError::CacheLimit)?;
        if next > self.limits.max_cache_decoded_bytes {
            return Err(PlanAssetError::CacheLimit);
        }
        self.decoded_cache_bytes = next;
        Ok(())
    }
}

struct PlanModelResolver<'a> {
    source: &'a PlanContentSource,
    limits: PlanAssetLimits,
}

impl ModelContentResolver for PlanModelResolver<'_> {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        let content = resolve_model_ref(self.source, locator).map_err(|error| error.to_string())?;
        let logical_size = content.size().map_err(|error| error.to_string())?;
        if logical_size > self.limits.max_model_logical_bytes {
            return Err(PlanAssetError::ModelLimit {
                limit: self.limits.max_model_logical_bytes,
            }
            .to_string());
        }
        let embedded = content
            .embedded_content_bounded(ContentReadLimits {
                max_entries: self.limits.max_model_entries,
                max_entry_bytes: self.limits.max_model_logical_bytes,
                max_total_bytes: self.limits.max_model_logical_bytes,
            })
            .map_err(|error| error.to_string())?;
        if embedded.entries.len() > self.limits.max_model_entries {
            return Err(PlanAssetError::ModelEntryLimit {
                limit: self.limits.max_model_entries,
            }
            .to_string());
        }
        let actual_bytes = embedded.entries.iter().try_fold(0_u64, |total, entry| {
            total.checked_add(entry.bytes.len() as u64)
        });
        if actual_bytes.is_none_or(|bytes| bytes > self.limits.max_model_logical_bytes) {
            return Err(PlanAssetError::ModelLimit {
                limit: self.limits.max_model_logical_bytes,
            }
            .to_string());
        }
        let selected_suffix = embedded.selected_suffix.trim_start_matches('/');
        let source_name = if selected_suffix.is_empty() {
            locator.rsplit_once('/').map_or(locator, |(_, name)| name)
        } else {
            selected_suffix
        };
        let mut selected = None;
        let mut resources = ResourceMap::default();
        for entry in embedded.entries {
            let name = entry.suffix.trim_start_matches('/');
            if entry.suffix == embedded.selected_suffix
                || embedded.selected_suffix.is_empty() && entry.suffix.is_empty()
            {
                selected = Some(entry.bytes.clone());
            }
            resources
                .insert(
                    if name.is_empty() { source_name } else { name },
                    entry.bytes,
                )
                .map_err(|error| error.to_string())?;
        }
        let bytes =
            selected.ok_or_else(|| format!("selected model entry {locator:?} is absent"))?;
        Ok(ResolvedModelContent::new(
            source_name,
            bytes,
            resources,
            logical_size,
        ))
    }

    fn resolve_texture(&self, locator: &str) -> Result<Vec<u8>, String> {
        let content = self
            .source
            .resolve(&ContentProperty(locator.to_owned()))
            .map_err(|error| error.to_string())?;
        read_bounded(&content, self.limits.image.max_encoded_bytes)
            .map_err(|error| error.to_string())
    }
}

fn resolve_model_ref(
    source: &PlanContentSource,
    locator: &str,
) -> Result<ContentRef, PlanAssetError> {
    let base = source
        .resolve(&ContentProperty(locator.to_owned()))
        .map_err(|error| PlanAssetError::Resolve(error.to_string()))?;
    Ok(match base.locator() {
        ContentLocator::File(path) => ContentRef::multipart_file(path),
        ContentLocator::Url(_) => base,
        ContentLocator::ZipEntry { archive, entry } => match source {
            PlanContentSource::Sh3dArchive { archive_path }
                if archive_path == archive && !locator.starts_with("jar:") =>
            {
                ContentRef::home_entry(archive, entry)
            }
            _ => ContentRef::multipart_zip_entry(archive, entry),
        },
    })
}

fn furniture_leaves(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn visit<'a>(piece: &'a HomePieceOfFurniture, result: &mut Vec<&'a HomePieceOfFurniture>) {
        if matches!(piece.kind, FurnitureKind::Group) || !piece.children.is_empty() {
            for child in &piece.children {
                visit(child, result);
            }
        } else {
            result.push(piece);
        }
    }
    let mut result = Vec::new();
    for piece in furniture {
        visit(piece, &mut result);
    }
    result
}

fn furniture_content(
    piece: &HomePieceOfFurniture,
    view: FurniturePlanView,
) -> Option<&ContentProperty> {
    match view {
        FurniturePlanView::CatalogIcon => piece.icon.as_ref(),
        FurniturePlanView::Top => piece
            .plan_icon
            .as_ref()
            .or(piece.model.as_ref())
            .or(piece.icon.as_ref()),
    }
}

fn issue(
    source_id: ObjectId,
    content: &ContentProperty,
    kind: PlanAssetIssueKind,
    error: PlanAssetError,
) -> PlanAssetIssue {
    PlanAssetIssue {
        source_id,
        content_key: content.0.clone(),
        kind,
        message: error.to_string(),
    }
}

fn classify_error(error: &PlanAssetError) -> PlanAssetIssueKind {
    match error {
        PlanAssetError::Resolve(_) => PlanAssetIssueKind::Resolve,
        PlanAssetError::Decode(_) | PlanAssetError::PixelLimit { .. } => PlanAssetIssueKind::Decode,
        PlanAssetError::EncodedLimit { .. }
        | PlanAssetError::ModelLimit { .. }
        | PlanAssetError::ModelEntryLimit { .. }
        | PlanAssetError::CacheLimit => PlanAssetIssueKind::Limit,
        PlanAssetError::Model(_) => PlanAssetIssueKind::Model,
    }
}

fn cached_result(cached: &CachedImage) -> Result<Arc<PlanRasterImage>, PlanAssetError> {
    match cached {
        CachedImage::Ready(image) => Ok(Arc::clone(image)),
        CachedImage::Failed(kind, message) => Err(match kind {
            PlanAssetIssueKind::Resolve => PlanAssetError::Resolve(message.clone()),
            PlanAssetIssueKind::Decode => PlanAssetError::Decode(message.clone()),
            PlanAssetIssueKind::Limit => PlanAssetError::CacheLimit,
            PlanAssetIssueKind::Model => PlanAssetError::Model(message.clone()),
        }),
    }
}

fn read_bounded(content: &ContentRef, limit: u64) -> Result<Vec<u8>, PlanAssetError> {
    content.read_bytes_bounded(limit).map_err(|error| {
        if matches!(error, sh3d_content::ContentError::Limit { .. }) {
            PlanAssetError::EncodedLimit { limit }
        } else {
            PlanAssetError::Resolve(error.to_string())
        }
    })
}

fn decode_bounded(
    encoded: &[u8],
    limits: PlanImageLimits,
) -> Result<(u32, u32, Vec<u8>), PlanAssetError> {
    let mut reader = ImageReader::new(std::io::Cursor::new(encoded))
        .with_guessed_format()
        .map_err(|error| PlanAssetError::Decode(error.to_string()))?;
    let mut decode_limits = Limits::default();
    decode_limits.max_image_width = Some(limits.max_width);
    decode_limits.max_image_height = Some(limits.max_height);
    decode_limits.max_alloc = Some(limits.max_decoded_bytes);
    reader.limits(decode_limits);
    let image = reader
        .decode()
        .map_err(|error| PlanAssetError::Decode(error.to_string()))?;
    let width = image.width();
    let height = image.height();
    if u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels {
        return Err(PlanAssetError::PixelLimit { width, height });
    }
    let rgba = image.to_rgba8().into_raw();
    if rgba.len() as u64 > limits.max_decoded_bytes {
        return Err(PlanAssetError::PixelLimit { width, height });
    }
    Ok((width, height, rgba))
}

fn recolor_plan_icon(base: &PlanRasterImage, color: u32) -> PlanRasterImage {
    let mut rgba = base.rgba8.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        let brightness =
            ((u32::from(pixel[0]) * 3 + u32::from(pixel[1]) * 4 + u32::from(pixel[2])) >> 4) + 0x7F;
        pixel[0] = (((color >> 16) & 0xFF) * brightness / 0xFF) as u8;
        pixel[1] = (((color >> 8) & 0xFF) * brightness / 0xFF) as u8;
        pixel[2] = ((color & 0xFF) * brightness / 0xFF) as u8;
    }
    PlanRasterImage::new(
        format!("{}#color={color:06x}", base.content_key),
        base.width_px,
        base.height_px,
        rgba,
    )
}

fn texture_plan_icon(
    mask: &PlanRasterImage,
    texture_image: &PlanRasterImage,
    texture: &HomeTexture,
    piece_width: f32,
    piece_depth: f32,
) -> PlanRasterImage {
    let mut rgba = vec![0; mask.rgba8.len()];
    let width = mask.width_px.max(1);
    let height = mask.height_px.max(1);
    for y in 0..height {
        for x in 0..width {
            let index = ((y * width + x) * 4) as usize;
            let local = Vec2::new(
                (x as f32 + 0.5) / width as f32 * piece_width,
                (y as f32 + 0.5) / height as f32 * piece_depth,
            );
            let sample = sample_home_texture(texture_image, texture, local);
            rgba[index..index + 3].copy_from_slice(&sample[..3]);
            rgba[index + 3] =
                ((u16::from(sample[3]) * u16::from(mask.rgba8[index + 3])) / 255) as u8;
        }
    }
    PlanRasterImage::new(
        format!("{}#texture={}", mask.content_key, texture.image.0),
        width,
        height,
        rgba,
    )
}

fn sample_home_texture(
    image: &PlanRasterImage,
    texture: &HomeTexture,
    position_cm: Vec2,
) -> [u8; 4] {
    let texture_width = if texture.width > 0.0 {
        texture.width
    } else {
        100.0
    };
    let texture_height = if texture.height > 0.0 {
        texture.height
    } else {
        100.0
    };
    let scale = texture.scale.abs().max(f32::EPSILON);
    let (sin, cos) = (-texture.angle).sin_cos();
    let relative = position_cm
        - Vec2::new(
            texture.x_offset * texture_width * scale,
            -texture.y_offset * texture_height * scale,
        );
    let rotated = Vec2::new(
        relative.x * cos - relative.y * sin,
        relative.x * sin + relative.y * cos,
    );
    let mut u = rotated.x / (texture_width * scale);
    let v = rotated.y / (texture_height * scale);
    if !texture.left_to_right_oriented {
        u = -u;
    }
    sample_repeat(image, Vec2::new(u, v))
}

fn sample_repeat(image: &PlanRasterImage, uv: Vec2) -> [u8; 4] {
    let x = (uv.x.rem_euclid(1.0) * image.width_px as f32).floor() as u32 % image.width_px;
    let y = (uv.y.rem_euclid(1.0) * image.height_px as f32).floor() as u32 % image.height_px;
    let index = ((y * image.width_px + x) * 4) as usize;
    image.rgba8[index..index + 4]
        .try_into()
        .expect("decoded image has complete pixels")
}

fn rasterize_model_top(
    scene: &RasterScene,
    size: u32,
    content_key: &str,
) -> Result<PlanRasterImage, PlanAssetError> {
    if size == 0 {
        return Err(PlanAssetError::Model("top-view size is zero".into()));
    }
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for triangle in &scene.triangles {
        for vertex in triangle.vertices {
            let point = Vec2::new(vertex.position_world_cm.x, vertex.position_world_cm.z);
            min = min.min(point);
            max = max.max(point);
        }
    }
    let extent = max - min;
    if !min.is_finite() || !max.is_finite() || extent.x <= f32::EPSILON || extent.y <= f32::EPSILON
    {
        return Err(PlanAssetError::Model(
            "model has no finite plan area".into(),
        ));
    }
    let pixel_count = usize::try_from(u64::from(size) * u64::from(size))
        .map_err(|_| PlanAssetError::Model("top-view allocation overflow".into()))?;
    let mut rgba = vec![0_u8; pixel_count * 4];
    let mut depth = vec![f32::NEG_INFINITY; pixel_count];
    let bindings = scene
        .texture_bindings
        .iter()
        .map(|binding| (binding.triangle_key, binding))
        .collect::<BTreeMap<_, _>>();
    for triangle in &scene.triangles {
        let projected = triangle.vertices.map(|vertex| {
            Vec2::new(
                (vertex.position_world_cm.x - min.x) / extent.x * (size - 1) as f32,
                (vertex.position_world_cm.z - min.y) / extent.y * (size - 1) as f32,
            )
        });
        let area = cross(projected[1] - projected[0], projected[2] - projected[0]);
        if area.abs() <= f32::EPSILON
            || matches!(triangle.cull_face, RasterCullFace::Back) && area > 0.0
            || matches!(triangle.cull_face, RasterCullFace::Front) && area < 0.0
        {
            continue;
        }
        let triangle_min = projected
            .iter()
            .copied()
            .fold(Vec2::splat(f32::INFINITY), Vec2::min)
            .floor()
            .max(Vec2::ZERO);
        let triangle_max = projected
            .iter()
            .copied()
            .fold(Vec2::splat(f32::NEG_INFINITY), Vec2::max)
            .ceil()
            .min(Vec2::splat((size - 1) as f32));
        let binding = bindings.get(&triangle.key).copied();
        for y in triangle_min.y as u32..=triangle_max.y as u32 {
            for x in triangle_min.x as u32..=triangle_max.x as u32 {
                let point = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let bary = barycentric(point, projected, area);
                if bary.iter().any(|weight| *weight < -0.0001) {
                    continue;
                }
                let elevation = triangle
                    .vertices
                    .iter()
                    .zip(bary)
                    .map(|(vertex, weight)| vertex.position_world_cm.y * weight)
                    .sum::<f32>();
                let pixel = (y * size + x) as usize;
                if elevation < depth[pixel] {
                    continue;
                }
                let normal = triangle
                    .vertices
                    .iter()
                    .zip(bary)
                    .map(|(vertex, weight)| vertex.normal_world * weight)
                    .sum::<Vec3>()
                    .normalize_or_zero();
                let mut color = triangle.color;
                if let Some(binding) = binding {
                    let uv = binding
                        .texture_coordinates
                        .iter()
                        .zip(bary)
                        .map(|(uv, weight)| *uv * weight)
                        .sum::<Vec2>();
                    let sample = scene
                        .textures
                        .get(binding.texture_index)
                        .map_or(Vec4::ONE, |texture| sample_raster_texture(texture, uv));
                    color *= sample;
                }
                let light = top_view_light(normal);
                color.x *= light;
                color.y *= light;
                color.z *= light;
                let index = pixel * 4;
                rgba[index] = (color.x.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[index + 1] = (color.y.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[index + 2] = (color.z.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[index + 3] = (color.w.clamp(0.0, 1.0) * 255.0).round() as u8;
                depth[pixel] = elevation;
            }
        }
    }
    Ok(PlanRasterImage::new(
        format!("{content_key}#model-top"),
        size,
        size,
        rgba,
    ))
}

fn top_view_light(normal: Vec3) -> f32 {
    let directions = [
        -Vec3::new(1.5, -0.8, -1.0).normalize(),
        -Vec3::new(-1.5, -0.8, -1.0).normalize(),
        -Vec3::new(0.0, -0.8, 1.0).normalize(),
    ];
    (0.2 + directions
        .into_iter()
        .map(|direction| 0.6 * normal.dot(direction).max(0.0))
        .sum::<f32>())
    .min(1.0)
}

fn sample_raster_texture(texture: &crate::RasterTexture, uv: Vec2) -> Vec4 {
    if texture.width == 0 || texture.height == 0 {
        return Vec4::ONE;
    }
    let x = (uv.x.rem_euclid(1.0) * texture.width as f32).floor() as u32 % texture.width;
    let y = ((1.0 - uv.y).rem_euclid(1.0) * texture.height as f32).floor() as u32 % texture.height;
    let index = ((y * texture.width + x) * 4) as usize;
    Vec4::new(
        texture.rgba[index] as f32 / 255.0,
        texture.rgba[index + 1] as f32 / 255.0,
        texture.rgba[index + 2] as f32 / 255.0,
        texture.rgba[index + 3] as f32 / 255.0,
    )
}

fn barycentric(point: Vec2, triangle: [Vec2; 3], area: f32) -> [f32; 3] {
    let first = cross(triangle[1] - point, triangle[2] - point) / area;
    let second = cross(triangle[2] - point, triangle[0] - point) / area;
    [first, second, 1.0 - first - second]
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn hash_image(width: u32, height: u32, rgba: &[u8]) -> u64 {
    let mut bytes = Vec::with_capacity(8 + rgba.len());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(rgba);
    fnv1a(&bytes)
}

fn hash_text(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_icon_recolor_keeps_alpha_and_uses_java_brightness() {
        let base = PlanRasterImage::new("icon".into(), 1, 1, vec![64, 128, 192, 77]);
        let recolored = recolor_plan_icon(&base, 0x80_40_20);
        assert_eq!(recolored.rgba8[3], 77);
        assert_ne!(&recolored.rgba8[..3], &[64, 128, 192]);
        assert_eq!(
            recolored.semantic_hash64,
            hash_image(1, 1, &recolored.rgba8)
        );
    }
}
