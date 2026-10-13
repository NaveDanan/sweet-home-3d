use serde_json::Value;
use sh3d_unreal::{
    LiveArchitectureProjection, PROTOCOL_VERSION, UnrealAlphaMode, UnrealEnvironment, UnrealLight,
    UnrealMaterial, UnrealMeshSection, UnrealRenderingFeatures, UnrealSceneSnapshot,
    encode_rgba_texture_png,
    live_ipc::{
        CameraSequence, CameraStateUpdate, CompleteScenePublication, EnvironmentSequence,
        FurnitureGeometryProjection, GeometrySequence, ImmutablePayload, LightSequence,
        LiveCameraKind, LiveSceneBridge, LiveSceneConfig, LiveSceneEvent, MaterialSequence,
        ModelGeneration, ObjectStateSequence, PayloadKind, PublicationIdentity,
        SceneInteractionState, SceneObject, SceneObjectTransform, SessionId, Sha256Digest,
        TextureVisualAsset, ViewportQuality, ViewportSequence, ViewportStateUpdate, VisualAsset,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use sh3d_unreal_acceptance::{
    CacheEvidence, FrameDistribution, LatencyDistribution, ProtocolPathEvidence,
    QualityTransitionEvidence, RendererSample,
};

pub const SCENE_OBJECT_COUNT: usize = 1_000;
pub const TRIANGLES_PER_OBJECT: usize = 5_000;
pub const VISIBLE_TRIANGLE_COUNT: u64 = (SCENE_OBJECT_COUNT * TRIANGLES_PER_OBJECT) as u64;
const STATE_SAMPLES: usize = 20;
const GEOMETRY_SAMPLES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GeometryBenchmarkClass {
    Furniture,
    Wall,
    Room,
    Opening,
    Mesh,
    NewTexture,
    ShaderFamily,
}

impl GeometryBenchmarkClass {
    const ALL: [Self; 7] = [
        Self::Furniture,
        Self::Wall,
        Self::Room,
        Self::Opening,
        Self::Mesh,
        Self::NewTexture,
        Self::ShaderFamily,
    ];

    const fn report_name(self) -> &'static str {
        match self {
            Self::Furniture => "furniture",
            Self::Wall => "wall",
            Self::Room => "room",
            Self::Opening => "opening",
            Self::Mesh => "mesh",
            Self::NewTexture => "new_texture",
            Self::ShaderFamily => "shader_family",
        }
    }

    const fn target_scene_object_id(self) -> &'static str {
        match self {
            Self::Furniture => "furniture:benchmark:geometry",
            Self::Wall => "architecture:wall:benchmark",
            Self::Room => "architecture:room:benchmark",
            Self::Opening => "architecture:opening:benchmark",
            Self::Mesh => "furniture:benchmark:imported-mesh",
            Self::NewTexture => "architecture:wall:texture-benchmark",
            Self::ShaderFamily => "furniture:benchmark:shader-family",
        }
    }

    const fn uses_architecture_path(self) -> bool {
        matches!(
            self,
            Self::Wall | Self::Room | Self::Opening | Self::NewTexture
        )
    }
}

pub struct PackagedEvidence {
    pub session_directory: PathBuf,
    pub initial_ready_ms: f64,
    pub renderer: RendererSample,
    pub state_updates: BTreeMap<String, LatencyDistribution>,
    pub geometry_updates: BTreeMap<String, LatencyDistribution>,
    pub navigation_frames: FrameDistribution,
    pub quality_transition: QualityTransitionEvidence,
    pub restart_recovery_ms: f64,
    pub protocol_paths: ProtocolPathEvidence,
    pub cache: CacheEvidence,
}

pub fn run_packaged_benchmark(
    viewer: &Path,
    session: &Path,
    timeout: Duration,
) -> Result<PackagedEvidence, String> {
    fs::create_dir_all(session).map_err(|error| error.to_string())?;
    let session = session.canonicalize().map_err(|error| {
        format!(
            "can't resolve benchmark session {}: {error}",
            session.display()
        )
    })?;
    #[cfg(windows)]
    let session = {
        let display = session.to_string_lossy();
        PathBuf::from(display.strip_prefix(r"\\?\").unwrap_or(&display))
    };
    let session_id = SessionId::random();
    let config =
        LiveSceneConfig::windows(session_id, session.clone()).map_err(|error| error.to_string())?;
    let mut benchmark = Benchmark::new(
        LiveSceneBridge::open(config).map_err(stringify)?,
        session.clone(),
    )?;
    benchmark
        .bridge
        .submit_complete(benchmark.publication.clone())
        .map_err(stringify)?;
    let started = Instant::now();
    let mut viewer_process = ChildGuard::new(launch_viewer(viewer, &session, session_id)?);
    benchmark.wait_for_publication(&benchmark.publication.publication.clone(), timeout)?;
    let initial_ready_ms = started.elapsed().as_secs_f64() * 1_000.0;

    let quality_transition = benchmark.demonstrate_quality()?;
    let state_updates = benchmark.measure_state_updates()?;
    let geometry_updates = benchmark.measure_geometry_updates()?;
    let navigation_frames = benchmark.measure_navigation_frames(&session)?;
    let status = wait_status(&session, timeout, |status| {
        status.get("ready").and_then(Value::as_bool) == Some(true)
            && status.get("scene_object_count").and_then(Value::as_u64)
                == Some(SCENE_OBJECT_COUNT as u64)
            && status.get("triangle_count").and_then(Value::as_u64) == Some(VISIBLE_TRIANGLE_COUNT)
    })?;

    viewer_process.stop()?;
    benchmark.wait_for_disconnect(Duration::from_secs(2))?;
    let _ = fs::remove_file(session.join("renderer-status.json"));
    let recovery_started = Instant::now();
    viewer_process = ChildGuard::new(launch_viewer(viewer, &session, session_id)?);
    let current = benchmark.current_publication.clone();
    benchmark.wait_for_recovery(&current, timeout)?;
    let restart_recovery_ms = recovery_started.elapsed().as_secs_f64() * 1_000.0;
    let recovered_generation = current.model_generation.to_string();
    let recovered_sha256 = current.publication_sha256.to_string();
    let recovered_status = benchmark.wait_for_status(Duration::from_secs(5), |next| {
        next.get("ready").and_then(Value::as_bool) == Some(true)
            && next
                .get("active_publication_generation")
                .and_then(Value::as_str)
                == Some(recovered_generation.as_str())
            && next
                .get("active_publication_sha256")
                .and_then(Value::as_str)
                == Some(recovered_sha256.as_str())
            && next.get("quality_mode").and_then(Value::as_str) == Some("Settled")
            && next
                .get("internal_height")
                .and_then(Value::as_u64)
                .unwrap_or_default()
                >= 720
            && next.get("lumen_mode").and_then(Value::as_str) == Some("hit_lighting")
            && next.get("hardware_ray_tracing").and_then(Value::as_bool) == Some(true)
            && next
                .get("lumen_global_illumination")
                .and_then(Value::as_bool)
                == Some(true)
            && next.get("lumen_reflections").and_then(Value::as_bool) == Some(true)
            && next.get("lumen_hit_lighting").and_then(Value::as_bool) == Some(true)
    })?;

    let renderer = RendererSample::from_status(&recovered_status)?;
    let protocol_paths = ProtocolPathEvidence {
        live_update_paths: 1,
        recovery_snapshot_paths: 1,
        routine_full_scene_rebuilds: required_number(
            &status,
            "geometry_update_full_scene_rebuilds",
        )?,
        rebuilt_scene_objects: required_number(&status, "rebuilt_scene_objects")?,
        retained_scene_objects: required_number(&status, "retained_scene_objects")?,
        runtime_shader_compiles: required_number(&status, "runtime_shader_compiles")?,
        camera_continuity: status
            .get("live_camera_sequence")
            .and_then(Value::as_str)
            .is_some_and(|sequence| {
                sequence != "0000000000000000"
                    && recovered_status
                        .get("live_camera_sequence")
                        .and_then(Value::as_str)
                        == Some(sequence)
            }),
        converged_recovery: true,
    };
    let cache = CacheEvidence {
        live_assets: required_number(&status, "asset_cache_live_assets")?,
        pinned_assets: required_number(&status, "asset_cache_pinned_assets")?,
        resident_assets: required_number(&status, "asset_cache_resident_assets")?,
        reusable_assets: required_number(&status, "asset_cache_reusable_assets")?,
        evicted_assets: required_number(&status, "asset_cache_evicted_assets")?,
        disk_resident_assets: required_number(&status, "asset_cache_disk_resident_assets")?,
        reloaded_assets: required_number(&status, "asset_cache_reloaded_assets")?,
        reuses: required_number(&status, "asset_cache_reuses")?,
        resident_bytes: required_number(&status, "asset_cache_resident_bytes")?,
        budget_bytes: required_number(&status, "asset_cache_budget_bytes")?,
        disk_bytes: required_number(&status, "asset_cache_disk_bytes")?,
    };
    drop(viewer_process);

    if initial_ready_ms > 3_000.0 {
        return Err(format!(
            "the 1000-object generation became ready in {initial_ready_ms:.3} ms; target is 3000 ms"
        ));
    }
    Ok(PackagedEvidence {
        session_directory: session,
        initial_ready_ms,
        renderer,
        state_updates,
        geometry_updates,
        navigation_frames,
        quality_transition,
        restart_recovery_ms,
        protocol_paths,
        cache,
    })
}

struct Benchmark {
    bridge: LiveSceneBridge,
    session: PathBuf,
    publication: CompleteScenePublication,
    current_publication: PublicationIdentity,
    objects: Vec<SceneObject>,
    interaction: SceneInteractionState,
    material_bindings: Vec<sh3d_unreal::live_ipc::MaterialBinding>,
    environment: UnrealEnvironment,
    lights: Vec<UnrealLight>,
    primary_asset: VisualAsset,
    alternate_asset: VisualAsset,
    primary_payload: ImmutablePayload,
    alternate_payload: ImmutablePayload,
    generation: u64,
    object_sequence: u64,
    material_sequence: u64,
    light_sequence: u64,
    environment_sequence: u64,
    geometry_sequence: u64,
    camera_sequence: u64,
    viewport_sequence: u64,
}

impl Benchmark {
    fn new(bridge: LiveSceneBridge, session: PathBuf) -> Result<Self, String> {
        let (publication, primary_asset, alternate_asset, primary_payload, alternate_payload) =
            benchmark_publication()?;
        Ok(Self {
            bridge,
            session,
            current_publication: publication.publication.clone(),
            objects: publication.scene_objects.clone(),
            interaction: publication.interaction.clone(),
            material_bindings: publication.material_bindings.clone(),
            environment: publication.scene.environment.clone(),
            lights: publication.scene.lights.clone(),
            primary_asset,
            alternate_asset,
            primary_payload,
            alternate_payload,
            generation: 1,
            object_sequence: 0,
            material_sequence: 0,
            light_sequence: 0,
            environment_sequence: 0,
            geometry_sequence: 0,
            camera_sequence: 0,
            viewport_sequence: 0,
            publication,
        })
    }

    fn next_generation(&mut self) -> ModelGeneration {
        self.generation += 1;
        ModelGeneration(self.generation)
    }

    fn wait_for_publication(
        &mut self,
        expected: &PublicationIdentity,
        timeout: Duration,
    ) -> Result<f64, String> {
        let started = Instant::now();
        while started.elapsed() < timeout {
            for event in self.bridge.drain_events() {
                match event {
                    LiveSceneEvent::GenerationUsable(publication) if publication == *expected => {
                        self.current_publication = publication;
                        return Ok(started.elapsed().as_secs_f64() * 1_000.0);
                    }
                    LiveSceneEvent::Failed(error) if error.contains("WrongVersion") => {
                        // A freshly restarted viewer can report a pre-selection
                        // frame while its old pipe state is being discarded.
                        // The packaged endpoint reconnects; acceptance measures
                        // that complete bounded recovery instead of the first
                        // transient protocol error.
                    }
                    LiveSceneEvent::Failed(error) => return Err(error),
                    LiveSceneEvent::Incompatible {
                        host_versions,
                        viewer_versions,
                    } => {
                        return Err(format!(
                            "live protocol versions are incompatible: host={host_versions:?} viewer={viewer_versions:?}"
                        ));
                    }
                    _ => {}
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        Err(format!(
            "viewer did not acknowledge generation {} within {:.1} seconds",
            expected.model_generation,
            timeout.as_secs_f64()
        ))
    }

    fn wait_for_disconnect(&mut self, timeout: Duration) -> Result<(), String> {
        let started = Instant::now();
        while started.elapsed() < timeout {
            if self
                .bridge
                .drain_events()
                .iter()
                .any(|event| matches!(event, LiveSceneEvent::Disconnected))
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(5));
        }
        Err("viewer did not disconnect from the live bridge".to_owned())
    }

    fn wait_for_recovery(
        &mut self,
        expected: &PublicationIdentity,
        timeout: Duration,
    ) -> Result<(), String> {
        let started = Instant::now();
        while started.elapsed() < timeout {
            for event in self.bridge.drain_events() {
                match event {
                    LiveSceneEvent::GenerationUsable(publication) if publication == *expected => {
                        self.current_publication = publication;
                        return Ok(());
                    }
                    LiveSceneEvent::Failed(error) if error.contains("WrongVersion") => {}
                    LiveSceneEvent::Failed(error) => return Err(error),
                    _ => {}
                }
            }
            if let Ok(status) = read_json(&self.session.join("renderer-status.json"))
                && status.get("ready").and_then(Value::as_bool) == Some(true)
                && status
                    .get("active_publication_generation")
                    .and_then(Value::as_str)
                    == Some(expected.model_generation.to_string().as_str())
                && status
                    .get("active_publication_sha256")
                    .and_then(Value::as_str)
                    == Some(expected.publication_sha256.to_string().as_str())
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(2));
        }
        Err(format!(
            "viewer did not recover generation {} within {:.1} seconds",
            expected.model_generation,
            timeout.as_secs_f64()
        ))
    }

    fn wait_for_status(
        &mut self,
        timeout: Duration,
        predicate: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let started = Instant::now();
        while started.elapsed() < timeout {
            for event in self.bridge.drain_events() {
                if let LiveSceneEvent::Failed(error) = event {
                    return Err(error);
                }
            }
            if let Ok(status) = read_json(&self.session.join("renderer-status.json"))
                && predicate(&status)
            {
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(2));
        }
        Err("renderer status did not reach the expected live state".to_owned())
    }

    fn acknowledge(&mut self, publication: PublicationIdentity) -> Result<f64, String> {
        self.wait_for_publication(&publication, Duration::from_secs(5))
    }

    fn submit_quality(&mut self, quality: ViewportQuality) -> Result<Value, String> {
        let expected_quality = match quality {
            ViewportQuality::Interactive => "Interactive",
            ViewportQuality::Settled => "Settled",
        };
        let attempts = if quality == ViewportQuality::Settled {
            3
        } else {
            1
        };
        for _ in 0..attempts {
            self.viewport_sequence += 1;
            let sequence = ViewportSequence(self.viewport_sequence);
            self.bridge
                .submit_viewport(
                    ModelGeneration(self.generation),
                    ViewportStateUpdate {
                        viewport_sequence: sequence,
                        quality,
                        visible: true,
                        render_suspended: false,
                        physical_size: [640, 360],
                        internal_size: [1280, 720],
                        convergence_gate: ModelGeneration(self.generation),
                        cut_walls: Vec::new(),
                        hidden_objects: Vec::new(),
                    },
                )
                .map_err(stringify)?;
            self.bridge.drain_events();
            if let Ok(status) = wait_status(&self.session, Duration::from_secs(1), |status| {
                status.get("quality_mode").and_then(Value::as_str) == Some(expected_quality)
                    && status.get("viewport_sequence").and_then(Value::as_str)
                        == Some(sequence.to_string().as_str())
            }) {
                return Ok(status);
            }
        }
        Err(format!(
            "viewer did not apply {expected_quality} quality after {attempts} converged attempts"
        ))
    }

    fn demonstrate_quality(&mut self) -> Result<QualityTransitionEvidence, String> {
        let interactive = self.submit_quality(ViewportQuality::Interactive)?;
        let settle_started = Instant::now();
        thread::sleep(Duration::from_millis(250));
        let expected_generation = ModelGeneration(self.generation).to_string();
        wait_status(&self.session, Duration::from_secs(2), |status| {
            status
                .get("active_publication_generation")
                .and_then(Value::as_str)
                == Some(expected_generation.as_str())
        })?;
        let settle_delay_ms = settle_started.elapsed().as_secs_f64() * 1_000.0;
        let settled = self.submit_quality(ViewportQuality::Settled)?;
        Ok(QualityTransitionEvidence {
            interactive_observed: interactive.get("quality_mode").and_then(Value::as_str)
                == Some("Interactive"),
            settle_delay_ms,
            settled_observed: settled.get("quality_mode").and_then(Value::as_str)
                == Some("Settled"),
            convergence_gate_matched: settled.get("convergence_gate").and_then(Value::as_str)
                == Some(expected_generation.as_str()),
        })
    }

    fn measure_state_updates(&mut self) -> Result<BTreeMap<String, LatencyDistribution>, String> {
        let mut result = BTreeMap::new();
        result.insert("camera".to_owned(), self.measure_camera()?);
        for class in ["transform", "visibility", "selection", "hover"] {
            let mut samples = Vec::new();
            for sample in 0..STATE_SAMPLES {
                let generation = self.next_generation();
                self.object_sequence += 1;
                match class {
                    "transform" => self.objects[0].transform.translation_cm[0] = sample as f32,
                    "visibility" => self.objects[0].visible = sample % 2 == 0,
                    "selection" => {
                        self.interaction.selected_scene_object_ids = if sample % 2 == 0 {
                            vec![self.objects[0].scene_object_id.clone()]
                        } else {
                            Vec::new()
                        };
                    }
                    "hover" => {
                        self.interaction.hovered_scene_object_id =
                            (sample % 2 == 0).then(|| self.objects[1].scene_object_id.clone());
                    }
                    _ => unreachable!(),
                }
                let publication = self
                    .bridge
                    .submit_scene_objects(
                        generation,
                        ObjectStateSequence(self.object_sequence),
                        self.objects
                            .iter()
                            .filter(|object| !object.scene_object_id.starts_with("architecture:"))
                            .cloned()
                            .collect(),
                        Vec::new(),
                        self.interaction.clone(),
                    )
                    .map_err(stringify)?;
                samples.push(self.acknowledge(publication)?);
            }
            result.insert(
                class.to_owned(),
                LatencyDistribution::from_samples(&samples, 100.0)
                    .ok_or_else(|| format!("{class} produced no latency samples"))?,
            );
        }
        for class in ["material_parameter", "cached_texture"] {
            let mut samples = Vec::new();
            for sample in 0..STATE_SAMPLES {
                let generation = self.next_generation();
                self.material_sequence += 1;
                if class == "material_parameter" {
                    self.material_bindings[0].state.roughness =
                        if sample % 2 == 0 { 0.2 } else { 0.8 };
                } else {
                    let cached = self
                        .material_bindings
                        .last()
                        .and_then(|binding| binding.state.texture_asset_id);
                    self.material_bindings[0].state.texture_asset_id =
                        if sample % 2 == 0 { cached } else { None };
                }
                let publication = self
                    .bridge
                    .submit_materials(
                        generation,
                        MaterialSequence(self.material_sequence),
                        self.material_bindings.clone(),
                    )
                    .map_err(stringify)?;
                samples.push(self.acknowledge(publication)?);
            }
            result.insert(
                class.to_owned(),
                LatencyDistribution::from_samples(&samples, 100.0)
                    .ok_or_else(|| format!("{class} produced no latency samples"))?,
            );
        }
        result.insert("individual_light".to_owned(), self.measure_light()?);
        result.insert("environment_scalar".to_owned(), self.measure_environment()?);
        Ok(result)
    }

    fn measure_camera(&mut self) -> Result<LatencyDistribution, String> {
        let mut samples = Vec::new();
        for sample in 0..STATE_SAMPLES {
            self.camera_sequence += 1;
            let sequence = CameraSequence(self.camera_sequence);
            let started = Instant::now();
            self.bridge
                .submit_camera(
                    ModelGeneration(self.generation),
                    CameraStateUpdate {
                        camera_sequence: sequence,
                        camera_kind: LiveCameraKind::Observer,
                        position_cm: [sample as f32, 500.0, 200.0],
                        forward: [1.0, 0.0, 0.0],
                        up: [0.0, 0.0, 1.0],
                        horizontal_field_of_view_degrees: 60.0,
                        projection_offset: [0.0; 2],
                        time_epoch_millis: sample as i64,
                        sun: None,
                    },
                )
                .map_err(stringify)?;
            self.bridge.drain_events();
            wait_status_field(
                &self.session,
                "live_camera_sequence",
                &sequence.to_string(),
                Duration::from_secs(2),
            )?;
            samples.push(started.elapsed().as_secs_f64() * 1_000.0);
            // Sample at the viewport's input cadence so the asynchronous JSON
            // telemetry publisher is not benchmarked as a 100 Hz event log.
            thread::sleep(Duration::from_millis(16));
        }
        LatencyDistribution::from_samples(&samples, 100.0)
            .ok_or_else(|| "camera produced no latency samples".to_owned())
    }

    fn measure_light(&mut self) -> Result<LatencyDistribution, String> {
        let mut samples = Vec::new();
        for sample in 0..STATE_SAMPLES {
            let generation = self.next_generation();
            self.light_sequence += 1;
            self.lights[0].intensity = if sample % 2 == 0 { 700.0 } else { 900.0 };
            let publication = self
                .bridge
                .submit_lights(
                    generation,
                    LightSequence(self.light_sequence),
                    self.lights.clone(),
                )
                .map_err(stringify)?;
            samples.push(self.acknowledge(publication)?);
        }
        LatencyDistribution::from_samples(&samples, 100.0)
            .ok_or_else(|| "light produced no latency samples".to_owned())
    }

    fn measure_environment(&mut self) -> Result<LatencyDistribution, String> {
        let mut samples = Vec::new();
        for sample in 0..STATE_SAMPLES {
            let generation = self.next_generation();
            self.environment_sequence += 1;
            self.environment.ground_color_linear = if sample % 2 == 0 {
                [0.18, 0.2, 0.22]
            } else {
                [0.2, 0.22, 0.24]
            };
            let publication = self
                .bridge
                .submit_environment(
                    generation,
                    EnvironmentSequence(self.environment_sequence),
                    self.environment.clone(),
                )
                .map_err(stringify)?;
            samples.push(self.acknowledge(publication)?);
        }
        LatencyDistribution::from_samples(&samples, 100.0)
            .ok_or_else(|| "environment produced no latency samples".to_owned())
    }

    fn measure_geometry_updates(
        &mut self,
    ) -> Result<BTreeMap<String, LatencyDistribution>, String> {
        let mut result = BTreeMap::new();
        for class in GeometryBenchmarkClass::ALL {
            let mut samples = Vec::new();
            let furniture_template = (class == GeometryBenchmarkClass::Furniture).then(|| {
                let object = self
                    .objects
                    .iter()
                    .find(|object| object.scene_object_id == class.target_scene_object_id())
                    .expect("the furniture benchmark object must exist")
                    .clone();
                let bindings = self
                    .material_bindings
                    .iter()
                    .filter(|binding| binding.scene_object_id == object.scene_object_id)
                    .cloned()
                    .collect::<Vec<_>>();
                (object, bindings)
            });
            for sample in 0..GEOMETRY_SAMPLES {
                let generation = self.next_generation();
                self.geometry_sequence += 1;
                if let Some((template_object, template_bindings)) = &furniture_template {
                    let target_id = class.target_scene_object_id();
                    let present = self
                        .objects
                        .iter()
                        .any(|object| object.scene_object_id == target_id);
                    let mut next_objects = self.objects.clone();
                    let mut next_bindings = self.material_bindings.clone();
                    let projection = if present {
                        next_objects.retain(|object| object.scene_object_id != target_id);
                        next_bindings.retain(|binding| binding.scene_object_id != target_id);
                        FurnitureGeometryProjection {
                            replacement_scene_object_groups: None,
                            interaction: None,
                            visual_assets: Vec::new(),
                            texture_assets: Vec::new(),
                            scene_objects: Vec::new(),
                            deleted_scene_object_ids: vec![target_id.to_owned()],
                            material_bindings: Vec::new(),
                            payloads: Vec::new(),
                        }
                    } else {
                        next_objects.push(template_object.clone());
                        next_bindings.extend(template_bindings.clone());
                        FurnitureGeometryProjection {
                            replacement_scene_object_groups: None,
                            interaction: None,
                            visual_assets: vec![self.primary_asset.clone()],
                            texture_assets: Vec::new(),
                            scene_objects: vec![template_object.clone()],
                            deleted_scene_object_ids: Vec::new(),
                            material_bindings: template_bindings.clone(),
                            payloads: vec![self.primary_payload.clone()],
                        }
                    };
                    let publication = self
                        .bridge
                        .submit_furniture_geometry(
                            generation,
                            GeometrySequence(self.geometry_sequence),
                            projection,
                        )
                        .map_err(stringify)?;
                    self.objects = next_objects;
                    self.material_bindings = next_bindings;
                    samples.push(self.acknowledge(publication)?);
                    continue;
                }
                let alternate = sample % 2 == 0;
                let asset = if alternate {
                    self.alternate_asset.clone()
                } else {
                    self.primary_asset.clone()
                };
                let payload = if alternate {
                    self.alternate_payload.clone()
                } else {
                    self.primary_payload.clone()
                };
                let target_index = self
                    .objects
                    .iter()
                    .position(|object| object.scene_object_id == class.target_scene_object_id())
                    .ok_or_else(|| {
                        format!(
                            "{} benchmark object is absent",
                            class.target_scene_object_id()
                        )
                    })?;
                let mut next_objects = self.objects.clone();
                next_objects[target_index].visual_asset_id = asset.visual_asset_id;
                let mut bindings = self
                    .material_bindings
                    .iter()
                    .filter(|binding| {
                        binding.scene_object_id == next_objects[target_index].scene_object_id
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                for binding in &mut bindings {
                    binding.family = asset.sections[binding.section_index as usize].family;
                }
                let (texture_assets, texture_payloads) =
                    if class == GeometryBenchmarkClass::NewTexture {
                        let payload = new_png_payload(sample);
                        let digest = Sha256Digest::of(&payload.bytes);
                        for binding in &mut bindings {
                            binding.state.texture_asset_id = Some(digest);
                        }
                        (
                            vec![TextureVisualAsset {
                                texture_asset_id: digest,
                                texture_file: payload.logical_name.clone(),
                                texture_revision: digest,
                            }],
                            vec![payload],
                        )
                    } else {
                        (Vec::new(), Vec::new())
                    };
                let mut payloads = vec![payload];
                payloads.extend(texture_payloads);
                let mut next_bindings = self.material_bindings.clone();
                next_bindings.retain(|binding| {
                    binding.scene_object_id != next_objects[target_index].scene_object_id
                });
                next_bindings.extend(bindings.clone());
                let publication = if class.uses_architecture_path() {
                    self.bridge.submit_geometry(
                        generation,
                        GeometrySequence(self.geometry_sequence),
                        LiveArchitectureProjection {
                            visual_assets: vec![asset],
                            scene_objects: next_objects
                                .iter()
                                .filter(|object| {
                                    object.scene_object_id.starts_with("architecture:")
                                })
                                .cloned()
                                .collect(),
                            texture_assets,
                            material_bindings: next_bindings
                                .iter()
                                .filter(|binding| {
                                    binding.scene_object_id.starts_with("architecture:")
                                })
                                .cloned()
                                .collect(),
                            payloads,
                            migrated_source_ids: Vec::new(),
                            hidden_scene_object_ids: Vec::new(),
                        },
                    )
                } else {
                    self.bridge.submit_furniture_geometry(
                        generation,
                        GeometrySequence(self.geometry_sequence),
                        FurnitureGeometryProjection {
                            replacement_scene_object_groups: None,
                            interaction: None,
                            visual_assets: vec![asset],
                            texture_assets,
                            scene_objects: vec![next_objects[target_index].clone()],
                            deleted_scene_object_ids: Vec::new(),
                            material_bindings: bindings,
                            payloads,
                        },
                    )
                }
                .map_err(stringify)?;
                self.objects = next_objects;
                self.material_bindings = next_bindings;
                samples.push(self.acknowledge(publication)?);
            }
            result.insert(
                class.report_name().to_owned(),
                LatencyDistribution::from_samples(&samples, 250.0).ok_or_else(|| {
                    format!("{} produced no latency samples", class.report_name())
                })?,
            );
        }
        Ok(result)
    }

    fn measure_navigation_frames(&mut self, session: &Path) -> Result<FrameDistribution, String> {
        self.submit_quality(ViewportQuality::Interactive)?;
        let navigation_started = Instant::now();
        let mut frame_ms = Vec::new();
        let mut fps = Vec::new();
        while navigation_started.elapsed() < Duration::from_secs(3) {
            self.camera_sequence += 1;
            self.bridge
                .submit_camera(
                    ModelGeneration(self.generation),
                    CameraStateUpdate {
                        camera_sequence: CameraSequence(self.camera_sequence),
                        camera_kind: LiveCameraKind::Observer,
                        position_cm: [self.camera_sequence as f32, 500.0, 200.0],
                        forward: [1.0, 0.0, 0.0],
                        up: [0.0, 0.0, 1.0],
                        horizontal_field_of_view_degrees: 60.0,
                        projection_offset: [0.0; 2],
                        time_epoch_millis: self.camera_sequence as i64,
                        sun: None,
                    },
                )
                .map_err(stringify)?;
            self.bridge.drain_events();
            if let Ok(status) = read_json(&session.join("renderer-status.json")) {
                if let Some(value) = status.get("average_frame_ms").and_then(Value::as_f64) {
                    frame_ms.push(value);
                }
                if let Some(value) = status.get("fps").and_then(Value::as_f64) {
                    fps.push(value);
                }
            }
            thread::sleep(Duration::from_millis(16));
        }
        let sample_window_ms = navigation_started.elapsed().as_secs_f64() * 1_000.0;
        self.demonstrate_quality()?;
        let latency = LatencyDistribution::from_samples(&frame_ms, 20.0)
            .ok_or_else(|| "viewer exposed no frame samples".to_owned())?;
        let average_fps = fps.iter().sum::<f64>() / fps.len().max(1) as f64;
        Ok(FrameDistribution {
            sample_count: latency.sample_count,
            sample_window_ms,
            p50_ms: latency.p50_ms,
            p95_ms: latency.p95_ms,
            peak_ms: latency.peak_ms,
            average_fps,
            target_met: average_fps >= 60.0 && latency.p95_ms <= 20.0,
        })
    }
}

fn benchmark_publication() -> Result<
    (
        CompleteScenePublication,
        VisualAsset,
        VisualAsset,
        ImmutablePayload,
        ImmutablePayload,
    ),
    String,
> {
    let primary_payload = geometry_payload("benchmark-primary.bin", 0.0);
    let alternate_payload = geometry_payload("benchmark-alternate.bin", 0.01);
    let material = benchmark_material();
    let section = UnrealMeshSection {
        name: "benchmark".to_owned(),
        vertex_count: (TRIANGLES_PER_OBJECT * 3) as u32,
        index_count: (TRIANGLES_PER_OBJECT * 3) as u32,
        vertex_byte_offset: 0,
        index_byte_offset: (TRIANGLES_PER_OBJECT * 3 * 8 * 4) as u64,
        material,
    };
    let primary_asset = VisualAsset::from_geometry(
        primary_payload.logical_name.clone(),
        vec![section.clone()],
        &primary_payload.bytes,
    )
    .map_err(stringify)?;
    let mut alternate_section = section;
    alternate_section.material.two_sided = true;
    let alternate_asset = VisualAsset::from_geometry(
        alternate_payload.logical_name.clone(),
        vec![alternate_section],
        &alternate_payload.bytes,
    )
    .map_err(stringify)?;
    let objects = (0..SCENE_OBJECT_COUNT)
        .map(|index| SceneObject {
            scene_object_id: index
                .checked_sub(SCENE_OBJECT_COUNT - GeometryBenchmarkClass::ALL.len())
                .and_then(|special_index| GeometryBenchmarkClass::ALL.get(special_index))
                .map_or_else(
                    || format!("furniture:benchmark:{index:04}"),
                    |class| class.target_scene_object_id().to_owned(),
                ),
            visual_asset_id: primary_asset.visual_asset_id,
            transform: SceneObjectTransform {
                translation_cm: [
                    (index % 40) as f32 * 150.0,
                    (index / 40) as f32 * 150.0,
                    0.0,
                ],
                ..SceneObjectTransform::IDENTITY
            },
            visible: true,
        })
        .collect::<Vec<_>>();
    let environment = UnrealEnvironment {
        surroundings_preset: "default".to_owned(),
        surroundings_vegetation_instances: Vec::new(),
        site_boundary: None,
        terrain_presented: false,
        hide_surroundings: false,
        ground_color_linear: [0.18, 0.2, 0.16],
        sky_color_linear: [0.42, 0.62, 0.84],
        light_color_linear: [0.8, 0.78, 0.72],
        drawing_mode: "fill".to_owned(),
        walls_alpha: 1.0,
    };
    let light = UnrealLight {
        light_id: "benchmark-light".to_owned(),
        kind: "point".to_owned(),
        owner_id: Some("fixture".to_owned()),
        visible: true,
        intensity: 800.0,
        color_linear: [1.0, 0.92, 0.8],
        position_cm: Some([3_000.0, 2_000.0, 500.0]),
        direction: None,
        source_radius_cm: Some(25.0),
        attenuation_radius_cm: Some(8_000.0),
    };
    let scene = UnrealSceneSnapshot {
        protocol_version: PROTOCOL_VERSION,
        sequence: 1,
        base_sequence: 0,
        coordinate_system: "Unreal centimetres".to_owned(),
        source_scene_key: [19; 7],
        rendering: UnrealRenderingFeatures::default(),
        environment_revision: "ticket-19".to_owned(),
        environment,
        geometry_file: "compatibility-empty.bin".to_owned(),
        groups: Vec::new(),
        retained_groups: Vec::new(),
        lights_revision: "ticket-19".to_owned(),
        lights: vec![light],
    };
    let compatibility = ImmutablePayload {
        logical_name: scene.geometry_file.clone(),
        kind: PayloadKind::GeometryBin,
        format_version: 1,
        bytes: Arc::from(*b"SH3D"),
    };
    let draft = CompleteScenePublication::new_with_furniture_scene(
        ModelGeneration(1),
        scene.clone(),
        vec![primary_asset.clone()],
        objects.clone(),
        Vec::new(),
        SceneInteractionState::default(),
        vec![compatibility.clone(), primary_payload.clone()],
    )
    .map_err(stringify)?;
    let texture_bytes = encoded_png([80, 140, 210, 255])?;
    let texture_id = Sha256Digest::of(&texture_bytes);
    let texture_asset = TextureVisualAsset {
        texture_asset_id: texture_id,
        texture_file: "benchmark-cached.png".to_owned(),
        texture_revision: texture_id,
    };
    let mut material_bindings = draft.material_bindings;
    material_bindings
        .last_mut()
        .expect("benchmark has material bindings")
        .state
        .texture_asset_id = Some(texture_id);
    let texture_payload = ImmutablePayload {
        logical_name: texture_asset.texture_file.clone(),
        kind: PayloadKind::TexturePng,
        format_version: 1,
        bytes: texture_bytes,
    };
    let publication = CompleteScenePublication::new_with_materials(
        ModelGeneration(1),
        scene,
        vec![primary_asset.clone()],
        objects,
        Vec::new(),
        SceneInteractionState::default(),
        vec![texture_asset],
        material_bindings,
        vec![compatibility, primary_payload.clone(), texture_payload],
    )
    .map_err(stringify)?;
    Ok((
        publication,
        primary_asset,
        alternate_asset,
        primary_payload,
        alternate_payload,
    ))
}

fn geometry_payload(name: &str, offset: f32) -> ImmutablePayload {
    let vertex_count = TRIANGLES_PER_OBJECT * 3;
    let mut bytes = Vec::with_capacity(vertex_count * 8 * 4 + vertex_count * 4);
    for vertex in 0..vertex_count {
        let triangle = vertex / 3;
        let corner = vertex % 3;
        let x = (triangle % 100) as f32 * 2.0 + offset;
        let y = (triangle / 100) as f32 * 2.0;
        let position = match corner {
            0 => [x, y, 0.0],
            1 => [x + 1.0, y, 0.0],
            _ => [x, y + 1.0, 0.0],
        };
        for value in position
            .into_iter()
            .chain([0.0, 0.0, 1.0])
            .chain([corner as f32 * 0.5, (corner / 2) as f32])
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    for index in 0..vertex_count as u32 {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    ImmutablePayload {
        logical_name: name.to_owned(),
        kind: PayloadKind::GeometryBin,
        format_version: 1,
        bytes: bytes.into(),
    }
}

fn benchmark_material() -> UnrealMaterial {
    UnrealMaterial {
        optical_surface: None,
        base_color_linear: [0.65, 0.68, 0.72, 1.0],
        alpha_mode: UnrealAlphaMode::Opaque,
        thin_translucent: false,
        roughness: 0.55,
        specular: 0.5,
        metallic: 0.0,
        opacity: 1.0,
        two_sided: false,
        casts_shadow: true,
        texture_file: None,
        normal_texture_file: None,
        roughness_texture_file: None,
        metallic_texture_file: None,
        metallic_roughness_packed: false,
        occlusion_texture_file: None,
        emissive_texture_file: None,
        emissive_color_linear: None,
        opacity_texture_file: None,
        height_texture_file: None,
    }
}

fn new_png_payload(sample: usize) -> ImmutablePayload {
    ImmutablePayload {
        logical_name: format!("benchmark-new-texture-{sample}.png"),
        kind: PayloadKind::TexturePng,
        format_version: 1,
        bytes: encoded_png([210, 90, 50 + sample as u8, 255]).expect("fixed PNG encoding succeeds"),
    }
}

fn encoded_png(color: [u8; 4]) -> Result<Arc<[u8]>, String> {
    encode_rgba_texture_png(1, 1, &color)
        .map(Into::into)
        .map_err(|error| error.to_string())
}

fn launch_viewer(viewer: &Path, session: &Path, session_id: SessionId) -> Result<Child, String> {
    let mut command = Command::new(viewer);
    command
        .arg(format!("-Sh3dSession={}", session.display()))
        .arg(format!("-Sh3dSessionId={session_id}"))
        .args([
            "-windowed",
            "-ResX=1280",
            "-ResY=720",
            "-NoSplash",
            "-NoLoadingScreen",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .spawn()
        .map_err(|error| format!("can't launch {}: {error}", viewer.display()))
}

fn wait_status(
    session: &Path,
    timeout: Duration,
    predicate: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if let Ok(status) = read_json(&session.join("renderer-status.json"))
            && predicate(&status)
        {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err("renderer status did not reach the expected state".to_owned())
}

fn wait_status_field(
    session: &Path,
    field: &str,
    expected: &str,
    timeout: Duration,
) -> Result<(), String> {
    wait_status(session, timeout, |status| {
        status.get(field).and_then(Value::as_str) == Some(expected)
    })
    .map(|_| ())
}

fn read_json(path: &Path) -> Result<Value, String> {
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

fn required_number(status: &Value, field: &str) -> Result<u64, String> {
    status
        .get(field)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("renderer status is missing required numeric field {field:?}"))
}

fn stringify(error: impl ToString) -> String {
    error.to_string()
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn stop(&mut self) -> Result<(), String> {
        if let Some(mut child) = self.0.take() {
            child.kill().map_err(|error| error.to_string())?;
            child.wait().map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_renderer_metrics_reject_absent_fields_instead_of_becoming_zero() {
        let status = serde_json::json!({"runtime_shader_compiles": 0});

        assert_eq!(
            required_number(&status, "runtime_shader_compiles").unwrap(),
            0
        );
        assert!(required_number(&status, "geometry_update_full_scene_rebuilds").is_err());
    }

    #[test]
    fn geometry_benchmark_classes_have_distinct_targets_and_protocol_paths() {
        let classes = GeometryBenchmarkClass::ALL;
        let targets = classes
            .iter()
            .map(|class| class.target_scene_object_id())
            .collect::<std::collections::BTreeSet<_>>();

        assert_eq!(targets.len(), classes.len());
        assert!(!GeometryBenchmarkClass::Furniture.uses_architecture_path());
        assert!(GeometryBenchmarkClass::Wall.uses_architecture_path());
        assert!(GeometryBenchmarkClass::Room.uses_architecture_path());
        assert!(GeometryBenchmarkClass::Opening.uses_architecture_path());
        assert!(!GeometryBenchmarkClass::Mesh.uses_architecture_path());
    }

    #[test]
    fn procedural_benchmark_is_exactly_the_target_scale_and_project_owned() {
        let (publication, primary, alternate, _, _) = benchmark_publication().unwrap();

        assert_eq!(publication.scene_objects.len(), SCENE_OBJECT_COUNT);
        assert_eq!(
            publication
                .scene_objects
                .iter()
                .map(|object| object.scene_object_id.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            SCENE_OBJECT_COUNT
        );
        assert_eq!(
            primary.sections[0].index_count as usize / 3,
            TRIANGLES_PER_OBJECT
        );
        assert_eq!(VISIBLE_TRIANGLE_COUNT, 5_000_000);
        assert_ne!(primary.visual_asset_id, alternate.visual_asset_id);
        assert_ne!(primary.sections[0].family, alternate.sections[0].family);
        assert!(publication.payloads.iter().all(|payload| {
            payload.logical_name.starts_with("benchmark")
                || payload.logical_name == "compatibility-empty.bin"
        }));
    }
}
