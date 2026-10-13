//! Actual portable OBJ/MTL -> shared scene -> raster -> authoritative typed wire.
use sh3d_core::{ContentProperty, Home, HomePieceOfFurniture};
use sh3d_render::RasterScene;
use sh3d_scene::{
    FurnitureModelOptions, FurnitureSceneState, OpticalSurfaceMode, SceneGraph,
    Sh3dArchiveModelResolver, project_furniture_models,
};
use sh3d_unreal::{
    live_ipc::{
        CompleteScenePublication, ModelGeneration, read_immutable_snapshot,
        write_immutable_snapshot,
    },
    project_live_furniture_scene, project_scene_object_protocol_snapshot,
};
use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

fn actual_necklace(mode: Option<OpticalSurfaceMode>, ior: f32) -> CompleteScenePublication {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/design-demo/models");
    let original = fs::read_to_string(root.join("necklace_chandelier.mtl")).unwrap();
    let mut mtl = String::new();
    let mut selected = false;
    for line in original.lines() {
        if line.starts_with("newmtl ") {
            selected = line == "newmtl optical_crystal";
        }
        if selected && line.starts_with("Ni ") {
            mtl.push_str(&format!("Ni {ior}\n"));
        } else {
            mtl.push_str(line);
            mtl.push('\n');
        }
        if selected
            && line.starts_with("newmtl ")
            && let Some(mode) = mode
        {
            mtl.push_str(match mode {
                OpticalSurfaceMode::Thin => "sh3d_optics thin\n",
                OpticalSurfaceMode::Solid => "sh3d_optics solid\n",
            });
        }
    }
    let temporary = tempfile::tempdir().unwrap();
    let archive_path = temporary.path().join("optical-model.zip");
    let mut archive = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    archive
        .start_file("models/necklace_chandelier.obj", options)
        .unwrap();
    archive
        .write_all(&fs::read(root.join("necklace_chandelier.obj")).unwrap())
        .unwrap();
    archive
        .start_file("models/necklace_chandelier.mtl", options)
        .unwrap();
    archive.write_all(mtl.as_bytes()).unwrap();
    let maps = mtl
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(role, _)| role.starts_with("map_") || *role == "bump")
        .map(|(_, file)| file)
        .collect::<BTreeSet<_>>();
    for file in maps {
        archive
            .start_file(format!("models/{file}"), options)
            .unwrap();
        archive
            .write_all(&fs::read(root.join(file)).unwrap())
            .unwrap();
    }
    archive.finish().unwrap();
    let mut home = Home::default();
    let mut piece = HomePieceOfFurniture::new("pendant", "pendant", 190., 190., 460.);
    piece.model = Some(ContentProperty("models/necklace_chandelier.obj".into()));
    home.furniture.push(piece);
    let models = project_furniture_models(
        &home,
        &Sh3dArchiveModelResolver::new(&archive_path),
        &FurnitureModelOptions::default(),
    );
    assert!(models.issues.is_empty(), "{:?}", models.issues);
    assert!(
        models.texture_issues.is_empty(),
        "{:?}",
        models.texture_issues
    );
    let graph = SceneGraph::from_home(&home);
    let raster = RasterScene::from_scene(&graph, &models);
    let shared = models.assets[0]
        .materials
        .iter()
        .find(|m| m.name == "optical_crystal")
        .unwrap();
    assert_eq!(shared.optical_surface.map(|o| o.mode), mode);
    assert_eq!(
        shared.thin_translucent,
        mode != Some(OpticalSurfaceMode::Solid)
    );
    let optical = raster
        .material_bindings
        .iter()
        .filter_map(|m| m.optical_surface)
        .collect::<Vec<_>>();
    assert_eq!(optical.is_empty(), mode.is_none());
    assert!(
        optical
            .iter()
            .all(|o| o.mode == mode.unwrap() && o.index_of_refraction == ior)
    );
    let state = FurnitureSceneState::project(&home, &graph, &models, None, false);
    let projected = project_live_furniture_scene(&models, &state).unwrap();
    let (header, inert) = project_scene_object_protocol_snapshot(1, [0; 7], &graph).unwrap();
    let mut complete = CompleteScenePublication::new_with_materials(
        ModelGeneration(1),
        header,
        projected.visual_assets,
        projected.scene_objects,
        projected.scene_object_groups,
        projected.interaction,
        projected.texture_assets,
        projected.material_bindings,
        projected.payloads.into_iter().chain([inert]).collect(),
    )
    .unwrap();
    complete
        .payloads
        .sort_by(|a, b| a.logical_name.cmp(&b.logical_name));
    let snapshot = write_immutable_snapshot(temporary.path(), &complete).unwrap();
    let restored = read_immutable_snapshot(temporary.path(), &snapshot).unwrap();
    assert!(
        restored == complete,
        "typed recovery differs from authored publication"
    );
    complete
}

#[test]
fn actual_authored_optics_retain_ior_and_legacy_publication_identity() {
    let legacy = actual_necklace(None, 1.5);
    assert_eq!(legacy.scene.protocol_version, 3);
    assert!(
        legacy
            .material_bindings
            .iter()
            .all(|b| b.family.optical_surface.is_none() && b.state.index_of_refraction.is_none())
    );
    let solid = actual_necklace(Some(OpticalSurfaceMode::Solid), 1.5);
    let changed = actual_necklace(Some(OpticalSurfaceMode::Solid), 1.33);
    let thin = actual_necklace(Some(OpticalSurfaceMode::Thin), 1.5);
    assert_eq!(solid.scene.protocol_version, 4);
    assert_eq!(thin.scene.protocol_version, 4);
    assert_eq!(
        solid.visual_assets, changed.visual_assets,
        "Ni is scalar state, not a parent or geometry change"
    );
    assert!(
        solid.payloads == changed.payloads,
        "Ni change must preserve all immutable payload bytes"
    );
    assert_eq!(solid.scene_objects, changed.scene_objects);
    assert_eq!(solid.texture_assets, changed.texture_assets);
    assert_ne!(
        solid.publication.publication_sha256,
        changed.publication.publication_sha256
    );
    assert_ne!(
        solid.visual_assets[0].visual_asset_id,
        thin.visual_assets[0].visual_asset_id
    );
    assert_eq!(
        solid.visual_assets[0].geometry_revision,
        legacy.visual_assets[0].geometry_revision
    );
    for (before, after) in solid
        .material_bindings
        .iter()
        .zip(&changed.material_bindings)
    {
        assert_eq!(before.material_binding_id, after.material_binding_id);
        assert_eq!(before.family, after.family);
        if before.family.optical_surface.is_some() {
            assert_eq!(before.state.index_of_refraction, Some(1.5));
            assert_eq!(after.state.index_of_refraction, Some(1.33));
            assert!(!before.family.thin_translucent);
        } else {
            assert_eq!(before, after);
        }
    }
    assert!(
        legacy == actual_necklace(None, 1.5),
        "unannotated publication must be stable"
    );
}
