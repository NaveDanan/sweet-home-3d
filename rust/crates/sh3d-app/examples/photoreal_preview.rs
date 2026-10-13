//! Publish an existing Home Model through the production scene bridge for visual review.
//! Source archives are read only. Each output directory contains reproducible cameras,
//! floor plans, the immutable scene publication and a report of missing assets.
use glam::Vec2;
use sh3d_core::{Camera, CameraKind};
use sh3d_render::{ModelRect, PlanDisplayList, PlanDisplayOptions, PlanViewport, RasterScene};
use sh3d_scene::{
    Environment3dOptions, FurnitureSceneState, SceneCamera, SceneGraph,
    Sh3dArchiveModelResolver, project_environment_3d, project_furniture_models,
    project_surface_textures,
};
use sh3d_unreal::live_ipc::{
    CameraSequence, CameraStateUpdate, CameraSunState, CompleteScenePublication,
    LiveCameraKind, ModelGeneration, write_immutable_snapshot,
};
use std::{collections::BTreeMap, fs, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let omit_legacy_fill = args.get(2).is_some_and(|value| value == "--omit-legacy-fill");
    if args.len() < 2 || args.len() > 3 || (args.len() == 3 && !omit_legacy_fill) {
        return Err("usage: photoreal_preview <home.sh3d> <fresh output directory> [--omit-legacy-fill]".into());
    }
    let source = PathBuf::from(&args[0]).canonicalize()?;
    let output = PathBuf::from(&args[1]);
    fs::create_dir(&output)?;
    let output = PathBuf::from(output.canonicalize()?.to_string_lossy().trim_start_matches(r"\\?\"));
    let source_bytes = fs::read(&source)?;
    let source_hash = sh3d_unreal::live_ipc::Sha256Digest::of(&source_bytes);
    let read = sh3d_io::read_home(std::io::Cursor::new(&source_bytes))?;
    let home = read.home;
    let started = Instant::now();
    let mut graph = SceneGraph::from_home(&home);
    if omit_legacy_fill {
        graph.root.children.retain(|node| !node.key.starts_with("scene-light:directional:"));
    }
    let resolver = Sh3dArchiveModelResolver::new(&source);
    let furniture = project_furniture_models(&home, &resolver, &Default::default());
    let surfaces = project_surface_textures(&home, &graph, &resolver, &Default::default());
    let environment = project_environment_3d(&home, &graph, &resolver, &Environment3dOptions::default());
    let raster = RasterScene::from_scene_with_surface_textures_and_environment(
        &graph, &furniture, &surfaces, &environment,
    );
    let projection_ms = started.elapsed().as_secs_f64() * 1000.0;
    let architecture = sh3d_unreal::project_live_architecture(&graph, &raster)?;
    let furniture_state = FurnitureSceneState::project(&home, &graph, &furniture, None, false);
    let furnishing = sh3d_unreal::project_live_furniture_scene(&furniture, &furniture_state)?;
    let (snapshot, compatibility) = sh3d_unreal::project_scene_object_protocol_snapshot(1, [0; 7], &graph)?;
    let mut assets = architecture.visual_assets;
    assets.extend(furnishing.visual_assets);
    let mut objects = architecture.scene_objects;
    objects.extend(furnishing.scene_objects);
    let mut textures = architecture.texture_assets;
    textures.extend(furnishing.texture_assets);
    textures.sort_by_key(|t| t.texture_asset_id);
    textures.dedup_by_key(|t| t.texture_asset_id);
    let mut bindings = architecture.material_bindings;
    bindings.extend(furnishing.material_bindings);
    let mut payloads = architecture.payloads;
    payloads.extend(furnishing.payloads);
    payloads.push(compatibility);
    let payloads = payloads.into_iter().map(|p| (p.logical_name.clone(), p))
        .collect::<BTreeMap<_, _>>().into_values().collect();
    let publication = CompleteScenePublication::new_with_materials(
        ModelGeneration(1), snapshot, assets, objects, furnishing.scene_object_groups,
        furnishing.interaction, textures, bindings, payloads,
    )?;
    let reference = write_immutable_snapshot(&output, &publication)?;
    let mut cameras = Vec::new();
    cameras.push(("overview".to_owned(), home.top_camera.clone()));
    cameras.push(("observer".to_owned(), home.observer_camera.clone()));
    for (index, camera) in home.stored_cameras.iter().enumerate() {
        cameras.push((format!("stored-{index:02}"), camera.clone()));
    }
    for (index, room) in home.rooms.iter().enumerate() {
        if room.points.len() < 3 || !room.floor_visible { continue; }
        let min = room.points.iter().fold(Vec2::splat(f32::INFINITY), |a, p| a.min(*p));
        let max = room.points.iter().fold(Vec2::splat(f32::NEG_INFINITY), |a, p| a.max(*p));
        let point = min.lerp(max, 0.5);
        let mut camera = Camera::observer();
        camera.x = point.x;
        camera.y = max.y - (max.y - min.y).min(120.0) * 0.5;
        camera.z = home.levels.iter().find(|l| Some(&l.id) == room.level_id.as_ref())
            .map_or(0.0, |l| l.elevation) + 160.0;
        camera.yaw = std::f32::consts::PI;
        camera.pitch = 0.0;
        camera.field_of_view = 72.0_f32.to_radians();
        camera.time = home.observer_camera.time;
        camera.name = room.name.clone();
        cameras.push((format!("room-{index:02}"), camera));
    }
    let mut camera_files = Vec::new();
    for (name, camera) in &cameras {
        let mut view = home.clone();
        view.active_camera = camera.kind;
        if camera.kind == CameraKind::Top { view.top_camera = camera.clone(); }
        else { view.observer_camera = camera.clone(); }
        let scene_camera = SceneCamera::from_home(&view);
        let sun = sh3d_photo::PhotoSunSky::from_home_camera(&view, camera).ok();
        let published = sh3d_unreal::camera_snapshot(1, &scene_camera, sun.as_ref());
        let state = CameraStateUpdate {
            camera_sequence: CameraSequence(1),
            camera_kind: if camera.kind == CameraKind::Top { LiveCameraKind::Top } else { LiveCameraKind::Observer },
            position_cm: published.position_cm, forward: published.forward, up: published.up,
            horizontal_field_of_view_degrees: published.horizontal_field_of_view_degrees,
            projection_offset: published.projection_offset,
            time_epoch_millis: published.time_epoch_millis,
            sun: match (published.sun_direction,published.sun_color_linear,published.daylight) {
                (Some(direction),Some(color_linear),Some(daylight)) => Some(CameraSunState { direction,color_linear,daylight }),
                _ => None,
            },
        };
        let path = output.join(format!("camera-{name}.json"));
        fs::write(&path, serde_json::to_vec_pretty(&state)?)?;
        camera_files.push(serde_json::json!({"name":name,"label":camera.name,"path":path,"position_plan_cm":[camera.x,camera.y,camera.z]}));
    }
    let bounds = home.walls.iter().flat_map(|w| [Vec2::new(w.x_start,w.y_start),Vec2::new(w.x_end,w.y_end)])
        .chain(home.rooms.iter().flat_map(|r| r.points.iter().copied()))
        .fold(None::<ModelRect>, |bounds, p| Some(match bounds { None => ModelRect::new(p,p), Some(b) => ModelRect::new(b.min.min(p),b.max.max(p)) }));
    if let Some(bounds) = bounds {
        let mut levels = vec![None];
        if !home.levels.is_empty() { levels = home.levels.iter().map(|l| Some(l.id.clone())).collect(); }
        for (index, level) in levels.iter().enumerate() {
            let mut plan_home = home.clone();
            plan_home.selected_level_id = level.clone();
            let options = PlanDisplayOptions { grid_visible:false, ..Default::default() };
            let plan = PlanDisplayList::from_home(&plan_home, PlanViewport::new(bounds, 1.0), &options);
            let svg = sh3d_export::export_plan_svg(&plan,bounds,&sh3d_export::SvgOptions { title:format!("Home Model floor plan {index}"),..Default::default() })?;
            fs::write(output.join(format!("plan-{index:02}.svg")),svg)?;
        }
    }
    let report = serde_json::json!({
        "source_home":source,"source_sha256":source_hash,"native_scene":output.join(reference.manifest_name),
        "projection_ms":projection_ms,"publication_ms":started.elapsed().as_secs_f64()*1000.0,
        "triangles":raster.triangles.len(),"textures":raster.textures.len(),
        "furniture_instances":furniture.instances.len(),"model_issues":format!("{:?}",furniture.issues),
        "diagnostic_omit_legacy_directional_fill":omit_legacy_fill,
        "surface_issues":format!("{:?}",surfaces.issues),"environment_issues":format!("{:?}",environment.issues),
        "cameras":camera_files,
    });
    fs::write(output.join("report.json"),serde_json::to_vec_pretty(&report)?)?;
    if fs::read(&source)? != source_bytes { return Err("source archive changed during export".into()); }
    println!("Published {} triangles, {} furniture instances and {} cameras to {}", raster.triangles.len(), furniture.instances.len(), cameras.len(), output.display());
    Ok(())
}
