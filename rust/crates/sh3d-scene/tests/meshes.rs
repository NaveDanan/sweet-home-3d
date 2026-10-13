use std::{collections::BTreeMap, fs::File, path::PathBuf};

use glam::{Vec2, Vec3};
use sh3d_core::{
    Baseboard, DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, Level, Room, Wall,
};
use sh3d_scene::{SceneGraph, SceneMaterialSlot, SceneMesh, SceneMeshPart};

fn level(id: &str, elevation: f32, floor_thickness: f32, height: f32) -> Level {
    Level {
        id: id.into(),
        properties: BTreeMap::new(),
        name: id.to_owned(),
        elevation,
        floor_thickness,
        height,
        elevation_index: 0,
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
        height: Some(250.0),
        height_at_end: None,
        arc_extent: None,
        level_id: None,
        wall_at_start_id: None,
        wall_at_end_id: None,
        left_side_color: Some(0x11_22_33),
        left_side_texture: None,
        left_side_shininess: 0.25,
        left_side_baseboard: None,
        right_side_color: Some(0x44_55_66),
        right_side_texture: None,
        right_side_shininess: 0.5,
        right_side_baseboard: None,
        symmetric: true,
        pattern: None,
        top_color: Some(0x77_88_99),
    }
}

fn room(id: &str, points: Vec<Vec2>) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points,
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
        floor_color: Some(0xAA_BB_CC),
        floor_texture: None,
        floor_shininess: 0.1,
        ceiling_visible: true,
        ceiling_color: Some(0xDD_EE_FF),
        ceiling_texture: None,
        ceiling_shininess: 0.2,
        ceiling_flat: false,
        level_id: None,
    }
}

fn mesh<'a>(graph: &'a SceneGraph, source: &str, part: SceneMeshPart) -> &'a SceneMesh {
    graph
        .geometry
        .meshes()
        .find(|mesh| mesh.source_id.as_str() == source && mesh.part == part)
        .unwrap()
}

#[test]
fn dropped_room_ceiling_changes_only_the_finish_and_restores_legacy_geometry() {
    let mut home = Home::default();
    home.levels.push(level("upper", 660.0, 30.0, 330.0));
    let mut boundary = wall("boundary");
    boundary.level_id = Some("upper".into());
    boundary.height = Some(330.0);
    home.walls.push(boundary);
    let mut bedroom = room("bedroom", vec![Vec2::ZERO, Vec2::new(100.0, 0.0),
        Vec2::new(100.0, 100.0), Vec2::new(0.0, 100.0)]);
    bedroom.level_id = Some("upper".into());
    bedroom.ceiling_flat = true;
    home.rooms.push(bedroom);
    let original = SceneGraph::from_home(&home);
    let original_floor = mesh(&original, "bedroom", SceneMeshPart::RoomFloor).clone();
    let original_wall = original.geometry.meshes().filter(|mesh| mesh.source_id == "boundary")
        .cloned().collect::<Vec<_>>();
    home.rooms[0].set_ceiling_height_override_cm(Some(307.5)).unwrap();
    let dropped = SceneGraph::from_home(&home);
    let ceiling = mesh(&dropped, "bedroom", SceneMeshPart::RoomCeiling);
    assert!(ceiling.vertices.iter().all(|vertex| (vertex.position_cm.y - 967.5).abs() < 0.001));
    assert!(ceiling.vertices.iter().all(|vertex| vertex.normal.y < -0.99));
    let sh3d_scene::SceneNodeKind::Room(metadata) = &dropped.node_by_key("room:bedroom").unwrap().kind
        else { panic!("room metadata") };
    assert_eq!(metadata.ceiling_height_cm, 307.5);
    assert_eq!(mesh(&dropped, "bedroom", SceneMeshPart::RoomFloor), &original_floor);
    assert_eq!(dropped.geometry.meshes().filter(|mesh| mesh.source_id == "boundary")
        .cloned().collect::<Vec<_>>(), original_wall);
    assert_ne!(dropped.semantic_hash64(), original.semantic_hash64());
    home.rooms[0].set_ceiling_height_override_cm(None).unwrap();
    assert_eq!(SceneGraph::from_home(&home).canonical_bytes(), original.canonical_bytes());
    for malformed in ["NaN", "inf", "-1", "0", "not a height"] {
        home.rooms[0].properties.insert(sh3d_core::ROOM_CEILING_HEIGHT_PROPERTY.into(), malformed.into());
        assert_eq!(SceneGraph::from_home(&home).canonical_bytes(), original.canonical_bytes());
    }
}

#[test]
fn room3d_concave_floor_and_ceiling_are_triangulated_with_java_winding() {
    // Room3D reverses this screen-clockwise contour for floors and retains it
    // for ceilings.  In Java 3D coordinates that yields +Y and -Y normals.
    let mut home = Home::default();
    home.rooms.push(room(
        "concave",
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 40.0),
            Vec2::new(40.0, 40.0),
            Vec2::new(40.0, 100.0),
            Vec2::new(0.0, 100.0),
        ],
    ));

    let graph = SceneGraph::from_home(&home);
    let floor = mesh(&graph, "concave", SceneMeshPart::RoomFloor);
    let ceiling = mesh(&graph, "concave", SceneMeshPart::RoomCeiling);
    assert_eq!(floor.indices.len(), 12);
    assert_eq!(ceiling.indices.len(), 12);
    assert!(floor.vertices.iter().all(|vertex| vertex.normal == Vec3::Y));
    assert!(
        ceiling
            .vertices
            .iter()
            .all(|vertex| vertex.normal == Vec3::NEG_Y)
    );
    assert_eq!(floor.material.slot, SceneMaterialSlot::RoomFloor);
    assert_eq!(ceiling.material.slot, SceneMaterialSlot::RoomCeiling);
    assert_eq!(floor.vertices[2].texture_uv_cm, Vec2::new(100.0, -40.0));
    assert_eq!(ceiling.vertices[2].texture_uv_cm, Vec2::new(100.0, 40.0));
}

#[test]
fn room3d_upper_floor_has_bottom_and_border_at_exact_level_elevations() {
    let mut home = Home::default();
    home.levels.extend([
        level("ground", 0.0, 12.0, 250.0),
        level("upper", 250.0, 20.0, 240.0),
    ]);
    let mut upper = room(
        "upper-room",
        vec![
            Vec2::ZERO,
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 80.0),
            Vec2::new(0.0, 80.0),
        ],
    );
    upper.level_id = Some("upper".into());
    upper.floor_color = Some(0x33_22_11);
    upper.floor_shininess = 0.8;
    upper.ceiling_color = Some(0xF4_F1_EB);
    upper.ceiling_shininess = 0.0;
    home.rooms.push(upper);

    let graph = SceneGraph::from_home(&home);
    let floor = mesh(&graph, "upper-room", SceneMeshPart::RoomFloor);
    let bottom = mesh(&graph, "upper-room", SceneMeshPart::RoomFloorBottom);
    let border = mesh(&graph, "upper-room", SceneMeshPart::RoomFloorBorder);
    assert!(
        floor
            .vertices
            .iter()
            .all(|vertex| vertex.position_cm.y == 250.0)
    );
    assert!(
        bottom
            .vertices
            .iter()
            .all(|vertex| vertex.position_cm.y == 230.0)
    );
    assert_eq!(border.vertices.len(), 16);
    assert_eq!(border.indices.len(), 24);
    assert_eq!(floor.material.slot, SceneMaterialSlot::RoomFloor);
    assert_eq!(floor.material.color, Some(0x33_22_11));
    assert_eq!(bottom.material.slot, SceneMaterialSlot::RoomCeiling);
    assert_eq!(bottom.material.color, Some(0xF4_F1_EB));
    assert_eq!(bottom.material.shininess, 0.0);
}

#[test]
fn wall3d_straight_wall_has_sloping_sides_caps_top_and_bottom() {
    let mut home = Home::default();
    let mut wall = wall("slope");
    wall.height = Some(200.0);
    wall.height_at_end = Some(300.0);
    home.walls.push(wall);

    let graph = SceneGraph::from_home(&home);
    let left = mesh(&graph, "slope", SceneMeshPart::WallLeftSide);
    let right = mesh(&graph, "slope", SceneMeshPart::WallRightSide);
    let top = mesh(&graph, "slope", SceneMeshPart::WallTop);
    assert_eq!(left.vertices.len(), 4);
    assert_eq!(right.vertices.len(), 4);
    assert_eq!(left.material.slot, SceneMaterialSlot::WallLeft);
    assert_eq!(right.material.slot, SceneMaterialSlot::WallRight);
    assert_eq!(left.vertices[0].position_cm, Vec3::new(0.0, 0.0, -5.0));
    assert_eq!(left.vertices[2].position_cm, Vec3::new(100.0, 300.0, -5.0));
    assert!(
        top.vertices
            .iter()
            .any(|vertex| vertex.position_cm.y == 200.0)
    );
    assert!(
        top.vertices
            .iter()
            .any(|vertex| vertex.position_cm.y == 300.0)
    );
    assert!(
        mesh(&graph, "slope", SceneMeshPart::WallStartCap)
            .indices
            .len()
            == 6
    );
    assert!(
        mesh(&graph, "slope", SceneMeshPart::WallBottom)
            .vertices
            .iter()
            .all(|vertex| vertex.normal.y < -0.99)
    );
}

/// Cutting an opening must remove wall only across that opening. Both wall
/// faces are cut independently, and a face that applies an opening's elevation
/// band across the whole wall leaves a slit you can see straight through -
/// which reads as a hole beside every window and door.
#[test]
fn wall_openings_only_cut_their_own_span_on_both_sides() {
    fn covers(mesh: &SceneMesh, along: f32, elevation: f32) -> bool {
        mesh.indices.chunks_exact(3).any(|triangle| {
            let p = triangle
                .iter()
                .map(|index| mesh.vertices[*index as usize].position_cm)
                .collect::<Vec<_>>();
            // wall runs along x, elevation is y; test the (x, y) footprint
            let (ax, ay) = (p[0].x, p[0].y);
            let (bx, by) = (p[1].x, p[1].y);
            let (cx, cy) = (p[2].x, p[2].y);
            let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
            if area.abs() < 1e-6 {
                return false;
            }
            let w0 = ((along - ax) * (cy - ay) - (elevation - ay) * (cx - ax)) / area;
            let w1 = ((bx - ax) * (elevation - ay) - (by - ay) * (along - ax)) / area;
            w0 >= -1e-3 && w1 >= -1e-3 && w0 + w1 <= 1.0 + 1e-3
        })
    }

    let mut home = Home::default();
    let mut long_wall = wall("wall");
    long_wall.x_end = 400.0;
    long_wall.thickness = 22.0;
    // Joined walls are what makes the two sides start at opposite mitre
    // offsets, which is the condition the bug needs.
    long_wall.wall_at_start_id = Some("start-wall".into());
    long_wall.wall_at_end_id = Some("end-wall".into());
    let mut start_wall = wall("start-wall");
    start_wall.thickness = 22.0;
    start_wall.x_start = 0.0;
    start_wall.y_start = -300.0;
    start_wall.x_end = 0.0;
    start_wall.y_end = 0.0;
    start_wall.wall_at_end_id = Some("wall".into());
    let mut end_wall = wall("end-wall");
    end_wall.thickness = 22.0;
    end_wall.x_start = 400.0;
    end_wall.y_start = 0.0;
    end_wall.x_end = 400.0;
    end_wall.y_end = -300.0;
    end_wall.wall_at_start_id = Some("wall".into());
    home.walls.push(long_wall);
    home.walls.push(start_wall);
    home.walls.push(end_wall);
    for (id, x) in [("window-a", 100.0_f32), ("window-b", 300.0)] {
        let mut window = HomePieceOfFurniture::new(id, "Window", 40.0, 10.0, 60.0);
        window.x = x;
        window.elevation = 100.0;
        window.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
        home.furniture.push(window);
    }

    let graph = SceneGraph::from_home(&home);
    let openings = graph.geometry.wall_openings().collect::<Vec<_>>();
    assert_eq!(openings.len(), 2);
    assert_eq!(openings[0].start_distance_cm, 80.0);
    assert_eq!(openings[0].end_distance_cm, 120.0);
    assert_eq!(openings[1].start_distance_cm, 280.0);
    assert_eq!(openings[1].end_distance_cm, 320.0);

    for part in [SceneMeshPart::WallLeftSide, SceneMeshPart::WallRightSide] {
        let side = mesh(&graph, "wall", part);
        // solid wall at the openings' own elevation, outside their spans
        for along in [20.0_f32, 60.0, 200.0, 340.0, 380.0] {
            assert!(
                covers(side, along, 130.0),
                "{part:?} lost wall material at x={along} y=130, which is outside every opening"
            );
        }
        // and the openings themselves stay open
        for along in [100.0_f32, 300.0] {
            assert!(
                !covers(side, along, 130.0),
                "{part:?} kept wall material inside the opening at x={along}"
            );
        }
    }
}

/// A door or window only cuts the part of a wall it actually overlaps. Java
/// intersects the piece with the wall shape; projecting the piece's whole
/// bounding box instead lets a piece that merely reaches a corner carve a full
/// height slot out of a wall it is not mounted in.
#[test]
fn angled_opening_cuts_only_where_it_overlaps_the_wall() {
    let mut home = Home::default();
    let mut long_wall = wall("wall");
    long_wall.x_end = 400.0;
    long_wall.thickness = 20.0;
    home.walls.push(long_wall);

    // A deep piece turned 45 degrees: its bounding box projects far along the
    // wall, but only a small part of it actually reaches the wall.
    let mut door = HomePieceOfFurniture::new("angled", "Angled door", 100.0, 100.0, 200.0);
    door.x = 200.0;
    door.y = 60.0;
    door.angle = std::f32::consts::FRAC_PI_4;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    home.furniture.push(door);

    let graph = SceneGraph::from_home(&home);
    let openings = graph.geometry.wall_openings().collect::<Vec<_>>();
    assert_eq!(openings.len(), 1);
    let span = openings[0].end_distance_cm - openings[0].start_distance_cm;
    // the rotated bounding box spans ~141 cm along the wall; the real overlap
    // with the 20 cm thick wall is far narrower
    assert!(
        span < 90.0,
        "opening cut {span} cm of wall from a piece that barely reaches it"
    );
    assert!(span > 0.0);
}

#[test]
fn wall3d_rectangular_door_is_recorded_and_cut_from_straight_side_meshes() {
    let mut home = Home::default();
    home.walls.push(wall("wall"));
    let mut door = HomePieceOfFurniture::new("door", "Door", 20.0, 20.0, 200.0);
    door.x = 50.0;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        wall_cut_out_on_both_sides: true,
        ..DoorOrWindowData::default()
    });
    home.furniture.push(door);

    let graph = SceneGraph::from_home(&home);
    let openings = graph.geometry.wall_openings().collect::<Vec<_>>();
    assert_eq!(openings.len(), 1);
    assert_eq!(openings[0].start_distance_cm, 40.0);
    assert_eq!(openings[0].end_distance_cm, 60.0);
    assert_eq!(openings[0].bottom_elevation_cm, 0.0);
    assert_eq!(openings[0].top_elevation_cm, 200.0);
    assert!(openings[0].wall_cut_out_on_both_sides);
    assert!(openings[0].cut_applied_to_mesh);
    let reveals = graph
        .geometry
        .meshes()
        .filter(|mesh| mesh.part == SceneMeshPart::WallOpeningReveal)
        .collect::<Vec<_>>();
    assert_eq!(reveals.len(), 2);
    assert_eq!(reveals[0].material.slot, SceneMaterialSlot::WallLeft);
    assert_eq!(reveals[1].material.slot, SceneMaterialSlot::WallRight);
    assert_eq!(reveals[0].indices.len(), 18);

    for part in [SceneMeshPart::WallLeftSide, SceneMeshPart::WallRightSide] {
        let side = mesh(&graph, "wall", part);
        for triangle in side.indices.chunks_exact(3) {
            let center = triangle
                .iter()
                .map(|index| side.vertices[*index as usize].position_cm)
                .sum::<Vec3>()
                / 3.0;
            assert!(
                !(center.x > 40.0 && center.x < 60.0 && center.y > 0.0 && center.y < 200.0),
                "triangle leaked into opening at {center:?}"
            );
        }
    }
}

#[test]
fn wall3d_arc_sampling_matches_java_wall_point_count_and_applies_cutouts() {
    let mut home = Home::default();
    let mut curved = wall("arc");
    curved.arc_extent = Some(std::f32::consts::FRAC_PI_2);
    home.walls.push(curved);
    let graph = SceneGraph::from_home(&home);
    let left = mesh(&graph, "arc", SceneMeshPart::WallLeftSide);
    // Wall.getUnjoinedShapePoints chooses 11 arc segments for these inputs.
    assert_eq!(left.vertices.len(), 44);

    let mut window = HomePieceOfFurniture::new("window", "Window", 200.0, 200.0, 100.0);
    window.x = 50.0;
    window.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    home.furniture.push(window);

    let graph = SceneGraph::from_home(&home);
    let openings = graph.geometry.wall_openings().collect::<Vec<_>>();
    assert_eq!(openings.len(), 1);
    assert!(openings[0].cut_applied_to_mesh);
}

#[test]
fn curved_wall_custom_and_overlapping_openings_use_surface_csg() {
    let mut home = Home::default();
    let mut curved = wall("arc-csg");
    curved.arc_extent = Some(std::f32::consts::PI);
    curved.left_side_baseboard = Some(Baseboard {
        thickness: 2.0,
        height: 10.0,
        color: Some(0x55_66_77),
        texture: None,
    });
    home.walls.push(curved);
    let uncut = SceneGraph::from_home(&home);
    let uncut_area = mesh_area_beyond_radius(
        mesh(&uncut, "arc-csg", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );

    let mut door = HomePieceOfFurniture::new("arched", "Arched door", 30.0, 20.0, 100.0);
    door.x = 50.0;
    door.y = -50.0;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        cut_out_shape: Some("M0,1 L0,.5 A.5,.5 0 0,1 1,.5 L1,1 z".into()),
        ..DoorOrWindowData::default()
    });
    home.furniture.push(door.clone());
    let arched = SceneGraph::from_home(&home);
    let arched_area = mesh_area_beyond_radius(
        mesh(&arched, "arc-csg", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );
    assert!(arched_area < uncut_area, "{arched_area} >= {uncut_area}");
    assert!(mesh_area(mesh(&arched, "arc-csg", SceneMeshPart::WallLeftBaseboard)) > 0.0);
    assert!(
        arched
            .geometry
            .wall_openings()
            .all(|opening| opening.cut_applied_to_mesh)
    );

    if let FurnitureKind::DoorOrWindow(data) = &mut door.kind {
        data.cut_out_shape = Some("M0,0 v1 h1 v-1 z".into());
    }
    home.furniture[0] = door;
    let rectangular = SceneGraph::from_home(&home);
    let rectangular_area = mesh_area_beyond_radius(
        mesh(&rectangular, "arc-csg", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );
    assert!(rectangular_area < arched_area);

    let mut overlap = HomePieceOfFurniture::new("overlap", "Overlapping window", 30.0, 20.0, 60.0);
    overlap.x = 58.0;
    overlap.y = -49.0;
    overlap.elevation = 40.0;
    overlap.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    home.furniture.push(overlap);
    let overlapping = SceneGraph::from_home(&home);
    let overlapping_area = mesh_area_beyond_radius(
        mesh(&overlapping, "arc-csg", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );
    assert!(overlapping_area < rectangular_area);
    assert_eq!(overlapping.geometry.wall_openings().count(), 2);
}

#[test]
fn curved_wall_rectangular_opening_has_stable_csg_surface_oracle() {
    let mut home = Home::default();
    let mut curved = wall("arc-java-oracle");
    curved.arc_extent = Some(std::f32::consts::PI);
    home.walls.push(curved);
    let mut door = HomePieceOfFurniture::new("oracle-door", "Door", 40.0, 20.0, 100.0);
    door.x = 50.0;
    door.y = -50.0;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    home.furniture.push(door);

    let graph = SceneGraph::from_home(&home);
    let area = graph
        .geometry
        .meshes()
        .filter(|mesh| mesh.source_id.as_str() == "arc-java-oracle")
        .map(mesh_area)
        .sum::<f32>();
    assert!((area - 81_128.95).abs() < 0.1, "{area}");
    let opening = graph.geometry.wall_openings().next().unwrap();
    // The original Wall3D oracle reports 30 Wall.getPoints() vertices for
    // this semicircle; the two stored side paths preserve that tessellation.
    assert_eq!(
        opening.left_side_path_cm.len() + opening.right_side_path_cm.len(),
        30
    );
}

#[test]
fn curved_svg_cutout_keeps_piece_vertical_space_when_clipped_by_wall() {
    let mut home = Home::default();
    let mut curved = wall("arc-clipped-opening");
    curved.arc_extent = Some(std::f32::consts::PI);
    home.walls.push(curved);
    let uncut = SceneGraph::from_home(&home);
    let uncut_area = mesh_area_beyond_radius(
        mesh(&uncut, "arc-clipped-opening", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );

    let mut door = HomePieceOfFurniture::new("tall-door", "Tall door", 30.0, 20.0, 400.0);
    door.x = 50.0;
    door.y = -50.0;
    door.elevation = -50.0;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        cut_out_shape: Some("M0,.5 H1 V1 H0 z".into()),
        ..DoorOrWindowData::default()
    });
    home.furniture.push(door);
    let cut = SceneGraph::from_home(&home);
    let cut_area = mesh_area_beyond_radius(
        mesh(&cut, "arc-clipped-opening", SceneMeshPart::WallLeftSide),
        Vec2::new(50.0, 0.0),
        53.0,
    );
    let removed = uncut_area - cut_area;
    // Piece-space Y=.5..1 maps to elevations -50..150. Clipping the piece to
    // the 0..250 wall must therefore retain a 150 cm, not 125 cm, opening.
    assert!((4_400.0..4_700.0).contains(&removed), "{removed}");
}

#[test]
fn room3d_subtracts_later_overlapping_rooms_and_rectangular_staircases() {
    let mut home = Home::default();
    home.levels.push(level("ground", 0.0, 12.0, 250.0));
    let mut first = room(
        "first",
        vec![
            Vec2::ZERO,
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 100.0),
            Vec2::new(0.0, 100.0),
        ],
    );
    first.level_id = Some("ground".into());
    let mut second = room(
        "second",
        vec![
            Vec2::new(50.0, 50.0),
            Vec2::new(150.0, 50.0),
            Vec2::new(150.0, 150.0),
            Vec2::new(50.0, 150.0),
        ],
    );
    second.level_id = Some("ground".into());
    home.rooms.extend([first, second]);

    let graph = SceneGraph::from_home(&home);
    assert!((mesh_area(mesh(&graph, "first", SceneMeshPart::RoomFloor)) - 7_500.0).abs() < 0.1);
    assert!((mesh_area(mesh(&graph, "second", SceneMeshPart::RoomFloor)) - 10_000.0).abs() < 0.1);

    let mut staircase = HomePieceOfFurniture::new("stairs", "Stairs", 20.0, 30.0, 20.0);
    staircase.x = 25.0;
    staircase.y = 25.0;
    staircase.elevation = -10.0;
    staircase.level_id = Some("ground".into());
    staircase.staircase_cut_out_shape = Some("M0,0 v1 h1 v-1 z".into());
    home.furniture.push(staircase);
    let graph = SceneGraph::from_home(&home);
    assert!((mesh_area(mesh(&graph, "first", SceneMeshPart::RoomFloor)) - 6_900.0).abs() < 0.1);
}

#[test]
fn room3d_flattens_the_r9047_curved_staircase_cutout() {
    let mut home = Home::default();
    home.levels.push(level("ground", 0.0, 12.0, 250.0));
    let mut floor = room(
        "floor",
        vec![
            Vec2::new(-50.0, -50.0),
            Vec2::new(50.0, -50.0),
            Vec2::new(50.0, 50.0),
            Vec2::new(-50.0, 50.0),
        ],
    );
    floor.level_id = Some("ground".into());
    home.rooms.push(floor);

    let mut staircase = HomePieceOfFurniture::new("stairs", "Stairs", 20.0, 30.0, 20.0);
    staircase.elevation = -10.0;
    staircase.level_id = Some("ground".into());
    staircase.staircase_cut_out_shape =
        Some("M0.71077,0.94769 L0.5,0.5 h0.5 A0.5,0.5 0 1,0 0.71077,0.94769 z".into());
    home.furniture.push(staircase);

    let graph = SceneGraph::from_home(&home);
    let removed_area = 10_000.0 - mesh_area(mesh(&graph, "floor", SceneMeshPart::RoomFloor));
    assert!((removed_area - 367.965_6).abs() < 0.01, "{removed_area}");
}

#[test]
fn room3d_preserves_nonzero_winding_holes_in_staircase_cutouts() {
    let mut home = Home::default();
    home.levels.push(level("ground", 0.0, 12.0, 250.0));
    let mut floor = room(
        "floor",
        vec![
            Vec2::new(-50.0, -50.0),
            Vec2::new(50.0, -50.0),
            Vec2::new(50.0, 50.0),
            Vec2::new(-50.0, 50.0),
        ],
    );
    floor.level_id = Some("ground".into());
    home.rooms.push(floor);
    let mut staircase = HomePieceOfFurniture::new("stairs", "Stairs", 20.0, 30.0, 20.0);
    staircase.elevation = -10.0;
    staircase.level_id = Some("ground".into());
    staircase.staircase_cut_out_shape = Some("M0 0h1v1h-1z M.25 .25v.5h.5v-.5z".into());
    home.furniture.push(staircase);

    let graph = SceneGraph::from_home(&home);
    let removed_area = 10_000.0 - mesh_area(mesh(&graph, "floor", SceneMeshPart::RoomFloor));
    assert!((removed_area - 450.0).abs() < 0.01, "{removed_area}");

    home.furniture[0].width_in_plan = Some(80.0);
    home.furniture[0].depth_in_plan = Some(90.0);
    home.furniture[0].staircase_cut_out_shape = Some("M invalid".into());
    let graph = SceneGraph::from_home(&home);
    let removed_area = 10_000.0 - mesh_area(mesh(&graph, "floor", SceneMeshPart::RoomFloor));
    assert!((removed_area - 600.0).abs() < 0.01, "{removed_area}");
}

#[test]
fn wall3d_baseboard_solids_inherit_side_material_and_are_cut_by_doors() {
    let mut home = Home::default();
    let mut wall = wall("baseboard");
    wall.left_side_baseboard = Some(Baseboard {
        thickness: 2.0,
        height: 8.0,
        color: None,
        texture: None,
    });
    wall.right_side_baseboard = Some(Baseboard {
        thickness: 3.0,
        height: 10.0,
        color: Some(0xAA_55_11),
        texture: None,
    });
    home.walls.push(wall);
    let mut door = HomePieceOfFurniture::new("door", "Door", 20.0, 20.0, 200.0);
    door.x = 50.0;
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
        wall_cut_out_on_both_sides: true,
        ..DoorOrWindowData::default()
    });
    home.furniture.push(door);

    let graph = SceneGraph::from_home(&home);
    let left = mesh(&graph, "baseboard", SceneMeshPart::WallLeftBaseboard);
    let right = mesh(&graph, "baseboard", SceneMeshPart::WallRightBaseboard);
    assert_eq!(left.material.color, Some(0x11_22_33));
    assert_eq!(right.material.color, Some(0xAA_55_11));
    assert!(
        left.vertices
            .iter()
            .any(|vertex| vertex.position_cm.z == -7.0)
    );
    assert!(
        right
            .vertices
            .iter()
            .any(|vertex| vertex.position_cm.z == 8.0)
    );
    for baseboard in [left, right] {
        for triangle in baseboard.indices.chunks_exact(3) {
            let center = triangle
                .iter()
                .map(|index| baseboard.vertices[*index as usize].position_cm)
                .sum::<Vec3>()
                / 3.0;
            assert!(
                !(center.x > 40.0 && center.x < 60.0),
                "baseboard leaked into door at {center:?}"
            );
        }
    }
}

#[test]
fn official_and_current_fixtures_have_stable_geometry_hashes() {
    let official = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../../sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
    );
    let read = sh3d_io::read_home(File::open(official).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&read.home);
    let repeated = SceneGraph::from_home(&read.home);
    assert_eq!(graph.geometry.meshes().count(), 38);
    assert_eq!(graph.geometry.wall_openings().count(), 2);
    assert_eq!(graph.semantic_hash64(), repeated.semantic_hash64());
    assert_eq!(graph.canonical_bytes(), repeated.canonical_bytes());

    let current = std::env::var_os("SH3D_REAL_FIXTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d")
        });
    if current.is_file() {
        let read = sh3d_io::read_home(File::open(current).unwrap()).unwrap();
        let graph = SceneGraph::from_home(&read.home);
        let repeated = SceneGraph::from_home(&read.home);
        // Counts follow the user-edited home, so only require non-empty,
        // repeatable geometry here; the official fixture above pins counts.
        assert!(graph.geometry.meshes().count() > 0);
        assert!(graph.geometry.wall_openings().count() > 0);
        assert_eq!(graph.semantic_hash64(), repeated.semantic_hash64());
        assert_eq!(graph.canonical_bytes(), repeated.canonical_bytes());
    }
}

#[test]
fn r9047_room_boolean_and_baseboard_sources_are_pinned() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
    let room = std::fs::read(source.join("j3d/Room3D.java")).unwrap();
    assert!(
        room.windows(b"roomVisibleArea.subtract(new Area(getShape(otherRoom.getPoints())))".len())
            .any(|window| window
                == b"roomVisibleArea.subtract(new Area(getShape(otherRoom.getPoints())))")
    );
    assert!(
        room.windows(b"area.subtract(modelManager.getAreaOnFloor(staircase))".len())
            .any(|window| window == b"area.subtract(modelManager.getAreaOnFloor(staircase))")
    );
    let catalog = std::fs::read(source.join("io/DefaultFurnitureCatalog.properties")).unwrap();
    assert!(catalog.windows(b"staircaseCutOutShape#77=M0.71077,0.94769 L0.5,0.5 h0.5 A0.5,0.5 0 1,0 0.71077,0.94769 z".len()).any(|window| window == b"staircaseCutOutShape#77=M0.71077,0.94769 L0.5,0.5 h0.5 A0.5,0.5 0 1,0 0.71077,0.94769 z"));
    let shape_tools = std::fs::read(source.join("j3d/ShapeTools.java")).unwrap();
    assert!(
        shape_tools
            .windows(b"return new Rectangle2D.Float(0, 0, 1, 1)".len())
            .any(|window| window == b"return new Rectangle2D.Float(0, 0, 1, 1)")
    );
    let wall = std::fs::read(source.join("j3d/Wall3D.java")).unwrap();
    assert!(
        wall.windows(b"getWallBaseboardPoints(wallSide)".len())
            .any(|window| window == b"getWallBaseboardPoints(wallSide)")
    );
    assert!(
        wall.windows(b"getBaseboardTopElevation(baseboard)".len())
            .any(|window| window == b"getBaseboardTopElevation(baseboard)")
    );
    for needle in [
        b"wallSideOrBaseboardArea.subtract(pieceArea)".as_slice(),
        b"windowsIntersectionArea.intersect(windowIntersection.getArea())",
        b"frontArea = modelManager.getFrontArea(doorOrWindow.getCutOutShape(), rotation)",
        b"fullFaceArea.subtract(doorOrWindowFrontArea)",
        b"doorOrWindowSurroundingArea.subtract(doorOrWindowFrontArea)",
    ] {
        assert!(wall.windows(needle.len()).any(|window| window == needle));
    }
}

#[test]
fn explicit_id_mesh_fixture_has_a_stable_semantic_hash() {
    let mut home = Home::default();
    home.rooms.push(room(
        "hash-room",
        vec![
            Vec2::ZERO,
            Vec2::new(80.0, 0.0),
            Vec2::new(80.0, 60.0),
            Vec2::new(0.0, 60.0),
        ],
    ));
    home.walls.push(wall("hash-wall"));
    assert_eq!(
        SceneGraph::from_home(&home).semantic_hash64(),
        0x46CB_2F13_AD31_5673
    );
}

fn mesh_area(mesh: &SceneMesh) -> f32 {
    mesh.indices
        .chunks_exact(3)
        .map(|triangle| {
            let a = mesh.vertices[triangle[0] as usize].position_cm;
            let b = mesh.vertices[triangle[1] as usize].position_cm;
            let c = mesh.vertices[triangle[2] as usize].position_cm;
            (b - a).cross(c - a).length() * 0.5
        })
        .sum()
}

fn mesh_area_beyond_radius(mesh: &SceneMesh, center: Vec2, minimum_radius: f32) -> f32 {
    mesh.indices
        .chunks_exact(3)
        .filter_map(|triangle| {
            let vertices = [
                mesh.vertices[triangle[0] as usize].position_cm,
                mesh.vertices[triangle[1] as usize].position_cm,
                mesh.vertices[triangle[2] as usize].position_cm,
            ];
            let normal = [
                mesh.vertices[triangle[0] as usize].normal,
                mesh.vertices[triangle[1] as usize].normal,
                mesh.vertices[triangle[2] as usize].normal,
            ]
            .into_iter()
            .sum::<Vec3>()
            .normalize_or_zero();
            let centroid = (vertices[0] + vertices[1] + vertices[2]) / 3.0;
            let radial = (Vec2::new(centroid.x, centroid.z) - center).normalize_or_zero();
            (Vec2::new(centroid.x, centroid.z).distance(center) > minimum_radius
                && Vec2::new(normal.x, normal.z).dot(radial).abs() > 0.9)
                .then(|| {
                    (vertices[1] - vertices[0])
                        .cross(vertices[2] - vertices[0])
                        .length()
                        * 0.5
                })
        })
        .sum()
}
