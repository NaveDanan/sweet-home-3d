//! Temporary opt-in desktop replay. Run only against a copied Home.
use super::*;
use sh3d_app::{live_viewport, materials};
use sh3d_core::finishes::{self, Surface, SurfaceTarget};

#[derive(Clone, Default)]
struct Replay {
    phase: u8,
    started: Option<Instant>,
    native_started: bool,
    completed: usize,
    dialog_started: Option<Instant>,
    expected_finish: Option<sh3d_core::finishes::Finish>,
}

pub(super) fn tick(app: &mut SweetHome3dApp, ctx: &egui::Context) {
    let Ok(material_id) = std::env::var("SH3D_REPRO_BULK_WALL_FINISH") else {
        return;
    };
    if material_id == "capture-only" {
        if std::env::var_os("SH3D_REPRO_SELECT_WALLS").is_some()
            && app.current_path.is_some()
            && !app.home.walls.is_empty()
        {
            let selected_id = egui::Id::new("wall-material-manual-selection-done");
            if !ctx.data_mut(|data| data.get_temp::<bool>(selected_id).unwrap_or(false)) {
                app.home.selected_level_id = app.home.walls[0].level_id.clone();
                app.home.set_selected_items(app.home.walls.iter().map(|wall| wall.id.clone()).collect());
                app.reveal_selected_items_in_plan();
                eprintln!("[DEBUG-wall-bulk] MANUAL_TEST_READY selected_walls={}", app.home.selected_item_ids().len());
                ctx.data_mut(|data| data.insert_temp(selected_id, true));
                ctx.request_repaint();
            }
        }
        return;
    }
    let id = egui::Id::new("wall-material-repro-state");
    let mut replay = ctx
        .data_mut(|data| data.get_temp::<Replay>(id))
        .unwrap_or_default();
    if replay.phase >= 3 {
        return;
    }
    let ready = app.current_path.is_some()
        && !app.home.walls.is_empty()
        && app.scene_assets_source_path.as_ref() == Some(&app.current_path)
        && app.scene_assets_job.is_none()
        && app.furniture_models.is_some()
        && app
            .raster_scene_cache
            .as_ref()
            .is_some_and(|cache| cache.key == app.raster_geometry_key())
        && (matches!(app.gpu_3d.status(), gpu3d::Gpu3dStatus::Ready)
            || (std::env::var_os("SH3D_REPRO_BULK_UNREAL").is_some()
                && app.unreal_3d.is_configured()
                && matches!(app.gpu_3d.status(), gpu3d::Gpu3dStatus::Initializing)));
    if !ready {
        if replay.native_started {
            let diagnostic_id = id.with("wait-diagnostic");
            let log_wait = ctx.data_mut(|data| {
                let due = data.get_temp::<Instant>(diagnostic_id)
                    .is_none_or(|last| last.elapsed() > Duration::from_secs(5));
                if due { data.insert_temp(diagnostic_id, Instant::now()); }
                due
            });
            if log_wait {
                eprintln!("[DEBUG-wall-bulk] waiting phase={} source_current={} asset_job={} raster_current={} gpu={:?} native_generation={} native_presentation={:?} native_converged={}",
                    replay.phase, app.scene_assets_source_path.as_ref() == Some(&app.current_path),
                    app.scene_assets_job.is_some(),
                    app.raster_scene_cache.as_ref().is_some_and(|cache| cache.key == app.raster_geometry_key()),
                    app.gpu_3d.status(), app.unreal_3d.runtime_decision().desired_generation.0,
                    app.unreal_3d.runtime_decision().presentation, app.unreal_3d.runtime_decision().converged);
            }
        }
        return;
    }
    if std::env::var_os("SH3D_REPRO_BULK_UNREAL").is_some() {
        if !replay.native_started {
            if !app.unreal_3d.is_configured() {
                app.unreal_3d = Unreal3dViewport::default();
                app.mark_raster_preview_stale();
            }
            replay.native_started = true;
            ctx.data_mut(|data| data.insert_temp(id, replay));
            ctx.request_repaint();
            return;
        }
        if !matches!(app.unreal_3d.status(), live_viewport::Unreal3dStatus::Running { renderer: Some(_), .. }) {
            return;
        }
    }
    if std::env::var_os("SH3D_REPRO_DIALOG").is_some() {
        if replay.dialog_started.is_none() {
            app.home.set_selected_items(app.home.walls.iter().map(|wall| wall.id.clone()).collect());
            app.materials_panel.open = true;
            replay.dialog_started = Some(Instant::now());
            ctx.data_mut(|data| data.insert_temp(id, replay));
            ctx.request_repaint();
            return;
        }
        if replay.dialog_started.unwrap().elapsed() < Duration::from_secs(2) {
            ctx.request_repaint();
            return;
        }
    }
    match replay.phase {
        0 => {
            let (mut finish, mut maps) = app
                .home
                .walls
                .iter()
                .flat_map(|wall| {
                    [Surface::WallLeft, Surface::WallRight]
                        .into_iter()
                        .filter_map(|side| finishes::read(wall, side))
                })
                .find(|(finish, _)| finish.id == material_id)
                .expect("Replay requires the saved material in the copied Home");
            if let Some(path) = std::env::var_os("SH3D_REPRO_MATERIAL_JSON") {
                let material: materials::CachedMaterial = serde_json::from_reader(
                    std::fs::File::open(path).expect("Replay material JSON must exist"),
                ).expect("Replay material JSON must be valid");
                assert!(material.valid() && material.record.id == material_id);
                finish = material.record.finish(&material.quality);
                maps = material.content_maps();
            }
            if let Ok(depth) = std::env::var("SH3D_REPRO_DEPTH_CM") {
                finish.mesh_depth_cm = depth.parse().expect("Replay depth must be numeric");
                assert!(finish.mesh_depth_cm.is_finite() && (0.0..=10.0).contains(&finish.mesh_depth_cm));
            }
            if let Ok(depths) = std::env::var("SH3D_REPRO_DEPTHS") {
                let depths: Vec<f32> = depths.split(',').map(|depth| depth.parse().unwrap()).collect();
                assert!(!depths.is_empty() && depths.iter().all(|depth| depth.is_finite() && (0.0..=10.0).contains(depth)));
                finish.mesh_depth_cm = depths[replay.completed % depths.len()];
            }
            let targets: Vec<_> = app
                .home
                .walls
                .iter()
                .flat_map(|wall| {
                    [Surface::WallLeft, Surface::WallRight].map(|surface| SurfaceTarget {
                        id: wall.id.clone(),
                        surface,
                    })
                })
                .collect();
            if std::env::var_os("SH3D_REPRO_DIALOG").is_some()
                && !app.materials_panel.prepare_wall_material_repro(&app.home, &targets, &finish, &maps)
            {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            replay.started = Some(Instant::now());
            replay.expected_finish = Some(finish.clone());
            eprintln!(
                "[DEBUG-wall-bulk] preview_begin faces={} material={} quality={} depth_cm={}",
                targets.len(),
                finish.id,
                finish.quality,
                finish.mesh_depth_cm
            );
            app.materials_panel
                .preview_on(&mut app.home, targets, &finish, &maps)
                .unwrap();
            app.refresh_scene_assets();
            app.invalidate_plan_assets();
            replay.phase = 1;
            eprintln!(
                "[DEBUG-wall-bulk] preview_queued ms={:.3}",
                replay.started.unwrap().elapsed().as_secs_f64() * 1000.
            );
        }
        1 => {
            let triangles = app
                .raster_scene_cache
                .as_ref()
                .unwrap()
                .scene
                .triangles
                .len();
            eprintln!(
                "[DEBUG-wall-bulk] preview_presented triangles={triangles} ms={:.3}",
                replay.started.unwrap().elapsed().as_secs_f64() * 1000.
            );
            if app.materials_panel.commit(&app.home, &mut app.undo_history) {
                app.save_undo_level += 1;
                app.home.modified = true;
                app.refresh_scene_assets();
                app.invalidate_plan_assets();
            }
            replay.phase = 2;
        }
        2 => {
            let expected = replay.expected_finish.as_ref().unwrap();
            let verified_faces = app.home.walls.iter().flat_map(|wall| {
                [Surface::WallLeft, Surface::WallRight].map(|side| finishes::read(wall, side))
            }).filter(|finish| finish.as_ref().is_some_and(|(finish, maps)| {
                finish.id == expected.id && finish.quality == expected.quality
                    && finish.mesh_depth_cm == expected.mesh_depth_cm && maps.contains_key("height")
            })).count();
            assert_eq!(verified_faces, app.home.walls.len() * 2, "Diagnostic replay was cancelled or failed to commit every wall face");
            eprintln!("[DEBUG-wall-bulk] verified_faces={verified_faces} depth_cm={} quality={}", expected.mesh_depth_cm, expected.quality);
            replay.completed += 1;
            let repeats: usize = std::env::var("SH3D_REPRO_REPEAT_COUNT").ok().map(|count| count.parse().unwrap()).unwrap_or(1);
            let complete = replay.completed >= repeats;
            eprintln!(
                "[DEBUG-wall-bulk] {} cycles={} triangles={} ms={:.3}",
                if complete { "BULK_WALL_REPRO_COMPLETE" } else { "BULK_WALL_REPRO_CYCLE_COMPLETE" },
                replay.completed,
                app.raster_scene_cache
                    .as_ref()
                    .unwrap()
                    .scene
                    .triangles
                    .len(),
                replay.started.unwrap().elapsed().as_secs_f64() * 1000.
            );
            replay.phase = if complete { 3 } else { 0 };
        }
        _ => unreachable!(),
    }
    ctx.data_mut(|data| data.insert_temp(id, replay));
    ctx.request_repaint();
}
