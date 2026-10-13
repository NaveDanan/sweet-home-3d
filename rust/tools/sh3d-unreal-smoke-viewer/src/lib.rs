//! Reusable protocol peer used by the HWND smoke viewer and application
//! workflow acceptance tests.

use sh3d_unreal::live_ipc::{
    CameraFeedback, CameraFeedbackMode, CameraStateUpdate, EnvironmentResource, GeometryUpdate,
    HostMessage, InMemoryLiveIpcAdapter, InMemoryLiveIpcPeer, LIVE_PROTOCOL_VERSION,
    LiveSceneConfig, MaterialBinding, ModelGeneration, ProtocolErrorCode, PublicationIdentity,
    RecoveryReason, SceneInteractionState, SceneObject, SceneObjectGroup, SceneObjectStateBatch,
    SceneObjectStateUpdate, SessionId, Sha256Digest, TextureVisualAsset, ViewerMessage,
    ViewportStateUpdate, VisualAsset, read_immutable_snapshot, validate_mapped_payload,
};
use sh3d_unreal::{
    PROTOCOL_VERSION, RENDERER_STATUS_FILE, UnrealEnvironment, UnrealLight, UnrealPeerAdapter,
    UnrealPeerExit, UnrealPeerLaunch, UnrealPeerProcess, UnrealRendererStatus, UnrealSceneSnapshot,
};
use std::{
    collections::{BTreeSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq)]
pub enum FakePeerEvent {
    Started {
        launch: usize,
    },
    HostHelloReceived {
        launch: usize,
    },
    ProtocolNegotiated {
        version: u16,
    },
    CameraStateReceived {
        model_generation: u64,
        update: CameraStateUpdate,
    },
    ViewportStateReceived {
        model_generation: u64,
        update: ViewportStateUpdate,
    },
    CameraFeedbackPublished {
        feedback: CameraFeedback,
    },
    ProtocolIncompatible {
        host_versions: Vec<u16>,
        viewer_versions: Vec<u16>,
    },
    MappedPayloadConsumed {
        logical_name: String,
        byte_length: usize,
    },
    SnapshotRecovered {
        model_generation: u64,
    },
    CompleteSceneReceived {
        model_generation: u64,
    },
    SnapshotReferenceVerified {
        model_generation: u64,
        manifest_length: u64,
        referenced_sha256: Sha256Digest,
        actual_sha256: Sha256Digest,
    },
    LocalSceneReceived {
        model_generation: u64,
        visual_assets: Vec<VisualAsset>,
        texture_assets: Vec<TextureVisualAsset>,
        material_bindings: Vec<MaterialBinding>,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
        compatibility_group_count: usize,
    },
    SceneObjectStateReceived {
        model_generation: u64,
        update: SceneObjectStateUpdate,
    },
    SceneObjectStateBatchReceived {
        model_generation: u64,
        update: SceneObjectStateBatch,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
    },
    GeometryUpdateReceived {
        model_generation: u64,
        update: GeometryUpdate,
        retained_scene_object_ids: Vec<String>,
    },
    MaterialStateUpdateReceived {
        model_generation: u64,
        changed_scene_object_ids: Vec<String>,
        changed_material_bindings: Vec<MaterialBinding>,
        material_bindings: Vec<MaterialBinding>,
    },
    LightStateUpdateReceived {
        model_generation: u64,
        upserted_lights: Vec<UnrealLight>,
        deleted_light_ids: Vec<String>,
        retained_light_ids: Vec<String>,
    },
    EnvironmentStateUpdateReceived {
        model_generation: u64,
        environment: UnrealEnvironment,
        changed_resources: Vec<EnvironmentResource>,
        retained_resources: Vec<EnvironmentResource>,
    },
    LocalSnapshotRecovered {
        model_generation: u64,
        visual_assets: Vec<VisualAsset>,
        texture_assets: Vec<TextureVisualAsset>,
        material_bindings: Vec<MaterialBinding>,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
        compatibility_group_count: usize,
    },
    MissedGeneration {
        model_generation: u64,
        missing_base_generation: u64,
    },
    HealthPublished {
        healthy: bool,
    },
    InconsistentRendererReadyPublished {
        scene_message_light_count: u32,
    },
    IncompleteLiveHealthPublished,
    GenerationAcknowledged {
        model_generation: u64,
    },
    GenerationForgotten,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FakeRendererDiagnostics {
    pub static_mesh_resource_builds: u64,
    pub ray_tracing_geometry_builds: u64,
    pub texture_resource_builds: u64,
    pub material_instance_updates: u64,
    pub runtime_shader_compiles: u64,
    pub light_resource_creates: u64,
    pub light_resource_updates: u64,
    pub light_resource_deletes: u64,
    pub environment_resource_updates: u64,
    pub static_environment_rebuilds: u64,
    pub full_scene_rebuilds: u64,
}

fn material_binding_is_usable(
    binding: &MaterialBinding,
    scene_objects: &[SceneObject],
    visual_assets: &[VisualAsset],
    texture_assets: &[TextureVisualAsset],
) -> bool {
    let Some(object) = scene_objects
        .iter()
        .find(|object| object.scene_object_id == binding.scene_object_id)
    else {
        return false;
    };
    let Some(section) = visual_assets
        .iter()
        .find(|asset| asset.visual_asset_id == object.visual_asset_id)
        .and_then(|asset| asset.sections.get(binding.section_index as usize))
    else {
        return false;
    };
    section.family == binding.family
        && binding.state.texture_asset_id.is_none_or(|texture_id| {
            texture_assets
                .iter()
                .any(|asset| asset.texture_asset_id == texture_id)
        })
}

#[derive(Default)]
struct SharedControl {
    commands: VecDeque<FakeCommand>,
    events: Vec<FakePeerEvent>,
    launch_count: usize,
    renderer_diagnostics: FakeRendererDiagnostics,
    built_visual_assets: Vec<Sha256Digest>,
    built_texture_assets: Vec<Sha256Digest>,
    live_lights: Vec<UnrealLight>,
    live_environment: Option<UnrealEnvironment>,
}

struct Shared {
    control: Mutex<SharedControl>,
    wake: Condvar,
    live_adapter: Mutex<Option<InMemoryLiveIpcAdapter>>,
    live_peer: InMemoryLiveIpcPeer,
    live_session: SessionId,
    live_snapshot: tempfile::TempDir,
    supported_versions: Vec<u16>,
    live_enabled: AtomicBool,
    protocol_paused: AtomicBool,
}

enum FakeCommand {
    PublishHealth(bool),
    PublishInconsistentRendererReady(u32),
    PublishIncompleteLiveHealth,
    AcknowledgeLatest,
    ForgetGeneration,
    Reconnect,
    InjectLiveFailureAndReconnect,
    PublishCameraFeedback(CameraFeedback),
    Fail,
}

/// Test controller for a fake peer that consumes and publishes the same public
/// bridge documents as the packaged Unreal process.
#[derive(Clone)]
pub struct FakeUnrealPeer {
    shared: Arc<Shared>,
}

impl FakeUnrealPeer {
    #[must_use]
    pub fn new() -> Self {
        Self::with_options(vec![LIVE_PROTOCOL_VERSION], false)
    }

    #[must_use]
    pub fn with_supported_versions(supported_versions: Vec<u16>) -> Self {
        Self::with_options(supported_versions, false)
    }

    #[must_use]
    pub fn with_protocol_paused() -> Self {
        Self::with_options(vec![LIVE_PROTOCOL_VERSION], true)
    }

    fn with_options(supported_versions: Vec<u16>, protocol_paused: bool) -> Self {
        let live_session = SessionId::random();
        let (live_adapter, live_peer) = InMemoryLiveIpcAdapter::pair(live_session);
        Self {
            shared: Arc::new(Shared {
                control: Mutex::new(SharedControl::default()),
                wake: Condvar::new(),
                live_adapter: Mutex::new(Some(live_adapter)),
                live_peer,
                live_session,
                live_snapshot: tempfile::Builder::new()
                    .prefix("sh3d-fake-live-scene-")
                    .tempdir()
                    .expect("fake live scene snapshot directory"),
                supported_versions,
                live_enabled: AtomicBool::new(false),
                protocol_paused: AtomicBool::new(protocol_paused),
            }),
        }
    }

    #[must_use]
    pub fn adapter(&self) -> Arc<dyn UnrealPeerAdapter> {
        Arc::new(FakePeerAdapter {
            shared: Arc::clone(&self.shared),
        })
    }

    /// Transfers the host side of this fake's live connection to the workflow.
    /// Each fake owns one session, matching one packaged viewer process.
    pub fn take_live_scene_config(&self) -> LiveSceneConfig {
        self.take_live_scene_config_with_mode(CameraFeedbackMode::EmbeddedHostAuthoritative)
    }

    pub fn take_diagnostic_live_scene_config(&self) -> LiveSceneConfig {
        self.take_live_scene_config_with_mode(CameraFeedbackMode::StandaloneDiagnostic)
    }

    fn take_live_scene_config_with_mode(&self, mode: CameraFeedbackMode) -> LiveSceneConfig {
        self.shared.live_enabled.store(true, Ordering::Release);
        let adapter = self
            .shared
            .live_adapter
            .lock()
            .unwrap()
            .take()
            .expect("fake live scene config was already taken");
        let mut config = LiveSceneConfig::new(
            self.shared.live_session,
            self.shared.live_snapshot.path().to_path_buf(),
            Box::new(adapter),
        );
        config.camera_feedback_mode = mode;
        config
    }

    pub fn publish_health(&self, healthy: bool) {
        self.command(FakeCommand::PublishHealth(healthy));
    }

    pub fn publish_inconsistent_renderer_ready(&self, scene_message_light_count: u32) {
        self.command(FakeCommand::PublishInconsistentRendererReady(
            scene_message_light_count,
        ));
    }

    pub fn publish_incomplete_live_health(&self) {
        self.command(FakeCommand::PublishIncompleteLiveHealth);
    }

    pub fn resume_protocol(&self) {
        self.shared.protocol_paused.store(false, Ordering::Release);
        self.shared.wake.notify_all();
    }

    pub fn publish_camera_feedback(&self, feedback: CameraFeedback) {
        self.command(FakeCommand::PublishCameraFeedback(feedback));
    }

    pub fn acknowledge_latest(&self) {
        self.command(FakeCommand::AcknowledgeLatest);
    }

    /// Repeats the current usable acknowledgement with a new control sequence.
    /// The host must treat the repeated semantic message as idempotent.
    pub fn duplicate_latest_acknowledgement(&self) {
        self.command(FakeCommand::AcknowledgeLatest);
    }

    pub fn forget_generation(&self) {
        self.command(FakeCommand::ForgetGeneration);
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !self
            .events()
            .iter()
            .any(|event| matches!(event, FakePeerEvent::GenerationForgotten))
        {
            assert!(
                std::time::Instant::now() < deadline,
                "fake Unreal peer did not forget its Model Generation"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn fail(&self) {
        self.command(FakeCommand::Fail);
    }

    pub fn reconnect(&self) {
        self.command(FakeCommand::Reconnect);
    }

    pub fn inject_live_failure_and_reconnect(&self) {
        self.command(FakeCommand::InjectLiveFailureAndReconnect);
    }

    #[must_use]
    pub fn events(&self) -> Vec<FakePeerEvent> {
        self.shared.control.lock().unwrap().events.clone()
    }

    #[must_use]
    pub fn launch_count(&self) -> usize {
        self.shared.control.lock().unwrap().launch_count
    }

    #[must_use]
    pub fn renderer_diagnostics(&self) -> FakeRendererDiagnostics {
        self.shared.control.lock().unwrap().renderer_diagnostics
    }

    #[must_use]
    pub fn environment(&self) -> Option<UnrealEnvironment> {
        self.shared.control.lock().unwrap().live_environment.clone()
    }

    #[must_use]
    pub fn lights(&self) -> Vec<UnrealLight> {
        self.shared.control.lock().unwrap().live_lights.clone()
    }

    #[must_use]
    pub fn texture_asset_ids(&self) -> Vec<Sha256Digest> {
        self.shared
            .control
            .lock()
            .unwrap()
            .built_texture_assets
            .clone()
    }

    fn command(&self, command: FakeCommand) {
        self.shared
            .control
            .lock()
            .unwrap()
            .commands
            .push_back(command);
        self.shared.wake.notify_all();
    }
}

impl Default for FakeUnrealPeer {
    fn default() -> Self {
        Self::new()
    }
}

struct FakePeerAdapter {
    shared: Arc<Shared>,
}

impl UnrealPeerAdapter for FakePeerAdapter {
    fn launch(&self, launch: UnrealPeerLaunch) -> Result<Box<dyn UnrealPeerProcess>, String> {
        let exit = Arc::new((Mutex::new(None), Condvar::new()));
        let thread_exit = Arc::clone(&exit);
        let shared = Arc::clone(&self.shared);
        let join = thread::Builder::new()
            .name("sh3d-fake-unreal-peer".to_owned())
            .spawn(move || run_fake_peer(shared, launch.session_dir, thread_exit))
            .map_err(|error| format!("can't start fake Unreal peer: {error}"))?;
        Ok(Box::new(RunningFakePeer {
            exit,
            join: Some(join),
        }))
    }
}

struct RunningFakePeer {
    exit: Arc<(Mutex<Option<UnrealPeerExit>>, Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl RunningFakePeer {
    fn finish(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    fn set_exit(&self, code: i32) {
        let (state, wake) = &*self.exit;
        let mut state = state.lock().unwrap();
        if state.is_none() {
            *state = Some(UnrealPeerExit { code: Some(code) });
            wake.notify_all();
        }
    }
}

impl UnrealPeerProcess for RunningFakePeer {
    fn process_id(&self) -> Option<u32> {
        None
    }

    fn try_wait(&mut self) -> io::Result<Option<UnrealPeerExit>> {
        let result = *self.exit.0.lock().unwrap();
        if result.is_some() {
            self.finish();
        }
        Ok(result)
    }

    fn kill(&mut self) -> io::Result<()> {
        self.set_exit(-1);
        Ok(())
    }

    fn wait(&mut self) -> io::Result<UnrealPeerExit> {
        let (state, wake) = &*self.exit;
        let mut state = state.lock().unwrap();
        while state.is_none() {
            state = wake.wait(state).unwrap();
        }
        let result = state.expect("fake peer exit was set");
        drop(state);
        self.finish();
        Ok(result)
    }
}

impl Drop for RunningFakePeer {
    fn drop(&mut self) {
        let _ = self.kill();
        self.finish();
    }
}

fn run_fake_peer(
    shared: Arc<Shared>,
    session_dir: PathBuf,
    exit: Arc<(Mutex<Option<UnrealPeerExit>>, Condvar)>,
) {
    let launch = {
        let mut control = shared.control.lock().unwrap();
        control.launch_count += 1;
        let launch = control.launch_count;
        control.events.push(FakePeerEvent::Started { launch });
        launch
    };
    let mut peer = ProtocolPeer::new(session_dir);
    let live_peer = shared.live_peer.clone();
    live_peer.connect();
    let mut live_version = None;
    let mut live_publication = None::<PublicationIdentity>;
    let mut live_visual_assets = Vec::<VisualAsset>::new();
    let mut live_texture_assets = Vec::<TextureVisualAsset>::new();
    let mut live_material_bindings = Vec::<MaterialBinding>::new();
    let mut live_scene_objects = Vec::<SceneObject>::new();
    let mut live_scene_object_groups = Vec::<SceneObjectGroup>::new();
    let mut live_lights = Vec::<UnrealLight>::new();
    let mut live_environment = None::<UnrealEnvironment>;
    let mut healthy = false;

    loop {
        if exit.0.lock().unwrap().is_some() {
            break;
        }
        loop {
            let command = { shared.control.lock().unwrap().commands.pop_front() };
            let Some(command) = command else {
                break;
            };
            peer.note_live_state(
                live_publication.as_ref(),
                live_visual_assets.len(),
                live_scene_objects.len(),
                live_lights.len(),
            );
            match command {
                FakeCommand::PublishHealth(value) => {
                    healthy = value;
                    let _ = peer.publish_status(healthy, false);
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::HealthPublished { healthy });
                }
                FakeCommand::PublishInconsistentRendererReady(scene_message_light_count) => {
                    healthy = true;
                    let _ = peer.publish_inconsistent_live_status(scene_message_light_count);
                    shared.control.lock().unwrap().events.push(
                        FakePeerEvent::InconsistentRendererReadyPublished {
                            scene_message_light_count,
                        },
                    );
                }
                FakeCommand::PublishIncompleteLiveHealth => {
                    healthy = true;
                    let _ = peer.publish_incomplete_live_status();
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::IncompleteLiveHealthPublished);
                }
                FakeCommand::AcknowledgeLatest => {
                    let _ = peer.publish_status(healthy, false);
                    if let (Some(version), Some(publication)) =
                        (live_version, live_publication.clone())
                    {
                        let _ = live_peer.send(
                            version,
                            publication.model_generation,
                            ViewerMessage::SceneUsable {
                                publication: publication.clone(),
                                section_count: peer.section_count,
                                triangle_count: peer.triangle_count,
                            },
                        );
                    }
                    shared.control.lock().unwrap().events.push(
                        FakePeerEvent::GenerationAcknowledged {
                            model_generation: live_publication
                                .as_ref()
                                .map_or(peer.model_generation, |publication| {
                                    publication.model_generation.get()
                                }),
                        },
                    );
                }
                FakeCommand::ForgetGeneration => {
                    peer.forget_generation();
                    live_publication = None;
                    live_visual_assets.clear();
                    live_scene_objects.clear();
                    live_scene_object_groups.clear();
                    if shared.live_enabled.load(Ordering::Acquire)
                        && let Some(version) = live_version
                    {
                        let _ = live_peer.send(
                            version,
                            ModelGeneration::ZERO,
                            ViewerMessage::RecoveryRequested {
                                reason: RecoveryReason::MissingGeneration,
                                applied: None,
                            },
                        );
                    }
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::GenerationForgotten);
                }
                FakeCommand::Reconnect => {
                    live_version = None;
                    live_peer.disconnect();
                    live_peer.connect();
                }
                FakeCommand::InjectLiveFailureAndReconnect => {
                    if let Some(version) = live_version.take() {
                        let _ = live_peer.send(
                            version,
                            ModelGeneration::ZERO,
                            ViewerMessage::ProtocolError {
                                code: ProtocolErrorCode::InvalidScene,
                                detail: "transient acceptance failure".to_owned(),
                            },
                        );
                    }
                    live_peer.disconnect();
                    live_peer.connect();
                }
                FakeCommand::PublishCameraFeedback(feedback) => {
                    if let Some(version) = live_version {
                        let model_generation = live_publication
                            .as_ref()
                            .map_or(ModelGeneration(peer.model_generation), |publication| {
                                publication.model_generation
                            });
                        if live_peer
                            .send(
                                version,
                                model_generation,
                                ViewerMessage::CameraFeedback(feedback.clone()),
                            )
                            .is_ok()
                        {
                            shared
                                .control
                                .lock()
                                .unwrap()
                                .events
                                .push(FakePeerEvent::CameraFeedbackPublished { feedback });
                        }
                    }
                }
                FakeCommand::Fail => {
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::Failed);
                    set_thread_exit(&exit, 17);
                    break;
                }
            }
        }
        if exit.0.lock().unwrap().is_some() {
            break;
        }
        while !shared.protocol_paused.load(Ordering::Acquire) {
            let envelope = match live_peer.receive() {
                Ok(Some(envelope)) => envelope,
                Ok(None) => break,
                Err(error) => {
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::Failed);
                    set_thread_exit(&exit, 19);
                    let _ = error;
                    break;
                }
            };
            match envelope.message {
                HostMessage::Hello {
                    supported_versions, ..
                } => {
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::HostHelloReceived { launch });
                    let selected = supported_versions
                        .iter()
                        .filter(|version| shared.supported_versions.contains(version))
                        .copied()
                        .max();
                    let _ = live_peer.send(
                        0,
                        ModelGeneration::ZERO,
                        ViewerMessage::Hello {
                            supported_versions: shared.supported_versions.clone(),
                            selected_version: selected,
                            applied: live_publication.clone(),
                        },
                    );
                }
                HostMessage::ProtocolSelected { selected_version } => {
                    live_version = Some(selected_version);
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::ProtocolNegotiated {
                            version: selected_version,
                        });
                }
                HostMessage::CameraFeedbackMode { .. } => {}
                HostMessage::CameraStateUpdate(update) => {
                    peer.camera_sequence = update.camera_sequence.0;
                    shared.control.lock().unwrap().events.push(
                        FakePeerEvent::CameraStateReceived {
                            model_generation: envelope.model_generation.get(),
                            update,
                        },
                    );
                }
                HostMessage::ViewportStateUpdate(update) => {
                    shared.control.lock().unwrap().events.push(
                        FakePeerEvent::ViewportStateReceived {
                            model_generation: envelope.model_generation.get(),
                            update,
                        },
                    );
                }
                HostMessage::CompleteScene(offer) => {
                    let manifest_path = shared
                        .live_snapshot
                        .path()
                        .join(&offer.recovery.manifest_name);
                    let manifest_bytes = fs::read(manifest_path).ok();
                    let actual_manifest = manifest_bytes.as_deref().map(Sha256Digest::of);
                    let recovery_valid =
                        read_immutable_snapshot(shared.live_snapshot.path(), &offer.recovery)
                            .is_ok_and(|publication| publication.publication == offer.publication);
                    if let Some(actual_sha256) = actual_manifest {
                        shared.control.lock().unwrap().events.push(
                            FakePeerEvent::SnapshotReferenceVerified {
                                model_generation: offer.publication.model_generation.get(),
                                manifest_length: manifest_bytes
                                    .as_ref()
                                    .map_or(0, |bytes| bytes.len() as u64),
                                referenced_sha256: offer.recovery.manifest_sha256,
                                actual_sha256,
                            },
                        );
                    }
                    let mut valid = recovery_valid;
                    for reference in &offer.payloads {
                        let consumed = live_peer.mapping(reference).and_then(|mapped| {
                            validate_mapped_payload(reference, &offer.publication, &mapped)
                                .ok()
                                .map(<[u8]>::len)
                        });
                        let Some(byte_length) = consumed else {
                            valid = false;
                            break;
                        };
                        shared.control.lock().unwrap().events.push(
                            FakePeerEvent::MappedPayloadConsumed {
                                logical_name: reference.logical_name.clone(),
                                byte_length,
                            },
                        );
                    }
                    if valid {
                        peer.apply_live(&offer.scene);
                        live_publication = Some(offer.publication.clone());
                        live_visual_assets = offer.visual_assets.clone();
                        live_texture_assets = offer.texture_assets.clone();
                        live_material_bindings = offer.material_bindings.clone();
                        live_scene_objects = offer.scene_objects.clone();
                        live_scene_object_groups = offer.scene_object_groups.clone();
                        live_lights = offer.scene.lights.clone();
                        live_environment = Some(offer.scene.environment.clone());
                        let model_generation = offer.publication.model_generation.get();
                        let mut control = shared.control.lock().unwrap();
                        control.live_lights = offer.scene.lights.clone();
                        control.live_environment = Some(offer.scene.environment.clone());
                        control.renderer_diagnostics.full_scene_rebuilds += 1;
                        control.renderer_diagnostics.static_environment_rebuilds += 1;
                        for asset in &offer.visual_assets {
                            if !control.built_visual_assets.contains(&asset.visual_asset_id) {
                                control.built_visual_assets.push(asset.visual_asset_id);
                                control.renderer_diagnostics.static_mesh_resource_builds += 1;
                                control.renderer_diagnostics.ray_tracing_geometry_builds += 1;
                            }
                        }
                        for asset in &offer.texture_assets {
                            if !control
                                .built_texture_assets
                                .contains(&asset.texture_asset_id)
                            {
                                control.built_texture_assets.push(asset.texture_asset_id);
                                control.renderer_diagnostics.texture_resource_builds += 1;
                            }
                        }
                        control
                            .events
                            .push(FakePeerEvent::CompleteSceneReceived { model_generation });
                        if !offer.visual_assets.is_empty() || !offer.scene_objects.is_empty() {
                            control.events.push(FakePeerEvent::LocalSceneReceived {
                                model_generation,
                                visual_assets: offer.visual_assets,
                                texture_assets: offer.texture_assets,
                                material_bindings: offer.material_bindings,
                                scene_objects: offer.scene_objects,
                                scene_object_groups: offer.scene_object_groups,
                                interaction: offer.interaction,
                                compatibility_group_count: offer.scene.groups.len(),
                            });
                        }
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::SceneObjectStateUpdate(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let current = live_scene_objects.iter_mut().find(|object| {
                        object.scene_object_id == update.scene_object.scene_object_id
                    });
                    let valid_object = current.as_ref().is_some_and(|object| {
                        object.visual_asset_id == update.scene_object.visual_asset_id
                    }) && live_visual_assets
                        .iter()
                        .any(|asset| asset.visual_asset_id == update.scene_object.visual_asset_id);
                    if valid_base && valid_object {
                        *current.expect("local Scene Object was checked") =
                            update.scene_object.clone();
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication.clone());
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        shared.control.lock().unwrap().events.push(
                            FakePeerEvent::SceneObjectStateReceived {
                                model_generation,
                                update,
                            },
                        );
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::SceneObjectStateBatch(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let valid_objects = update.changed_scene_objects.iter().all(|changed| {
                        live_scene_objects.iter().any(|current| {
                            current.scene_object_id == changed.scene_object_id
                                && current.visual_asset_id == changed.visual_asset_id
                        })
                    });
                    let valid_groups = update.changed_scene_object_groups.iter().all(|changed| {
                        live_scene_object_groups.iter().any(|current| {
                            current.scene_object_id == changed.scene_object_id
                                && current.parent_scene_object_id == changed.parent_scene_object_id
                                && current.child_scene_object_ids == changed.child_scene_object_ids
                        })
                    });
                    if valid_base && valid_objects && valid_groups {
                        if let Some(groups) = &update.replacement_scene_object_groups {
                            live_scene_object_groups = groups.clone();
                        }
                        for changed in &update.changed_scene_objects {
                            let current = live_scene_objects
                                .iter_mut()
                                .find(|current| current.scene_object_id == changed.scene_object_id)
                                .expect("changed Scene Object was validated");
                            *current = changed.clone();
                        }
                        for changed in &update.changed_scene_object_groups {
                            let current = live_scene_object_groups
                                .iter_mut()
                                .find(|current| current.scene_object_id == changed.scene_object_id)
                                .expect("changed Scene Object group was validated");
                            *current = changed.clone();
                        }
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication.clone());
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        shared.control.lock().unwrap().events.push(
                            FakePeerEvent::SceneObjectStateBatchReceived {
                                model_generation,
                                update,
                                scene_objects: live_scene_objects.clone(),
                                scene_object_groups: live_scene_object_groups.clone(),
                            },
                        );
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::GeometryUpdate(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let mut valid_payloads = true;
                    for reference in &update.payloads {
                        let consumed = live_peer.mapping(reference).and_then(|mapped| {
                            validate_mapped_payload(reference, &update.publication, &mapped)
                                .ok()
                                .map(<[u8]>::len)
                        });
                        let Some(byte_length) = consumed else {
                            valid_payloads = false;
                            break;
                        };
                        shared.control.lock().unwrap().events.push(
                            FakePeerEvent::MappedPayloadConsumed {
                                logical_name: reference.logical_name.clone(),
                                byte_length,
                            },
                        );
                    }
                    let current_ids = live_scene_objects
                        .iter()
                        .map(|object| object.scene_object_id.clone())
                        .collect::<BTreeSet<_>>();
                    let changed_ids = update
                        .upserted_scene_objects
                        .iter()
                        .map(|object| object.scene_object_id.clone())
                        .collect::<BTreeSet<_>>();
                    let deleted_ids = update
                        .deleted_scene_object_ids
                        .iter()
                        .cloned()
                        .collect::<BTreeSet<_>>();
                    let valid_deletes = deleted_ids.iter().all(|id| current_ids.contains(id));
                    let available_assets = live_visual_assets
                        .iter()
                        .chain(update.visual_assets.iter())
                        .map(|asset| asset.visual_asset_id)
                        .collect::<BTreeSet<_>>();
                    let valid_upserts = update
                        .upserted_scene_objects
                        .iter()
                        .all(|object| available_assets.contains(&object.visual_asset_id));
                    if valid_base && valid_payloads && valid_deletes && valid_upserts {
                        let retained_scene_object_ids = live_scene_objects
                            .iter()
                            .filter(|object| {
                                !changed_ids.contains(&object.scene_object_id)
                                    && !deleted_ids.contains(&object.scene_object_id)
                            })
                            .map(|object| object.scene_object_id.clone())
                            .collect::<Vec<_>>();
                        live_scene_objects.retain(|object| {
                            !changed_ids.contains(&object.scene_object_id)
                                && !deleted_ids.contains(&object.scene_object_id)
                        });
                        live_scene_objects.extend(update.upserted_scene_objects.iter().cloned());
                        for asset in &update.visual_assets {
                            if let Some(current) = live_visual_assets
                                .iter_mut()
                                .find(|current| current.visual_asset_id == asset.visual_asset_id)
                            {
                                *current = asset.clone();
                            } else {
                                live_visual_assets.push(asset.clone());
                            }
                        }
                        for asset in &update.texture_assets {
                            if let Some(current) = live_texture_assets
                                .iter_mut()
                                .find(|current| current.texture_asset_id == asset.texture_asset_id)
                            {
                                *current = asset.clone();
                            } else {
                                live_texture_assets.push(asset.clone());
                            }
                        }
                        let used_assets = live_scene_objects
                            .iter()
                            .map(|object| object.visual_asset_id)
                            .collect::<BTreeSet<_>>();
                        live_visual_assets
                            .retain(|asset| used_assets.contains(&asset.visual_asset_id));
                        let valid_materials =
                            update.changed_material_bindings.iter().all(|binding| {
                                material_binding_is_usable(
                                    binding,
                                    &live_scene_objects,
                                    &live_visual_assets,
                                    &live_texture_assets,
                                )
                            });
                        if !valid_materials {
                            shared
                                .control
                                .lock()
                                .unwrap()
                                .events
                                .push(FakePeerEvent::Failed);
                            continue;
                        }
                        live_material_bindings.retain(|binding| {
                            !changed_ids.contains(&binding.scene_object_id)
                                && !deleted_ids.contains(&binding.scene_object_id)
                        });
                        live_material_bindings
                            .extend(update.changed_material_bindings.iter().cloned());
                        if let Some(groups) = &update.replacement_scene_object_groups {
                            live_scene_object_groups = groups.clone();
                        }
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication.clone());
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        let mut control = shared.control.lock().unwrap();
                        for asset in &update.visual_assets {
                            if !control.built_visual_assets.contains(&asset.visual_asset_id) {
                                control.built_visual_assets.push(asset.visual_asset_id);
                                control.renderer_diagnostics.static_mesh_resource_builds += 1;
                                control.renderer_diagnostics.ray_tracing_geometry_builds += 1;
                            }
                        }
                        for asset in &update.texture_assets {
                            if !control
                                .built_texture_assets
                                .contains(&asset.texture_asset_id)
                            {
                                control.built_texture_assets.push(asset.texture_asset_id);
                                control.renderer_diagnostics.texture_resource_builds += 1;
                            }
                        }
                        control.renderer_diagnostics.material_instance_updates +=
                            update.changed_material_bindings.len() as u64;
                        control.events.push(FakePeerEvent::GeometryUpdateReceived {
                            model_generation,
                            update,
                            retained_scene_object_ids,
                        });
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::MaterialStateUpdate(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let valid_bindings = update.changed_material_bindings.iter().all(|changed| {
                        live_material_bindings.iter().any(|current| {
                            current.material_binding_id == changed.material_binding_id
                                && current.scene_object_id == changed.scene_object_id
                                && current.section_index == changed.section_index
                                && current.family == changed.family
                        }) && material_binding_is_usable(
                            changed,
                            &live_scene_objects,
                            &live_visual_assets,
                            &live_texture_assets,
                        )
                    });
                    if valid_base && valid_bindings {
                        for changed in &update.changed_material_bindings {
                            let current = live_material_bindings
                                .iter_mut()
                                .find(|current| {
                                    current.material_binding_id == changed.material_binding_id
                                })
                                .expect("changed material binding was validated");
                            *current = changed.clone();
                        }
                        let changed_scene_object_ids = update
                            .changed_material_bindings
                            .iter()
                            .map(|binding| binding.scene_object_id.clone())
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect::<Vec<_>>();
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication.clone());
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        let mut control = shared.control.lock().unwrap();
                        control.renderer_diagnostics.material_instance_updates +=
                            update.changed_material_bindings.len() as u64;
                        control
                            .events
                            .push(FakePeerEvent::MaterialStateUpdateReceived {
                                model_generation,
                                changed_scene_object_ids,
                                changed_material_bindings: update.changed_material_bindings,
                                material_bindings: live_material_bindings.clone(),
                            });
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::LightStateUpdate(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let current_ids = live_lights
                        .iter()
                        .map(|light| light.light_id.as_str())
                        .collect::<BTreeSet<_>>();
                    let upserted_ids = update
                        .upserted_lights
                        .iter()
                        .map(|light| light.light_id.as_str())
                        .collect::<BTreeSet<_>>();
                    let valid = valid_base
                        && upserted_ids.len() == update.upserted_lights.len()
                        && update
                            .deleted_light_ids
                            .iter()
                            .all(|id| current_ids.contains(id.as_str()))
                        && update
                            .retained_light_ids
                            .iter()
                            .all(|id| current_ids.contains(id.as_str()))
                        && update
                            .deleted_light_ids
                            .iter()
                            .all(|id| !upserted_ids.contains(id.as_str()));
                    if valid {
                        let created = update
                            .upserted_lights
                            .iter()
                            .filter(|light| !current_ids.contains(light.light_id.as_str()))
                            .count() as u64;
                        let changed = update.upserted_lights.len() as u64 - created;
                        let removed = update
                            .deleted_light_ids
                            .iter()
                            .chain(update.upserted_lights.iter().map(|light| &light.light_id))
                            .map(String::as_str)
                            .collect::<BTreeSet<_>>();
                        live_lights.retain(|light| !removed.contains(light.light_id.as_str()));
                        live_lights.extend(update.upserted_lights.iter().cloned());
                        live_lights.sort_by(|left, right| left.light_id.cmp(&right.light_id));
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication);
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        let mut control = shared.control.lock().unwrap();
                        control.live_lights = live_lights.clone();
                        control.renderer_diagnostics.light_resource_creates += created;
                        control.renderer_diagnostics.light_resource_updates += changed;
                        control.renderer_diagnostics.light_resource_deletes +=
                            update.deleted_light_ids.len() as u64;
                        control
                            .events
                            .push(FakePeerEvent::LightStateUpdateReceived {
                                model_generation,
                                upserted_lights: update.upserted_lights,
                                deleted_light_ids: update.deleted_light_ids,
                                retained_light_ids: update.retained_light_ids,
                            });
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::EnvironmentStateUpdate(update) => {
                    let valid_base = live_publication.as_ref() == Some(&update.base_publication);
                    let changed = update
                        .changed_resources
                        .iter()
                        .copied()
                        .collect::<BTreeSet<_>>();
                    let retained = update
                        .retained_resources
                        .iter()
                        .copied()
                        .collect::<BTreeSet<_>>();
                    let valid = valid_base
                        && live_environment.is_some()
                        && changed.len() == update.changed_resources.len()
                        && retained.len() == update.retained_resources.len()
                        && changed.is_disjoint(&retained)
                        && changed.len() + retained.len() == 5;
                    if valid {
                        live_environment = Some(update.environment.clone());
                        let model_generation = update.publication.model_generation.get();
                        live_publication = Some(update.publication);
                        peer.scene_sequence = model_generation;
                        peer.model_generation = model_generation;
                        let mut control = shared.control.lock().unwrap();
                        control.live_environment = Some(update.environment.clone());
                        control.renderer_diagnostics.environment_resource_updates +=
                            update.changed_resources.len() as u64;
                        control
                            .events
                            .push(FakePeerEvent::EnvironmentStateUpdateReceived {
                                model_generation,
                                environment: update.environment,
                                changed_resources: update.changed_resources,
                                retained_resources: update.retained_resources,
                            });
                    } else {
                        shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed);
                    }
                }
                HostMessage::Incompatible {
                    host_versions,
                    viewer_versions,
                } => {
                    shared.control.lock().unwrap().events.push(
                        FakePeerEvent::ProtocolIncompatible {
                            host_versions,
                            viewer_versions,
                        },
                    );
                }
                HostMessage::ProtocolError { .. } => {
                    shared
                        .control
                        .lock()
                        .unwrap()
                        .events
                        .push(FakePeerEvent::Failed);
                }
                HostMessage::SnapshotAvailable(reference) => {
                    match read_immutable_snapshot(shared.live_snapshot.path(), &reference) {
                        Ok(publication) => {
                            peer.apply_live(&publication.scene);
                            let model_generation = publication.publication.model_generation.get();
                            let compatibility_group_count = publication.scene.groups.len();
                            live_visual_assets = publication.visual_assets.clone();
                            live_texture_assets = publication.texture_assets.clone();
                            live_material_bindings = publication.material_bindings.clone();
                            live_scene_objects = publication.scene_objects.clone();
                            live_scene_object_groups = publication.scene_object_groups.clone();
                            live_lights = publication.scene.lights.clone();
                            live_environment = Some(publication.scene.environment.clone());
                            live_publication = Some(publication.publication);
                            let mut control = shared.control.lock().unwrap();
                            control.live_lights = publication.scene.lights.clone();
                            control.live_environment = Some(publication.scene.environment.clone());
                            control
                                .events
                                .push(FakePeerEvent::SnapshotRecovered { model_generation });
                            if !publication.visual_assets.is_empty()
                                || !publication.scene_objects.is_empty()
                            {
                                control.events.push(FakePeerEvent::LocalSnapshotRecovered {
                                    model_generation,
                                    visual_assets: publication.visual_assets,
                                    texture_assets: publication.texture_assets,
                                    material_bindings: publication.material_bindings,
                                    scene_objects: publication.scene_objects,
                                    scene_object_groups: publication.scene_object_groups,
                                    interaction: publication.interaction,
                                    compatibility_group_count,
                                });
                            }
                        }
                        Err(_) => shared
                            .control
                            .lock()
                            .unwrap()
                            .events
                            .push(FakePeerEvent::Failed),
                    }
                }
            }
        }
        if exit.0.lock().unwrap().is_some() {
            break;
        }
        let control = shared.control.lock().unwrap();
        let _ = shared
            .wake
            .wait_timeout(control, Duration::from_millis(5))
            .unwrap();
    }
    live_peer.disconnect();
}

fn set_thread_exit(exit: &Arc<(Mutex<Option<UnrealPeerExit>>, Condvar)>, code: i32) {
    let (state, wake) = &**exit;
    *state.lock().unwrap() = Some(UnrealPeerExit { code: Some(code) });
    wake.notify_all();
}

/// Renderer state used by the controllable live-protocol peer.
pub struct ProtocolPeer {
    session_dir: PathBuf,
    scene_sequence: u64,
    model_generation: u64,
    camera_sequence: u64,
    groups: BTreeSet<String>,
    section_count: u32,
    triangle_count: u64,
    live_publication: Option<PublicationIdentity>,
    live_visual_asset_count: usize,
    live_scene_object_count: usize,
    live_light_count: usize,
}

impl ProtocolPeer {
    #[must_use]
    pub fn new(session_dir: PathBuf) -> Self {
        Self {
            session_dir,
            scene_sequence: 0,
            model_generation: 0,
            camera_sequence: 0,
            groups: BTreeSet::new(),
            section_count: 0,
            triangle_count: 0,
            live_publication: None,
            live_visual_asset_count: 0,
            live_scene_object_count: 0,
            live_light_count: 0,
        }
    }

    fn note_live_state(
        &mut self,
        publication: Option<&PublicationIdentity>,
        visual_asset_count: usize,
        scene_object_count: usize,
        light_count: usize,
    ) {
        self.live_publication = publication.cloned();
        self.live_visual_asset_count = visual_asset_count;
        self.live_scene_object_count = scene_object_count;
        self.live_light_count = light_count;
    }

    pub fn forget_generation(&mut self) {
        self.scene_sequence = 0;
        self.groups.clear();
    }

    fn apply_live(&mut self, snapshot: &UnrealSceneSnapshot) {
        self.scene_sequence = snapshot.sequence;
        self.model_generation = snapshot.source_scene_key[0];
        self.groups = snapshot
            .groups
            .iter()
            .map(|group| group.key.clone())
            .collect();
        self.section_count = snapshot
            .groups
            .iter()
            .map(|group| group.sections.len() as u32)
            .sum();
        self.triangle_count = snapshot
            .groups
            .iter()
            .flat_map(|group| &group.sections)
            .map(|section| u64::from(section.index_count / 3))
            .sum();
    }

    fn publish_status(&self, healthy: bool, needs_full_scene: bool) -> io::Result<()> {
        let status = UnrealRendererStatus {
            protocol_version: PROTOCOL_VERSION,
            renderer: "fake-unreal-peer".to_owned(),
            ready: healthy,
            engine_version: "acceptance fake".to_owned(),
            rhi: "none".to_owned(),
            hardware_ray_tracing: false,
            lumen_global_illumination: false,
            lumen_reflections: false,
            nanite: false,
            virtual_shadow_maps: false,
            megalights: false,
            section_count: self.section_count,
            triangle_count: self.triangle_count,
            scene_sequence: self.scene_sequence,
            camera_sequence: self.camera_sequence,
            needs_full_scene,
            rebuilt_groups: 0,
            retained_groups: 0,
            scene_build_micros: 0,
            visual_asset_count: self.live_visual_asset_count as u32,
            scene_object_count: self.live_scene_object_count as u32,
            stable_light_count: self.live_light_count as u32,
            active_publication_generation: self.live_publication.as_ref().map_or_else(
                || "0000000000000000".to_owned(),
                |publication| publication.model_generation.to_string(),
            ),
            active_publication_sha256: self
                .live_publication
                .as_ref()
                .map_or_else(String::new, |publication| {
                    publication.publication_sha256.to_string()
                }),
            last_live_rejection: String::new(),
            viewport_sequence: String::new(),
            convergence_gate: String::new(),
            quality_mode: "interactive".to_owned(),
            lumen_hit_lighting: false,
            lumen_mode: "disabled".to_owned(),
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
            message: if healthy { "healthy" } else { "unhealthy" }.to_owned(),
        };
        publish_json(&self.session_dir, RENDERER_STATUS_FILE, &status)
    }

    fn publish_inconsistent_live_status(&self, scene_message_light_count: u32) -> io::Result<()> {
        self.publish_status(true, false)?;
        let status_path = self.session_dir.join(RENDERER_STATUS_FILE);
        let mut status = serde_json::from_slice::<serde_json::Value>(&fs::read(&status_path)?)
            .map_err(io::Error::other)?;
        let object = status.as_object_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "renderer status is not an object",
            )
        })?;
        object.insert("stable_light_count".to_owned(), serde_json::Value::from(0));
        object.insert(
            "active_publication_generation".to_owned(),
            serde_json::Value::from("0000000000000000"),
        );
        object.insert(
            "active_publication_sha256".to_owned(),
            serde_json::Value::from(""),
        );
        object.insert(
            "last_live_rejection".to_owned(),
            serde_json::Value::from(
                "Complete Scene declared five lights but applied zero stable lights",
            ),
        );
        object.insert(
            "message".to_owned(),
            serde_json::Value::from(format!("scene message: {scene_message_light_count} lights")),
        );
        publish_json(&self.session_dir, RENDERER_STATUS_FILE, &status)
    }

    fn publish_incomplete_live_status(&self) -> io::Result<()> {
        self.publish_status(true, false)?;
        let status_path = self.session_dir.join(RENDERER_STATUS_FILE);
        let mut status = serde_json::from_slice::<serde_json::Value>(&fs::read(&status_path)?)
            .map_err(io::Error::other)?;
        let object = status.as_object_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "renderer status is not an object",
            )
        })?;
        object.insert("stable_light_count".to_owned(), serde_json::Value::from(0));
        object.insert(
            "message".to_owned(),
            serde_json::Value::from("live publication is missing stable lights"),
        );
        publish_json(&self.session_dir, RENDERER_STATUS_FILE, &status)
    }
}

fn publish_json(path: &Path, name: &str, value: &impl serde::Serialize) -> io::Result<()> {
    let next = path.join(format!("{name}.next"));
    fs::write(&next, serde_json::to_vec(value).map_err(io::Error::other)?)?;
    let final_path = path.join(name);
    let _ = fs::remove_file(&final_path);
    fs::rename(next, final_path)
}
