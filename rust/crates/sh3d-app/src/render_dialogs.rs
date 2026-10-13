//! Presentation helpers shared by the `Create photo` and `Create video`
//! dialogs: the camera's wall-clock editing, the wording of the four quality
//! stops, photo size presets, preview fitting and the progress lines both the
//! Unreal and CPU renderers report while an image is being made.

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use eframe::egui::Vec2;
use sh3d_core::AspectRatio;
use sh3d_photo::PhotoProgress;
use sh3d_unreal::{
    CINEMATIC_PHASE_COMPILING_SHADERS, CinematicRenderProgress, UnrealCinematicRenderSettings,
};

/// What a render worker tells its dialog between the start and the result.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderProgressReport {
    /// 0..=1 over the whole image or video.
    pub fraction: f32,
    /// One line describing the current step, empty when nothing is known yet.
    pub detail: String,
}

impl RenderProgressReport {
    #[must_use]
    pub fn new(fraction: f32, detail: impl Into<String>) -> Self {
        Self {
            fraction: fraction.clamp(0.0, 1.0),
            detail: detail.into(),
        }
    }
}

/// Wording shown while the host waits for the viewer's blocked game thread.
pub const COMPILING_SHADERS_DETAIL: &str =
    "Compiling ray tracing shaders — only the first render on this computer waits for this…";

/// The camera's time as the UTC wall clock Java's `Camera.getTime` encodes.
#[must_use]
pub fn camera_wall_time(time_millis: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(time_millis).unwrap_or(DateTime::UNIX_EPOCH)
}

/// Year, month and day of the camera time.
#[must_use]
pub fn camera_date_parts(time_millis: i64) -> (i32, u32, u32) {
    let date_time = camera_wall_time(time_millis);
    (date_time.year(), date_time.month(), date_time.day())
}

/// Hour and minute of the camera time.
#[must_use]
pub fn camera_time_parts(time_millis: i64) -> (u32, u32) {
    let date_time = camera_wall_time(time_millis);
    (date_time.hour(), date_time.minute())
}

/// The camera time moved to another calendar day, keeping its time of day.
/// Days past the end of the month clamp to the month's last day.
#[must_use]
pub fn camera_time_with_date(time_millis: i64, year: i32, month: u32, day: u32) -> i64 {
    let date_time = camera_wall_time(time_millis);
    let month = month.clamp(1, 12);
    let mut day = day.clamp(1, 31);
    let date = loop {
        if let Some(date) = NaiveDate::from_ymd_opt(year, month, day) {
            break date;
        }
        day -= 1;
    };
    date.and_hms_milli_opt(
        date_time.hour(),
        date_time.minute(),
        date_time.second(),
        date_time.timestamp_subsec_millis(),
    )
    .map_or(time_millis, |date_time| {
        date_time.and_utc().timestamp_millis()
    })
}

/// The camera time moved to another time of day, keeping its calendar day.
#[must_use]
pub fn camera_time_with_time(time_millis: i64, hour: u32, minute: u32) -> i64 {
    let date_time = camera_wall_time(time_millis);
    date_time
        .date_naive()
        .and_hms_milli_opt(
            hour.min(23),
            minute.min(59),
            date_time.second(),
            date_time.timestamp_subsec_millis(),
        )
        .map_or(time_millis, |date_time| {
            date_time.and_utc().timestamp_millis()
        })
}

/// One line describing where an Unreal render is.
#[must_use]
pub fn cinematic_progress_detail(progress: &CinematicRenderProgress) -> String {
    if progress.phase == CINEMATIC_PHASE_COMPILING_SHADERS {
        return COMPILING_SHADERS_DETAIL.to_owned();
    }
    let mut parts = Vec::with_capacity(3);
    parts.push(match progress.phase.as_str() {
        "preparing" => "Preparing the scene".to_owned(),
        "metering" => "Metering the exposure".to_owned(),
        "locking" => "Locking the exposure".to_owned(),
        "accumulating" if progress.path_traced => "Path tracing".to_owned(),
        "accumulating" => "Settling Lumen lighting".to_owned(),
        "capturing" if progress.path_traced => "Denoising and reading back".to_owned(),
        "capturing" => "Reading back the image".to_owned(),
        other => capitalize(other),
    });
    if progress.tile_count > 1 {
        parts.push(format!(
            "tile {}/{}",
            progress.tile.saturating_add(1).min(progress.tile_count),
            progress.tile_count
        ));
    }
    if progress.path_traced && progress.target_samples > 1 {
        parts.push(format!(
            "{}/{} samples per pixel",
            progress.samples.min(progress.target_samples),
            progress.target_samples
        ));
    }
    parts.join(" · ")
}

/// One line describing where a CPU render is.
#[must_use]
pub fn cpu_progress_detail(progress: &PhotoProgress) -> String {
    if progress.total_rows == 0 {
        return "Rendering on the CPU".to_owned();
    }
    format!(
        "Rendering on the CPU · row {}/{}",
        progress.completed_rows.min(progress.total_rows),
        progress.total_rows
    )
}

fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// A quality stop as the dialogs present it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityStop {
    pub label: &'static str,
    pub hint: String,
}

const QUALITY_LABELS: [&str; 4] = ["Fast", "Good", "Better", "Best"];

/// The four photo quality stops, worded for the renderer that will run them.
#[must_use]
pub fn photo_quality_stops(
    unreal: bool,
    settings: impl Fn(u32) -> UnrealCinematicRenderSettings,
) -> [QualityStop; 4] {
    std::array::from_fn(|quality| QualityStop {
        label: QUALITY_LABELS[quality],
        hint: if unreal {
            unreal_quality_hint(&settings(quality as u32))
        } else {
            cpu_photo_quality_hint(quality as u32)
        },
    })
}

/// The four video quality stops, worded for the renderer that will run them.
#[must_use]
pub fn video_quality_stops(
    renderer: &str,
    settings: impl Fn(u32) -> UnrealCinematicRenderSettings,
) -> [QualityStop; 4] {
    std::array::from_fn(|quality| QualityStop {
        label: QUALITY_LABELS[quality],
        hint: match renderer {
            "Unreal" => unreal_quality_hint(&settings(quality as u32)),
            "GPU" => match quality {
                0 => "Hardware rasterizer".to_owned(),
                1 | 2 => "Hardware rasterizer with soft shadows".to_owned(),
                _ => "Hardware rasterizer with 4x MSAA".to_owned(),
            },
            _ => cpu_photo_quality_hint(quality as u32),
        },
    })
}

fn unreal_quality_hint(settings: &UnrealCinematicRenderSettings) -> String {
    if !settings.path_tracing {
        return format!(
            "Real-time Lumen lighting, settled over {} frames",
            settings.warmup_frames
        );
    }
    let mut hint = format!(
        "Path traced, {} samples per pixel, {} bounces",
        settings.samples_per_pixel, settings.max_bounces
    );
    if settings.denoise {
        hint.push_str(", denoised");
    }
    if settings.reference_atmosphere {
        hint.push_str(", reference sky");
    }
    hint
}

fn cpu_photo_quality_hint(quality: u32) -> String {
    match quality {
        0 => "Plain CPU rendering".to_owned(),
        1 => "Antialiased CPU rendering".to_owned(),
        2 => "SunFlow-compatible ray tracing".to_owned(),
        _ => "SunFlow-compatible ray tracing with soft shadows".to_owned(),
    }
}

/// A common output size the photo dialog offers as a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhotoSizePreset {
    pub label: &'static str,
    pub width: u32,
    pub height: u32,
    pub aspect_ratio: AspectRatio,
}

pub const PHOTO_SIZE_PRESETS: [PhotoSizePreset; 4] = [
    PhotoSizePreset {
        label: "HD",
        width: 1280,
        height: 720,
        aspect_ratio: AspectRatio::Ratio16To9,
    },
    PhotoSizePreset {
        label: "Full HD",
        width: 1920,
        height: 1080,
        aspect_ratio: AspectRatio::Ratio16To9,
    },
    PhotoSizePreset {
        label: "4K",
        width: 3840,
        height: 2160,
        aspect_ratio: AspectRatio::Ratio16To9,
    },
    PhotoSizePreset {
        label: "Square",
        width: 2048,
        height: 2048,
        aspect_ratio: AspectRatio::SquareRatio,
    },
];

/// The largest box of `width:height` proportions that fits `bounds`, never
/// shorter than `min_height` so a panoramic preview keeps a usable height.
#[must_use]
pub fn fit_preview_size(width: u32, height: u32, bounds: Vec2, min_height: f32) -> Vec2 {
    let ratio = width.max(1) as f32 / height.max(1) as f32;
    let mut size = Vec2::new(bounds.x, bounds.x / ratio);
    if size.y > bounds.y {
        size = Vec2::new(bounds.y * ratio, bounds.y);
    }
    if size.y < min_height {
        size.y = min_height.min(bounds.y);
    }
    size
}

/// `elapsed` as the dialogs print it next to a progress bar.
#[must_use]
pub fn elapsed_label(elapsed: std::time::Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3_600 {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {:02} min", seconds / 3_600, seconds % 3_600 / 60)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn progress(phase: &str, path_traced: bool) -> CinematicRenderProgress {
        CinematicRenderProgress {
            fraction: 0.5,
            tile: 0,
            tile_count: 1,
            phase: phase.to_owned(),
            samples: 37,
            target_samples: 128,
            path_traced,
        }
    }

    #[test]
    fn camera_time_edits_keep_the_other_half_of_the_clock() {
        // 2024-02-29 13:45:30.250 UTC
        let time = 1_709_214_330_250;
        assert_eq!(camera_date_parts(time), (2024, 2, 29));
        assert_eq!(camera_time_parts(time), (13, 45));
        let moved = camera_time_with_date(time, 2023, 2, 31);
        assert_eq!(camera_date_parts(moved), (2023, 2, 28));
        assert_eq!(camera_time_parts(moved), (13, 45));
        assert_eq!(camera_wall_time(moved).timestamp_subsec_millis(), 250);
        let evening = camera_time_with_time(time, 23, 61);
        assert_eq!(camera_time_parts(evening), (23, 59));
        assert_eq!(camera_date_parts(evening), (2024, 2, 29));
    }

    #[test]
    fn stalled_viewer_progress_explains_the_shader_compile() {
        let detail = cinematic_progress_detail(&progress(CINEMATIC_PHASE_COMPILING_SHADERS, true));
        assert_eq!(detail, COMPILING_SHADERS_DETAIL);
        assert!(detail.contains("first render"));
    }

    #[test]
    fn path_traced_progress_lists_phase_tile_and_samples() {
        let mut update = progress("accumulating", true);
        update.tile = 1;
        update.tile_count = 4;
        assert_eq!(
            cinematic_progress_detail(&update),
            "Path tracing · tile 2/4 · 37/128 samples per pixel"
        );
        assert_eq!(
            cinematic_progress_detail(&progress("capturing", true)),
            "Denoising and reading back · 37/128 samples per pixel"
        );
    }

    #[test]
    fn lumen_progress_never_mentions_samples() {
        let mut update = progress("accumulating", false);
        update.target_samples = 1;
        assert_eq!(
            cinematic_progress_detail(&update),
            "Settling Lumen lighting"
        );
        assert_eq!(
            cinematic_progress_detail(&progress("metering", false)),
            "Metering the exposure"
        );
        assert_eq!(cinematic_progress_detail(&progress("odd", false)), "Odd");
    }

    #[test]
    fn cpu_progress_counts_rows() {
        assert_eq!(
            cpu_progress_detail(&PhotoProgress {
                completed_rows: 12,
                total_rows: 720,
                fraction: 0.0,
            }),
            "Rendering on the CPU · row 12/720"
        );
        assert_eq!(
            cpu_progress_detail(&PhotoProgress {
                completed_rows: 0,
                total_rows: 0,
                fraction: 0.0,
            }),
            "Rendering on the CPU"
        );
    }

    #[test]
    fn quality_stops_describe_the_renderer_that_runs_them() {
        let settings = |quality: u32| UnrealCinematicRenderSettings {
            path_tracing: quality >= 1,
            samples_per_pixel: [1, 128, 512, 2048][quality as usize],
            max_bounces: 8,
            denoise: quality >= 1,
            warmup_frames: 90,
            reference_atmosphere: quality == 3,
            fixed_ev100: None,
        };
        let unreal = photo_quality_stops(true, settings);
        assert_eq!(unreal[0].label, "Fast");
        assert_eq!(
            unreal[0].hint,
            "Real-time Lumen lighting, settled over 90 frames"
        );
        assert_eq!(
            unreal[3].hint,
            "Path traced, 2048 samples per pixel, 8 bounces, denoised, reference sky"
        );
        let cpu = photo_quality_stops(false, settings);
        assert_eq!(cpu[2].hint, "SunFlow-compatible ray tracing");
        let gpu = video_quality_stops("GPU", settings);
        assert_eq!(gpu[3].hint, "Hardware rasterizer with 4x MSAA");
        assert_eq!(
            video_quality_stops("SunFlow", settings)[0].hint,
            cpu[0].hint
        );
    }

    #[test]
    fn preview_fits_the_requested_proportions() {
        let bounds = Vec2::new(520.0, 300.0);
        assert_eq!(
            fit_preview_size(1920, 1080, bounds, 120.0),
            Vec2::new(520.0, 292.5)
        );
        assert_eq!(
            fit_preview_size(1000, 1000, bounds, 120.0),
            Vec2::new(300.0, 300.0)
        );
        let panorama = fit_preview_size(4000, 400, bounds, 120.0);
        assert_eq!(panorama, Vec2::new(520.0, 120.0));
    }

    #[test]
    fn elapsed_labels_switch_units() {
        assert_eq!(elapsed_label(Duration::from_secs(42)), "42 s");
        assert_eq!(elapsed_label(Duration::from_secs(125)), "2 min 05 s");
        assert_eq!(elapsed_label(Duration::from_secs(3_720)), "1 h 02 min");
    }
}
