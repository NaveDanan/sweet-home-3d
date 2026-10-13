use std::{collections::BTreeMap, time::Instant};

use glam::{Vec2, Vec3};
use sh3d_core::terrain::{
    AnalysisOverlay, ElevatedPoint, ElevationRegion, GradePath, GradeSurface, GradingControl,
    GradingKind, PlanPath, PlanPoint, PlaneGrade, Profile, RetainingWall, Side, SurveyPoint,
    Terrain, TerrainTarget,
};
use sh3d_core::{
    DoorOrWindowData, DrawingSet, FurnitureKind, Home, HomePieceOfFurniture, Level, Room, Site,
    Wall,
};
use sh3d_scene::{
    Environment3dOptions, ModelContentResolver, ResolvedModelContent, SceneEnvironment3d,
    SceneEnvironmentMesh, SceneEnvironmentMeshKind, SceneGraph, project_environment_3d,
};

struct NoAssets;

impl ModelContentResolver for NoAssets {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        Err(format!("unexpected asset {locator}"))
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<PlanPoint> {
    vec![
        PlanPoint::new(x0, y0),
        PlanPoint::new(x1, y0),
        PlanPoint::new(x1, y1),
        PlanPoint::new(x0, y1),
    ]
}

fn region(id: &str, boundary: Vec<PlanPoint>, surface: GradeSurface) -> ElevationRegion {
    ElevationRegion {
        id: id.into(),
        boundary,
        surface,
        enabled: true,
    }
}

fn control(id: &str, kind: GradingKind) -> GradingControl {
    GradingControl {
        id: id.into(),
        name: String::new(),
        enabled: true,
        kind,
    }
}

fn slope_terrain() -> Terrain {
    let mut terrain = Terrain::default();
    terrain.datum.reference_elevation_cm = 10_600.0;
    let plane = PlaneGrade::from_points(
        ElevatedPoint::new(0.0, 0.0, 0.0),
        ElevatedPoint::new(0.0, 4000.0, -600.0),
    )
    .unwrap();
    terrain.existing.regions.push(region(
        "slope",
        rect(0.0, 0.0, 3000.0, 4000.0),
        GradeSurface::Plane(plane),
    ));
    terrain
}

fn slope_site() -> Site {
    Site {
        x: 1500.0,
        y: 2000.0,
        width: 3000.0,
        depth: 4000.0,
        ..Site::default()
    }
}

fn project(home: &Home) -> SceneEnvironment3d {
    project_environment_3d(
        home,
        &SceneGraph::from_home(home),
        &NoAssets,
        &Environment3dOptions::default(),
    )
}

fn terrain_ground(environment: &SceneEnvironment3d) -> &SceneEnvironmentMesh {
    environment
        .meshes
        .iter()
        .find(|mesh| mesh.key == "site:terrain:ground")
        .expect("terrain ground mesh")
}

#[test]
fn only_presented_terrain_changes_the_scene_semantic_hash() {
    let mut home = Home::default();
    home.site = Some(Site::default());
    let mut terrain = slope_terrain();
    terrain.existing.points.push(SurveyPoint {
        id: "hash-point".into(),
        position: ElevatedPoint::new(1500.0, 2000.0, -300.0),
        code: String::new(),
        enabled: true,
        source: None,
    });
    home.terrain = Some(terrain);
    let first = SceneGraph::from_home(&home);
    assert!(first.environment.terrain_hash.is_some());

    home.terrain.as_mut().unwrap().display.show_grade_arrows = true;
    home.terrain.as_mut().unwrap().display.overlay = AnalysisOverlay::Slope;
    let plan_only = SceneGraph::from_home(&home);
    assert_eq!(
        plan_only.environment.terrain_hash,
        first.environment.terrain_hash
    );
    assert_eq!(plan_only.semantic_hash64(), first.semantic_hash64());

    home.terrain.as_mut().unwrap().display.smooth_shading = false;
    let flat_shaded = SceneGraph::from_home(&home);
    assert_ne!(flat_shaded.semantic_hash64(), plan_only.semantic_hash64());

    home.terrain.as_mut().unwrap().existing.points[0].position.z -= 10.0;
    let source_changed = SceneGraph::from_home(&home);
    assert_ne!(
        source_changed.environment.terrain_hash,
        flat_shaded.environment.terrain_hash
    );

    home.drawing_set = Some(DrawingSet::default());
    assert_eq!(
        SceneGraph::from_home(&home).semantic_hash64(),
        source_changed.semantic_hash64()
    );

    home.terrain.as_mut().unwrap().display.visible_3d = false;
    let hidden = SceneGraph::from_home(&home);
    assert!(hidden.environment.terrain_hash.is_none());
    home.terrain = None;
    assert_eq!(
        SceneGraph::from_home(&home).semantic_hash64(),
        hidden.semantic_hash64()
    );
}

#[test]
fn empty_terrain_does_not_participate_in_the_3d_environment() {
    let mut home = Home::default();
    home.site = Some(Site::default());
    home.terrain = Some(Terrain::default());

    let graph = SceneGraph::from_home(&home);
    let environment = project(&home);
    assert!(graph.environment.terrain_hash.is_none());
    assert!(!graph.environment.terrain_hide_surroundings);
    assert!(
        !environment
            .meshes
            .iter()
            .any(|mesh| mesh.key.contains("terrain:ground"))
    );
}

#[test]
fn homes_without_presented_terrain_keep_identical_hashes_and_environment_meshes() {
    for site in [None, Some(Site::default())] {
        let mut home = Home::default();
        home.site = site;
        let baseline_graph = SceneGraph::from_home(&home);
        let baseline_environment = project(&home);

        let mut inactive = Terrain::default();
        inactive.enabled = false;
        home.terrain = Some(inactive);

        assert_eq!(
            SceneGraph::from_home(&home).semantic_hash64(),
            baseline_graph.semantic_hash64()
        );
        assert_eq!(project(&home), baseline_environment);
    }
}

#[test]
fn exact_slope_projects_through_site_without_flat_ground_underlay() {
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(slope_terrain());
    let environment = project(&home);
    let ground = terrain_ground(&environment);

    assert!(
        environment
            .meshes
            .iter()
            .filter(|mesh| mesh.key.contains("terrain"))
            .all(|mesh| mesh.key.starts_with("site:"))
    );
    assert!(ground.vertices.iter().all(|vertex| {
        (vertex.position_or_direction.y + 0.15 * vertex.position_or_direction.z).abs() <= 0.1
    }));
    for mesh in environment.meshes.iter().filter(|mesh| {
        mesh.kind == SceneEnvironmentMeshKind::Ground && !mesh.key.contains("terrain")
    }) {
        assert!(
            mesh.indices.is_empty(),
            "flat Site ground remained under full terrain coverage: {}",
            mesh.key
        );
    }
}

#[test]
fn retaining_wall_is_separate_and_ground_does_not_bridge_its_step() {
    let mut terrain = Terrain::default();
    terrain.existing.regions.push(region(
        "flat",
        rect(0.0, 0.0, 3000.0, 4000.0),
        GradeSurface::Flat { elevation: -150.0 },
    ));
    terrain.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(200.0, 200.0, 2800.0, 3800.0),
        },
    ));
    terrain.grading.push(control(
        "upper",
        GradingKind::Pad {
            boundary: rect(500.0, 500.0, 2500.0, 1960.0),
            surface: GradeSurface::Flat { elevation: 0.0 },
            excavate: false,
        },
    ));
    terrain.grading.push(control(
        "lower",
        GradingKind::Pad {
            boundary: rect(500.0, 2040.0, 2500.0, 3500.0),
            surface: GradeSurface::Flat { elevation: -300.0 },
            excavate: false,
        },
    ));
    terrain.grading.push(control(
        "wall",
        GradingKind::RetainingWall(RetainingWall {
            path: PlanPath::polyline(vec![
                PlanPoint::new(600.0, 2000.0),
                PlanPoint::new(2400.0, 2000.0),
            ]),
            thickness: 30.0,
            retained_side: Side::Left,
            top: Profile::constant(40.0),
            base: Profile::constant(-340.0),
            high_ground: Profile::constant(0.0),
            low_ground: Profile::constant(-300.0),
            color: Some(0xFF_776655),
            cap: None,
        }),
    ));
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(terrain);
    let environment = project(&home);

    assert!(
        environment
            .meshes
            .iter()
            .any(|mesh| mesh.key == "site:terrain:wall:wall" && !mesh.indices.is_empty())
    );
    let ground = terrain_ground(&environment);
    for triangle in ground.indices.chunks_exact(3) {
        let points = [triangle[0], triangle[1], triangle[2]]
            .map(|index| ground.vertices[index as usize].position_or_direction);
        let crosses = points
            .iter()
            .any(|point| point.y > -1.0 && 1990.0 < point.z && point.z < 2030.0)
            && points
                .iter()
                .any(|point| point.y < -299.0 && 1990.0 < point.z && point.z < 2030.0);
        assert!(
            !crosses,
            "terrain triangle bridged the retained step: {points:?}"
        );
    }
}

#[test]
fn graded_path_overlay_is_visible_from_above_without_z_fighting() {
    let mut terrain = slope_terrain();
    terrain.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(0.0, 0.0, 3000.0, 4000.0),
        },
    ));
    terrain.grading.push(control(
        "drive",
        GradingKind::Path(GradePath {
            centerline: PlanPath::polyline(vec![
                PlanPoint::new(500.0, 500.0),
                PlanPoint::new(1500.0, 1500.0),
            ]),
            profile: Profile::linear(-75.0, -225.0, 2.0_f64.sqrt() * 1000.0),
            width: 200.0,
            crossfall: 0.0,
            color: Some(0x6E_6A_64),
        }),
    ));
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(terrain);
    let environment = project(&home);
    let proposed = sh3d_terrain::evaluate_cached(home.terrain.as_ref().unwrap())
        .proposed
        .as_ref()
        .unwrap()
        .clone();
    let path = environment
        .meshes
        .iter()
        .find(|mesh| mesh.key == "site:terrain:path:drive")
        .expect("graded path overlay");
    assert!(!path.indices.is_empty());
    assert!(path.vertices.iter().all(|vertex| vertex.normal.y > 0.99));
    for vertex in &path.vertices {
        let point = PlanPoint::new(
            vertex.position_or_direction.x as f64,
            vertex.position_or_direction.z as f64,
        );
        assert!(
            (vertex.position_or_direction.y as f64 - proposed.sample(point).unwrap() - 0.5).abs()
                < 0.1
        );
    }
}

#[test]
fn terrain_target_and_invalid_proposed_fallbacks_are_reported() {
    let site = Site {
        x: 500.0,
        y: 500.0,
        width: 1000.0,
        depth: 1000.0,
        ..Site::default()
    };
    let mut terrain = Terrain::default();
    terrain.datum.reference_elevation_cm = 12_345.0;
    terrain.existing.regions.push(region(
        "existing",
        rect(0.0, 0.0, 1000.0, 1000.0),
        GradeSurface::Flat { elevation: -100.0 },
    ));
    terrain.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(0.0, 0.0, 1000.0, 1000.0),
        },
    ));
    terrain.grading.push(control(
        "pad",
        GradingKind::Pad {
            boundary: rect(250.0, 250.0, 750.0, 750.0),
            surface: GradeSurface::Flat { elevation: 0.0 },
            excavate: false,
        },
    ));
    let mut home = Home::default();
    home.site = Some(site);
    home.terrain = Some(terrain.clone());
    let proposed = project(&home);
    assert!(
        terrain_ground(&proposed)
            .vertices
            .iter()
            .any(|vertex| vertex.position_or_direction.y.abs() < 0.1)
    );

    home.terrain.as_mut().unwrap().display.active_target = TerrainTarget::Existing;
    let existing = project(&home);
    assert!(
        terrain_ground(&existing)
            .vertices
            .iter()
            .all(|vertex| (vertex.position_or_direction.y + 100.0).abs() < 0.1)
    );

    terrain.grading.push(control(
        "conflict",
        GradingKind::Pad {
            boundary: rect(400.0, 400.0, 900.0, 900.0),
            surface: GradeSurface::Flat { elevation: 50.0 },
            excavate: false,
        },
    ));
    home.terrain = Some(terrain.clone());
    let stale = project(&home);
    assert!(
        stale
            .issues
            .iter()
            .any(|issue| issue.message.contains("last valid Proposed"))
    );
    assert!(
        terrain_ground(&stale)
            .vertices
            .iter()
            .any(|vertex| vertex.position_or_direction.y.abs() < 0.1)
    );

    terrain.id = "fallback-existing".into();
    home.terrain = Some(terrain);
    let fallback_existing = project(&home);
    assert!(
        fallback_existing
            .issues
            .iter()
            .any(|issue| issue.message.contains("Existing surface"))
    );
    assert!(
        terrain_ground(&fallback_existing)
            .vertices
            .iter()
            .all(|vertex| (vertex.position_or_direction.y + 100.0).abs() < 0.1)
    );

    let mut no_surface = Terrain::default();
    no_surface.id = "no-valid-surface".into();
    home.terrain = Some(no_surface);
    let flat = project(&home);
    assert!(
        flat.issues
            .iter()
            .any(|issue| issue.message.contains("flat Site ground"))
    );
    assert!(
        !flat
            .meshes
            .iter()
            .any(|mesh| mesh.key.contains("terrain:ground"))
    );
}

#[test]
fn split_level_walkout_excavates_the_footprint_without_moving_furniture() {
    let footprint = rect(1000.0, 2200.0, 2000.0, 3000.0);
    let mut terrain = slope_terrain();
    terrain.grading.push(control(
        "limit",
        GradingKind::GradeLimit {
            boundary: rect(100.0, 100.0, 2900.0, 3900.0),
        },
    ));
    terrain.grading.push(control(
        "terrace",
        GradingKind::Pad {
            boundary: footprint.clone(),
            surface: GradeSurface::Flat { elevation: -320.0 },
            excavate: true,
        },
    ));

    let mut home = Home::default();
    home.site = Some(slope_site());
    home.levels = vec![level("main", 0.0, 0), level("lower", -300.0, -1)];
    let mut lower_wall = wall("walkout-wall", 1000.0, 3000.0, 2000.0, 3000.0);
    lower_wall.level_id = Some("lower".into());
    home.walls.push(lower_wall);
    home.rooms.push(room(
        "lower-room",
        "lower",
        &[
            Vec2::new(1000.0, 2200.0),
            Vec2::new(2000.0, 2200.0),
            Vec2::new(2000.0, 3000.0),
            Vec2::new(1000.0, 3000.0),
        ],
    ));
    let mut door = HomePieceOfFurniture::new("walkout-door", "Walkout door", 100.0, 20.0, 210.0);
    door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
    door.x = 1500.0;
    door.y = 3000.0;
    door.level_id = Some("lower".into());
    home.furniture.push(door);
    let mut chair = HomePieceOfFurniture::new("lower-chair", "Chair", 50.0, 50.0, 90.0);
    chair.x = 1400.0;
    chair.y = 2600.0;
    chair.level_id = Some("lower".into());
    home.furniture.push(chair);

    let without_terrain = SceneGraph::from_home(&home);
    home.terrain = Some(terrain.clone());
    let with_terrain = SceneGraph::from_home(&home);
    assert!(
        with_terrain
            .node_by_key("furniture:walkout-door")
            .unwrap()
            .visibility
            .effective
    );
    for id in ["walkout-door", "lower-chair"] {
        assert_eq!(
            with_terrain
                .node_by_key(&format!("furniture:{id}"))
                .unwrap()
                .transform,
            without_terrain
                .node_by_key(&format!("furniture:{id}"))
                .unwrap()
                .transform
        );
    }

    let environment = project(&home);
    let ground = terrain_ground(&environment);
    for triangle in ground.indices.chunks_exact(3) {
        let centroid = triangle
            .iter()
            .map(|index| ground.vertices[*index as usize].position_or_direction)
            .sum::<Vec3>()
            / 3.0;
        assert!(
            !(1000.0 < centroid.x
                && centroid.x < 2000.0
                && 2200.0 < centroid.z
                && centroid.z < 3000.0),
            "terrain remained inside the excavated building footprint"
        );
    }
    let evaluation = sh3d_terrain::evaluate_cached(&terrain);
    assert!(
        evaluation
            .proposed
            .as_ref()
            .unwrap()
            .sample(PlanPoint::new(1500.0, 3000.0))
            .unwrap()
            <= -300.0
    );
}

#[test]
fn terrain_is_suspended_hidden_and_controls_surroundings_visibility() {
    let mut home = Home::default();
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
        "subron".into(),
    );
    home.terrain = Some(slope_terrain());
    let suspended = project(&home);
    assert!(!suspended.surroundings.is_empty());
    assert!(
        !suspended
            .meshes
            .iter()
            .any(|mesh| mesh.key.contains("terrain"))
    );

    home.site = Some(slope_site());
    home.terrain.as_mut().unwrap().display.visible_3d = false;
    let hidden = project(&home);
    assert!(!hidden.surroundings.is_empty());
    assert!(
        !hidden
            .meshes
            .iter()
            .any(|mesh| mesh.key.contains("terrain"))
    );

    home.terrain.as_mut().unwrap().display.visible_3d = true;
    let retained = hidden.with_updated_terrain(&home).unwrap();
    assert!(
        !retained.surroundings.is_empty(),
        "placing elevations preserves surroundings by default"
    );
    assert!(std::sync::Arc::ptr_eq(
        &hidden.surroundings,
        &retained.surroundings
    ));
    for height in [-400.0, -200.0, -600.0] {
        home.terrain.as_mut().unwrap().existing.regions[0].surface =
            GradeSurface::Flat { elevation: height };
        let edited = retained.with_updated_terrain(&home).unwrap();
        assert!(std::sync::Arc::ptr_eq(
            &retained.surroundings,
            &edited.surroundings
        ));
        assert_eq!(retained.surroundings, edited.surroundings);
    }
    home.terrain.as_mut().unwrap().display.hide_surroundings = true;
    let shown = project(&home);
    assert!(shown.surroundings.is_empty());
    assert!(
        shown
            .meshes
            .iter()
            .any(|mesh| mesh.key == "site:terrain:ground")
    );
}

#[test]
fn ten_thousand_point_projection_builds_boundary_coverage_quickly() {
    let mut terrain = Terrain::default();
    let mut count = 0;
    for row in 0..100 {
        for column in 0..100 {
            count += 1;
            let jitter = ((count * 7919) % 97) as f64 / 97.0 * 10.0;
            let (x, y) = (
                column as f64 * 50.0 + jitter,
                row as f64 * 50.0 + jitter * 0.5,
            );
            terrain.existing.points.push(SurveyPoint {
                id: format!("p{count}").into(),
                position: ElevatedPoint::new(x, y, -0.08 * y + 30.0 * (x / 900.0).sin()),
                code: String::new(),
                enabled: true,
                source: None,
            });
        }
    }
    let evaluation = sh3d_terrain::evaluate_cached(&terrain);
    let proposed = evaluation.proposed.as_ref().unwrap();
    let (minimum, maximum) = proposed.bounds().unwrap();
    let mut home = Home::default();
    home.site = Some(Site {
        x: ((minimum.x + maximum.x) * 0.5) as f32,
        y: ((minimum.y + maximum.y) * 0.5) as f32,
        width: (maximum.x - minimum.x) as f32,
        depth: (maximum.y - minimum.y) as f32,
        ..Site::default()
    });
    home.terrain = Some(terrain);

    let started = Instant::now();
    let environment = project(&home);
    let elapsed = started.elapsed();
    let terrain_area = mesh_plan_area(terrain_ground(&environment));
    let flat_area = environment
        .meshes
        .iter()
        .filter(|mesh| {
            mesh.kind == SceneEnvironmentMeshKind::Ground && !mesh.key.contains("terrain")
        })
        .map(mesh_plan_area)
        .sum::<f64>();
    let coverage_area = f64::from(home.site.as_ref().unwrap().area_cm2()) - flat_area;
    let expected = proposed.mesh().plan_area();
    eprintln!(
        "terrain projection perf: 10000 points, {} triangles, {:?}, coverage {:.1} / mesh {:.1} cm2",
        proposed.triangle_count(),
        elapsed,
        coverage_area,
        expected
    );
    assert!(elapsed.as_secs_f64() < 20.0, "projection took {elapsed:?}");
    assert!((terrain_area - expected).abs() / expected < 1e-5);
    assert!((coverage_area - expected).abs() / expected < 1e-4);
}

#[test]
fn terrain_does_not_change_off_site_classification() {
    let mut home = Home::default();
    home.site = Some(slope_site());
    let mut inside = HomePieceOfFurniture::new("inside", "Inside", 100.0, 100.0, 100.0);
    inside.x = 1500.0;
    inside.y = 2000.0;
    let mut outside = HomePieceOfFurniture::new("outside", "Outside", 100.0, 100.0, 100.0);
    outside.x = 8000.0;
    outside.y = 8000.0;
    home.furniture = vec![inside, outside];

    let baseline_ids = home.off_site_ids();
    let baseline_nodes = SceneGraph::from_home(&home)
        .nodes_depth_first()
        .into_iter()
        .filter_map(|node| node.source_id.clone())
        .collect::<Vec<_>>();
    home.terrain = Some(slope_terrain());
    assert_eq!(home.off_site_ids(), baseline_ids);
    assert_eq!(
        SceneGraph::from_home(&home)
            .nodes_depth_first()
            .into_iter()
            .filter_map(|node| node.source_id.clone())
            .collect::<Vec<_>>(),
        baseline_nodes
    );
}

fn mesh_plan_area(mesh: &SceneEnvironmentMesh) -> f64 {
    mesh.indices
        .chunks_exact(3)
        .map(|triangle| {
            let points = [triangle[0], triangle[1], triangle[2]].map(|index| {
                let position = mesh.vertices[index as usize].position_or_direction;
                (f64::from(position.x), f64::from(position.z))
            });
            ((points[1].0 - points[0].0) * (points[2].1 - points[0].1)
                - (points[1].1 - points[0].1) * (points[2].0 - points[0].0))
                .abs()
                * 0.5
        })
        .sum()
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

fn wall(id: &str, x_start: f32, y_start: f32, x_end: f32, y_end: f32) -> Wall {
    Wall {
        id: id.into(),
        properties: BTreeMap::new(),
        x_start,
        y_start,
        x_end,
        y_end,
        thickness: 20.0,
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

fn room(id: &str, level_id: &str, points: &[Vec2]) -> Room {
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

fn sketch_slope_terrain() -> Terrain {
    // Ground falls 3 m from the west edge to the east edge of the site.
    let mut terrain = Terrain::default();
    terrain.id = "sketch-slope".into();
    terrain.existing.extent = Some(rect(0.0, 0.0, 3000.0, 4000.0));
    terrain
        .existing
        .sketch
        .add_point(PlanPoint::new(0.0, 2000.0), 0.0);
    terrain
        .existing
        .sketch
        .add_point(PlanPoint::new(3000.0, 2000.0), -300.0);
    terrain
}

fn foundation_meshes(environment: &SceneEnvironment3d) -> Vec<&SceneEnvironmentMesh> {
    environment
        .meshes
        .iter()
        .filter(|mesh| mesh.key.starts_with("site:terrain:foundation:"))
        .collect()
}

#[test]
fn selected_walls_and_floors_follow_ground_while_other_architecture_stays_level() {
    use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
    use sh3d_scene::SceneMeshPart;
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(sketch_slope_terrain());
    home.levels.push(level("ground", 0.0, 0));
    home.walls
        .push(wall("fence", 1000.0, 1000.0, 2800.0, 1000.0));
    home.walls
        .push(wall("house", 1000.0, 2200.0, 2800.0, 2200.0));
    home.rooms.push(room(
        "path",
        "ground",
        &[
            Vec2::new(800.0, 1200.0),
            Vec2::new(2300.0, 1200.0),
            Vec2::new(2300.0, 1700.0),
            Vec2::new(800.0, 1700.0),
        ],
    ));
    let baseline = SceneGraph::from_home(&home);
    let placement = TerrainPlacement {
        mode: TerrainPlacementMode::FollowTerrain,
        offset_cm: 5.0,
    };
    placement.write(&mut home.walls[0].properties);
    placement.write(&mut home.rooms[0].properties);
    let graph = SceneGraph::from_home(&home);
    let surface = sh3d_terrain::evaluate_cached(home.terrain.as_ref().unwrap())
        .proposed
        .as_ref()
        .unwrap()
        .clone();
    let ground = |v: &sh3d_scene::SceneVertex| {
        surface
            .sample(PlanPoint::new(
                f64::from(v.position_cm.x),
                f64::from(v.position_cm.z),
            ))
            .unwrap() as f32
    };
    for mesh in graph
        .geometry
        .meshes()
        .filter(|mesh| mesh.source_id.as_str() == "fence")
    {
        if matches!(
            mesh.part,
            SceneMeshPart::WallBottom | SceneMeshPart::WallTop
        ) {
            let height = if mesh.part == SceneMeshPart::WallTop {
                home.wall_height
            } else {
                0.0
            };
            assert!(!mesh.vertices.is_empty());
            for v in &mesh.vertices {
                assert!((v.position_cm.y - ground(v) - 5.0 - height).abs() < 0.01);
            }
        }
    }
    let floor = graph
        .geometry
        .meshes()
        .find(|mesh| mesh.source_id.as_str() == "path" && mesh.part == SceneMeshPart::RoomFloor)
        .unwrap();
    assert!(!floor.vertices.is_empty());
    for v in &floor.vertices {
        assert!((v.position_cm.y - ground(v) - 5.2).abs() < 0.01);
        assert!(v.normal.y > 0.0 && (v.normal.length() - 1.0).abs() < 1e-5);
    }
    let unchanged = |mesh: &&sh3d_scene::SceneMesh| {
        mesh.source_id.as_str() == "house" || mesh.part == SceneMeshPart::RoomCeiling
    };
    assert_eq!(
        graph
            .geometry
            .meshes()
            .filter(unchanged)
            .collect::<Vec<_>>(),
        baseline
            .geometry
            .meshes()
            .filter(unchanged)
            .collect::<Vec<_>>()
    );
    assert!(
        !foundation_meshes(&project(&home))
            .iter()
            .any(|mesh| mesh.key.ends_with(":fence"))
    );
    home.terrain.as_mut().unwrap().display.visible_3d = false;
    assert_eq!(
        SceneGraph::from_home(&home).geometry,
        graph.geometry,
        "hiding the ground must not detach walls and floors from it"
    );
    let level_placement = TerrainPlacement {
        mode: TerrainPlacementMode::BuildingLevel,
        offset_cm: 25.0,
    };
    level_placement.write(&mut home.walls[0].properties);
    level_placement.write(&mut home.rooms[0].properties);
    let raised = SceneGraph::from_home(&home);
    for mesh in raised
        .geometry
        .meshes()
        .filter(|mesh| mesh.source_id.as_str() == "fence" || mesh.part == SceneMeshPart::RoomFloor)
    {
        let original = baseline
            .geometry
            .meshes()
            .find(|original| original.key == mesh.key)
            .unwrap();
        assert_eq!(mesh.vertices.len(), original.vertices.len());
        for (vertex, original) in mesh.vertices.iter().zip(&original.vertices) {
            assert!((vertex.position_cm.y - original.position_cm.y - 25.0).abs() < 1e-5);
        }
    }
}

#[test]
fn terrain_placement_splits_floors_at_bends_and_wall_faces_at_shared_edges() {
    use sh3d_core::terrain::SketchBend;
    use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
    use sh3d_scene::SceneMeshPart;
    let mut home = Home::default();
    home.site = Some(slope_site());
    let mut terrain = sketch_slope_terrain();
    terrain.existing.sketch.links[0].bend = Some(SketchBend {
        station: 0.5,
        elevation: -500.0,
    });
    home.terrain = Some(terrain);
    home.levels.push(level("ground", 0.0, 0));
    home.walls
        .push(wall("fence", 800.0, 2000.0, 2300.0, 2000.0));
    home.rooms.push(room(
        "path",
        "ground",
        &[
            Vec2::new(800.0, 1200.0),
            Vec2::new(2300.0, 1200.0),
            Vec2::new(2300.0, 1700.0),
            Vec2::new(800.0, 1700.0),
        ],
    ));
    let placement = TerrainPlacement {
        mode: TerrainPlacementMode::FollowTerrain,
        offset_cm: 0.0,
    };
    placement.write(&mut home.walls[0].properties);
    placement.write(&mut home.rooms[0].properties);
    let graph = SceneGraph::from_home(&home);
    let surface = sh3d_terrain::evaluate_cached(home.terrain.as_ref().unwrap())
        .proposed
        .as_ref()
        .unwrap()
        .clone();
    let floor = graph
        .geometry
        .meshes()
        .find(|mesh| mesh.part == SceneMeshPart::RoomFloor)
        .unwrap();
    assert!(
        floor.indices.len() > 6,
        "a curved surface needs more than the room's corner triangles"
    );
    assert!(
        floor
            .vertices
            .iter()
            .any(|v| (v.position_cm.x - 1500.0).abs() < 0.01)
    );
    for indices in floor.indices.chunks_exact(3) {
        let center = indices
            .iter()
            .map(|&i| floor.vertices[i as usize].position_cm)
            .sum::<Vec3>()
            / 3.0;
        let height = surface
            .sample(PlanPoint::new(f64::from(center.x), f64::from(center.z)))
            .unwrap() as f32;
        assert!(
            (center.y - height - 0.2).abs() < 0.02,
            "floor floated above or cut through the bent terrain: center={center:?}, ground={height}, vertices={:?}",
            indices
                .iter()
                .map(|&i| floor.vertices[i as usize].position_cm)
                .collect::<Vec<_>>()
        );
    }
    for mesh in graph
        .geometry
        .meshes()
        .filter(|mesh| mesh.source_id.as_str() == "fence")
    {
        let mut triangles = std::collections::BTreeSet::new();
        for indices in mesh.indices.chunks_exact(3) {
            let mut points = indices
                .iter()
                .map(|&i| {
                    mesh.vertices[i as usize]
                        .position_cm
                        .to_array()
                        .map(|v| (v * 1000.0).round() as i64)
                })
                .collect::<Vec<_>>();
            points.sort_unstable();
            assert!(
                triangles.insert(points.clone()),
                "duplicate wall triangle causes flickering: {} {points:?}",
                mesh.key
            );
        }
    }
    TerrainPlacement::default().write(&mut home.walls[0].properties);
    TerrainPlacement::default().write(&mut home.rooms[0].properties);
    let restored = SceneGraph::from_home(&home);
    assert!(
        restored
            .geometry
            .meshes()
            .filter(|mesh| mesh.part == SceneMeshPart::RoomFloor)
            .flat_map(|mesh| &mesh.vertices)
            .all(|v| v.position_cm.y == 0.0)
    );
}

#[test]
fn terrain_placement_keeps_both_faces_of_a_site_boundary_wall_on_ground() {
    use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
    use sh3d_scene::SceneMeshPart;
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(sketch_slope_terrain());
    home.walls
        .push(wall("boundary", 2998.0, 500.0, 2998.0, 3500.0));
    TerrainPlacement {
        mode: TerrainPlacementMode::FollowTerrain,
        offset_cm: 0.0,
    }
    .write(&mut home.walls[0].properties);
    let graph = SceneGraph::from_home(&home);
    for mesh in graph
        .geometry
        .meshes()
        .filter(|m| m.part == SceneMeshPart::WallBottom)
    {
        assert!(!mesh.vertices.is_empty());
        for vertex in &mesh.vertices {
            let expected = -vertex.position_cm.x.clamp(0.0, 3000.0) * 0.1;
            assert!(
                (vertex.position_cm.y - expected).abs() < 0.02,
                "one face floated at the building level: {:?}, expected {expected}",
                vertex.position_cm
            );
        }
    }
}

#[test]
fn narrow_curved_sketch_triangles_do_not_make_boundary_wall_spikes() {
    use sh3d_core::terrain::{SketchBend, TerrainTarget};
    use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
    use sh3d_scene::SceneMeshPart;
    let mut home = Home::default();
    home.site = Some(Site {
        x: 246.24802,
        y: 1308.5978,
        width: 1100.0,
        depth: 2850.0,
        ..Site::default()
    });
    let mut terrain = Terrain::default();
    terrain.display.active_target = TerrainTarget::Existing;
    terrain.existing.extent = Some(rect(-303.75198, -116.40222, 796.24805, 2733.59766));
    for (x, y, z) in [
        (-69.88786, 2692.77368, 0.0),
        (-47.97768, 1721.41980, -10.0),
        (-66.23607, 1716.85522, -20.0),
        (-66.23607, 1189.18372, -87.0),
        (-37.02259, 559.26440, -87.0),
        (-29.71915, 383.98245, -97.0),
        (-0.50539, -79.78419, -97.0),
    ] {
        terrain.existing.sketch.add_point(PlanPoint::new(x, y), z);
    }
    for (index, station, elevation) in [
        (0, 0.505102, -0.5741647),
        (1, 0.48469, -6.783087),
        (3, 0.60102, -88.2902728),
    ] {
        terrain.existing.sketch.links[index].bend = Some(SketchBend { station, elevation });
    }
    terrain.existing.sketch.links.remove(2);
    home.terrain = Some(terrain);
    home.walls.push(wall(
        "boundary", -302.89502, -101.27856, -299.60303, 2719.5723,
    ));
    home.walls[0].thickness = 10.0;
    home.walls[0].height = Some(110.0);
    TerrainPlacement {
        mode: TerrainPlacementMode::FollowTerrain,
        offset_cm: 0.0,
    }
    .write(&mut home.walls[0].properties);
    let graph = SceneGraph::from_home(&home);
    let evaluation = sh3d_terrain::evaluate_cached(home.terrain.as_ref().unwrap());
    let surface = evaluation.existing.as_ref().unwrap();
    for mesh in graph
        .geometry
        .meshes()
        .filter(|m| matches!(m.part, SceneMeshPart::WallBottom | SceneMeshPart::WallTop))
    {
        let height = if mesh.part == SceneMeshPart::WallTop {
            110.0
        } else {
            0.0
        };
        for v in &mesh.vertices {
            let point = PlanPoint::new(
                v.position_cm.x.clamp(-303.75198, 796.24805) as f64,
                v.position_cm.z as f64,
            );
            let ground = surface.sample(point).unwrap() as f32;
            assert!(
                (v.position_cm.y - ground - height).abs() < 0.1,
                "boundary spike {:?} expected {} in {}",
                v.position_cm,
                ground + height,
                mesh.key
            );
        }
    }
}

#[test]
fn foundations_extend_lowest_level_walls_down_to_sloped_sketch_ground() {
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(sketch_slope_terrain());
    // A wall across the fall of the slope: its west end sits on the zero
    // reference, its east end hangs 3 m above the ground.
    home.walls
        .push(wall("w-east", 1000.0, 1000.0, 2800.0, 1000.0));

    let environment = project(&home);
    let foundations = foundation_meshes(&environment);
    assert_eq!(foundations.len(), 1, "one foundation per lowest-level wall");
    let foundation = foundations[0];
    assert_eq!(foundation.key, "site:terrain:foundation:w-east");
    assert_eq!(foundation.kind, SceneEnvironmentMeshKind::Ground);
    assert!(foundation.lighting_enabled);
    assert!(!foundation.indices.is_empty());
    let lowest = foundation
        .vertices
        .iter()
        .map(|vertex| vertex.position_or_direction.y)
        .fold(f32::INFINITY, f32::min);
    let highest = foundation
        .vertices
        .iter()
        .map(|vertex| vertex.position_or_direction.y)
        .fold(f32::NEG_INFINITY, f32::max);
    // The ground at x = 2800 is about -2.8 m; the footing reaches 30 cm below it.
    assert!(
        highest.abs() < 0.5,
        "foundation top meets the wall bottom, got {highest}"
    );
    assert!(
        (lowest - (-280.0 - 30.0)).abs() < 25.0,
        "foundation base sits just under the lowest ground, got {lowest}"
    );

    home.terrain.as_mut().unwrap().display.show_foundations = false;
    assert!(foundation_meshes(&project(&home)).is_empty());
}

#[test]
fn walls_already_in_the_ground_and_upper_level_walls_need_no_foundation() {
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.terrain = Some(sketch_slope_terrain());
    home.levels.push(level("basement", -200.0, 0));
    home.levels.push(level("ground-floor", 100.0, 1));
    // The basement wall sits where the ground is about -1.5 m, so its bottom at
    // -2 m is already below the surface.
    let mut buried = wall("w-buried", 1500.0, 500.0, 1500.0, 3500.0);
    buried.level_id = Some("basement".into());
    home.walls.push(buried);
    // Upper-level walls stand on the floor below, never on the ground.
    let mut upper = wall("w-upper", 1000.0, 1000.0, 2800.0, 1000.0);
    upper.level_id = Some("ground-floor".into());
    home.walls.push(upper);

    assert!(foundation_meshes(&project(&home)).is_empty());
}

#[test]
fn terrain_only_projection_matches_a_full_projection_through_edit_and_removal() {
    let mut home = Home::default();
    home.site = Some(slope_site());
    home.walls
        .push(wall("foundation", 1000.0, 1000.0, 2800.0, 1000.0));
    let mut incremental = project(&home);
    for height in [-300.0, -100.0, 150.0] {
        let mut terrain = sketch_slope_terrain();
        terrain.existing.sketch.points[1].elevation = height;
        home.terrain = Some(terrain);
        incremental = incremental.with_updated_terrain(&home).unwrap();
        let full = project(&home);
        let by_key = |env: &SceneEnvironment3d| {
            env.meshes
                .iter()
                .map(|m| (m.key.clone(), m.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        assert_eq!(by_key(&incremental), by_key(&full));
        assert_eq!(incremental.surroundings, full.surroundings);
    }
    home.terrain = None;
    incremental = incremental.with_updated_terrain(&home).unwrap();
    assert!(
        incremental
            .meshes
            .iter()
            .all(|m| !m.key.starts_with("site:terrain:"))
    );
    assert_eq!(incremental.surroundings, project(&home).surroundings);
}

#[test]
fn textured_terrain_edits_reuse_decoded_ground_pixels() {
    // The fast edit path must find the original texture even after the flat
    // Site ground has been replaced by terrain geometry.
    let mut home = Home::default();
    home.site = Some(slope_site());
    let mut environment = project(&home);
    let texture = sh3d_core::HomeTexture {
        catalog_id: None,
        creator: None,
        name: "Grass".into(),
        image: sh3d_core::ContentProperty("test-grass".into()),
        width: 100.0,
        height: 100.0,
        x_offset: 0.0,
        y_offset: 0.0,
        angle: 0.0,
        scale: 1.0,
        fitting_area: false,
        left_to_right_oriented: true,
    };
    home.environment.ground_texture = Some(texture);
    environment.textures.push(sh3d_scene::SceneModelTexture {
        key: "grass".into(),
        source_name: "test-grass".into(),
        source_hash: 17,
        width: 1,
        height: 1,
        rgba: vec![40, 140, 40, 255],
        has_alpha: false,
    });
    home.terrain = Some(sketch_slope_terrain());
    for height in [-100.0, -300.0, 0.0] {
        home.terrain.as_mut().unwrap().existing.sketch.points[1].elevation = height;
        environment = environment.with_updated_terrain(&home).unwrap();
        assert_eq!(terrain_ground(&environment).texture_index, Some(0));
        assert_eq!(environment.textures.len(), 1);
        assert_eq!(environment.textures[0].rgba, [40, 140, 40, 255]);
    }
}
