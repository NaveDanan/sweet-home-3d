use std::{fs, path::PathBuf};

use glam::{Mat4, Vec2, Vec3};
use sh3d_photo::{PhotoCamera, PhotoLens, sunflow_camera_ray};

#[test]
fn perspective_shift_selects_the_same_world_ray_at_translated_image_coordinates() {
    for lens in [PhotoLens::Pinhole, PhotoLens::ThinLens] {
        let mut camera = PhotoCamera {
            camera_to_world: Mat4::IDENTITY,
            horizontal_field_of_view_radians: std::f32::consts::FRAC_PI_2,
            projection_offset: [0.0; 2],
            lens,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        let baseline = sunflow_camera_ray(&camera, 201, 101, 100.0, 50.0, Vec2::splat(0.5)).unwrap();
        camera.projection_offset = [0.2, -0.4];
        let shifted = sunflow_camera_ray(&camera, 201, 101, 80.0, 70.0, Vec2::splat(0.5)).unwrap();
        assert!(baseline.direction_world.distance(shifted.direction_world) < 1e-6);
        assert_eq!(baseline.origin_world_cm, shifted.origin_world_cm);
    }
}

#[test]
fn bundled_sunflow_lens_vectors_match_oracle_with_tight_tolerance() {
    let fixture = include_str!("fixtures/sunflow-camera-rays.tsv");
    for line in fixture.lines().filter(|line| !line.starts_with('#')) {
        let fields = line.split('\t').collect::<Vec<_>>();
        let lens = match fields[0] {
            "Pinhole" => PhotoLens::Pinhole,
            "ThinLens" => PhotoLens::ThinLens,
            "Fisheye" => PhotoLens::Fisheye,
            "Spherical" => PhotoLens::Spherical,
            value => panic!("unknown fixture lens {value}"),
        };
        let number = |index: usize| fields[index].parse::<f32>().unwrap();
        let camera = PhotoCamera {
            camera_to_world: Mat4::IDENTITY,
            horizontal_field_of_view_radians: std::f32::consts::FRAC_PI_2,
            projection_offset: [0.0; 2],
            lens,
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        };
        let ray = sunflow_camera_ray(
            &camera,
            fields[1].parse().unwrap(),
            fields[2].parse().unwrap(),
            number(3),
            number(4),
            Vec2::new(number(5), number(6)),
        )
        .expect("valid oracle ray");
        let expected_origin = Vec3::new(number(7), number(8), number(9));
        let expected_direction = Vec3::new(number(10), number(11), number(12));
        assert!(
            ray.origin_world_cm.distance(expected_origin) <= 1.0e-6,
            "{line}: {:?}",
            ray.origin_world_cm
        );
        assert!(
            ray.direction_world.distance(expected_direction) <= 1.0e-6,
            "{line}: {:?}",
            ray.direction_world
        );
    }
}

#[test]
fn java_lens_output_ratios_are_exact() {
    let mut camera = PhotoCamera {
        camera_to_world: Mat4::IDENTITY,
        horizontal_field_of_view_radians: 1.0,
        projection_offset: [0.0; 2],
        lens: PhotoLens::Pinhole,
        focus_distance_cm: 250.0,
        lens_radius_cm: 1.0,
    };
    assert_eq!(camera.java_image_dimensions(801, 603), (801, 603));
    camera.lens = PhotoLens::Fisheye;
    assert_eq!(camera.java_image_dimensions(801, 603), (801, 801));
    camera.lens = PhotoLens::Spherical;
    assert_eq!(camera.java_image_dimensions(801, 603), (801, 400));
}

#[test]
fn java_photo_and_sunflow_fixture_hash_guard() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D");
    for (relative, expected_size, expected_hash) in [
        (
            "src/com/eteks/sweethome3d/j3d/PhotoRenderer.java",
            74_292,
            0x9b7b_4495_dc1a_b75d,
        ),
        ("lib/sunflow-0.07.3i.jar", 348_010, 0xd016_12c1_c580_4076),
    ] {
        let bytes = fs::read(root.join(relative)).unwrap();
        assert_eq!(bytes.len(), expected_size, "{relative}");
        assert_eq!(fnv64(&bytes), expected_hash, "{relative}");
    }
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
