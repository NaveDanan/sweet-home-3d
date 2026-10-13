//! Resolution and bounded decoding of plan background images.
//!
//! Selection, transforms, opacity, and cache-shaped bounds follow
//! `PlanComponent.paintBackgroundImage` / `PlanComponent.getPlanBounds`;
//! scale calculation follows `BackgroundImage.getScale`. At a selected level,
//! the last viewable level at the same elevation whose elevation index is no
//! greater than the selected level wins. The home image is the fallback.

use image::{ImageReader, Limits};
use sh3d_content::{ContentError, ContentRef};
use sh3d_core::{BackgroundImage, ContentProperty, Home, ObjectId};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use thiserror::Error;

use crate::ModelRect;
use glam::Vec2;

pub const JAVA_BACKGROUND_IMAGE_OPACITY: f32 = 0.7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanContentSource {
    /// Content values are file URLs, absolute paths, or paths relative to this
    /// explicitly supplied directory.
    Standalone { base_directory: PathBuf },
    /// Plain content values name top-level SH3D ZIP entries, including Java's
    /// numeric entries such as `0`. Explicit file / jar URLs remain external.
    Sh3dArchive { archive_path: PathBuf },
}

impl PlanContentSource {
    pub fn standalone(base_directory: impl Into<PathBuf>) -> Self {
        Self::Standalone {
            base_directory: base_directory.into(),
        }
    }

    pub fn sh3d_archive(archive_path: impl Into<PathBuf>) -> Self {
        Self::Sh3dArchive {
            archive_path: archive_path.into(),
        }
    }

    pub(crate) fn resolve(
        &self,
        content: &ContentProperty,
    ) -> Result<ContentRef, BackgroundImageError> {
        let value = content.0.trim();
        if value.is_empty() {
            return Err(BackgroundImageError::EmptyContentLocator);
        }
        if sh3d_scene::is_quarantined_asset_locator(value) {
            return Err(BackgroundImageError::QuarantinedAsset);
        }
        let path = Path::new(value);
        if path.is_absolute() {
            return Ok(ContentRef::file(path));
        }
        if has_url_scheme(value) {
            return ContentRef::parse_url(value).map_err(BackgroundImageError::Content);
        }
        match self {
            Self::Standalone { base_directory } => Ok(ContentRef::file(base_directory.join(path))),
            Self::Sh3dArchive { archive_path } => {
                Ok(ContentRef::home_entry(archive_path, value.to_owned()))
            }
        }
    }
}

fn has_url_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        let mut bytes = scheme.bytes();
        bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanImageLimits {
    pub max_encoded_bytes: u64,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
    pub max_decoded_bytes: u64,
}

impl Default for PlanImageLimits {
    fn default() -> Self {
        Self {
            max_encoded_bytes: 64 * 1024 * 1024,
            max_width: 16_384,
            max_height: 16_384,
            max_pixels: 32 * 1024 * 1024,
            max_decoded_bytes: 128 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundImageOwner {
    Home,
    Level(ObjectId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ImageInterpolation {
    /// Java's default `TexturePaint` sampling, used by the wall pattern tiles.
    Nearest = 0,
    /// A deterministic backend mapping for Java's quality rendering hint.
    Bilinear = 1,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPlanBackgroundImage {
    pub owner: BackgroundImageOwner,
    /// Original Home.xml content value. This is stable across archive paths.
    pub content_key: String,
    pub width_px: u32,
    pub height_px: u32,
    pub rgba8: Vec<u8>,
    /// Java `BackgroundImage.getScale()`, in model centimeters per image pixel.
    pub pixel_scale_cm: f32,
    /// Image-space pixel `(0, 0)` in model coordinates.
    pub top_left_cm: Vec2,
    pub bounds_cm: ModelRect,
    pub opacity: f32,
    pub interpolation: ImageInterpolation,
}

impl ResolvedPlanBackgroundImage {
    pub fn extend_bounds(&self, bounds: ModelRect) -> ModelRect {
        ModelRect::new(
            bounds.min.min(self.bounds_cm.min),
            bounds.max.max(self.bounds_cm.max),
        )
    }

    /// Extends bounds exactly like `PlanComponent.getPlanBounds` once its
    /// single background cache is populated: the decoded cache dimensions are
    /// reused for the home image and every level image, including invisible
    /// ones. This deliberately preserves that source behavior.
    pub fn extend_java_plan_bounds(
        &self,
        home: &Home,
        mut bounds: ModelRect,
    ) -> Result<ModelRect, BackgroundImageError> {
        if let Some(background) = &home.background_image {
            bounds = extend_for_model_image(bounds, background, self.width_px, self.height_px)?;
        }
        for level in &home.levels {
            if let Some(background) = &level.background_image {
                bounds = extend_for_model_image(bounds, background, self.width_px, self.height_px)?;
            }
        }
        Ok(bounds)
    }
}

#[derive(Debug, Error)]
pub enum BackgroundImageError {
    #[error("background image content locator is empty")]
    EmptyContentLocator,
    #[error("asset remains quarantined until its licence is accepted")]
    QuarantinedAsset,
    #[error(transparent)]
    Content(#[from] ContentError),
    #[error("failed while reading background image bytes: {0}")]
    Read(#[source] std::io::Error),
    #[error("background image encoded length exceeds {limit} bytes")]
    EncodedLimit { limit: u64 },
    #[error("background image decode failed: {0}")]
    Decode(#[source] Box<image::ImageError>),
    #[error("background image dimensions {width}x{height} exceed the configured pixel limit")]
    PixelLimit { width: u32, height: u32 },
    #[error("background image decoded payload exceeds {limit} bytes")]
    DecodedLimit { limit: u64 },
    #[error("background image scale-distance endpoints have zero or invalid pixel distance")]
    InvalidScaleEndpoints,
    #[error("background image scale or origin isn't finite")]
    InvalidTransform,
}

#[derive(Debug, Clone)]
pub struct PlanBackgroundImageResolver {
    source: PlanContentSource,
    limits: PlanImageLimits,
}

impl PlanBackgroundImageResolver {
    pub fn new(source: PlanContentSource) -> Self {
        Self {
            source,
            limits: PlanImageLimits::default(),
        }
    }

    pub fn with_limits(mut self, limits: PlanImageLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn source(&self) -> &PlanContentSource {
        &self.source
    }

    pub fn limits(&self) -> PlanImageLimits {
        self.limits
    }

    pub fn resolve_for_home(
        &self,
        home: &Home,
    ) -> Result<Option<ResolvedPlanBackgroundImage>, BackgroundImageError> {
        let Some((owner, background)) = selected_background_image(home) else {
            return Ok(None);
        };
        let content = self.source.resolve(&background.image)?;
        let encoded = read_bounded(&content, self.limits.max_encoded_bytes)?;
        let (width_px, height_px, rgba8) = decode_bounded(&encoded, self.limits)?;
        let pixel_scale_cm = background_scale(background)?;
        let top_left_cm = Vec2::new(-background.x_origin, -background.y_origin);
        if !top_left_cm.is_finite() {
            return Err(BackgroundImageError::InvalidTransform);
        }
        let opposite = top_left_cm
            + Vec2::new(
                width_px as f32 * pixel_scale_cm,
                height_px as f32 * pixel_scale_cm,
            );
        if !opposite.is_finite() {
            return Err(BackgroundImageError::InvalidTransform);
        }
        Ok(Some(ResolvedPlanBackgroundImage {
            owner,
            content_key: background.image.0.clone(),
            width_px,
            height_px,
            rgba8,
            pixel_scale_cm,
            top_left_cm,
            bounds_cm: ModelRect::new(top_left_cm.min(opposite), top_left_cm.max(opposite)),
            opacity: JAVA_BACKGROUND_IMAGE_OPACITY,
            interpolation: ImageInterpolation::Bilinear,
        }))
    }
}

pub fn selected_background_image(home: &Home) -> Option<(BackgroundImageOwner, &BackgroundImage)> {
    let level_background = home
        .selected_level_id
        .as_ref()
        .and_then(|selected_id| home.levels.iter().find(|level| &level.id == selected_id))
        .and_then(|selected| {
            home.levels.iter().rev().find(|level| {
                level.elevation == selected.elevation
                    && level.elevation_index <= selected.elevation_index
                    && level.viewable
                    && level
                        .background_image
                        .as_ref()
                        .is_some_and(|image| image.visible)
            })
        })
        .and_then(|level| {
            level
                .background_image
                .as_ref()
                .map(|image| (BackgroundImageOwner::Level(level.id.clone()), image))
        });

    level_background.or_else(|| {
        home.background_image
            .as_ref()
            .filter(|image| image.visible)
            .map(|image| (BackgroundImageOwner::Home, image))
    })
}

pub fn background_scale(background: &BackgroundImage) -> Result<f32, BackgroundImageError> {
    let dx =
        f64::from(background.scale_distance_x_end) - f64::from(background.scale_distance_x_start);
    let dy =
        f64::from(background.scale_distance_y_end) - f64::from(background.scale_distance_y_start);
    let pixel_distance = dx.hypot(dy);
    if !pixel_distance.is_finite() || pixel_distance == 0.0 {
        return Err(BackgroundImageError::InvalidScaleEndpoints);
    }
    let scale = (f64::from(background.scale_distance) / pixel_distance) as f32;
    if !scale.is_finite() {
        return Err(BackgroundImageError::InvalidTransform);
    }
    Ok(scale)
}

fn extend_for_model_image(
    bounds: ModelRect,
    background: &BackgroundImage,
    width_px: u32,
    height_px: u32,
) -> Result<ModelRect, BackgroundImageError> {
    let scale = background_scale(background)?;
    let first = Vec2::new(-background.x_origin, -background.y_origin);
    let opposite = first + Vec2::new(width_px as f32 * scale, height_px as f32 * scale);
    if !first.is_finite() || !opposite.is_finite() {
        return Err(BackgroundImageError::InvalidTransform);
    }
    let image_bounds = ModelRect::new(first.min(opposite), first.max(opposite));
    Ok(ModelRect::new(
        bounds.min.min(image_bounds.min),
        bounds.max.max(image_bounds.max),
    ))
}

fn read_bounded(content: &ContentRef, limit: u64) -> Result<Vec<u8>, BackgroundImageError> {
    let mut bytes = Vec::new();
    content
        .open()?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(BackgroundImageError::Read)?;
    if bytes.len() as u64 > limit {
        return Err(BackgroundImageError::EncodedLimit { limit });
    }
    Ok(bytes)
}

fn decode_bounded(
    encoded: &[u8],
    limits: PlanImageLimits,
) -> Result<(u32, u32, Vec<u8>), BackgroundImageError> {
    let mut reader = ImageReader::new(Cursor::new(encoded))
        .with_guessed_format()
        .map_err(BackgroundImageError::Read)?;
    let mut decode_limits = Limits::default();
    decode_limits.max_image_width = Some(limits.max_width);
    decode_limits.max_image_height = Some(limits.max_height);
    decode_limits.max_alloc = Some(limits.max_decoded_bytes);
    reader.limits(decode_limits);
    let image = reader
        .decode()
        .map_err(|error| BackgroundImageError::Decode(Box::new(error)))?;
    let width = image.width();
    let height = image.height();
    if u64::from(width).saturating_mul(u64::from(height)) > limits.max_pixels {
        return Err(BackgroundImageError::PixelLimit { width, height });
    }
    let rgba8 = image.to_rgba8().into_raw();
    if rgba8.len() as u64 > limits.max_decoded_bytes {
        return Err(BackgroundImageError::DecodedLimit {
            limit: limits.max_decoded_bytes,
        });
    }
    Ok((width, height, rgba8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    use sh3d_core::{Level, PropertyValue};
    use std::collections::BTreeMap;
    use std::fs::File;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn background(content: &str, visible: bool) -> BackgroundImage {
        BackgroundImage {
            image: ContentProperty(content.to_owned()),
            scale_distance: 100.0,
            scale_distance_x_start: 0.0,
            scale_distance_y_start: 0.0,
            scale_distance_x_end: 20.0,
            scale_distance_y_end: 0.0,
            x_origin: 10.0,
            y_origin: 20.0,
            visible,
        }
    }

    fn level(id: &str, elevation_index: i32, image: Option<BackgroundImage>) -> Level {
        Level {
            id: ObjectId::from(id),
            properties: BTreeMap::<String, PropertyValue>::new(),
            name: id.to_owned(),
            elevation: 0.0,
            floor_thickness: 10.0,
            height: 250.0,
            elevation_index,
            background_image: image,
            visible: true,
            viewable: true,
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let pixels = vec![0x7f; (u64::from(width) * u64::from(height) * 4) as usize];
        let mut encoded = Vec::new();
        PngEncoder::new(&mut encoded)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .unwrap();
        encoded
    }

    #[test]
    fn selected_level_precedence_and_visible_fallback_match_plan_component() {
        let mut home = Home::new(250.0);
        home.background_image = Some(background("home.png", true));
        home.levels = vec![
            level("lower", 0, Some(background("lower.png", true))),
            level("selected", 1, Some(background("selected.png", false))),
            level("later", 2, Some(background("later.png", true))),
        ];
        home.selected_level_id = Some(ObjectId::from("selected"));

        let (owner, image) = selected_background_image(&home).unwrap();
        assert_eq!(owner, BackgroundImageOwner::Level(ObjectId::from("lower")));
        assert_eq!(image.image.0, "lower.png");
        home.levels[0].viewable = false;
        let (owner, image) = selected_background_image(&home).unwrap();
        assert_eq!(owner, BackgroundImageOwner::Home);
        assert_eq!(image.image.0, "home.png");
        home.background_image.as_mut().unwrap().visible = false;
        assert!(selected_background_image(&home).is_none());
    }

    #[test]
    fn standalone_decode_scale_origin_bounds_and_limits_are_explicit() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("plan.png"), png(4, 2)).unwrap();
        let mut home = Home::new(250.0);
        home.background_image = Some(background("plan.png", true));
        let resolver = PlanBackgroundImageResolver::new(PlanContentSource::standalone(temp.path()));
        let resolved = resolver.resolve_for_home(&home).unwrap().unwrap();

        assert_eq!((resolved.width_px, resolved.height_px), (4, 2));
        assert_eq!(resolved.pixel_scale_cm, 5.0);
        assert_eq!(resolved.top_left_cm, Vec2::new(-10.0, -20.0));
        assert_eq!(
            resolved.bounds_cm,
            ModelRect::new(Vec2::new(-10.0, -20.0), Vec2::new(10.0, -10.0))
        );
        assert_eq!(resolved.opacity, 0.7);
        assert_eq!(resolved.interpolation, ImageInterpolation::Bilinear);
        assert_eq!(resolved.rgba8.len(), 4 * 2 * 4);

        let error = resolver
            .clone()
            .with_limits(PlanImageLimits {
                max_encoded_bytes: 1,
                ..PlanImageLimits::default()
            })
            .resolve_for_home(&home)
            .unwrap_err();
        assert!(matches!(error, BackgroundImageError::EncodedLimit { .. }));
    }

    #[test]
    fn java_bounds_reuse_loaded_dimensions_for_all_images_even_invisible_levels() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("plan.png"), png(4, 2)).unwrap();
        let mut home = Home::new(250.0);
        home.background_image = Some(background("plan.png", true));
        let mut distant = background("not-loaded.png", false);
        distant.x_origin = -200.0;
        distant.y_origin = 0.0;
        home.levels.push(level("hidden", 0, Some(distant)));
        let resolved = PlanBackgroundImageResolver::new(PlanContentSource::standalone(temp.path()))
            .resolve_for_home(&home)
            .unwrap()
            .unwrap();

        assert_eq!(
            resolved
                .extend_java_plan_bounds(
                    &home,
                    ModelRect::new(Vec2::ZERO, Vec2::new(100.0, 100.0)),
                )
                .unwrap(),
            ModelRect::new(Vec2::new(-10.0, -20.0), Vec2::new(220.0, 100.0))
        );
    }

    #[test]
    fn sh3d_numeric_entry_is_resolved_without_extracting_the_archive() {
        let temp = tempfile::tempdir().unwrap();
        let archive_path = temp.path().join("home.sh3d");
        let mut archive = ZipWriter::new(File::create(&archive_path).unwrap());
        archive
            .start_file(
                "0",
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        archive.write_all(&png(3, 5)).unwrap();
        archive.finish().unwrap();
        let mut home = Home::new(250.0);
        home.background_image = Some(background("0", true));

        let resolved =
            PlanBackgroundImageResolver::new(PlanContentSource::sh3d_archive(&archive_path))
                .resolve_for_home(&home)
                .unwrap()
                .unwrap();
        assert_eq!(resolved.content_key, "0");
        assert_eq!((resolved.width_px, resolved.height_px), (3, 5));
        assert_eq!(resolved.owner, BackgroundImageOwner::Home);
    }

    #[test]
    fn zero_length_scale_segment_is_typed() {
        let mut image = background("unused", true);
        image.scale_distance_x_end = image.scale_distance_x_start;
        assert!(matches!(
            background_scale(&image),
            Err(BackgroundImageError::InvalidScaleEndpoints)
        ));
    }

    #[test]
    fn real_home_background_gate_is_read_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before = path.metadata().unwrap();
        let mut result = sh3d_io::read_home(File::open(path).unwrap()).unwrap();
        // The gate checks archive resolution, not the user's current visibility
        // toggle, so show the declared images in memory only.
        let home = &mut result.home;
        for image in home
            .levels
            .iter_mut()
            .filter_map(|level| level.background_image.as_mut())
            .chain(home.background_image.as_mut())
        {
            image.visible = true;
        }
        let resolved = PlanBackgroundImageResolver::new(PlanContentSource::sh3d_archive(path))
            .resolve_for_home(&result.home)
            .unwrap()
            .expect("the real fixture declares its entry 0 background image");
        assert_eq!(resolved.content_key, "0");
        assert!(resolved.width_px > 0 && resolved.height_px > 0);
        let after = path.metadata().unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    }
}
