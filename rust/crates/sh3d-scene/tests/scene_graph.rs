use glam::{Vec2, Vec3};
use sh3d_core::{
    CameraKind, FurnitureKind, Home, HomePieceOfFurniture, Level, LightData, LightSource, Room,
    Wall,
};
use sh3d_scene::{
    SceneCamera, SceneCameraKind, SceneFurnitureClass, SceneGraph, SceneLightKind, SceneLightScope,
    SceneNodeKind,
};
use std::{collections::BTreeMap, fs::File, path::PathBuf};

fn level(
    id: &str,
    elevation: f32,
    floor_thickness: f32,
    height: f32,
    elevation_index: i32,
) -> Level {
    Level {
        id: id.into(),
        properties: BTreeMap::new(),
        name: id.to_owned(),
        elevation,
        floor_thickness,
        height,
        elevation_index,
        background_image: None,
        visible: true,
        viewable: true,
    }
}

fn wall(id: &str) -> Wall {
    Wall {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start: 0.0,
        y_start: 0.0,
        x_end: 100.0,
        y_end: 0.0,
        thickness: 10.0,
        height: None,
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: None,
        left_side_texture: None,
        left_side_shininess: 0.0,
        left_side_baseboard: None,
        right_side_color: None,
        right_side_texture: None,
        right_side_shininess: 0.0,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: None,
    }
}

fn room(id: &str) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points: vec![
            Vec2::ZERO,
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 80.0),
            Vec2::new(0.0, 80.0),
        ],
        name: None,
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
        floor_color: None,
        floor_texture: None,
        floor_shininess: 0.0,
        ceiling_visible: true,
        ceiling_color: None,
        ceiling_texture: None,
        ceiling_shininess: 0.0,
        ceiling_flat: false,
        level_id: None,
    }
}

fn assert_vec3_close(actual: Vec3, expected: Vec3) {
    assert!(
        actual.distance(expected) < 0.0001,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn home_root_preserves_java_in_scope_object_order() {
    let mut home = Home::default();
    home.rooms.extend([room("room-a"), room("room-b")]);
    home.walls.extend([wall("wall-a"), wall("wall-b")]);
    home.furniture.push(HomePieceOfFurniture::new(
        "chair", "Chair", 40.0, 40.0, 90.0,
    ));

    let graph = SceneGraph::from_home(&home);
    let keys = graph
        .root
        .children
        .iter()
        .map(|node| node.key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        &keys[..5],
        [
            "room:room-a",
            "room:room-b",
            "wall:wall-a",
            "wall:wall-b",
            "furniture:chair",
        ]
    );
    assert_eq!(
        &keys[5..],
        [
            "scene-light:directional:0",
            "scene-light:directional:1",
            "scene-light:directional:2",
            "scene-light:directional:3",
            "scene-light:ambient",
        ]
    );
}

#[test]
fn level_visibility_is_explicit_and_gates_objects() {
    let mut home = Home::default();
    let mut hidden = level("hidden", 250.0, 20.0, 240.0, 1);
    hidden.visible = false;
    home.levels.push(hidden.clone());
    let mut hidden_room = room("hidden-room");
    hidden_room.level_id = Some(hidden.id.clone());
    home.rooms.push(hidden_room);

    let graph = SceneGraph::from_home(&home);
    assert!(!graph.levels[0].visibility.effective);
    let room = graph.node_by_key("room:hidden-room").unwrap();
    assert_eq!(room.transform.translation_cm, Vec3::new(0.0, 250.0, 0.0));
    assert!(room.visibility.object_visible);
    assert!(!room.visibility.level_visible);
    assert!(room.visibility.level_viewable);
    assert!(!room.visibility.effective);
}

#[test]
fn wall_vertical_extent_matches_wall3d_floor_shift_rules() {
    let mut home = Home::default();
    home.levels.extend([
        level("ground", 0.0, 12.0, 250.0, 0),
        level("upper", 250.0, 20.0, 240.0, 1),
    ]);
    let mut upper_wall = wall("upper-wall");
    upper_wall.level_id = Some(home.levels[1].id.clone());
    upper_wall.height = Some(100.0);
    upper_wall.height_at_end = Some(150.0);
    home.walls.push(upper_wall);

    let graph = SceneGraph::from_home(&home);
    let node = graph.node_by_key("wall:upper-wall").unwrap();
    assert!((node.transform.translation_cm.y - 230.1).abs() < 0.0001);
    let SceneNodeKind::Wall(wall) = &node.kind else {
        panic!("expected wall node")
    };
    assert!((wall.height_at_start_cm - 119.9).abs() < 0.0001);
    assert!((wall.height_at_end_cm - 169.9).abs() < 0.0001);
}

#[test]
fn recursive_furniture_retains_group_structure_and_java_leaf_transform() {
    let mut home = Home::default();
    home.levels.push(level("upper", 250.0, 20.0, 240.0, 1));
    let mut leaf = HomePieceOfFurniture::new("leaf", "Leaf", 20.0, 60.0, 40.0);
    leaf.x = 10.0;
    leaf.y = 20.0;
    leaf.elevation = 3.0;
    leaf.angle = std::f32::consts::FRAC_PI_2;
    leaf.pitch = 0.1;
    leaf.roll = 0.2;
    leaf.model_mirrored = true;
    leaf.height_in_plan = Some(50.0);
    leaf.level_id = Some(home.levels[0].id.clone());

    let mut nested = HomePieceOfFurniture::new("nested", "Nested", 1.0, 1.0, 1.0);
    nested.kind = FurnitureKind::Group;
    nested.children.push(leaf);
    let mut group = HomePieceOfFurniture::new("group", "Group", 1.0, 1.0, 1.0);
    group.kind = FurnitureKind::Group;
    group.children.push(nested);
    home.furniture.push(group);

    let graph = SceneGraph::from_home(&home);
    assert!(matches!(
        graph.root.children[0].kind,
        SceneNodeKind::FurnitureGroup(_)
    ));
    let leaf = graph.node_by_key("furniture:leaf").unwrap();
    assert_vec3_close(leaf.transform.translation_cm, Vec3::new(10.0, 278.0, 20.0));
    assert_eq!(leaf.transform.yaw_y_radians, -std::f32::consts::FRAC_PI_2);
    assert_eq!(leaf.transform.pitch_x_radians, -0.1);
    assert_eq!(leaf.transform.roll_z_radians, -0.2);
    assert_eq!(leaf.transform.scale, Vec3::new(-20.0, 40.0, 60.0));
    assert_vec3_close(
        leaf.transform.matrix().transform_point3(Vec3::ZERO),
        leaf.transform.translation_cm,
    );
    let SceneNodeKind::Furniture(furniture) = &leaf.kind else {
        panic!("expected furniture leaf")
    };
    assert_eq!(furniture.class, SceneFurnitureClass::Piece);

    home.furniture[0].visible = false;
    let hidden_graph = SceneGraph::from_home(&home);
    let hidden_leaf = hidden_graph.node_by_key("furniture:leaf").unwrap();
    assert!(!hidden_leaf.visibility.ancestors_visible);
    assert!(!hidden_leaf.visibility.effective);
}

#[test]
fn furniture_point_light_matches_homepiece3d_position_color_and_enablement() {
    let mut home = Home::default();
    home.environment.light_color = 0;
    home.environment.subpart_size_under_light = 10.0;
    let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 100.0, 40.0, 80.0);
    lamp.x = 10.0;
    lamp.y = 20.0;
    lamp.elevation = 5.0;
    lamp.angle = std::f32::consts::FRAC_PI_2;
    lamp.kind = FurnitureKind::Light(LightData {
        power: 0.5,
        light_sources: vec![LightSource {
            x: 1.0,
            y: 0.0,
            z: 0.5,
            color: 0xFF_0000,
            diameter: Some(0.25),
        }],
        light_source_material_names: Vec::new(),
    });
    home.furniture.push(lamp);

    let graph = SceneGraph::from_home(&home);
    let light = graph.node_by_key("furniture-light:lamp:0").unwrap();
    assert!(light.visibility.effective);
    assert_vec3_close(light.transform.translation_cm, Vec3::new(-10.0, 45.0, 70.0));
    let SceneNodeKind::Light(light) = &light.kind else {
        panic!("expected light node")
    };
    assert_eq!(light.kind, SceneLightKind::Point);
    assert_eq!(light.color_rgb, Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(light.attenuation, Some(Vec3::new(0.25, 0.0, 0.000_002_5)));
    assert_eq!(light.diameter_cm, Some(25.0));
    assert_eq!(
        light.influencing_scope,
        SceneLightScope::Sphere {
            center_world_cm: Vec3::ZERO,
            radius_cm: 1.0e7,
        }
    );
}

#[test]
fn furniture_point_light_uses_first_containing_room_bounding_leaf() {
    let mut home = Home::default();
    home.environment.light_color = 0;
    home.environment.subpart_size_under_light = 10.0;
    home.levels.push(level("ground", 100.0, 20.0, 240.0, 0));
    let mut room = room("lit-room");
    room.level_id = Some("ground".into());
    room.points = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(200.0, 0.0),
        Vec2::new(200.0, 100.0),
        Vec2::new(0.0, 100.0),
    ];
    home.rooms.push(room);
    let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 20.0, 20.0, 40.0);
    lamp.x = 50.0;
    lamp.y = 40.0;
    lamp.level_id = Some("ground".into());
    lamp.kind = FurnitureKind::Light(LightData {
        power: 1.0,
        light_sources: vec![LightSource {
            x: 0.5,
            y: 0.5,
            z: 0.5,
            color: 0xFF_FF_FF,
            diameter: None,
        }],
        light_source_material_names: Vec::new(),
    });
    home.furniture.push(lamp);

    let graph = SceneGraph::from_home(&home);
    let node = graph.node_by_key("furniture-light:lamp:0").unwrap();
    let SceneNodeKind::Light(light) = &node.kind else {
        panic!("expected light")
    };
    assert_eq!(
        light.influencing_scope,
        SceneLightScope::Box {
            minimum_world_cm: Vec3::new(-0.1, 99.9, -0.1),
            maximum_world_cm: Vec3::new(200.1, 340.1, 100.1),
        }
    );
}

#[test]
fn active_camera_environment_and_default_lights_are_projected() {
    let mut home = Home::default();
    home.active_camera = CameraKind::Observer;
    home.observer_camera.x = 11.0;
    home.observer_camera.y = 22.0;
    home.observer_camera.z = 33.0;
    home.observer_camera.yaw = 0.25;
    home.observer_camera.pitch = 0.5;
    home.observer_camera.field_of_view = 0.0;
    home.environment.light_color = 0x80_40_20;
    home.environment.walls_alpha = 0.35;
    home.environment.all_levels_visible = true;

    let graph = SceneGraph::from_home(&home);
    assert_eq!(SceneCamera::from_home(&home), graph.camera);
    assert_eq!(graph.camera.kind, SceneCameraKind::Observer);
    assert_eq!(
        graph.camera.transform.translation_cm,
        Vec3::new(11.0, 33.0, 22.0)
    );
    assert_eq!(
        graph.camera.transform.yaw_y_radians,
        -0.25 + std::f32::consts::PI
    );
    assert_eq!(graph.camera.transform.pitch_x_radians, -0.5);
    assert!((graph.camera.field_of_view_radians.to_degrees() - 63.0).abs() < 0.0001);
    assert_eq!(graph.environment.walls_alpha, 0.35);
    assert!(graph.environment.all_levels_visible);

    let first_light = graph.node_by_key("scene-light:directional:0").unwrap();
    let SceneNodeKind::Light(light) = &first_light.kind else {
        panic!("expected default light")
    };
    assert_vec3_close(
        light.color_rgb,
        Vec3::new(128.0 / 255.0, 64.0 / 255.0, 32.0 / 255.0),
    );
    assert_eq!(light.direction, Some(Vec3::new(1.5, -0.8, -1.0)));
}

#[test]
fn camera_projection_changes_the_scene_without_changing_pose_or_geometry() {
    let mut home = Home::default();
    let centered = SceneGraph::from_home(&home);
    home.top_camera.set_projection_offset([0.125, -0.25]).unwrap();
    let shifted = SceneGraph::from_home(&home);
    assert_eq!(shifted.camera.projection_offset, [0.125, -0.25]);
    assert_eq!(centered.camera.transform, shifted.camera.transform);
    assert_eq!(centered.geometry, shifted.geometry);
    assert_ne!(centered.semantic_hash64(), shifted.semantic_hash64());
    home.top_camera.set_projection_offset([0.0; 2]).unwrap();
    assert_eq!(centered.semantic_hash64(), SceneGraph::from_home(&home).semantic_hash64());
}

#[test]
fn surroundings_vegetation_changes_environment_identity_without_weakening_site_filtering() {
    let mut home = Home::default();
    home.site = Some(sh3d_core::Site {
        x: 50.0,
        y: 50.0,
        width: 100.0,
        depth: 100.0,
        ..Default::default()
    });
    let mut inside = HomePieceOfFurniture::new("inside", "Inside", 10.0, 10.0, 10.0);
    inside.x = 50.0;
    inside.y = 50.0;
    let mut outside = HomePieceOfFurniture::new("outside", "Off-Site furniture", 10.0, 10.0, 10.0);
    outside.x = -420.0;
    outside.y = 1040.0;
    home.furniture = vec![inside, outside];
    let site = home.site.clone();
    let original = SceneGraph::from_home(&home);
    let tree = sh3d_core::SurroundingsVegetationInstance {
        id: "west-tree".into(),
        resource_key: sh3d_core::BROADLEAF_TREE_SMALL_02_RESOURCE_KEY.into(),
        position_cm: [-420.0, 1040.0, -25.0],
        yaw_radians: 0.28,
        scale: 1.25,
    };
    home.environment
        .set_surroundings_vegetation_instances(&[tree.clone()])
        .unwrap();
    let planted = SceneGraph::from_home(&home);
    assert_eq!(
        planted.environment.surroundings_vegetation_instances,
        vec![tree.clone()]
    );
    let xml = sh3d_io::write_home_xml(&home).unwrap();
    let recovered = sh3d_io::read_home_xml(std::io::Cursor::new(xml))
        .unwrap()
        .home;
    assert_eq!(
        recovered
            .environment
            .surroundings_vegetation_instances()
            .unwrap(),
        vec![tree.clone()]
    );
    assert_eq!(recovered.site, site);
    assert_ne!(original.semantic_hash64(), planted.semantic_hash64());
    assert_eq!(original.geometry, planted.geometry);
    assert_eq!(original.root, planted.root);
    assert_eq!(home.site, site);
    assert!(home.off_site_ids().contains(&"outside".into()));
    assert_eq!(home.on_site_home().furniture.len(), 1);
    assert!(planted.node_by_key("furniture:outside").is_none());
    let mut moved = tree;
    moved.position_cm[1] += 100.0;
    home.environment
        .set_surroundings_vegetation_instances(&[moved])
        .unwrap();
    assert_ne!(
        planted.semantic_hash64(),
        SceneGraph::from_home(&home).semantic_hash64()
    );
    home.environment
        .set_surroundings_vegetation_instances(&[])
        .unwrap();
    assert_eq!(
        original.semantic_hash64(),
        SceneGraph::from_home(&home).semantic_hash64()
    );
}

#[test]
fn semantic_bytes_and_hash_are_repeatable_and_change_with_scene_state() {
    let mut home = Home::default();
    home.rooms.push(room("room"));
    home.walls.push(wall("wall"));
    let first = SceneGraph::from_home(&home);
    let second = SceneGraph::from_home(&home);
    assert_eq!(first, second);
    assert_eq!(first.canonical_bytes(), second.canonical_bytes());
    assert_eq!(first.semantic_hash64(), second.semantic_hash64());
    assert_ne!(first.semantic_hash64(), 0);

    home.walls[0].height = Some(350.0);
    let changed = SceneGraph::from_home(&home);
    assert_ne!(first.semantic_hash64(), changed.semantic_hash64());
}

#[test]
fn real_project_fixture_projects_repeatably_when_available() {
    let fixture = std::env::var_os("SH3D_REAL_FIXTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d")
        });
    if !fixture.is_file() {
        return;
    }

    let read = sh3d_io::read_home(File::open(&fixture).unwrap()).unwrap();
    assert!(!read.home.walls.is_empty());
    assert!(!read.home.furniture.is_empty());
    let first = SceneGraph::from_home(&read.home);
    let second = SceneGraph::from_home(&read.home);
    assert_eq!(first.semantic_hash64(), second.semantic_hash64());
    assert_eq!(first.canonical_bytes(), second.canonical_bytes());
    assert_eq!(
        first.root.children.len(),
        read.home.rooms.len()
            + read.home.walls.len()
            + read.home.furniture.len()
            + read.home.labels.len()
            + 5
    );
    assert!(first.nodes_depth_first().len() > first.root.children.len());
}
