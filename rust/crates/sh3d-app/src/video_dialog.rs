//! Source-derived state model for the desktop `Create video` workflow.
//!
//! Rendering and QuickTime encoding live in `sh3d-video`; this module keeps
//! Swing's observable preset order and camera-path editing semantics isolated
//! from the eventual custom-painted dialog.

use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, Timelike, Utc};
use sh3d_core::{AspectRatio, Camera, CameraKind, CameraLens, Home, HomeObject};
use sh3d_photo::PhotoSunSky;
use sh3d_video::{VideoPathOptions, interpolate_camera_path};

pub const VIDEO_QUALITY_LEVEL_COUNT: u32 = 4;
pub const VIDEO_RENDERERS: [&str; 2] = ["GPU", "SunFlow"];
pub const VIDEO_STOP_CONFIRM_DELAY: Duration = Duration::from_secs(30);
pub const VIDEO_PLAYBACK_FRAME_RATE: u32 = 12;
pub const VIDEO_PLAYBACK_FRAME_INTERVAL: Duration =
    Duration::from_nanos(1_000_000_000 / VIDEO_PLAYBACK_FRAME_RATE as u64);
const VIDEO_PLAYBACK_SEEK_FRAMES: usize = 10;
const VIDEO_PLAYBACK_MAX_FRAMES: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoToolbarAction {
    DeleteCameraPath,
    SkipBackward,
    SeekBackward,
    Record,
    PlaybackPause,
    SeekForward,
    SkipForward,
    DeleteLastRecord,
}

impl VideoToolbarAction {
    #[must_use]
    pub const fn tooltip(self, playing: bool) -> &'static str {
        match self {
            Self::DeleteCameraPath => "Delete recorded camera path",
            Self::SkipBackward => "Skip to animation start",
            Self::SeekBackward => "Playback animation backward quickly",
            Self::Record => "Add current camera location to animation",
            Self::PlaybackPause if playing => "Pause animation",
            Self::PlaybackPause => "Playback animation",
            Self::SeekForward => "Playback animation forward quickly",
            Self::SkipForward => "Skip to animation end",
            Self::DeleteLastRecord => "Delete last recorded camera location",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoToolbarItem {
    Action(VideoToolbarAction),
    Separator,
}

pub const VIDEO_TOOLBAR_ITEMS: [VideoToolbarItem; 10] = [
    VideoToolbarItem::Action(VideoToolbarAction::DeleteCameraPath),
    VideoToolbarItem::Separator,
    VideoToolbarItem::Action(VideoToolbarAction::SkipBackward),
    VideoToolbarItem::Action(VideoToolbarAction::SeekBackward),
    VideoToolbarItem::Action(VideoToolbarAction::Record),
    VideoToolbarItem::Action(VideoToolbarAction::PlaybackPause),
    VideoToolbarItem::Action(VideoToolbarAction::SeekForward),
    VideoToolbarItem::Action(VideoToolbarAction::SkipForward),
    VideoToolbarItem::Separator,
    VideoToolbarItem::Action(VideoToolbarAction::DeleteLastRecord),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoPreset {
    pub width: u32,
    pub height: u32,
    pub aspect_ratio: AspectRatio,
    pub frame_rate: u32,
    pub aspect_label: &'static str,
}

impl VideoPreset {
    #[must_use]
    pub fn label(self) -> String {
        format!(
            "{}x{} pixels - {} - {} frames/second",
            self.width, self.height, self.aspect_label, self.frame_rate
        )
    }
}

pub const VIDEO_PRESETS: [VideoPreset; 15] = [
    preset(176, 132, AspectRatio::Ratio4To3, 12, "4:3"),
    preset(320, 240, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(480, 360, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(640, 480, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(720, 540, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(1024, 768, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(1280, 960, AspectRatio::Ratio4To3, 25, "4:3"),
    preset(720, 405, AspectRatio::Ratio16To9, 25, "16:9"),
    preset(1280, 536, AspectRatio::Ratio24To10, 25, "2.40:1"),
    preset(1280, 720, AspectRatio::Ratio16To9, 25, "16:9"),
    preset(1920, 800, AspectRatio::Ratio24To10, 25, "2.40:1"),
    preset(1920, 1080, AspectRatio::Ratio16To9, 25, "16:9"),
    preset(3840, 2160, AspectRatio::Ratio16To9, 25, "16:9"),
    preset(4096, 1728, AspectRatio::Ratio24To10, 25, "2.40:1"),
    preset(7680, 4320, AspectRatio::Ratio16To9, 25, "16:9"),
];

const fn preset(
    width: u32,
    height: u32,
    aspect_ratio: AspectRatio,
    frame_rate: u32,
    aspect_label: &'static str,
) -> VideoPreset {
    VideoPreset {
        width,
        height,
        aspect_ratio,
        frame_rate,
        aspect_label,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoDialogState {
    pub preset_index: usize,
    pub quality: u32,
    pub time_millis: i64,
    pub renderer: String,
    pub ceiling_light_enabled: bool,
    pub camera_path: Vec<Camera>,
    pub playback_index: usize,
    playback_frames: Vec<Camera>,
    playback_speed: f32,
    playback_running: bool,
    playback_next_frame: Option<Instant>,
}

impl VideoDialogState {
    #[must_use]
    pub fn from_home(home: &Home) -> Self {
        let environment = &home.environment;
        let preset_index = VIDEO_PRESETS
            .iter()
            .position(|preset| {
                preset.width == environment.video_width
                    && preset.aspect_ratio == environment.video_aspect_ratio
                    && preset.frame_rate == environment.video_frame_rate
            })
            // VideoPanel.getVideoFormat falls back to the first entry.
            .unwrap_or(0);
        let camera = match home.active_camera {
            CameraKind::Top => &home.top_camera,
            CameraKind::Observer => &home.observer_camera,
        };
        let mut state = Self {
            preset_index,
            quality: environment.video_quality.min(VIDEO_QUALITY_LEVEL_COUNT - 1),
            time_millis: environment
                .camera_path
                .first()
                .map_or(camera.time, |camera| camera.time),
            // Java projects generally persist "SunFlow" here. The Rust app
            // deliberately defaults existing projects to its hardware renderer;
            // users may still select the CPU compatibility renderer explicitly.
            renderer: "GPU".to_owned(),
            ceiling_light_enabled: environment.ceiling_light_color != 0,
            camera_path: environment.camera_path.clone(),
            playback_index: 0,
            playback_frames: Vec::new(),
            playback_speed: environment.video_speed,
            playback_running: false,
            playback_next_frame: None,
        };
        state.rebuild_playback(camera);
        state
    }

    #[must_use]
    pub fn preset(&self) -> VideoPreset {
        VIDEO_PRESETS[self.preset_index.min(VIDEO_PRESETS.len() - 1)]
    }

    pub fn select_preset(&mut self, preset_index: usize) {
        self.preset_index = preset_index.min(VIDEO_PRESETS.len() - 1);
    }

    pub fn set_quality(&mut self, quality: u32) {
        self.quality = quality.min(VIDEO_QUALITY_LEVEL_COUNT - 1);
    }

    #[must_use]
    pub fn advanced_controls_visible(&self) -> bool {
        self.quality >= 2
    }

    #[must_use]
    pub fn date_parts(&self) -> (i32, u32, u32) {
        let date_time = self.wall_time();
        (date_time.year(), date_time.month(), date_time.day())
    }

    #[must_use]
    pub fn time_parts(&self) -> (u32, u32) {
        let date_time = self.wall_time();
        (date_time.hour(), date_time.minute())
    }

    pub fn set_date_parts(&mut self, year: i32, month: u32, day: u32) {
        let date_time = self.wall_time();
        let month = month.clamp(1, 12);
        let mut day = day.clamp(1, 31);
        let date = loop {
            if let Some(date) = NaiveDate::from_ymd_opt(year, month, day) {
                break date;
            }
            day -= 1;
        };
        if let Some(date_time) = date.and_hms_milli_opt(
            date_time.hour(),
            date_time.minute(),
            date_time.second(),
            date_time.timestamp_subsec_millis(),
        ) {
            self.time_millis = date_time.and_utc().timestamp_millis();
        }
    }

    pub fn set_time_parts(&mut self, hour: u32, minute: u32) {
        let date_time = self.wall_time();
        if let Some(date_time) = date_time.date_naive().and_hms_milli_opt(
            hour.min(23),
            minute.min(59),
            date_time.second(),
            date_time.timestamp_subsec_millis(),
        ) {
            self.time_millis = date_time.and_utc().timestamp_millis();
        }
    }

    #[must_use]
    pub fn is_daylight(&self, home: &Home) -> bool {
        let mut camera = match home.active_camera {
            CameraKind::Top => home.top_camera.clone(),
            CameraKind::Observer => home.observer_camera.clone(),
        };
        camera.time = self.time_millis;
        PhotoSunSky::from_home_camera(home, &camera)
            .is_ok_and(|sun_sky| sun_sky.sun_elevation_radians > 0.0)
    }

    #[must_use]
    pub fn can_create(&self) -> bool {
        self.camera_path.len() >= 2
    }

    pub fn record_camera(&mut self, camera: &Camera, time: i64, renderer: Option<&str>) -> bool {
        if self
            .camera_path
            .last()
            .is_some_and(|last| same_camera_location(last, camera, time))
        {
            return false;
        }
        let mut recorded = camera.duplicate();
        recorded.lens = CameraLens::Pinhole;
        recorded.time = time;
        recorded.renderer = if self.camera_path.is_empty() {
            renderer.map(str::to_owned)
        } else {
            None
        };
        self.camera_path.push(recorded);
        let current = self
            .camera_path
            .last()
            .cloned()
            .unwrap_or_else(|| camera.clone());
        self.rebuild_playback(&current);
        true
    }

    pub fn delete_last_record(&mut self, current_camera: &Camera) -> Option<Camera> {
        let deleted = self.camera_path.pop();
        self.rebuild_playback(current_camera);
        deleted
    }

    pub fn delete_camera_path(&mut self) {
        self.camera_path.clear();
        self.playback_frames.clear();
        self.pause();
        self.playback_index = 0;
    }

    #[must_use]
    pub fn can_playback(&self) -> bool {
        self.camera_path.len() > 1 && !self.playback_frames.is_empty()
    }

    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playback_running
    }

    #[must_use]
    pub fn can_seek_backward(&self) -> bool {
        self.can_playback() && self.playback_index > 0
    }

    #[must_use]
    pub fn can_seek_forward(&self) -> bool {
        self.can_playback() && self.playback_index < self.playback_frames.len()
    }

    #[must_use]
    pub fn toolbar_action_enabled(&self, action: VideoToolbarAction, rendering: bool) -> bool {
        match action {
            VideoToolbarAction::DeleteCameraPath | VideoToolbarAction::DeleteLastRecord => {
                !rendering && !self.is_playing() && !self.camera_path.is_empty()
            }
            VideoToolbarAction::Record => !rendering && !self.is_playing(),
            VideoToolbarAction::PlaybackPause => self.can_playback(),
            VideoToolbarAction::SkipBackward | VideoToolbarAction::SeekBackward => {
                self.can_seek_backward()
            }
            VideoToolbarAction::SeekForward | VideoToolbarAction::SkipForward => {
                self.can_seek_forward()
            }
        }
    }

    #[must_use]
    pub fn next_playback_deadline(&self) -> Option<Instant> {
        self.playback_next_frame
    }

    pub fn play(&mut self, now: Instant) -> Option<Camera> {
        if !self.can_playback() {
            return None;
        }
        let rewound_camera = if !self.can_seek_forward() {
            self.skip_backward()
        } else {
            None
        };
        self.playback_running = true;
        self.playback_next_frame = Some(now);
        rewound_camera
    }

    pub fn pause(&mut self) {
        self.playback_running = false;
        self.playback_next_frame = None;
    }

    pub fn advance_playback(&mut self, now: Instant) -> Option<Camera> {
        if !self.playback_running {
            return None;
        }
        let Some(deadline) = self.playback_next_frame else {
            self.pause();
            return None;
        };
        if now < deadline {
            return None;
        }
        let due_events = now
            .duration_since(deadline)
            .as_nanos()
            .checked_div(VIDEO_PLAYBACK_FRAME_INTERVAL.as_nanos())
            .unwrap_or(0)
            .saturating_add(1);
        let available_frames = self
            .playback_frames
            .len()
            .saturating_sub(self.playback_index);
        if available_frames == 0 {
            self.pause();
            return None;
        }
        let advanced_frames = due_events.min(available_frames as u128) as usize;
        self.playback_index += advanced_frames;
        let camera = self.playback_frames[self.playback_index - 1].clone();
        if due_events > available_frames as u128 {
            self.pause();
        } else {
            self.playback_next_frame =
                deadline.checked_add(duration_times(VIDEO_PLAYBACK_FRAME_INTERVAL, due_events));
        }
        Some(camera)
    }

    pub fn skip_backward(&mut self) -> Option<Camera> {
        if self.playback_index == 0 || self.playback_frames.is_empty() {
            return None;
        }
        self.playback_index = 0;
        Some(self.playback_frames[0].clone())
    }

    pub fn seek_backward(&mut self) -> Option<Camera> {
        if !self.can_seek_backward() {
            return None;
        }
        self.playback_index = self
            .playback_index
            .saturating_sub(VIDEO_PLAYBACK_SEEK_FRAMES);
        Some(self.playback_frames[self.playback_index].clone())
    }

    pub fn seek_forward(&mut self) -> Option<Camera> {
        if !self.can_seek_forward() {
            return None;
        }
        let advanced_frames =
            VIDEO_PLAYBACK_SEEK_FRAMES.min(self.playback_frames.len() - self.playback_index);
        self.playback_index += advanced_frames;
        Some(self.playback_frames[self.playback_index - 1].clone())
    }

    pub fn skip_forward(&mut self) -> Option<Camera> {
        if self.playback_frames.is_empty() || self.playback_index == self.playback_frames.len() {
            self.pause();
            return None;
        }
        self.playback_index = self.playback_frames.len();
        self.pause();
        self.playback_frames.last().cloned()
    }

    fn rebuild_playback(&mut self, current_camera: &Camera) {
        self.pause();
        self.playback_frames = interpolate_camera_path(
            &self.camera_path,
            VideoPathOptions {
                speed_meters_per_second: self.playback_speed,
                frame_rate: VIDEO_PLAYBACK_FRAME_RATE,
                max_frames: VIDEO_PLAYBACK_MAX_FRAMES,
            },
        )
        .map(|path| path.frames.into_iter().map(|frame| frame.0).collect())
        .unwrap_or_default();
        let current_index = self
            .playback_frames
            .iter()
            .rposition(|camera| same_camera_location(camera, current_camera, current_camera.time))
            .unwrap_or(0);
        self.playback_index = if current_index == self.playback_frames.len().saturating_sub(1) {
            self.playback_frames.len()
        } else {
            current_index
        };
    }

    pub fn apply_to_home(&self, home: &mut Home) {
        let preset = self.preset();
        home.environment.video_width = preset.width;
        home.environment.video_aspect_ratio = preset.aspect_ratio;
        home.environment.video_frame_rate = preset.frame_rate;
        home.environment.video_quality = self.quality;
        home.environment.ceiling_light_color = if self.ceiling_light_enabled {
            0xD0_D0_D0
        } else {
            0
        };
        home.environment.camera_path = self.camera_path.clone();
        if let Some(camera) = home.environment.camera_path.first_mut() {
            camera.renderer = Some(self.renderer.clone());
        }
        match home.active_camera {
            CameraKind::Top => home.top_camera.time = self.time_millis,
            CameraKind::Observer => home.observer_camera.time = self.time_millis,
        }
    }

    fn wall_time(&self) -> chrono::DateTime<Utc> {
        chrono::DateTime::from_timestamp_millis(self.time_millis)
            .unwrap_or(chrono::DateTime::UNIX_EPOCH)
    }
}

fn same_camera_location(recorded: &Camera, camera: &Camera, time: i64) -> bool {
    recorded.x == camera.x
        && recorded.y == camera.y
        && recorded.z == camera.z
        && recorded.yaw == camera.yaw
        && recorded.pitch == camera.pitch
        && recorded.field_of_view == camera.field_of_view
        && recorded.time == time
}

fn duration_times(duration: Duration, count: u128) -> Duration {
    let nanoseconds = duration
        .as_nanos()
        .saturating_mul(count)
        .min(u128::from(u64::MAX));
    Duration::from_nanos(nanoseconds as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCancelIntent {
    Stop,
    Close,
}

#[must_use]
pub fn video_cancel_requires_confirmation(intent: VideoCancelIntent, elapsed: Duration) -> bool {
    intent == VideoCancelIntent::Stop && elapsed >= VIDEO_STOP_CONFIRM_DELAY
}

#[must_use]
pub fn video_progress_label(
    completed_frames: usize,
    total_frames: usize,
    frame_rate: u32,
    elapsed_after_first_frame: Option<Duration>,
) -> String {
    if total_frames == 0 || completed_frames >= total_frames {
        return String::new();
    }
    if completed_frames <= 1 || elapsed_after_first_frame.is_none() {
        let duration_millis = (total_frames as u128)
            .saturating_mul(1_000)
            .checked_div(u128::from(frame_rate))
            .unwrap_or(0);
        return format!(
            "{total_frames} images to generate - Video duration: {}",
            format_duration_millis(duration_millis)
        );
    }
    let elapsed_millis = elapsed_after_first_frame.unwrap_or_default().as_millis();
    let generated_after_first = (completed_frames - 1) as u128;
    let remaining_after_current = total_frames.saturating_sub(completed_frames + 1) as u128;
    let estimated_millis = elapsed_millis
        .checked_div(generated_after_first)
        .unwrap_or(0)
        .saturating_mul(remaining_after_current);
    format!(
        "{completed_frames} / {total_frames} - Estimated remaining time: {}",
        format_duration_millis(estimated_millis)
    )
}

fn format_duration_millis(duration_millis: u128) -> String {
    let mut seconds = duration_millis / 1_000;
    if duration_millis % 1_000 >= 500 {
        seconds += 1;
    }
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
    use chrono::TimeZone;
    use sh3d_video::VideoPath;

    use super::*;

    const VIDEO_PANEL_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/VideoPanel.java"
    ));
    const SWING_PROPERTIES: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/package.properties"
    ));
    const VIDEO_CONTROLLER_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/VideoController.java"
    ));

    #[test]
    fn source_oracle_pins_advanced_controls_progress_and_stop_delay() {
        for fragment in [
            "boolean highQuality = controller.getQuality() >= 2;",
            "Camera.convertTimeToTimeZone(controller.getTime()",
            "controller.setRenderer(renderer);",
            "controller.setCeilingLightColor(ceilingLightEnabledCheckBox.isSelected() ? 0xD0D0D0 : 0);",
            "System.currentTimeMillis() - this.videoCreationStartTime < MINIMUM_DELAY_BEFORE_DISCARDING_WITHOUT_WARNING",
            "file.delete();",
        ] {
            assert!(VIDEO_PANEL_JAVA.contains(fragment), "{fragment}");
        }
        for fragment in [
            "VideoPanel.dateLabel.text=Date:",
            "VideoPanel.timeLabel.text=Time:",
            "VideoPanel.rendererLabel.text=Renderer:",
            "VideoPanel.ceilingLightEnabledCheckBox.text=Add ceiling lights",
            "VideoPanel.progressStartLabel.format=%1$d images to generate - Video duration: %2$s",
            "VideoPanel.progressLabel.format=%1$d / %2$d - Estimated remaining time: %3$s",
        ] {
            assert!(SWING_PROPERTIES.contains(fragment), "{fragment}");
        }
        for fragment in [
            "this.home.getCamera().setTime(time);",
            "cameraPath.get(0).setRenderer(renderer);",
            "this.home.getEnvironment().setCeillingLightColor(ceilingLightColor);",
        ] {
            assert!(VIDEO_CONTROLLER_JAVA.contains(fragment), "{fragment}");
        }
    }

    #[test]
    fn java_video_presets_are_complete_ordered_and_labeled() {
        assert_eq!(VIDEO_PRESETS.len(), 15);
        assert_eq!(
            VIDEO_PRESETS[0].label(),
            "176x132 pixels - 4:3 - 12 frames/second"
        );
        assert_eq!(
            VIDEO_PRESETS[1].label(),
            "320x240 pixels - 4:3 - 25 frames/second"
        );
        assert_eq!(
            VIDEO_PRESETS[13].label(),
            "4096x1728 pixels - 2.40:1 - 25 frames/second"
        );
        assert_eq!(VIDEO_PRESETS[14].width, 7680);
        assert_eq!(VIDEO_PRESETS[14].height, 4320);
    }

    fn playback_home() -> Home {
        let mut home = Home::default();
        let mut first = home.observer_camera.clone();
        first.x = 0.0;
        first.y = 0.0;
        first.time = 1_000;
        let mut last = first.clone();
        last.x = 120.0;
        home.observer_camera = first.clone();
        home.active_camera = CameraKind::Observer;
        home.environment.camera_path = vec![first, last];
        home.environment.video_speed = 1.2;
        home
    }

    #[test]
    fn toolbar_matches_video_panel_order_and_labels() {
        assert_eq!(
            VIDEO_TOOLBAR_ITEMS,
            [
                VideoToolbarItem::Action(VideoToolbarAction::DeleteCameraPath),
                VideoToolbarItem::Separator,
                VideoToolbarItem::Action(VideoToolbarAction::SkipBackward),
                VideoToolbarItem::Action(VideoToolbarAction::SeekBackward),
                VideoToolbarItem::Action(VideoToolbarAction::Record),
                VideoToolbarItem::Action(VideoToolbarAction::PlaybackPause),
                VideoToolbarItem::Action(VideoToolbarAction::SeekForward),
                VideoToolbarItem::Action(VideoToolbarAction::SkipForward),
                VideoToolbarItem::Separator,
                VideoToolbarItem::Action(VideoToolbarAction::DeleteLastRecord),
            ]
        );
        assert_eq!(
            VideoToolbarAction::PlaybackPause.tooltip(false),
            "Playback animation"
        );
        assert_eq!(
            VideoToolbarAction::PlaybackPause.tooltip(true),
            "Pause animation"
        );
        assert_eq!(
            VideoToolbarAction::SeekForward.tooltip(false),
            "Playback animation forward quickly"
        );
    }

    #[test]
    fn toolbar_enablement_tracks_path_playback_and_rendering() {
        let empty = VideoDialogState::from_home(&Home::default());
        assert!(empty.toolbar_action_enabled(VideoToolbarAction::Record, false));
        assert!(!empty.toolbar_action_enabled(VideoToolbarAction::DeleteCameraPath, false));
        assert!(!empty.toolbar_action_enabled(VideoToolbarAction::PlaybackPause, false));

        let mut state = VideoDialogState::from_home(&playback_home());
        assert!(state.toolbar_action_enabled(VideoToolbarAction::PlaybackPause, false));
        assert!(state.toolbar_action_enabled(VideoToolbarAction::SeekForward, true));
        assert!(!state.toolbar_action_enabled(VideoToolbarAction::SeekBackward, false));
        assert!(state.toolbar_action_enabled(VideoToolbarAction::DeleteCameraPath, false));
        assert!(!state.toolbar_action_enabled(VideoToolbarAction::Record, true));
        assert!(!state.toolbar_action_enabled(VideoToolbarAction::DeleteLastRecord, true));

        state.play(Instant::now());
        assert!(!state.toolbar_action_enabled(VideoToolbarAction::Record, false));
        assert!(!state.toolbar_action_enabled(VideoToolbarAction::DeleteCameraPath, false));
        assert!(state.toolbar_action_enabled(VideoToolbarAction::SeekForward, false));
    }

    #[test]
    fn playback_advances_interpolated_camera_at_twelve_frames_per_second() {
        let home = playback_home();
        let mut state = VideoDialogState::from_home(&home);
        let frame_count = state.playback_frames.len();
        assert!(frame_count > VIDEO_PLAYBACK_SEEK_FRAMES);
        let started = Instant::now();
        assert!(state.play(started).is_none());
        let first = state.advance_playback(started).unwrap();
        assert_eq!(first.x, 0.0);
        assert_eq!(
            state.next_playback_deadline(),
            Some(started + VIDEO_PLAYBACK_FRAME_INTERVAL)
        );
        let second = state
            .advance_playback(started + VIDEO_PLAYBACK_FRAME_INTERVAL)
            .unwrap();
        let expected_step = 120.0 / (frame_count - 1) as f32;
        assert!((second.x - expected_step).abs() < 0.001);
        assert_eq!(second.time, 1_000);
    }

    #[test]
    fn pause_preserves_position_and_stops_deadline_repaints() {
        let home = playback_home();
        let mut state = VideoDialogState::from_home(&home);
        let started = Instant::now();
        state.play(started);
        state.advance_playback(started + VIDEO_PLAYBACK_FRAME_INTERVAL);
        let paused_index = state.playback_index;
        state.pause();
        assert!(!state.is_playing());
        assert_eq!(state.next_playback_deadline(), None);
        assert_eq!(
            state.advance_playback(started + Duration::from_secs(10)),
            None
        );
        assert_eq!(state.playback_index, paused_index);
    }

    #[test]
    fn play_at_end_rewinds_and_skip_seek_use_ten_interpolated_frames() {
        let home = playback_home();
        let mut state = VideoDialogState::from_home(&home);
        let frame_count = state.playback_frames.len();
        let expected_step = 120.0 / (frame_count - 1) as f32;
        let end = state.skip_forward().unwrap();
        assert_eq!(end.x, 120.0);
        assert_eq!(state.playback_index, frame_count);

        let started = Instant::now();
        let rewind = state.play(started).unwrap();
        assert_eq!(rewind.x, 0.0);
        assert_eq!(state.playback_index, 0);
        assert_eq!(state.advance_playback(started).unwrap().x, 0.0);
        state.pause();

        state.skip_backward();
        let forward = state.seek_forward().unwrap();
        assert!((forward.x - 9.0 * expected_step).abs() < 0.001);
        assert_eq!(state.playback_index, 10);
        assert_eq!(state.seek_backward().unwrap().x, 0.0);
        assert_eq!(state.playback_index, 0);

        state.skip_forward();
        let backward = state.seek_backward().unwrap();
        let backward_index = frame_count - VIDEO_PLAYBACK_SEEK_FRAMES;
        assert!((backward.x - backward_index as f32 * expected_step).abs() < 0.001);
        assert_eq!(state.playback_index, backward_index);
        assert_eq!(state.skip_backward().unwrap().x, 0.0);
    }

    #[test]
    fn playback_handles_empty_single_and_past_end_paths() {
        let empty = Home::default();
        let mut empty_state = VideoDialogState::from_home(&empty);
        assert!(!empty_state.can_playback());
        assert_eq!(empty_state.play(Instant::now()), None);
        assert_eq!(empty_state.seek_forward(), None);

        let mut single = playback_home();
        single.environment.camera_path.truncate(1);
        let mut single_state = VideoDialogState::from_home(&single);
        assert_eq!(single_state.playback_frames.len(), 1);
        assert!(!single_state.can_playback());
        assert_eq!(single_state.play(Instant::now()), None);

        let home = playback_home();
        let mut state = VideoDialogState::from_home(&home);
        let started = Instant::now();
        state.play(started);
        let last = state
            .advance_playback(started + Duration::from_secs(10))
            .unwrap();
        assert_eq!(last.x, 120.0);
        assert_eq!(state.playback_index, state.playback_frames.len());
        assert!(!state.is_playing());
        assert_eq!(state.next_playback_deadline(), None);
        assert_eq!(
            state.advance_playback(started + Duration::from_secs(20)),
            None
        );
    }

    #[test]
    fn record_suppresses_duplicates_and_keeps_first_renderer_only() {
        let home = Home::default();
        let mut state = VideoDialogState::from_home(&home);
        let mut camera = home.observer_camera.clone();
        camera.lens = CameraLens::Normal;
        camera.renderer = Some("camera renderer".to_owned());

        assert!(state.record_camera(&camera, 5_000, Some("SunFlow")));
        assert!(!state.record_camera(&camera, 5_000, Some("ignored")));
        assert_eq!(state.camera_path.len(), 1);
        assert_eq!(state.camera_path[0].lens, CameraLens::Pinhole);
        assert_eq!(state.camera_path[0].time, 5_000);
        assert_eq!(state.camera_path[0].renderer.as_deref(), Some("SunFlow"));

        assert!(state.record_camera(&camera, 5_001, Some("ignored")));
        camera.yaw += 0.1;
        assert!(state.record_camera(&camera, 5_001, Some("ignored")));
        assert_eq!(state.camera_path.len(), 3);
        assert_eq!(state.camera_path[1].renderer, None);
        assert_eq!(state.camera_path[2].renderer, None);
        assert!(
            state
                .camera_path
                .iter()
                .all(|camera| camera.lens == CameraLens::Pinhole)
        );
    }

    #[test]
    fn state_matches_video_controller_fallback_quality_and_path_semantics() {
        let mut home = Home::default();
        let mut state = VideoDialogState::from_home(&home);
        assert_eq!(state.preset_index, 1);
        assert_eq!(state.quality, 0);
        assert!(!state.can_create());

        let camera = home.observer_camera.clone();
        state.record_camera(&camera, 1234, Some("SunFlow"));
        state.record_camera(&camera, 5678, Some("ignored"));
        assert!(state.can_create());
        assert_ne!(state.camera_path[0].id, camera.id);
        assert_eq!(state.camera_path[0].lens, CameraLens::Pinhole);
        assert_eq!(state.camera_path[0].renderer.as_deref(), Some("SunFlow"));
        assert_eq!(state.camera_path[1].renderer, camera.renderer);

        state.select_preset(9);
        state.set_quality(99);
        state.apply_to_home(&mut home);
        assert_eq!(home.environment.video_width, 1280);
        assert_eq!(home.environment.video_aspect_ratio, AspectRatio::Ratio16To9);
        assert_eq!(home.environment.video_quality, 3);
        assert_eq!(home.environment.camera_path.len(), 2);

        home.environment.video_width = 333;
        assert_eq!(VideoDialogState::from_home(&home).preset_index, 0);
    }

    #[test]
    fn advanced_controls_are_quality_gated_and_persist_to_render_inputs() {
        let mut home = Home::default();
        home.active_camera = CameraKind::Observer;
        let mut state = VideoDialogState::from_home(&home);
        for quality in 0..VIDEO_QUALITY_LEVEL_COUNT {
            state.set_quality(quality);
            assert_eq!(state.advanced_controls_visible(), quality >= 2);
        }

        state.time_millis = 1_725_192_000_000;
        state.renderer = "SunFlow".to_owned();
        state.ceiling_light_enabled = false;
        state.camera_path.clear();
        let camera = home.observer_camera.clone();
        let renderer = state.renderer.clone();
        state.record_camera(&camera, state.time_millis, Some(&renderer));
        state.record_camera(&camera, state.time_millis + 1_000, Some(&renderer));
        state.apply_to_home(&mut home);

        let active_camera = match home.active_camera {
            CameraKind::Top => &home.top_camera,
            CameraKind::Observer => &home.observer_camera,
        };
        assert_eq!(active_camera.time, state.time_millis);
        assert_eq!(home.environment.ceiling_light_color, 0);
        assert_eq!(
            home.environment.camera_path[0].renderer.as_deref(),
            Some("SunFlow")
        );
        let path = VideoPath::from_home(&home, 10_000).unwrap();
        assert_eq!(path.frames[0].0.time, state.time_millis);
        assert_eq!(path.frames[0].0.renderer.as_deref(), Some("SunFlow"));
    }

    #[test]
    fn date_time_controls_and_day_night_indicator_follow_the_chosen_time() {
        let mut home = Home::default();
        home.compass.latitude = 0.0;
        home.compass.longitude = 0.0;
        home.compass.time_zone = Some("UTC".to_owned());
        let mut state = VideoDialogState::from_home(&home);

        state.time_millis = Utc
            .with_ymd_and_hms(2024, 3, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        assert!(state.is_daylight(&home));
        state.set_date_parts(2024, 2, 31);
        assert_eq!(state.date_parts(), (2024, 2, 29));
        state.set_time_parts(0, 0);
        assert_eq!(state.time_parts(), (0, 0));
        assert!(!state.is_daylight(&home));
    }

    #[test]
    fn progress_labels_and_stop_close_confirmation_match_video_panel() {
        assert_eq!(
            video_progress_label(0, 25, 25, None),
            "25 images to generate - Video duration: 1 s"
        );
        assert_eq!(
            video_progress_label(1, 25, 25, Some(Duration::from_secs(30))),
            "25 images to generate - Video duration: 1 s"
        );
        assert_eq!(
            video_progress_label(2, 25, 25, Some(Duration::from_secs(1))),
            "2 / 25 - Estimated remaining time: 22 s"
        );
        assert_eq!(video_progress_label(25, 25, 25, None), "");

        assert!(!video_cancel_requires_confirmation(
            VideoCancelIntent::Stop,
            VIDEO_STOP_CONFIRM_DELAY - Duration::from_millis(1)
        ));
        assert!(video_cancel_requires_confirmation(
            VideoCancelIntent::Stop,
            VIDEO_STOP_CONFIRM_DELAY
        ));
        assert!(!video_cancel_requires_confirmation(
            VideoCancelIntent::Close,
            Duration::from_secs(300)
        ));
    }
}
