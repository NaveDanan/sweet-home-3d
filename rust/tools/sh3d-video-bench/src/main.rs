//! Headless Sweet Home 3D video/photo render benchmark and exporter.
//!
//! The desktop dialog owns the interactive workflow; this tool runs the same
//! sh3d-video export pipeline without a window so render backends can be
//! measured and compared reproducibly.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sh3d_photo::{PhotoQuality, PhotoRenderOptions};
use sh3d_scene::{
    Environment3dOptions, FurnitureModelOptions, SceneEnvironment3d, SceneFurnitureModels,
    SceneGraph, SceneSurfaceTextures, Sh3dArchiveModelResolver, SurfaceTextureOptions,
    project_environment_3d, project_furniture_models, project_surface_textures,
};
use sh3d_video::{HomeVideoExportOptions, VideoPath, VideoQuality};

struct Arguments {
    home_path: PathBuf,
    output_path: Option<PathBuf>,
    width: Option<u32>,
    height: Option<u32>,
    quality: u32,
    max_frames: Option<usize>,
    stats_only: bool,
}

fn parse_arguments() -> Result<Arguments, String> {
    let mut arguments = Arguments {
        home_path: PathBuf::new(),
        output_path: None,
        width: None,
        height: None,
        quality: 0,
        max_frames: None,
        stats_only: false,
    };
    let mut positional = None;
    let mut raw = std::env::args().skip(1);
    while let Some(argument) = raw.next() {
        match argument.as_str() {
            "--out" => {
                arguments.output_path = Some(PathBuf::from(next_value(&mut raw, &argument)?))
            }
            "--width" => arguments.width = Some(parse_number(&next_value(&mut raw, &argument)?)?),
            "--height" => arguments.height = Some(parse_number(&next_value(&mut raw, &argument)?)?),
            "--quality" => arguments.quality = parse_number(&next_value(&mut raw, &argument)?)?,
            "--frames" => {
                arguments.max_frames = Some(parse_number(&next_value(&mut raw, &argument)?)?);
            }
            "--stats-only" => arguments.stats_only = true,
            "--help" | "-h" => return Err(usage()),
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            other => positional = Some(PathBuf::from(other)),
        }
    }
    arguments.home_path = positional.ok_or_else(usage)?;
    Ok(arguments)
}

fn next_value(raw: &mut impl Iterator<Item = String>, argument: &str) -> Result<String, String> {
    raw.next()
        .ok_or_else(|| format!("{argument} requires a value"))
}

fn parse_number<T: std::str::FromStr>(value: &str) -> Result<T, String> {
    value
        .parse::<T>()
        .map_err(|_| format!("{value} isn't a valid number"))
}

fn usage() -> String {
    "usage: sh3d-video-bench <home.sh3d> [--out movie.mov] [--width W] [--height H] [--quality 0..3] [--frames N] [--stats-only]".to_owned()
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments = parse_arguments()?;
    let started = Instant::now();
    let loaded = load_scene(&arguments.home_path)?;
    let triangle_count = loaded
        .graph
        .geometry
        .meshes()
        .map(|mesh| mesh.indices.len() / 3)
        .sum::<usize>()
        + loaded
            .furniture
            .assets
            .iter()
            .flat_map(|asset| &asset.parts)
            .map(|part| part.indices.len() / 3)
            .sum::<usize>()
        + loaded
            .environment
            .meshes
            .iter()
            .map(|mesh| mesh.indices.len() / 3)
            .sum::<usize>();
    println!(
        "scene: {} triangles, {} textures ({:.1} MiB), loaded in {:.2}s",
        triangle_count,
        loaded.furniture.textures.len()
            + loaded.surfaces.textures.len()
            + loaded.environment.textures.len(),
        loaded
            .furniture
            .textures
            .iter()
            .chain(&loaded.surfaces.textures)
            .chain(&loaded.environment.textures)
            .map(|texture| texture.rgba.len())
            .sum::<usize>() as f64
            / (1024.0 * 1024.0),
        started.elapsed().as_secs_f64()
    );

    let mut options = HomeVideoExportOptions::default();
    options.video.photo = photo_options(&loaded.home, arguments.quality);
    options.quality = VideoQuality::from_java_level(arguments.quality);
    if let Some(width) = arguments.width {
        options.video.photo.width = width;
    }
    if let Some(height) = arguments.height {
        options.video.photo.height = height;
    }
    let mut path = VideoPath::from_home(&loaded.home, options.video.quicktime.max_frames)
        .map_err(|error| error.to_string())?;
    println!(
        "camera path: {} frames at {} fps ({:.1}s of video)",
        path.frames.len(),
        path.frame_rate,
        path.duration_seconds()
    );
    if let Some(max_frames) = arguments.max_frames {
        path.frames.truncate(max_frames.max(1));
    }
    println!(
        "render: {}x{} quality {} for {} frames",
        options.video.photo.width,
        options.video.photo.height,
        arguments.quality,
        path.frames.len()
    );
    if arguments.stats_only {
        return Ok(());
    }

    let total_frames = path.frames.len();
    let render_started = Instant::now();
    let mut reported_frames = 0;
    let encoded = sh3d_video::export_projected_home_mjpeg_video(
        &loaded.home,
        &loaded.graph,
        &loaded.furniture,
        &loaded.surfaces,
        &loaded.environment,
        &path,
        &options,
        None,
        |progress| {
            if progress.completed_frames > reported_frames {
                reported_frames = progress.completed_frames;
                let elapsed = render_started.elapsed().as_secs_f64();
                let per_frame = elapsed / reported_frames as f64;
                println!(
                    "  frame {}/{}  {:.2}s elapsed  {:.3}s/frame  eta {:.1}s",
                    reported_frames,
                    total_frames,
                    elapsed,
                    per_frame,
                    per_frame * (total_frames - reported_frames) as f64
                );
            }
        },
    )
    .map_err(|error| error.to_string())?;
    let elapsed = render_started.elapsed().as_secs_f64();
    println!(
        "done: {} frames in {:.2}s ({:.3}s/frame), {:.1} MiB movie",
        total_frames,
        elapsed,
        elapsed / total_frames.max(1) as f64,
        encoded.encoded.movie.bytes.len() as f64 / (1024.0 * 1024.0)
    );
    if let Some(output_path) = arguments.output_path.as_deref() {
        fs::write(output_path, &encoded.encoded.movie.bytes)
            .map_err(|error| format!("couldn't write {}: {error}", output_path.display()))?;
        println!("saved {}", output_path.display());
    }
    Ok(())
}

struct LoadedScene {
    home: sh3d_core::Home,
    graph: SceneGraph,
    furniture: SceneFurnitureModels,
    surfaces: SceneSurfaceTextures,
    environment: SceneEnvironment3d,
}

fn load_scene(path: &Path) -> Result<LoadedScene, String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("couldn't open {}: {error}", path.display()))?;
    let loaded = sh3d_io::read_home(file).map_err(|error| error.to_string())?;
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
    Ok(LoadedScene {
        home: loaded.home,
        graph,
        furniture,
        surfaces,
        environment,
    })
}

/// Mirrors the desktop dialog's Java quality mapping.
fn photo_options(home: &sh3d_core::Home, quality: u32) -> PhotoRenderOptions {
    let mut options = PhotoRenderOptions::for_quality(if quality == 3 {
        PhotoQuality::High
    } else {
        PhotoQuality::Low
    });
    if quality == 1 {
        options.samples_per_pixel = 4;
    }
    options.width = home.environment.video_width.max(1);
    options.height = video_height(home);
    options
}

fn video_height(home: &sh3d_core::Home) -> u32 {
    let width = home.environment.video_width.max(1) as f32;
    let ratio = match home.environment.video_aspect_ratio {
        sh3d_core::AspectRatio::Ratio3To2 => 3.0 / 2.0,
        sh3d_core::AspectRatio::Ratio16To9 => 16.0 / 9.0,
        sh3d_core::AspectRatio::Ratio2To1 => 2.0,
        sh3d_core::AspectRatio::Ratio24To10 => 2.4,
        sh3d_core::AspectRatio::SquareRatio => 1.0,
        // FreeRatio and View3dRatio have no stored video height; VideoPanel's
        // first 4:3 preset is the Java fallback.
        _ => 4.0 / 3.0,
    };
    ((width / ratio).round() as u32).max(1)
}
