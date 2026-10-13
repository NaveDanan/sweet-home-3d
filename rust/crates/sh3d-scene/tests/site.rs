use sh3d_core::{FurnitureKind, Home, HomePieceOfFurniture, ObjectId, Site};
use sh3d_scene::SceneGraph;
fn piece(id: &str, x: f32) -> HomePieceOfFurniture {
    let mut p = HomePieceOfFurniture::new(id, id, 100.0, 100.0, 100.0);
    p.id = ObjectId::from(id);
    p.x = x;
    p
}
#[test]
fn site_excludes_objects_before_projection_and_keeps_groups_atomic() {
    let mut home = Home::default();
    home.site = Some(Site {
        width: 1000.0,
        depth: 1000.0,
        ..Site::default()
    });
    let mut group = piece("group", 0.0);
    group.kind = FurnitureKind::Group;
    group.children = vec![piece("inside-child", 0.0), piece("outside-child", 3000.0)];
    home.furniture = vec![
        piece("inside", 0.0),
        piece("straddle", 520.0),
        piece("outside", 2000.0),
        group,
    ];
    let graph = SceneGraph::from_home(&home);
    let ids: Vec<_> = graph
        .nodes_depth_first()
        .iter()
        .filter_map(|n| n.source_id.as_ref().map(|id| id.as_str()))
        .collect();
    for id in ["inside", "straddle", "inside-child", "outside-child"] {
        assert!(ids.contains(&id));
    }
    assert!(!ids.contains(&"outside"));
    let hash = graph.semantic_hash64();
    home.furniture[2].x += 10.0;
    assert_eq!(SceneGraph::from_home(&home).semantic_hash64(), hash);
    assert_eq!(home.furniture.len(), 4);
}

#[test]
fn site_rotated_surroundings_stay_outside_and_cached() {
    let mut home = Home::default();
    home.site = Some(Site {
        x: 1100.0,
        y: 750.0,
        width: 2500.0,
        depth: 3700.0,
        angle: 0.7,
        ..Site::default()
    });
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
        "subron".into(),
    );
    let meshes = sh3d_scene::project_surroundings(&home);
    let site = home.site.as_ref().unwrap();
    for mesh in meshes.iter() {
        for triangle in mesh.vertices.chunks_exact(3) {
            let center = (triangle[0].position_or_direction
                + triangle[1].position_or_direction
                + triangle[2].position_or_direction)
                / 3.0;
            let local = site.local_point(glam::Vec2::new(center.x, center.z)).abs();
            assert!(local.x >= site.width * 0.5 - 0.1 || local.y >= site.depth * 0.5 - 0.1);
        }
    }
    home.top_camera.x += 100.0;
    assert!(std::sync::Arc::ptr_eq(
        &meshes,
        &sh3d_scene::project_surroundings(&home)
    ));
}

struct NoAssets;
#[test]
fn fitted_surroundings_keep_home_ground_without_an_explicit_site() {
    let mut home = Home::default();
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
        "subron".into(),
    );
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_AREA_PROPERTY.into(),
        "100,200,4000,5000".into(),
    );
    let graph = SceneGraph::from_home(&home);
    let environment =
        sh3d_scene::project_environment_3d(&home, &graph, &NoAssets, &Default::default());
    let ground: Vec<_> = environment
        .meshes
        .iter()
        .filter(|m| m.key.starts_with("site:"))
        .collect();
    assert!(
        ground.iter().any(|m| !m.indices.is_empty()),
        "the live architecture must include the reserved ground"
    );
    for mesh in ground {
        for v in &mesh.vertices {
            assert!((v.position_or_direction.x - 100.0).abs() <= 2000.1);
            assert!((v.position_or_direction.z - 200.0).abs() <= 2500.1);
        }
    }
    assert!(
        home.site.is_none(),
        "projection must not add a Site to the Home Model"
    );
}
#[test]
fn subron_road_follows_site_frontage_at_different_sizes_and_rotations() {
    for (depth, angle) in [(1800.0, 0.0), (3700.0, 0.7), (5500.0, 3.14)] {
        let mut home = Home::default();
        let site = Site {
            x: 1100.0,
            y: 750.0,
            width: 2500.0,
            depth,
            angle,
            ..Site::default()
        };
        home.site = Some(site.clone());
        home.environment.properties.insert(
            sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
            "subron".into(),
        );
        let meshes = sh3d_scene::project_surroundings(&home);
        for x in [-500.0, 0.0, 500.0] {
            // Sample the road, 2.5 m beyond the boundary: 1.5 m sidewalk
            // followed by 1 m of the unchanged seven-metre carriageway.
            let sample = glam::Vec2::new(x, -depth * 0.5 - 250.0);
            assert!(
                meshes
                    .iter()
                    .filter(|m| m.key == "surroundings:subron:Weathered asphalt")
                    .any(|m| {
                        m.vertices.chunks_exact(3).any(|tri| {
                            let p: Vec<_> = tri
                                .iter()
                                .map(|v| {
                                    site.local_point(glam::Vec2::new(
                                        v.position_or_direction.x,
                                        v.position_or_direction.z,
                                    ))
                                })
                                .collect();
                            let cross = |a: glam::Vec2, b: glam::Vec2| a.x * b.y - a.y * b.x;
                            let area = cross(p[1] - p[0], p[2] - p[0]);
                            if area.abs() < 0.01 {
                                return false;
                            }
                            let u = cross(p[1] - sample, p[2] - sample) / area;
                            let v = cross(p[2] - sample, p[0] - sample) / area;
                            let w = 1.0 - u - v;
                            u >= -0.001 && v >= -0.001 && w >= -0.001
                        })
                    }),
                "missing road beside Site at depth {depth}, angle {angle}, x {x}"
            );
        }
    }
}

impl sh3d_scene::ModelContentResolver for NoAssets {
    fn resolve_model(&self, _: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
        panic!("Off-Site asset was loaded");
    }
}
#[test]
fn site_off_site_furniture_never_loads_a_visual_asset() {
    let mut home = Home::default();
    home.site = Some(Site::default());
    let mut furniture = piece("outside-model", 10000.0);
    furniture.model = Some(sh3d_core::ContentProperty("unreachable.obj".into()));
    home.furniture.push(furniture);
    let models = sh3d_scene::project_furniture_models(&home, &NoAssets, &Default::default());
    assert!(models.instances.is_empty());
    assert!(models.assets.is_empty());
}
#[test]
fn site_ground_is_bounded_and_respects_rotation() {
    let mut home = Home::default();
    home.site = Some(Site {
        x: 123.0,
        y: 456.0,
        width: 1500.0,
        depth: 2400.0,
        angle: 0.6,
        ..Site::default()
    });
    let graph = SceneGraph::from_home(&home);
    let environment =
        sh3d_scene::project_environment_3d(&home, &graph, &NoAssets, &Default::default());
    let ground: Vec<_> = environment
        .meshes
        .iter()
        .filter(|m| m.key.starts_with("site:"))
        .collect();
    assert!(!ground.is_empty());
    assert!(ground.iter().any(|m| !m.vertices.is_empty()));
    for mesh in ground {
        for v in &mesh.vertices {
            assert!(home.site.as_ref().unwrap().contains(glam::Vec2::new(
                v.position_or_direction.x,
                v.position_or_direction.z
            )));
        }
    }
}
