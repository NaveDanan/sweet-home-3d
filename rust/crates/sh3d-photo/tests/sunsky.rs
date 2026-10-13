use std::fs;
use std::io::Read;
use std::path::Path;

use glam::{Mat4, Vec2, Vec3};
use sh3d_core::{CameraKind, Home};
use sh3d_io::read_home;
use sh3d_photo::{
    PhotoCamera, PhotoCullFace, PhotoLens, PhotoMaterial, PhotoRenderOptions, PhotoScene,
    PhotoSunSky, PhotoTimeZoneResolution, PhotoTriangle, PhotoVertex, render, render_with_sun_sky,
};
use zip::ZipArchive;

const SUMMER_NOON_UTC_FIELDS: i64 = 1_718_971_200_000;
const SUMMER_MIDNIGHT_UTC_FIELDS: i64 = 1_718_928_000_000;

#[test]
fn compass_time_zone_north_and_java_daylight_threshold_drive_the_sun() {
    let mut home = Home::default();
    home.active_camera = CameraKind::Observer;
    home.compass.latitude = 51.4779_f32.to_radians();
    home.compass.longitude = 0.0;
    home.compass.time_zone = Some("UTC".into());
    home.observer_camera.time = SUMMER_NOON_UTC_FIELDS;

    let noon = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert!(noon.daylight);
    assert!(noon.atmospheric_sky);
    assert_eq!(noon.sky_samples, 0);
    assert!(noon.sun_direction_world.y > 0.8);
    assert!((noon.sun_elevation_radians.to_degrees() - 61.9).abs() < 0.5);
    assert_eq!(
        noon.time_zone_resolution,
        PhotoTimeZoneResolution::Iana("UTC".into())
    );
    assert_eq!(noon.semantic_hash64(), 363_890_800_026_183_791);

    home.active_camera = CameraKind::Top;
    let aerial = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert_eq!(aerial.sky_samples, 12);
    assert!(
        (aerial.supplemental_sun_irradiance_rgb * 4.0 - noon.supplemental_sun_irradiance_rgb)
            .abs()
            .max_element()
            < 1.0e-6
    );
    home.active_camera = CameraKind::Observer;

    home.compass.north_direction = std::f32::consts::FRAC_PI_2;
    let rotated = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert!((rotated.sun_direction_world.x + noon.sun_direction_world.z).abs() < 1.0e-5);
    assert!((rotated.sun_direction_world.z - noon.sun_direction_world.x).abs() < 1.0e-5);
    assert!((rotated.sun_direction_world.y - noon.sun_direction_world.y).abs() < 1.0e-6);

    home.observer_camera.time = SUMMER_MIDNIGHT_UTC_FIELDS;
    let night = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert!(!night.daylight);
    assert_eq!(night.sky_radiance_world(Vec3::Y), Vec3::ZERO);
}

#[test]
fn missing_and_unknown_time_zones_have_explicit_deterministic_utc_fallbacks() {
    let mut home = Home::default();
    home.observer_camera.time = SUMMER_NOON_UTC_FIELDS;
    let missing = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert_eq!(
        missing.time_zone_resolution,
        PhotoTimeZoneResolution::UtcFallbackMissing
    );
    home.compass.time_zone = Some("Not/A_Java_Time_Zone".into());
    let unknown = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    assert_eq!(
        unknown.time_zone_resolution,
        PhotoTimeZoneResolution::UtcFallbackUnknown("Not/A_Java_Time_Zone".into())
    );
    assert_eq!(missing.sun_direction_world, unknown.sun_direction_world);
}

#[test]
fn sunsky_render_adds_source_derived_daylight_and_keeps_legacy_render_unchanged() {
    let mut home = Home::default();
    home.compass.latitude = 51.4779_f32.to_radians();
    home.compass.time_zone = Some("UTC".into());
    home.observer_camera.time = SUMMER_NOON_UTC_FIELDS;
    let daylight = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    let scene = receiver_scene(daylight.sun_direction_world);
    let camera = photo_camera();
    let options = render_options();

    let legacy = render(&scene, &camera, &options, None, |_| {}).unwrap();
    let day = render_with_sun_sky(&scene, &camera, &daylight, &options, None, |_| {}).unwrap();
    home.observer_camera.time = SUMMER_MIDNIGHT_UTC_FIELDS;
    let night_model = PhotoSunSky::from_home_camera(&home, &home.observer_camera).unwrap();
    let night = render_with_sun_sky(&scene, &camera, &night_model, &options, None, |_| {}).unwrap();
    assert_eq!(center(&legacy), [0, 0, 0, 255]);
    assert_eq!(center(&night), [0, 0, 0, 255]);
    assert!(center(&day)[0] > center(&night)[0]);
    assert_eq!(legacy.semantic_hash64(), 138_430_393_371_544_357);
    assert_eq!(day.semantic_hash64(), 7_977_371_375_831_036_174);
    assert_eq!(night.semantic_hash64(), 138_430_393_371_544_357);
}

#[test]
fn r9047_compass_photorenderer_and_bundled_sunflow_are_the_oracles() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let compass = read_source(&repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/model/Compass.java",
    ));
    let abstract_renderer = read_source(&repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/AbstractPhotoRenderer.java",
    ));
    let photo_renderer = read_source(&repository.join(
        "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/j3d/PhotoRenderer.java",
    ));
    for fragment in [
        "double g = 357.529 + 0.98560028 * julianDay",
        "double q = 280.459 + 0.98564736 * julianDay",
        "julianDay -= (timeZone + savingTime) / 24.",
    ] {
        assert!(compass.contains(fragment), "{fragment}");
    }
    assert!(abstract_renderer.contains("azimuth += compass.getNorthDirection() - Math.PI / 2f"));
    for fragment in [
        "sunDirection [1] > -0.075f",
        "this.sunflow.parameter(\"turbidity\", 6f)",
        "this.useSunskyLight ? 12 : 0",
        "int sunPower = this.useSunskyLight ? 10 : 40",
        "1000000 * sunDirection [0]",
        "this.sunflow.parameter(\"radius\", 10000f)",
    ] {
        assert!(photo_renderer.contains(fragment), "{fragment}");
    }

    let mut archive = ZipArchive::new(
        fs::File::open(
            repository
                .join("sweethome3d-code-r9047-trunk/SweetHome3D/sunflow-0.07.3i-src-diff.zip"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut sunflow_bytes = Vec::new();
    archive
        .by_name("sunflow-0.07.3i-src-diff/src/org/sunflow/core/light/SunSkyLight.java")
        .unwrap()
        .read_to_end(&mut sunflow_bytes)
        .unwrap();
    let sunflow = String::from_utf8_lossy(&sunflow_bytes);
    for fragment in [
        "private double perezFunction",
        "zenithY *= 1000",
        "return RGBSpace.SRGB.convertXYZtoRGB",
        "getSkyRGB(basis.untransform(sunDirWorld)).constrainRGB()",
    ] {
        assert!(sunflow.contains(fragment), "{fragment}");
    }
}

#[test]
fn immutable_real_home_sunsky_is_read_only_and_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let camera = match loaded.home.active_camera {
        CameraKind::Top => &loaded.home.top_camera,
        CameraKind::Observer => &loaded.home.observer_camera,
    };
    let first = PhotoSunSky::from_home_camera(&loaded.home, camera).unwrap();
    let second = PhotoSunSky::from_home_camera(&loaded.home, camera).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        first.time_zone_resolution,
        PhotoTimeZoneResolution::Iana("Asia/Jerusalem".into())
    );
    // The fixture is a user-edited home whose camera time changes, so pin
    // repeatability rather than absolute sun/sky and render hashes.
    let render_sky = || {
        render_with_sun_sky(
            &PhotoScene::default(),
            &photo_camera(),
            &first,
            &PhotoRenderOptions {
                width: 8,
                height: 6,
                ..render_options()
            },
            None,
            |_| {},
        )
        .unwrap()
    };
    assert_eq!(
        render_sky().semantic_hash64(),
        render_sky().semantic_hash64()
    );
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

fn receiver_scene(normal: Vec3) -> PhotoScene {
    let vertex = |position_world_cm| PhotoVertex {
        position_world_cm,
        normal_world: normal,
        texture_coordinate: Vec2::ZERO,
    };
    PhotoScene {
        triangles: vec![PhotoTriangle {
            key: 1,
            vertices: [
                vertex(Vec3::new(-10.0, -10.0, -5.0)),
                vertex(Vec3::new(10.0, -10.0, -5.0)),
                vertex(Vec3::new(0.0, 10.0, -5.0)),
            ],
            material_index: 0,
            cull_face: PhotoCullFace::Back,
        }],
        materials: vec![PhotoMaterial {
            key: "sun-receiver".into(),
            diffuse_rgb: Vec3::ONE,
            ambient_rgb: Vec3::ZERO,
            specular_rgb: Vec3::ZERO,
            shininess: 1.0,
            opacity: 1.0,
            reflection: 0.0,
            refraction_index: None,
            absorption_rgb: Vec3::ZERO,
            texture_index: None,
            lighting_enabled: true,
        }],
        ambient_rgb: Vec3::ZERO,
        sky_color_rgb: Vec3::ZERO,
        ..PhotoScene::default()
    }
}

fn photo_camera() -> PhotoCamera {
    PhotoCamera {
        camera_to_world: Mat4::IDENTITY,
        horizontal_field_of_view_radians: std::f32::consts::FRAC_PI_2,
        projection_offset: [0.0; 2],
        lens: PhotoLens::Pinhole,
        focus_distance_cm: 250.0,
        lens_radius_cm: 1.0,
    }
}

fn render_options() -> PhotoRenderOptions {
    PhotoRenderOptions {
        width: 16,
        height: 16,
        samples_per_pixel: 1,
        shadow_samples: 1,
        ..PhotoRenderOptions::default()
    }
}

fn center(image: &sh3d_photo::PhotoImage) -> [u8; 4] {
    let offset = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
    image.rgba[offset..offset + 4].try_into().unwrap()
}

fn read_source(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned()
}
