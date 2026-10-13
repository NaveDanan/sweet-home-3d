//! Project-owned Home Model fixtures for Live 3D Viewport acceptance tests.

pub mod design_demo;
pub mod terrain_example;

use glam::Vec2;
use sh3d_core::{
    CameraKind, DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, LightData,
    LightSource, Room, Wall,
};
use sh3d_io::{Sh3dError, Sh3dWriteOptions, save_sh3d};
use std::{collections::BTreeMap, path::Path};

pub const FIXTURE_NAME: &str = "SH3D Live Viewport Acceptance v1";
pub const FIXTURE_VERSION: u32 = 1;

/// Builds a deterministic home without external or third-party content.
///
/// The fixture covers joined architectural surfaces, several furniture states,
/// a door/window opening, a furniture light, mirroring, transparency and a
/// hidden object. Furniture without model locators intentionally exercises the
/// application's generated proxy geometry.
#[must_use]
pub fn representative_home() -> Home {
    let mut home = Home::new(280.0);
    home.name = Some(FIXTURE_NAME.to_owned());
    home.active_camera = CameraKind::Observer;
    home.observer_camera.x = 600.0;
    home.observer_camera.y = 1_150.0;
    home.observer_camera.z = 520.0;
    home.observer_camera.yaw = -2.35;
    home.observer_camera.pitch = -0.32;
    home.environment.ground_color = 0x7D_86_72;
    home.environment.sky_color = 0xA9_CA_E8;
    home.environment.light_color = 0xD8_D2_C4;
    home.environment.subpart_size_under_light = 40.0;

    home.walls = vec![
        wall("wall-north", 0.0, 0.0, 1_200.0, 0.0, 20.0),
        wall("wall-east", 1_200.0, 0.0, 1_200.0, 800.0, 20.0),
        wall("wall-south", 1_200.0, 800.0, 0.0, 800.0, 20.0),
        wall("wall-west", 0.0, 800.0, 0.0, 0.0, 20.0),
        wall("wall-hall-west", 430.0, 0.0, 430.0, 800.0, 14.0),
        wall("wall-hall-east", 770.0, 0.0, 770.0, 800.0, 14.0),
        wall("wall-room-left", 0.0, 420.0, 430.0, 420.0, 14.0),
        wall("wall-room-right", 770.0, 470.0, 1_200.0, 470.0, 14.0),
    ];
    home.rooms = vec![
        room(
            "room-west",
            &[(0.0, 0.0), (430.0, 0.0), (430.0, 800.0), (0.0, 800.0)],
            0xC9_B7_98,
        ),
        room(
            "room-hall",
            &[(430.0, 0.0), (770.0, 0.0), (770.0, 800.0), (430.0, 800.0)],
            0xB7_BC_C2,
        ),
        room(
            "room-east",
            &[
                (770.0, 0.0),
                (1_200.0, 0.0),
                (1_200.0, 800.0),
                (770.0, 800.0),
            ],
            0xA8_B9_9E,
        ),
    ];

    let mut furniture = vec![
        piece(
            "sofa", "Sofa", 210.0, 90.0, 82.0, 215.0, 210.0, 0.0, 0x5B_6D_7A,
        ),
        piece(
            "coffee-table",
            "Coffee table",
            110.0,
            60.0,
            42.0,
            210.0,
            365.0,
            0.08,
            0x89_62_43,
        ),
        piece(
            "dining-table",
            "Dining table",
            180.0,
            90.0,
            76.0,
            980.0,
            245.0,
            0.0,
            0x79_5A_3A,
        ),
        piece(
            "chair-1",
            "Dining chair",
            48.0,
            52.0,
            92.0,
            880.0,
            165.0,
            0.0,
            0x3A_55_6D,
        ),
        piece(
            "chair-2",
            "Dining chair",
            48.0,
            52.0,
            92.0,
            1_075.0,
            165.0,
            0.0,
            0x3A_55_6D,
        ),
        piece(
            "chair-3",
            "Dining chair",
            48.0,
            52.0,
            92.0,
            880.0,
            330.0,
            std::f32::consts::PI,
            0x3A_55_6D,
        ),
        piece(
            "chair-4",
            "Dining chair",
            48.0,
            52.0,
            92.0,
            1_075.0,
            330.0,
            std::f32::consts::PI,
            0x3A_55_6D,
        ),
        piece(
            "bed",
            "Bed",
            160.0,
            205.0,
            62.0,
            210.0,
            625.0,
            std::f32::consts::FRAC_PI_2,
            0xD2_D0_C8,
        ),
        piece(
            "wardrobe", "Wardrobe", 160.0, 60.0, 220.0, 1_060.0, 720.0, 0.0, 0xC2_A9_7B,
        ),
    ];
    furniture[4].model_mirrored = true;
    furniture[8].visible = false;

    let mut door = piece(
        "hall-door",
        "Hall door",
        95.0,
        18.0,
        210.0,
        430.0,
        250.0,
        std::f32::consts::FRAC_PI_2,
        0xE7_E0_D0,
    );
    door.door_or_window = true;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    door.movable = false;

    let mut lamp = piece(
        "ceiling-lamp",
        "Ceiling lamp",
        42.0,
        42.0,
        18.0,
        960.0,
        390.0,
        0.0,
        0xF2_E1_B0,
    );
    lamp.elevation = 245.0;
    lamp.kind = FurnitureKind::Light(LightData {
        power: 0.75,
        light_sources: vec![LightSource {
            x: 0.5,
            y: 0.5,
            z: 0.45,
            color: 0xFF_E5_B4,
            diameter: Some(12.0),
        }],
        light_source_material_names: Vec::new(),
    });

    let mut glass = piece(
        "glass-console",
        "Glass console",
        125.0,
        36.0,
        78.0,
        610.0,
        690.0,
        0.0,
        0x8F_B8_C8,
    );
    glass.color = Some(0x66_8F_B8_C8);
    furniture.extend([door, lamp, glass]);
    home.furniture = furniture;
    home
}

pub fn write_representative_home(path: impl AsRef<Path>) -> Result<(), Sh3dError> {
    save_sh3d(path, &representative_home(), &Sh3dWriteOptions::default())
}

fn wall(id: &str, x_start: f32, y_start: f32, x_end: f32, y_end: f32, thickness: f32) -> Wall {
    Wall {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start,
        y_start,
        x_end,
        y_end,
        thickness,
        height: None,
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: Some(0xE4_E0_D7),
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: Some(0xDC_D8_CF),
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: Some(0xC8_C4_BC),
    }
}

fn room(id: &str, points: &[(f32, f32)], floor_color: u32) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
        name: Some(id.replace('-', " ")),
        name_x_offset: 0.0,
        name_y_offset: 0.0,
        name_style: None,
        name_angle: 0.0,
        area_visible: false,
        area_x_offset: 0.0,
        area_y_offset: 0.0,
        area_style: None,
        area_angle: 0.0,
        floor_visible: true,
        floor_color: Some(floor_color),
        floor_texture: None,
        floor_shininess: 0.12,
        ceiling_visible: true,
        ceiling_color: Some(0xF4_F1_EB),
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: true,
        level_id: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn piece(
    id: &str,
    name: &str,
    width: f32,
    depth: f32,
    height: f32,
    x: f32,
    y: f32,
    angle: f32,
    color: u32,
) -> HomePieceOfFurniture {
    let mut piece = HomePieceOfFurniture::new(id, name, width, depth, height);
    piece.x = x;
    piece.y = y;
    piece.angle = angle;
    piece.color = Some(color);
    piece
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_io::read_home;
    use std::fs::File;

    #[test]
    fn representative_home_has_stable_scene_coverage() {
        let first = representative_home();
        let second = representative_home();

        assert_eq!(first, second);
        assert_eq!(first.walls.len(), 8);
        assert_eq!(first.rooms.len(), 3);
        assert_eq!(first.furniture.len(), 12);
        assert_eq!(first.active_camera, sh3d_core::CameraKind::Observer);
        assert!(first.furniture.iter().any(|piece| piece.model_mirrored));
        assert!(first.furniture.iter().any(|piece| !piece.visible));
        assert!(first.furniture.iter().all(|piece| {
            piece.model.is_none()
                && piece.icon.is_none()
                && piece.plan_icon.is_none()
                && piece.texture.is_none()
        }));
    }

    #[test]
    fn written_fixture_round_trips_as_a_current_home_archive() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("viewport-acceptance.sh3d");

        write_representative_home(&path).unwrap();
        let reopened = read_home(File::open(&path).unwrap()).unwrap().home;

        assert_eq!(reopened.walls.len(), 8);
        assert_eq!(reopened.rooms.len(), 3);
        assert_eq!(reopened.furniture.len(), 12);
        assert_eq!(reopened.name.as_deref(), Some(FIXTURE_NAME));
    }
}
