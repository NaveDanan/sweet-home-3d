mod cinematic;
mod packaged;
mod replay;

use serde_json::Value;
use sh3d_unreal::WGPU_FALLBACK_EVIDENCE_ENV;
use sh3d_unreal_acceptance::{
    AcceptanceMeasurements, AcceptanceReport, FixtureDescription, GpuController, Metric,
    REPORT_SCHEMA_VERSION, RendererSample, assess_report,
};
use sh3d_viewport_fixture::{
    FIXTURE_NAME, FIXTURE_VERSION, representative_home, write_representative_home,
};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SESSION_PREFIX: &str = "sweet-home-3d-unreal-";

fn main() {
    if let Err(error) = run() {
        eprintln!("sh3d-unreal-acceptance: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments = env::args_os().skip(1).collect::<Vec<_>>();
    let Some(command) = arguments.first().and_then(|value| value.to_str()) else {
        return Err(usage());
    };
    match command {
        "fixture" => {
            let output = flag_path(&arguments[1..], "--output")?;
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            write_representative_home(&output).map_err(|error| error.to_string())?;
            println!("{}", output.display());
            Ok(())
        }
        "run" => run_acceptance(&arguments[1..]),
        "replay" => replay::run(&arguments[1..]),
        "cinematic" => cinematic::run(&arguments[1..]),
        _ => Err(usage()),
    }
}

fn usage() -> String {
    "usage:\n  sh3d-unreal-acceptance fixture --output <fixture.sh3d>\n  sh3d-unreal-acceptance run --app <sh3d-app.exe> --viewer <viewer.exe> --output <report.json> [--fixture <fixture.sh3d>] [--timeout-seconds <seconds>]\n  sh3d-unreal-acceptance replay --snapshot <manifest.json> --camera <camera-state.json> --viewer <viewer.exe> --output <fresh-report.json> [--width 1920 --height 1080 --seconds 15] [--quality interactive|settled] [--camera-motion stationary|yaw] [--capture-frames 30] [--compare-image <reference.png>] [--viewer-log <viewer.log>] [--viewer-arg <argument>]...\n  sh3d-unreal-acceptance cinematic --snapshot <manifest.json> --home <home.sh3d> --viewer <viewer.exe> --output <fresh-photo.png> [--width 1280 --height 720 --quality 1] [--viewer-log <viewer.log>] [--viewer-arg <argument>]...".to_owned()
}

fn run_acceptance(arguments: &[std::ffi::OsString]) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("the packaged Unreal acceptance run is Windows-only".to_owned());
    }
    let app = canonical_file(flag_path(arguments, "--app")?, "app executable")?;
    let viewer = canonical_file(flag_path(arguments, "--viewer")?, "viewer executable")?;
    let output = flag_path(arguments, "--output")?;
    let fixture = optional_flag_path(arguments, "--fixture").unwrap_or_else(|| {
        output
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("unreal-live-viewport-v1.sh3d")
    });
    let timeout = optional_flag_value(arguments, "--timeout-seconds")
        .map(|value| {
            value
                .parse::<u64>()
                .map(Duration::from_secs)
                .map_err(|_| format!("invalid --timeout-seconds value {value:?}"))
        })
        .transpose()?
        .unwrap_or(Duration::from_secs(180));

    if let Some(parent) = fixture.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    write_representative_home(&fixture).map_err(|error| error.to_string())?;
    let fixture = fixture
        .canonicalize()
        .map_err(|error| format!("can't resolve fixture {}: {error}", fixture.display()))?;
    let before = session_directories();
    let fallback_evidence = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("wgpu-fallback-{}.json", std::process::id()));
    let _ = fs::remove_file(&fallback_evidence);
    let mut child = ChildGuard::new(
        Command::new(&app)
            .arg(&fixture)
            .env("SH3D_UNREAL_VIEWER", &viewer)
            .env_remove("SH3D_DISABLE_UNREAL_3D")
            .env(WGPU_FALLBACK_EVIDENCE_ENV, &fallback_evidence)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("can't launch {}: {error}", app.display()))?,
    );

    let deadline = Instant::now() + timeout;
    let (session, mut status) = loop {
        if let Some(exit) = child
            .child_mut()
            .try_wait()
            .map_err(|error| error.to_string())?
        {
            return Err(format!(
                "desktop app exited before renderer readiness: {exit}"
            ));
        }
        if let Some(found) = newest_ready_status(&before)? {
            break found;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "renderer did not report ready within {:.0} seconds",
                timeout.as_secs_f64()
            ));
        }
        thread::sleep(Duration::from_millis(50));
    };
    // Frame telemetry is published after readiness. Give it a short bounded
    // sampling window, then retain the newest valid status file.
    let sample_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < sample_deadline {
        if let Ok(next) = read_json(&session.join("renderer-status.json")) {
            status = next;
        }
        if status
            .get("fps")
            .and_then(Value::as_f64)
            .is_some_and(|fps| fps > 0.0)
        {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let renderer = RendererSample::from_status(&status)?;
    if renderer.protocol_version != 3 {
        return Err(format!(
            "viewer reported protocol {}, expected 3",
            renderer.protocol_version
        ));
    }
    if renderer.renderer != "unreal-engine" || !renderer.ready {
        return Err(format!(
            "unexpected renderer readiness: renderer={:?} ready={}",
            renderer.renderer, renderer.ready
        ));
    }

    let home = representative_home();
    let embedding_state = embedding_state(child.child_mut().id(), &session);
    let wgpu_fallback_ms = measure_wgpu_fallback(
        child.child_mut(),
        &session,
        &fallback_evidence,
        Duration::from_millis(500),
    )?;
    child
        .child_mut()
        .kill()
        .map_err(|error| error.to_string())?;
    child
        .child_mut()
        .wait()
        .map_err(|error| error.to_string())?;

    let benchmark_session = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("packaged-session-{}", std::process::id()));
    let evidence = packaged::run_packaged_benchmark(&viewer, &benchmark_session, timeout)?;
    let mut report = AcceptanceReport {
        schema_version: REPORT_SCHEMA_VERSION,
        generated_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_millis(),
        platform: env::consts::OS.to_owned(),
        app_executable: app.display().to_string(),
        viewer_executable: viewer.display().to_string(),
        session_directory: evidence.session_directory.display().to_string(),
        fixture: FixtureDescription {
            name: FIXTURE_NAME.to_owned(),
            version: FIXTURE_VERSION,
            path: fixture.display().to_string(),
            wall_count: home.walls.len(),
            room_count: home.rooms.len(),
            furniture_count: home.furniture.len(),
            scene_object_count: packaged::SCENE_OBJECT_COUNT,
            visible_triangle_count: packaged::VISIBLE_TRIANGLE_COUNT,
        },
        gpu_controllers: gpu_controllers(),
        renderer: evidence.renderer,
        measurements: AcceptanceMeasurements {
            initial_generation_ready_ms: Metric::available(evidence.initial_ready_ms),
            state_updates: evidence.state_updates,
            geometry_updates: evidence.geometry_updates,
            restart_recovery_ms: Metric::available(evidence.restart_recovery_ms),
            wgpu_fallback_ms: Metric::available(wgpu_fallback_ms),
            embedding_state,
        },
        navigation_frames: Metric::available(evidence.navigation_frames),
        quality_transition: Metric::available(evidence.quality_transition),
        protocol_paths: Metric::available(evidence.protocol_paths),
        cache: Metric::available(evidence.cache),
        automated_workflow_coverage: vec![
            "complete and immutable recovery snapshots".to_owned(),
            "camera, viewport, object, material, light, environment, and geometry updates".to_owned(),
            "coalescing, convergence, disconnect recovery, process restart, and wgpu fallback".to_owned(),
            "project-owned imports, data-only rejection, provenance, quarantine, reversible decisions, portable save/open, and UE-only fallback".to_owned(),
        ],
        target_misses: Vec::new(),
        accepted: false,
    };
    assess_report(&mut report);
    write_report(&output, &report)?;
    println!("{}", output.display());
    if report.accepted {
        Ok(())
    } else {
        Err(format!(
            "acceptance targets missed: {} (report: {})",
            report.target_misses.join("; "),
            output.display()
        ))
    }
}

fn newest_ready_status(before: &BTreeSet<PathBuf>) -> Result<Option<(PathBuf, Value)>, String> {
    let mut sessions = session_directories()
        .into_iter()
        .filter(|path| !before.contains(path))
        .collect::<Vec<_>>();
    sessions.sort_by_key(|path| {
        path.metadata()
            .and_then(|metadata| metadata.modified())
            .unwrap_or(UNIX_EPOCH)
    });
    for session in sessions.into_iter().rev() {
        let Ok(status) = read_json(&session.join("renderer-status.json")) else {
            continue;
        };
        if status.get("ready").and_then(Value::as_bool) == Some(true) {
            return Ok(Some((session, status)));
        }
    }
    Ok(None)
}

fn session_directories() -> BTreeSet<PathBuf> {
    fs::read_dir(env::temp_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(SESSION_PREFIX)
        })
        .map(|entry| entry.path())
        .collect()
}

fn measure_wgpu_fallback(
    app: &mut Child,
    session: &Path,
    evidence_path: &Path,
    budget: Duration,
) -> Result<f64, String> {
    #[cfg(windows)]
    {
        let viewer_process_id = viewer_process_id(session)?.ok_or_else(|| {
            "the viewer process disappeared before fallback measurement".to_owned()
        })?;
        let started = Instant::now();
        let killed = Command::new("taskkill.exe")
            .args(["/PID", &viewer_process_id.to_string(), "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("could not terminate viewer {viewer_process_id}: {error}"))?;
        if !killed.success() {
            return Err(format!(
                "could not terminate viewer {viewer_process_id}: {killed}"
            ));
        }
        loop {
            if let Ok(evidence) = read_json(evidence_path)
                && evidence.get("presentation").and_then(Value::as_str) == Some("wgpu")
            {
                return Ok(started.elapsed().as_secs_f64() * 1_000.0);
            }
            if let Some(exit) = app.try_wait().map_err(|error| error.to_string())? {
                return Err(format!(
                    "desktop app exited instead of presenting wgpu fallback: {exit}"
                ));
            }
            if started.elapsed() >= budget {
                return Err(format!(
                    "desktop app did not expose wgpu fallback within {:.0} ms",
                    budget.as_secs_f64() * 1_000.0
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app, session, evidence_path, budget);
        Err("wgpu fallback measurement is implemented for Windows acceptance runs".to_owned())
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

fn write_report(path: &Path, report: &AcceptanceReport) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(report).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("next.json");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    if path.exists() {
        fs::remove_file(path).map_err(|error| error.to_string())?;
    }
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}

fn gpu_controllers() -> Metric<Vec<GpuController>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let result = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "@(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion) | ConvertTo-Json -Compress",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let output = match result {
            Ok(output) if output.status.success() => output,
            Ok(output) => {
                return Metric::unavailable(format!(
                    "GPU query failed with status {}",
                    output.status
                ));
            }
            Err(error) => return Metric::unavailable(format!("GPU query failed: {error}")),
        };
        let value: Value = match serde_json::from_slice(&output.stdout) {
            Ok(value) => value,
            Err(error) => {
                return Metric::unavailable(format!("GPU query returned invalid JSON: {error}"));
            }
        };
        let controllers = value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| {
                Some(GpuController {
                    name: value.get("Name")?.as_str()?.to_owned(),
                    driver_version: value.get("DriverVersion")?.as_str()?.to_owned(),
                })
            })
            .collect::<Vec<_>>();
        if controllers.is_empty() {
            Metric::unavailable("Windows reported no video controllers")
        } else {
            Metric::available(controllers)
        }
    }
    #[cfg(not(windows))]
    {
        Metric::unavailable("GPU and driver query is implemented for Windows acceptance runs")
    }
}

fn embedding_state(app_process_id: u32, session: &Path) -> Metric<String> {
    #[cfg(windows)]
    {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut observed_viewer = false;
        loop {
            match viewer_process_id(session) {
                Ok(Some(viewer_process_id)) => {
                    observed_viewer = true;
                    if viewer_window_is_embedded(app_process_id, viewer_process_id) {
                        return Metric::available("embedded".to_owned());
                    }
                }
                Ok(None) => {}
                Err(error) => return Metric::unavailable(error),
            }
            if Instant::now() >= deadline {
                return if observed_viewer {
                    Metric::available("detached".to_owned())
                } else {
                    Metric::unavailable("the packaged viewer process could not be identified")
                };
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app_process_id, session);
        Metric::unavailable("window embedding is implemented for Windows acceptance runs")
    }
}

#[cfg(windows)]
fn viewer_process_id(session: &Path) -> Result<Option<u32>, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$session=$args[0]; Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -and $_.CommandLine.Contains('-Sh3dSession=') -and $_.CommandLine.Contains($session) } | Select-Object -First 1 -ExpandProperty ProcessId",
        ])
        .arg(session.as_os_str())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("viewer process query failed: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "viewer process query failed with status {}",
            output.status
        ));
    }
    let value = String::from_utf8_lossy(&output.stdout);
    let value = value.trim();
    if value.is_empty() {
        Ok(None)
    } else {
        value
            .parse::<u32>()
            .map(Some)
            .map_err(|error| format!("viewer process query returned {value:?}: {error}"))
    }
}

#[cfg(windows)]
fn viewer_window_is_embedded(app_process_id: u32, viewer_process_id: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumChildWindows, EnumWindows, GetWindowThreadProcessId},
    };

    struct Search {
        app_process_id: u32,
        viewer_process_id: u32,
        embedded: bool,
    }

    unsafe extern "system" fn inspect_child(window: HWND, parameter: LPARAM) -> i32 {
        let search = unsafe { &mut *(parameter as *mut Search) };
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process_id) };
        if process_id == search.viewer_process_id {
            search.embedded = true;
            return 0;
        }
        1
    }

    unsafe extern "system" fn inspect_app_window(window: HWND, parameter: LPARAM) -> i32 {
        let search = unsafe { &mut *(parameter as *mut Search) };
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut process_id) };
        if process_id == search.app_process_id {
            unsafe { EnumChildWindows(window, Some(inspect_child), parameter) };
        }
        i32::from(!search.embedded)
    }

    let mut search = Search {
        app_process_id,
        viewer_process_id,
        embedded: false,
    };
    unsafe {
        EnumWindows(
            Some(inspect_app_window),
            (&raw mut search).cast::<core::ffi::c_void>() as LPARAM,
        )
    };
    search.embedded
}

fn flag_path(arguments: &[std::ffi::OsString], name: &str) -> Result<PathBuf, String> {
    optional_flag_path(arguments, name).ok_or_else(|| format!("missing {name}\n{}", usage()))
}

fn optional_flag_path(arguments: &[std::ffi::OsString], name: &str) -> Option<PathBuf> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| PathBuf::from(&pair[1]))
}

fn optional_flag_value(arguments: &[std::ffi::OsString], name: &str) -> Option<String> {
    arguments
        .windows(2)
        .find(|pair| pair[0] == name)
        .and_then(|pair| pair[1].to_str().map(ToOwned::to_owned))
}

/// Every value of a repeatable flag, in order.
fn flag_values(arguments: &[std::ffi::OsString], name: &str) -> Vec<std::ffi::OsString> {
    arguments
        .windows(2)
        .filter(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
        .collect()
}

fn canonical_file(path: PathBuf, label: &str) -> Result<PathBuf, String> {
    if !path.is_file() {
        return Err(format!("{label} does not exist: {}", path.display()));
    }
    path.canonicalize()
        .map_err(|error| format!("can't resolve {}: {error}", path.display()))
}

struct ChildGuard(Child);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(child)
    }

    fn child_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
