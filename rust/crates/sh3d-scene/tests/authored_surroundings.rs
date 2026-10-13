use std::{io::Cursor, sync::Arc};

use glam::Vec3;
use image::{DynamicImage, ImageFormat, RgbaImage};
use sh3d_core::terrain::{ElevationRegion, GradeSurface, PlanPoint, Terrain};
use sh3d_core::{
    ContentProperty, Home, HomePieceOfFurniture, SURROUNDINGS_MODEL_INSTANCES_PROPERTY, Site,
    SurroundingsModelInstance,
};
use sh3d_import::ResourceMap;
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, FurnitureSceneState, ModelContentResolver,
    ResolvedModelContent, SceneGraph, SceneNodeKind, project_environment_3d,
    project_furniture_models, project_furniture_models_reusing,
};

struct Resolver;
impl ModelContentResolver for Resolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        assert_eq!(locator, "authored-model");
        let mut resources = ResourceMap::default();
        resources
            .insert(
                "stone.mtl",
                b"newmtl stone\nKd .7 .6 .5\nmap_Kd stone.png\n".to_vec(),
            )
            .unwrap();
        let mut image = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([190, 170, 145, 255]),
        ))
        .write_to(&mut image, ImageFormat::Png)
        .unwrap();
        resources.insert("stone.png", image.into_inner()).unwrap();
        Ok(ResolvedModelContent::new("stone.obj", b"mtllib stone.mtl\nv -1 0 -1\nv 1 0 -1\nv 1 2 1\nvt 0 0\nvt 1 0\nvt 1 1\nvn 0 0 1\nusemtl stone\nf 1/1/1 2/2/1 3/3/1\n".to_vec(), resources, 150))
    }
}

fn surroundings(id: &str) -> SurroundingsModelInstance {
    SurroundingsModelInstance {
        id: id.into(),
        model: ContentProperty("authored-model".into()),
        position_cm: [2000.0, 3000.0, -50.0],
        dimensions_cm: [100.0, 200.0, 60.0],
        yaw_radians: 0.25,
    }
}

fn home() -> Home {
    let mut home = Home::default();
    home.site = Some(Site {
        width: 1000.0,
        depth: 1000.0,
        ..Site::default()
    });
    for (id, x) in [("inside", 0.0), ("ordinary-off-site", 3000.0)] {
        let mut piece = HomePieceOfFurniture::new(id, id, 100.0, 100.0, 100.0);
        piece.x = x;
        piece.model = Some(ContentProperty("authored-model".into()));
        home.furniture.push(piece);
    }
    home.environment
        .set_surroundings_model_instances(&[surroundings("shore")])
        .unwrap();
    home
}

#[test]
fn authored_models_resolve_after_ordinary_site_filter_without_mutating_the_home() {
    let home = home();
    let before = home.clone();
    assert!(home.off_site_ids().contains(&"ordinary-off-site".into()));
    let graph = SceneGraph::from_home(&home);
    assert!(graph.node_by_key("furniture:ordinary-off-site").is_none());
    let authored = graph
        .node_by_key("furniture:surroundings-model:shore")
        .unwrap();
    assert_eq!(
        authored.transform.translation_cm,
        Vec3::new(2000.0, -20.0, 3000.0)
    );
    assert_eq!(authored.transform.scale, Vec3::new(100.0, 60.0, 200.0));
    assert_eq!(authored.transform.yaw_y_radians, -0.25);
    let SceneNodeKind::Furniture(furniture) = &authored.kind else {
        panic!()
    };
    assert_eq!(furniture.level_id, None);
    assert!(!furniture.model_mirrored && !furniture.back_face_shown);
    let ids: Vec<_> = graph
        .root
        .children
        .iter()
        .filter_map(|n| n.source_id.as_ref().map(|id| id.as_str()))
        .collect();
    assert!(
        ids.iter().position(|id| *id == "inside").unwrap()
            < ids
                .iter()
                .position(|id| *id == "surroundings-model:shore")
                .unwrap()
    );
    let models = project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default());
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert_eq!(
        models
            .instances
            .iter()
            .map(|m| m.source_id.as_str())
            .collect::<Vec<_>>(),
        ["inside", "surroundings-model:shore"]
    );
    assert_eq!(models.assets.len(), 1);
    assert_eq!(models.textures.len(), 1);
    let instance = &models.instances[1];
    assert_eq!(instance.world_bounds.minimum.y, -50.0);
    assert_eq!(instance.world_bounds.maximum.y, 10.0);
    let state = FurnitureSceneState::project(&home, &graph, &models, None, false);
    assert_eq!(
        state
            .object(&"surroundings-model:shore".into())
            .unwrap()
            .model_instance_index,
        Some(1)
    );
    assert_eq!(home, before);
}

#[test]
fn graph_and_cached_model_state_update_authored_placements_without_duplicate_retention() {
    let mut home = home();
    let graph = SceneGraph::from_home(&home);
    let models = project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default());
    let mut next = surroundings("shore");
    next.position_cm[0] += 500.0;
    next.position_cm[2] = -100.0;
    home.environment
        .set_surroundings_model_instances(&[next])
        .unwrap();
    let graph = graph
        .with_furniture_state(&home)
        .with_furniture_state(&home);
    assert_eq!(
        graph
            .nodes_depth_first()
            .iter()
            .filter(|n| n
                .source_id
                .as_ref()
                .is_some_and(|id| id.as_str() == "surroundings-model:shore"))
            .count(),
        1
    );
    let cached = models.with_cached_state(&home);
    assert!(Arc::ptr_eq(&cached.assets, &models.assets));
    assert_eq!(cached.instances[1].world_bounds.minimum.y, -100.0);
    assert!((cached.instances[1].world_bounds.center().x - models.instances[1].world_bounds.center().x - 500.0).abs() < 0.001);
    assert_ne!(models.semantic_hash64(), cached.semantic_hash64());
    let reused = project_furniture_models_reusing(
        &home,
        &Resolver,
        &FurnitureModelOptions::default(),
        Some(&cached),
    );
    assert_eq!(reused.instances.len(), 2);
    assert_eq!(
        reused.instances[1].model_to_world,
        cached.instances[1].model_to_world
    );
    home.environment
        .set_surroundings_model_instances(&[])
        .unwrap();
    assert!(
        graph
            .with_furniture_state(&home)
            .node_by_key("furniture:surroundings-model:shore")
            .is_none()
    );
    assert_eq!(cached.with_cached_state(&home).instances.len(), 1);
}

#[test]
fn only_actual_presented_terrain_hides_authored_surroundings() {
    let mut home = home();
    let mut terrain = Terrain::default();
    terrain.display.hide_surroundings = true;
    home.terrain = Some(terrain);
    let present = |home: &Home| {
        SceneGraph::from_home(home)
            .node_by_key("furniture:surroundings-model:shore")
            .is_some()
    };
    assert!(present(&home)); // Empty terrain has no selected surface.
    home.terrain
        .as_mut()
        .unwrap()
        .existing
        .regions
        .push(ElevationRegion {
            id: "surface".into(),
            boundary: vec![
                PlanPoint::new(-500.0, -500.0),
                PlanPoint::new(500.0, -500.0),
                PlanPoint::new(500.0, 500.0),
                PlanPoint::new(-500.0, 500.0),
            ],
            surface: GradeSurface::Flat { elevation: 0.0 },
            enabled: true,
        });
    assert!(!present(&home));
    assert_eq!(
        project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default())
            .instances
            .len(),
        1
    );
    home.terrain.as_mut().unwrap().display.visible_3d = false;
    assert!(present(&home));
    home.terrain.as_mut().unwrap().display.visible_3d = true;
    home.site = None;
    assert!(present(&home)); // Terrain is suspended without a Site.
}

#[test]
fn invalid_authored_metadata_is_reported_by_importer_and_environment() {
    let mut home = home();
    home.environment.properties.insert(
        SURROUNDINGS_MODEL_INSTANCES_PROPERTY.into(),
        "broken JSON".into(),
    );
    let graph = SceneGraph::from_home(&home);
    assert!(
        graph
            .node_by_key("furniture:surroundings-model:shore")
            .is_none()
    );
    let models = project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default());
    assert_eq!(models.instances.len(), 1);
    assert!(
        models
            .issues
            .iter()
            .any(|issue| issue.source_id == "surroundings-models")
    );
    let environment =
        project_environment_3d(&home, &graph, &Resolver, &Environment3dOptions::default());
    assert!(
        environment
            .issues
            .iter()
            .any(|issue| issue.key == "surroundings:models")
    );
}

#[test]
fn clearing_metadata_preserves_legacy_scene_and_model_hashes() {
    let mut home = home();
    home.environment
        .set_surroundings_model_instances(&[])
        .unwrap();
    let plain = home.clone();
    let graph_hash = SceneGraph::from_home(&home).semantic_hash64();
    let model_hash = project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default())
        .semantic_hash64();
    home.environment
        .set_surroundings_model_instances(&[surroundings("temporary")])
        .unwrap();
    home.environment
        .set_surroundings_model_instances(&[])
        .unwrap();
    assert_eq!(home, plain);
    assert_eq!(SceneGraph::from_home(&home).semantic_hash64(), graph_hash);
    assert_eq!(
        project_furniture_models(&home, &Resolver, &FurnitureModelOptions::default())
            .semantic_hash64(),
        model_hash
    );
}
