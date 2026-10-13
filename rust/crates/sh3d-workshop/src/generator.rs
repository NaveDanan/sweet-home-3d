//! The backend-neutral contract for generating a furniture asset from photos.
//!
//! There is no shared API standard for image-to-3D generation: every server
//! defines its own endpoints, its own image encoding, and its own job model.
//! This module therefore defines what the workshop needs, and each backend in
//! [`crate::backends`] adapts one server to it.

use crate::asset::{WorkshopAsset, WorkshopTexture};
use crate::gltf::{GltfDiagnostics, GltfError};
use crate::http::HttpError;
use std::io::Cursor;
use std::time::Duration;
use thiserror::Error;

/// Cardinal views condition the trained multiview shape model. Other photos
/// still guide generated appearance without pretending to be calibrated views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewRole {
    Front,
    Right,
    Back,
    Left,
    #[default]
    Reference,
}

impl ViewRole {
    pub const ALL: [Self; 5] = [
        Self::Front,
        Self::Right,
        Self::Back,
        Self::Left,
        Self::Reference,
    ];
    pub const fn key(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Right => "right",
            Self::Back => "back",
            Self::Left => "left",
            Self::Reference => "reference",
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Right => "Right side",
            Self::Back => "Back",
            Self::Left => "Left side",
            Self::Reference => "Appearance reference",
        }
    }
}

/// A photograph supplied by the user.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceImage {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Normalized left, top, right, bottom. Cropping happens before matting.
    pub crop: Option<[f32; 4]>,
    pub view: ViewRole,
}

impl SourceImage {
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            bytes,
            crop: None,
            view: ViewRole::Reference,
        }
    }

    /// Returns the media type implied by the encoded image header.
    #[must_use]
    pub fn media_type(&self) -> &'static str {
        match image::guess_format(&self.bytes) {
            Ok(image::ImageFormat::Avif) => "image/avif",
            Ok(image::ImageFormat::Png) => "image/png",
            Ok(image::ImageFormat::Jpeg) => "image/jpeg",
            Ok(image::ImageFormat::WebP) => "image/webp",
            Ok(image::ImageFormat::Gif) => "image/gif",
            Ok(image::ImageFormat::Bmp) => "image/bmp",
            _ => "application/octet-stream",
        }
    }

    /// Reports whether the bytes decode as an image the backends can accept.
    #[must_use]
    pub fn is_decodable(&self) -> bool {
        decode_source_image(&self.bytes).is_ok()
    }

    /// Decodes any supported input format and re-encodes it as PNG.
    ///
    /// Local model servers don't all ship the same optional image codecs. A
    /// canonical PNG upload means AVIF, WebP, GIF, BMP and mislabeled files all
    /// take the exact same inference path after the desktop app has validated
    /// them once.
    pub fn normalized_for_inference(self) -> Result<Self, image::ImageError> {
        let decoded = decode_source_image(&self.bytes)?;
        let mut bytes = Vec::new();
        decoded.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)?;
        Ok(Self {
            name: self.name,
            bytes,
            crop: self.crop,
            view: self.view,
        })
    }

    /// Encode just the selected object, excluding labels and other objects.
    pub fn inference_png(&self) -> Result<Vec<u8>, GenerationError> {
        let mut decoded = decode_source_image(&self.bytes)
            .map_err(|_| GenerationError::UndecodableImage(self.name.clone()))?;
        if let Some([left, top, right, bottom]) = self.crop {
            if ![left, top, right, bottom]
                .iter()
                .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
                || left >= right
                || top >= bottom
            {
                return Err(GenerationError::InvalidRequest(format!(
                    "invalid crop for {}",
                    self.name
                )));
            }
            let x = (left * decoded.width() as f32).floor() as u32;
            let y = (top * decoded.height() as f32).floor() as u32;
            let w = ((right * decoded.width() as f32).ceil() as u32)
                .saturating_sub(x)
                .max(1);
            let h = ((bottom * decoded.height() as f32).ceil() as u32)
                .saturating_sub(y)
                .max(1);
            decoded = decoded.crop_imm(x, y, w, h);
        }
        // Bound upload/encoder cost, retaining enough pixels for 1536 inference.
        if decoded.width() > 2048 || decoded.height() > 2048 {
            decoded = decoded.resize(2048, 2048, image::imageops::FilterType::Lanczos3);
        }
        let mut bytes = Vec::new();
        decoded
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .map_err(|error| GenerationError::InvalidRequest(error.to_string()))?;
        Ok(bytes)
    }

    /// Builds a tightly cropped PNG atlas from this source image for the
    /// geometry-only texture fallback.
    pub fn projection_texture(
        &self,
        requested_size: u32,
    ) -> Result<WorkshopTexture, image::ImageError> {
        let image = image::load_from_memory(&self.bytes)?.to_rgba8();
        let (width, height) = image.dimensions();
        let corners = [
            image.get_pixel(0, 0).0,
            image.get_pixel(width.saturating_sub(1), 0).0,
            image.get_pixel(0, height.saturating_sub(1)).0,
            image
                .get_pixel(width.saturating_sub(1), height.saturating_sub(1))
                .0,
        ];
        let background = [0, 1, 2].map(|channel| {
            corners
                .iter()
                .map(|pixel| u32::from(pixel[channel]))
                .sum::<u32>()
                / corners.len() as u32
        });
        let mut bounds = None::<(u32, u32, u32, u32)>;
        for (x, y, pixel) in image.enumerate_pixels() {
            let distance = [0, 1, 2]
                .iter()
                .map(|&channel| (i32::from(pixel[channel]) - background[channel] as i32).abs())
                .sum::<i32>();
            if pixel[3] > 16 && distance > 24 {
                bounds = Some(bounds.map_or((x, y, x, y), |(min_x, min_y, max_x, max_y)| {
                    (min_x.min(x), min_y.min(y), max_x.max(x), max_y.max(y))
                }));
            }
        }
        let cropped = if let Some((min_x, min_y, max_x, max_y)) = bounds {
            let padding_x = ((max_x - min_x + 1) / 50).max(2);
            let padding_y = ((max_y - min_y + 1) / 50).max(2);
            let left = min_x.saturating_sub(padding_x);
            let top = min_y.saturating_sub(padding_y);
            let right = max_x.saturating_add(padding_x).min(width - 1);
            let bottom = max_y.saturating_add(padding_y).min(height - 1);
            image::imageops::crop_imm(&image, left, top, right - left + 1, bottom - top + 1)
                .to_image()
        } else {
            image
        };
        let max_size = requested_size.clamp(256, 4096);
        let resized = image::DynamicImage::ImageRgba8(cropped)
            .resize(max_size, max_size, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let mut encoded = Vec::new();
        image::DynamicImage::ImageRgba8(resized)
            .write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Png)?;
        Ok(WorkshopTexture::new("source-projection.png", encoded))
    }
}

fn decode_source_image(bytes: &[u8]) -> Result<image::DynamicImage, image::ImageError> {
    if matches!(image::guess_format(bytes), Ok(image::ImageFormat::Avif)) {
        let decoded = avif_rust::image_from_bytes(bytes).map_err(|error| {
            image::ImageError::Decoding(image::error::DecodingError::new(
                image::ImageFormat::Avif.into(),
                error,
            ))
        })?;
        let rgba =
            image::RgbaImage::from_raw(decoded.width as u32, decoded.height as u32, decoded.rgba)
                .ok_or_else(|| {
                image::ImageError::Parameter(image::error::ParameterError::from_kind(
                    image::error::ParameterErrorKind::DimensionMismatch,
                ))
            })?;
        Ok(image::DynamicImage::ImageRgba8(rgba))
    } else {
        image::load_from_memory(bytes)
    }
}

/// How much detail to ask the model for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum GenerationQuality {
    /// The fastest preview tier.
    Coarse,
    /// The balanced default.
    #[default]
    Standard,
    /// The highest resolution the server offers.
    High,
}

impl GenerationQuality {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Coarse => "Draft",
            Self::Standard => "Standard",
            Self::High => "High detail",
        }
    }

    pub const ALL: [Self; 3] = [Self::Coarse, Self::Standard, Self::High];
}

/// Everything a backend needs to produce one asset.
#[derive(Clone, Debug, PartialEq)]
pub struct GenerationRequest {
    /// Source photographs. The first is the primary conditioning view.
    pub images: Vec<SourceImage>,
    pub quality: GenerationQuality,
    /// Fixed seed for reproducible output, or `None` to let the server choose.
    pub seed: Option<u64>,
    pub geometry_steps: u32,
    pub texture_steps: u32,
    pub guidance: f32,
    /// Requested texture atlas resolution.
    pub texture_size: u32,
    /// Triangle budget requested from the server's decimator.
    pub face_budget: u32,
    pub remove_background: bool,
}

impl Default for GenerationRequest {
    fn default() -> Self {
        Self {
            images: Vec::new(),
            quality: GenerationQuality::High,
            seed: None,
            // Tested full-detail TRELLIS profile on an RTX 3080 Ti (12 GB).
            geometry_steps: 24,
            texture_steps: 24,
            guidance: 7.5,
            texture_size: 4096,
            face_budget: 100_000,
            remove_background: true,
        }
    }
}

impl GenerationRequest {
    #[must_use]
    pub fn primary_image(&self) -> Option<&SourceImage> {
        self.images.first()
    }

    /// Validates the request before any network work happens.
    pub fn validate(&self) -> Result<(), GenerationError> {
        if self.images.is_empty() {
            return Err(GenerationError::NoImages);
        }
        if self.images.len() > 5 {
            return Err(GenerationError::InvalidRequest(
                "use at most five views of the same furniture".to_owned(),
            ));
        }
        for image in &self.images {
            image.inference_png()?;
        }
        if !(1..=50).contains(&self.geometry_steps)
            || !(1..=50).contains(&self.texture_steps)
            || !self.guidance.is_finite()
            || !(0.1..=20.0).contains(&self.guidance)
            || !(1_000..=1_000_000).contains(&self.face_budget)
            || ![512, 1024, 2048, 4096].contains(&self.texture_size)
        {
            return Err(GenerationError::InvalidRequest(
                "generation settings are outside the supported range".to_owned(),
            ));
        }
        Ok(())
    }
}

/// The phase a generation is currently in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GenerationStage {
    Preparing,
    #[default]
    Submitting,
    Queued,
    Geometry,
    Texture,
    Downloading,
    Decoding,
}

impl GenerationStage {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Preparing photos",
            Self::Submitting => "Uploading photo",
            Self::Queued => "Waiting for the model server",
            Self::Geometry => "Generating geometry",
            Self::Texture => "Generating materials",
            Self::Downloading => "Downloading the model",
            Self::Decoding => "Preparing the asset",
        }
    }

    /// Maps a server-reported stage name onto a workshop stage.
    #[must_use]
    pub fn from_server_stage(stage: &str) -> Self {
        let stage = stage.to_ascii_lowercase();
        if stage.contains("tex") || stage.contains("paint") || stage.contains("material") {
            Self::Texture
        } else if stage.contains("queue") {
            Self::Queued
        } else if stage.contains("export") || stage.contains("download") {
            Self::Downloading
        } else {
            Self::Geometry
        }
    }
}

/// A progress observation reported while a generation runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GenerationProgress {
    pub stage: GenerationStage,
    /// Completed steps within the stage, when the server reports them.
    pub step: Option<u32>,
    pub total: Option<u32>,
    /// Server-supplied detail, shown verbatim when present.
    pub detail: Option<String>,
}

impl GenerationProgress {
    #[must_use]
    pub fn stage(stage: GenerationStage) -> Self {
        Self {
            stage,
            ..Self::default()
        }
    }

    /// Returns completion in `0.0..=1.0` when the server reports step counts.
    #[must_use]
    pub fn fraction(&self) -> Option<f32> {
        match (self.step, self.total) {
            (Some(step), Some(total)) if total > 0 => {
                Some((step as f32 / total as f32).clamp(0.0, 1.0))
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        let mut message = self.stage.label().to_owned();
        if let (Some(step), Some(total)) = (self.step, self.total)
            && total > 0
        {
            message.push_str(&format!(" ({step}/{total})"));
        }
        if let Some(detail) = self.detail.as_deref().filter(|detail| !detail.is_empty()) {
            message.push_str(&format!(" — {detail}"));
        }
        message
    }
}

/// A generated asset and the provenance the workshop reports to the user.
#[derive(Clone, Debug)]
pub struct GeneratedAsset {
    /// Original textured GLB, preserved alongside the compatible OBJ bundle.
    pub glb: Vec<u8>,
    pub asset: WorkshopAsset,
    pub diagnostics: GltfDiagnostics,
    /// Backend that produced the asset.
    pub backend: String,
    /// The `asset.generator` string the exporting tool recorded.
    pub generator: Option<String>,
    pub elapsed: Duration,
    /// Raw container bytes, retained so the user can save the original.
    pub source_bytes: usize,
}

/// A failure while generating an asset.
#[derive(Debug, Error)]
pub enum GenerationError {
    #[error("{0}")]
    InvalidRequest(String),
    #[error("add at least one photo before generating")]
    NoImages,
    #[error("{0:?} isn't a readable image")]
    UndecodableImage(String),
    #[error("generation was cancelled")]
    Cancelled,
    #[error("the model server didn't finish within {0:?}")]
    TimedOut(Duration),
    #[error("the model server reported an error: {0}")]
    Server(String),
    #[error("unexpected response from the model server: {0}")]
    Protocol(String),
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("couldn't read the generated model: {0}")]
    Gltf(#[from] GltfError),
}

/// A backend that turns photographs into an editable asset.
///
/// Implementations are used from a worker thread, report progress through the
/// callback, and must return [`GenerationError::Cancelled`] promptly once the
/// cancellation probe reports true.
pub trait AssetGenerator: Send + Sync {
    /// Human-readable backend name, shown in the workshop window.
    fn name(&self) -> String;

    /// Reports whether the configured server is reachable.
    fn probe(&self) -> Result<String, GenerationError>;

    fn generate(
        &self,
        request: &GenerationRequest,
        progress: &mut dyn FnMut(GenerationProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GeneratedAsset, GenerationError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::solid_png;

    #[test]
    fn every_reference_and_crop_is_checked_before_inference() {
        let mut request = GenerationRequest::default();
        request.images.push(SourceImage::new(
            "front.png",
            solid_png(12, 20, [10, 20, 30]),
        ));
        request
            .images
            .push(SourceImage::new("bad-side.png", b"not an image".to_vec()));
        assert!(
            matches!(request.validate(), Err(GenerationError::UndecodableImage(name)) if name == "bad-side.png")
        );
        request.images.pop();
        request.images[0].crop = Some([0.25, 0.1, 0.75, 0.9]);
        let cropped = image::load_from_memory(&request.images[0].inference_png().unwrap()).unwrap();
        assert_eq!((cropped.width(), cropped.height()), (6, 16));
        request.images[0].crop = Some([0.8, 0.0, 0.2, 1.0]);
        assert!(request.validate().is_err());
        request.images[0].crop = None;
        request.guidance = f32::NAN;
        assert!(request.validate().is_err());
    }

    #[test]
    fn a_request_without_a_readable_photo_is_rejected_before_any_network_call() {
        let mut request = GenerationRequest::default();
        assert!(matches!(request.validate(), Err(GenerationError::NoImages)));

        request.images = vec![SourceImage::new("notes.txt", b"plain text".to_vec())];
        assert!(matches!(
            request.validate(),
            Err(GenerationError::UndecodableImage(_))
        ));

        request.images = vec![SourceImage::new("chair.png", solid_png(4, 4, [1, 2, 3]))];
        assert!(request.validate().is_ok());
    }

    #[test]
    fn source_images_report_the_media_type_from_their_header() {
        let png = SourceImage::new("chair.png", solid_png(2, 2, [0, 0, 0]));
        assert_eq!(png.media_type(), "image/png");

        let unknown = SourceImage::new("chair.bin", vec![0, 1, 2, 3]);
        assert_eq!(unknown.media_type(), "application/octet-stream");
        assert!(!unknown.is_decodable());
    }

    #[test]
    fn progress_reports_a_fraction_only_when_the_server_supplies_counts() {
        let plain = GenerationProgress::stage(GenerationStage::Geometry);
        assert_eq!(plain.fraction(), None);
        assert_eq!(plain.message(), "Generating geometry");

        let counted = GenerationProgress {
            stage: GenerationStage::Texture,
            step: Some(3),
            total: Some(12),
            detail: Some("slat".to_owned()),
        };
        assert_eq!(counted.fraction(), Some(0.25));
        assert_eq!(counted.message(), "Generating materials (3/12) — slat");

        // A zero total must not divide by zero.
        let zero = GenerationProgress {
            stage: GenerationStage::Geometry,
            step: Some(1),
            total: Some(0),
            detail: None,
        };
        assert_eq!(zero.fraction(), None);
    }

    #[test]
    fn server_stage_names_map_onto_workshop_stages() {
        assert_eq!(
            GenerationStage::from_server_stage("texture_flow"),
            GenerationStage::Texture
        );
        assert_eq!(
            GenerationStage::from_server_stage("texturing"),
            GenerationStage::Texture
        );
        assert_eq!(
            GenerationStage::from_server_stage("queued"),
            GenerationStage::Queued
        );
        assert_eq!(
            GenerationStage::from_server_stage("sparse_structure"),
            GenerationStage::Geometry
        );
        assert_eq!(
            GenerationStage::from_server_stage("exporting"),
            GenerationStage::Downloading
        );
    }
}
