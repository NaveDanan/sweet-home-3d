//! Render one photo of an actual exported home through a viewer's cinematic
//! capture, exactly as `Create photo` does, without the desktop application.
//!
//! The snapshot manifest comes from a live session directory of the app; the
//! camera, lens and sun come from the `.sh3d` file the snapshot was published
//! from, so the still frames the same view the user sees in the 3D pane.
use serde_json::{Value, json};
use sh3d_photo::{PhotoCamera, PhotoSunSky};
use sh3d_scene::{SceneCamera, SceneCameraKind, SceneGraph};
use sh3d_unreal::{
    CinematicRenderSpec, CinematicViewerLink, MAX_CINEMATIC_CAPTURE_DIMENSION,
    UnrealCinematicCamera, UnrealCinematicRenderSettings, UnrealEnvironment, UnrealRendererStatus,
    camera_snapshot, cinematic_tile_pixel_budget,
    live_ipc::{
        CameraSequence, CameraStateUpdate, CameraSunState, EnvironmentSequence, FileSnapshotRef,
        LiveCameraKind, LiveSceneBridge, LiveSceneConfig, LiveSceneEvent, ModelGeneration,
        SessionId, Sha256Digest, ViewportQuality, ViewportSequence, ViewportStateUpdate,
        read_immutable_snapshot,
    },
    render_cinematic_image,
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::AtomicU64,
    thread,
    time::{Duration, Instant},
};

/// Render effort per `Create photo` quality stop, mirroring the desktop app.
fn render_settings(quality: u32) -> UnrealCinematicRenderSettings {
    let quality = quality.min(3) as usize;
    let effort = [90, 128, 512, 2048];
    UnrealCinematicRenderSettings {
        path_tracing: quality >= 1,
        samples_per_pixel: if quality >= 1 { effort[quality] } else { 1 },
        max_bounces: match quality {
            0 | 1 => 8,
            2 => 16,
            _ => 32,
        },
        denoise: quality >= 1,
        warmup_frames: effort[0],
        reference_atmosphere: quality >= 3,
        fixed_ev100: None,
    }
}

pub fn run(arguments: &[std::ffi::OsString]) -> Result<(), String> {
    let snapshot = super::flag_path(arguments, "--snapshot")?;
    let home_path = super::flag_path(arguments, "--home")?;
    let viewer = super::flag_path(arguments, "--viewer")?;
    let output = super::flag_path(arguments, "--output")?;
    let width: u32 = super::optional_flag_value(arguments, "--width")
        .unwrap_or("1280".into())
        .parse()
        .map_err(|_| "invalid width")?;
    let height: u32 = super::optional_flag_value(arguments, "--height")
        .unwrap_or("720".into())
        .parse()
        .map_err(|_| "invalid height")?;
    let quality: u32 = super::optional_flag_value(arguments, "--quality")
        .unwrap_or("1".into())
        .parse()
        .map_err(|_| "invalid quality")?;
    let viewer_log = super::optional_flag_path(arguments, "--viewer-log");
    // Extra viewer command line, e.g. `-ExecCmds="r.PathTracing.ShaderExecutionReordering 0"`
    // to force a fresh ray tracing pipeline compile.
    let viewer_arguments = super::flag_values(arguments, "--viewer-arg");
    // The walls transparency slider of the live 3D view, to check that photos
    // still show the walls opaque.
    let walls_transparency: Option<f32> =
        super::optional_flag_value(arguments, "--walls-transparency")
            .map(|value| value.parse().map_err(|_| "invalid walls transparency"))
            .transpose()?;
    if walls_transparency.is_some_and(|value| !(0.0..=1.0).contains(&value)) {
        return Err("use a 0..=1 walls transparency".into());
    }
    if width == 0
        || height == 0
        || width > MAX_CINEMATIC_CAPTURE_DIMENSION
        || height > MAX_CINEMATIC_CAPTURE_DIMENSION
        || quality > 3
    {
        return Err(format!(
            "use 1..={MAX_CINEMATIC_CAPTURE_DIMENSION} pixel edges and a 0..=3 quality"
        ));
    }
    if output
        .extension()
        .is_none_or(|extension| extension != "png")
    {
        return Err("--output must be a .png path".into());
    }

    let bytes = fs::read(&snapshot).map_err(err)?;
    let manifest: Value = serde_json::from_slice(&bytes).map_err(err)?;
    let reference = FileSnapshotRef {
        snapshot_format_version: manifest["snapshot_format_version"]
            .as_u64()
            .ok_or("missing snapshot version")? as u16,
        publication: serde_json::from_value(manifest["publication"].clone()).map_err(err)?,
        manifest_name: snapshot
            .file_name()
            .ok_or("missing snapshot filename")?
            .to_string_lossy()
            .into_owned(),
        manifest_length: bytes.len() as u64,
        manifest_sha256: Sha256Digest::of(&bytes),
    };
    let publication = read_immutable_snapshot(
        snapshot.parent().ok_or("missing snapshot directory")?,
        &reference,
    )
    .map_err(err)?;
    let mut generation = publication.publication.model_generation;
    let environment = publication.scene.environment.clone();

    let home = sh3d_io::read_home(fs::File::open(&home_path).map_err(err)?)
        .map_err(err)?
        .home;
    let graph = SceneGraph::from_home(&home);
    let scene_camera = SceneCamera::from_home(&home);
    let photo_camera = PhotoCamera::from_scene(&graph);
    let home_camera = match home.active_camera {
        sh3d_core::CameraKind::Top => &home.top_camera,
        sh3d_core::CameraKind::Observer => &home.observer_camera,
    };
    let sun_sky = PhotoSunSky::from_home_camera(&home, home_camera).map_err(err)?;
    let live = camera_snapshot(1, &scene_camera, Some(&sun_sky));
    let camera = CameraStateUpdate {
        camera_sequence: CameraSequence(1),
        camera_kind: match scene_camera.kind {
            SceneCameraKind::Top => LiveCameraKind::Top,
            SceneCameraKind::Observer => LiveCameraKind::Observer,
        },
        position_cm: live.position_cm,
        forward: live.forward,
        up: live.up,
        horizontal_field_of_view_degrees: live.horizontal_field_of_view_degrees,
        projection_offset: live.projection_offset,
        time_epoch_millis: live.time_epoch_millis,
        sun: match (live.sun_direction, live.sun_color_linear, live.daylight) {
            (Some(direction), Some(color_linear), Some(daylight)) => Some(CameraSunState {
                direction,
                color_linear,
                daylight,
            }),
            _ => None,
        },
    };
    let (cinematic_camera, lens) =
        UnrealCinematicCamera::from_photo_camera(&photo_camera, Some(&sun_sky))
            .ok_or("the home camera uses a lens Unreal Engine can't render")?;

    let session = output.with_extension("session");
    fs::create_dir_all(session.parent().ok_or("missing output directory")?).map_err(err)?;
    fs::create_dir(&session).map_err(|e| format!("use a fresh output name: {e}"))?;
    let session: PathBuf = session
        .canonicalize()
        .map_err(err)?
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .into();
    let session_id = SessionId::random();
    let mut bridge =
        LiveSceneBridge::open(LiveSceneConfig::windows(session_id, session.clone()).map_err(err)?)
            .map_err(err)?;
    bridge.submit_complete(publication).map_err(err)?;
    bridge.submit_camera(generation, camera).map_err(err)?;

    let window_width = width.min(1280);
    let window_height = height.min(720);
    let mut command = Command::new(&viewer);
    command.args(&viewer_arguments);
    command
        .args([
            format!("-Sh3dSession={}", session.display()),
            format!("-Sh3dSessionId={session_id}"),
            "-windowed".into(),
            format!("-ResX={window_width}"),
            format!("-ResY={window_height}"),
            "-NoSplash".into(),
            "-NoLoadingScreen".into(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(viewer_log) = &viewer_log {
        command.arg(format!("-abslog={}", viewer_log.display()));
    }
    let child = command.spawn().map_err(err)?;
    let mut child = super::ChildGuard::new(child);
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(exit) = child.child_mut().try_wait().map_err(err)? {
            return Err(format!("renderer exited during loading: {exit}"));
        }
        let events = bridge.drain_events();
        for event in &events {
            if let LiveSceneEvent::Failed(reason) = event {
                return Err(reason.clone());
            }
        }
        if events.iter().any(|event| matches!(event, LiveSceneEvent::GenerationUsable(p) if p.model_generation == generation)) {
            break;
        }
        if Instant::now() > deadline {
            return Err("the viewer did not load the snapshot".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    if let Some(walls_alpha) = walls_transparency {
        generation = bridge
            .submit_environment(
                ModelGeneration(generation.0 + 1),
                EnvironmentSequence(1),
                UnrealEnvironment {
                    walls_alpha,
                    ..environment
                },
            )
            .map_err(err)?
            .model_generation;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let events = bridge.drain_events();
            for event in &events {
                if let LiveSceneEvent::Failed(reason) = event {
                    return Err(reason.clone());
                }
            }
            if events.iter().any(|event| matches!(event, LiveSceneEvent::GenerationUsable(p) if p.model_generation == generation)) {
                break;
            }
            if Instant::now() > deadline {
                return Err("the viewer did not apply the walls transparency".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        println!("Walls transparency set to {walls_alpha}");
    }
    bridge
        .submit_viewport(
            generation,
            ViewportStateUpdate {
                viewport_sequence: ViewportSequence(1),
                quality: ViewportQuality::Settled,
                visible: true,
                render_suspended: false,
                physical_size: [window_width, window_height],
                internal_size: [window_width, window_height],
                convergence_gate: generation,
                cut_walls: Vec::new(),
                hidden_objects: Vec::new(),
            },
        )
        .map_err(err)?;

    let status_path = session.join("renderer-status.json");
    let status = || -> Option<UnrealRendererStatus> {
        serde_json::from_slice(&fs::read(&status_path).ok()?).ok()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let renderer = loop {
        bridge.drain_events();
        if let Some(renderer) = status().filter(|renderer| renderer.ready) {
            if !renderer.cinematic_capture {
                return Err(
                    "this viewer build doesn't answer cinematic capture requests; package it again"
                        .into(),
                );
            }
            break renderer;
        }
        if Instant::now() > deadline {
            return Err("the viewer never reported itself ready".into());
        }
        thread::sleep(Duration::from_millis(20));
    };
    println!(
        "Viewer ready: path tracing={} · dedicated VRAM={} MiB · rendering {width}x{height} at quality {quality}",
        renderer.path_tracing,
        renderer.dedicated_video_memory / (1024 * 1024)
    );

    let spec = CinematicRenderSpec {
        width,
        height,
        camera: cinematic_camera,
        lens,
        render: render_settings(quality),
        max_render_pixels: cinematic_tile_pixel_budget(renderer.dedicated_video_memory),
    };
    let started = Instant::now();
    let mut last_phase = String::new();
    let mut progress_events = 0usize;
    let mut path_traced = false;
    let sequencer = AtomicU64::new(0);
    let link = CinematicViewerLink {
        session_dir: &session,
        sequencer: &sequencer,
        process_id: Some(child.child_mut().id()),
    };
    let image = render_cinematic_image(&link, &spec, &|| false, &mut |progress| {
        progress_events += 1;
        path_traced |= progress.path_traced;
        let phase = format!(
            "{} tile {}/{}",
            progress.phase,
            progress.tile + 1,
            progress.tile_count
        );
        if phase != last_phase {
            println!(
                "  {phase} · {}/{} samples · {:.0}% at {:.1}s",
                progress.samples,
                progress.target_samples,
                progress.fraction * 100.0,
                started.elapsed().as_secs_f32()
            );
            last_phase = phase;
        }
    })
    .map_err(|error| format!("cinematic capture failed: {error}"))?;
    let elapsed = started.elapsed();

    let rgba = image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone())
        .ok_or("the viewer answered with a malformed image")?;
    rgba.save(&output).map_err(err)?;
    let (opaque, dark, bright) = pixel_statistics(&rgba);
    let accepted =
        image.width == width && image.height == height && opaque && dark < 0.98 && bright < 0.98;
    let report = json!({
        "accepted": accepted,
        "snapshot": snapshot,
        "home": home_path,
        "resolution": [image.width, image.height],
        "quality": quality,
        "walls_transparency": walls_transparency,
        "path_traced": path_traced || renderer.path_tracing,
        "elapsed_seconds": elapsed.as_secs_f64(),
        "progress_events": progress_events,
        "fraction_dark": dark,
        "fraction_bright": bright,
        "renderer": status(),
    });
    fs::write(
        output.with_extension("json"),
        serde_json::to_vec_pretty(&report).map_err(err)?,
    )
    .map_err(err)?;
    child.child_mut().kill().map_err(err)?;
    child.child_mut().wait().map_err(err)?;
    println!(
        "Rendered {}x{} in {:.1}s (dark {:.1}%, bright {:.1}%); accepted={accepted}; image={}",
        image.width,
        image.height,
        elapsed.as_secs_f64(),
        dark * 100.0,
        bright * 100.0,
        output.display()
    );
    if accepted {
        Ok(())
    } else {
        Err("the cinematic capture answered an empty or wrongly sized image; see report".into())
    }
}

/// Whether every pixel is opaque, and the fractions of nearly black and
/// nearly white pixels, to catch a blank answer.
fn pixel_statistics(image: &image::RgbaImage) -> (bool, f64, f64) {
    let mut opaque = true;
    let mut dark = 0usize;
    let mut bright = 0usize;
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        opaque &= a == 255;
        let luminance = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
        if luminance < 8 {
            dark += 1;
        } else if luminance > 247 {
            bright += 1;
        }
    }
    let count = image.pixels().len().max(1) as f64;
    (opaque, dark as f64 / count, bright as f64 / count)
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
