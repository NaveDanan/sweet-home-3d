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
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraMotion {
    Stationary,
    Yaw,
}

impl CameraMotion {
    fn parse(value: Option<String>, capture_frames: u32) -> Result<Self, String> {
        match value.as_deref() {
            Some("stationary") => Ok(Self::Stationary),
            Some("yaw") => Ok(Self::Yaw),
            None if capture_frames > 0 => Ok(Self::Stationary),
            None => Ok(Self::Yaw),
            _ => Err("--camera-motion must be stationary or yaw".into()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Stationary => "stationary",
            Self::Yaw => "yaw",
        }
    }
}

fn replay_quality(value: Option<String>) -> Result<ViewportQuality, String> {
    match value.as_deref() {
        None | Some("settled") => Ok(ViewportQuality::Settled),
        Some("interactive") => Ok(ViewportQuality::Interactive),
        _ => Err("--quality must be interactive or settled".into()),
    }
}

fn quality_name(quality: ViewportQuality) -> &'static str {
    match quality {
        ViewportQuality::Interactive => "Interactive",
        ViewportQuality::Settled => "Settled",
    }
}

/// Scene lighting must stay present for every observed status. Interactive
/// quality retains hardware hit lighting during gestures. Runtime meshes carry
/// surface-cache cards, but still have no cooked mesh distance fields.
fn has_continuous_lighting(status: &Value, quality: ViewportQuality) -> bool {
    status["lumen_global_illumination"] == true
        && status["lumen_reflections"] == true
        && (quality != ViewportQuality::Interactive
            || (status["hardware_ray_tracing"] == true && status["lumen_hit_lighting"] == true))
}

fn compare_images(reference: &Path, actual: &Path) -> Result<Value, String> {
    let reference = image::open(reference).map_err(err)?.to_rgb8();
    let actual = image::open(actual).map_err(err)?.to_rgb8();
    if reference.dimensions() != actual.dimensions() {
        return Err(format!(
            "comparison image sizes differ: {:?} versus {:?}",
            reference.dimensions(),
            actual.dimensions()
        ));
    }
    let mut absolute_difference = 0_u64;
    let mut changed_pixels = 0_u64;
    for (a, b) in reference.pixels().zip(actual.pixels()) {
        let differences = std::array::from_fn::<_, 3, _>(|i| a[i].abs_diff(b[i]));
        absolute_difference += differences.iter().map(|v| u64::from(*v)).sum::<u64>();
        changed_pixels += u64::from(differences.into_iter().any(|v| v > 32));
    }
    let pixels = u64::from(reference.width()) * u64::from(reference.height());
    Ok(json!({
        "resolution": [reference.width(), reference.height()],
        "mean_absolute_rgb_difference": absolute_difference as f64 / (pixels * 3) as f64,
        "fraction_changing_more_than_32": changed_pixels as f64 / pixels as f64,
    }))
}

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
    let quality = replay_quality(super::optional_flag_value(arguments, "--quality"))?;
    let camera_motion = CameraMotion::parse(
        super::optional_flag_value(arguments, "--camera-motion"),
        capture_frames,
    )?;
    let viewer_arguments = super::flag_values(arguments, "--viewer-arg");
    let viewer_log = super::optional_flag_path(arguments, "--viewer-log");
    let comparison_image = super::optional_flag_path(arguments, "--compare-image");
    let comparison_mean_limit: f64 =
        super::optional_flag_value(arguments, "--max-image-mean-difference")
            .unwrap_or("8".into())
            .parse()
            .map_err(|_| "invalid --max-image-mean-difference")?;
    let comparison_changed_limit: f64 =
        super::optional_flag_value(arguments, "--max-image-changed-fraction")
            .unwrap_or("0.05".into())
            .parse()
            .map_err(|_| "invalid --max-image-changed-fraction")?;
    if capture_frames == 1 || capture_frames > 120 {
        return Err("capture requires 2..120 frames".into());
    }
    if width == 0 || height < 720 || seconds < 3 || seconds > 120 {
        return Err("use a positive width, height >=720, and 3..120 seconds".into());
    }
    if capture_frames > 0 && camera_motion != CameraMotion::Stationary {
        return Err("frame stability capture requires --camera-motion stationary".into());
    }
    if comparison_image.is_some() && capture_frames == 0 {
        return Err("--compare-image requires --capture-frames 2..120".into());
    }
    if !comparison_mean_limit.is_finite()
        || !(0.0..=255.0).contains(&comparison_mean_limit)
        || !comparison_changed_limit.is_finite()
        || !(0.0..=1.0).contains(&comparison_changed_limit)
    {
        return Err("image mean limit must be 0..255 and changed fraction 0..1".into());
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
    let requested_camera_bytes = fs::read(&camera_path).map_err(err)?;
    let mut camera: CameraStateUpdate =
        serde_json::from_slice(&requested_camera_bytes).map_err(err)?;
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
    // Preserve the exact lens/pose used by this run. Camera calibration files
    // may change later; a screenshot cannot recover their previous FOV.
    fs::write(session.join("requested-camera.json"), &requested_camera_bytes).map_err(err)?;
    let session_id = SessionId::random();
    let mut bridge =
        LiveSceneBridge::open(LiveSceneConfig::windows(session_id, session.clone()).map_err(err)?)
            .map_err(err)?;
    bridge.submit_complete(publication).map_err(err)?;
    bridge
        .submit_camera(generation, camera.clone())
        .map_err(err)?;
    let mut command = Command::new(viewer);
    // Editor -game requires the project path before any switches.
    command.args(&viewer_arguments);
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
    if let Some(viewer_log) = &viewer_log {
        command.arg(format!("-abslog={}", viewer_log.display()));
    }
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
                quality,
                visible: true,
                render_suspended: false,
                physical_size: [window_width, window_height],
                internal_size: [width, height],
                convergence_gate: generation,
                cut_walls: Vec::new(),
                hidden_objects: Vec::new(),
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
    let mut quality_states = BTreeSet::new();
    let mut lighting_continuity_met = true;
    let mut camera_age_ms = Vec::<f64>::new();
    let started = Instant::now();
    let mut sent_at = vec![started, started];
    let mut next_frame = started;
    let mut latest = Value::Null;
    while started.elapsed() < Duration::from_secs(seconds) {
        let now = Instant::now();
        if now >= next_frame {
            camera.camera_sequence.0 += 1;
            let angle = if camera_motion == CameraMotion::Stationary {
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
            lighting_continuity_met &= has_continuous_lighting(&s, quality);
            quality_states.insert(s["quality_mode"].as_str().unwrap_or("missing").to_owned());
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
    let image_comparison = comparison_image.as_ref().map(|reference| {
        compare_images(reference, &session.join("visual-last.png"))
            .map(|mut comparison| {
                comparison["reference"] = json!(reference);
                comparison["actual"] = json!(session.join("visual-last.png"));
                comparison["max_mean_absolute_rgb_difference"] = json!(comparison_mean_limit);
                comparison["max_changed_fraction"] = json!(comparison_changed_limit);
                comparison["accepted"] = json!(
                    comparison["mean_absolute_rgb_difference"]
                        .as_f64()
                        .is_some_and(|v| v <= comparison_mean_limit)
                        && comparison["fraction_changing_more_than_32"]
                            .as_f64()
                            .is_some_and(|v| v <= comparison_changed_limit)
                );
                comparison
            })
            .unwrap_or_else(
                |error| json!({"accepted": false, "error": error, "reference": reference}),
            )
    });
    let requested_quality_met =
        quality_states.len() == 1 && quality_states.contains(quality_name(quality));
    let accepted = latest["ready"] == true
        && lighting_states.len() == 1
        && lighting_continuity_met
        && requested_quality_met
        && latest["lumen_global_illumination"] == true
        && latest["lumen_reflections"] == true
        && latest["internal_width"] == width
        && latest["internal_height"] == height
        && image_comparison
            .as_ref()
            .is_none_or(|v| v["accepted"] == true)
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
        "quality": quality_name(quality), "camera_motion": camera_motion.name(),
        "requested_camera_path": camera_path,
        "requested_camera_sha256": Sha256Digest::of(&requested_camera_bytes),
        "initial_camera": original,
        "quality_states": quality_states, "requested_quality_met": requested_quality_met,
        "lighting_continuity_met": lighting_continuity_met,
        "viewer_arguments": viewer_arguments, "viewer_log": viewer_log,
        "measurement": if capture_frames > 0 { "stationary_visual_stability_gpu_readback_affects_timing" } else if camera_motion == CameraMotion::Stationary { "stationary_camera_frame_times" } else { "moving_camera_frame_times" },
        "visual_stability": visual,
        "image_comparison": image_comparison,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_replay_rejects_the_previous_lighting_switch() {
        let status = json!({
            "hardware_ray_tracing": true,
            "lumen_hit_lighting": true,
            "lumen_global_illumination": true,
            "lumen_reflections": true,
        });
        assert!(has_continuous_lighting(
            &status,
            ViewportQuality::Interactive
        ));
        for field in [
            "lumen_global_illumination",
            "lumen_reflections",
            "lumen_hit_lighting",
            "hardware_ray_tracing",
        ] {
            let mut disabled = status.clone();
            disabled[field] = json!(false);
            assert!(
                !has_continuous_lighting(&disabled, ViewportQuality::Interactive),
                "disabled {field}"
            );
        }
        assert!(!has_continuous_lighting(
            &json!({}),
            ViewportQuality::Interactive
        ));
    }

    #[test]
    fn replay_keeps_existing_quality_and_camera_defaults() {
        assert_eq!(replay_quality(None).unwrap(), ViewportQuality::Settled);
        assert_eq!(CameraMotion::parse(None, 0).unwrap(), CameraMotion::Yaw);
        assert_eq!(
            CameraMotion::parse(None, 2).unwrap(),
            CameraMotion::Stationary
        );
        assert!(replay_quality(Some("cinematic".into())).is_err());
        assert!(CameraMotion::parse(Some("orbit".into()), 0).is_err());
    }

    #[test]
    fn image_comparison_detects_lost_room_indirect_light() {
        let directory = tempfile::tempdir().unwrap();
        let reference = directory.path().join("settled.png");
        let actual = directory.path().join("interactive.png");
        // Sunlit pixels stay the same while half the room loses 48 levels of
        // bounced light. A black/white image gate would miss this regression.
        let mut image = image::RgbImage::from_pixel(4, 2, image::Rgb([160, 150, 140]));
        image.save(&reference).unwrap();
        for y in 0..2 {
            for x in 0..2 {
                image.put_pixel(x, y, image::Rgb([112, 102, 92]));
            }
        }
        image.save(&actual).unwrap();
        let comparison = compare_images(&reference, &actual).unwrap();
        assert_eq!(comparison["mean_absolute_rgb_difference"], 24.0);
        assert_eq!(comparison["fraction_changing_more_than_32"], 0.5);
        let same = compare_images(&reference, &reference).unwrap();
        assert_eq!(same["mean_absolute_rgb_difference"], 0.0);
        assert_eq!(same["fraction_changing_more_than_32"], 0.0);
    }

    #[test]
    fn image_comparison_rejects_different_camera_image_sizes() {
        let directory = tempfile::tempdir().unwrap();
        let reference = directory.path().join("settled.png");
        let actual = directory.path().join("interactive.png");
        image::RgbImage::new(2, 2).save(&reference).unwrap();
        image::RgbImage::new(4, 2).save(&actual).unwrap();
        assert!(
            compare_images(&reference, &actual)
                .unwrap_err()
                .contains("sizes differ")
        );
    }
}
