//! Build a portable, furnished verification room using real cached Poly Haven maps.
use sh3d_app::materials::{self, MaterialLibrary};
use sh3d_core::{
    ContentProperty,
    finishes::{self, Surface, SurfaceTarget},
};
use sh3d_scene::{
    SceneCamera, SceneGraph, Sh3dArchiveModelResolver, project_furniture_models,
    project_surface_textures,
};
use std::{collections::BTreeMap, path::PathBuf, time::Instant};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../.scratch/materials-finishes/verification/room"));
    std::fs::create_dir_all(&output)?;
    let output = output
        .canonicalize()?
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let output = PathBuf::from(output);
    let library = MaterialLibrary::new(materials::cache_dir().join("verification"));
    let brick = library
        .ready
        .get("brick_wall_001:1k")
        .ok_or("Run the ignored live_polyhaven test first")?;
    let wood = library
        .ready
        .get("wood_floor:1k")
        .ok_or("Run the ignored live_polyhaven test first")?;
    let mut home = sh3d_viewport_fixture::representative_home();
    home.name = Some("Materials & Finishes verification room".into());
    home.observer_camera.x = 300.0;
    home.observer_camera.y = 390.0;
    home.observer_camera.z = 180.0;
    home.observer_camera.yaw = std::f32::consts::PI;
    home.observer_camera.pitch = 0.30;
    home.observer_camera.field_of_view = 1.45;
    for room in &mut home.rooms {
        room.ceiling_visible = false;
    }
    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources",
    );
    let models = output.join("models");
    std::fs::create_dir_all(&models)?;
    for p in &mut home.furniture {
        let filename = match p.id.as_str() {
            "sofa" => "sofa.obj",
            "coffee-table" => "coffeeTable.obj",
            "dining-table" => "roundTable.obj",
            "bed" => "bed140x190.obj",
            "hall-door" => "door.obj",
            "ceiling-lamp" => "pendantLamp.obj",
            "glass-console" => "bookcase.obj",
            _ => "chair.obj",
        };
        let model = models.join(filename);
        std::fs::copy(resources.join(filename), &model)?;
        p.model = Some(ContentProperty(model.to_string_lossy().into_owned()));
    }
    let mut bf = brick.record.finish("1k");
    bf.size_cm = [180.0; 2];
    let mut wf = wood.record.finish("1k");
    wf.size_cm = [200.0; 2];
    wf.rotation_degrees = 90.0;
    finishes::apply(
        &mut home,
        &[
            SurfaceTarget {
                id: "wall-north".into(),
                surface: Surface::WallLeft,
            },
            SurfaceTarget {
                id: "wall-north".into(),
                surface: Surface::WallRight,
            },
        ],
        &bf,
        &brick.content_maps(),
    )?;
    finishes::apply(
        &mut home,
        &[
            SurfaceTarget {
                id: "room-west".into(),
                surface: Surface::Floor,
            },
            SurfaceTarget {
                id: "coffee-table".into(),
                surface: Surface::Furniture,
            },
        ],
        &wf,
        &wood.content_maps(),
    )?;
    let mut sources = BTreeMap::new();
    for m in [brick, wood] {
        for p in m.maps.values() {
            sources.insert(p.clone(), sh3d_content::ContentRef::file(p));
        }
    }
    for p in &home.furniture {
        let model = p.model.as_ref().unwrap();
        sources.insert(model.0.clone(), sh3d_content::ContentRef::file(&model.0));
    }
    let home_path = output.join("materials-room.sh3d");
    sh3d_io::save_sh3d(
        &home_path,
        &home,
        &sh3d_io::Sh3dWriteOptions {
            content: sh3d_io::Sh3dContentMode::IncludeAllContent(sources),
            ..Default::default()
        },
    )?;
    let reopened = sh3d_io::read_home(std::fs::File::open(&home_path)?)?.home;
    let resolver = Sh3dArchiveModelResolver::new(&home_path);
    let start = Instant::now();
    let graph = SceneGraph::from_home(&reopened);
    let furniture = project_furniture_models(&reopened, &resolver, &Default::default());
    let surfaces = project_surface_textures(&reopened, &graph, &resolver, &Default::default());
    let raster =
        sh3d_render::RasterScene::from_scene_with_surface_textures(&graph, &furniture, &surfaces);
    let projection_ms = start.elapsed().as_secs_f64() * 1000.0;
    let warm_start = Instant::now();
    let _warm_furniture = project_furniture_models(&reopened, &resolver, &Default::default());
    let _warm_surfaces =
        project_surface_textures(&reopened, &graph, &resolver, &Default::default());
    let warm_projection_ms = warm_start.elapsed().as_secs_f64() * 1000.0;
    assert!(surfaces.issues.is_empty(), "{:?}", surfaces.issues);
    assert!(!furniture.instances.is_empty());
    let architecture = sh3d_unreal::project_live_architecture(&graph, &raster)?;
    assert!(
        architecture
            .material_bindings
            .iter()
            .any(|b| b.state.technical_texture_asset_ids.contains_key("normal"))
    );
    sh3d_unreal::write_scene_snapshot(&output, 1, [0; 7], &raster, &graph)?;
    sh3d_unreal::write_camera_snapshot(&output, 1, &SceneCamera::from_home(&reopened), None)?;
    // Exercise the same immutable publication and native bridge used by the app.
    let furniture_state =
        sh3d_scene::FurnitureSceneState::project(&reopened, &graph, &furniture, None, false);
    let furniture_projection =
        sh3d_unreal::project_live_furniture_scene(&furniture, &furniture_state)?;
    let (snapshot, compatibility) =
        sh3d_unreal::project_scene_object_protocol_snapshot(1, [0; 7], &graph)?;
    let mut assets = architecture.visual_assets;
    assets.extend(furniture_projection.visual_assets);
    let mut objects = architecture.scene_objects;
    objects.extend(furniture_projection.scene_objects);
    let mut textures = architecture.texture_assets;
    textures.extend(furniture_projection.texture_assets);
    textures.sort_by_key(|t| t.texture_asset_id);
    textures.dedup_by_key(|t| t.texture_asset_id);
    let mut bindings = architecture.material_bindings;
    bindings.extend(furniture_projection.material_bindings);
    let mut payloads = architecture.payloads;
    payloads.extend(furniture_projection.payloads);
    payloads.push(compatibility);
    let payloads = payloads
        .into_iter()
        .map(|p| (p.logical_name.clone(), p))
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect();
    let publication = sh3d_unreal::live_ipc::CompleteScenePublication::new_with_materials(
        sh3d_unreal::live_ipc::ModelGeneration(1),
        snapshot,
        assets,
        objects,
        furniture_projection.scene_object_groups,
        furniture_projection.interaction,
        textures,
        bindings,
        payloads,
    )?;
    let reference = sh3d_unreal::live_ipc::write_immutable_snapshot(&output, &publication)?;
    let camera = sh3d_unreal::camera_snapshot(1, &SceneCamera::from_home(&reopened), None);
    let live_camera = sh3d_unreal::live_ipc::CameraStateUpdate {
        camera_sequence: sh3d_unreal::live_ipc::CameraSequence(1),
        camera_kind: sh3d_unreal::live_ipc::LiveCameraKind::Observer,
        position_cm: camera.position_cm,
        forward: camera.forward,
        up: camera.up,
        horizontal_field_of_view_degrees: camera.horizontal_field_of_view_degrees,
        projection_offset: camera.projection_offset,
        time_epoch_millis: camera.time_epoch_millis,
        sun: None,
    };
    std::fs::write(
        output.join("camera-state.json"),
        serde_json::to_vec_pretty(&live_camera)?,
    )?;
    let started = Instant::now();
    for i in 0..1000 {
        wf.rotation_degrees = i as f32;
        finishes::apply(
            &mut home,
            &[SurfaceTarget {
                id: "room-west".into(),
                surface: Surface::Floor,
            }],
            &wf,
            &wood.content_maps(),
        )?;
    }
    let edit_ms = started.elapsed().as_secs_f64();
    let report = serde_json::json!({"real_materials":[brick.record.name,wood.record.name],"source":"Poly Haven","license":"CC0-1.0","texture_quality":"1k","furniture_instances":furniture.instances.len(),"triangles":raster.triangles.len(),"maps":raster.textures.len(),"cold_projection_ms":projection_ms,"warm_projection_ms":warm_projection_ms,"mean_edit_ms":edit_ms,"portable_home":home_path,"native_scene":output.join(reference.manifest_name),"limitations":["No mesh displacement","wgpu fallback uses base textures and simpler lighting","Older Java/Rust viewers retain base textures and physical transforms but do not render PBR maps"]});
    std::fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
