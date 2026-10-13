//! Photos and video frames rendered by the embedded Unreal Engine viewer.
//!
//! The desktop app keeps the Java dialogs' four quality stops. When the Live
//! 3D Viewport is up, `Create photo` and `Create video` hand each image to the
//! viewer's cinematic capture (see ADR 0007) instead of the CPU renderer: the
//! path tracer with OIDN denoising when the GPU supports it, otherwise a
//! settled Lumen frame. Fisheye and spherical lenses have no Unreal
//! projection and stay on the CPU.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use sh3d_photo::{CancellationToken, PhotoCamera, PhotoDiagnostics, PhotoImage, PhotoSunSky};
use sh3d_unreal::{
    CinematicCaptureError, CinematicRenderProgress, CinematicRenderSpec, CinematicViewerLink,
    UnrealCinematicCamera, UnrealCinematicRenderSettings, render_cinematic_image,
    unsupported_cinematic_lens,
};

/// Everything a render thread needs to ask the running viewer for stills.
#[derive(Clone, Debug)]
pub struct CinematicCaptureSession {
    /// The viewer's session directory holding the capture protocol files.
    pub session_dir: PathBuf,
    /// Request sequences shared with every other capture of this session.
    pub sequencer: Arc<AtomicU64>,
    /// Captures in flight, shared with the viewer owner so it tolerates the
    /// engine blocking on a shader compile while one runs.
    pub captures_in_flight: Arc<AtomicUsize>,
    /// The viewer process, so a capture can tell a shader-compile stall from
    /// a dead viewer.
    pub viewer_process_id: Option<u32>,
    /// The viewer reported it can path trace; otherwise it settles Lumen.
    pub path_tracing: bool,
    /// Largest render per capture; larger images are tiled.
    pub max_render_pixels: u64,
}

/// Counts one capture as in flight for as long as it lives.
pub struct CinematicCaptureGuard(Arc<AtomicUsize>);

impl CinematicCaptureGuard {
    #[must_use]
    pub fn new(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}

impl Drop for CinematicCaptureGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl CinematicCaptureSession {
    /// The renderer name shown while an image is being created.
    #[must_use]
    pub fn renderer_label(&self) -> &'static str {
        cinematic_renderer_label(self.path_tracing)
    }

    fn viewer_link(&self) -> CinematicViewerLink<'_> {
        CinematicViewerLink {
            session_dir: &self.session_dir,
            sequencer: self.sequencer.as_ref(),
            process_id: self.viewer_process_id,
        }
    }
}

/// Label for the Unreal renderer that produces an image.
#[must_use]
pub const fn cinematic_renderer_label(path_traced: bool) -> &'static str {
    if path_traced {
        "Unreal Engine path tracing"
    } else {
        "Unreal Engine Lumen"
    }
}

/// Unreal render effort for the four quality stops of `Create photo`.
///
/// Quality 0 keeps the viewer's real-time Lumen look and only lets it settle;
/// the higher stops path trace with more samples and bounces, always through
/// the OIDN denoiser, and the best one traces the sky atmosphere per sample.
/// The viewer settles Lumen instead when its GPU can't path trace.
#[must_use]
pub fn cinematic_photo_render_settings(quality: u32) -> UnrealCinematicRenderSettings {
    cinematic_render_settings(quality, [90, 128, 512, 2048])
}

/// Unreal render effort per frame of `Create video`, lighter than a photo
/// because a video renders hundreds of frames.
#[must_use]
pub fn cinematic_video_render_settings(quality: u32) -> UnrealCinematicRenderSettings {
    cinematic_render_settings(quality, [24, 64, 256, 1024])
}

fn cinematic_render_settings(quality: u32, effort: [u32; 4]) -> UnrealCinematicRenderSettings {
    let quality = quality.min(3) as usize;
    UnrealCinematicRenderSettings {
        path_tracing: quality >= 1,
        samples_per_pixel: if quality >= 1 { effort[quality] } else { 1 },
        max_bounces: match quality {
            0 | 1 => 8,
            2 => 16,
            _ => 32,
        },
        denoise: quality >= 1,
        warmup_frames: effort[0],
        reference_atmosphere: quality >= 3,
        fixed_ev100: None,
    }
}

/// Why the viewer can't render this camera, or `None` when it can.
#[must_use]
pub fn cinematic_camera_unavailable_reason(camera: &PhotoCamera) -> Option<String> {
    unsupported_cinematic_lens(camera.lens)
        .map(|lens| format!("Unreal Engine can't render a {lens} image; using the CPU renderer"))
}

/// Size and effort of one image asked of the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CinematicFrameRequest {
    pub width: u32,
    pub height: u32,
    pub render: UnrealCinematicRenderSettings,
}

/// Renders one image of `camera` through the viewer.
///
/// Blocks the calling thread until the viewer answers, `cancellation` fires
/// or the viewer stops. `progress` receives the whole-image fraction.
pub fn render_cinematic_photo(
    session: &CinematicCaptureSession,
    camera: &PhotoCamera,
    sun_sky: Option<&PhotoSunSky>,
    frame: CinematicFrameRequest,
    cancellation: Option<&CancellationToken>,
    progress: &mut dyn FnMut(&CinematicRenderProgress),
) -> Result<PhotoImage, CinematicCaptureError> {
    let (unreal_camera, lens) = UnrealCinematicCamera::from_photo_camera(camera, sun_sky)
        .ok_or_else(|| {
            CinematicCaptureError::UnsupportedLens(
                unsupported_cinematic_lens(camera.lens).unwrap_or("unsupported"),
            )
        })?;
    let spec = CinematicRenderSpec {
        width: frame.width,
        height: frame.height,
        camera: unreal_camera,
        lens,
        render: frame.render,
        max_render_pixels: session.max_render_pixels,
    };
    let cancelled = || cancellation.is_some_and(CancellationToken::is_cancelled);
    let _in_flight = CinematicCaptureGuard::new(Arc::clone(&session.captures_in_flight));
    let image = render_cinematic_image(&session.viewer_link(), &spec, &cancelled, progress)?;
    Ok(PhotoImage {
        width: image.width,
        height: image.height,
        rgba: image.rgba,
        diagnostics: PhotoDiagnostics::default(),
    })
}

/// Whether a failed Unreal render should be retried on the CPU. Cancelled
/// renders and unsupported lenses are the caller's decision.
#[must_use]
pub fn cinematic_error_allows_cpu_fallback(error: &CinematicCaptureError) -> bool {
    !matches!(error, CinematicCaptureError::Cancelled)
}

#[cfg(test)]
mod tests {
    use glam::Mat4;
    use sh3d_photo::PhotoLens;

    use super::*;

    #[test]
    fn photo_quality_stops_escalate_from_settled_lumen_to_reference_path_tracing() {
        let settings: Vec<_> = (0..4).map(cinematic_photo_render_settings).collect();
        assert!(!settings[0].path_tracing);
        assert_eq!(settings[0].warmup_frames, 90);
        assert!(settings[1..].iter().all(|settings| settings.path_tracing));
        assert!(settings[1..].iter().all(|settings| settings.denoise));
        assert_eq!(
            settings
                .iter()
                .map(|s| s.samples_per_pixel)
                .collect::<Vec<_>>(),
            [1, 128, 512, 2048]
        );
        assert!(
            settings
                .windows(2)
                .all(|pair| pair[0].max_bounces <= pair[1].max_bounces)
        );
        assert!(settings[..3].iter().all(|s| !s.reference_atmosphere));
        assert!(settings[3].reference_atmosphere);
        assert!(settings.iter().all(|s| s.fixed_ev100.is_none()));
        assert_eq!(
            cinematic_photo_render_settings(99),
            cinematic_photo_render_settings(3)
        );
    }

    #[test]
    fn video_frames_spend_less_than_photos_at_every_stop() {
        for quality in 0..4 {
            let photo = cinematic_photo_render_settings(quality);
            let video = cinematic_video_render_settings(quality);
            assert_eq!(photo.path_tracing, video.path_tracing);
            assert!(video.samples_per_pixel <= photo.samples_per_pixel);
            assert!(video.warmup_frames <= photo.warmup_frames);
        }
    }

    #[test]
    fn labels_and_lens_gates_follow_the_viewer_capabilities() {
        assert_eq!(cinematic_renderer_label(true), "Unreal Engine path tracing");
        assert_eq!(cinematic_renderer_label(false), "Unreal Engine Lumen");
        let camera = |lens| PhotoCamera {
            camera_to_world: Mat4::IDENTITY,
            horizontal_field_of_view_radians: 1.0,
            projection_offset: [0.0; 2],
            lens,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        assert_eq!(
            cinematic_camera_unavailable_reason(&camera(PhotoLens::Pinhole)),
            None
        );
        assert_eq!(
            cinematic_camera_unavailable_reason(&camera(PhotoLens::ThinLens)),
            None
        );
        assert!(
            cinematic_camera_unavailable_reason(&camera(PhotoLens::Fisheye))
                .unwrap()
                .contains("fisheye")
        );
        assert!(
            cinematic_camera_unavailable_reason(&camera(PhotoLens::Spherical))
                .unwrap()
                .contains("spherical")
        );
        assert!(!cinematic_error_allows_cpu_fallback(
            &CinematicCaptureError::Cancelled
        ));
        assert!(cinematic_error_allows_cpu_fallback(
            &CinematicCaptureError::ViewerStopped
        ));
    }

    #[test]
    fn unsupported_lenses_fail_before_touching_the_viewer() {
        let session = CinematicCaptureSession {
            session_dir: std::env::temp_dir().join("sh3d-no-such-viewer-session"),
            sequencer: Arc::new(AtomicU64::new(0)),
            captures_in_flight: Arc::new(AtomicUsize::new(0)),
            viewer_process_id: None,
            path_tracing: true,
            max_render_pixels: 2_000_000,
        };
        let camera = PhotoCamera {
            camera_to_world: Mat4::IDENTITY,
            horizontal_field_of_view_radians: 1.0,
            projection_offset: [0.0; 2],
            lens: PhotoLens::Fisheye,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        let error = render_cinematic_photo(
            &session,
            &camera,
            None,
            CinematicFrameRequest {
                width: 8,
                height: 8,
                render: cinematic_photo_render_settings(1),
            },
            None,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(
            error,
            CinematicCaptureError::UnsupportedLens("fisheye")
        ));
        assert_eq!(
            session.sequencer.load(std::sync::atomic::Ordering::Acquire),
            0
        );
    }
}
