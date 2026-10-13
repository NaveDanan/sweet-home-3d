use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use sh3d_core::Home;
use sh3d_photo::{
    CancellationToken, PhotoDiagnostics, PhotoError, PhotoImage, PhotoProgress, PhotoQuality,
    PhotoRenderOptions, PhotoScene, PhotoSunSky, PhotoSunSkyError, render, render_with_sun_sky,
};
use sh3d_render::{RasterError, RasterOptions, RasterScene, rasterize};
use sh3d_scene::{
    SceneDrawingMode, SceneEnvironment3d, SceneFurnitureModels, SceneGraph, SceneSurfaceTextures,
};
use thiserror::Error;

use crate::jpeg::{JavaJpegWriteOptions, JdkImageIoConfig, JdkImageIoEncoder, JdkImageIoError};
use crate::{
    MjpegFrame, MovieError, QuickTimeMode, QuickTimeMovie, QuickTimeOptions, VideoFrameCamera,
    VideoPath, mux_mjpeg_mov,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum JpegEncoderMode {
    /// Selects Java ImageIO for JMF movies and the Rust encoder otherwise.
    #[default]
    Auto,
    ModernRust,
    JavaImageIo(Box<JdkImageIoConfig>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoExportOptions {
    pub photo: PhotoRenderOptions,
    /// Passed to the deterministic Rust JPEG encoder (`1..=100`).
    pub jpeg_quality: u8,
    pub jpeg_encoder: JpegEncoderMode,
    /// Java provider parameters. Defaults reproduce `ImageIO.write(..., "JPEG", ...)`.
    pub java_jpeg: JavaJpegWriteOptions,
    pub quicktime: QuickTimeOptions,
}

impl Default for VideoExportOptions {
    fn default() -> Self {
        Self {
            photo: PhotoRenderOptions::default(),
            jpeg_quality: 90,
            jpeg_encoder: JpegEncoderMode::Auto,
            java_jpeg: JavaJpegWriteOptions::default(),
            quicktime: QuickTimeOptions::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoProgress {
    pub completed_frames: usize,
    pub total_frames: usize,
    pub current_frame_fraction: f32,
    pub fraction: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedVideo {
    pub movie: QuickTimeMovie,
    pub frame_hashes: Vec<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum VideoQuality {
    Fast = 0,
    FastWithFloorShadows = 1,
    #[default]
    PhotoLow = 2,
    PhotoHigh = 3,
}

impl VideoQuality {
    #[must_use]
    pub const fn from_java_level(level: u32) -> Self {
        match level {
            0 => Self::Fast,
            1 => Self::FastWithFloorShadows,
            2 => Self::PhotoLow,
            _ => Self::PhotoHigh,
        }
    }

    #[must_use]
    pub const fn java_level(self) -> u32 {
        self as u32
    }

    #[must_use]
    pub const fn render_path(self) -> VideoRenderPath {
        match self {
            Self::Fast => VideoRenderPath::Raster {
                floor_furniture_shadows: false,
            },
            Self::FastWithFloorShadows => VideoRenderPath::Raster {
                floor_furniture_shadows: true,
            },
            Self::PhotoLow => VideoRenderPath::Photo(PhotoQuality::Low),
            Self::PhotoHigh => VideoRenderPath::Photo(PhotoQuality::High),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoRenderPath {
    Raster { floor_furniture_shadows: bool },
    Photo(PhotoQuality),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoLightingMode {
    /// Produces the exact same bytes as [`export_mjpeg_video`].
    LegacyStatic,
    /// Recomputes Java compass/Sunflow lighting from every path camera time.
    #[default]
    CameraTimeSunSky,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HomeVideoExportOptions {
    pub video: VideoExportOptions,
    pub lighting: VideoLightingMode,
    pub quality: VideoQuality,
}

impl Default for HomeVideoExportOptions {
    fn default() -> Self {
        Self {
            video: VideoExportOptions::default(),
            lighting: VideoLightingMode::CameraTimeSunSky,
            quality: VideoQuality::PhotoLow,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeEncodedVideo {
    pub encoded: EncodedVideo,
    /// Empty in [`VideoLightingMode::LegacyStatic`], otherwise one hash per frame.
    pub sun_sky_hashes: Vec<u64>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VideoError {
    #[error(transparent)]
    Photo(#[from] PhotoError),
    #[error(transparent)]
    Raster(#[from] RasterError),
    #[error(transparent)]
    Movie(#[from] MovieError),
    #[error("JPEG encoding failed: {0}")]
    Jpeg(String),
    #[error("GPU rendering failed: {0}")]
    Gpu(String),
    #[error("Unreal Engine rendering failed: {0}")]
    Unreal(String),
    #[error(transparent)]
    JavaJpeg(#[from] JdkImageIoError),
    #[error("video dimensions or JPEG quality are invalid")]
    InvalidOptions,
    #[error("video rendering was cancelled")]
    Cancelled,
    #[error("fast video quality requires a deterministic raster scene")]
    FastQualityRequiresRasterScene,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HomeVideoError {
    #[error(transparent)]
    Video(#[from] VideoError),
    #[error(transparent)]
    SunSky(#[from] PhotoSunSkyError),
}

pub fn export_mjpeg_video(
    scene: &PhotoScene,
    path: &VideoPath,
    options: &VideoExportOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(VideoProgress),
) -> Result<EncodedVideo, VideoError> {
    export_video_frames(
        path,
        options,
        cancellation,
        progress,
        |frame, photo_progress| {
            render(
                scene,
                &frame.photo_camera(),
                &options.photo,
                cancellation,
                photo_progress,
            )
            .map_err(map_photo_error)
        },
    )
}

/// Exports a stored camera path with an explicit compatibility/static mode or
/// with `PhotoSunSky` rebuilt from each frame camera's time and the home compass.
pub fn export_home_mjpeg_video(
    scene: &PhotoScene,
    home: &Home,
    path: &VideoPath,
    options: &HomeVideoExportOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(VideoProgress),
) -> Result<HomeEncodedVideo, HomeVideoError> {
    if matches!(
        options.quality.render_path(),
        VideoRenderPath::Raster { .. }
    ) {
        return Err(VideoError::FastQualityRequiresRasterScene.into());
    }
    let mut sun_sky_hashes = Vec::new();
    let encoded = match options.lighting {
        VideoLightingMode::LegacyStatic => export_video_frames(
            path,
            &options.video,
            cancellation,
            progress,
            |frame, photo_progress| {
                render(
                    scene,
                    &frame.photo_camera(),
                    &options.video.photo,
                    cancellation,
                    photo_progress,
                )
                .map_err(map_photo_error)
                .map_err(HomeVideoError::from)
            },
        )?,
        VideoLightingMode::CameraTimeSunSky => export_video_frames(
            path,
            &options.video,
            cancellation,
            progress,
            |frame, photo_progress| {
                let sun_sky = PhotoSunSky::from_home_camera(home, &frame.0)?;
                sun_sky_hashes.push(sun_sky.semantic_hash64());
                render_with_sun_sky(
                    scene,
                    &frame.photo_camera(),
                    &sun_sky,
                    &options.video.photo,
                    cancellation,
                    photo_progress,
                )
                .map_err(map_photo_error)
                .map_err(HomeVideoError::from)
            },
        )?,
    };
    Ok(HomeEncodedVideo {
        encoded,
        sun_sky_hashes,
    })
}

/// Exports through the Java-equivalent renderer selected by video quality.
#[allow(clippy::too_many_arguments)]
pub fn export_projected_home_mjpeg_video(
    home: &Home,
    graph: &SceneGraph,
    furniture: &SceneFurnitureModels,
    surfaces: &SceneSurfaceTextures,
    environment: &SceneEnvironment3d,
    path: &VideoPath,
    options: &HomeVideoExportOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(VideoProgress),
) -> Result<HomeEncodedVideo, HomeVideoError> {
    match options.quality.render_path() {
        VideoRenderPath::Raster {
            floor_furniture_shadows,
        } => {
            let mut scene = RasterScene::from_scene_with_surface_textures_and_environment(
                graph,
                furniture,
                surfaces,
                environment,
            );
            if floor_furniture_shadows
                && graph.environment.drawing_mode != SceneDrawingMode::Outline
            {
                scene.add_floor_furniture_shadows(home, furniture);
            }
            let raster_options = RasterOptions::default().with_java_scene_lighting(graph);
            let encoded = export_raster_mjpeg_video(
                &scene,
                path,
                &options.video,
                &raster_options,
                cancellation,
                progress,
            )?;
            Ok(HomeEncodedVideo {
                encoded,
                sun_sky_hashes: Vec::new(),
            })
        }
        VideoRenderPath::Photo(quality) => {
            let scene = PhotoScene::from_projections(graph, furniture, surfaces, environment);
            let mut options = options.clone();
            let quality_defaults = PhotoRenderOptions::for_quality(quality);
            options.video.photo.quality = quality;
            options.video.photo.samples_per_pixel = quality_defaults.samples_per_pixel;
            options.video.photo.shadow_samples = quality_defaults.shadow_samples;
            export_home_mjpeg_video(&scene, home, path, &options, cancellation, progress)
        }
    }
}

/// Exports Java quality 0/1 frames through the deterministic CPU rasterizer.
pub fn export_raster_mjpeg_video(
    scene: &RasterScene,
    path: &VideoPath,
    options: &VideoExportOptions,
    raster_options: &RasterOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(VideoProgress),
) -> Result<EncodedVideo, VideoError> {
    let supersample_width = options
        .photo
        .width
        .checked_mul(2)
        .ok_or(VideoError::InvalidOptions)?;
    let supersample_height = options
        .photo
        .height
        .checked_mul(2)
        .ok_or(VideoError::InvalidOptions)?;
    export_video_frames(
        path,
        options,
        cancellation,
        progress,
        |frame, raster_progress| {
            raster_progress(PhotoProgress {
                completed_rows: 0,
                total_rows: supersample_height,
                fraction: 0.0,
            });
            let mut frame_options = raster_options.clone();
            frame_options.width = supersample_width;
            frame_options.height = supersample_height;
            let image = rasterize(
                scene,
                &sh3d_render::RasterCamera::from_home_camera(&frame.0),
                &frame_options,
            )?;
            if cancellation.is_some_and(CancellationToken::is_cancelled) {
                return Err(VideoError::Cancelled);
            }
            raster_progress(PhotoProgress {
                completed_rows: supersample_height,
                total_rows: supersample_height,
                fraction: 1.0,
            });
            downsample_raster_2x(image, options.photo.width, options.photo.height)
        },
    )
}

fn downsample_raster_2x(
    image: sh3d_render::RasterImage,
    width: u32,
    height: u32,
) -> Result<PhotoImage, VideoError> {
    if image.width != width.saturating_mul(2) || image.height != height.saturating_mul(2) {
        return Err(VideoError::InvalidOptions);
    }
    let source_width = image.width as usize;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let top_left = ((y * 2) * source_width + x * 2) * 4;
            let top_right = top_left + 4;
            let bottom_left = top_left + source_width * 4;
            let bottom_right = bottom_left + 4;
            for channel in 0..4 {
                let sum = u16::from(image.rgba[top_left + channel])
                    + u16::from(image.rgba[top_right + channel])
                    + u16::from(image.rgba[bottom_left + channel])
                    + u16::from(image.rgba[bottom_right + channel]);
                rgba.push(((sum + 2) / 4) as u8);
            }
        }
    }
    Ok(PhotoImage {
        width,
        height,
        rgba,
        diagnostics: PhotoDiagnostics::default(),
    })
}

fn export_video_frames<E>(
    path: &VideoPath,
    options: &VideoExportOptions,
    cancellation: Option<&CancellationToken>,
    mut progress: impl FnMut(VideoProgress),
    mut render_frame: impl FnMut(
        &VideoFrameCamera,
        &mut dyn FnMut(PhotoProgress),
    ) -> Result<PhotoImage, E>,
) -> Result<EncodedVideo, E>
where
    E: From<VideoError>,
{
    if path.frames.is_empty()
        || path.frame_rate == 0
        || options.photo.width == 0
        || options.photo.height == 0
        || options.photo.width > u16::MAX.into()
        || options.photo.height > u16::MAX.into()
        || !(1..=100).contains(&options.jpeg_quality)
    {
        return Err(VideoError::InvalidOptions.into());
    }
    if path.frames.len() > options.quicktime.max_frames {
        return Err(VideoError::Movie(MovieError::Limit("frame count")).into());
    }
    let total_frames = path.frames.len();
    let mut frames = Vec::with_capacity(total_frames);
    let mut frame_hashes = Vec::with_capacity(total_frames);
    let jpeg_encoder = FrameJpegEncoder::new(options).map_err(E::from)?;
    for (frame_index, frame) in path.frames.iter().enumerate() {
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            return Err(VideoError::Cancelled.into());
        }
        let mut report_photo_progress = |photo_progress: PhotoProgress| {
            progress(VideoProgress {
                completed_frames: frame_index,
                total_frames,
                current_frame_fraction: photo_progress.fraction,
                fraction: (frame_index as f32 + photo_progress.fraction) / total_frames as f32,
            });
        };
        let photo = render_frame(frame, &mut report_photo_progress)?;
        let jpeg = jpeg_encoder.encode(&photo, options).map_err(E::from)?;
        if jpeg.len() > options.quicktime.max_frame_bytes {
            return Err(VideoError::Movie(MovieError::Limit("frame bytes")).into());
        }
        frame_hashes.push(hash64(&jpeg));
        frames.push(MjpegFrame { jpeg });
        progress(VideoProgress {
            completed_frames: frame_index + 1,
            total_frames,
            current_frame_fraction: 1.0,
            fraction: (frame_index + 1) as f32 / total_frames as f32,
        });
    }
    let movie = mux_mjpeg_mov(
        options.photo.width as u16,
        options.photo.height as u16,
        path.frame_rate,
        &frames,
        &options.quicktime,
    )
    .map_err(VideoError::from)
    .map_err(E::from)?;
    Ok(EncodedVideo {
        movie,
        frame_hashes,
    })
}

/// Encodes a camera path with a caller-supplied frame renderer.
///
/// This keeps MJPEG/QuickTime validation, cancellation and progress behavior
/// identical across the CPU photo renderer and hardware-accelerated desktop
/// renderers without making `sh3d-video` depend on a graphics API.
pub fn export_mjpeg_video_with_frame_renderer(
    path: &VideoPath,
    options: &VideoExportOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(VideoProgress),
    render_frame: impl FnMut(
        &VideoFrameCamera,
        &mut dyn FnMut(PhotoProgress),
    ) -> Result<PhotoImage, VideoError>,
) -> Result<EncodedVideo, VideoError> {
    export_video_frames(path, options, cancellation, progress, render_frame)
}

fn map_photo_error(error: PhotoError) -> VideoError {
    if error == PhotoError::Cancelled {
        VideoError::Cancelled
    } else {
        VideoError::Photo(error)
    }
}

fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, VideoError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if expected != Some(rgba.len()) {
        return Err(VideoError::InvalidOptions);
    }

    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for pixel in rgba.chunks_exact(4) {
        let alpha = u16::from(pixel[3]);
        rgb.push(((u16::from(pixel[0]) * alpha + 127) / 255) as u8);
        rgb.push(((u16::from(pixel[1]) * alpha + 127) / 255) as u8);
        rgb.push(((u16::from(pixel[2]) * alpha + 127) / 255) as u8);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|error| VideoError::Jpeg(error.to_string()))?;
    Ok(jpeg)
}

enum FrameJpegEncoder {
    Rust,
    Java(JdkImageIoEncoder),
}

impl FrameJpegEncoder {
    fn new(options: &VideoExportOptions) -> Result<Self, VideoError> {
        match &options.jpeg_encoder {
            JpegEncoderMode::ModernRust => Ok(Self::Rust),
            JpegEncoderMode::JavaImageIo(config) => {
                Ok(Self::Java(JdkImageIoEncoder::launch(config)?))
            }
            JpegEncoderMode::Auto
                if options.quicktime.mode == QuickTimeMode::JavaMediaFramework =>
            {
                let workspace_root =
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
                Ok(Self::Java(JdkImageIoEncoder::launch(
                    &JdkImageIoConfig::bundled(workspace_root),
                )?))
            }
            JpegEncoderMode::Auto => Ok(Self::Rust),
        }
    }

    fn encode(
        &self,
        image: &PhotoImage,
        options: &VideoExportOptions,
    ) -> Result<Vec<u8>, VideoError> {
        match self {
            Self::Rust => encode_jpeg(&image.rgba, image.width, image.height, options.jpeg_quality),
            Self::Java(encoder) => Ok(encoder.encode_rgba(
                image.width,
                image.height,
                &image.rgba,
                &options.java_jpeg,
            )?),
        }
    }
}

fn hash64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use sh3d_render::{RasterDiagnostics, RasterImage};

    use super::downsample_raster_2x;

    #[test]
    fn two_by_supersample_downsamples_to_requested_dimensions() {
        let image = RasterImage {
            width: 4,
            height: 2,
            rgba: vec![
                0, 4, 8, 255, 4, 8, 12, 255, 40, 44, 48, 255, 44, 48, 52, 255, 8, 12, 16, 255, 12,
                16, 20, 255, 48, 52, 56, 255, 52, 56, 60, 255,
            ],
            diagnostics: RasterDiagnostics::default(),
        };
        let downsampled = downsample_raster_2x(image, 2, 1).unwrap();
        assert_eq!((downsampled.width, downsampled.height), (2, 1));
        assert_eq!(downsampled.rgba, [6, 10, 14, 255, 46, 50, 54, 255]);
    }
}
