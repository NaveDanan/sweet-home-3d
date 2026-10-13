use std::io::Cursor;

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use sh3d_core::{AspectRatio, CameraLens, Home};
use sh3d_photo::{
    CancellationToken, PhotoCamera, PhotoError, PhotoImage, PhotoQuality, PhotoRenderOptions,
    PhotoScene, PhotoSunSky, render, render_with_sun_sky,
};

use crate::render_dialogs::{
    camera_date_parts, camera_time_parts, camera_time_with_date, camera_time_with_time,
};

pub const JAVA_MIN_PHOTO_DIMENSION: u32 = 10;
pub const JAVA_MAX_PHOTO_DIMENSION: u32 = 10_000;
pub const PHOTO_QUALITY_LEVELS: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct PhotoDialogState {
    pub width: u32,
    pub height: u32,
    pub aspect_ratio: AspectRatio,
    pub quality: u32,
    pub time_millis: i64,
    pub lens: CameraLens,
    pub ceiling_light_enabled: bool,
    view_3d_aspect_ratio: f32,
}

impl PhotoDialogState {
    #[must_use]
    pub fn from_home(home: &Home, view_3d_aspect_ratio: f32) -> Self {
        let camera = match home.active_camera {
            sh3d_core::CameraKind::Top => &home.top_camera,
            sh3d_core::CameraKind::Observer => &home.observer_camera,
        };
        Self {
            width: home.environment.photo_width,
            height: home.environment.photo_height,
            aspect_ratio: home.environment.photo_aspect_ratio,
            quality: home.environment.photo_quality.min(PHOTO_QUALITY_LEVELS - 1),
            time_millis: camera.time,
            lens: camera.lens,
            ceiling_light_enabled: home.environment.ceiling_light_color != 0,
            view_3d_aspect_ratio: valid_ratio(view_3d_aspect_ratio).unwrap_or(1.0),
        }
    }

    pub fn set_width(&mut self, width: u32) {
        self.width = clamp_dimension(width);
        if let Some(ratio) = self.fixed_aspect_ratio() {
            self.height = clamp_dimension((self.width as f32 / ratio).round() as u32);
        }
    }

    pub fn set_height(&mut self, height: u32) {
        self.height = clamp_dimension(height);
        if let Some(ratio) = self.fixed_aspect_ratio() {
            self.width = clamp_dimension((self.height as f32 * ratio).round() as u32);
        }
    }

    pub fn set_aspect_ratio(&mut self, aspect_ratio: AspectRatio) {
        self.aspect_ratio = aspect_ratio;
        if let Some(ratio) = self.fixed_aspect_ratio() {
            self.height = clamp_dimension((self.width as f32 / ratio).round() as u32);
        }
    }

    pub fn set_quality(&mut self, quality: u32) {
        self.quality = quality.min(PHOTO_QUALITY_LEVELS - 1);
    }

    pub fn set_lens(&mut self, lens: CameraLens) {
        self.lens = lens;
        match lens {
            CameraLens::Spherical => self.set_aspect_ratio(AspectRatio::Ratio2To1),
            CameraLens::Fisheye => self.set_aspect_ratio(AspectRatio::SquareRatio),
            CameraLens::Pinhole | CameraLens::Normal => {}
        }
    }

    #[must_use]
    pub fn proportions_choice_enabled(&self) -> bool {
        !matches!(self.lens, CameraLens::Fisheye | CameraLens::Spherical)
    }

    #[must_use]
    pub fn advanced_controls_visible(&self) -> bool {
        self.quality >= 2
    }

    #[must_use]
    pub fn date_parts(&self) -> (i32, u32, u32) {
        camera_date_parts(self.time_millis)
    }

    #[must_use]
    pub fn time_parts(&self) -> (u32, u32) {
        camera_time_parts(self.time_millis)
    }

    pub fn set_date_parts(&mut self, year: i32, month: u32, day: u32) {
        self.time_millis = camera_time_with_date(self.time_millis, year, month, day);
    }

    pub fn set_time_parts(&mut self, hour: u32, minute: u32) {
        self.time_millis = camera_time_with_time(self.time_millis, hour, minute);
    }

    /// Whether the sun is above the horizon at the photo's time.
    #[must_use]
    pub fn is_daylight(&self, home: &Home) -> bool {
        let mut camera = match home.active_camera {
            sh3d_core::CameraKind::Top => home.top_camera.clone(),
            sh3d_core::CameraKind::Observer => home.observer_camera.clone(),
        };
        camera.time = self.time_millis;
        PhotoSunSky::from_home_camera(home, &camera)
            .is_ok_and(|sun_sky| sun_sky.sun_elevation_radians > 0.0)
    }

    #[must_use]
    pub fn render_options(&self) -> PhotoRenderOptions {
        let mut options = PhotoRenderOptions::for_quality(if self.quality == 3 {
            PhotoQuality::High
        } else {
            PhotoQuality::Low
        });
        // Java levels 0/1 are the plain and antialiased Java3D offscreen paths;
        // the deterministic CPU fallback preserves their 1x versus 2x2 split.
        if self.quality == 1 {
            options.samples_per_pixel = 4;
        }
        options.width = self.width;
        options.height = self.height;
        options
    }

    pub fn apply_to_home(&self, home: &mut Home) {
        home.environment.photo_width = self.width;
        home.environment.photo_height = self.height;
        home.environment.photo_aspect_ratio = self.aspect_ratio;
        home.environment.photo_quality = self.quality;
        home.environment.ceiling_light_color = if self.ceiling_light_enabled {
            0xD0_D0_D0
        } else {
            0
        };
        let camera = match home.active_camera {
            sh3d_core::CameraKind::Top => &mut home.top_camera,
            sh3d_core::CameraKind::Observer => &mut home.observer_camera,
        };
        camera.time = self.time_millis;
        camera.lens = self.lens;
    }

    fn fixed_aspect_ratio(&self) -> Option<f32> {
        match self.aspect_ratio {
            AspectRatio::FreeRatio => None,
            AspectRatio::View3dRatio => Some(self.view_3d_aspect_ratio),
            AspectRatio::Ratio4To3 => Some(4.0 / 3.0),
            AspectRatio::Ratio3To2 => Some(3.0 / 2.0),
            AspectRatio::Ratio16To9 => Some(16.0 / 9.0),
            AspectRatio::Ratio2To1 => Some(2.0),
            AspectRatio::Ratio24To10 => Some(2.4),
            AspectRatio::SquareRatio => Some(1.0),
        }
    }
}

fn valid_ratio(ratio: f32) -> Option<f32> {
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}

fn clamp_dimension(value: u32) -> u32 {
    value.clamp(JAVA_MIN_PHOTO_DIMENSION, JAVA_MAX_PHOTO_DIMENSION)
}

pub fn render_photo(
    scene: &PhotoScene,
    camera: &PhotoCamera,
    sun_sky: Option<&PhotoSunSky>,
    options: &PhotoRenderOptions,
    cancellation: Option<&CancellationToken>,
    progress: impl FnMut(sh3d_photo::PhotoProgress),
) -> Result<PhotoImage, PhotoError> {
    if let Some(sun_sky) = sun_sky {
        render_with_sun_sky(scene, camera, sun_sky, options, cancellation, progress)
    } else {
        render(scene, camera, options, cancellation, progress)
    }
}

pub fn encode_photo_png(image: &PhotoImage) -> Result<Vec<u8>, image::ImageError> {
    let mut bytes = Vec::new();
    PngEncoder::new(Cursor::new(&mut bytes)).write_image(
        &image.rgba,
        image.width,
        image.height,
        ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use glam::Mat4;
    use image::ImageReader;
    use sh3d_core::{AspectRatio, CameraLens, Home};
    use sh3d_io::read_home;
    use sh3d_photo::{
        CancellationToken, PhotoCamera, PhotoDiagnostics, PhotoImage, PhotoLens, PhotoQuality,
        PhotoScene,
    };

    use super::*;

    const PHOTO_PANEL_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/PhotoPanel.java"
    ));
    const SIZE_PANEL_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/PhotoSizeAndQualityPanel.java"
    ));
    const CONTROLLER_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/AbstractPhotoController.java"
    ));
    const PHOTO_CONTROLLER_JAVA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PhotoController.java"
    ));

    #[test]
    fn source_oracle_pins_dialog_bounds_quality_gate_clone_and_png_save() {
        assert!(SIZE_PANEL_JAVA.contains("new SpinnerNumberModel(480, 10, 10000, 10)"));
        assert!(CONTROLLER_JAVA.contains("return 4;"));
        assert!(PHOTO_PANEL_JAVA.contains("controller.getQuality() >= 2"));
        assert!(PHOTO_PANEL_JAVA.contains("final Home home = this.home.clone();"));
        assert!(PHOTO_PANEL_JAVA.contains("ContentManager.ContentType.PNG"));
        assert!(PHOTO_CONTROLLER_JAVA.contains("setAspectRatio(AspectRatio.RATIO_2_1)"));
        assert!(PHOTO_CONTROLLER_JAVA.contains("homeCamera.setTime(time)"));
    }

    #[test]
    fn controller_preserves_java_ratio_and_lens_rules() {
        let mut home = Home::default();
        home.environment.photo_width = 800;
        home.environment.photo_height = 600;
        let mut state = PhotoDialogState::from_home(&home, 16.0 / 9.0);
        state.set_width(1_920);
        assert_eq!(state.height, 1_080);

        state.set_aspect_ratio(AspectRatio::FreeRatio);
        state.set_height(333);
        assert_eq!(state.width, 1_920);

        state.set_lens(CameraLens::Fisheye);
        assert_eq!(state.aspect_ratio, AspectRatio::SquareRatio);
        assert_eq!(state.height, 1_920);
        assert!(!state.proportions_choice_enabled());
        state.set_lens(CameraLens::Spherical);
        assert_eq!(state.aspect_ratio, AspectRatio::Ratio2To1);
        assert_eq!(state.height, 960);
    }

    #[test]
    fn four_quality_stops_map_to_bounded_cpu_sampling() {
        let mut state = PhotoDialogState::from_home(&Home::default(), 4.0 / 3.0);
        let expected = [
            (PhotoQuality::Low, 1),
            (PhotoQuality::Low, 4),
            (PhotoQuality::Low, 1),
            (PhotoQuality::High, 16),
        ];
        for (quality, expected) in expected.into_iter().enumerate() {
            state.set_quality(quality as u32);
            let options = state.render_options();
            assert_eq!((options.quality, options.samples_per_pixel), expected);
        }
        state.set_width(u32::MAX);
        assert_eq!(state.width, JAVA_MAX_PHOTO_DIMENSION);
    }

    #[test]
    fn native_png_encoding_preserves_rgba_dimensions() {
        let photo = PhotoImage {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 128, 255, 64],
            diagnostics: PhotoDiagnostics::default(),
        };
        let encoded = encode_photo_png(&photo).unwrap();
        assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = ImageReader::new(Cursor::new(encoded))
            .with_guessed_format()
            .unwrap()
            .decode()
            .unwrap()
            .into_rgba8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.into_raw(), photo.rgba);
    }

    #[test]
    fn synthetic_render_reports_progress_and_cancels_deterministically() {
        let scene = PhotoScene {
            sky_color_rgb: glam::Vec3::new(0.25, 0.5, 0.75),
            ..PhotoScene::default()
        };
        let camera = PhotoCamera {
            camera_to_world: Mat4::IDENTITY,
            horizontal_field_of_view_radians: 1.0,
            projection_offset: [0.0; 2],
            lens: PhotoLens::Pinhole,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        let options = PhotoRenderOptions {
            width: 4,
            height: 3,
            ..PhotoRenderOptions::default()
        };
        let mut progress = Vec::new();
        let first = render_photo(&scene, &camera, None, &options, None, |update| {
            progress.push((update.completed_rows, update.fraction.to_bits()));
        })
        .unwrap();
        let second = render_photo(&scene, &camera, None, &options, None, |_| {}).unwrap();
        assert_eq!(first.semantic_hash64(), second.semantic_hash64());
        assert_eq!(progress.len(), 3);
        assert_eq!(progress.last(), Some(&(3, 1.0_f32.to_bits())));

        let cancellation = CancellationToken::default();
        cancellation.cancel();
        assert_eq!(
            render_photo(&scene, &camera, None, &options, Some(&cancellation), |_| {}),
            Err(PhotoError::Cancelled)
        );
    }

    #[test]
    fn immutable_real_fixture_photo_state_gate_when_available() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        let Ok(before) = fs::metadata(path) else {
            return;
        };
        let modified = before.modified().ok();
        let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
        let state = PhotoDialogState::from_home(&loaded.home, 16.0 / 9.0);
        assert!((10..=10_000).contains(&state.width));
        assert!((10..=10_000).contains(&state.height));
        assert!(state.quality < PHOTO_QUALITY_LEVELS);
        let after = fs::metadata(path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(modified, after.modified().ok());
    }
}
