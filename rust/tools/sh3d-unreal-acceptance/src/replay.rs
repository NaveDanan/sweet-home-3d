//! Replay an actual exported home over the production bridge without modifying it.
use serde_json::{Value, json};
use sh3d_unreal::live_ipc::{
    CameraSequence, CameraStateUpdate, FileSnapshotRef, LiveSceneBridge, LiveSceneConfig,
    LiveSceneEvent, SessionId, Sha256Digest, ViewportQuality, ViewportSequence,
    ViewportStateUpdate, read_immutable_snapshot,
};
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn run(arguments: &[std::ffi::OsString]) -> Result<(), String> {
    let snapshot = super::flag_path(arguments, "--snapshot")?;
    let camera_path = super::flag_path(arguments, "--camera")?;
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
    let seconds: u64 = super::optional_flag_value(arguments, "--seconds")
        .unwrap_or("10".into())
        .parse()
        .map_err(|_| "invalid seconds")?;
    let capture_frames: u32 = super::optional_flag_value(arguments, "--capture-frames")
        .unwrap_or("0".into())
        .parse()
        .map_err(|_| "invalid capture frame count")?;
    if capture_frames == 1 || capture_frames > 120 {
        return Err("capture requires 2..120 frames".into());
    }
    if width == 0 || height < 720 || seconds < 3 || seconds > 120 {
        return Err("use a positive width, height >=720, and 3..120 seconds".into());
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
    let generation = publication.publication.model_generation;
    let mut camera: CameraStateUpdate =
        serde_json::from_slice(&fs::read(camera_path).map_err(err)?).map_err(err)?;
    camera.camera_sequence = CameraSequence(1);
    let original = camera.clone();
    let session = output.with_extension("session");
    // Never accept stale status or captures from a prior run.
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
    bridge
        .submit_camera(generation, camera.clone())
        .map_err(err)?;
    let mut command = Command::new(viewer);
    // Keep the window inside the desktop work area. Render larger targets in a
    // fixed internal viewport, just as the embedded viewer does for small panes.
    let window_width = width.min(1600);
    let window_height = height.min(900);
    command
        .args([
            format!("-Sh3dSession={}", session.display()),
            format!("-Sh3dSessionId={session_id}"),
            "-windowed".into(),
            format!("-ResX={window_width}"),
            format!("-ResY={window_height}"),
            format!("-Sh3dCaptureFrames={capture_frames}"),
            "-NoSplash".into(),
            "-NoLoadingScreen".into(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().map_err(err)?;
    let mut child = super::ChildGuard::new(child);
    let deadline = Instant::now() + Duration::from_secs(90);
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
        let usable = events.iter().any(|event| matches!(event, LiveSceneEvent::GenerationUsable(p) if p.model_generation == generation));
        if usable {
            break;
        }
        if Instant::now() > deadline {
            return Err("replay renderer did not load the snapshot".into());
        }
        thread::sleep(Duration::from_millis(5));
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
                internal_size: [width, height],
                convergence_gate: generation,
            },
        )
        .map_err(err)?;
    println!("Loaded actual home snapshot; warming the renderer for five seconds");
    let status_path = session.join("renderer-status.json");
    let status = || -> Option<Value> { serde_json::from_slice(&fs::read(&status_path).ok()?).ok() };
    let warmup = Instant::now();
    while warmup.elapsed() < Duration::from_secs(5) {
        bridge.drain_events();
        thread::sleep(Duration::from_millis(10));
    }
    let mut last_window = status()
        .and_then(|s| s["frame_telemetry_window"].as_u64())
        .unwrap_or(0);
    let mut samples = Vec::<f64>::new();
    let mut lighting_states = BTreeSet::new();
    let mut camera_age_ms = Vec::<f64>::new();
    let started = Instant::now();
    let mut sent_at = vec![started, started];
    let mut next_frame = started;
    let mut latest = Value::Null;
    while started.elapsed() < Duration::from_secs(seconds) {
        let now = Instant::now();
        if now >= next_frame {
            camera.camera_sequence.0 += 1;
            let angle = if capture_frames > 0 {
                0.0
            } else {
                (started.elapsed().as_secs_f32() * 0.7).sin() * 0.35
            };
            let (sin, cos) = angle.sin_cos();
            let rotate = |v: [f32; 3]| [cos * v[0] - sin * v[1], sin * v[0] + cos * v[1], v[2]];
            camera.forward = rotate(original.forward);
            camera.up = rotate(original.up);
            sent_at.push(now);
            bridge
                .submit_camera(generation, camera.clone())
                .map_err(err)?;
            next_frame += Duration::from_nanos(16_666_667);
            if next_frame < now {
                next_frame = now + Duration::from_nanos(16_666_667);
            }
        }
        bridge.drain_events();
        if let Some(s) = status() {
            lighting_states.insert(format!(
                "GI={} reflections={} VSM={}",
                s["lumen_global_illumination"], s["lumen_reflections"], s["virtual_shadow_maps"]
            ));
            if let Some(window) = s["frame_telemetry_window"].as_u64() {
                if window != last_window {
                    last_window = window;
                    if let Some(values) = s["frame_samples_ms"].as_array() {
                        samples.extend(values.iter().filter_map(Value::as_f64));
                    }
                }
            }
            if let Some(sequence) = s["live_camera_sequence"]
                .as_str()
                .and_then(|v| u64::from_str_radix(v, 16).ok())
            {
                if let Some(sent) = sent_at.get(sequence as usize) {
                    camera_age_ms.push(sent.elapsed().as_secs_f64() * 1000.0);
                }
            }
            latest = s;
        }
        thread::sleep(Duration::from_millis(2));
    }
    samples.sort_by(f64::total_cmp);
    camera_age_ms.sort_by(f64::total_cmp);
    let percentile = |values: &[f64], p: f64| -> Option<f64> {
        values
            .get(((values.len() as f64 * p).ceil() as usize).saturating_sub(1))
            .copied()
    };
    let p95 = percentile(&samples, 0.95);
    let average_fps = if samples.is_empty() {
        0.0
    } else {
        samples.len() as f64 * 1000.0 / samples.iter().sum::<f64>()
    };
    let visual: Option<Value> = fs::read(session.join("visual-stability.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let visual_accepted = visual.as_ref().is_some_and(|v| {
        v["frames"].as_u64() == Some(capture_frames.into())
            && v["mean_absolute_rgb_difference"]
                .as_array()
                .is_some_and(|values| {
                    !values.is_empty()
                        && values.iter().all(|v| v.as_f64().is_some_and(|x| x <= 1.5))
                })
            && v["fraction_changing_more_than_16"]
                .as_array()
                .is_some_and(|values| {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|v| v.as_f64().is_some_and(|x| x <= 0.005))
                })
    });
    let accepted = latest["ready"] == true
        && lighting_states.len() == 1
        && latest["lumen_global_illumination"] == true
        && latest["lumen_reflections"] == true
        && latest["internal_width"] == width
        && latest["internal_height"] == height
        && if capture_frames > 0 {
            visual_accepted
        } else {
            average_fps >= 59.5 && p95.is_some_and(|v| v <= 17.5)
        };
    let report = json!({
        "accepted": accepted, "snapshot": snapshot, "resolution": [width,height], "duration_seconds": seconds,
        "frame_count": samples.len(), "p50_ms": percentile(&samples,0.5), "p95_ms": p95,
        "p99_ms": percentile(&samples,0.99), "peak_ms": samples.last(),
        "average_fps": average_fps,
        "measurement": if capture_frames > 0 { "stationary_visual_stability_gpu_readback_affects_timing" } else { "moving_camera_frame_times" },
        "visual_stability": visual,
        "camera_status_age_p95_ms": percentile(&camera_age_ms,0.95), "lighting_states": lighting_states,
        "renderer": latest, "frame_samples_ms": samples,
    });
    fs::write(&output, serde_json::to_vec_pretty(&report).map_err(err)?).map_err(err)?;
    child.child_mut().kill().map_err(err)?;
    child.child_mut().wait().map_err(err)?;
    println!(
        "{} frames; p95={p95:?} ms; accepted={accepted}; report={}",
        report["frame_count"],
        output.display()
    );
    if accepted {
        Ok(())
    } else {
        Err("real-home replay missed its frame/stability target; see report".into())
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
