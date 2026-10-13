use sh3d_core::{CameraKind, Home};
use sh3d_photo::PhotoSunSky;
use sh3d_platform::{
    WindowRect, embed_external_process_window, external_process_window_responsive,
};
use sh3d_render::RasterScene;
use sh3d_scene::{FurnitureSceneState, SceneCamera, SceneFurnitureModels, SceneGraph};
use sh3d_unreal::live_ipc::{
    CameraFeedback, CameraFeedbackMode, CameraSequence, CameraStateUpdate, CameraSunState,
    CompleteScenePublication, EnvironmentSequence, FurnitureGeometryProjection, GeometrySequence,
    LightSequence, LiveCameraKind, LiveSceneConfig, LiveSceneEvent, MaterialSequence,
    ModelGeneration, ObjectStateSequence, SessionId, Sha256Digest, ViewportQuality,
    ViewportSequence, ViewportStateUpdate,
};
use sh3d_unreal::live_runtime::{
    LiveResource, LiveViewportDecision, LiveViewportObservation, LiveViewportPolicy,
    PresentationRenderer, UpdateLatencyClass,
};
use sh3d_unreal::{
    PROTOCOL_VERSION, UnrealCameraFeedback, UnrealCameraSnapshot, UnrealEnvironment, UnrealLight,
    UnrealNavigationState, UnrealPeerAdapter, UnrealPeerExit, UnrealPeerLaunch, UnrealPeerProcess,
    UnrealPrintCaptureRequest, UnrealPrintStill, UnrealRendererStatus, WGPU_FALLBACK_EVIDENCE_ENV,
    camera_snapshot, cinematic_tile_pixel_budget, project_live_architecture,
    project_live_environment, project_live_furniture_scene, project_live_lights,
    publish_navigation_state, publish_print_capture_request, read_camera_feedback,
    read_print_capture_result, read_renderer_status, take_print_capture_image,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};
use tempfile::TempDir;

use crate::cinematic_render::CinematicCaptureSession;

type SceneKey = [u64; 7];
type CameraKey = [u32; 21];

const CAMERA_FEEDBACK_ACTIVE_POLL: Duration = Duration::from_millis(8);
const CAMERA_FEEDBACK_IDLE_POLL: Duration = Duration::from_millis(16);
const CAMERA_FEEDBACK_ACTIVE_WINDOW: Duration = Duration::from_millis(250);
// The live channel already coalesces superseded camera states. Do not reduce
// 60 Hz host navigation to the old 20 Hz snapshot-file publication rate.
const CAMERA_STATE_MIN_INTERVAL: Duration = Duration::from_millis(8);
const RENDERER_STATUS_POLL: Duration = Duration::from_millis(50);
// Detailed scene materialization can occupy Unreal's game thread for about ten
// seconds. Treat shorter heartbeat gaps as long frames rather than process death.
const RENDERER_HANG_TIMEOUT: Duration = Duration::from_secs(15);
// The first path-traced frame on a machine blocks the engine while the driver
// compiles its ray tracing pipeline, half a minute on a fast GPU; a photo or
// video capture in flight earns the viewer that much silence.
const CINEMATIC_CAPTURE_HANG_TIMEOUT: Duration = Duration::from_secs(240);
/// Corner radius the embedded renderer's window is clipped to.
///
/// The 3D card is drawn with [`crate::theme::Palette::CARD_RADIUS`] and its
/// content sits one point inside the card border, so the window itself rounds
/// one point tighter.
const EMBEDDED_VIEWPORT_CORNER_RADIUS: f32 = crate::theme::Palette::CARD_RADIUS as f32 - 1.0;

fn write_wgpu_fallback_evidence(path: &Path) -> std::io::Result<()> {
    fs::write(path, br#"{"presentation":"wgpu"}"#)
}
/// Exported generations kept so an incremental update can still be based on the
/// one the viewer acknowledges while newer exports are already in flight.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreal3dStatus {
    Unavailable(String),
    Starting,
    Running {
        embedded: bool,
        renderer: Option<Box<UnrealRendererStatus>>,
        converged: bool,
    },
    Failed(String),
}

#[derive(Clone)]
pub struct Unreal3dFrame {
    pub wall_view: sh3d_render::wall_view::WallViewState,
    pub scene_key: [u64; 7],
    pub scene: Arc<RasterScene>,
    pub graph: Arc<SceneGraph>,
    pub furniture_models: Arc<SceneFurnitureModels>,
    pub furniture_state: Arc<FurnitureSceneState>,
    pub camera: SceneCamera,
    pub sun_sky: Option<PhotoSunSky>,
    pub screen_bounds: WindowRect,
    pub popup_bounds: Vec<WindowRect>,
    pub scale_factor: f32,
    pub visible: bool,
}

/// Public workflow interface for the Live 3D Viewport.
pub type LiveViewportWorkflow = Unreal3dViewport;
/// Input needed to synchronize one requested Model Generation.
pub type LiveViewportFrame = Unreal3dFrame;
/// Observable Live 3D Viewport state.
pub type LiveViewportStatus = Unreal3dStatus;

struct PendingSceneExport {
    key: SceneKey,
    sequence: u64,
    scene: Arc<RasterScene>,
    graph: Arc<SceneGraph>,
    furniture_models: Arc<SceneFurnitureModels>,
    furniture_state: Arc<FurnitureSceneState>,
    prepared: Option<Arc<PreparedLiveScene>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PublishedScene {
    key: SceneKey,
    sequence: u64,
}

#[derive(Default)]
struct SceneExportSchedule {
    desired_key: Option<SceneKey>,
    pending: Option<PendingSceneExport>,
    shutdown: bool,
}

impl SceneExportSchedule {
    fn schedule(&mut self, request: PendingSceneExport) -> bool {
        if self.desired_key == Some(request.key) {
            return false;
        }
        self.desired_key = Some(request.key);
        self.pending = Some(request);
        true
    }

    fn take_pending(&mut self) -> Option<PendingSceneExport> {
        self.pending.take()
    }

    fn accepts(&self, key: SceneKey) -> bool {
        self.desired_key == Some(key)
    }
}

struct SceneExportShared {
    schedule: Mutex<SceneExportSchedule>,
    wake: Condvar,
}

struct SceneExportWorker {
    shared: Arc<SceneExportShared>,
    join: Option<JoinHandle<()>>,
}

#[derive(Clone)]
struct NavigationWriteRequest {
    revision: u64,
    state: UnrealNavigationState,
}

#[derive(Clone, Debug)]
struct BridgeIoError {
    message: String,
    camera_key: Option<CameraKey>,
    scene_key: Option<SceneKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileRevision {
    length: u64,
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
}

#[derive(Default)]
struct BridgeIoState {
    shutdown: bool,
    host_camera_sequence: u64,
    navigation_revision: u64,
    pending_navigation: Option<NavigationWriteRequest>,
    desired_scene_key: Option<SceneKey>,
    desired_scene_export: Option<(SceneKey, u64)>,
    current_scene: Option<PublishedScene>,
    pending_live_scene: Option<CompleteScenePublication>,
    renderer_revision: Option<FileRevision>,
    feedback_revision: Option<FileRevision>,
    renderer_status: Option<UnrealRendererStatus>,
    last_feedback_sequence: u64,
    latest_feedback: Option<UnrealCameraFeedback>,
    clear_renderer_status: bool,
    error: Option<BridgeIoError>,
}

struct BridgeIoShared {
    state: Mutex<BridgeIoState>,
    wake: Condvar,
}

struct BridgeIoWorker {
    shared: Arc<BridgeIoShared>,
    join: Option<JoinHandle<()>>,
}

struct BridgeIoUpdate {
    scene: Option<PublishedScene>,
    live_scene: Option<CompleteScenePublication>,
    renderer: Option<UnrealRendererStatus>,
    renderer_revision: Option<FileRevision>,
    feedback: Option<UnrealCameraFeedback>,
    error: Option<BridgeIoError>,
}

struct LaunchJob {
    receiver: mpsc::Receiver<Result<RunningPeer, String>>,
    join: Option<JoinHandle<()>>,
}

struct LaunchedChild {
    child: Child,
    #[cfg(windows)]
    _job: WindowsProcessJob,
}

impl LaunchedChild {
    fn id(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }

    fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.child.wait()
    }
}

enum RunningPeer {
    Native(LaunchedChild),
    Adapted(Box<dyn UnrealPeerProcess>),
}

impl RunningPeer {
    fn id(&self) -> Option<u32> {
        match self {
            Self::Native(child) => Some(child.id()),
            Self::Adapted(peer) => peer.process_id(),
        }
    }

    fn try_wait(&mut self) -> std::io::Result<Option<UnrealPeerExit>> {
        match self {
            Self::Native(child) => child
                .try_wait()
                .map(|exit| exit.map(|exit| UnrealPeerExit { code: exit.code() })),
            Self::Adapted(peer) => peer.try_wait(),
        }
    }

    fn kill(&mut self) -> std::io::Result<()> {
        match self {
            Self::Native(child) => child.kill(),
            Self::Adapted(peer) => peer.kill(),
        }
    }

    fn wait(&mut self) -> std::io::Result<UnrealPeerExit> {
        match self {
            Self::Native(child) => child
                .wait()
                .map(|exit| UnrealPeerExit { code: exit.code() }),
            Self::Adapted(peer) => peer.wait(),
        }
    }
}

#[cfg(windows)]
struct WindowsProcessJob(isize);

#[cfg(windows)]
impl WindowsProcessJob {
    fn assign(child: &Child) -> std::io::Result<Self> {
        use std::{mem::size_of, os::windows::io::AsRawHandle, ptr};
        use windows_sys::Win32::{
            Foundation::{CloseHandle, HANDLE},
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        };

        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const information).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        let assigned = configured != 0
            && unsafe { AssignProcessToJobObject(handle, child.as_raw_handle() as HANDLE) } != 0;
        if !assigned {
            let error = std::io::Error::last_os_error();
            unsafe {
                CloseHandle(handle);
            }
            return Err(error);
        }
        Ok(Self(handle as isize))
    }
}

#[cfg(windows)]
impl Drop for WindowsProcessJob {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        unsafe {
            CloseHandle(self.0 as _);
        }
    }
}

pub fn apply_camera_feedback(home: &mut Home, feedback: &UnrealCameraFeedback) -> bool {
    if feedback.protocol_version != PROTOCOL_VERSION
        || !feedback.position_cm.iter().all(|value| value.is_finite())
        || !feedback.forward.iter().all(|value| value.is_finite())
        || !feedback.horizontal_field_of_view_degrees.is_finite()
    {
        return false;
    }
    let camera_kind = match feedback.kind.as_str() {
        "top" => CameraKind::Top,
        "observer" => CameraKind::Observer,
        _ => return false,
    };
    let forward = glam::Vec3::new(
        feedback.forward[0],
        feedback.forward[2],
        feedback.forward[1],
    )
    .normalize_or_zero();
    if forward == glam::Vec3::ZERO {
        return false;
    }
    let horizontal_length = glam::Vec2::new(forward.x, forward.z).length();
    let yaw = (-forward.x).atan2(forward.z);
    let pitch = (-forward.y).atan2(horizontal_length);
    let field_of_view = feedback
        .horizontal_field_of_view_degrees
        .to_radians()
        .clamp(20.0f32.to_radians(), 140.0f32.to_radians());
    let position = glam::Vec3::new(
        feedback.position_cm[0],
        feedback.position_cm[2],
        feedback.position_cm[1],
    );
    let camera = match camera_kind {
        CameraKind::Top => &mut home.top_camera,
        CameraKind::Observer => &mut home.observer_camera,
    };
    let changed = home.active_camera != camera_kind
        || (camera.x - position.x).abs() > 0.01
        || (camera.y - position.z).abs() > 0.01
        || (camera.z - position.y).abs() > 0.01
        || angle_distance(camera.yaw, yaw) > 1.0e-5
        || angle_distance(camera.pitch, pitch) > 1.0e-5
        || (camera.field_of_view - field_of_view).abs() > 1.0e-5;
    if changed {
        home.active_camera = camera_kind;
        camera.x = position.x;
        camera.y = position.z;
        camera.z = position.y;
        camera.yaw = yaw;
        camera.pitch = pitch;
        camera.field_of_view = field_of_view;
    }
    changed
}

fn angle_distance(left: f32, right: f32) -> f32 {
    let full_turn = std::f32::consts::TAU;
    ((left - right + std::f32::consts::PI).rem_euclid(full_turn) - std::f32::consts::PI).abs()
}

fn renderer_process_healthy(status: Option<&UnrealRendererStatus>) -> bool {
    status.is_some_and(|renderer| renderer.last_live_rejection.trim().is_empty())
}

fn renderer_hang_confirmed(
    now: Instant,
    heartbeat_at: Option<Instant>,
    renderer_ready: bool,
    renderer_responsive: bool,
    cinematic_capture_in_flight: bool,
) -> bool {
    let tolerance = if cinematic_capture_in_flight {
        CINEMATIC_CAPTURE_HANG_TIMEOUT
    } else {
        RENDERER_HANG_TIMEOUT
    };
    renderer_ready
        && heartbeat_at.is_some_and(|heartbeat| now.duration_since(heartbeat) >= tolerance)
        && !renderer_responsive
}

impl Unreal3dStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Unavailable(reason) => format!("Unreal Engine 5.8 unavailable: {reason}"),
            Self::Starting => "Starting Unreal Engine 5.8 renderer…".to_owned(),
            Self::Running {
                embedded: true,
                renderer: Some(renderer),
                ..
            } if renderer.ready && renderer.renderer == "unreal-engine" => {
                let mut capabilities = Vec::new();
                if renderer.lumen_global_illumination && renderer.lumen_reflections {
                    capabilities.push("Lumen");
                }
                if renderer.nanite {
                    capabilities.push("Nanite");
                }
                if renderer.virtual_shadow_maps {
                    capabilities.push("Virtual Shadow Maps");
                }
                if renderer.megalights {
                    capabilities.push("MegaLights");
                }
                let mut label = format!("{} · {}", renderer.engine_version, renderer.rhi);
                if !capabilities.is_empty() {
                    label.push_str(" · ");
                    label.push_str(&capabilities.join(" · "));
                }
                label
            }
            Self::Running {
                embedded: true,
                renderer: Some(renderer),
                ..
            } if renderer.ready => renderer.message.clone(),
            Self::Running { embedded: true, .. } => {
                "Unreal Engine 5.8 renderer is loading the live scene…".to_owned()
            }
            Self::Running {
                embedded: false, ..
            } => "Unreal Engine 5.8 renderer is opening…".to_owned(),
            Self::Failed(error) => format!("Unreal renderer failed: {error}"),
        }
    }

    pub fn is_embedded(&self) -> bool {
        matches!(self, Self::Running { embedded: true, .. })
    }

    /// True when the peer is healthy and has acknowledged every resource in
    /// the latest requested Model Generation.
    #[must_use]
    pub fn is_converged(&self) -> bool {
        matches!(
            self,
            Self::Running {
                converged: true,
                ..
            }
        )
    }

    /// True when the peer reports that it can present the Live 3D Viewport.
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        matches!(
            self,
            Self::Running {
                renderer: Some(renderer),
                ..
            } if renderer.ready
        )
    }
}

fn complete_scene_publication(
    sequence: u64,
    scene_key: SceneKey,
    graph: &SceneGraph,
    scene: &RasterScene,
    furniture_models: &SceneFurnitureModels,
    furniture_state: &FurnitureSceneState,
) -> std::io::Result<CompleteScenePublication> {
    let furniture = project_live_furniture_scene(furniture_models, furniture_state)
        .map_err(std::io::Error::other)?;
    let architecture = project_live_architecture(graph, scene).map_err(std::io::Error::other)?;
    assemble_scene_publication(sequence, scene_key, graph, furniture, architecture)
}

fn assemble_scene_publication(
    sequence: u64,
    scene_key: SceneKey,
    graph: &SceneGraph,
    furniture: sh3d_unreal::LiveFurnitureSceneProjection,
    architecture: sh3d_unreal::LiveArchitectureProjection,
) -> std::io::Result<CompleteScenePublication> {
    let (snapshot, compatibility_payload) =
        sh3d_unreal::project_scene_object_protocol_snapshot(sequence, scene_key, graph)?;
    let mut payloads = vec![compatibility_payload];
    payloads.extend(furniture.payloads);
    payloads.extend(architecture.payloads);
    let mut payloads_by_name = BTreeMap::new();
    for payload in payloads {
        match payloads_by_name.get(&payload.logical_name) {
            Some(existing) if existing != &payload => {
                return Err(std::io::Error::other(format!(
                    "live payload identity collision for {}",
                    payload.logical_name
                )));
            }
            Some(_) => {}
            None => {
                payloads_by_name.insert(payload.logical_name.clone(), payload);
            }
        }
    }
    let mut visual_assets_by_id = BTreeMap::new();
    for asset in furniture
        .visual_assets
        .into_iter()
        .chain(architecture.visual_assets)
    {
        match visual_assets_by_id.get(&asset.visual_asset_id) {
            Some(existing) if existing != &asset => {
                return Err(std::io::Error::other(format!(
                    "live Visual Asset identity collision for {}",
                    asset.visual_asset_id
                )));
            }
            Some(_) => {}
            None => {
                visual_assets_by_id.insert(asset.visual_asset_id, asset);
            }
        }
    }
    let mut texture_assets_by_id = BTreeMap::new();
    for asset in furniture
        .texture_assets
        .into_iter()
        .chain(architecture.texture_assets)
    {
        match texture_assets_by_id.get(&asset.texture_asset_id) {
            Some(existing) if existing != &asset => {
                return Err(std::io::Error::other(format!(
                    "live Texture Visual Asset identity collision for {}",
                    asset.texture_asset_id
                )));
            }
            Some(_) => {}
            None => {
                texture_assets_by_id.insert(asset.texture_asset_id, asset);
            }
        }
    }
    let mut material_bindings_by_id = BTreeMap::new();
    for binding in furniture
        .material_bindings
        .into_iter()
        .chain(architecture.material_bindings)
    {
        match material_bindings_by_id.get(&binding.material_binding_id) {
            Some(existing) if existing != &binding => {
                return Err(std::io::Error::other(format!(
                    "live material binding identity collision for {}",
                    binding.material_binding_id
                )));
            }
            Some(_) => {}
            None => {
                material_bindings_by_id.insert(binding.material_binding_id, binding);
            }
        }
    }
    CompleteScenePublication::new_with_materials(
        ModelGeneration(sequence),
        snapshot,
        visual_assets_by_id.into_values().collect(),
        furniture
            .scene_objects
            .into_iter()
            .chain(architecture.scene_objects)
            .collect(),
        furniture.scene_object_groups,
        furniture.interaction,
        texture_assets_by_id.into_values().collect(),
        material_bindings_by_id.into_values().collect(),
        payloads_by_name.into_values().collect(),
    )
    .map_err(std::io::Error::other)
}

struct PreparedLiveScene {
    key: SceneKey,
    graph: Arc<SceneGraph>,
    scene: Arc<RasterScene>,
    models: Arc<SceneFurnitureModels>,
    furniture: sh3d_unreal::LiveFurnitureSceneProjection,
    architecture: sh3d_unreal::LiveArchitectureProjection,
}

impl PreparedLiveScene {
    fn build(
        key: SceneKey,
        graph: Arc<SceneGraph>,
        scene: Arc<RasterScene>,
        models: Arc<SceneFurnitureModels>,
        state: Arc<FurnitureSceneState>,
        previous: Option<Arc<Self>>,
    ) -> Result<Self, String> {
        let furniture = if let Some(previous) = &previous
            && furniture_models_differ_only_in_state(&previous.models, &models)
            && previous.furniture.scene_objects.len() == state.objects.len()
        {
            sh3d_unreal::reproject_live_furniture_state(&models, &state, &previous.furniture)
                .ok_or_else(|| "furniture State Update lost a source identity".to_owned())?
        } else {
            project_live_furniture_scene(&models, &state).map_err(|error| error.to_string())?
        };
        let architecture = if let Some(previous) = &previous
            && (Arc::ptr_eq(&previous.scene, &scene) || previous.scene.as_ref() == scene.as_ref())
            && previous
                .graph
                .nodes_depth_first()
                .into_iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        sh3d_scene::SceneNodeKind::Wall(_)
                            | sh3d_scene::SceneNodeKind::Room(_)
                            | sh3d_scene::SceneNodeKind::Label(_)
                    )
                })
                .eq(graph.nodes_depth_first().into_iter().filter(|node| {
                    matches!(
                        node.kind,
                        sh3d_scene::SceneNodeKind::Wall(_)
                            | sh3d_scene::SceneNodeKind::Room(_)
                            | sh3d_scene::SceneNodeKind::Label(_)
                    )
                })) {
            previous.architecture.clone()
        } else {
            project_live_architecture(&graph, &scene).map_err(|error| error.to_string())?
        };
        Ok(Self {
            key,
            graph,
            scene,
            models,
            furniture,
            architecture,
        })
    }

    fn required_resources(&self) -> BTreeSet<LiveResource> {
        let mut required = BTreeSet::from([
            LiveResource::Camera,
            LiveResource::Environment("ground".to_owned()),
            LiveResource::Environment("sky".to_owned()),
            LiveResource::Environment("ambient_lighting".to_owned()),
            LiveResource::Environment("walls".to_owned()),
            LiveResource::Environment("drawing_mode".to_owned()),
        ]);
        required.extend(
            project_live_lights(&self.graph)
                .into_iter()
                .map(|light| LiveResource::Light(light.light_id)),
        );
        required.extend(
            self.furniture
                .scene_objects
                .iter()
                .chain(&self.architecture.scene_objects)
                .map(|object| LiveResource::SceneObject(object.scene_object_id.clone())),
        );
        required.extend(
            self.furniture
                .visual_assets
                .iter()
                .chain(&self.architecture.visual_assets)
                .map(|asset| LiveResource::VisualAsset(asset.visual_asset_id)),
        );
        required
    }
}

struct LivePreparationJob {
    receiver: mpsc::Receiver<Result<PreparedLiveScene, String>>,
}

impl SceneExportWorker {
    fn spawn(bridge: Arc<BridgeIoShared>) -> Result<Self, std::io::Error> {
        let shared = Arc::new(SceneExportShared {
            schedule: Mutex::new(SceneExportSchedule::default()),
            wake: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("sh3d-unreal-scene-export".to_owned())
            .spawn(move || {
                loop {
                    let request = {
                        let mut schedule = worker_shared.schedule.lock().unwrap();
                        while schedule.pending.is_none() && !schedule.shutdown {
                            schedule = worker_shared.wake.wait(schedule).unwrap();
                        }
                        if schedule.shutdown {
                            break;
                        }
                        schedule.take_pending().expect("pending export was checked")
                    };
                    let key = request.key;
                    let sequence = request.sequence;
                    let result = if let Some(prepared) = &request.prepared {
                        assemble_scene_publication(
                            sequence,
                            key,
                            &request.graph,
                            prepared.furniture.clone(),
                            prepared.architecture.clone(),
                        )
                    } else {
                        complete_scene_publication(
                            sequence,
                            key,
                            &request.graph,
                            &request.scene,
                            &request.furniture_models,
                            &request.furniture_state,
                        )
                    }
                    .map_err(|error| error.to_string());
                    let accepted = worker_shared.schedule.lock().unwrap().accepts(key);
                    if !accepted {
                        continue;
                    }
                    match result {
                        Ok(live_scene) => {
                            bridge.publish_scene(PublishedScene { key, sequence }, live_scene);
                        }
                        Err(error) => {
                            worker_shared.schedule.lock().unwrap().desired_key = None;
                            bridge.finish_scene_export(key, sequence);
                            bridge.report_error(BridgeIoError {
                                message: format!("scene bridge: {error}"),
                                camera_key: None,
                                scene_key: Some(key),
                            });
                        }
                    }
                }
            })?;
        Ok(Self {
            shared,
            join: Some(join),
        })
    }

    fn submit(&self, request: PendingSceneExport, bridge: &BridgeIoShared) -> bool {
        let key = request.key;
        let sequence = request.sequence;
        let mut schedule = self.shared.schedule.lock().unwrap();
        let scheduled = schedule.schedule(request);
        if scheduled {
            bridge.set_desired_scene_export(key, sequence);
            self.shared.wake.notify_one();
        }
        scheduled
    }
}

impl Drop for SceneExportWorker {
    fn drop(&mut self) {
        {
            let mut schedule = self.shared.schedule.lock().unwrap();
            schedule.shutdown = true;
            schedule.pending = None;
        }
        self.shared.wake.notify_one();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl BridgeIoShared {
    fn set_desired_scene_export(&self, key: SceneKey, sequence: u64) {
        let mut state = self.state.lock().unwrap();
        state.desired_scene_key = Some(key);
        state.desired_scene_export = Some((key, sequence));
        self.wake.notify_one();
    }

    fn publish_scene(&self, scene: PublishedScene, live_scene: CompleteScenePublication) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.desired_scene_export != Some((scene.key, scene.sequence)) {
            return false;
        }
        state.desired_scene_export = None;
        state.current_scene = Some(scene);
        state.pending_live_scene = Some(live_scene);
        self.wake.notify_one();
        true
    }

    fn finish_scene_export(&self, key: SceneKey, sequence: u64) {
        let mut state = self.state.lock().unwrap();
        if state.desired_scene_export == Some((key, sequence)) {
            state.desired_scene_export = None;
        }
    }

    fn report_error(&self, error: BridgeIoError) {
        self.state.lock().unwrap().error = Some(error);
        self.wake.notify_one();
    }
}

impl BridgeIoWorker {
    fn spawn(session_path: PathBuf) -> Result<Self, std::io::Error> {
        let shared = Arc::new(BridgeIoShared {
            state: Mutex::new(BridgeIoState::default()),
            wake: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("sh3d-unreal-bridge-io".to_owned())
            .spawn(move || run_bridge_io(worker_shared, session_path))?;
        Ok(Self {
            shared,
            join: Some(join),
        })
    }

    fn observe_host_camera(&self, sequence: u64) {
        self.shared.state.lock().unwrap().host_camera_sequence = sequence;
    }

    fn submit_navigation(&self, state_payload: UnrealNavigationState) {
        let mut state = self.shared.state.lock().unwrap();
        state.navigation_revision = state.navigation_revision.wrapping_add(1).max(1);
        let revision = state.navigation_revision;
        state.pending_navigation = Some(NavigationWriteRequest {
            revision,
            state: state_payload,
        });
        self.shared.wake.notify_one();
    }

    fn clear_renderer_status(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.clear_renderer_status = true;
        state.renderer_status = None;
        state.renderer_revision = None;
        state.feedback_revision = None;
        state.last_feedback_sequence = 0;
        state.latest_feedback = None;
        self.shared.wake.notify_one();
    }

    fn take_update(&self) -> BridgeIoUpdate {
        let mut state = self.shared.state.lock().unwrap();
        BridgeIoUpdate {
            scene: state.current_scene.clone(),
            live_scene: state.pending_live_scene.take(),
            renderer: state.renderer_status.clone(),
            renderer_revision: state.renderer_revision,
            feedback: state.latest_feedback.take(),
            error: state.error.take(),
        }
    }
}

impl Drop for BridgeIoWorker {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().shutdown = true;
        self.shared.wake.notify_one();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run_bridge_io(shared: Arc<BridgeIoShared>, session_path: PathBuf) {
    let mut next_feedback_poll = Instant::now();
    let mut next_status_poll = Instant::now();
    let mut feedback_active_until = Instant::now();
    loop {
        let now = Instant::now();
        let (navigation, clear_status) = {
            let mut state = shared.state.lock().unwrap();
            if state.shutdown {
                break;
            }
            if state.pending_navigation.is_none()
                && !state.clear_renderer_status
                && now < next_feedback_poll
                && now < next_status_poll
            {
                let deadline = next_feedback_poll.min(next_status_poll);
                let timeout = deadline.saturating_duration_since(now);
                let (next_state, _) = shared.wake.wait_timeout(state, timeout).unwrap();
                drop(next_state);
                continue;
            }
            (
                state.pending_navigation.take(),
                std::mem::take(&mut state.clear_renderer_status),
            )
        };

        if clear_status {
            for file in [
                sh3d_unreal::RENDERER_STATUS_FILE,
                sh3d_unreal::CAMERA_FEEDBACK_FILE,
            ] {
                if let Err(error) = fs::remove_file(session_path.join(file))
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    shared.report_error(BridgeIoError {
                        message: format!("renderer state cleanup: {error}"),
                        camera_key: None,
                        scene_key: None,
                    });
                }
            }
        }

        if let Some(request) = navigation {
            let current = shared.state.lock().unwrap().navigation_revision == request.revision;
            if current {
                let _ = publish_navigation_state(&session_path, &request.state);
            }
        }

        let now = Instant::now();
        if now >= next_feedback_poll {
            let changed = poll_camera_feedback(&shared, &session_path);
            if changed {
                feedback_active_until = now + CAMERA_FEEDBACK_ACTIVE_WINDOW;
            }
            next_feedback_poll = now
                + if now < feedback_active_until {
                    CAMERA_FEEDBACK_ACTIVE_POLL
                } else {
                    CAMERA_FEEDBACK_IDLE_POLL
                };
        }
        if now >= next_status_poll {
            poll_renderer_status(&shared, &session_path);
            next_status_poll = now + RENDERER_STATUS_POLL;
        }
    }
}

fn file_revision(path: &Path) -> std::io::Result<FileRevision> {
    let metadata = fs::metadata(path)?;
    Ok(FileRevision {
        length: metadata.len(),
        created: metadata.created().ok(),
        modified: metadata.modified().ok(),
    })
}

fn poll_camera_feedback(shared: &BridgeIoShared, session_path: &Path) -> bool {
    let path = session_path.join(sh3d_unreal::CAMERA_FEEDBACK_FILE);
    let Ok(revision) = file_revision(&path) else {
        return false;
    };
    if shared.state.lock().unwrap().feedback_revision == Some(revision) {
        return false;
    }
    let Ok(feedback) = read_camera_feedback(session_path) else {
        return false;
    };
    let mut state = shared.state.lock().unwrap();
    state.feedback_revision = Some(revision);
    if feedback.protocol_version != PROTOCOL_VERSION
        || feedback.sequence <= state.last_feedback_sequence
    {
        return false;
    }
    state.last_feedback_sequence = feedback.sequence;
    let newest_host_sequence = state.host_camera_sequence;
    if feedback.source_sequence < newest_host_sequence {
        return false;
    }
    state.latest_feedback = Some(feedback);
    true
}

fn poll_renderer_status(shared: &BridgeIoShared, session_path: &Path) {
    let path = session_path.join(sh3d_unreal::RENDERER_STATUS_FILE);
    let Ok(revision) = file_revision(&path) else {
        return;
    };
    if shared.state.lock().unwrap().renderer_revision == Some(revision) {
        return;
    }
    let Ok(status) = read_renderer_status(session_path) else {
        return;
    };
    let mut state = shared.state.lock().unwrap();
    state.renderer_revision = Some(revision);
    if status.protocol_version != PROTOCOL_VERSION {
        state.error = Some(BridgeIoError {
            message: format!(
                "renderer status protocol {} is unsupported; expected {PROTOCOL_VERSION}",
                status.protocol_version
            ),
            camera_key: None,
            scene_key: None,
        });
        state.renderer_status = None;
        return;
    }
    state.renderer_status = Some(status);
}

#[derive(Clone, Debug)]
enum LaunchTarget {
    Packaged(PathBuf),
    Editor {
        executable: PathBuf,
        project: PathBuf,
    },
}

#[derive(Clone)]
enum LaunchSource {
    Native(LaunchTarget),
    Adapted(Arc<dyn UnrealPeerAdapter>),
}

pub struct Unreal3dViewport {
    launch_source: Option<LaunchSource>,
    discovery_error: String,
    session: Option<TempDir>,
    child: Option<RunningPeer>,
    scene_sequence: u64,
    scene_sequence_counter: u64,
    camera_sequence_counter: u64,
    last_camera_submit_at: Option<Instant>,
    last_scene_key: Option<SceneKey>,
    desired_scene_key: Option<SceneKey>,
    last_camera_key: Option<CameraKey>,
    pending_camera_submission: Option<(CameraKey, UnrealCameraSnapshot)>,
    renderer_status: Option<UnrealRendererStatus>,
    renderer_revision: Option<FileRevision>,
    renderer_heartbeat_at: Option<Instant>,
    restart_count: u32,
    next_launch_attempt: Option<Instant>,
    last_camera_feedback_sequence: u64,
    pending_camera_feedback: Option<UnrealCameraFeedback>,
    bridge_io: Option<BridgeIoWorker>,
    scene_export_worker: Option<SceneExportWorker>,
    live_scene_config: Option<LiveSceneConfig>,
    live_scene_bridge: Option<crate::live_bridge_worker::LiveBridgeWorker>,
    live_session_id: Option<SessionId>,
    live_usable_generation: Option<ModelGeneration>,
    live_preparation_job: Option<LivePreparationJob>,
    prepared_live_scene: Option<Arc<PreparedLiveScene>>,
    applied_live_scene: Option<Arc<PreparedLiveScene>>,
    applied_architecture_scene: Option<Arc<PreparedLiveScene>>,
    live_furniture_models: Option<Arc<SceneFurnitureModels>>,
    live_furniture_state: Option<Arc<FurnitureSceneState>>,
    live_architecture_key: Option<SceneKey>,
    live_architecture_graph: Option<Arc<SceneGraph>>,
    live_architecture_scene: Option<Arc<RasterScene>>,
    live_lights: Option<Vec<UnrealLight>>,
    live_environment: Option<UnrealEnvironment>,
    /// Texture content retained by the current bridge publication. Geometry
    /// Updates add to this registry even when a later material stops using it.
    live_texture_asset_ids: BTreeSet<Sha256Digest>,
    object_state_sequence_counter: u64,
    material_sequence_counter: u64,
    light_sequence_counter: u64,
    environment_sequence_counter: u64,
    geometry_sequence_counter: u64,
    live_failure: Option<String>,
    /// Generation whose rejection already triggered one complete republish.
    rejected_generation_recovered: Option<u64>,
    camera_feedback_mode: CameraFeedbackMode,
    launch_job: Option<LaunchJob>,
    navigation_state: Option<(&'static str, &'static str, bool)>,
    info_panel_visible: bool,
    navigation_sequence: u64,
    print_capture_sequence: u64,
    /// Shared with photo and video render threads so every cinematic capture
    /// request of this viewer carries a fresh, increasing sequence.
    cinematic_capture_sequence: Arc<AtomicU64>,
    /// Captures a render thread currently has in flight; while one runs the
    /// viewer may block on its first ray tracing pipeline compile.
    cinematic_captures_in_flight: Arc<AtomicUsize>,
    viewport_sequence: u64,
    last_viewport_state: Option<ViewportStateUpdate>,
    live_policy: LiveViewportPolicy,
    live_decision: LiveViewportDecision,
    convergence_diagnostic: Option<String>,
    diagnosed_generation: Option<ModelGeneration>,
    status: Unreal3dStatus,
}

impl Default for Unreal3dViewport {
    fn default() -> Self {
        let now = Instant::now();
        let mut live_policy = LiveViewportPolicy::new(now);
        let live_decision = live_policy.decision(now);
        let (launch_target, discovery_error) = discover_launch_target();
        let launch_source = launch_target.map(LaunchSource::Native);
        let status = if launch_source.is_some() {
            Unreal3dStatus::Starting
        } else {
            Unreal3dStatus::Unavailable(discovery_error.clone())
        };
        Self {
            launch_source,
            discovery_error,
            session: None,
            child: None,
            scene_sequence: 0,
            scene_sequence_counter: 0,
            camera_sequence_counter: 0,
            last_camera_submit_at: None,
            last_scene_key: None,
            desired_scene_key: None,
            last_camera_key: None,
            pending_camera_submission: None,
            renderer_status: None,
            renderer_revision: None,
            renderer_heartbeat_at: None,
            restart_count: 0,
            next_launch_attempt: None,
            last_camera_feedback_sequence: 0,
            pending_camera_feedback: None,
            bridge_io: None,
            scene_export_worker: None,
            live_scene_config: None,
            live_scene_bridge: None,
            live_session_id: None,
            live_usable_generation: None,
            live_preparation_job: None,
            prepared_live_scene: None,
            applied_live_scene: None,
            applied_architecture_scene: None,
            live_furniture_models: None,
            live_furniture_state: None,
            live_architecture_key: None,
            live_architecture_graph: None,
            live_architecture_scene: None,
            live_lights: None,
            live_environment: None,
            live_texture_asset_ids: BTreeSet::new(),
            object_state_sequence_counter: 0,
            material_sequence_counter: 0,
            light_sequence_counter: 0,
            environment_sequence_counter: 0,
            geometry_sequence_counter: 0,
            live_failure: None,
            rejected_generation_recovered: None,
            camera_feedback_mode: CameraFeedbackMode::EmbeddedHostAuthoritative,
            launch_job: None,
            navigation_state: None,
            info_panel_visible: false,
            navigation_sequence: 0,
            print_capture_sequence: 0,
            cinematic_capture_sequence: Arc::new(AtomicU64::new(0)),
            cinematic_captures_in_flight: Arc::new(AtomicUsize::new(0)),
            viewport_sequence: 0,
            last_viewport_state: None,
            live_policy,
            live_decision,
            convergence_diagnostic: None,
            diagnosed_generation: None,
            status,
        }
    }
}

impl Unreal3dViewport {
    /// Creates an idle viewport with no launch target or background workers.
    /// Replacing a running viewport with this value drops and stops its peer.
    #[must_use]
    pub fn disabled() -> Self {
        let mut viewport = Self::default();
        viewport.launch_source = None;
        viewport.discovery_error = "disabled in preferences".to_owned();
        viewport.status = Unreal3dStatus::Unavailable(viewport.discovery_error.clone());
        viewport
    }

    /// Creates a workflow whose process lifecycle and live scene connection are
    /// both supplied by a peer adapter. Acceptance peers use this to exercise
    /// the same version negotiation and mapped payload path as packaged Unreal.
    #[must_use]
    pub fn with_live_peer(
        peer: Arc<dyn UnrealPeerAdapter>,
        live_scene_config: LiveSceneConfig,
    ) -> Self {
        let mut workflow = Self::default();
        workflow.launch_source = Some(LaunchSource::Adapted(peer));
        workflow.discovery_error.clear();
        workflow.status = Unreal3dStatus::Starting;
        workflow.live_session_id = Some(live_scene_config.session_id);
        workflow.camera_feedback_mode = live_scene_config.camera_feedback_mode;
        workflow.live_scene_config = Some(live_scene_config);
        workflow
    }

    /// Drops the discovered launch target so the desktop raster path runs even
    /// on machines where a packaged viewer is installed. Rendering tests assert
    /// the fallback behaviour and must not depend on the local Unreal install.
    #[doc(hidden)]
    pub fn disable_for_tests(&mut self) {
        self.launch_source = None;
        self.status = Unreal3dStatus::Unavailable("disabled for tests".to_owned());
    }

    pub fn is_configured(&self) -> bool {
        self.launch_source.is_some()
    }

    pub fn status(&self) -> Unreal3dStatus {
        self.status.clone()
    }

    /// Latest renderer-neutral runtime decision. The desktop uses this to keep
    /// wgpu visible until Unreal is safe to present and diagnostics use it to
    /// report convergence, quality, lagging identities, and render suspension.
    #[must_use]
    pub fn runtime_decision(&self) -> &LiveViewportDecision {
        &self.live_decision
    }

    #[must_use]
    pub fn is_presenting_scene(&self, scene_key: [u64; 7]) -> bool {
        self.desired_scene_key == Some(scene_key)
            && self.status.is_embedded()
            && self.status.is_converged()
    }

    /// Current convergence diagnostic, if the requested Model Generation has
    /// exceeded its state- or geometry-update budget.
    #[must_use]
    pub fn convergence_diagnostic(&self) -> Option<&str> {
        self.convergence_diagnostic.as_deref()
    }

    /// Pushes the navigation pad's pointer state to the renderer. The embedded
    /// child window is click-through, so Unreal never sees the pointer: without
    /// this the HUD could never light a control up on hover or press. The file
    /// is rewritten only when the state actually changes, which keeps the
    /// channel to one write per hover transition instead of one per frame.
    pub fn publish_navigation_state(
        &mut self,
        hovered: Option<&'static str>,
        pressed: Option<&'static str>,
    ) {
        let state = (hovered.unwrap_or_default(), pressed.unwrap_or_default(), self.info_panel_visible);
        if self.navigation_state == Some(state) {
            return;
        }
        let Some(bridge) = self.bridge_io.as_ref() else {
            return;
        };
        self.navigation_sequence = self.navigation_sequence.wrapping_add(1).max(1);
        let payload = UnrealNavigationState {
            protocol_version: PROTOCOL_VERSION,
            sequence: self.navigation_sequence,
            hovered: state.0.to_owned(),
            pressed: state.1.to_owned(),
            info_panel_visible: Some(state.2),
        };
        bridge.submit_navigation(payload);
        self.navigation_state = Some(state);
    }

    #[must_use]
    pub const fn info_panel_visible(&self) -> bool {
        self.info_panel_visible
    }

    /// Applies a host info-button press without relying on a mouse event in
    /// the click-through native renderer. Visibility shares the HUD state file.
    pub fn set_info_panel_visible(&mut self, visible: bool) {
        if self.info_panel_visible == visible {
            return;
        }
        self.info_panel_visible = visible;
        let (hovered, pressed, _) = self.navigation_state.unwrap_or(("", "", false));
        self.publish_navigation_state(Some(hovered), Some(pressed));
    }

    /// Why the viewer can't supply the printed 3D page now, or `None` when
    /// [`Self::request_print_still`] can ask it for the view it presents.
    #[must_use]
    pub fn print_still_unavailable_reason(&self) -> Option<&'static str> {
        let renderer = match &self.status {
            Unreal3dStatus::Running {
                embedded: true,
                renderer: Some(renderer),
                ..
            } if self.session.is_some() && self.child.is_some() => renderer,
            _ => return Some("Unreal Engine isn't showing the 3D view"),
        };
        if !renderer.ready {
            Some("Unreal Engine is still loading the 3D view")
        } else if !renderer.print_capture {
            Some("the installed Unreal Engine viewer can't capture its 3D view; package it again")
        } else if renderer.rendering_suspended {
            Some("the Unreal Engine 3D view is hidden")
        } else {
            None
        }
    }

    /// Why the viewer can't render photos and video frames now, or `None`
    /// when [`Self::cinematic_capture_session`] can hand a render thread to it.
    ///
    /// Unlike the printed page, a cinematic capture doesn't need the viewer
    /// to be the presented renderer: it forces its own world rendering for
    /// the duration of the capture.
    #[must_use]
    pub fn cinematic_capture_unavailable_reason(&self) -> Option<&'static str> {
        let renderer = match &self.status {
            Unreal3dStatus::Running {
                renderer: Some(renderer),
                ..
            } if self.session.is_some() && self.child.is_some() => renderer,
            _ => return Some("Unreal Engine isn't running the 3D view"),
        };
        if !renderer.ready {
            Some("Unreal Engine is still loading the 3D view")
        } else if !renderer.cinematic_capture {
            Some("the installed Unreal Engine viewer can't render photos; package it again")
        } else {
            None
        }
    }

    /// What a photo or video render thread needs to drive the viewer's
    /// cinematic capture, or `None` with the reason it can't right now.
    pub fn cinematic_capture_session(&self) -> Result<CinematicCaptureSession, &'static str> {
        if let Some(reason) = self.cinematic_capture_unavailable_reason() {
            return Err(reason);
        }
        let (
            Some(session),
            Unreal3dStatus::Running {
                renderer: Some(renderer),
                ..
            },
        ) = (self.session.as_ref(), &self.status)
        else {
            return Err("Unreal Engine isn't running the 3D view");
        };
        Ok(CinematicCaptureSession {
            session_dir: session.path().to_path_buf(),
            sequencer: Arc::clone(&self.cinematic_capture_sequence),
            captures_in_flight: Arc::clone(&self.cinematic_captures_in_flight),
            viewer_process_id: self.child.as_ref().and_then(RunningPeer::id),
            path_tracing: renderer.path_tracing,
            max_render_pixels: cinematic_tile_pixel_budget(renderer.dedicated_video_memory),
        })
    }

    /// Asks the viewer for one still of what it presents. The answer arrives
    /// through [`Self::poll_print_still`] with the returned sequence.
    pub fn request_print_still(&mut self) -> std::io::Result<u64> {
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| std::io::Error::other("Unreal Engine has no session"))?;
        let sequence = self.print_capture_sequence.wrapping_add(1).max(1);
        publish_print_capture_request(
            session.path(),
            &UnrealPrintCaptureRequest {
                protocol_version: PROTOCOL_VERSION,
                sequence,
            },
        )?;
        self.print_capture_sequence = sequence;
        Ok(sequence)
    }

    /// The viewer's answer to the request `sequence`, or `None` while the
    /// still is still being captured.
    pub fn poll_print_still(&self, sequence: u64) -> Option<std::io::Result<UnrealPrintStill>> {
        let Some(session) = self.session.as_ref() else {
            return Some(Err(std::io::Error::other("Unreal Engine stopped")));
        };
        match read_print_capture_result(session.path()) {
            Ok(result) if result.sequence == sequence => {
                Some(take_print_capture_image(session.path(), &result))
            }
            _ if self.child.is_none() => Some(Err(std::io::Error::other("Unreal Engine stopped"))),
            _ => None,
        }
    }

    /// Marks camera state received from Unreal as the current bridge state.
    /// Without this acknowledgement the next UI frame writes the same pose
    /// back as a new external camera sequence, periodically snapping the live
    /// Unreal drag to an older sample and producing visible jitter.
    pub fn acknowledge_camera_feedback(
        &mut self,
        camera: &SceneCamera,
        sun_sky: Option<&PhotoSunSky>,
    ) {
        self.last_camera_key = Some(camera_key(camera, sun_sky));
    }

    pub fn update(&mut self, frame: Unreal3dFrame) -> Unreal3dStatus {
        let Unreal3dFrame {
            wall_view,
            scene_key,
            scene,
            graph,
            furniture_models,
            furniture_state,
            camera,
            sun_sky,
            screen_bounds,
            popup_bounds,
            scale_factor,
            visible,
        } = frame;
        let now = Instant::now();
        let physical_width = (screen_bounds.width * scale_factor).round().max(1.0) as u32;
        let physical_height = (screen_bounds.height * scale_factor).round().max(1.0) as u32;
        self.live_policy.observe(
            now,
            LiveViewportObservation::panel(visible, physical_width, physical_height),
        );
        let Some(launch_source) = self.launch_source.clone() else {
            self.status = Unreal3dStatus::Unavailable(self.discovery_error.clone());
            return self.status();
        };
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    if let Some(bridge) = self.bridge_io.as_ref() {
                        bridge.clear_renderer_status();
                    }
                    self.last_camera_feedback_sequence = 0;
                    self.pending_camera_feedback = None;
                    self.renderer_status = None;
                    self.renderer_revision = None;
                    self.renderer_heartbeat_at = None;
                    self.live_usable_generation = None;
                    self.live_policy.renderer_disconnected(now);
                    self.schedule_restart();
                    self.status = Unreal3dStatus::Failed(format!(
                        "process exited with {}",
                        exit.code
                            .map_or_else(|| "no status".to_owned(), |code| code.to_string())
                    ));
                    self.child = None;
                    self.live_policy.observe(
                        now,
                        LiveViewportObservation::unreal(false, false, false, false),
                    );
                    self.refresh_live_decision(now);
                    self.record_wgpu_fallback_evidence();
                    return self.status();
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = Unreal3dStatus::Failed(error.to_string());
                    return self.status();
                }
            }
        }
        if let Some(result) = self.poll_launch_job() {
            match result {
                Ok(child) => {
                    self.renderer_status = None;
                    self.renderer_revision = None;
                    self.renderer_heartbeat_at = None;
                    self.live_usable_generation = None;
                    self.child = Some(child);
                    self.next_launch_attempt = None;
                    self.live_failure = None;
                    self.status = Unreal3dStatus::Starting;
                }
                Err(error) => {
                    self.schedule_restart();
                    self.status = Unreal3dStatus::Failed(error);
                    return self.status();
                }
            }
        }
        if let Err(error) = self.ensure_session() {
            self.status = Unreal3dStatus::Failed(error);
            return self.status();
        }
        let bridge_io_error = self.poll_bridge_update();
        let live_scene_error = self.poll_live_scene();
        let bridge_error = bridge_io_error.or(live_scene_error);
        let renderer_ready = self
            .renderer_status
            .as_ref()
            .is_some_and(|renderer| renderer.ready);
        let renderer_responsive = self
            .child
            .as_ref()
            .and_then(RunningPeer::id)
            .is_some_and(external_process_window_responsive);
        if renderer_hang_confirmed(
            now,
            self.renderer_heartbeat_at,
            renderer_ready,
            renderer_responsive,
            self.cinematic_captures_in_flight.load(Ordering::Acquire) > 0,
        ) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
            }
            if let Some(bridge) = self.bridge_io.as_ref() {
                bridge.clear_renderer_status();
            }
            self.renderer_status = None;
            self.renderer_revision = None;
            self.renderer_heartbeat_at = None;
            self.live_usable_generation = None;
            self.live_policy.renderer_disconnected(now);
            self.schedule_restart();
            self.live_policy.observe(
                now,
                LiveViewportObservation::unreal(false, false, false, false),
            );
            self.refresh_live_decision(now);
            self.record_wgpu_fallback_evidence();
            self.status = Unreal3dStatus::Failed(
                "renderer heartbeat missed; returned to wgpu within 500 ms".to_owned(),
            );
            return self.status();
        }
        if let Some(rejection) = self
            .renderer_status
            .as_ref()
            .map(|renderer| renderer.last_live_rejection.trim())
            .filter(|rejection| !rejection.is_empty())
        {
            let error = format!("live scene rejected: {rejection}");
            self.live_failure = Some(error.clone());
            self.status = Unreal3dStatus::Failed(error);
            return self.status();
        }

        let preparation_ready = self.prepare_live_scene(
            scene_key,
            &graph,
            &scene,
            &furniture_models,
            &furniture_state,
        );
        // Retain/coalesce the newest prepared state while the previous native
        // publication is in flight. Falling through to CompleteScene here
        // turns rapid edits (or a slow acknowledgement) into full rebuilds.
        let sync_ready = preparation_ready
            && (self.scene_sequence_counter == 0
                || self.live_usable_generation
                    == Some(ModelGeneration(self.scene_sequence_counter)));
        let needs_scene_sync = sync_ready && self.desired_scene_key != Some(scene_key);
        // Preset, site-clipping, and terrain-presentation changes replace static
        // scenery; the bridge rejects them as Environment State Updates, so route
        // them to a complete publication instead of stalling behind a rejection.
        let surroundings_changed = self.live_environment.as_ref().is_some_and(|previous| {
            previous.requires_geometry_publication(&project_live_environment(&graph))
        });
        let generation_before_sync = self.scene_sequence_counter;
        let terrain_geometry_handled = needs_scene_sync
            && !surroundings_changed
            && self.submit_terrain_object_geometry(
                scene_key,
                &graph,
                &scene,
                &furniture_models,
                &furniture_state,
            );
        let furniture_handled = terrain_geometry_handled
            || (needs_scene_sync
                && !surroundings_changed
                && (self.submit_furniture_transform_state(
                    scene_key,
                    &furniture_models,
                    &furniture_state,
                ) || self.submit_furniture_state_batch(
                    scene_key,
                    &furniture_models,
                    &furniture_state,
                )));
        let material_handled = needs_scene_sync
            && !surroundings_changed
            && !furniture_handled
            && self.submit_material_state(
                scene_key,
                &graph,
                &scene,
                &furniture_models,
                &furniture_state,
            );
        let material_geometry_handled = needs_scene_sync
            && !surroundings_changed
            && !furniture_handled
            && !material_handled
            && self.submit_furniture_material_geometry(
                scene_key,
                &graph,
                &scene,
                &furniture_models,
                &furniture_state,
            );
        let light_handled = sync_ready
            && !furniture_handled
            && !surroundings_changed
            && !material_handled
            && !material_geometry_handled
            && self.submit_light_state(scene_key, &graph);
        let environment_handled = sync_ready
            && !furniture_handled
            && !surroundings_changed
            && !material_handled
            && !material_geometry_handled
            && !light_handled
            && self.submit_environment_state(scene_key, &graph);
        let architecture_geometry_handled = sync_ready
            && !furniture_handled
            && !surroundings_changed
            && !material_handled
            && !material_geometry_handled
            && !light_handled
            && !environment_handled
            && self.submit_architecture_geometry(
                scene_key,
                &graph,
                &scene,
                &furniture_models,
                &furniture_state,
            );
        let unchanged_handled = needs_scene_sync
            && !surroundings_changed
            && !furniture_handled
            && !material_handled
            && !material_geometry_handled
            && !light_handled
            && !environment_handled
            && !architecture_geometry_handled
            && self.accept_unchanged_scene(
                scene_key,
                &graph,
                &scene,
                &furniture_models,
                &furniture_state,
            );
        if needs_scene_sync
            && !furniture_handled
            && !material_handled
            && !material_geometry_handled
            && !light_handled
            && !environment_handled
            && !architecture_geometry_handled
            && !unchanged_handled
        {
            if std::env::var_os("SH3D_FRAME_PROFILE").is_some() {
                eprintln!(
                    "SH3D_FULL_SCENE generation={} surroundings_changed={} state_same={} models_state_only={} members_same={}",
                    self.scene_sequence_counter,
                    surroundings_changed,
                    self.live_furniture_state.as_deref() == Some(furniture_state.as_ref()),
                    self.live_furniture_models
                        .as_deref()
                        .is_some_and(|previous| furniture_models_differ_only_in_state(
                            previous,
                            &furniture_models
                        )),
                    self.live_furniture_state
                        .as_deref()
                        .is_some_and(|previous| same_furniture_scene_members(
                            previous,
                            &furniture_state
                        ))
                );
            }
            self.scene_sequence_counter = self.scene_sequence_counter.wrapping_add(1).max(1);
            let request = PendingSceneExport {
                key: scene_key,
                sequence: self.scene_sequence_counter,
                scene: Arc::clone(&scene),
                graph: Arc::clone(&graph),
                furniture_models: Arc::clone(&furniture_models),
                furniture_state: Arc::clone(&furniture_state),
                prepared: self.prepared_live_scene.clone(),
            };
            let bridge = self
                .bridge_io
                .as_ref()
                .expect("bridge worker was initialized");
            let worker = self
                .scene_export_worker
                .as_ref()
                .expect("scene export worker was initialized");
            if worker.submit(request, &bridge.shared) {
                self.desired_scene_key = Some(scene_key);
                self.live_furniture_models = Some(Arc::clone(&furniture_models));
                self.live_furniture_state = Some(Arc::clone(&furniture_state));
                self.live_architecture_key = Some(scene_key);
                self.live_lights = Some(project_live_lights(&graph));
                self.live_environment = Some(project_live_environment(&graph));
                self.live_architecture_graph = Some(Arc::clone(&graph));
                self.live_architecture_scene = Some(Arc::clone(&scene));
            }
        }

        if preparation_ready && self.desired_scene_key == Some(scene_key) {
            self.applied_live_scene = self.prepared_live_scene.clone();
        }
        // A furniture state update may still require a wall-opening update.
        // Keep the previous architecture until that publication is submitted.
        if preparation_ready && self.live_architecture_key == Some(scene_key) {
            self.applied_architecture_scene = self.prepared_live_scene.clone();
        }
        let camera_key = camera_key(&camera, sun_sky.as_ref());
        let latest_camera_key = self
            .pending_camera_submission
            .as_ref()
            .map(|(key, _)| *key)
            .or(self.last_camera_key);
        if latest_camera_key != Some(camera_key) {
            self.live_policy
                .observe(now, LiveViewportObservation::interaction());
            // Host input observed in this frame wins over feedback sampled from
            // an older camera file just before this update.
            self.pending_camera_feedback = None;
            self.camera_sequence_counter = self.camera_sequence_counter.wrapping_add(1).max(1);
            self.bridge_io
                .as_ref()
                .expect("bridge worker was initialized")
                .observe_host_camera(self.camera_sequence_counter);
            self.pending_camera_submission = Some((
                camera_key,
                camera_snapshot(self.camera_sequence_counter, &camera, sun_sky.as_ref()),
            ));
        }
        if self
            .last_camera_submit_at
            .is_none_or(|submitted| now.duration_since(submitted) >= CAMERA_STATE_MIN_INTERVAL)
            && self.scene_sequence_counter != 0
            && let Some((submitted_key, snapshot)) = self.pending_camera_submission.take()
        {
            let submit_result = self
                .live_scene_bridge
                .as_mut()
                .map_or(Ok(()), |live_scene| {
                    live_scene.submit_camera(
                        ModelGeneration(self.scene_sequence_counter),
                        live_camera_state(&snapshot),
                    )
                });
            match submit_result {
                Ok(()) => {
                    self.last_camera_key = Some(submitted_key);
                    self.last_camera_submit_at = Some(now);
                }
                Err(error) => {
                    self.live_failure = Some(format!("live camera State Update: {error}"));
                    self.pending_camera_submission = Some((submitted_key, snapshot));
                }
            }
        }
        if self.scene_sequence_counter != generation_before_sync {
            let latency_class = if terrain_geometry_handled
                || material_geometry_handled
                || architecture_geometry_handled
                || (needs_scene_sync
                    && !furniture_handled
                    && !material_handled
                    && !light_handled
                    && !environment_handled)
            {
                UpdateLatencyClass::Geometry
            } else {
                UpdateLatencyClass::State
            };
            self.live_policy.observe(
                now,
                LiveViewportObservation::requested(
                    ModelGeneration(self.scene_sequence_counter),
                    self.prepared_live_scene
                        .as_ref()
                        .expect("prepared generation")
                        .required_resources(),
                    latency_class,
                ),
            );
        }
        if let Some(error) = bridge_error {
            self.live_failure = Some(error.clone());
        }

        let launch_due = self
            .next_launch_attempt
            .is_none_or(|deadline| Instant::now() >= deadline);
        if self.child.is_none()
            && self.launch_job.is_none()
            && self.scene_sequence_counter != 0
            && launch_due
        {
            let session_path = self
                .session
                .as_ref()
                .expect("session was initialized")
                .path()
                .to_path_buf();
            if let Err(error) = self.start_launch_job(launch_source, session_path, screen_bounds) {
                self.schedule_restart();
                self.status = Unreal3dStatus::Failed(error);
                return self.status();
            }
            self.status = Unreal3dStatus::Starting;
        }
        if self.child.is_some() {
            let child_process_id = self.child.as_ref().and_then(|child| child.id());
            let renderer_status = self.renderer_status.clone().map(|mut renderer| {
                if self.live_scene_bridge.is_some() {
                    let expected_lights = self.live_lights.as_ref().map(Vec::len);
                    let live_registry_matches = renderer.active_live_publication_generation()
                        == Some(self.scene_sequence_counter)
                        && expected_lights
                            .is_some_and(|count| renderer.stable_light_count as usize == count);
                    renderer.ready &= live_registry_matches;
                }
                renderer
            });
            let camera_matched = renderer_status
                .as_ref()
                .is_some_and(|renderer| renderer.camera_sequence == self.camera_sequence_counter);
            let healthy = renderer_process_healthy(self.renderer_status.as_ref());
            let hardware_ray_tracing = renderer_status
                .as_ref()
                .is_some_and(|renderer| renderer.hardware_ray_tracing);
            let was_visible = visible
                && self.live_decision.presentation == PresentationRenderer::Unreal
                && !self.live_decision.render_suspended;
            let mut embedded_window = child_process_id.is_some_and(|process_id| {
                embed_external_process_window(
                    process_id,
                    screen_bounds,
                    scale_factor,
                    was_visible,
                    EMBEDDED_VIEWPORT_CORNER_RADIUS,
                    &popup_bounds,
                )
            });
            self.live_policy.observe(
                now,
                LiveViewportObservation::unreal(
                    embedded_window,
                    healthy,
                    camera_matched,
                    hardware_ray_tracing,
                ),
            );
            self.refresh_live_decision(now);
            let present_unreal = self.live_decision.presentation == PresentationRenderer::Unreal;
            let should_be_visible =
                visible && present_unreal && !self.live_decision.render_suspended;
            if should_be_visible != was_visible {
                embedded_window = child_process_id.is_some_and(|process_id| {
                    embed_external_process_window(
                        process_id,
                        screen_bounds,
                        scale_factor,
                        should_be_visible,
                        EMBEDDED_VIEWPORT_CORNER_RADIUS,
                        &popup_bounds,
                    )
                });
            }
            let embedded = embedded_window && present_unreal;
            if renderer_status.as_ref().is_some_and(|renderer| {
                renderer.ready
                    && renderer.active_live_publication_generation()
                        == Some(self.scene_sequence_counter)
                    && renderer.camera_sequence == self.camera_sequence_counter
            }) {
                self.restart_count = 0;
            }
            let protocol_converged = renderer_status.as_ref().is_some_and(|renderer| {
                let scene_is_usable = self.live_usable_generation
                    == Some(ModelGeneration(self.scene_sequence_counter));
                renderer.ready
                    && scene_is_usable
                    && renderer.camera_sequence == self.camera_sequence_counter
            });
            let converged = protocol_converged && self.live_decision.converged;
            self.status = Unreal3dStatus::Running {
                embedded,
                renderer: renderer_status.map(Box::new),
                converged,
            };
        }
        if self.child.is_none() {
            self.live_policy.observe(
                now,
                LiveViewportObservation::unreal(false, false, false, false),
            );
            self.refresh_live_decision(now);
        }
        self.submit_live_viewport_state(visible, physical_width, physical_height, wall_view);
        if let Some(error) = self.live_failure.clone() {
            self.status = Unreal3dStatus::Failed(error);
        }
        self.status()
    }

    fn refresh_live_decision(&mut self, now: Instant) {
        self.live_decision = self.live_policy.decision(now);
        let generation = self.live_decision.desired_generation;
        if self.live_decision.mixed_generation_over_budget {
            if self.diagnosed_generation != Some(generation) {
                let diagnostic = format!(
                    "Live 3D Viewport generation {} exceeded its convergence budget; lagging resources: {:?}",
                    generation.0, self.live_decision.lagging
                );
                eprintln!("{diagnostic}");
                self.convergence_diagnostic = Some(diagnostic);
                self.diagnosed_generation = Some(generation);
            }
        } else if self.live_decision.converged || self.diagnosed_generation != Some(generation) {
            self.convergence_diagnostic = None;
            self.diagnosed_generation = None;
        }
    }

    fn record_wgpu_fallback_evidence(&self) {
        if self.live_decision.presentation != PresentationRenderer::Wgpu {
            return;
        }
        let Some(path) = std::env::var_os(WGPU_FALLBACK_EVIDENCE_ENV) else {
            return;
        };
        let _ = write_wgpu_fallback_evidence(Path::new(&path));
    }

    pub fn take_camera_feedback(&mut self) -> Option<UnrealCameraFeedback> {
        if self.live_scene_bridge.is_some()
            && self.camera_feedback_mode == CameraFeedbackMode::EmbeddedHostAuthoritative
        {
            self.pending_camera_feedback = None;
            return None;
        }
        self.pending_camera_feedback.take()
    }

    /// Flush the last coalesced camera sample even after a short gesture ends.
    pub fn pending_camera_repaint_delay(&self) -> Option<Duration> {
        self.pending_camera_submission.as_ref()?;
        Some(self.last_camera_submit_at.map_or(Duration::ZERO, |last| {
            CAMERA_STATE_MIN_INTERVAL.saturating_sub(last.elapsed())
        }))
    }

    fn submit_live_viewport_state(
        &mut self,
        visible: bool,
        physical_width: u32,
        physical_height: u32,
        wall_view: sh3d_render::wall_view::WallViewState,
    ) {
        let generation = self.live_decision.desired_generation;
        if generation == ModelGeneration::ZERO || self.live_scene_bridge.is_none() {
            return;
        }
        let next_sequence = self.viewport_sequence.wrapping_add(1).max(1);
        let update = ViewportStateUpdate {
            viewport_sequence: ViewportSequence(next_sequence),
            quality: match self.live_decision.quality {
                sh3d_unreal::live_runtime::QualityMode::Interactive => ViewportQuality::Interactive,
                sh3d_unreal::live_runtime::QualityMode::Settled => ViewportQuality::Settled,
            },
            visible,
            render_suspended: self.live_decision.render_suspended,
            physical_size: [physical_width, physical_height],
            internal_size: self.live_decision.internal_size,
            convergence_gate: generation,
            cut_walls: wall_view.cut_walls,
            hidden_objects: wall_view.hidden_objects,
        };
        let unchanged = self.last_viewport_state.as_ref().is_some_and(|last| {
            last.quality == update.quality
                && last.visible == update.visible
                && last.render_suspended == update.render_suspended
                && last.physical_size == update.physical_size
                && last.internal_size == update.internal_size
                && last.convergence_gate == update.convergence_gate
                && last.cut_walls == update.cut_walls
                && last.hidden_objects == update.hidden_objects
        });
        if unchanged {
            return;
        }
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("live viewport synchronization checked the bridge");
        match bridge.submit_viewport(generation, update.clone()) {
            Ok(()) => {
                self.viewport_sequence = next_sequence;
                self.last_viewport_state = Some(update);
            }
            Err(error) => {
                self.live_failure = Some(format!("live viewport State Update: {error}"));
            }
        }
    }

    fn prepare_live_scene(
        &mut self,
        key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        models: &Arc<SceneFurnitureModels>,
        state: &Arc<FurnitureSceneState>,
    ) -> bool {
        if self
            .prepared_live_scene
            .as_ref()
            .is_some_and(|prepared| prepared.key == key)
        {
            return true;
        }
        // Live pointer previews change the key every frame. Sending these
        // through the geometry worker can discard every intermediate result
        // until the pointer stops. Shared geometry permits a small synchronous
        // state projection with no mesh traversal or texture work.
        if let Some(previous) = self.applied_live_scene.as_ref()
            && Arc::ptr_eq(&previous.scene, scene)
            && furniture_models_differ_only_in_state(&previous.models, models)
            && previous.furniture.scene_objects.len() == state.objects.len()
        {
            match PreparedLiveScene::build(
                key,
                Arc::clone(graph),
                Arc::clone(scene),
                Arc::clone(models),
                Arc::clone(state),
                Some(Arc::clone(previous)),
            ) {
                Ok(prepared) => {
                    self.prepared_live_scene = Some(Arc::new(prepared));
                    return true;
                }
                Err(error) => {
                    self.live_failure = Some(error);
                    return false;
                }
            }
        }
        if let Some(job) = &self.live_preparation_job {
            match job.receiver.try_recv() {
                Ok(Ok(prepared)) => {
                    self.live_preparation_job = None;
                    if prepared.key == key {
                        self.prepared_live_scene = Some(Arc::new(prepared));
                        return true;
                    }
                }
                Ok(Err(error)) => {
                    self.live_preparation_job = None;
                    self.live_failure = Some(error);
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.live_preparation_job = None;
                }
            }
        }
        let graph = Arc::clone(graph);
        let scene = Arc::clone(scene);
        let models = Arc::clone(models);
        let state = Arc::clone(state);
        let previous = self.applied_live_scene.clone();
        let (sender, receiver) = mpsc::channel();
        match thread::Builder::new()
            .name("sh3d-live-preparation".into())
            .spawn(move || {
                let _ = sender.send(PreparedLiveScene::build(
                    key, graph, scene, models, state, previous,
                ));
            }) {
            Ok(_) => self.live_preparation_job = Some(LivePreparationJob { receiver }),
            Err(error) => self.live_failure = Some(error.to_string()),
        }
        false
    }

    fn prepared_architecture(
        &self,
        current: bool,
    ) -> Result<sh3d_unreal::LiveArchitectureProjection, String> {
        let prepared = if current {
            &self.prepared_live_scene
        } else {
            &self.applied_architecture_scene
        };
        prepared
            .as_ref()
            .map(|prepared| prepared.architecture.clone())
            .ok_or_else(|| "architecture is not prepared".into())
    }

    fn prepared_furniture(
        &self,
        current: bool,
    ) -> Result<sh3d_unreal::LiveFurnitureSceneProjection, String> {
        let prepared = if current {
            &self.prepared_live_scene
        } else {
            &self.applied_live_scene
        };
        prepared
            .as_ref()
            .map(|prepared| prepared.furniture.clone())
            .ok_or_else(|| "furniture is not prepared".into())
    }

    fn prepared_furniture_object(
        &self,
        id: &str,
    ) -> Result<Option<sh3d_unreal::live_ipc::SceneObject>, String> {
        Ok(self.prepared_live_scene.as_ref().and_then(|prepared| {
            prepared
                .furniture
                .scene_objects
                .iter()
                .find(|object| object.scene_object_id == id)
                .cloned()
        }))
    }

    /// Asset refreshes can advance the host cache key without changing a single
    /// rendered object. Adopt that key without publishing another generation.
    fn accept_unchanged_scene(
        &mut self,
        key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        models: &Arc<SceneFurnitureModels>,
        state: &Arc<FurnitureSceneState>,
    ) -> bool {
        let (Some(current), Some(previous), Some(architecture)) = (
            &self.prepared_live_scene,
            &self.applied_live_scene,
            &self.applied_architecture_scene,
        ) else {
            return false;
        };
        if current.furniture != previous.furniture
            || current.architecture != architecture.architecture
            || current.scene != previous.scene
            || self.live_environment.as_ref() != Some(&project_live_environment(graph))
            || self.live_lights.as_ref() != Some(&project_live_lights(graph))
        {
            return false;
        }
        self.desired_scene_key = Some(key);
        self.last_scene_key = Some(key);
        self.live_architecture_key = Some(key);
        self.live_furniture_models = Some(Arc::clone(models));
        self.live_furniture_state = Some(Arc::clone(state));
        self.live_architecture_graph = Some(Arc::clone(graph));
        self.live_architecture_scene = Some(Arc::clone(scene));
        true
    }

    fn submit_material_state(
        &mut self,
        scene_key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        furniture_models: &Arc<SceneFurnitureModels>,
        furniture_state: &Arc<FurnitureSceneState>,
    ) -> bool {
        if self.applied_live_scene.is_none()
            || self.live_scene_bridge.is_none()
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
        {
            return false;
        }

        let previous_architecture = match self.prepared_architecture(false) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("previous material projection: {error}"));
                return true;
            }
        };
        let current_architecture = match self.prepared_architecture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("material projection: {error}"));
                return true;
            }
        };
        let previous_furniture = match self.prepared_furniture(false) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure =
                    Some(format!("previous furniture material projection: {error}"));
                return true;
            }
        };
        let current_furniture = match self.prepared_furniture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("furniture material projection: {error}"));
                return true;
            }
        };

        let same_architecture_structure = previous_architecture.visual_assets
            == current_architecture.visual_assets
            && previous_architecture.scene_objects == current_architecture.scene_objects
            && previous_architecture.migrated_source_ids
                == current_architecture.migrated_source_ids
            && previous_architecture.hidden_scene_object_ids
                == current_architecture.hidden_scene_object_ids;
        let same_furniture_structure = previous_furniture.visual_assets
            == current_furniture.visual_assets
            && previous_furniture.scene_objects == current_furniture.scene_objects
            && previous_furniture.scene_object_groups == current_furniture.scene_object_groups
            && previous_furniture.interaction == current_furniture.interaction
            && previous_furniture.migrated_source_ids == current_furniture.migrated_source_ids;
        let all_textures_are_cached = current_architecture
            .texture_assets
            .iter()
            .chain(&current_furniture.texture_assets)
            .all(|asset| {
                self.live_texture_asset_ids
                    .contains(&asset.texture_asset_id)
            });
        if !same_architecture_structure || !same_furniture_structure || !all_textures_are_cached {
            return false;
        }

        let previous_bindings = previous_furniture
            .material_bindings
            .iter()
            .chain(&previous_architecture.material_bindings)
            .map(|binding| (binding.material_binding_id, binding))
            .collect::<BTreeMap<_, _>>();
        let current_bindings = current_furniture
            .material_bindings
            .iter()
            .chain(&current_architecture.material_bindings)
            .map(|binding| (binding.material_binding_id, binding))
            .collect::<BTreeMap<_, _>>();
        if previous_bindings.len() != current_bindings.len()
            || previous_bindings.iter().any(|(id, previous)| {
                current_bindings.get(id).is_none_or(|current| {
                    previous.scene_object_id != current.scene_object_id
                        || previous.section_index != current.section_index
                        || previous.family != current.family
                })
            })
            || previous_bindings == current_bindings
        {
            return false;
        }

        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_material_sequence = self.material_sequence_counter.wrapping_add(1).max(1);
        let bindings = current_bindings.into_values().cloned().collect::<Vec<_>>();
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("material synchronization checked the bridge");
        if let Err(error) = bridge.submit_materials(
            next_generation,
            MaterialSequence(next_material_sequence),
            bindings,
        ) {
            self.live_failure = Some(format!("live Material State Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.material_sequence_counter = next_material_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_furniture_models = Some(Arc::clone(furniture_models));
        self.live_furniture_state = Some(Arc::clone(furniture_state));
        self.live_architecture_key = Some(scene_key);
        self.live_architecture_graph = Some(Arc::clone(graph));
        self.live_architecture_scene = Some(Arc::clone(scene));
        true
    }

    fn submit_light_state(&mut self, scene_key: SceneKey, graph: &Arc<SceneGraph>) -> bool {
        let current = project_live_lights(graph);
        let Some(previous) = self.live_lights.as_ref() else {
            return false;
        };
        if previous == &current {
            return false;
        }
        if self.live_scene_bridge.is_none()
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
        {
            return false;
        }

        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_light_sequence = self.light_sequence_counter.wrapping_add(1).max(1);
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("light synchronization checked the bridge");
        if let Err(error) = bridge.submit_lights(
            next_generation,
            LightSequence(next_light_sequence),
            current.clone(),
        ) {
            self.live_failure = Some(format!("live light State Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.light_sequence_counter = next_light_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_lights = Some(current);
        true
    }

    fn submit_environment_state(&mut self, scene_key: SceneKey, graph: &Arc<SceneGraph>) -> bool {
        let current = project_live_environment(graph);
        let Some(previous) = self.live_environment.as_ref() else {
            return false;
        };
        if previous == &current {
            return false;
        }
        if self.live_scene_bridge.is_none()
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
        {
            return false;
        }

        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_environment_sequence = self.environment_sequence_counter.wrapping_add(1).max(1);
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("environment synchronization checked the bridge");
        if let Err(error) = bridge.submit_environment(
            next_generation,
            EnvironmentSequence(next_environment_sequence),
            current.clone(),
        ) {
            self.live_failure = Some(format!("live environment State Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.environment_sequence_counter = next_environment_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_environment = Some(current);
        true
    }

    fn submit_furniture_material_geometry(
        &mut self,
        scene_key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        furniture_models: &Arc<SceneFurnitureModels>,
        furniture_state: &Arc<FurnitureSceneState>,
    ) -> bool {
        let (Some(_previous_graph), Some(_previous_scene)) = (
            self.live_architecture_graph.as_deref(),
            self.live_architecture_scene.as_deref(),
        ) else {
            return false;
        };
        let (Some(_previous_models), Some(_previous_state)) = (
            self.live_furniture_models.as_deref(),
            self.live_furniture_state.as_deref(),
        ) else {
            return false;
        };
        if self.live_scene_bridge.is_none()
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
        {
            return false;
        }

        let previous_architecture = match self.prepared_architecture(false) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure =
                    Some(format!("previous furniture Geometry projection: {error}"));
                return true;
            }
        };
        let current_architecture = match self.prepared_architecture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("furniture Geometry projection: {error}"));
                return true;
            }
        };

        let mut previous = match self.prepared_furniture(false) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure =
                    Some(format!("previous furniture Geometry projection: {error}"));
                return true;
            }
        };
        let mut current = match self.prepared_furniture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("furniture Geometry projection: {error}"));
                return true;
            }
        };
        for (furniture, architecture) in [
            (&mut previous, previous_architecture),
            (&mut current, current_architecture),
        ] {
            furniture.scene_objects.extend(architecture.scene_objects);
            furniture.visual_assets.extend(architecture.visual_assets);
            furniture.texture_assets.extend(architecture.texture_assets);
            furniture
                .material_bindings
                .extend(architecture.material_bindings);
            furniture.payloads.extend(architecture.payloads);
            furniture
                .visual_assets
                .sort_by_key(|asset| asset.visual_asset_id);
            furniture
                .visual_assets
                .dedup_by_key(|asset| asset.visual_asset_id);
            furniture
                .texture_assets
                .sort_by_key(|asset| asset.texture_asset_id);
            furniture
                .texture_assets
                .dedup_by_key(|asset| asset.texture_asset_id);
            furniture
                .payloads
                .sort_by(|a, b| a.logical_name.cmp(&b.logical_name));
            furniture
                .payloads
                .dedup_by(|a, b| a.logical_name == b.logical_name);
        }

        let previous_objects = previous
            .scene_objects
            .iter()
            .map(|object| (object.scene_object_id.as_str(), object))
            .collect::<BTreeMap<_, _>>();
        let previous_assets = previous
            .visual_assets
            .iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        let current_assets = current
            .visual_assets
            .iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        let previous_bindings = previous.material_bindings.iter().fold(
            BTreeMap::<&str, Vec<_>>::new(),
            |mut by_object, binding| {
                by_object
                    .entry(binding.scene_object_id.as_str())
                    .or_default()
                    .push(binding);
                by_object
            },
        );
        let current_bindings = current.material_bindings.iter().fold(
            BTreeMap::<&str, Vec<_>>::new(),
            |mut by_object, binding| {
                by_object
                    .entry(binding.scene_object_id.as_str())
                    .or_default()
                    .push(binding);
                by_object
            },
        );

        let mut targets = BTreeSet::new();
        for object in &current.scene_objects {
            let Some(previous_object) = previous_objects.get(object.scene_object_id.as_str())
            else {
                targets.insert(object.scene_object_id.as_str());
                continue;
            };
            if previous_object.transform != object.transform
                || previous_object.visible != object.visible
            {
                targets.insert(object.scene_object_id.as_str());
            }
            let (Some(previous_asset), Some(current_asset)) = (
                previous_assets.get(&previous_object.visual_asset_id),
                current_assets.get(&object.visual_asset_id),
            ) else {
                return false;
            };
            let same_geometry = previous_asset.geometry_revision == current_asset.geometry_revision
                && previous_asset.geometry_file == current_asset.geometry_file
                && previous_asset.sections.len() == current_asset.sections.len()
                && previous_asset
                    .sections
                    .iter()
                    .zip(&current_asset.sections)
                    .all(|(previous, current)| {
                        previous.name == current.name
                            && previous.vertex_count == current.vertex_count
                            && previous.index_count == current.index_count
                            && previous.vertex_byte_offset == current.vertex_byte_offset
                            && previous.index_byte_offset == current.index_byte_offset
                    });
            if !same_geometry {
                targets.insert(object.scene_object_id.as_str());
            }
            if previous_object.visual_asset_id != object.visual_asset_id
                || previous_bindings.get(object.scene_object_id.as_str())
                    != current_bindings.get(object.scene_object_id.as_str())
            {
                targets.insert(object.scene_object_id.as_str());
            }
        }
        let current_object_ids = current
            .scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<BTreeSet<_>>();
        let deleted_scene_object_ids = previous
            .scene_objects
            .iter()
            .filter(|object| !current_object_ids.contains(object.scene_object_id.as_str()))
            .map(|object| object.scene_object_id.clone())
            .collect::<Vec<_>>();
        if targets.is_empty() && deleted_scene_object_ids.is_empty() {
            return false;
        }

        let target_objects = current
            .scene_objects
            .iter()
            .filter(|object| targets.contains(object.scene_object_id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let target_asset_ids = target_objects
            .iter()
            .map(|object| object.visual_asset_id)
            .collect::<BTreeSet<_>>();
        let texture_asset_ids = current
            .texture_assets
            .iter()
            .map(|asset| asset.texture_asset_id)
            .collect::<Vec<_>>();
        let projection = FurnitureGeometryProjection {
            replacement_scene_object_groups: Some(current.scene_object_groups),
            interaction: Some(current.interaction),
            visual_assets: current
                .visual_assets
                .iter()
                .filter(|asset| target_asset_ids.contains(&asset.visual_asset_id))
                .cloned()
                .collect(),
            texture_assets: current.texture_assets,
            scene_objects: target_objects,
            deleted_scene_object_ids,
            material_bindings: current
                .material_bindings
                .into_iter()
                .filter(|binding| targets.contains(binding.scene_object_id.as_str()))
                .collect(),
            payloads: current.payloads,
        };
        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_geometry_sequence = self.geometry_sequence_counter.wrapping_add(1).max(1);
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("furniture Geometry synchronization checked the bridge");
        if let Err(error) = bridge.submit_furniture_geometry(
            next_generation,
            GeometrySequence(next_geometry_sequence),
            projection,
        ) {
            self.live_failure = Some(format!("live furniture Geometry Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.geometry_sequence_counter = next_geometry_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_furniture_models = Some(Arc::clone(furniture_models));
        self.live_furniture_state = Some(Arc::clone(furniture_state));
        self.live_architecture_key = Some(scene_key);
        self.live_architecture_graph = Some(Arc::clone(graph));
        self.live_architecture_scene = Some(Arc::clone(scene));
        self.live_texture_asset_ids.extend(texture_asset_ids);
        true
    }

    /// A terrain edit can move attached furniture and architecture together.
    /// Publish that affected set in one transaction, retaining the other objects.
    fn submit_terrain_object_geometry(
        &mut self,
        key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        models: &Arc<SceneFurnitureModels>,
        state: &Arc<FurnitureSceneState>,
    ) -> bool {
        if graph.environment.terrain_hash.is_none()
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
            || self.live_scene_bridge.is_none()
        {
            return false;
        }
        let (
            Ok(previous_architecture),
            Ok(current_architecture),
            Ok(previous_furniture),
            Ok(current_furniture),
        ) = (
            self.prepared_architecture(false),
            self.prepared_architecture(true),
            self.prepared_furniture(false),
            self.prepared_furniture(true),
        )
        else {
            return false;
        };
        if previous_architecture == current_architecture
            || (previous_furniture.scene_objects == current_furniture.scene_objects
                && previous_furniture.material_bindings == current_furniture.material_bindings)
        {
            return false;
        }
        let previous = previous_architecture
            .scene_objects
            .iter()
            .chain(&previous_furniture.scene_objects)
            .map(|o| (o.scene_object_id.as_str(), o))
            .collect::<BTreeMap<_, _>>();
        let previous_bindings = previous_architecture
            .material_bindings
            .iter()
            .chain(&previous_furniture.material_bindings)
            .map(|b| ((b.scene_object_id.as_str(), b.section_index), b))
            .collect::<BTreeMap<_, _>>();
        let mut objects = current_architecture.scene_objects.clone();
        objects.extend(current_furniture.scene_objects.clone());
        for id in &current_architecture.hidden_scene_object_ids {
            if !objects.iter().any(|o| &o.scene_object_id == id)
                && let Some(old) = previous.get(id.as_str())
            {
                let mut object = (*old).clone();
                object.visible = false;
                objects.push(object);
            }
        }
        let bindings = current_architecture
            .material_bindings
            .iter()
            .chain(&current_furniture.material_bindings)
            .cloned()
            .collect::<Vec<_>>();
        let mut targets = objects
            .iter()
            .filter(|o| previous.get(o.scene_object_id.as_str()).copied() != Some(*o))
            .map(|o| o.scene_object_id.clone())
            .collect::<BTreeSet<_>>();
        for binding in &bindings {
            if previous_bindings
                .get(&(binding.scene_object_id.as_str(), binding.section_index))
                .copied()
                != Some(binding)
            {
                targets.insert(binding.scene_object_id.clone());
            }
        }
        let ids = objects
            .iter()
            .map(|o| o.scene_object_id.as_str())
            .collect::<BTreeSet<_>>();
        let deleted_scene_object_ids = previous
            .keys()
            .filter(|id| !ids.contains(**id))
            .map(|id| (*id).to_owned())
            .collect::<Vec<_>>();
        objects.retain(|o| targets.contains(&o.scene_object_id));
        if objects.is_empty() && deleted_scene_object_ids.is_empty() {
            return false;
        }
        let asset_ids = objects
            .iter()
            .map(|o| o.visual_asset_id)
            .collect::<BTreeSet<_>>();
        let visual_assets = current_architecture
            .visual_assets
            .iter()
            .chain(&current_furniture.visual_assets)
            .filter(|a| asset_ids.contains(&a.visual_asset_id))
            .map(|a| (a.visual_asset_id, a.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect();
        let texture_assets = current_architecture
            .texture_assets
            .iter()
            .chain(&current_furniture.texture_assets)
            .map(|a| (a.texture_asset_id, a.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect::<Vec<_>>();
        let texture_ids = texture_assets
            .iter()
            .map(|a| a.texture_asset_id)
            .collect::<Vec<_>>();
        let payloads = current_architecture
            .payloads
            .iter()
            .chain(&current_furniture.payloads)
            .map(|p| (p.logical_name.clone(), p.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_values()
            .collect();
        let projection = FurnitureGeometryProjection {
            visual_assets,
            texture_assets,
            payloads,
            scene_objects: objects,
            deleted_scene_object_ids,
            material_bindings: bindings
                .into_iter()
                .filter(|b| targets.contains(&b.scene_object_id))
                .collect(),
            replacement_scene_object_groups: Some(current_furniture.scene_object_groups),
            interaction: Some(current_furniture.interaction),
        };
        let generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let sequence = self.geometry_sequence_counter.wrapping_add(1).max(1);
        if let Err(error) = self
            .live_scene_bridge
            .as_mut()
            .unwrap()
            .submit_furniture_geometry(generation, GeometrySequence(sequence), projection)
        {
            self.live_failure = Some(format!("live terrain Geometry Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = generation.0;
        self.geometry_sequence_counter = sequence;
        self.desired_scene_key = Some(key);
        self.live_architecture_key = Some(key);
        self.live_architecture_graph = Some(Arc::clone(graph));
        self.live_architecture_scene = Some(Arc::clone(scene));
        self.live_furniture_models = Some(Arc::clone(models));
        self.live_furniture_state = Some(Arc::clone(state));
        self.live_texture_asset_ids.extend(texture_ids);
        true
    }

    fn submit_architecture_geometry(
        &mut self,
        scene_key: SceneKey,
        graph: &Arc<SceneGraph>,
        scene: &Arc<RasterScene>,
        furniture_models: &Arc<SceneFurnitureModels>,
        furniture_state: &Arc<FurnitureSceneState>,
    ) -> bool {
        if self.live_architecture_key == Some(scene_key) || self.live_scene_bridge.is_none() {
            return false;
        }
        if self.live_furniture_models.as_deref() != Some(furniture_models.as_ref())
            || self.live_furniture_state.as_deref() != Some(furniture_state.as_ref())
        {
            return false;
        }
        let (Some(_previous_graph), Some(_previous_scene)) = (
            self.live_architecture_graph.as_deref(),
            self.live_architecture_scene.as_deref(),
        ) else {
            return false;
        };
        let previous = match self.prepared_architecture(false) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("previous architecture projection: {error}"));
                return true;
            }
        };
        let current = match self.prepared_architecture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("architecture projection: {error}"));
                return true;
            }
        };
        if previous == current {
            self.live_architecture_key = Some(scene_key);
            self.live_architecture_graph = Some(Arc::clone(graph));
            self.live_architecture_scene = Some(Arc::clone(scene));
            return false;
        }

        let current_generation = ModelGeneration(self.scene_sequence_counter);
        if self.live_usable_generation != Some(current_generation) {
            return false;
        }
        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_geometry_sequence = self.geometry_sequence_counter.wrapping_add(1).max(1);
        let texture_asset_ids = current
            .texture_assets
            .iter()
            .map(|asset| asset.texture_asset_id)
            .collect::<Vec<_>>();
        let bridge = self
            .live_scene_bridge
            .as_mut()
            .expect("live architecture synchronization checked the bridge");
        if let Err(error) = bridge.submit_geometry(
            next_generation,
            GeometrySequence(next_geometry_sequence),
            current,
        ) {
            self.live_failure = Some(format!("live architecture Geometry Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.geometry_sequence_counter = next_geometry_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_architecture_key = Some(scene_key);
        self.live_architecture_graph = Some(Arc::clone(graph));
        self.live_architecture_scene = Some(Arc::clone(scene));
        self.live_texture_asset_ids.extend(texture_asset_ids);
        true
    }

    fn submit_furniture_transform_state(
        &mut self,
        scene_key: SceneKey,
        furniture_models: &Arc<SceneFurnitureModels>,
        furniture_state: &Arc<FurnitureSceneState>,
    ) -> bool {
        let Some(previous) = self.live_furniture_models.as_deref() else {
            return false;
        };
        let Some(source_id) = only_furniture_transform_changed(previous, furniture_models) else {
            return false;
        };
        let current_generation = ModelGeneration(self.scene_sequence_counter);
        if self.live_usable_generation != Some(current_generation) {
            return false;
        }
        let projection = match self.prepared_furniture_object(source_id) {
            Ok(Some(projection)) => projection,
            Ok(None) => return false,
            Err(error) => {
                self.live_failure = Some(format!("local furniture projection: {error}"));
                return true;
            }
        };
        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_state_sequence = self.object_state_sequence_counter.wrapping_add(1).max(1);
        let Some(bridge) = self.live_scene_bridge.as_mut() else {
            return false;
        };
        if let Err(error) = bridge.submit_scene_object(
            next_generation,
            ObjectStateSequence(next_state_sequence),
            projection,
        ) {
            self.live_failure = Some(format!("live furniture State Update: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.object_state_sequence_counter = next_state_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_furniture_models = Some(Arc::clone(furniture_models));
        self.live_furniture_state = Some(Arc::clone(furniture_state));
        true
    }

    fn submit_furniture_state_batch(
        &mut self,
        scene_key: SceneKey,
        furniture_models: &Arc<SceneFurnitureModels>,
        furniture_state: &Arc<FurnitureSceneState>,
    ) -> bool {
        let (Some(previous_models), Some(previous_state)) = (
            self.live_furniture_models.as_deref(),
            self.live_furniture_state.as_deref(),
        ) else {
            return false;
        };
        if previous_state.semantic_hash64() == furniture_state.semantic_hash64()
            || !furniture_models_differ_only_in_state(previous_models, furniture_models)
            || !same_furniture_scene_members(previous_state, furniture_state)
            || self.live_usable_generation != Some(ModelGeneration(self.scene_sequence_counter))
        {
            return false;
        }
        let projection = match self.prepared_furniture(true) {
            Ok(projection) => projection,
            Err(error) => {
                self.live_failure = Some(format!("local furniture projection: {error}"));
                return true;
            }
        };
        let next_generation = ModelGeneration(self.scene_sequence_counter.wrapping_add(1).max(1));
        let next_state_sequence = self.object_state_sequence_counter.wrapping_add(1).max(1);
        let Some(bridge) = self.live_scene_bridge.as_mut() else {
            return false;
        };
        if let Err(error) = bridge.submit_scene_objects(
            next_generation,
            ObjectStateSequence(next_state_sequence),
            projection.scene_objects,
            projection.scene_object_groups,
            projection.interaction,
        ) {
            self.live_failure = Some(format!("live furniture State Update batch: {error}"));
            return true;
        }
        self.scene_sequence_counter = next_generation.0;
        self.object_state_sequence_counter = next_state_sequence;
        self.desired_scene_key = Some(scene_key);
        self.live_furniture_models = Some(Arc::clone(furniture_models));
        self.live_furniture_state = Some(Arc::clone(furniture_state));
        true
    }

    fn ensure_session(&mut self) -> Result<(), String> {
        if self.session.is_none() {
            self.session = Some(
                tempfile::Builder::new()
                    .prefix("sweet-home-3d-unreal-")
                    .tempdir()
                    .map_err(|error| error.to_string())?,
            );
        }
        let session_path = self
            .session
            .as_ref()
            .expect("session was initialized")
            .path()
            .to_path_buf();
        if self.live_scene_bridge.is_none()
            && let Some(config) = self.live_scene_config.take()
        {
            self.live_scene_bridge = Some(
                crate::live_bridge_worker::LiveBridgeWorker::open(config)
                    .map_err(|error| format!("can't open Unreal live scene bridge: {error}"))?,
            );
        }
        #[cfg(windows)]
        if self.live_scene_bridge.is_none()
            && matches!(self.launch_source.as_ref(), Some(LaunchSource::Native(_)))
        {
            let live_session = SessionId::random();
            let config = LiveSceneConfig::windows(live_session, session_path.clone())
                .map_err(|error| format!("can't create Unreal live scene bridge: {error}"))?;
            self.live_scene_bridge = Some(
                crate::live_bridge_worker::LiveBridgeWorker::open(config)
                    .map_err(|error| format!("can't open Unreal live scene bridge: {error}"))?,
            );
            self.live_session_id = Some(live_session);
        }
        if self.bridge_io.is_none() {
            self.bridge_io = Some(
                BridgeIoWorker::spawn(session_path.clone())
                    .map_err(|error| format!("can't start Unreal bridge I/O worker: {error}"))?,
            );
            // A new peer starts with a closed native overlay; resend the
            // current host-owned state even when the pointer did not move.
            self.navigation_state = None;
        }
        if self.scene_export_worker.is_none() {
            let bridge = Arc::clone(
                &self
                    .bridge_io
                    .as_ref()
                    .expect("bridge worker was initialized")
                    .shared,
            );
            self.scene_export_worker = Some(
                SceneExportWorker::spawn(bridge)
                    .map_err(|error| format!("can't start Unreal scene bridge worker: {error}"))?,
            );
        }
        Ok(())
    }

    fn note_renderer_status(&mut self, status: UnrealRendererStatus) {
        self.renderer_status = Some(status);
    }

    fn poll_bridge_update(&mut self) -> Option<String> {
        let update = self.bridge_io.as_ref()?.take_update();
        if update.renderer_revision.is_some() && update.renderer_revision != self.renderer_revision
        {
            self.renderer_revision = update.renderer_revision;
            self.renderer_heartbeat_at = Some(Instant::now());
        }
        if let Some(scene) = update.scene {
            self.scene_sequence = scene.sequence;
            self.last_scene_key = Some(scene.key);
        }
        if let Some(live_scene) = update.live_scene
            && let Some(bridge) = self.live_scene_bridge.as_mut()
        {
            let texture_asset_ids = live_scene
                .texture_assets
                .iter()
                .map(|asset| asset.texture_asset_id)
                .collect::<BTreeSet<_>>();
            if let Err(error) = bridge.submit_complete(live_scene) {
                return Some(format!("live scene bridge: {error}"));
            }
            self.live_texture_asset_ids = texture_asset_ids;
        }
        if let Some(status) = update.renderer {
            self.note_renderer_status(status);
        }
        if let Some(feedback) = update.feedback
            && feedback.sequence > self.last_camera_feedback_sequence
        {
            self.last_camera_feedback_sequence = feedback.sequence;
            self.pending_camera_feedback = Some(feedback);
        }
        update.error.map(|error| {
            if error.camera_key == self.last_camera_key {
                self.last_camera_key = None;
            }
            if error.scene_key == self.desired_scene_key {
                self.desired_scene_key = None;
            }
            error.message
        })
    }

    fn poll_live_scene(&mut self) -> Option<String> {
        let bridge = self.live_scene_bridge.as_mut()?;
        for event in bridge.drain_events() {
            match event {
                LiveSceneEvent::GenerationUsable(publication) => {
                    self.live_usable_generation = Some(publication.model_generation);
                    self.live_policy
                        .acknowledge_all(publication.model_generation);
                    self.live_failure = None;
                }
                LiveSceneEvent::Incompatible {
                    host_versions,
                    viewer_versions,
                } => {
                    return Some(format!(
                        "live scene protocol is incompatible: host {host_versions:?}, viewer {viewer_versions:?}"
                    ));
                }
                LiveSceneEvent::Failed(error) => {
                    self.recover_from_rejected_update();
                    return Some(error);
                }
                LiveSceneEvent::RecoveryRequested(_) => {
                    self.live_usable_generation = None;
                }
                LiveSceneEvent::CameraFeedback(feedback) => {
                    self.pending_camera_feedback = Some(unreal_camera_feedback(feedback));
                }
                LiveSceneEvent::Negotiated(_) => {
                    self.live_failure = None;
                }
                LiveSceneEvent::Disconnected => {}
            }
        }
        None
    }

    /// A rejected update leaves the host's generation counter ahead of the
    /// viewer's usable generation, which would block every later sync. Rewind
    /// to the usable generation and drop the incremental mirrors so the next
    /// frame republishes the complete scene. Each generation is retried once
    /// so a persistently invalid scene cannot republish every frame.
    fn recover_from_rejected_update(&mut self) {
        let Some(usable) = self.live_usable_generation else {
            return;
        };
        let rejected = self.scene_sequence_counter;
        if usable.0 >= rejected || self.rejected_generation_recovered == Some(rejected) {
            return;
        }
        self.rejected_generation_recovered = Some(rejected);
        self.scene_sequence_counter = usable.0;
        self.desired_scene_key = None;
        self.live_architecture_key = None;
        self.live_furniture_models = None;
        self.live_furniture_state = None;
        self.live_architecture_graph = None;
        self.live_architecture_scene = None;
        self.live_lights = None;
        self.live_environment = None;
        self.applied_live_scene = None;
        self.applied_architecture_scene = None;
    }

    fn start_launch_job(
        &mut self,
        source: LaunchSource,
        session_path: PathBuf,
        bounds: WindowRect,
    ) -> Result<(), String> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let live_session_id = self.live_session_id;
        let join = thread::Builder::new()
            .name("sh3d-unreal-launch".to_owned())
            .spawn(move || {
                let result = match source {
                    LaunchSource::Native(target) => {
                        launch(&target, &session_path, live_session_id, bounds)
                            .map(RunningPeer::Native)
                    }
                    LaunchSource::Adapted(adapter) => adapter
                        .launch(UnrealPeerLaunch {
                            session_dir: session_path,
                            width: bounds.width.max(1.0).round() as u32,
                            height: bounds.height.max(1.0).round() as u32,
                        })
                        .map(RunningPeer::Adapted),
                };
                let _ = sender.send(result);
            })
            .map_err(|error| format!("can't start Unreal launch worker: {error}"))?;
        self.launch_job = Some(LaunchJob {
            receiver,
            join: Some(join),
        });
        Ok(())
    }

    fn poll_launch_job(&mut self) -> Option<Result<RunningPeer, String>> {
        let job = self.launch_job.as_ref()?;
        match job.receiver.try_recv() {
            Ok(result) => {
                let mut completed = self.launch_job.take().expect("launch job was present");
                if let Some(join) = completed.join.take() {
                    let _ = join.join();
                }
                Some(result)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                let mut completed = self.launch_job.take().expect("launch job was present");
                if let Some(join) = completed.join.take() {
                    let _ = join.join();
                }
                Some(Err("Unreal launch worker disconnected".to_owned()))
            }
        }
    }

    fn schedule_restart(&mut self) {
        self.restart_count = self.restart_count.saturating_add(1);
        let exponent = self.restart_count.saturating_sub(1).min(4);
        let delay_ms = 500u64.saturating_mul(1u64 << exponent);
        self.next_launch_attempt = Some(Instant::now() + Duration::from_millis(delay_ms));
    }
}

impl Drop for Unreal3dViewport {
    fn drop(&mut self) {
        self.scene_export_worker.take();
        self.bridge_io.take();
        if let Some(mut launch) = self.launch_job.take() {
            if let Some(join) = launch.join.take() {
                let _ = join.join();
            }
            if let Ok(Ok(mut child)) = launch.receiver.try_recv() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn discover_launch_target() -> (Option<LaunchTarget>, String) {
    if std::env::var_os("SH3D_DISABLE_UNREAL_3D").is_some() {
        return (None, "disabled by SH3D_DISABLE_UNREAL_3D".to_owned());
    }
    if let Some(path) = std::env::var_os("SH3D_UNREAL_VIEWER").map(PathBuf::from) {
        return if path.is_file() {
            (Some(LaunchTarget::Packaged(path)), String::new())
        } else {
            (
                None,
                "SH3D_UNREAL_VIEWER does not point to a file".to_owned(),
            )
        };
    }
    let project = unreal_project_path();
    // Explicit editor selection must win over an older packaged renderer
    // during visual validation of a newly rebuilt native viewport.
    if let Some(executable) = std::env::var_os("SH3D_UNREAL_EDITOR").map(PathBuf::from) {
        return if executable.is_file() && project.is_file() {
            (Some(LaunchTarget::Editor { executable, project }), String::new())
        } else {
            (None, "SH3D_UNREAL_EDITOR or the .uproject path is invalid".to_owned())
        };
    }
    let project_root = project
        .parent()
        .expect("the Unreal project path always has a parent directory");
    // Launch the real game process whenever a packaged binary is available.
    // The top-level packaged executable is a bootstrapper that may spawn the
    // renderer under a different PID; tracking that PID makes HWND embedding
    // search the wrong process and leaves the renderer in a detached window.
    let renderer_candidates = [
        project_root.join(
            "Saved/StagedBuilds/Windows/SweetHome3DUnreal/Binaries/Win64/SweetHome3DUnreal-Win64-Shipping.exe",
        ),
        project_root.join(
            "Packaged/Windows/SweetHome3DUnreal/Binaries/Win64/SweetHome3DUnreal-Win64-Shipping.exe",
        ),
    ];
    let bootstrapper_candidates = [
        project_root.join("Packaged/Windows/Windows/SweetHome3DUnreal.exe"),
        project_root.join("Packaged/Windows/SweetHome3DUnreal.exe"),
    ];
    if let Some(path) = renderer_candidates
        .into_iter()
        .filter(|path| path.is_file())
        .max_by_key(|path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
        })
    {
        return (Some(LaunchTarget::Packaged(path)), String::new());
    }
    if let Some(path) = bootstrapper_candidates
        .into_iter()
        .filter(|path| path.is_file())
        .max_by_key(|path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
        })
    {
        return (Some(LaunchTarget::Packaged(path)), String::new());
    }
    (
        None,
        "package unreal/SweetHome3DUnreal with UE 5.8 or set SH3D_UNREAL_VIEWER".to_owned(),
    )
}

fn unreal_project_path() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("SH3D_REPRO_UNREAL_PROJECT") {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../unreal/SweetHome3DUnreal/SweetHome3DUnreal.uproject")
}

fn launch(
    target: &LaunchTarget,
    session_path: &Path,
    live_session_id: Option<SessionId>,
    bounds: WindowRect,
) -> Result<LaunchedChild, String> {
    publish_viewer_render_settings();
    let mut command = match target {
        LaunchTarget::Packaged(executable) => Command::new(executable),
        LaunchTarget::Editor {
            executable,
            project,
        } => {
            let mut command = Command::new(executable);
            command.arg(project).arg("-game");
            command
        }
    };
    append_viewer_arguments(&mut command, session_path, live_session_id, bounds);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("can't launch {}: {error}", launch_target_name(target)))?;
    #[cfg(windows)]
    let job = match WindowsProcessJob::assign(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "can't supervise {}: {error}",
                launch_target_name(target)
            ));
        }
    };
    Ok(LaunchedChild {
        child,
        #[cfg(windows)]
        _job: job,
    })
}

fn append_viewer_arguments(
    command: &mut Command,
    session_path: &Path,
    live_session_id: Option<SessionId>,
    bounds: WindowRect,
) {
    command.arg(format!("-Sh3dSession={}", session_path.display()));
    if let Some(live_session_id) = live_session_id {
        command.arg(format!("-Sh3dSessionId={live_session_id}"));
    }
    command
        .arg("-windowed")
        .arg(format!("-ResX={}", bounds.width.round().max(640.0) as u32))
        .arg(format!("-ResY={}", bounds.height.round().max(360.0) as u32))
        .arg("-NoSplash")
        .arg("-NoLoadingScreen");
}

fn launch_target_name(target: &LaunchTarget) -> String {
    match target {
        LaunchTarget::Packaged(path) => path.display().to_string(),
        LaunchTarget::Editor { executable, .. } => executable.display().to_string(),
    }
}

/// Settings the viewer must run with, whatever build of it is installed.
///
/// Runtime home meshes use hardware ray tracing because
/// `BuildFromMeshDescriptions` does not generate mesh distance fields. The
/// viewer attaches runtime Lumen cards for material capture and secondary
/// diffuse bounces. Hit-lighting mode 1 evaluates materials and direct lights
/// at ray hits; it complements those cards rather than replacing their cache.
const VIEWER_RENDER_SETTINGS: &str = "\
; Generated by Sweet Home 3D. Edits are overwritten on the next launch.
[SystemSettings]
r.Lumen.HardwareRayTracing.LightingMode=1
r.Lumen.TraceMeshSDFs=0
r.RayTracing.Culling=0

; The host publishes the home camera's horizontal field of view. Unreal's
; engine default keeps the vertical angle instead, which turns 63 degrees into
; a stretched 95 degrees on 16:9 and worse on wide, short 3D panels.
[/Script/Engine.LocalPlayer]
AspectRatioAxisConstraint=AspectRatio_MaintainXFOV
";

/// Writes those settings into the packaged viewer's user configuration layer.
///
/// A packaged Unreal build keeps its project configuration inside the cooked
/// pak, so the project's `DefaultEngine.ini` only reaches it when the viewer is
/// repackaged. `Saved/Config/<Platform>/Engine.ini` is the writable layer that
/// every packaged build reads on top of the cooked configuration, and
/// `[SystemSettings]` there outranks anything the viewer applies to itself at
/// runtime. Publishing it here means an already installed viewer lights
/// interiors correctly without being rebuilt.
fn publish_viewer_render_settings() {
    let Some(config) = viewer_user_config_path() else {
        return;
    };
    write_viewer_render_settings(&config);
}

fn write_viewer_render_settings(config: &Path) {
    if fs::read_to_string(config).is_ok_and(|current| current == VIEWER_RENDER_SETTINGS) {
        return;
    }
    if let Some(parent) = config.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(config, VIEWER_RENDER_SETTINGS);
}

#[cfg(windows)]
fn viewer_user_config_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("SweetHome3DUnreal")
            .join("Saved")
            .join("Config")
            .join("Windows")
            .join("Engine.ini"),
    )
}

#[cfg(not(windows))]
fn viewer_user_config_path() -> Option<PathBuf> {
    None
}

fn live_camera_state(snapshot: &UnrealCameraSnapshot) -> CameraStateUpdate {
    let sun = snapshot
        .sun_direction
        .zip(snapshot.sun_color_linear)
        .zip(snapshot.daylight)
        .map(|((direction, color_linear), daylight)| CameraSunState {
            direction,
            color_linear,
            daylight,
        });
    CameraStateUpdate {
        camera_sequence: CameraSequence(snapshot.sequence),
        camera_kind: if snapshot.kind == "top" {
            LiveCameraKind::Top
        } else {
            LiveCameraKind::Observer
        },
        position_cm: snapshot.position_cm,
        forward: snapshot.forward,
        up: snapshot.up,
        horizontal_field_of_view_degrees: snapshot.horizontal_field_of_view_degrees,
        projection_offset: snapshot.projection_offset,
        time_epoch_millis: snapshot.time_epoch_millis,
        sun,
    }
}

fn unreal_camera_feedback(feedback: CameraFeedback) -> UnrealCameraFeedback {
    UnrealCameraFeedback {
        protocol_version: PROTOCOL_VERSION,
        sequence: feedback.feedback_sequence.0,
        source_sequence: feedback.source_camera_sequence.0,
        kind: match feedback.camera_kind {
            LiveCameraKind::Top => "top",
            LiveCameraKind::Observer => "observer",
        }
        .to_owned(),
        position_cm: feedback.position_cm,
        forward: feedback.forward,
        up: feedback.up,
        horizontal_field_of_view_degrees: feedback.horizontal_field_of_view_degrees,
    }
}

fn only_furniture_transform_changed<'a>(
    previous: &SceneFurnitureModels,
    current: &'a SceneFurnitureModels,
) -> Option<&'a str> {
    if previous.instances.len() != 1 || current.instances.len() != 1 {
        return None;
    }
    let before = &previous.instances[0];
    let after = &current.instances[0];
    let transform_changed = before.placement != after.placement
        || before.model_to_world != after.model_to_world
        || before.world_bounds != after.world_bounds;
    if !transform_changed || before.source_id != after.source_id {
        return None;
    }
    furniture_models_differ_only_in_state(previous, current).then(|| after.source_id.as_str())
}

fn furniture_models_differ_only_in_state(
    previous: &SceneFurnitureModels,
    current: &SceneFurnitureModels,
) -> bool {
    if previous.instances.len() != current.instances.len()
        || (!Arc::ptr_eq(&previous.assets, &current.assets) && previous.assets != current.assets)
        || (!Arc::ptr_eq(&previous.textures, &current.textures)
            && previous.textures != current.textures)
        || previous.issues != current.issues
        || previous.texture_issues != current.texture_issues
    {
        return false;
    }
    let previous_instances = previous
        .instances
        .iter()
        .map(|instance| (&instance.source_id, instance))
        .collect::<std::collections::BTreeMap<_, _>>();
    current.instances.iter().all(|after| {
        let Some(before) = previous_instances.get(&after.source_id).copied() else {
            return false;
        };
        let mut without_state = after.clone();
        without_state.placement = before.placement;
        without_state.model_to_world = before.model_to_world;
        without_state.world_bounds = before.world_bounds;
        // Authored UVs scale with the mesh; only generated, real-size texture
        // coordinates depend on dimensions and need a geometry publication.
        if !previous.has_size_dependent_texture_coordinates(before) {
            without_state.piece_size_cm = before.piece_size_cm;
        }
        without_state == *before
    })
}

fn same_furniture_scene_members(
    previous: &FurnitureSceneState,
    current: &FurnitureSceneState,
) -> bool {
    previous.objects.len() == current.objects.len()
        && previous
            .objects
            .iter()
            .map(|object| &object.id)
            .collect::<std::collections::BTreeSet<_>>()
            == current.objects.iter().map(|object| &object.id).collect()
}

fn camera_key(camera: &SceneCamera, sun_sky: Option<&PhotoSunSky>) -> CameraKey {
    let matrix = camera.transform.matrix();
    let position = camera.transform.translation_cm;
    let forward = matrix
        .transform_vector3(glam::Vec3::NEG_Z)
        .normalize_or_zero();
    let up = matrix.transform_vector3(glam::Vec3::Y).normalize_or_zero();
    let sun_direction = sun_sky.map_or(glam::Vec3::ZERO, |sun| sun.sun_direction_world);
    let sun_color = sun_sky.map_or(glam::Vec3::ZERO, |sun| sun.sun_color_rgb);
    [
        position.x.to_bits(),
        position.y.to_bits(),
        position.z.to_bits(),
        forward.x.to_bits(),
        forward.y.to_bits(),
        forward.z.to_bits(),
        up.x.to_bits(),
        up.y.to_bits(),
        up.z.to_bits(),
        camera.field_of_view_radians.to_bits(),
        camera.projection_offset[0].to_bits(),
        camera.projection_offset[1].to_bits(),
        (camera.time_epoch_millis as u64 & 0xffff_ffff) as u32,
        ((camera.time_epoch_millis as u64) >> 32) as u32,
        sun_direction.x.to_bits(),
        sun_direction.y.to_bits(),
        sun_direction.z.to_bits(),
        sun_color.x.to_bits(),
        sun_color.y.to_bits(),
        sun_color.z.to_bits(),
        u32::from(sun_sky.is_some_and(|sun| sun.daylight)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cinematic_render::CinematicCaptureGuard;

    #[test]
    fn host_info_visibility_is_published_idempotently_with_navigation_state() {
        let directory = tempfile::tempdir().unwrap();
        let mut viewport = Unreal3dViewport::disabled();
        viewport.bridge_io = Some(BridgeIoWorker::spawn(directory.path().to_path_buf()).unwrap());
        let wait_for = |sequence| {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if let Ok(bytes) = fs::read(directory.path().join(sh3d_unreal::NAVIGATION_STATE_FILE))
                    && let Ok(state) = serde_json::from_slice::<UnrealNavigationState>(&bytes)
                    && state.sequence == sequence
                { break state; }
                assert!(Instant::now() < deadline, "HUD state publication did not reach its real file");
                thread::sleep(Duration::from_millis(5));
            }
        };
        viewport.publish_navigation_state(None, None);
        assert_eq!(wait_for(1).info_panel_visible, Some(false));
        viewport.set_info_panel_visible(true);
        assert_eq!(wait_for(2).info_panel_visible, Some(true));
        viewport.set_info_panel_visible(true);
        assert_eq!(viewport.navigation_sequence, 2, "a repeated state does not emit another toggle");
        viewport.publish_navigation_state(Some("triangle-up"), None);
        let hovered = wait_for(3);
        assert_eq!(hovered.info_panel_visible, Some(true));
        assert_eq!(hovered.hovered, "triangle-up");
        viewport.set_info_panel_visible(false);
        let closed = wait_for(4);
        assert_eq!(closed.info_panel_visible, Some(false));
        assert_eq!(closed.hovered, "triangle-up", "info updates retain navigation hover");
    }

    #[test]
    fn continuous_furniture_previews_prepare_without_waiting_for_release() {
        struct Resolver;
        impl sh3d_scene::ModelContentResolver for Resolver {
            fn resolve_model(&self, _: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
                Ok(sh3d_scene::ResolvedModelContent::new(
                    "chair.obj",
                    b"v -1 -1 0\nv 0 1 0\nv 1 -1 0\nf 1 2 3\n".to_vec(),
                    Default::default(),
                    1,
                ))
            }
        }
        let mut home = Home::default();
        let mut piece = sh3d_core::HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.model = Some(sh3d_core::ContentProperty("chair.obj".into()));
        home.furniture.push(piece);
        let models = Arc::new(sh3d_scene::project_furniture_models(
            &home,
            &Resolver,
            &Default::default(),
        ));
        let graph = Arc::new(SceneGraph::from_home(&home));
        let scene = Arc::new(RasterScene::from_scene(&graph, &models));
        let state = Arc::new(FurnitureSceneState::project(
            &home, &graph, &models, None, false,
        ));
        let initial = Arc::new(
            PreparedLiveScene::build(
                [0; 7],
                Arc::clone(&graph),
                Arc::clone(&scene),
                Arc::clone(&models),
                state,
                None,
            )
            .unwrap(),
        );
        let visual_assets = initial.furniture.visual_assets.clone();
        let mut viewport = Unreal3dViewport::disabled();
        viewport.applied_live_scene = Some(initial);
        for step in 1..=36 {
            home.furniture[0].x += 1.0;
            home.furniture[0].angle += 0.01;
            home.furniture[0].width += 0.5;
            let models = Arc::new(models.with_cached_state(&home));
            let graph = Arc::new(graph.with_furniture_state(&home));
            let state = Arc::new(FurnitureSceneState::project(
                &home, &graph, &models, None, false,
            ));
            assert!(viewport.prepare_live_scene([step; 7], &graph, &scene, &models, &state));
            assert!(viewport.live_preparation_job.is_none());
            let prepared = viewport.prepared_live_scene.as_ref().unwrap();
            assert_eq!(prepared.furniture.visual_assets, visual_assets);
            assert_eq!(
                prepared.furniture.scene_objects[0].transform.translation_cm[0],
                home.furniture[0].x
            );
            let fresh = project_live_furniture_scene(&models, &state).unwrap();
            assert_eq!(
                prepared.furniture, fresh,
                "preview {step} must match a fresh projection"
            );
            viewport.applied_live_scene = viewport.prepared_live_scene.clone();
        }
    }

    #[test]
    fn disabling_unreal_stops_running_and_pending_peers() {
        struct Peer(Arc<Mutex<Vec<&'static str>>>);
        impl UnrealPeerProcess for Peer {
            fn process_id(&self) -> Option<u32> {
                None
            }
            fn try_wait(&mut self) -> std::io::Result<Option<UnrealPeerExit>> {
                Ok(None)
            }
            fn kill(&mut self) -> std::io::Result<()> {
                self.0.lock().unwrap().push("kill");
                Ok(())
            }
            fn wait(&mut self) -> std::io::Result<UnrealPeerExit> {
                self.0.lock().unwrap().push("wait");
                Ok(UnrealPeerExit { code: Some(0) })
            }
        }
        for launching in [false, true] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let peer = RunningPeer::Adapted(Box::new(Peer(Arc::clone(&calls))));
            let mut viewport = Unreal3dViewport::default();
            if launching {
                let (sender, receiver) = mpsc::channel();
                viewport.launch_job = Some(LaunchJob {
                    receiver,
                    join: Some(std::thread::spawn(move || {
                        sender.send(Ok(peer)).unwrap();
                    })),
                });
            } else {
                viewport.child = Some(peer);
            }
            drop(std::mem::replace(
                &mut viewport,
                Unreal3dViewport::disabled(),
            ));
            assert_eq!(*calls.lock().unwrap(), ["kill", "wait"]);
            assert!(!viewport.is_configured());
            assert!(viewport.child.is_none());
            assert!(viewport.launch_job.is_none());
            assert!(viewport.pending_camera_repaint_delay().is_none());
        }
    }

    #[test]
    fn print_stills_come_from_a_presenting_viewer_that_answers_the_request() {
        struct Peer;
        impl UnrealPeerProcess for Peer {
            fn process_id(&self) -> Option<u32> {
                None
            }
            fn try_wait(&mut self) -> std::io::Result<Option<UnrealPeerExit>> {
                Ok(None)
            }
            fn kill(&mut self) -> std::io::Result<()> {
                Ok(())
            }
            fn wait(&mut self) -> std::io::Result<UnrealPeerExit> {
                Ok(UnrealPeerExit { code: Some(0) })
            }
        }
        let presenting = |renderer: &UnrealRendererStatus| Unreal3dStatus::Running {
            embedded: true,
            renderer: Some(Box::new(renderer.clone())),
            converged: true,
        };
        let mut viewport = Unreal3dViewport::disabled();
        assert!(viewport.print_still_unavailable_reason().is_some());
        viewport.session = Some(tempfile::tempdir().unwrap());
        viewport.child = Some(RunningPeer::Adapted(Box::new(Peer)));
        let mut renderer = renderer_status(1, false);
        viewport.status = presenting(&renderer);
        assert!(
            viewport
                .print_still_unavailable_reason()
                .is_some_and(|reason| reason.contains("package it again")),
            "a viewer packaged before print capture can't answer"
        );
        renderer.print_capture = true;
        renderer.rendering_suspended = true;
        viewport.status = presenting(&renderer);
        assert!(viewport.print_still_unavailable_reason().is_some());
        renderer.rendering_suspended = false;
        viewport.status = presenting(&renderer);
        assert_eq!(viewport.print_still_unavailable_reason(), None);

        let sequence = viewport.request_print_still().unwrap();
        let session = viewport.session.as_ref().unwrap().path().to_path_buf();
        let request: UnrealPrintCaptureRequest = serde_json::from_slice(
            &fs::read(session.join(sh3d_unreal::PRINT_CAPTURE_REQUEST_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            request,
            UnrealPrintCaptureRequest {
                protocol_version: PROTOCOL_VERSION,
                sequence,
            }
        );
        assert!(
            viewport.poll_print_still(sequence).is_none(),
            "the request stays pending until the viewer answers it"
        );
        let file = sh3d_unreal::print_capture_file_name(sequence);
        image::RgbaImage::from_pixel(4, 3, image::Rgba([10, 20, 30, 255]))
            .save(session.join(&file))
            .unwrap();
        fs::write(
            session.join(sh3d_unreal::PRINT_CAPTURE_RESULT_FILE),
            serde_json::to_vec(&sh3d_unreal::UnrealPrintCaptureResult {
                protocol_version: PROTOCOL_VERSION,
                sequence,
                file,
                width: 4,
                height: 3,
                error: String::new(),
            })
            .unwrap(),
        )
        .unwrap();
        let still = viewport.poll_print_still(sequence).unwrap().unwrap();
        assert_eq!((still.width, still.height), (4, 3));
        assert_eq!(&still.rgba[..4], &[10, 20, 30, 255]);

        let next = viewport.request_print_still().unwrap();
        assert!(next > sequence);
        assert!(
            viewport.poll_print_still(next).is_none(),
            "an earlier answer never satisfies a newer request"
        );
        viewport.child = None;
        assert!(
            viewport
                .poll_print_still(next)
                .is_some_and(|result| result.is_err()),
            "a stopped viewer fails the pending request"
        );
    }

    #[test]
    fn renderer_hang_requires_the_full_confirmation_window() {
        let heartbeat = Instant::now();
        assert!(!renderer_hang_confirmed(
            heartbeat + RENDERER_HANG_TIMEOUT - Duration::from_millis(1),
            Some(heartbeat),
            true,
            false,
            false,
        ));
        assert!(renderer_hang_confirmed(
            heartbeat + RENDERER_HANG_TIMEOUT,
            Some(heartbeat),
            true,
            false,
            false,
        ));
        assert!(!renderer_hang_confirmed(
            heartbeat + RENDERER_HANG_TIMEOUT,
            Some(heartbeat),
            true,
            true,
            false,
        ));
        // A photo or video capture lets the engine block for its first ray
        // tracing pipeline compile.
        assert!(!renderer_hang_confirmed(
            heartbeat + CINEMATIC_CAPTURE_HANG_TIMEOUT - Duration::from_millis(1),
            Some(heartbeat),
            true,
            false,
            true,
        ));
        assert!(renderer_hang_confirmed(
            heartbeat + CINEMATIC_CAPTURE_HANG_TIMEOUT,
            Some(heartbeat),
            true,
            false,
            true,
        ));
    }

    #[test]
    fn cinematic_captures_in_flight_are_counted_while_their_guards_live() {
        let viewport = Unreal3dViewport::default();
        let counter = Arc::clone(&viewport.cinematic_captures_in_flight);
        let first = CinematicCaptureGuard::new(Arc::clone(&counter));
        let second = CinematicCaptureGuard::new(Arc::clone(&counter));
        assert_eq!(counter.load(Ordering::Acquire), 2);
        drop(first);
        assert_eq!(counter.load(Ordering::Acquire), 1);
        drop(second);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn incrementally_converged_scene_can_release_detailed_asset_loading() {
        let key = [1, 2, 3, 4, 5, 6, 7];
        let mut viewport = Unreal3dViewport::default();
        viewport.desired_scene_key = Some(key);
        viewport.last_scene_key = Some([7, 6, 5, 4, 3, 2, 1]);
        viewport.status = Unreal3dStatus::Running {
            embedded: true,
            renderer: None,
            converged: true,
        };

        assert!(viewport.is_presenting_scene(key));
    }

    #[test]
    fn wgpu_fallback_evidence_is_machine_readable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fallback.json");

        write_wgpu_fallback_evidence(&path).unwrap();

        let evidence: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(evidence["presentation"], "wgpu");
    }
    use sh3d_core::Home;
    use std::fs::File;

    fn load_manual_fixture(path: &Path) -> Home {
        sh3d_io::read_home(File::open(path).expect("fixture opens"))
            .expect("fixture decodes")
            .home
    }

    fn project_manual_fixture(home: &Home) -> (Arc<SceneGraph>, Arc<RasterScene>) {
        let graph = Arc::new(SceneGraph::from_home(home));
        let scene = Arc::new(RasterScene::from_scene(
            &graph,
            &sh3d_scene::SceneFurnitureModels::default(),
        ));
        (graph, scene)
    }

    /// A packaged viewer keeps its project configuration inside the cooked pak,
    /// so an already installed build never sees the project's DefaultEngine.ini.
    /// Publishing the user configuration layer is what makes daylight reach the
    /// interiors without repackaging the viewer.
    #[test]
    fn viewer_render_settings_are_published_before_launch() {
        let temporary = tempfile::tempdir().unwrap();
        let config = temporary
            .path()
            .join("Saved")
            .join("Config")
            .join("Windows")
            .join("Engine.ini");
        write_viewer_render_settings(&config);
        let written = std::fs::read_to_string(&config).unwrap();
        assert!(written.contains("[SystemSettings]"));
        assert!(
            written.contains("r.Lumen.HardwareRayTracing.LightingMode=1"),
            "mode 1 is full hit lighting; mode 2 only fixes reflections and leaves interiors black"
        );
        assert!(!written.contains("LightingMode=2"));
        assert!(
            written.contains(
                "[/Script/Engine.LocalPlayer]\nAspectRatioAxisConstraint=AspectRatio_MaintainXFOV"
            ),
            "the viewer must keep the home camera's horizontal field of view; the engine default keeps the vertical one and stretches wide panels"
        );

        // Rewriting must be a no-op so launching does not churn the file.
        write_viewer_render_settings(&config);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), written);
    }

    #[test]
    fn native_viewer_arguments_identify_the_live_scene_session() {
        let session = tempfile::tempdir().unwrap();
        let live_session = sh3d_unreal::live_ipc::SessionId::from_bytes([0xab; 16]);
        let mut command = Command::new("viewer");

        append_viewer_arguments(
            &mut command,
            session.path(),
            Some(live_session),
            WindowRect::new(0.0, 0.0, 640.0, 360.0),
        );

        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&format!("-Sh3dSession={}", session.path().display())));
        assert!(arguments.contains(&format!("-Sh3dSessionId={live_session}")));
    }

    #[test]
    fn renderer_label_claims_only_reported_capabilities() {
        let renderer = UnrealRendererStatus {
            protocol_version: PROTOCOL_VERSION,
            renderer: "unreal-engine".to_owned(),
            ready: true,
            engine_version: "Unreal Engine 5.8".to_owned(),
            rhi: "D3D12".to_owned(),
            hardware_ray_tracing: true,
            lumen_global_illumination: false,
            lumen_reflections: false,
            nanite: true,
            virtual_shadow_maps: false,
            megalights: false,
            section_count: 1,
            triangle_count: 2,
            scene_sequence: 3,
            camera_sequence: 4,
            needs_full_scene: false,
            rebuilt_groups: 0,
            retained_groups: 0,
            scene_build_micros: 0,
            visual_asset_count: 0,
            scene_object_count: 0,
            stable_light_count: 0,
            active_publication_generation: String::new(),
            active_publication_sha256: String::new(),
            last_live_rejection: String::new(),
            viewport_sequence: String::new(),
            convergence_gate: String::new(),
            quality_mode: String::new(),
            lumen_hit_lighting: false,
            lumen_mode: String::new(),
            physical_width: 0,
            physical_height: 0,
            internal_width: 0,
            internal_height: 0,
            rendering_suspended: false,
            print_capture: false,
            cinematic_capture: false,
            path_tracing: false,
            cinematic_capture_active: false,
            dedicated_video_memory: 0,
            message: "ready".to_owned(),
        };
        let label = Unreal3dStatus::Running {
            embedded: true,
            renderer: Some(Box::new(renderer)),
            converged: true,
        }
        .label();
        assert!(label.contains("Nanite"));
        assert!(!label.contains("Lumen"));
        assert!(!label.contains("MegaLights"));
        assert!(!label.contains("Virtual Shadow Maps"));
    }

    #[test]
    fn project_source_is_checked_in_and_targets_unreal_58() {
        let project = unreal_project_path();
        assert!(project.is_file(), "missing {}", project.display());
        let source = std::fs::read_to_string(project).unwrap();
        assert!(source.contains("\"EngineAssociation\": \"5.8\""));
        assert!(source.contains("\"PCG\""));
        let integration = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/live_viewport.rs"),
        )
        .unwrap();
        assert!(integration.contains(
            "Packaged/Windows/SweetHome3DUnreal/Binaries/Win64/SweetHome3DUnreal-Win64-Shipping.exe"
        ));
    }

    #[test]
    fn packaged_unreal_viewer_is_discovered_beside_the_uproject() {
        if std::env::var_os("SH3D_DISABLE_UNREAL_3D").is_some()
            || std::env::var_os("SH3D_UNREAL_VIEWER").is_some()
        {
            return;
        }
        let project_root = unreal_project_path().parent().unwrap().to_path_buf();
        let expected = [
            project_root.join(
                "Saved/StagedBuilds/Windows/SweetHome3DUnreal/Binaries/Win64/SweetHome3DUnreal-Win64-Shipping.exe",
            ),
            project_root.join(
                "Packaged/Windows/SweetHome3DUnreal/Binaries/Win64/SweetHome3DUnreal-Win64-Shipping.exe",
            ),
        ]
        .into_iter()
        .filter(|path| path.is_file())
        .max_by_key(|path| path.metadata().and_then(|metadata| metadata.modified()).ok())
        .expect("missing staged and packaged Unreal viewers");
        assert!(
            expected.is_file(),
            "missing packaged viewer {}",
            expected.display()
        );
        let (target, error) = discover_launch_target();
        assert!(error.is_empty(), "unexpected discovery error: {error}");
        assert!(matches!(target, Some(LaunchTarget::Packaged(path)) if path == expected));
    }

    #[test]
    fn unreal_camera_fills_the_resizable_embedded_viewport() {
        let root = unreal_project_path().parent().unwrap().to_path_buf();
        let controller = std::fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dViewerPlayerController.cpp"),
        )
        .unwrap();
        assert!(
            controller.contains("SetConstraintAspectRatio(false)"),
            "the Unreal camera must remain unconstrained so it fills panels of any aspect ratio"
        );
        assert!(
            controller
                .matches(
                    "ConfigureViewportProjection(*ViewCamera->GetCameraComponent(), CurrentFov)"
                )
                .count()
                >= 3,
            "the projection must be reapplied at creation and after both kinds of live camera update"
        );
        assert!(
            controller.contains("bOverrideAspectRatioAxisConstraint = true")
                && controller.contains("SetAspectRatioAxisConstraint(AspectRatio_MaintainXFOV)"),
            "the host publishes a horizontal field of view; Unreal's MaintainYFOV default would stretch wide panels"
        );
        let engine = std::fs::read_to_string(root.join("Config/DefaultEngine.ini")).unwrap();
        assert!(engine.contains("AspectRatioAxisConstraint=AspectRatio_MaintainXFOV"));
    }

    #[test]
    fn unreal_mouse_navigation_uses_the_java_drag_profile() {
        let project = unreal_project_path();
        let root = project.parent().unwrap();
        let input = std::fs::read_to_string(root.join("Config/DefaultInput.ini")).unwrap();
        assert!(input.contains("bEnableMouseSmoothing=False"));
        assert!(input.contains("DefaultViewportMouseCaptureMode=NoCapture"));
        assert!(input.contains("DefaultViewportMouseLockMode=DoNotLock"));
        assert!(input.matches("Sensitivity=1.000000").count() >= 2);
        let controller = std::fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dViewerPlayerController.cpp"),
        )
        .unwrap();
        assert!(controller.contains("UpdatePointerNavigation()"));
        assert!(controller.contains("-DeltaY * 1.25f"));
        assert!(controller.contains("DeltaX * 0.2864789f * YawScale"));
        assert!(controller.contains("-DeltaY * 0.2864789f"));
        assert!(controller.contains("DollyCamera(Value * 2.5f * Scale)"));
        assert!(controller.contains("OrbitDistance - DeltaCentimeters * 5.0f"));
        assert!(controller.contains("-ViewCamera->GetActorRightVector() * DeltaX"));
        assert!(!controller.contains("EKeys::RightMouseButton"));
        assert!(controller.contains("OrbitPivot - Rotation.Vector() * OrbitDistance"));
        assert!(controller.contains("WasInputKeyJustPressed(EKeys::LeftMouseButton)"));
        assert!(controller.contains("ViewerHUD->ToggleInfoPanel()"));
        assert!(controller.contains("UpdateHudNavigation()"));
        assert!(controller.contains("ApplyNavigationAction"));
        assert!(controller.contains("NextNavigationRepeatTime = Now + 0.08"));
        let hud = std::fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dViewerHUD.cpp"),
        )
        .unwrap();
        assert!(hud.contains("NavigationActionAt"));
        assert!(hud.contains("NavigationScale"));
    }

    #[test]
    fn acknowledged_unreal_camera_feedback_is_not_echoed_back() {
        let home = Home::default();
        let camera = SceneCamera::from_home(&home);
        let expected = camera_key(&camera, None);
        let mut viewport = Unreal3dViewport::default();
        assert_ne!(viewport.last_camera_key, Some(expected));
        viewport.acknowledge_camera_feedback(&camera, None);
        assert_eq!(viewport.last_camera_key, Some(expected));
    }

    fn renderer_status(scene_sequence: u64, needs_full_scene: bool) -> UnrealRendererStatus {
        UnrealRendererStatus {
            protocol_version: PROTOCOL_VERSION,
            renderer: "unreal-engine".to_owned(),
            ready: true,
            engine_version: "Unreal Engine 5.8".to_owned(),
            rhi: "D3D12".to_owned(),
            hardware_ray_tracing: true,
            lumen_global_illumination: true,
            lumen_reflections: true,
            nanite: true,
            virtual_shadow_maps: true,
            megalights: true,
            section_count: 1,
            triangle_count: 2,
            scene_sequence,
            camera_sequence: 1,
            needs_full_scene,
            rebuilt_groups: 0,
            retained_groups: 0,
            scene_build_micros: 0,
            visual_asset_count: 0,
            scene_object_count: 0,
            stable_light_count: 0,
            active_publication_generation: String::new(),
            active_publication_sha256: String::new(),
            last_live_rejection: String::new(),
            viewport_sequence: String::new(),
            convergence_gate: String::new(),
            quality_mode: String::new(),
            lumen_hit_lighting: false,
            lumen_mode: String::new(),
            physical_width: 0,
            physical_height: 0,
            internal_width: 0,
            internal_height: 0,
            rendering_suspended: false,
            print_capture: false,
            cinematic_capture: false,
            path_tracing: false,
            cinematic_capture_active: false,
            dedicated_video_memory: 0,
            message: "ready".to_owned(),
        }
    }

    #[test]
    fn renderer_status_does_not_reschedule_scene_object_publications() {
        let mut viewport = Unreal3dViewport::default();
        viewport.desired_scene_key = Some([5; 7]);

        viewport.note_renderer_status(renderer_status(4, true));
        assert_eq!(
            viewport.desired_scene_key,
            Some([5; 7]),
            "file status cannot schedule the sole live update producer"
        );

        viewport.note_renderer_status(renderer_status(9, false));
        assert_eq!(
            viewport.desired_scene_key,
            Some([5; 7]),
            "a viewer that applied the scene keeps the host's schedule intact"
        );
    }

    #[test]
    fn pending_generation_does_not_make_a_live_renderer_process_unhealthy() {
        let mut renderer = renderer_status(1, false);
        renderer.ready = false;

        assert!(renderer_process_healthy(Some(&renderer)));
        renderer.last_live_rejection = "invalid payload".to_owned();
        assert!(!renderer_process_healthy(Some(&renderer)));
        assert!(!renderer_process_healthy(None));
    }

    #[test]
    fn the_unreal_viewer_has_one_live_path_and_one_recovery_snapshot_path() {
        let root = unreal_project_path();
        let root = root.parent().unwrap();
        let actor = std::fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dSceneActor.cpp"),
        )
        .unwrap();
        assert!(!actor.contains("PollManifest"));
        assert!(!actor.contains("manifest.json"));
        assert!(actor.contains("DequeueSceneObjectState"));
        assert!(actor.contains("DequeueGeometryUpdate"));
        assert!(actor.contains("DequeueMaterialStateUpdate"));
        assert!(actor.contains("DequeueLightStateUpdate"));
        assert!(actor.contains("DequeueEnvironmentStateUpdate"));
        assert!(actor.contains("DequeueCameraState"));
        assert!(actor.contains("DequeueCompleteScene"));
        // The host parses the viewer's report as UTF-8 JSON. Unreal's default
        // string writer switches to UTF-16 as soon as a payload contains a
        // non-ASCII character, which silently broke every status read.
        let publisher = std::fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dAsyncJsonPublisher.cpp"),
        )
        .unwrap();
        assert!(
            publisher.contains("FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM"),
            "bridge files must be written as UTF-8"
        );
    }

    #[test]
    fn scene_export_schedule_coalesces_to_latest_and_rejects_stale_completion() {
        let graph = Arc::new(SceneGraph::from_home(&Home::default()));
        let scene = Arc::new(RasterScene::default());
        let request = |value, sequence| PendingSceneExport {
            prepared: None,
            key: [value; 7],
            sequence,
            scene: Arc::clone(&scene),
            graph: Arc::clone(&graph),
            furniture_models: Arc::new(SceneFurnitureModels::default()),
            furniture_state: Arc::new(FurnitureSceneState::default()),
        };
        let mut schedule = SceneExportSchedule::default();
        assert!(schedule.schedule(request(1, 1)));
        let active = schedule.take_pending().unwrap();
        assert!(schedule.schedule(request(2, 2)));
        assert!(schedule.schedule(request(3, 3)));
        assert!(!schedule.schedule(request(3, 4)));
        let pending = schedule.take_pending().unwrap();
        assert_eq!(pending.key, [3; 7]);
        assert_eq!(pending.sequence, 3);
        assert!(!schedule.accepts(active.key));
        assert!(schedule.accepts(pending.key));
    }

    #[test]
    fn stale_camera_feedback_cannot_override_newer_host_camera() {
        let temporary = tempfile::tempdir().unwrap();
        let shared = BridgeIoShared {
            state: Mutex::new(BridgeIoState {
                host_camera_sequence: 10,
                ..BridgeIoState::default()
            }),
            wake: Condvar::new(),
        };
        let feedback = |sequence, source_sequence| {
            format!(
                r#"{{"protocol_version":{PROTOCOL_VERSION},"sequence":{sequence},"source_sequence":{source_sequence},"kind":"observer","position_cm":[1,2,3],"forward":[1,0,0],"up":[0,0,1],"horizontal_field_of_view_degrees":60}}"#
            )
        };
        fs::write(
            temporary.path().join(sh3d_unreal::CAMERA_FEEDBACK_FILE),
            feedback(1, 9),
        )
        .unwrap();
        assert!(!poll_camera_feedback(&shared, temporary.path()));
        assert!(shared.state.lock().unwrap().latest_feedback.is_none());

        shared.state.lock().unwrap().feedback_revision = None;
        fs::write(
            temporary.path().join(sh3d_unreal::CAMERA_FEEDBACK_FILE),
            feedback(2, 10),
        )
        .unwrap();
        assert!(poll_camera_feedback(&shared, temporary.path()));
        assert_eq!(
            shared
                .state
                .lock()
                .unwrap()
                .latest_feedback
                .as_ref()
                .unwrap()
                .sequence,
            2
        );
    }

    #[test]
    #[ignore = "manual real-home Unreal bridge acceptance timing"]
    fn real_fixture_bridge_export_is_nonblocking_and_latest_wins() {
        let fixture = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        assert!(fixture.is_file(), "missing {}", fixture.display());

        let load_started = Instant::now();
        let home = load_manual_fixture(fixture);
        let load_elapsed = load_started.elapsed();
        assert!(!home.modified);

        let build_started = Instant::now();
        let (graph, scene) = project_manual_fixture(&home);
        let build_elapsed = build_started.elapsed();
        let asset_elapsed = Duration::ZERO;
        let triangle_count = scene.triangles.len();
        let texture_count = scene.textures.len();
        assert!(
            triangle_count > 10_000,
            "fixture bridge profile did not receive detailed OBJ geometry"
        );

        let temporary = tempfile::tempdir().unwrap();
        let bridge = BridgeIoWorker::spawn(temporary.path().to_path_buf()).unwrap();
        let exporter = SceneExportWorker::spawn(Arc::clone(&bridge.shared)).unwrap();
        let enqueue_started = Instant::now();
        for sequence in 1..=3 {
            assert!(exporter.submit(
                PendingSceneExport {
                    prepared: None,
                    key: [sequence; 7],
                    sequence,
                    scene: Arc::clone(&scene),
                    graph: Arc::clone(&graph),
                    furniture_models: Arc::new(SceneFurnitureModels::default()),
                    furniture_state: Arc::new(FurnitureSceneState::default()),
                },
                &bridge.shared,
            ));
        }
        let enqueue_elapsed = enqueue_started.elapsed();
        assert!(
            enqueue_elapsed < Duration::from_millis(50),
            "real-scene submission blocked for {enqueue_elapsed:?}"
        );

        let export_started = Instant::now();
        let deadline = export_started + Duration::from_secs(120);
        let published = loop {
            let update = bridge.take_update();
            assert!(
                update.error.is_none(),
                "fixture bridge failed: {:?}",
                update.error.map(|error| error.message)
            );
            if let (Some(scene), Some(live_scene)) = (update.scene, update.live_scene)
                && scene.key == [3; 7]
            {
                break (scene, live_scene);
            }
            assert!(
                Instant::now() < deadline,
                "fixture bridge export did not complete within 120 seconds"
            );
            thread::sleep(Duration::from_millis(5));
        };
        let export_elapsed = export_started.elapsed();
        let (published, live_scene) = published;
        let scene_bytes = serde_json::to_vec(&live_scene.scene).unwrap().len() as u64;
        let geometry_bytes = live_scene
            .payloads
            .iter()
            .map(|payload| payload.bytes.len() as u64)
            .sum::<u64>();
        assert_eq!(published.sequence, 3);
        println!(
            "fixture_load_ms={:.3} asset_load_ms={:.3} raster_build_ms={:.3} \
             bridge_enqueue_us={:.3} latest_export_ms={:.3} triangles={triangle_count} \
             textures={texture_count} scene_bytes={scene_bytes} geometry_bytes={geometry_bytes}",
            load_elapsed.as_secs_f64() * 1_000.0,
            asset_elapsed.as_secs_f64() * 1_000.0,
            build_elapsed.as_secs_f64() * 1_000.0,
            enqueue_elapsed.as_secs_f64() * 1_000_000.0,
            export_elapsed.as_secs_f64() * 1_000.0,
        );
        drop(exporter);
        drop(bridge);
    }

    #[cfg(windows)]
    #[test]
    fn supervised_viewer_process_dies_when_its_job_closes() {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let executable = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let mut child = Command::new(executable)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 30",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let job = match WindowsProcessJob::assign(&child) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("could not supervise child: {error}");
            }
        };
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("job close did not terminate child within 5 seconds");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn camera_key_tracks_pose_fov_and_time() {
        let mut home = Home::default();
        let first = SceneCamera::from_home(&home);
        let first_key = camera_key(&first, None);
        home.top_camera.x += 1.0;
        let moved = SceneCamera::from_home(&home);
        assert_ne!(first_key, camera_key(&moved, None));
        home.top_camera.set_projection_offset([0.125, -0.25]).unwrap();
        let shifted = SceneCamera::from_home(&home);
        assert_ne!(camera_key(&moved, None), camera_key(&shifted, None));
        assert_eq!(live_camera_state(&sh3d_unreal::camera_snapshot(1, &shifted, None)).projection_offset, [0.125, -0.25]);
    }

    #[test]
    fn unreal_camera_feedback_round_trips_scene_camera_axes() {
        let mut home = Home::default();
        home.active_camera = CameraKind::Observer;
        home.observer_camera.x = 123.0;
        home.observer_camera.y = 456.0;
        home.observer_camera.z = 234.0;
        home.observer_camera.yaw = 0.73;
        home.observer_camera.pitch = -0.21;
        home.observer_camera.field_of_view = 1.12;
        let projected = SceneCamera::from_home(&home);
        let matrix = projected.transform.matrix();
        let position = projected.transform.translation_cm;
        let forward = matrix
            .transform_vector3(glam::Vec3::NEG_Z)
            .normalize_or_zero();
        let mut target = Home::default();
        let feedback = UnrealCameraFeedback {
            protocol_version: PROTOCOL_VERSION,
            sequence: 1,
            source_sequence: 1,
            kind: "observer".to_owned(),
            position_cm: [position.x, position.z, position.y],
            forward: [forward.x, forward.z, forward.y],
            up: [0.0, 0.0, 1.0],
            horizontal_field_of_view_degrees: projected.field_of_view_radians.to_degrees(),
        };
        assert!(apply_camera_feedback(&mut target, &feedback));
        assert_eq!(target.active_camera, CameraKind::Observer);
        assert!((target.observer_camera.x - home.observer_camera.x).abs() < 1.0e-4);
        assert!((target.observer_camera.y - home.observer_camera.y).abs() < 1.0e-4);
        assert!((target.observer_camera.z - home.observer_camera.z).abs() < 1.0e-4);
        assert!((target.observer_camera.yaw - home.observer_camera.yaw).abs() < 1.0e-4);
        assert!((target.observer_camera.pitch - home.observer_camera.pitch).abs() < 1.0e-4);
        assert!(
            (target.observer_camera.field_of_view - home.observer_camera.field_of_view).abs()
                < 1.0e-4
        );
    }
}
