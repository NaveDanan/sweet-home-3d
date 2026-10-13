use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3, Vec4};
use sh3d_io::read_home;
use sh3d_render::{
    RasterCamera, RasterCullFace, RasterMaterialBinding, RasterOptions, RasterParallelism,
    RasterScene, RasterTriangle, RasterVertex, rasterize,
};
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, SceneGraph, Sh3dArchiveModelResolver,
    SurfaceTextureOptions, project_environment_3d, project_furniture_models,
    project_surface_textures,
};

const FIXTURE: &str = r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d";

fn elapsed_per_frame(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
    iterations: u32,
) -> Duration {
    let start = Instant::now();
    for _ in 0..iterations {
        std::hint::black_box(rasterize(scene, camera, options).unwrap());
    }
    start.elapsed() / iterations
}

fn synthetic_interactive_scene(columns: usize, rows: usize) -> RasterScene {
    let mut scene = RasterScene::default();
    scene.triangles.reserve(columns * rows * 2);
    scene.material_bindings.reserve(columns * rows * 2);
    for row in 0..rows {
        for column in 0..columns {
            let x = column as f32 * 4.0 - columns as f32 * 2.0;
            let y = row as f32 * 4.0 - rows as f32 * 2.0;
            let corners = [
                Vec3::new(x, y, -100.0),
                Vec3::new(x + 3.5, y, -100.0),
                Vec3::new(x + 3.5, y + 3.5, -100.0),
                Vec3::new(x, y + 3.5, -100.0),
            ];
            for indices in [[0, 1, 2], [0, 2, 3]] {
                let key = scene.triangles.len() as u64;
                scene.triangles.push(RasterTriangle {
                    key,
                    vertices: indices.map(|index| RasterVertex {
                        position_world_cm: corners[index],
                        normal_world: Vec3::Z,
                    }),
                    color: Vec4::new(0.7, 0.7, 0.7, 1.0),
                    cull_face: RasterCullFace::None,
                });
                scene.material_bindings.push(RasterMaterialBinding {
                    base_color_encoding: Default::default(),
                    optical_surface: None,
                    triangle_key: key,
                    ambient_rgb: Vec3::splat(0.2),
                    specular_rgb: Vec3::ZERO,
                    shininess: 0.0,
                    roughness: 1.0,
                    metallic: 0.0,
                    normal_texture_index: None,
                    roughness_texture_index: None,
                    metallic_texture_index: None,
                    occlusion_texture_index: None,
                    emissive_texture_index: None,
                    emissive_color_linear: None,
                    opacity_texture_index: None,
                    height_texture_index: None,
                    thin_translucent: false,
                });
            }
        }
    }
    scene
}

#[test]
#[ignore = "manual synthetic interactive-frame benchmark"]
fn benchmark_synthetic_interactive_rasterizer() {
    let scene = synthetic_interactive_scene(40, 24);
    let camera = RasterCamera::new(Mat4::IDENTITY, std::f32::consts::FRAC_PI_2);
    let options = RasterOptions {
        width: 960,
        height: 540,
        ..RasterOptions::default()
    };
    let iterations = std::env::var("SH3D_RASTER_BENCH_ITERATIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    let serial = options.clone().with_parallelism(RasterParallelism::Serial);
    let serial_time = elapsed_per_frame(&scene, &camera, &serial, iterations);
    let parallel_time = elapsed_per_frame(&scene, &camera, &options, iterations);
    println!(
        "synthetic interactive raster: triangles={}, pixels={}, iterations={}, \
         serial_ms={:.2}, parallel_ms={:.2}",
        scene.triangles.len(),
        options.width * options.height,
        iterations,
        serial_time.as_secs_f64() * 1_000.0,
        parallel_time.as_secs_f64() * 1_000.0,
    );
}

#[test]
#[ignore = "real-fixture performance benchmark"]
fn benchmark_real_fixture_rasterizer() {
    let path = Path::new(FIXTURE);
    if !path.exists() {
        eprintln!("skipping raster benchmark: {FIXTURE} is unavailable");
        return;
    }
    let loaded = read_home(fs::File::open(path).unwrap()).unwrap();
    let graph = SceneGraph::from_home(&loaded.home);
    let resolver = Sh3dArchiveModelResolver::new(path);
    let furniture =
        project_furniture_models(&loaded.home, &resolver, &FurnitureModelOptions::default());
    let surfaces = project_surface_textures(
        &loaded.home,
        &graph,
        &resolver,
        &SurfaceTextureOptions::default(),
    );
    let environment = project_environment_3d(
        &loaded.home,
        &graph,
        &resolver,
        &Environment3dOptions::default(),
    );
    let scene = RasterScene::from_scene_with_surface_textures_and_environment(
        &graph,
        &furniture,
        &surfaces,
        &environment,
    );
    let camera = RasterCamera::from_scene_camera(&graph.camera);
    let iterations = std::env::var("SH3D_RASTER_BENCH_ITERATIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3);
    let full_options = RasterOptions {
        width: 1280,
        height: 720,
        clear_color: Vec4::new(0.78, 0.86, 0.94, 1.0),
        ..RasterOptions::default()
    }
    .with_java_scene_lighting(&graph);
    let reduced_options = full_options.clone().with_resolution_scale(0.5).unwrap();
    let serial =
        |options: &RasterOptions| options.clone().with_parallelism(RasterParallelism::Serial);
    let probe = rasterize(&scene, &camera, &full_options).unwrap();

    let parallel_full = elapsed_per_frame(&scene, &camera, &full_options, iterations);
    let parallel_reduced = elapsed_per_frame(&scene, &camera, &reduced_options, iterations);
    let serial_full = elapsed_per_frame(&scene, &camera, &serial(&full_options), iterations);
    let serial_reduced = elapsed_per_frame(&scene, &camera, &serial(&reduced_options), iterations);
    println!(
        "raster fixture: input={}, emitted={}, shaded={}, iterations={}, threads={}, \
         serial_full_ms={:.2}, parallel_full_ms={:.2}, serial_reduced_ms={:.2}, \
         parallel_reduced_ms={:.2}",
        probe.diagnostics.input_triangles,
        probe.diagnostics.emitted_triangles,
        probe.diagnostics.shaded_fragments,
        iterations,
        rayon::current_num_threads(),
        serial_full.as_secs_f64() * 1_000.0,
        parallel_full.as_secs_f64() * 1_000.0,
        serial_reduced.as_secs_f64() * 1_000.0,
        parallel_reduced.as_secs_f64() * 1_000.0,
    );
}
