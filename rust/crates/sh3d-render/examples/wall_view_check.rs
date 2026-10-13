//! Read-only wall-view visual/performance check: INPUT.sh3d OUTPUT_DIRECTORY.
use sh3d_render::wall_view::{
    WallViewMode, WallViewState, WallViewTopology, wall_trace_scene, wall_view_scene,
};
use sh3d_render::{RasterCamera, RasterOptions, RasterScene, rasterize_with_shadow_scene};
use sh3d_scene::{SceneFurnitureModels, SceneGraph};
use std::{fs::File, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(args.next().ok_or("missing home path")?);
    let output = PathBuf::from(args.next().ok_or("missing output directory")?);
    std::fs::create_dir_all(&output)?;
    let home = sh3d_io::read_home(File::open(&input)?)?.home;
    let graph = SceneGraph::from_home(&home);
    let started = Instant::now();
    let topology = WallViewTopology::new(&graph);
    println!(
        "walls={} rooms={} levels={} topology_ms={:.3}",
        home.walls.len(),
        home.rooms.len(),
        home.levels.len(),
        started.elapsed().as_secs_f64() * 1000.
    );
    let scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
    let started = Instant::now();
    let traces = wall_trace_scene(&graph, &scene);
    println!(
        "triangles={} trace_triangles={} trace_build_ms={:.3}",
        scene.triangles.len(),
        traces.triangles.len(),
        started.elapsed().as_secs_f64() * 1000.
    );
    let minimum = scene
        .triangles
        .iter()
        .flat_map(|t| t.vertices)
        .fold(glam::Vec3::splat(f32::INFINITY), |b, v| {
            b.min(v.position_world_cm)
        });
    let maximum = scene
        .triangles
        .iter()
        .flat_map(|t| t.vertices)
        .fold(glam::Vec3::splat(f32::NEG_INFINITY), |b, v| {
            b.max(v.position_world_cm)
        });
    let center = (minimum + maximum) * 0.5;
    let radius = (maximum - minimum).length().max(500.);
    let mut state = WallViewState::default();
    let started = Instant::now();
    for i in 0..3600 {
        let angle = i as f32 * std::f32::consts::TAU / 3600.;
        state = topology.state(
            WallViewMode::Cutaway,
            home.selected_level_id.as_ref(),
            center + glam::Vec3::new(angle.sin() * radius, radius, angle.cos() * radius),
            &state,
        );
    }
    println!(
        "orbit_state_mean_us={:.3}",
        started.elapsed().as_secs_f64() * 1_000_000. / 3600.
    );
    for (angle, label) in [(0.7_f32, "front"), (3.85, "reverse")] {
        let eye =
            center + glam::Vec3::new(angle.sin() * radius, radius * 0.85, angle.cos() * radius);
        let camera = RasterCamera::new(
            glam::camera::rh::view::look_at_mat4(eye, center, glam::Vec3::Y),
            0.9,
        );
        for mode in [
            WallViewMode::Full,
            WallViewMode::Down,
            WallViewMode::Cutaway,
        ] {
            let state = topology.state(
                mode,
                home.selected_level_id.as_ref(),
                eye,
                &Default::default(),
            );
            println!(
                "{label} {:?}: cut={} hidden={} ids={:?}",
                mode,
                state.cut_walls.len(),
                state.hidden_objects.len(),
                state.cut_walls
            );
            let display = wall_view_scene(&graph, &scene, &state);
            let rendered = rasterize_with_shadow_scene(
                &display,
                &scene,
                &camera,
                &RasterOptions {
                    width: 1280,
                    height: 960,
                    ..Default::default()
                }
                .with_java_scene_lighting(&graph),
            )?;
            image::save_buffer(
                output.join(format!("{label}-{}.png", mode.label().to_lowercase())),
                &rendered.rgba,
                rendered.width,
                rendered.height,
                image::ColorType::Rgba8,
            )?;
        }
    }
    Ok(())
}
