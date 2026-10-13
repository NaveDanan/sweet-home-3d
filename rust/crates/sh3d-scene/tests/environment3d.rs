use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageFormat, RgbaImage};
use sh3d_core::{
    BackgroundImage, ContentProperty, Home, HomePieceOfFurniture, HomeTexture, Level, Room, Wall,
};
use sh3d_import::ResourceMap;
use sh3d_io::read_home;
use sh3d_scene::{
    Environment3dOptions, ModelContentResolver, ResolvedModelContent, SceneEnvironmentMeshKind,
    SceneGraph, Sh3dArchiveModelResolver, project_environment_3d,
};

#[derive(Default)]
struct MemoryResolver(BTreeMap<String, Vec<u8>>);

impl ModelContentResolver for MemoryResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        self.0.get(locator).map_or_else(
            || Err(format!("missing {locator}")),
            |bytes| {
                Ok(ResolvedModelContent::new(
                    locator,
                    bytes.clone(),
                    ResourceMap::default(),
                    bytes.len() as u64,
                ))
            },
        )
    }
}

struct RejectDecodeResolver;

impl ModelContentResolver for RejectDecodeResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        panic!("quarantined environment texture {locator:?} reached the decoder")
    }
}

#[test]
fn invalid_saved_vegetation_reports_an_environment_issue_without_rendering_invalid_transforms() {
    let mut home = Home::default();
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_VEGETATION_INSTANCES_PROPERTY.into(),
        "[{}]".into(),
    );
    let graph = SceneGraph::from_home(&home);
    assert!(
        graph
            .environment
            .surroundings_vegetation_instances
            .is_empty()
    );
    let projected = project_environment_3d(
        &home,
        &graph,
        &MemoryResolver::default(),
        &Environment3dOptions::default(),
    );
    assert_eq!(projected.issues.len(), 1);
    assert_eq!(projected.issues[0].key, "surroundings:vegetation");
    assert!(
        projected.issues[0]
            .message
            .contains("invalid surroundings vegetation metadata")
    );
}

#[test]
fn quarantined_environment_texture_is_not_resolved_or_decoded() {
    let mut home = Home::default();
    home.environment.ground_texture = Some(texture(
        "asset-licence-placeholder:ground",
        100.0,
        100.0,
        0.0,
    ));
    let graph = SceneGraph::from_home(&home);

    let projected = project_environment_3d(
        &home,
        &graph,
        &RejectDecodeResolver,
        &Environment3dOptions::default(),
    );

    assert!(projected.textures.is_empty());
    assert_eq!(projected.issues.len(), 1);
    assert!(projected.issues[0].message.contains("quarantined"));
}

#[test]
fn ground_and_sky_meshes_follow_r9047_dimensions_and_orientation() {
    let home = Home::default();
    let graph = SceneGraph::from_home(&home);
    let environment = project_environment_3d(
        &home,
        &graph,
        &MemoryResolver::default(),
        &Environment3dOptions::default(),
    );
    assert!(environment.issues.is_empty());
    assert_eq!(environment.meshes.len(), 4);
    let ground = &environment.meshes[0];
    assert_eq!(ground.kind, SceneEnvironmentMeshKind::Ground);
    assert!(ground.vertices.len() >= 8);
    assert!(ground.vertices.iter().all(|vertex| {
        vertex.position_or_direction.y == -0.2 && vertex.normal == glam::Vec3::Y
    }));

    let horizon = &environment.meshes[2];
    assert_eq!(horizon.kind, SceneEnvironmentMeshKind::HorizonGround);
    assert!(horizon.camera_centered);
    assert_eq!(horizon.vertices.len(), 8);

    // HomeComponent3D.createHalfSphereGeometry: 48 azimuth divisions,
    // 12 latitude bands, four source vertices per quad.
    let sky = &environment.meshes[3];
    assert_eq!(sky.kind, SceneEnvironmentMeshKind::Sky);
    assert!(sky.camera_centered);
    assert!(!sky.lighting_enabled);
    assert_eq!(sky.vertices.len(), 48 * 12 * 4);
    assert_eq!(sky.indices.len(), 48 * 12 * 6);
    assert_eq!(sky.vertices[0].position_or_direction.y, -0.01);
    assert_eq!(environment.semantic_hash64(), 16_309_744_084_299_279_122);
}

#[test]
fn textures_and_visible_ground_background_use_java_transforms() {
    let bytes = png_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128]);
    let resolver = MemoryResolver(BTreeMap::from([
        ("ground".into(), bytes.clone()),
        ("sky".into(), bytes.clone()),
        ("plan".into(), bytes),
    ]));
    let mut home = Home::default();
    home.environment.ground_texture = Some(texture("ground", 200.0, 100.0, 0.0));
    home.environment.sky_texture = Some(texture("sky", 100.0, 100.0, 0.25));
    home.environment.background_image_visible_on_ground_3d = true;
    home.background_image = Some(BackgroundImage {
        image: ContentProperty("plan".into()),
        scale_distance: 100.0,
        scale_distance_x_start: 0.0,
        scale_distance_y_start: 0.0,
        scale_distance_x_end: 100.0,
        scale_distance_y_end: 0.0,
        x_origin: 10.0,
        y_origin: 20.0,
        visible: true,
    });
    let graph = SceneGraph::from_home(&home);
    let environment =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    assert!(environment.issues.is_empty(), "{:?}", environment.issues);
    assert_eq!(environment.textures.len(), 3);
    assert_eq!(environment.meshes.len(), 5);
    let ground = &environment.meshes[0];
    assert_eq!(ground.texture_index, Some(0));
    assert_eq!(ground.color_rgb, glam::Vec3::ONE);
    let sky = &environment.meshes[4];
    assert_eq!(sky.texture_index, Some(2));
    assert_eq!(sky.vertices[0].texture_coordinate.x, -0.25);
    let background = &environment.meshes[2];
    assert_eq!(
        background.kind,
        SceneEnvironmentMeshKind::BackgroundImageGround
    );
    assert_eq!(background.texture_index, Some(1));
    assert_eq!(
        background.vertices[0].position_or_direction,
        glam::Vec3::new(-10.0, -0.1, -20.0)
    );
    assert_eq!(
        background.vertices[2].position_or_direction,
        glam::Vec3::new(-8.0, -0.1, -19.0)
    );
}

#[test]
fn malformed_environment_textures_are_bounded_issues() {
    let mut home = Home::default();
    home.environment.ground_texture = Some(texture("bad", 100.0, 100.0, 0.0));
    let graph = SceneGraph::from_home(&home);
    let resolver = MemoryResolver(BTreeMap::from([("bad".into(), vec![0; 128])]));
    let environment =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    assert_eq!(environment.issues.len(), 1);
    assert_eq!(environment.issues[0].key, "ground");
    assert_eq!(environment.meshes[0].texture_index, None);
}

#[test]
fn level_zero_background_precedence_matches_ground3d() {
    let bytes = png_rgba(1, 1, &[255, 255, 255, 255]);
    let resolver = MemoryResolver(BTreeMap::from([
        ("home-plan".into(), bytes.clone()),
        ("level-plan".into(), bytes),
    ]));
    let mut home = Home::default();
    home.environment.background_image_visible_on_ground_3d = true;
    home.background_image = Some(background("home-plan"));
    home.levels.push(Level {
        id: "ground-level".into(),
        properties: BTreeMap::new(),
        name: "Ground".into(),
        elevation: 0.0,
        floor_thickness: 10.0,
        height: 250.0,
        elevation_index: 0,
        background_image: Some(background("level-plan")),
        visible: true,
        viewable: true,
    });
    let graph = SceneGraph::from_home(&home);
    let projected =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    assert_eq!(projected.textures.len(), 1);
    assert_eq!(projected.textures[0].source_name, "level-plan");
    assert_eq!(projected.meshes.len(), 5);

    // Ground3D doesn't fall back to Home.backgroundImage when levels exist.
    home.levels[0].background_image.as_mut().unwrap().visible = false;
    let graph = SceneGraph::from_home(&home);
    let projected =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    assert!(
        projected
            .meshes
            .iter()
            .all(|mesh| mesh.kind != SceneEnvironmentMeshKind::BackgroundImageGround)
    );
}

#[test]
fn below_ground_camera_switches_horizon_planes_to_grayscale_half_sphere() {
    let mut home = Home::default();
    home.top_camera.z = -10.0;
    let graph = SceneGraph::from_home(&home);
    let projected = project_environment_3d(
        &home,
        &graph,
        &MemoryResolver::default(),
        &Environment3dOptions::default(),
    );
    assert!(
        projected
            .meshes
            .iter()
            .all(|mesh| mesh.kind != SceneEnvironmentMeshKind::HorizonGround)
    );
    let bottom = projected
        .meshes
        .iter()
        .filter(|mesh| mesh.kind == SceneEnvironmentMeshKind::BelowGroundSky)
        .collect::<Vec<_>>();
    assert_eq!(bottom.len(), 1);
    assert!(bottom.iter().all(|mesh| mesh.camera_centered));
    assert_eq!(bottom[0].vertices.len(), 48 * 48);
    assert_eq!(bottom[0].indices.len(), 48 * 12 * 6);
    let colors = bottom[0]
        .vertices
        .iter()
        .filter_map(|vertex| vertex.color_rgb)
        .collect::<Vec<_>>();
    assert!(
        colors
            .iter()
            .all(|color| color.x == color.y && color.y == color.z)
    );
    assert!((colors[0].x - 0.895).abs() < 1.0e-6);
    assert!((colors.iter().map(|color| color.x).reduce(f32::min).unwrap() - 0.4).abs() < 1.0e-6);
}

#[test]
fn ground3d_excavates_multiple_underground_room_levels_and_side_walls() {
    let mut home = Home::default();
    home.environment.ground_texture = Some(texture("ground", 200.0, 100.0, 0.0));
    home.levels.extend([
        level("basement", -100.0, 0),
        level("sub-basement", -250.0, 0),
    ]);
    home.rooms.push(room(
        "upper-room",
        "basement",
        &[
            glam::Vec2::new(0.0, 0.0),
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(100.0, 100.0),
            glam::Vec2::new(0.0, 100.0),
        ],
    ));
    home.rooms.push(room(
        "lower-room",
        "sub-basement",
        &[
            glam::Vec2::new(25.0, 25.0),
            glam::Vec2::new(75.0, 25.0),
            glam::Vec2::new(75.0, 75.0),
            glam::Vec2::new(25.0, 75.0),
        ],
    ));
    let graph = SceneGraph::from_home(&home);
    let resolver = MemoryResolver(BTreeMap::from([(
        "ground".into(),
        png_rgba(1, 1, &[255, 255, 255, 255]),
    )]));
    let projected =
        project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    let upper_sides = projected
        .meshes
        .iter()
        .find(|mesh| mesh.key == "environment:ground:sides:basement")
        .unwrap();
    let lower_sides = projected
        .meshes
        .iter()
        .find(|mesh| mesh.key == "environment:ground:sides:sub-basement")
        .unwrap();
    let elevations = |mesh: &sh3d_scene::SceneEnvironmentMesh| {
        mesh.vertices.iter().fold(
            (f32::INFINITY, f32::NEG_INFINITY),
            |(minimum, maximum), vertex| {
                (
                    minimum.min(vertex.position_or_direction.y),
                    maximum.max(vertex.position_or_direction.y),
                )
            },
        )
    };
    assert_eq!(elevations(upper_sides), (-100.2, -0.2));
    assert_eq!(elevations(lower_sides), (-250.2, -100.2));
    // The equivalent r9047 AWT Areas are two four-edge rectangles. Ground3D
    // emits one quad per edge for each elevation interval.
    assert_eq!(upper_sides.indices.len(), 4 * 6);
    assert_eq!(lower_sides.indices.len(), 4 * 6);
    let edge_length = upper_sides.vertices[0]
        .position_or_direction
        .distance(upper_sides.vertices[1].position_or_direction);
    assert!(
        ((upper_sides.vertices[1].texture_coordinate.x
            - upper_sides.vertices[0].texture_coordinate.x)
            .abs()
            - edge_length / 200.0)
            .abs()
            < 1.0e-5
    );
    assert!(
        ((upper_sides.vertices[3].texture_coordinate.y
            - upper_sides.vertices[0].texture_coordinate.y)
            .abs()
            - 1.0)
            .abs()
            < 1.0e-5
    );
}

#[test]
fn ground3d_excavates_area_enclosed_by_underground_walls() {
    let mut home = Home::default();
    home.levels.push(level("basement", -100.0, 0));
    for (index, (start, end)) in [
        ((0.0, 0.0), (100.0, 0.0)),
        ((100.0, 0.0), (100.0, 100.0)),
        ((100.0, 100.0), (0.0, 100.0)),
        ((0.0, 100.0), (0.0, 0.0)),
    ]
    .into_iter()
    .enumerate()
    {
        home.walls.push(Wall {
            id: format!("basement-wall-{index}").into(),
            properties: BTreeMap::new(),
            x_start: start.0,
            y_start: start.1,
            x_end: end.0,
            y_end: end.1,
            thickness: 10.0,
            height: Some(250.0),
            height_at_end: None,
            arc_extent: None,
            level_id: Some("basement".into()),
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
        });
    }
    let graph = SceneGraph::from_home(&home);
    let projected = project_environment_3d(
        &home,
        &graph,
        &MemoryResolver::default(),
        &Environment3dOptions::default(),
    );
    let basement = projected
        .meshes
        .iter()
        .find(|mesh| mesh.key == "environment:ground:level:basement")
        .unwrap();
    let area = basement
        .indices
        .chunks_exact(3)
        .map(|triangle| {
            let points = [triangle[0], triangle[1], triangle[2]].map(|index| {
                let point = basement.vertices[index as usize].position_or_direction;
                glam::Vec2::new(point.x, point.z)
            });
            (points[1] - points[0])
                .perp_dot(points[2] - points[0])
                .abs()
                * 0.5
        })
        .sum::<f32>();
    assert!((12_000.0..12_200.0).contains(&area), "{area}");
}

#[test]
fn ground3d_uses_model_floor_area_for_underground_staircases() {
    let mut home = Home::default();
    home.levels.push(level("basement", -100.0, 0));
    let mut staircase = HomePieceOfFurniture::new("stairs", "Stairs", 20.0, 30.0, 200.0);
    staircase.level_id = Some("basement".into());
    staircase.staircase_cut_out_shape =
        Some("M0.71077,0.94769 L0.5,0.5 h0.5 A0.5,0.5 0 1,0 0.71077,0.94769 z".into());
    home.furniture.push(staircase);
    let graph = SceneGraph::from_home(&home);
    let projected = project_environment_3d(
        &home,
        &graph,
        &MemoryResolver::default(),
        &Environment3dOptions::default(),
    );
    let basement = projected
        .meshes
        .iter()
        .find(|mesh| mesh.key == "environment:ground:level:basement")
        .unwrap();
    let area = basement
        .indices
        .chunks_exact(3)
        .map(|triangle| {
            let points = [triangle[0], triangle[1], triangle[2]].map(|index| {
                let point = basement.vertices[index as usize].position_or_direction;
                glam::Vec2::new(point.x, point.z)
            });
            (points[1] - points[0])
                .perp_dot(points[2] - points[0])
                .abs()
                * 0.5
        })
        .sum::<f32>();
    // Java ModelManager / AWT Area oracle for this catalog path: 367.96562348 cm².
    assert!((area - 367.965_6).abs() < 0.01, "{area}");
}

#[test]
fn r9047_ground_excavation_and_background_sources_are_pinned() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
    let ground = fs::read(source.join("j3d/Ground3D.java")).unwrap();
    for needle in [
        b"areaRemovedFromGround.add(roomArea)".as_slice(),
        b"levelAreas.getWallArea().add(new Area(getShape(wall.getPoints())))",
        b"area.subtract(pointsArea)",
        b"outsideGroundArea.subtract(groundArea)",
        b"addAreaSidesGeometry(groundShape, groundTexture, points, elevation, previousLevelElevation - elevation)",
    ] {
        assert!(
            ground
                .windows(needle.len())
                .any(|window| window == needle)
        );
    }
    let component = fs::read(source.join("swing/HomeComponent3D.java")).unwrap();
    assert!(
        component
            .windows(b"new Point3f(-1f, -0.01f, -1f)".len())
            .any(|window| window == b"new Point3f(-1f, -0.01f, -1f)")
    );
    assert!(
        component
            .windows(b"bottomRenderingAttributes.setVisible(home.getCamera().getZ() < 0)".len())
            .any(|window| window
                == b"bottomRenderingAttributes.setVisible(home.getCamera().getZ() < 0)")
    );
    assert!(
        component
            .windows(b"final int divisionCount = 48".len())
            .any(|window| window == b"final int divisionCount = 48")
    );
    assert!(
        component
            .windows(b"float color1 = .9f + y * .5f".len())
            .any(|window| window == b"float color1 = .9f + y * .5f")
    );
}

#[test]
fn immutable_real_environment_projection_is_repeatable() {
    let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
    if !path.exists() {
        return;
    }
    let before = fs::metadata(path).unwrap().len();
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let first = project_environment_3d(
        &loaded.home,
        &graph,
        &Sh3dArchiveModelResolver::new(path),
        &Environment3dOptions::default(),
    );
    let second = project_environment_3d(
        &loaded.home,
        &graph,
        &Sh3dArchiveModelResolver::new(path),
        &Environment3dOptions::default(),
    );
    assert_eq!(first, second);
    assert!(first.issues.is_empty(), "{:?}", first.issues);
    // The fixture is a user-edited home: `first == second` pins repeatability,
    // while absolute hashes live in the synthetic tests above.
    assert!(!first.meshes.is_empty());
    assert_eq!(fs::metadata(path).unwrap().len(), before);
}

fn texture(locator: &str, width: f32, height: f32, x_offset: f32) -> HomeTexture {
    HomeTexture {
        catalog_id: None,
        name: locator.into(),
        creator: None,
        image: ContentProperty(locator.into()),
        width,
        height,
        x_offset,
        y_offset: 0.0,
        angle: 0.0,
        scale: 1.0,
        fitting_area: false,
        left_to_right_oriented: true,
    }
}

fn background(locator: &str) -> BackgroundImage {
    BackgroundImage {
        image: ContentProperty(locator.into()),
        scale_distance: 100.0,
        scale_distance_x_start: 0.0,
        scale_distance_y_start: 0.0,
        scale_distance_x_end: 100.0,
        scale_distance_y_end: 0.0,
        x_origin: 0.0,
        y_origin: 0.0,
        visible: true,
    }
}

fn level(id: &str, elevation: f32, elevation_index: i32) -> Level {
    Level {
        id: id.into(),
        properties: BTreeMap::new(),
        name: id.into(),
        elevation,
        floor_thickness: 20.0,
        height: 250.0,
        elevation_index,
        background_image: None,
        visible: true,
        viewable: true,
    }
}

fn room(id: &str, level_id: &str, points: &[glam::Vec2]) -> Room {
    Room {
        id: id.into(),
        properties: BTreeMap::new(),
        points: points.to_vec(),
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
        ceiling_flat: true,
        level_id: Some(level_id.into()),
    }
}

fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let image = RgbaImage::from_raw(width, height, rgba.to_vec()).unwrap();
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}
