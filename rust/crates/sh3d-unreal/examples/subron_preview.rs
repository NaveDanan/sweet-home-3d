//! Export an eye-level Surroundings fixture for the packaged viewer replay tool.
//! cargo run -p sh3d-unreal --example subron_preview -- target/subron-preview
use sh3d_core::Home;
use sh3d_render::RasterScene;
use sh3d_scene::{
    Environment3dOptions, ModelContentResolver, ResolvedModelContent, SceneFurnitureModels,
    SceneGraph, project_environment_3d,
};
use sh3d_unreal::live_ipc::{
    CameraSequence, CameraStateUpdate, CameraSunState, CompleteScenePublication, ImmutablePayload,
    LiveCameraKind, ModelGeneration, PayloadKind, write_immutable_snapshot,
};
use sh3d_unreal::{read_scene_snapshot, write_scene_snapshot};
use std::{fs, path::PathBuf};

struct NoExternalAssets;
impl ModelContentResolver for NoExternalAssets {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        Err(format!("Unexpected external asset: {locator}"))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .unwrap_or("target/subron-preview".into()),
    );
    fs::create_dir_all(&output)?;
    let started = std::time::Instant::now();
    let mut home = Home::default();
    home.environment.properties.insert(
        sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
        "subron".into(),
    );
    home.environment.ground_color = 0x657443;
    let graph = SceneGraph::from_home(&home);
    let environment = project_environment_3d(
        &home,
        &graph,
        &NoExternalAssets,
        &Environment3dOptions::default(),
    );
    assert!(environment.issues.is_empty());
    let projection_ms = started.elapsed().as_secs_f64() * 1000.0;
    let scene = RasterScene::from_scene_with_environment(
        &graph,
        &SceneFurnitureModels::default(),
        &environment,
    );
    let snapshot_path = write_scene_snapshot(&output, 1, [0; 7], &scene, &graph)?;
    let export_ms = started.elapsed().as_secs_f64() * 1000.0;
    let snapshot = read_scene_snapshot(&snapshot_path)?;
    assert_eq!(snapshot.environment.surroundings_preset, "subron");
    let colors = snapshot
        .groups
        .iter()
        .flat_map(|g| &g.sections)
        .map(|s| s.material.base_color_linear.map(f32::to_bits))
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        colors.len() >= 20,
        "Surroundings materials collapsed during export"
    );
    let materials: Vec<_> = snapshot
        .groups
        .iter()
        .flat_map(|g| &g.sections)
        .map(|s| &s.material)
        .collect();
    assert!(
        materials.iter().any(|m| m.normal_texture_file.is_some()),
        "normal maps lost during projection"
    );
    assert!(
        materials.iter().any(|m| m.roughness < 0.3),
        "glass and painted metal lost their roughness"
    );
    assert!(
        materials
            .iter()
            .any(|m| m.two_sided && m.alpha_mode == sh3d_unreal::UnrealAlphaMode::Masked),
        "foliage must export as two-sided masked geometry"
    );
    let payload = ImmutablePayload {
        logical_name: snapshot.geometry_file.clone(),
        kind: PayloadKind::GeometryBin,
        format_version: 1,
        bytes: fs::read(output.join(&snapshot.geometry_file))?.into(),
    };
    let mut payloads = vec![payload];
    for entry in fs::read_dir(output.join("textures"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|s| s == "png") {
            payloads.push(ImmutablePayload {
                logical_name: format!("textures/{}", path.file_name().unwrap().to_string_lossy()),
                kind: PayloadKind::TexturePng,
                format_version: 1,
                bytes: fs::read(path)?.into(),
            });
        }
    }
    let publication = CompleteScenePublication::new(ModelGeneration(1), snapshot, payloads)?;
    let reference = write_immutable_snapshot(&output, &publication)?;
    let forward = glam::Vec3::new(-13.0, -28.0, 1.8).normalize().to_array();
    let camera = CameraStateUpdate {
        camera_sequence: CameraSequence(1),
        camera_kind: LiveCameraKind::Observer,
        position_cm: [400.0, -1600.0, 170.0],
        forward,
        up: [0.0, 0.0, 1.0],
        horizontal_field_of_view_degrees: 67.0,
        projection_offset: [0.0; 2],
        time_epoch_millis: 1_784_980_800_000,
        sun: Some(CameraSunState {
            direction: [0.4, -0.3, 0.8660254],
            color_linear: [1.0, 0.95, 0.85],
            daylight: true,
        }),
    };
    fs::write(
        output.join("camera.json"),
        serde_json::to_vec_pretty(&camera)?,
    )?;
    println!("{}", output.join(reference.manifest_name).display());
    println!("{} triangles", scene.triangles.len());
    fs::write(
        output.join("authoring-metrics.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "cold_projection_ms": projection_ms, "projection_and_file_export_ms": export_ms,
            "triangles": scene.triangles.len(), "textures": scene.textures.len(),
        }))?,
    )?;
    Ok(())
}
