//! Cinematic Capture: converged, path-traced stills of the home rendered by
//! the packaged Unreal viewer from a host-specified camera.
//!
//! The host publishes `cinematic-capture-request.json` in the viewer's session
//! directory; the viewer resizes its view to the requested pixel size, meters
//! and locks exposure, accumulates the requested samples (or lets Lumen settle
//! when path tracing is unavailable) and answers with
//! `cinematic-capture.json` naming the PNG it wrote. Progress is published to
//! `cinematic-capture-progress.json` while it renders. Large images are split
//! into overlapping tiles rendered with an off-centre projection and stitched
//! by the host; a small pilot render fixes the exposure shared by all tiles.

use crate::{
    PROTOCOL_VERSION, RENDERER_STATUS_FILE, replace_file, to_unreal, to_unreal_direction,
    write_json,
};
use serde::{Deserialize, Serialize};
use sh3d_photo::{PhotoCamera, PhotoLens, PhotoSunSky};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub const CINEMATIC_CAPTURE_REQUEST_FILE: &str = "cinematic-capture-request.json";
pub const CINEMATIC_CAPTURE_PROGRESS_FILE: &str = "cinematic-capture-progress.json";
pub const CINEMATIC_CAPTURE_RESULT_FILE: &str = "cinematic-capture.json";
/// Largest still edge the viewer renders and the host accepts.
pub const MAX_CINEMATIC_CAPTURE_DIMENSION: u32 = 8192;
/// Sensor the viewer maps the lens radius through; see `Sh3dCinematicCapture.cpp`.
pub const CINEMATIC_SENSOR_WIDTH_MM: f32 = 24.576;
/// Overlap rendered around each tile core so the denoiser and the anti-aliasing
/// filter see the same neighbourhood a single frame would.
const MIN_TILE_PADDING: u32 = 64;
/// The viewer publishes `renderer-status.json` five times a second while its
/// game thread runs.
const VIEWER_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest heartbeat gap tolerated while the viewer process is still running.
/// The first path-traced frame on a machine blocks the engine for the whole
/// ray tracing pipeline compile, half a minute on a fast GPU.
const VIEWER_STALL_TIMEOUT: Duration = Duration::from_secs(240);
/// The viewer gives up after twenty minutes; the host waits a little longer.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(22 * 60);
const RESULT_POLL_INTERVAL: Duration = Duration::from_millis(40);
/// Progress phase the host reports while the viewer is blocked compiling
/// shaders and can't report for itself.
pub const CINEMATIC_PHASE_COMPILING_SHADERS: &str = "compiling shaders";

/// Camera in Unreal space (centimetres, Z up) as the viewer expects it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCinematicCamera {
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub horizontal_field_of_view_degrees: f32,
    #[serde(default, skip_serializing_if = "crate::projection_offset_is_zero")]
    pub projection_offset: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_direction: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_color_linear: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight: Option<bool>,
}

/// Off-centre projection offset in clip units; zero renders a centred frame.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UnrealCinematicProjection {
    pub offset_x: f32,
    pub offset_y: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UnrealCinematicLensKind {
    Pinhole,
    Thin,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCinematicLens {
    pub kind: UnrealCinematicLensKind,
    pub focus_distance_cm: f32,
    pub lens_radius_cm: f32,
}

impl UnrealCinematicLens {
    pub const PINHOLE: Self = Self {
        kind: UnrealCinematicLensKind::Pinhole,
        focus_distance_cm: 0.0,
        lens_radius_cm: 0.0,
    };
}

/// How hard the viewer works on one still.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCinematicRenderSettings {
    /// Path trace when the GPU allows it; otherwise Lumen settles for
    /// `warmup_frames` frames.
    pub path_tracing: bool,
    pub samples_per_pixel: u32,
    pub max_bounces: u32,
    pub denoise: bool,
    pub warmup_frames: u32,
    /// Trace the sky atmosphere per sample instead of the look-up tables.
    pub reference_atmosphere: bool,
    /// Skip metering and lock this exposure; tiles of one image share it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_ev100: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCinematicCaptureRequest {
    pub protocol_version: u32,
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub camera: UnrealCinematicCamera,
    #[serde(default)]
    pub projection: UnrealCinematicProjection,
    pub lens: UnrealCinematicLens,
    pub render: UnrealCinematicRenderSettings,
}

/// Aborts the active capture; the viewer answers nothing for this sequence.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnrealCinematicCaptureCancel {
    pub protocol_version: u32,
    pub sequence: u64,
    pub cancel: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct UnrealCinematicCaptureProgress {
    pub protocol_version: u32,
    pub sequence: u64,
    /// `preparing`, `metering`, `locking`, `warmup`, `accumulating`,
    /// `capturing`, `done` or `failed`.
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub fraction: f32,
    #[serde(default)]
    pub samples: u32,
    #[serde(default)]
    pub target_samples: u32,
    #[serde(default)]
    pub path_traced: bool,
}

/// Viewer answer to the request with the same sequence: either a PNG named by
/// [`cinematic_capture_file_name`] in the session directory, or an error.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct UnrealCinematicCaptureResult {
    pub protocol_version: u32,
    pub sequence: u64,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub path_traced: bool,
    #[serde(default)]
    pub samples_per_pixel: u32,
    #[serde(default)]
    pub exposure_locked: bool,
    #[serde(default)]
    pub exposure_ev100: f32,
    #[serde(default)]
    pub render_seconds: f32,
}

/// Decoded straight-alpha RGBA still returned by the viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct UnrealCinematicStill {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub path_traced: bool,
    pub samples_per_pixel: u32,
    pub exposure_locked: bool,
    pub exposure_ev100: f32,
    pub render_seconds: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum CinematicCaptureError {
    #[error("the render was cancelled")]
    Cancelled,
    /// Fisheye and spherical lenses have no Unreal projection.
    #[error("Unreal Engine can't render a {0} photo")]
    UnsupportedLens(&'static str),
    #[error("Unreal Engine stopped answering")]
    ViewerStopped,
    #[error("Unreal Engine took too long to render the image")]
    TimedOut,
    #[error("{0}")]
    Viewer(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl UnrealCinematicCamera {
    /// The photo camera in Unreal space, or `None` for lenses that have no
    /// perspective projection.
    #[must_use]
    pub fn from_photo_camera(
        camera: &PhotoCamera,
        sun_sky: Option<&PhotoSunSky>,
    ) -> Option<(Self, UnrealCinematicLens)> {
        let lens = match camera.lens {
            PhotoLens::Pinhole => UnrealCinematicLens::PINHOLE,
            PhotoLens::ThinLens => UnrealCinematicLens {
                kind: UnrealCinematicLensKind::Thin,
                focus_distance_cm: camera.focus_distance_cm,
                lens_radius_cm: camera.lens_radius_cm,
            },
            PhotoLens::Fisheye | PhotoLens::Spherical => return None,
        };
        let matrix = camera.camera_to_world;
        Some((
            Self {
                position_cm: to_unreal(matrix.transform_point3(glam::Vec3::ZERO)),
                forward: to_unreal_direction(matrix.transform_vector3(glam::Vec3::NEG_Z)),
                up: to_unreal_direction(matrix.transform_vector3(glam::Vec3::Y)),
                horizontal_field_of_view_degrees: camera
                    .horizontal_field_of_view_radians
                    .to_degrees(),
                projection_offset: camera.projection_offset,
                sun_direction: sun_sky.map(|sun| to_unreal_direction(sun.sun_direction_world)),
                sun_color_linear: sun_sky.map(|sun| sun.sun_color_rgb.to_array()),
                daylight: sun_sky.map(|sun| sun.daylight),
            },
            lens,
        ))
    }
}

/// Name of the lens the viewer can't render, for error messages.
#[must_use]
pub fn unsupported_cinematic_lens(lens: PhotoLens) -> Option<&'static str> {
    match lens {
        PhotoLens::Pinhole | PhotoLens::ThinLens => None,
        PhotoLens::Fisheye => Some("fisheye"),
        PhotoLens::Spherical => Some("spherical"),
    }
}

/// Asks the viewer for one still. The file is swapped in atomically; the
/// viewer answers each new sequence once and a newer sequence supersedes an
/// unfinished one.
pub fn publish_cinematic_capture_request(
    session_dir: &Path,
    request: &UnrealCinematicCaptureRequest,
) -> io::Result<PathBuf> {
    publish_request_value(session_dir, request)
}

/// Aborts the capture `sequence` without an answer.
pub fn publish_cinematic_capture_cancel(session_dir: &Path, sequence: u64) -> io::Result<PathBuf> {
    publish_request_value(
        session_dir,
        &UnrealCinematicCaptureCancel {
            protocol_version: PROTOCOL_VERSION,
            sequence,
            cancel: true,
        },
    )
}

fn publish_request_value(session_dir: &Path, value: &impl Serialize) -> io::Result<PathBuf> {
    fs::create_dir_all(session_dir)?;
    let destination = session_dir.join(CINEMATIC_CAPTURE_REQUEST_FILE);
    let temporary = session_dir.join("cinematic-capture-request.next.json");
    write_json(&temporary, value)?;
    replace_file(&temporary, &destination)?;
    Ok(destination)
}

pub fn read_cinematic_capture_progress(
    session_dir: &Path,
) -> io::Result<UnrealCinematicCaptureProgress> {
    let bytes = fs::read(session_dir.join(CINEMATIC_CAPTURE_PROGRESS_FILE))?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

pub fn read_cinematic_capture_result(
    session_dir: &Path,
) -> io::Result<UnrealCinematicCaptureResult> {
    let bytes = fs::read(session_dir.join(CINEMATIC_CAPTURE_RESULT_FILE))?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// The only image name the host accepts for a capture sequence, so a result
/// can never point outside the session directory.
#[must_use]
pub fn cinematic_capture_file_name(sequence: u64) -> String {
    format!("cinematic-capture-{sequence:016x}.png")
}

/// Decodes and removes the still a successful result points to.
pub fn take_cinematic_capture_image(
    session_dir: &Path,
    result: &UnrealCinematicCaptureResult,
) -> io::Result<UnrealCinematicStill> {
    if !result.error.is_empty() {
        return Err(io::Error::other(result.error.clone()));
    }
    if result.file != cinematic_capture_file_name(result.sequence) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected cinematic capture file name",
        ));
    }
    let path = session_dir.join(&result.file);
    let bytes = fs::read(&path);
    let _ = fs::remove_file(&path);
    let bytes = bytes?;
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let (width, height) =
        image::ImageReader::with_format(io::Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|error| invalid(error.to_string()))?;
    if width == 0
        || height == 0
        || width > MAX_CINEMATIC_CAPTURE_DIMENSION
        || height > MAX_CINEMATIC_CAPTURE_DIMENSION
    {
        return Err(invalid(format!(
            "cinematic capture size {width}x{height} is out of range"
        )));
    }
    if (result.width, result.height) != (width, height) {
        return Err(invalid(format!(
            "cinematic capture is {width}x{height}, expected {}x{}",
            result.width, result.height
        )));
    }
    let mut rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|error| invalid(error.to_string()))?
        .to_rgba8()
        .into_raw();
    // The viewer renders an opaque frame; a scene capture's alpha carries no
    // meaning for a photo.
    for pixel in rgba.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(UnrealCinematicStill {
        width,
        height,
        rgba,
        path_traced: result.path_traced,
        samples_per_pixel: result.samples_per_pixel,
        exposure_locked: result.exposure_locked,
        exposure_ev100: result.exposure_ev100,
        render_seconds: result.render_seconds,
    })
}

/// How an image is split into viewer renders. Tiles cover disjoint spans of
/// the final image; each is rendered with padding around it and an off-centre
/// projection so the perspective is exactly that of the whole frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CinematicTilePlan {
    pub width: u32,
    pub height: u32,
    /// Boundaries of the tile columns and rows in final-image pixels;
    /// `columns.len() - 1` tiles across.
    pub columns: Vec<u32>,
    pub rows: Vec<u32>,
    pub pad_x: u32,
    pub pad_y: u32,
}

/// One render the viewer performs for a tiled image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CinematicTile {
    /// Where the tile core lands in the final image.
    pub x: u32,
    pub y: u32,
    pub core_width: u32,
    pub core_height: u32,
    /// Pixel size the viewer renders, core plus padding.
    pub render_width: u32,
    pub render_height: u32,
    pub horizontal_field_of_view_degrees: f32,
    pub projection: UnrealCinematicProjection,
}

impl CinematicTile {
    #[must_use]
    pub fn camera_projection(
        self,
        full_width: u32,
        full_height: u32,
        offset: [f32; 2],
    ) -> UnrealCinematicProjection {
        UnrealCinematicProjection {
            offset_x: self.projection.offset_x
                + offset[0] * full_width as f32 / self.render_width as f32,
            offset_y: self.projection.offset_y
                + offset[1] * full_height as f32 / self.render_height as f32,
        }
    }
}

impl CinematicTilePlan {
    /// Splits `width`x`height` so every render fits `max_render_pixels` and
    /// no render edge exceeds `max_edge`. A frame that already fits is one
    /// unpadded tile.
    #[must_use]
    pub fn plan(width: u32, height: u32, max_render_pixels: u64, max_edge: u32) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let max_edge = max_edge.max(256);
        let max_render_pixels = max_render_pixels.max(256 * 256);
        if u64::from(width) * u64::from(height) <= max_render_pixels
            && width <= max_edge
            && height <= max_edge
        {
            return Self {
                width,
                height,
                columns: vec![0, width],
                rows: vec![0, height],
                pad_x: 0,
                pad_y: 0,
            };
        }
        let mut across = 1u32;
        let mut down = 1u32;
        loop {
            let core_w = width.div_ceil(across);
            let core_h = height.div_ceil(down);
            let (pad_x, pad_y) = (padding_for(core_w), padding_for(core_h));
            let render_w = core_w + 2 * pad_x;
            let render_h = core_h + 2 * pad_y;
            let fits = u64::from(render_w) * u64::from(render_h) <= max_render_pixels
                && render_w <= max_edge
                && render_h <= max_edge;
            if fits {
                return Self {
                    width,
                    height,
                    columns: boundaries(width, across),
                    rows: boundaries(height, down),
                    pad_x,
                    pad_y,
                };
            }
            // Split the longer render edge; equal edges alternate so the
            // grid stays close to square tiles.
            if render_w > render_h || (render_w == render_h && across <= down) {
                across += 1;
            } else {
                down += 1;
            }
        }
    }

    #[must_use]
    pub fn is_tiled(&self) -> bool {
        self.tile_count() > 1
    }

    #[must_use]
    pub fn tile_count(&self) -> usize {
        (self.columns.len() - 1) * (self.rows.len() - 1)
    }

    /// The tile in row-major order, with the projection that renders it from
    /// a camera whose whole-frame horizontal field of view is
    /// `horizontal_field_of_view_radians`.
    #[must_use]
    pub fn tile(&self, index: usize, horizontal_field_of_view_radians: f32) -> CinematicTile {
        let across = self.columns.len() - 1;
        let (column, row) = (index % across, index / across);
        let (x0, x1) = (self.columns[column], self.columns[column + 1]);
        let (y0, y1) = (self.rows[row], self.rows[row + 1]);
        let core_width = x1 - x0;
        let core_height = y1 - y0;
        let render_width = core_width + 2 * self.pad_x;
        let render_height = core_height + 2 * self.pad_y;
        let full_width = self.width as f32;
        let full_height = self.height as f32;
        // The render covers `render_width / width` of the frame's tangent
        // extent, centred on the core, so its own field of view is that
        // fraction of the frame's.
        let half_tangent = (horizontal_field_of_view_radians * 0.5).tan();
        let tile_half_tangent = half_tangent * render_width as f32 / full_width;
        let scale_x = full_width / render_width as f32;
        let scale_y = full_height / render_height as f32;
        // Core centre in clip space; Unreal's clip Y points up.
        let centre_x = (x0 + x1) as f32 / full_width - 1.0;
        let centre_y = 1.0 - (y0 + y1) as f32 / full_height;
        CinematicTile {
            x: x0,
            y: y0,
            core_width,
            core_height,
            render_width,
            render_height,
            horizontal_field_of_view_degrees: (2.0 * tile_half_tangent.atan()).to_degrees(),
            projection: UnrealCinematicProjection {
                offset_x: scale_x * centre_x,
                offset_y: scale_y * centre_y,
            },
        }
    }

    /// Copies a rendered tile's core into the final RGBA image.
    pub fn paste(&self, tile: &CinematicTile, render_rgba: &[u8], image_rgba: &mut [u8]) {
        let render_stride = tile.render_width as usize * 4;
        let image_stride = self.width as usize * 4;
        for row in 0..tile.core_height as usize {
            let source_row = row + self.pad_y as usize;
            let source = source_row * render_stride + self.pad_x as usize * 4;
            let target = (tile.y as usize + row) * image_stride + tile.x as usize * 4;
            let bytes = tile.core_width as usize * 4;
            image_rgba[target..target + bytes]
                .copy_from_slice(&render_rgba[source..source + bytes]);
        }
    }
}

fn padding_for(core: u32) -> u32 {
    MIN_TILE_PADDING.max(core.div_ceil(16))
}

fn boundaries(extent: u32, count: u32) -> Vec<u32> {
    (0..=count)
        .map(|index| ((u64::from(extent) * u64::from(index)) / u64::from(count)) as u32)
        .collect()
}

/// Largest render the viewer should attempt per capture, from the GPU's
/// dedicated memory in bytes. Path tracing keeps several float buffers per
/// pixel and the viewer's own scene must stay resident.
#[must_use]
pub fn cinematic_tile_pixel_budget(dedicated_video_memory_bytes: u64) -> u64 {
    const MIN_PIXELS: u64 = 2_000_000;
    const MAX_PIXELS: u64 = 8_300_000;
    if dedicated_video_memory_bytes == 0 {
        return MIN_PIXELS;
    }
    (dedicated_video_memory_bytes / 1024).clamp(MIN_PIXELS, MAX_PIXELS)
}

/// Whole-image render description the host hands to [`render_cinematic_image`].
#[derive(Clone, Debug, PartialEq)]
pub struct CinematicRenderSpec {
    pub width: u32,
    pub height: u32,
    pub camera: UnrealCinematicCamera,
    pub lens: UnrealCinematicLens,
    pub render: UnrealCinematicRenderSettings,
    /// Largest render per capture; see [`cinematic_tile_pixel_budget`].
    pub max_render_pixels: u64,
}

/// Progress of a whole-image render.
#[derive(Clone, Debug, PartialEq)]
pub struct CinematicRenderProgress {
    /// 0..=1 across pilot and tiles.
    pub fraction: f32,
    pub tile: usize,
    pub tile_count: usize,
    pub phase: String,
    pub samples: u32,
    pub target_samples: u32,
    pub path_traced: bool,
}

/// Rendered whole image.
#[derive(Clone, Debug, PartialEq)]
pub struct CinematicRenderedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub path_traced: bool,
    pub samples_per_pixel: u32,
    pub exposure_ev100: f32,
    pub render_seconds: f32,
}

/// Hands out increasing request sequences for one viewer session.
pub trait CinematicSequencer: Send + Sync {
    fn next_sequence(&self) -> u64;
}

impl CinematicSequencer for std::sync::atomic::AtomicU64 {
    fn next_sequence(&self) -> u64 {
        self.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
    }
}

/// The running viewer a render talks to.
#[derive(Clone, Copy)]
pub struct CinematicViewerLink<'a> {
    pub session_dir: &'a Path,
    pub sequencer: &'a dyn CinematicSequencer,
    /// The viewer process when the host launched it. With it a capture
    /// survives the heartbeat gap of a shader compile and notices a dead
    /// viewer at once; without it a stale heartbeat means the viewer is gone.
    pub process_id: Option<u32>,
}

/// What the viewer's heartbeat says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewerLiveness {
    Responsive,
    /// The heartbeat is stale but the process runs: the engine's game thread
    /// is blocked, in practice compiling ray tracing pipelines.
    Stalled,
    Gone,
}

fn viewer_liveness(link: &CinematicViewerLink<'_>) -> ViewerLiveness {
    let heartbeat_age = match fs::metadata(link.session_dir.join(RENDERER_STATUS_FILE)) {
        Ok(metadata) => match metadata.modified() {
            Ok(modified) => SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default(),
            Err(_) => return ViewerLiveness::Responsive,
        },
        Err(_) => Duration::MAX,
    };
    if heartbeat_age <= VIEWER_HEARTBEAT_TIMEOUT {
        return ViewerLiveness::Responsive;
    }
    match link.process_id {
        Some(process_id)
            if heartbeat_age <= VIEWER_STALL_TIMEOUT && crate::process_running(process_id) =>
        {
            ViewerLiveness::Stalled
        }
        _ => ViewerLiveness::Gone,
    }
}

/// Blocks until the viewer answers `request`, calling `progress` as the
/// viewer reports it. `cancelled` is polled between reads; a cancelled capture
/// tells the viewer to stop with a fresh sequence from the link's sequencer.
pub fn capture_cinematic_still(
    link: &CinematicViewerLink<'_>,
    request: &UnrealCinematicCaptureRequest,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&UnrealCinematicCaptureProgress),
) -> Result<UnrealCinematicStill, CinematicCaptureError> {
    let session_dir = link.session_dir;
    publish_cinematic_capture_request(session_dir, request)?;
    let started = Instant::now();
    let mut last_progress: Option<UnrealCinematicCaptureProgress> = None;
    let mut reported_stall = false;
    loop {
        std::thread::sleep(RESULT_POLL_INTERVAL);
        if cancelled() {
            let _ = publish_cinematic_capture_cancel(session_dir, link.sequencer.next_sequence());
            return Err(CinematicCaptureError::Cancelled);
        }
        if let Ok(result) = read_cinematic_capture_result(session_dir)
            && result.sequence == request.sequence
        {
            return take_cinematic_capture_image(session_dir, &result).map_err(|error| {
                if result.error.is_empty() {
                    CinematicCaptureError::Io(error)
                } else {
                    CinematicCaptureError::Viewer(result.error.clone())
                }
            });
        }
        if let Ok(update) = read_cinematic_capture_progress(session_dir)
            && update.sequence == request.sequence
            && last_progress.as_ref() != Some(&update)
        {
            progress(&update);
            last_progress = Some(update);
            reported_stall = false;
        }
        match viewer_liveness(link) {
            ViewerLiveness::Responsive => {}
            ViewerLiveness::Stalled => {
                if !reported_stall {
                    reported_stall = true;
                    progress(&stalled_progress(request, last_progress.as_ref()));
                }
            }
            ViewerLiveness::Gone => return Err(CinematicCaptureError::ViewerStopped),
        }
        if started.elapsed() > CAPTURE_TIMEOUT {
            let _ = publish_cinematic_capture_cancel(session_dir, link.sequencer.next_sequence());
            return Err(CinematicCaptureError::TimedOut);
        }
    }
}

/// Progress the host reports on the viewer's behalf while it is blocked.
fn stalled_progress(
    request: &UnrealCinematicCaptureRequest,
    last: Option<&UnrealCinematicCaptureProgress>,
) -> UnrealCinematicCaptureProgress {
    UnrealCinematicCaptureProgress {
        protocol_version: PROTOCOL_VERSION,
        sequence: request.sequence,
        phase: CINEMATIC_PHASE_COMPILING_SHADERS.to_owned(),
        fraction: last.map_or(0.0, |last| last.fraction),
        samples: last.map_or(0, |last| last.samples),
        target_samples: last.map_or(request.render.samples_per_pixel, |last| last.target_samples),
        path_traced: last.map_or(request.render.path_tracing, |last| last.path_traced),
    }
}

/// Renders `spec` through the viewer: one capture when it fits the budget,
/// otherwise a pilot render that fixes the exposure followed by padded tiles
/// stitched into the final image.
pub fn render_cinematic_image(
    link: &CinematicViewerLink<'_>,
    spec: &CinematicRenderSpec,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&CinematicRenderProgress),
) -> Result<CinematicRenderedImage, CinematicCaptureError> {
    let sequencer = link.sequencer;
    let plan = CinematicTilePlan::plan(
        spec.width,
        spec.height,
        spec.max_render_pixels,
        MAX_CINEMATIC_CAPTURE_DIMENSION,
    );
    let hfov_radians = spec.camera.horizontal_field_of_view_degrees.to_radians();
    let tile_count = plan.tile_count();
    let mut request = UnrealCinematicCaptureRequest {
        protocol_version: PROTOCOL_VERSION,
        sequence: 0,
        width: spec.width,
        height: spec.height,
        camera: spec.camera.clone(),
        projection: UnrealCinematicProjection {
            offset_x: spec.camera.projection_offset[0],
            offset_y: spec.camera.projection_offset[1],
        },
        lens: spec.lens,
        render: spec.render,
    };
    if !plan.is_tiled() {
        request.sequence = sequencer.next_sequence();
        let still = capture_cinematic_still(link, &request, cancelled, &mut |update| {
            progress(&CinematicRenderProgress {
                fraction: update.fraction.clamp(0.0, 1.0),
                tile: 0,
                tile_count: 1,
                phase: update.phase.clone(),
                samples: update.samples,
                target_samples: update.target_samples,
                path_traced: update.path_traced,
            });
        })?;
        return Ok(CinematicRenderedImage {
            width: still.width,
            height: still.height,
            rgba: still.rgba,
            path_traced: still.path_traced,
            samples_per_pixel: still.samples_per_pixel,
            exposure_ev100: still.exposure_ev100,
            render_seconds: still.render_seconds,
        });
    }

    // Each tile meters a different part of the frame, so a small whole-frame
    // pilot fixes the exposure they all share.
    let steps = tile_count as f32 + 1.0;
    let mut fixed_ev100 = spec.render.fixed_ev100;
    let mut render_seconds = 0.0f32;
    if fixed_ev100.is_none() {
        let (pilot_width, pilot_height) = pilot_size(spec.width, spec.height);
        let mut pilot = request.clone();
        pilot.sequence = sequencer.next_sequence();
        pilot.width = pilot_width;
        pilot.height = pilot_height;
        pilot.render.samples_per_pixel = spec.render.samples_per_pixel.min(16);
        pilot.render.warmup_frames = spec.render.warmup_frames.min(30);
        pilot.render.denoise = false;
        pilot.render.reference_atmosphere = false;
        let still = capture_cinematic_still(link, &pilot, cancelled, &mut |update| {
            progress(&CinematicRenderProgress {
                fraction: (update.fraction.clamp(0.0, 1.0) / steps).min(1.0),
                tile: 0,
                tile_count,
                phase: "metering".to_owned(),
                samples: update.samples,
                target_samples: update.target_samples,
                path_traced: update.path_traced,
            });
        })?;
        render_seconds += still.render_seconds;
        if still.exposure_locked {
            fixed_ev100 = Some(still.exposure_ev100);
        }
    }

    let mut rgba = vec![0u8; spec.width as usize * spec.height as usize * 4];
    let mut path_traced = true;
    let mut samples_per_pixel = u32::MAX;
    for index in 0..tile_count {
        let tile = plan.tile(index, hfov_radians);
        let mut tile_request = request.clone();
        tile_request.sequence = sequencer.next_sequence();
        tile_request.width = tile.render_width;
        tile_request.height = tile.render_height;
        tile_request.camera.horizontal_field_of_view_degrees =
            tile.horizontal_field_of_view_degrees;
        tile_request.projection =
            tile.camera_projection(spec.width, spec.height, spec.camera.projection_offset);
        tile_request.render.fixed_ev100 = fixed_ev100;
        let still = capture_cinematic_still(link, &tile_request, cancelled, &mut |update| {
            progress(&CinematicRenderProgress {
                fraction: ((index as f32 + 1.0 + update.fraction.clamp(0.0, 1.0)) / steps).min(1.0),
                tile: index,
                tile_count,
                phase: update.phase.clone(),
                samples: update.samples,
                target_samples: update.target_samples,
                path_traced: update.path_traced,
            });
        })?;
        if (still.width, still.height) != (tile.render_width, tile.render_height) {
            return Err(CinematicCaptureError::Viewer(format!(
                "Unreal Engine rendered a {}x{} tile instead of {}x{}",
                still.width, still.height, tile.render_width, tile.render_height
            )));
        }
        plan.paste(&tile, &still.rgba, &mut rgba);
        path_traced &= still.path_traced;
        samples_per_pixel = samples_per_pixel.min(still.samples_per_pixel);
        render_seconds += still.render_seconds;
    }
    Ok(CinematicRenderedImage {
        width: spec.width,
        height: spec.height,
        rgba,
        path_traced,
        samples_per_pixel: if samples_per_pixel == u32::MAX {
            0
        } else {
            samples_per_pixel
        },
        exposure_ev100: fixed_ev100.unwrap_or(0.0),
        render_seconds,
    })
}

/// Pilot render size: the frame's aspect at no more than a megapixel.
fn pilot_size(width: u32, height: u32) -> (u32, u32) {
    const MAX_PILOT_PIXELS: f64 = 1_000_000.0;
    let pixels = f64::from(width) * f64::from(height);
    if pixels <= MAX_PILOT_PIXELS {
        return (width, height);
    }
    let scale = (MAX_PILOT_PIXELS / pixels).sqrt();
    (
        ((f64::from(width) * scale).round() as u32).max(16),
        ((f64::from(height) * scale).round() as u32).max(16),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_rgba_texture_png;
    use glam::{Mat4, Vec3};
    use std::fs::File;

    #[test]
    fn small_frames_are_a_single_unpadded_tile() {
        let plan = CinematicTilePlan::plan(1920, 1080, 8_300_000, 8192);
        assert!(!plan.is_tiled());
        assert_eq!(plan.tile_count(), 1);
        let tile = plan.tile(0, 63f32.to_radians());
        assert_eq!((tile.render_width, tile.render_height), (1920, 1080));
        assert_eq!((tile.x, tile.y), (0, 0));
        assert!((tile.horizontal_field_of_view_degrees - 63.0).abs() < 1e-4);
        assert_eq!(tile.projection, UnrealCinematicProjection::default());
    }

    #[test]
    fn large_frames_split_into_padded_tiles_that_cover_the_image_once() {
        let plan = CinematicTilePlan::plan(7680, 4320, 4_000_000, 8192);
        assert!(plan.is_tiled());
        assert_eq!(plan.columns.first(), Some(&0));
        assert_eq!(plan.columns.last(), Some(&7680));
        assert_eq!(plan.rows.first(), Some(&0));
        assert_eq!(plan.rows.last(), Some(&4320));
        let mut covered = vec![0u8; 7680 * 4320 / 64];
        let hfov = 63f32.to_radians();
        for index in 0..plan.tile_count() {
            let tile = plan.tile(index, hfov);
            assert!(u64::from(tile.render_width) * u64::from(tile.render_height) <= 4_000_000);
            assert!(tile.render_width <= 8192 && tile.render_height <= 8192);
            assert!(plan.pad_x >= 64 && plan.pad_y >= 64);
            for y in (tile.y..tile.y + tile.core_height).step_by(8) {
                for x in (tile.x..tile.x + tile.core_width).step_by(8) {
                    covered[(y as usize / 8) * 960 + x as usize / 8] += 1;
                }
            }
        }
        assert!(covered.iter().all(|count| *count == 1));
    }

    #[test]
    fn tile_projection_reproduces_the_whole_frame_perspective() {
        // A world direction projects to the same final pixel whether it is
        // rendered through the whole frame or through the tile containing it.
        let (width, height) = (4000u32, 3000u32);
        let plan = CinematicTilePlan::plan(width, height, 3_000_000, 8192);
        assert!(plan.is_tiled());
        let hfov = 70f32.to_radians();
        let half_tangent = (hfov * 0.5).tan();
        let aspect = width as f32 / height as f32;
        let project_full = |direction: Vec3| {
            let ndc_x = direction.x / direction.z / half_tangent;
            let ndc_y = direction.y / direction.z / (half_tangent / aspect);
            (
                (ndc_x + 1.0) * 0.5 * width as f32,
                (1.0 - ndc_y) * 0.5 * height as f32,
            )
        };
        for index in 0..plan.tile_count() {
            let tile = plan.tile(index, hfov);
            let tile_half_tangent =
                (tile.horizontal_field_of_view_degrees.to_radians() * 0.5).tan();
            let tile_aspect = tile.render_width as f32 / tile.render_height as f32;
            let project_tile = |direction: Vec3| {
                // Unreal: ndc = base - offset (M[2][0] = -offset_x, M[2][1] = -offset_y).
                let ndc_x =
                    direction.x / direction.z / tile_half_tangent - tile.projection.offset_x;
                let ndc_y = direction.y / direction.z / (tile_half_tangent / tile_aspect)
                    - tile.projection.offset_y;
                (
                    (ndc_x + 1.0) * 0.5 * tile.render_width as f32 - plan.pad_x as f32
                        + tile.x as f32,
                    (1.0 - ndc_y) * 0.5 * tile.render_height as f32 - plan.pad_y as f32
                        + tile.y as f32,
                )
            };
            for direction in [
                Vec3::new(0.1, -0.2, 1.0),
                Vec3::new(-0.5, 0.3, 1.0),
                Vec3::new(0.6, 0.45, 1.0),
                Vec3::Z,
            ] {
                let (fx, fy) = project_full(direction);
                let (tx, ty) = project_tile(direction);
                assert!((fx - tx).abs() < 0.05, "tile {index}: x {fx} vs {tx}");
                assert!((fy - ty).abs() < 0.05, "tile {index}: y {fy} vs {ty}");
            }
        }
    }

    #[test]
    fn shifted_tile_projection_reproduces_full_image_world_ray_positions() {
        let (width, height) = (4000u32, 3000u32);
        let plan = CinematicTilePlan::plan(width, height, 3_000_000, 8192);
        let hfov = 70f32.to_radians();
        let tangent = (hfov * 0.5).tan();
        for offset in [[0.125, -0.25], [-0.375, 0.5]] {
            for index in 0..plan.tile_count() {
                let tile = plan.tile(index, hfov);
                let projection = tile.camera_projection(width, height, offset);
                let tile_tangent = (tile.horizontal_field_of_view_degrees.to_radians() * 0.5).tan();
                for ray in [
                    glam::Vec3::Z,
                    glam::Vec3::new(0.1, -0.2, 1.0),
                    glam::Vec3::new(-0.5, 0.3, 1.0),
                ] {
                    let full_x = ((ray.x / ray.z / tangent - offset[0]) + 1.0) * 0.5 * width as f32;
                    let full_y = (1.0
                        - (ray.y / ray.z / tangent * width as f32 / height as f32 - offset[1]))
                        * 0.5
                        * height as f32;
                    let tile_x = ((ray.x / ray.z / tile_tangent - projection.offset_x) + 1.0)
                        * 0.5
                        * tile.render_width as f32
                        - plan.pad_x as f32
                        + tile.x as f32;
                    let tile_y = (1.0
                        - (ray.y / ray.z / tile_tangent * tile.render_width as f32
                            / tile.render_height as f32
                            - projection.offset_y))
                        * 0.5
                        * tile.render_height as f32
                        - plan.pad_y as f32
                        + tile.y as f32;
                    assert!(
                        (full_x - tile_x).abs() < 0.05,
                        "tile {index} x {full_x} vs {tile_x}"
                    );
                    assert!(
                        (full_y - tile_y).abs() < 0.05,
                        "tile {index} y {full_y} vs {tile_y}"
                    );
                }
            }
        }
    }

    #[test]
    fn pasting_copies_only_tile_cores() {
        let plan = CinematicTilePlan {
            width: 4,
            height: 2,
            columns: vec![0, 2, 4],
            rows: vec![0, 2],
            pad_x: 1,
            pad_y: 1,
        };
        let tile = plan.tile(1, 1.0);
        assert_eq!(
            (tile.x, tile.y, tile.core_width, tile.core_height),
            (2, 0, 2, 2)
        );
        assert_eq!((tile.render_width, tile.render_height), (4, 4));
        let render: Vec<u8> = (0..4 * 4 * 4).map(|index| index as u8).collect();
        let mut image = vec![0u8; 4 * 2 * 4];
        plan.paste(&tile, &render, &mut image);
        // Row 0 of the core is render row 1, columns 1..3.
        assert_eq!(&image[8..16], &render[(4 + 1) * 4..(4 + 3) * 4]);
        assert_eq!(&image[24..32], &render[(2 * 4 + 1) * 4..(2 * 4 + 3) * 4]);
        assert!(image[..8].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn tile_budget_follows_video_memory_within_bounds() {
        assert_eq!(cinematic_tile_pixel_budget(0), 2_000_000);
        assert_eq!(cinematic_tile_pixel_budget(4 << 30), 4_194_304);
        assert_eq!(cinematic_tile_pixel_budget(12 << 30), 8_300_000);
        assert_eq!(cinematic_tile_pixel_budget(1 << 30), 2_000_000);
    }

    #[test]
    fn photo_camera_converts_to_unreal_space_and_lens() {
        let camera = PhotoCamera {
            camera_to_world: Mat4::from_translation(Vec3::new(100.0, 170.0, -300.0)),
            horizontal_field_of_view_radians: 63f32.to_radians(),
            projection_offset: [0.0; 2],
            lens: PhotoLens::ThinLens,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        let (unreal, lens) = UnrealCinematicCamera::from_photo_camera(&camera, None).unwrap();
        assert_eq!(unreal.position_cm, [100.0, -300.0, 170.0]);
        assert_eq!(unreal.forward, [0.0, -1.0, 0.0]);
        assert_eq!(unreal.up, [0.0, 0.0, 1.0]);
        assert!((unreal.horizontal_field_of_view_degrees - 63.0).abs() < 1e-4);
        assert_eq!(
            lens,
            UnrealCinematicLens {
                kind: UnrealCinematicLensKind::Thin,
                focus_distance_cm: 250.0,
                lens_radius_cm: 1.0,
            }
        );
        assert_eq!(unreal.sun_direction, None);
        let fisheye = PhotoCamera {
            lens: PhotoLens::Fisheye,
            ..camera
        };
        assert!(UnrealCinematicCamera::from_photo_camera(&fisheye, None).is_none());
        assert_eq!(
            unsupported_cinematic_lens(PhotoLens::Fisheye),
            Some("fisheye")
        );
        assert_eq!(unsupported_cinematic_lens(PhotoLens::Pinhole), None);
    }

    #[test]
    fn requests_serialize_with_the_viewer_field_names() {
        let request = UnrealCinematicCaptureRequest {
            protocol_version: PROTOCOL_VERSION,
            sequence: 9,
            width: 640,
            height: 480,
            camera: UnrealCinematicCamera {
                position_cm: [1.0, 2.0, 3.0],
                forward: [0.0, 1.0, 0.0],
                up: [0.0, 0.0, 1.0],
                horizontal_field_of_view_degrees: 60.0,
                projection_offset: [0.0; 2],
                sun_direction: Some([0.0, 0.0, 1.0]),
                sun_color_linear: Some([1.0, 0.9, 0.8]),
                daylight: Some(true),
            },
            projection: UnrealCinematicProjection {
                offset_x: 0.5,
                offset_y: -0.25,
            },
            lens: UnrealCinematicLens {
                kind: UnrealCinematicLensKind::Thin,
                focus_distance_cm: 250.0,
                lens_radius_cm: 1.0,
            },
            render: UnrealCinematicRenderSettings {
                path_tracing: true,
                samples_per_pixel: 512,
                max_bounces: 12,
                denoise: true,
                warmup_frames: 90,
                reference_atmosphere: false,
                fixed_ev100: Some(9.5),
            },
        };
        let json: serde_json::Value = serde_json::to_value(&request).unwrap();
        assert_eq!(json["lens"]["kind"], "thin");
        assert_eq!(json["render"]["fixed_ev100"], 9.5);
        assert_eq!(json["projection"]["offset_x"], 0.5);
        assert_eq!(json["camera"]["daylight"], true);
        let round_trip: UnrealCinematicCaptureRequest = serde_json::from_value(json).unwrap();
        assert_eq!(round_trip, request);
        let pinhole = serde_json::to_value(UnrealCinematicLens::PINHOLE).unwrap();
        assert_eq!(pinhole["kind"], "pinhole");
        let cancel = serde_json::to_value(UnrealCinematicCaptureCancel {
            protocol_version: PROTOCOL_VERSION,
            sequence: 10,
            cancel: true,
        })
        .unwrap();
        assert_eq!(cancel["cancel"], true);
    }

    #[test]
    fn capture_handshake_accepts_only_the_sequenced_still() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let path = publish_cinematic_capture_cancel(session, 3).unwrap();
        assert_eq!(path, session.join(CINEMATIC_CAPTURE_REQUEST_FILE));
        let cancel: UnrealCinematicCaptureCancel =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(cancel.cancel);
        assert!(!session.join("cinematic-capture-request.next.json").exists());

        let rgba = [255, 0, 0, 255, 0, 0, 255, 128];
        fs::write(
            session.join(cinematic_capture_file_name(7)),
            encode_rgba_texture_png(2, 1, &rgba).unwrap(),
        )
        .unwrap();
        let opaque_rgba = [255, 0, 0, 255, 0, 0, 255, 255];
        let result = UnrealCinematicCaptureResult {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
            file: "cinematic-capture-0000000000000007.png".to_owned(),
            width: 2,
            height: 1,
            error: String::new(),
            path_traced: true,
            samples_per_pixel: 512,
            exposure_locked: true,
            exposure_ev100: 8.25,
            render_seconds: 12.5,
        };
        fs::write(
            session.join(CINEMATIC_CAPTURE_RESULT_FILE),
            serde_json::to_vec(&result).unwrap(),
        )
        .unwrap();
        assert_eq!(read_cinematic_capture_result(session).unwrap(), result);
        let still = take_cinematic_capture_image(session, &result).unwrap();
        assert_eq!((still.width, still.height), (2, 1));
        assert_eq!(still.rgba, opaque_rgba);
        assert!(still.path_traced && still.exposure_locked);
        assert_eq!(still.samples_per_pixel, 512);
        assert!(!session.join(&result.file).exists());

        let escaping = UnrealCinematicCaptureResult {
            file: "../cinematic-capture-0000000000000007.png".to_owned(),
            ..result.clone()
        };
        assert!(take_cinematic_capture_image(session, &escaping).is_err());
        let failed = UnrealCinematicCaptureResult {
            error: "superseded".to_owned(),
            ..result.clone()
        };
        assert_eq!(
            take_cinematic_capture_image(session, &failed)
                .unwrap_err()
                .to_string(),
            "superseded"
        );
        let progress = UnrealCinematicCaptureProgress {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
            phase: "accumulating".to_owned(),
            fraction: 0.4,
            samples: 200,
            target_samples: 512,
            path_traced: true,
        };
        fs::write(
            session.join(CINEMATIC_CAPTURE_PROGRESS_FILE),
            serde_json::to_vec(&progress).unwrap(),
        )
        .unwrap();
        assert_eq!(read_cinematic_capture_progress(session).unwrap(), progress);
    }

    #[test]
    fn capture_reports_a_stopped_viewer_and_a_cancelled_render() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let request = UnrealCinematicCaptureRequest {
            protocol_version: PROTOCOL_VERSION,
            sequence: 1,
            width: 8,
            height: 8,
            camera: UnrealCinematicCamera {
                position_cm: [0.0; 3],
                forward: [1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                horizontal_field_of_view_degrees: 60.0,
                projection_offset: [0.0; 2],
                sun_direction: None,
                sun_color_linear: None,
                daylight: None,
            },
            projection: UnrealCinematicProjection::default(),
            lens: UnrealCinematicLens::PINHOLE,
            render: UnrealCinematicRenderSettings {
                path_tracing: false,
                samples_per_pixel: 1,
                max_bounces: 1,
                denoise: false,
                warmup_frames: 1,
                reference_atmosphere: false,
                fixed_ev100: None,
            },
        };
        // No renderer-status.json: the viewer is not alive.
        let sequencer = std::sync::atomic::AtomicU64::new(1);
        let link = CinematicViewerLink {
            session_dir: session,
            sequencer: &sequencer,
            process_id: None,
        };
        let error = capture_cinematic_still(&link, &request, &|| false, &mut |_| {}).unwrap_err();
        assert!(matches!(error, CinematicCaptureError::ViewerStopped));

        fs::write(session.join(RENDERER_STATUS_FILE), b"{}").unwrap();
        let error = capture_cinematic_still(&link, &request, &|| true, &mut |_| {}).unwrap_err();
        assert!(matches!(error, CinematicCaptureError::Cancelled));
        let cancel: UnrealCinematicCaptureCancel = serde_json::from_slice(
            &fs::read(session.join(CINEMATIC_CAPTURE_REQUEST_FILE)).unwrap(),
        )
        .unwrap();
        assert!(cancel.cancel && cancel.sequence == 2);
    }

    #[test]
    fn stale_heartbeat_counts_as_a_stall_only_while_the_process_runs() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let sequencer = std::sync::atomic::AtomicU64::new(0);
        let heartbeat = session.join(RENDERER_STATUS_FILE);
        fs::write(&heartbeat, b"{}").unwrap();
        let stale = SystemTime::now() - Duration::from_secs(30);
        File::options()
            .write(true)
            .open(&heartbeat)
            .unwrap()
            .set_modified(stale)
            .unwrap();
        let mut link = CinematicViewerLink {
            session_dir: session,
            sequencer: &sequencer,
            process_id: None,
        };
        assert_eq!(viewer_liveness(&link), ViewerLiveness::Gone);
        link.process_id = Some(std::process::id());
        assert_eq!(viewer_liveness(&link), ViewerLiveness::Stalled);
        // A finished child is gone even though its id is known.
        let mut exit = if cfg!(windows) {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "exit 0"]);
            command
        } else {
            std::process::Command::new("true")
        };
        let mut child = exit.spawn().unwrap();
        let exited = child.id();
        child.wait().unwrap();
        link.process_id = Some(exited);
        assert_eq!(viewer_liveness(&link), ViewerLiveness::Gone);
        // A stall longer than the compile allowance is a dead viewer.
        link.process_id = Some(std::process::id());
        File::options()
            .write(true)
            .open(&heartbeat)
            .unwrap()
            .set_modified(SystemTime::now() - VIEWER_STALL_TIMEOUT - Duration::from_secs(1))
            .unwrap();
        assert_eq!(viewer_liveness(&link), ViewerLiveness::Gone);
        // A fresh heartbeat needs no process.
        fs::write(&heartbeat, b"{}").unwrap();
        link.process_id = None;
        assert_eq!(viewer_liveness(&link), ViewerLiveness::Responsive);
    }

    #[test]
    fn a_stalled_viewer_is_reported_as_compiling_shaders() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let heartbeat = session.join(RENDERER_STATUS_FILE);
        fs::write(&heartbeat, b"{}").unwrap();
        File::options()
            .write(true)
            .open(&heartbeat)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        let sequencer = std::sync::atomic::AtomicU64::new(1);
        let link = CinematicViewerLink {
            session_dir: session,
            sequencer: &sequencer,
            process_id: Some(std::process::id()),
        };
        let request = UnrealCinematicCaptureRequest {
            protocol_version: PROTOCOL_VERSION,
            sequence: 1,
            width: 8,
            height: 8,
            camera: UnrealCinematicCamera {
                position_cm: [0.0; 3],
                forward: [1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                horizontal_field_of_view_degrees: 60.0,
                projection_offset: [0.0; 2],
                sun_direction: None,
                sun_color_linear: None,
                daylight: None,
            },
            projection: UnrealCinematicProjection::default(),
            lens: UnrealCinematicLens::PINHOLE,
            render: UnrealCinematicRenderSettings {
                path_tracing: true,
                samples_per_pixel: 64,
                max_bounces: 8,
                denoise: true,
                warmup_frames: 30,
                reference_atmosphere: false,
                fixed_ev100: None,
            },
        };
        let mut phases = Vec::new();
        let polls = std::cell::Cell::new(0u32);
        let error = capture_cinematic_still(
            &link,
            &request,
            &|| {
                polls.set(polls.get() + 1);
                polls.get() > 8
            },
            &mut |update| {
                phases.push((
                    update.phase.clone(),
                    update.target_samples,
                    update.path_traced,
                ))
            },
        )
        .unwrap_err();
        assert!(matches!(error, CinematicCaptureError::Cancelled));
        // Reported once, not on every poll, and with the request's targets.
        assert_eq!(
            phases,
            vec![(CINEMATIC_PHASE_COMPILING_SHADERS.to_owned(), 64, true)]
        );
    }

    #[test]
    fn whole_image_render_stitches_tiles_from_a_fake_viewer() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path().to_path_buf();
        fs::write(session.join(RENDERER_STATUS_FILE), b"{}").unwrap();
        let sequencer = std::sync::atomic::AtomicU64::new(0);
        let spec = CinematicRenderSpec {
            width: 600,
            height: 400,
            camera: UnrealCinematicCamera {
                position_cm: [0.0; 3],
                forward: [1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                horizontal_field_of_view_degrees: 60.0,
                projection_offset: [0.0; 2],
                sun_direction: None,
                sun_color_linear: None,
                daylight: None,
            },
            lens: UnrealCinematicLens::PINHOLE,
            render: UnrealCinematicRenderSettings {
                path_tracing: true,
                samples_per_pixel: 64,
                max_bounces: 8,
                denoise: true,
                warmup_frames: 30,
                reference_atmosphere: false,
                fixed_ev100: None,
            },
            max_render_pixels: 70_000,
        };
        let plan = CinematicTilePlan::plan(600, 400, 70_000, 8192);
        assert!(plan.is_tiled());
        let expected_requests = plan.tile_count() + 1;
        // A fake viewer answering each request with a flat tile whose colour
        // encodes the request sequence, and the pilot with a locked exposure.
        let viewer_session = session.clone();
        let viewer = std::thread::spawn(move || {
            let mut answered = 0u64;
            let mut requests = Vec::new();
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
                fs::write(viewer_session.join(RENDERER_STATUS_FILE), b"{}").unwrap();
                let Ok(bytes) = fs::read(viewer_session.join(CINEMATIC_CAPTURE_REQUEST_FILE))
                else {
                    continue;
                };
                let Ok(request) = serde_json::from_slice::<UnrealCinematicCaptureRequest>(&bytes)
                else {
                    continue;
                };
                if request.sequence <= answered {
                    continue;
                }
                answered = request.sequence;
                let shade = (request.sequence * 15) as u8;
                let pixels = vec![shade; request.width as usize * request.height as usize * 4];
                fs::write(
                    viewer_session.join(cinematic_capture_file_name(request.sequence)),
                    encode_rgba_texture_png(request.width, request.height, &pixels).unwrap(),
                )
                .unwrap();
                let result = UnrealCinematicCaptureResult {
                    protocol_version: PROTOCOL_VERSION,
                    sequence: request.sequence,
                    file: cinematic_capture_file_name(request.sequence),
                    width: request.width,
                    height: request.height,
                    error: String::new(),
                    path_traced: true,
                    samples_per_pixel: request.render.samples_per_pixel,
                    exposure_locked: true,
                    exposure_ev100: request.render.fixed_ev100.unwrap_or(7.5),
                    render_seconds: 1.0,
                };
                fs::write(
                    viewer_session.join(CINEMATIC_CAPTURE_RESULT_FILE),
                    serde_json::to_vec(&result).unwrap(),
                )
                .unwrap();
                requests.push(request);
                if requests.len() == expected_requests {
                    break;
                }
            }
            requests
        });
        let mut reports = Vec::new();
        let link = CinematicViewerLink {
            session_dir: &session,
            sequencer: &sequencer,
            process_id: None,
        };
        let image = render_cinematic_image(&link, &spec, &|| false, &mut |update| {
            reports.push(update.fraction);
        })
        .unwrap();
        let requests = viewer.join().unwrap();
        assert_eq!(requests.len(), expected_requests);
        // The pilot is small, cheap and meters for itself; the tiles inherit
        // its exposure and render at their padded sizes.
        let pilot = &requests[0];
        assert_eq!((pilot.width, pilot.height), (600, 400));
        assert_eq!(pilot.render.samples_per_pixel, 16);
        assert_eq!(pilot.render.fixed_ev100, None);
        assert!(!pilot.render.denoise);
        for (index, tile_request) in requests[1..].iter().enumerate() {
            let tile = plan.tile(index, 60f32.to_radians());
            assert_eq!(
                (tile_request.width, tile_request.height),
                (tile.render_width, tile.render_height)
            );
            assert_eq!(tile_request.projection, tile.projection);
            assert_eq!(tile_request.render.fixed_ev100, Some(7.5));
            assert_eq!(tile_request.render.samples_per_pixel, 64);
        }
        assert_eq!((image.width, image.height), (600, 400));
        assert!(image.path_traced);
        assert_eq!(image.exposure_ev100, 7.5);
        assert_eq!(image.samples_per_pixel, 64);
        // Each final pixel carries the shade of the tile that rendered it.
        for index in 0..plan.tile_count() {
            let tile = plan.tile(index, 60f32.to_radians());
            let shade = ((index as u64 + 2) * 15) as u8;
            let centre = ((tile.y + tile.core_height / 2) as usize * 600
                + (tile.x + tile.core_width / 2) as usize)
                * 4;
            assert_eq!(image.rgba[centre], shade, "tile {index}");
        }
        assert!(reports.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}
