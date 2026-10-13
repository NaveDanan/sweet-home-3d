//! Runtime interchange between the Rust Sweet Home 3D port and the packaged
//! Unreal Engine architectural viewer.
//!
//! The bridge deliberately consumes `RasterScene`: at that point room, wall,
//! furniture, texture, visibility and material resolution have already been
//! performed by the parity port. Unreal receives renderer-neutral triangles in
//! centimetres and is responsible only for high-fidelity presentation.

pub mod cinematic;
pub mod live_ipc;
pub mod live_runtime;

pub use cinematic::*;

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use sh3d_photo::PhotoSunSky;
use sh3d_render::{
    RasterAppearanceSlotBinding, RasterCullFace, RasterMaterialBinding, RasterScene,
    RasterTextureBinding, RasterTriangle, RasterVertex,
};
use sh3d_scene::{
    FurnitureSceneState, SceneCamera, SceneCameraKind, SceneDrawingMode, SceneFurnitureModels,
    SceneGraph, SceneLightKind, SceneLightScope, SceneNode, SceneNodeKind,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    fs::File,
    io::{self, BufWriter, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const PROTOCOL_VERSION: u32 = 3;
pub const OPTICAL_SCENE_FORMAT_VERSION: u32 = 4;
pub const RENDERER_STATUS_FILE: &str = "renderer-status.json";
pub const WGPU_FALLBACK_EVIDENCE_ENV: &str = "SH3D_WGPU_FALLBACK_EVIDENCE";
pub const CAMERA_FEEDBACK_FILE: &str = "camera-out.json";
/// Pointer state of the navigation pad the Unreal HUD paints. The embedded
/// child window is click-through, so Unreal never sees the pointer and the
/// host has to publish which pad control is hovered and which one is held.
pub const NAVIGATION_STATE_FILE: &str = "navigation-state.json";
/// Print still handshake: the host publishes the request, the viewer answers
/// with the result file after writing the PNG it names.
pub const PRINT_CAPTURE_REQUEST_FILE: &str = "print-capture-request.json";
pub const PRINT_CAPTURE_RESULT_FILE: &str = "print-capture.json";
/// Largest still edge the host accepts from the viewer.
pub const MAX_PRINT_CAPTURE_DIMENSION: u32 = 8192;
const LINE_GROUP_KEY: &str = "lines";
const UNREAL_LINE_HALF_WIDTH_CM: f32 = 0.5;

/// Arguments passed by the Live 3D Viewport workflow when it starts a peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnrealPeerLaunch {
    pub session_dir: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// Stable process result used by native and controllable peer adapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnrealPeerExit {
    pub code: Option<i32>,
}

/// One running Unreal peer. Implementations may own a native child process or
/// a test thread, but callers observe the same lifecycle.
pub trait UnrealPeerProcess: Send {
    fn process_id(&self) -> Option<u32>;
    fn try_wait(&mut self) -> io::Result<Option<UnrealPeerExit>>;
    fn kill(&mut self) -> io::Result<()>;
    fn wait(&mut self) -> io::Result<UnrealPeerExit>;
}

/// Adapter seam used to start the real packaged viewer or a controllable fake
/// against the same versioned bridge behavior.
pub trait UnrealPeerAdapter: Send + Sync {
    fn launch(&self, launch: UnrealPeerLaunch) -> Result<Box<dyn UnrealPeerProcess>, String>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnrealRendererStatus {
    pub protocol_version: u32,
    pub renderer: String,
    pub ready: bool,
    pub engine_version: String,
    pub rhi: String,
    pub hardware_ray_tracing: bool,
    pub lumen_global_illumination: bool,
    pub lumen_reflections: bool,
    pub nanite: bool,
    pub virtual_shadow_maps: bool,
    pub megalights: bool,
    pub section_count: u32,
    pub triangle_count: u64,
    pub scene_sequence: u64,
    pub camera_sequence: u64,
    /// Set by the viewer when it received an incremental scene update whose
    /// base generation it no longer holds. The host answers with a full
    /// snapshot instead of another delta.
    #[serde(default)]
    pub needs_full_scene: bool,
    /// Mesh groups the viewer rebuilt for the generation it is displaying, and
    /// the ones it kept. Together they show how much of the home an edit
    /// actually cost.
    #[serde(default)]
    pub rebuilt_groups: u32,
    #[serde(default)]
    pub retained_groups: u32,
    /// Microseconds the viewer spent turning the last generation into
    /// components.
    #[serde(default)]
    pub scene_build_micros: u64,
    /// Live registries applied atomically by the named-pipe bridge. These
    /// remain zero when the packaged viewer is only displaying the legacy
    /// protocol-v3 manifest fallback.
    #[serde(default)]
    pub visual_asset_count: u32,
    #[serde(default)]
    pub scene_object_count: u32,
    #[serde(default)]
    pub stable_light_count: u32,
    #[serde(default)]
    pub active_publication_generation: String,
    #[serde(default)]
    pub active_publication_sha256: String,
    /// Persistent reason the live Complete Scene or recovery snapshot was
    /// rejected. The packaged viewer keeps this populated until a publication
    /// becomes usable so manifest readiness cannot hide a failed live path.
    #[serde(default)]
    pub last_live_rejection: String,
    #[serde(default)]
    pub viewport_sequence: String,
    #[serde(default)]
    pub convergence_gate: String,
    #[serde(default)]
    pub quality_mode: String,
    #[serde(default)]
    pub lumen_hit_lighting: bool,
    #[serde(default)]
    pub lumen_mode: String,
    #[serde(default)]
    pub physical_width: u32,
    #[serde(default)]
    pub physical_height: u32,
    #[serde(default)]
    pub internal_width: u32,
    #[serde(default)]
    pub internal_height: u32,
    #[serde(default)]
    pub rendering_suspended: bool,
    /// The viewer answers `PRINT_CAPTURE_REQUEST_FILE`. Older packaged viewers
    /// omit it, and the host then prints its own 3D raster.
    #[serde(default)]
    pub print_capture: bool,
    /// The viewer answers `CINEMATIC_CAPTURE_REQUEST_FILE`: photos and videos
    /// can be rendered by Unreal from any camera. Older packaged viewers omit
    /// it, and the host renders them on the CPU.
    #[serde(default)]
    pub cinematic_capture: bool,
    /// The GPU and RHI allow the path tracer; otherwise cinematic captures
    /// settle Lumen instead.
    #[serde(default)]
    pub path_tracing: bool,
    /// A cinematic capture is rendering; the live view shows its frames.
    #[serde(default)]
    pub cinematic_capture_active: bool,
    /// Bytes of dedicated GPU memory, sizing the largest capture the viewer
    /// renders at once; zero when unknown.
    #[serde(default)]
    pub dedicated_video_memory: u64,
    pub message: String,
}

impl UnrealRendererStatus {
    /// Returns the generation only when the viewer reports one canonical live
    /// publication identity. An empty digest is the legacy manifest fallback,
    /// even if that fallback reports itself ready.
    #[must_use]
    pub fn active_live_publication_generation(&self) -> Option<u64> {
        if self.active_publication_generation.len() != 16
            || self.active_publication_sha256.len() != 64
            || !self
                .active_publication_generation
                .bytes()
                .chain(self.active_publication_sha256.bytes())
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return None;
        }
        let generation = u64::from_str_radix(&self.active_publication_generation, 16).ok()?;
        (generation != 0).then_some(generation)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealSceneSnapshot {
    pub protocol_version: u32,
    pub sequence: u64,
    /// Generation this snapshot updates, or `0` when it describes the whole
    /// scene. A delta only carries the mesh groups that actually changed; the
    /// viewer keeps the components it already built for `retained_groups`.
    pub base_sequence: u64,
    pub coordinate_system: String,
    pub source_scene_key: [u64; 7],
    pub rendering: UnrealRenderingFeatures,
    /// Changes whenever `environment` changes, so the viewer can keep its
    /// atmosphere, sky light capture and cooked environment meshes alive
    /// across ordinary furniture edits. Hashes travel as hexadecimal text
    /// because a JSON number cannot round-trip 64 bits.
    pub environment_revision: String,
    pub environment: UnrealEnvironment,
    pub geometry_file: String,
    /// Mesh groups carried by this snapshot. Each group is one home object, so
    /// moving a single piece of furniture only republishes that object.
    pub groups: Vec<UnrealMeshGroup>,
    /// Keys of the groups that are unchanged since `base_sequence` and are
    /// therefore absent from `groups`.
    pub retained_groups: Vec<String>,
    /// Changes whenever `lights` changes.
    pub lights_revision: String,
    pub lights: Vec<UnrealLight>,
}

/// All geometry of a single home object, split into one section per material.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealMeshGroup {
    pub key: String,
    /// Content hash of every triangle of the group. Equal revisions mean the
    /// viewer may keep the components it already built.
    pub revision: String,
    /// Furniture is edited at runtime and must not enter Unreal's static scene.
    /// Re-registering a static component invalidates scene-wide Lumen state.
    #[serde(default)]
    pub dynamic: bool,
    pub sections: Vec<UnrealMeshSection>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealRenderingFeatures {
    pub lumen_global_illumination: bool,
    pub lumen_reflections: bool,
    pub hardware_ray_tracing: bool,
    pub nanite: bool,
    pub virtual_shadow_maps: bool,
    pub temporal_super_resolution: bool,
    pub megalights: bool,
    pub sky_atmosphere: bool,
    pub volumetric_clouds: bool,
    pub volumetric_fog: bool,
    pub real_time_sky_capture: bool,
}

impl Default for UnrealRenderingFeatures {
    fn default() -> Self {
        Self {
            lumen_global_illumination: true,
            lumen_reflections: true,
            hardware_ray_tracing: true,
            nanite: true,
            virtual_shadow_maps: true,
            temporal_super_resolution: true,
            megalights: true,
            sky_atmosphere: true,
            volumetric_clouds: true,
            volumetric_fog: true,
            real_time_sky_capture: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealEnvironment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realistic_sky: Option<sh3d_core::sky::SkySimulation>,
    #[serde(default)]
    pub surroundings_preset: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surroundings_vegetation_instances: Vec<sh3d_core::SurroundingsVegetationInstance>,
    #[serde(default)]
    pub site_boundary: Option<[f32; 5]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub terrain_presented: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hide_surroundings: bool,
    pub ground_color_linear: [f32; 3],
    pub sky_color_linear: [f32; 3],
    pub light_color_linear: [f32; 3],
    pub drawing_mode: String,
    pub walls_alpha: f32,
}

impl UnrealEnvironment {
    /// Whether moving from `self` to `next` replaces static scenery (presets,
    /// site clipping, or terrain presentation) and therefore cannot travel as
    /// an Environment State Update: the viewer only swaps those meshes on a
    /// complete geometry publication.
    #[must_use]
    pub fn requires_geometry_publication(&self, next: &Self) -> bool {
        self.surroundings_preset != next.surroundings_preset
            || self.surroundings_vegetation_instances != next.surroundings_vegetation_instances
            || self.site_boundary != next.site_boundary
            || self.terrain_presented != next.terrain_presented
            || self.hide_surroundings != next.hide_surroundings
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealMeshSection {
    pub name: String,
    pub vertex_count: u32,
    pub index_count: u32,
    pub vertex_byte_offset: u64,
    pub index_byte_offset: u64,
    pub material: UnrealMaterial,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealMaterial {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optical_surface: Option<sh3d_scene::OpticalSurface>,
    pub base_color_linear: [f32; 4],
    pub alpha_mode: UnrealAlphaMode,
    /// Selects the optical ThinTranslucent shader family for glass/crystal.
    #[serde(default, skip_serializing_if = "is_false")]
    pub thin_translucent: bool,
    pub roughness: f32,
    pub specular: f32,
    pub metallic: f32,
    pub opacity: f32,
    pub two_sided: bool,
    /// Translucent architectural surfaces must not become opaque blockers in
    /// Virtual Shadow Maps, MegaLights, Lumen distance fields, or hardware ray
    /// tracing. Masked materials still cast alpha-tested shadows.
    pub casts_shadow: bool,
    pub texture_file: Option<String>,
    pub normal_texture_file: Option<String>,
    pub roughness_texture_file: Option<String>,
    pub metallic_texture_file: Option<String>,
    #[serde(default)]
    pub metallic_roughness_packed: bool,
    pub occlusion_texture_file: Option<String>,
    pub emissive_texture_file: Option<String>,
    /// Authored linear HDR radiance. Missing preserves legacy map-only gain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_color_linear: Option<[f32; 3]>,
    pub opacity_texture_file: Option<String>,
    /// Grayscale height map driving parallax in the Unreal surface material.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_texture_file: Option<String>,
}

impl UnrealMaterial {
    pub fn texture_files(&self) -> impl Iterator<Item = &String> {
        [
            self.texture_file.as_ref(),
            self.normal_texture_file.as_ref(),
            self.roughness_texture_file.as_ref(),
            self.metallic_texture_file.as_ref(),
            self.occlusion_texture_file.as_ref(),
            self.emissive_texture_file.as_ref(),
            self.opacity_texture_file.as_ref(),
            self.height_texture_file.as_ref(),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UnrealAlphaMode {
    Opaque,
    Masked,
    Translucent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextureAlphaMode {
    Opaque,
    Masked,
    Blended,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealLight {
    pub light_id: String,
    pub kind: String,
    pub owner_id: Option<String>,
    pub visible: bool,
    pub intensity: f32,
    pub color_linear: [f32; 3],
    pub position_cm: Option<[f32; 3]>,
    pub direction: Option<[f32; 3]>,
    pub source_radius_cm: Option<f32>,
    pub attenuation_radius_cm: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCameraSnapshot {
    pub protocol_version: u32,
    pub sequence: u64,
    pub kind: String,
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub horizontal_field_of_view_degrees: f32,
    #[serde(default, skip_serializing_if = "projection_offset_is_zero")]
    pub projection_offset: [f32; 2],
    pub time_epoch_millis: i64,
    pub sun_direction: Option<[f32; 3]>,
    pub sun_color_linear: Option<[f32; 3]>,
    pub daylight: Option<bool>,
}

pub(crate) fn projection_offset_is_zero(offset: &[f32; 2]) -> bool {
    *offset == [0.0; 2]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UnrealCameraFeedback {
    pub protocol_version: u32,
    pub sequence: u64,
    pub source_sequence: u64,
    pub kind: String,
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub horizontal_field_of_view_degrees: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct UnrealNavigationState {
    pub protocol_version: u32,
    pub sequence: u64,
    /// Name of the pad control under the pointer, or an empty string.
    pub hovered: String,
    /// Name of the pad control held down, or an empty string.
    pub pressed: String,
    /// Host-owned visibility for the native info overlay. Omission keeps the
    /// legacy viewer's local visibility; repeated values are idempotent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info_panel_visible: Option<bool>,
}

/// Host request for one still of the viewer's current view, printed as the 3D
/// page while Unreal presents the 3D view.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct UnrealPrintCaptureRequest {
    pub protocol_version: u32,
    pub sequence: u64,
}

/// Viewer answer to the request with the same sequence: either a PNG named by
/// `print_capture_file_name` in the session directory, or an error.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct UnrealPrintCaptureResult {
    pub protocol_version: u32,
    pub sequence: u64,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub error: String,
}

/// Decoded straight-alpha RGBA still returned by the viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnrealPrintStill {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MaterialKey {
    appearance_slot: u64,
    alpha_family: u8,
    two_sided: bool,
    thin_translucent: bool,
    // One paint surface can contain distinct authored materials (tile/grout).
    // Keep its appearance slot for editing, and group by exact material values.
    surface_material: Option<SectionMaterialKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SectionMaterialKey {
    color: [u32; 4],
    texture: Option<usize>,
    parameters: Option<SectionMaterialParameters>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SectionMaterialParameters {
    optical_surface: Option<(sh3d_scene::OpticalSurfaceMode, u32)>,
    ambient: [u32; 3],
    specular: [u32; 3],
    shininess: u32,
    roughness: u32,
    metallic: u32,
    technical_textures: [Option<usize>; 7],
    emissive_color_linear: Option<[u32; 3]>,
}

struct SectionBuilder {
    material: UnrealMaterial,
    positions_cm: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uv0: Vec<[f32; 2]>,
    indices: Vec<u32>,
    vertex_indices: FxHashMap<PackedVertexKey, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct PackedVertexKey {
    position: [u32; 3],
    normal: [u32; 3],
    uv: [u32; 2],
}

/// Snapshot of what the viewer holds after applying one exported generation.
///
/// The host keeps the state of every generation the viewer might still be
/// running, and bases the next export on the one it acknowledged. That is what
/// lets a delta be applied without the viewer ever having to re-read geometry
/// it already turned into components.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneExportState {
    pub sequence: u64,
    scene_format_version: u32,
    groups: BTreeMap<String, u64>,
    environment_revision: u64,
    lights_revision: u64,
}

/// Local geometry and initial object state for one furniture instance.
///
/// Geometry payloads are content-addressed and independent of placement. The
/// caller may merge them into a complete live publication and later send only
/// the `scene_object` transform through the State Update channel.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveFurnitureProjection {
    pub visual_asset: live_ipc::VisualAsset,
    pub scene_object: live_ipc::SceneObject,
    pub texture_assets: Vec<live_ipc::TextureVisualAsset>,
    pub material_bindings: Vec<live_ipc::MaterialBinding>,
    pub payloads: Vec<live_ipc::ImmutablePayload>,
}

/// Complete local-geometry furniture projection for one live publication.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveFurnitureSceneProjection {
    pub visual_assets: Vec<live_ipc::VisualAsset>,
    pub scene_objects: Vec<live_ipc::SceneObject>,
    pub scene_object_groups: Vec<live_ipc::SceneObjectGroup>,
    pub interaction: live_ipc::SceneInteractionState,
    pub texture_assets: Vec<live_ipc::TextureVisualAsset>,
    pub material_bindings: Vec<live_ipc::MaterialBinding>,
    pub payloads: Vec<live_ipc::ImmutablePayload>,
    /// Leaf source IDs removed from the compatibility world-space snapshot.
    pub migrated_source_ids: Vec<String>,
}

/// Stable local-geometry architecture registry for a complete live generation.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveArchitectureProjection {
    pub visual_assets: Vec<live_ipc::VisualAsset>,
    pub scene_objects: Vec<live_ipc::SceneObject>,
    pub texture_assets: Vec<live_ipc::TextureVisualAsset>,
    pub material_bindings: Vec<live_ipc::MaterialBinding>,
    pub payloads: Vec<live_ipc::ImmutablePayload>,
    pub migrated_source_ids: Vec<String>,
    pub hidden_scene_object_ids: Vec<String>,
}

/// Projects all generated wall and room mesh parts into stable local Scene
/// Objects. Model-front opening refill meshes already carry their wall's
/// source identity and are folded into the same object.
pub fn project_live_architecture(
    graph: &SceneGraph,
    scene: &RasterScene,
) -> Result<LiveArchitectureProjection, live_ipc::LiveIpcError> {
    let mut traces = sh3d_render::wall_view::wall_trace_scene(graph, scene);
    let first_trace_key = scene
        .triangles
        .iter()
        .map(|triangle| triangle.key)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    for triangle in &mut traces.triangles {
        triangle.key += first_trace_key;
    }
    let mut owners = BTreeMap::<u64, (String, &'static str, bool)>::new();
    let mut ceiling_groups = BTreeMap::new();
    for node in graph.nodes_depth_first() {
        let kind = match node.kind {
            SceneNodeKind::Wall(_) => "wall",
            SceneNodeKind::Room(_) => "room",
            SceneNodeKind::Label(_) => "label",
            _ => continue,
        };
        let Some(source_id) = node.source_id.as_ref() else {
            continue;
        };
        let group = sh3d_render::raster_group_id(source_id);
        if let SceneNodeKind::Room(room) = &node.kind {
            let ceiling_group =
                sh3d_render::raster_group_id(&format!("wall-ceiling:{source_id}").into());
            ceiling_groups.insert(
                group,
                (
                    ceiling_group,
                    node.transform.translation_cm.y + room.ceiling_height_cm * 0.5,
                ),
            );
            owners.insert(
                ceiling_group,
                (
                    source_id.as_str().to_owned(),
                    "ceiling",
                    node.visibility.effective,
                ),
            );
        }
        if kind == "wall" {
            owners.insert(
                sh3d_render::raster_group_id(&sh3d_render::wall_view::wall_trace_id(source_id)),
                (
                    source_id.as_str().to_owned(),
                    "wall-trace",
                    node.visibility.effective,
                ),
            );
        }
        if let Some((other, _, _)) = owners.insert(
            group,
            (
                source_id.as_str().to_owned(),
                kind,
                node.visibility.effective,
            ),
        ) && other != source_id.as_str()
        {
            return Err(live_ipc::LiveIpcError::Invalid(format!(
                "architecture raster ownership collision between {other} and {}",
                source_id.as_str()
            )));
        }
    }
    for (&group, source) in &scene.surroundings_groups {
        if owners
            .insert(group, (source.clone(), "surroundings", true))
            .is_some()
        {
            return Err(live_ipc::LiveIpcError::Invalid(
                "surroundings raster ownership collision".into(),
            ));
        }
    }
    let mut runs_by_owner = BTreeMap::<u64, Vec<&[RasterTriangle]>>::new();
    for (group, triangles) in group_triangle_runs(scene) {
        if owners.contains_key(&group) {
            if let Some(&(ceiling_group, threshold)) = ceiling_groups.get(&group) {
                for triangle in triangles {
                    let target = if triangle
                        .vertices
                        .iter()
                        .all(|vertex| vertex.position_world_cm.y > threshold)
                    {
                        ceiling_group
                    } else {
                        group
                    };
                    runs_by_owner
                        .entry(target)
                        .or_default()
                        .push(std::slice::from_ref(triangle));
                }
            } else {
                runs_by_owner.entry(group).or_default().push(triangles);
            }
        }
    }
    for (group, triangles) in group_triangle_runs(&traces) {
        runs_by_owner.entry(group).or_default().push(triangles);
    }

    let texture_bindings =
        BindingIndex::new(&scene.texture_bindings, |binding| binding.triangle_key);
    let material_bindings =
        BindingIndex::new(&scene.material_bindings, |binding| binding.triangle_key);
    let appearance_slot_bindings = BindingIndex::new(&scene.appearance_slot_bindings, |binding| {
        binding.triangle_key
    });
    // Only architecture-owned textures belong to this projection. Encoding
    // every furniture texture here made a tiny text edit reload unrelated PNGs.
    let mut used_textures = BTreeSet::new();
    for triangle in runs_by_owner.values().flatten().flat_map(|run| run.iter()) {
        if let Some(binding) = texture_bindings.get(triangle.key) {
            used_textures.insert(binding.texture_index);
        }
        if let Some(material) = material_bindings.get(triangle.key) {
            used_textures.extend(
                [
                    material.normal_texture_index,
                    material.roughness_texture_index,
                    material.metallic_texture_index,
                    material.occlusion_texture_index,
                    material.height_texture_index,
                    material.emissive_texture_index,
                    material.opacity_texture_index,
                ]
                .into_iter()
                .flatten(),
            );
        }
    }
    let ProjectedTextureCatalog {
        texture_alpha_modes,
        texture_files,
        encoded_textures,
    } = ProjectedTextureCatalog::new(&scene.textures, Some(&used_textures))?;

    let mut visual_assets = Vec::new();
    let mut asset_ids = BTreeSet::new();
    let mut scene_objects = Vec::new();
    let mut pending_material_sections = Vec::new();
    let mut payloads = BTreeMap::<String, live_ipc::ImmutablePayload>::new();
    let mut migrated_source_ids = Vec::new();
    let mut hidden_scene_object_ids = Vec::new();
    let mut ordered_owners = owners
        .into_iter()
        .map(|(group, (source, kind, visible))| {
            (
                format!("architecture:{kind}:{source}"),
                group,
                source,
                visible,
            )
        })
        .collect::<Vec<_>>();
    ordered_owners.sort_by(|left, right| left.0.cmp(&right.0));
    for (scene_object_id, group, source_id, visible) in ordered_owners {
        if !scene_object_id.starts_with("architecture:wall-trace:")
            && !scene_object_id.starts_with("architecture:ceiling:")
        {
            migrated_source_ids.push(source_id);
        }
        let Some(runs) = runs_by_owner.get(&group) else {
            if !visible {
                hidden_scene_object_ids.push(scene_object_id);
            }
            continue;
        };
        let mut minimum = glam::Vec3::splat(f32::INFINITY);
        let mut maximum = glam::Vec3::splat(f32::NEG_INFINITY);
        for triangle in runs.iter().flat_map(|run| run.iter()) {
            for vertex in &triangle.vertices {
                minimum = minimum.min(vertex.position_world_cm);
                maximum = maximum.max(vertex.position_world_cm);
            }
        }
        if !minimum.is_finite() || !maximum.is_finite() {
            continue;
        }
        let pivot = (minimum + maximum) * 0.5;
        let localized = runs
            .iter()
            .map(|run| {
                run.iter()
                    .cloned()
                    .map(|mut triangle| {
                        for vertex in &mut triangle.vertices {
                            vertex.position_world_cm -= pivot;
                        }
                        if scene_object_id.starts_with("architecture:wall:") {
                            // Wall alpha is a global presentation setting
                            // carried by EnvironmentState. Keeping it out of
                            // local geometry preserves Visual Asset and
                            // Material Binding identity across opacity edits.
                            let global_opacity =
                                1.0 - graph.environment.walls_alpha.clamp(0.0, 1.0);
                            triangle.color.w = if global_opacity > f32::EPSILON {
                                (triangle.color.w / global_opacity).clamp(0.0, 1.0)
                            } else {
                                1.0
                            };
                        }
                        triangle
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let localized_runs = localized.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let builders = build_triangle_sections(
            &localized_runs,
            &texture_bindings,
            &material_bindings,
            &appearance_slot_bindings,
            &texture_alpha_modes,
            &texture_files,
            &scene.textures,
        );
        let mut packed = io::Cursor::new(Vec::new());
        let mut sections = write_geometry(&mut packed, vec![(scene_object_id.clone(), builders)])?;
        let geometry = packed.into_inner();
        let revision = live_ipc::Sha256Digest::of(&geometry);
        let geometry_file = format!("architecture-geometry-{revision}.bin");
        let packed_sections = sections.remove(&scene_object_id).unwrap_or_default();
        let referenced_textures = packed_sections
            .iter()
            .flat_map(|section| section.material.texture_files())
            .cloned()
            .collect::<BTreeSet<_>>();
        let visual_asset = live_ipc::VisualAsset::from_geometry(
            geometry_file.clone(),
            packed_sections.clone(),
            &geometry,
        )?;
        payloads
            .entry(geometry_file.clone())
            .or_insert_with(|| live_ipc::ImmutablePayload {
                logical_name: geometry_file,
                kind: live_ipc::PayloadKind::GeometryBin,
                format_version: 1,
                bytes: geometry.into(),
            });
        for name in referenced_textures {
            if let Some(bytes) = encoded_textures.get(&name) {
                payloads
                    .entry(name.clone())
                    .or_insert_with(|| live_ipc::ImmutablePayload {
                        logical_name: name.clone(),
                        kind: live_ipc::PayloadKind::TexturePng,
                        format_version: 1,
                        bytes: Arc::clone(bytes),
                    });
            }
        }
        if asset_ids.insert(visual_asset.visual_asset_id) {
            visual_assets.push(visual_asset.clone());
        }
        let unreal_pivot = glam::Vec3::new(pivot.x, pivot.z, pivot.y);
        scene_objects.push(live_ipc::SceneObject {
            scene_object_id: scene_object_id.clone(),
            visual_asset_id: visual_asset.visual_asset_id,
            transform: live_ipc::SceneObjectTransform {
                translation_cm: unreal_pivot.to_array(),
                ..live_ipc::SceneObjectTransform::IDENTITY
            },
            visible: true,
        });
        pending_material_sections.push((scene_object_id, packed_sections));
    }
    let payloads = payloads.into_values().collect::<Vec<_>>();
    let texture_assets = live_ipc::project_texture_assets(&payloads);
    let material_bindings = pending_material_sections
        .into_iter()
        .map(|(scene_object_id, sections)| {
            live_ipc::project_material_bindings(&scene_object_id, &sections, &texture_assets)
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    Ok(LiveArchitectureProjection {
        visual_assets,
        scene_objects,
        texture_assets,
        material_bindings,
        payloads,
        migrated_source_ids,
        hidden_scene_object_ids,
    })
}

/// Projects all furniture leaves through the same local geometry/identity
/// contract and deduplicates content-addressed Visual Assets and payloads.
pub fn project_live_furniture_scene(
    furniture: &SceneFurnitureModels,
    state: &FurnitureSceneState,
) -> Result<LiveFurnitureSceneProjection, live_ipc::LiveIpcError> {
    let mut visual_assets = Vec::new();
    let mut asset_ids = BTreeSet::new();
    let mut scene_objects = Vec::with_capacity(state.objects.len());
    let mut texture_assets = BTreeMap::new();
    let mut material_bindings = Vec::new();
    let mut payloads = Vec::new();
    let mut payload_names = BTreeMap::<String, live_ipc::ImmutablePayload>::new();
    let mut migrated_source_ids = Vec::with_capacity(state.objects.len());
    // Geometry without custom finishes needs texture indices but no pixels.
    // Keep one pixel catalog for alpha classification and immutable payloads.
    // Custom finishes continue through the complete constructor.
    let geometry_furniture = furniture.finishes.is_empty().then(|| SceneFurnitureModels {
        textures: Arc::new(Vec::new()),
        ..furniture.clone()
    });
    let mut texture_catalog = None;

    for object in &state.objects {
        let mut projected = match project_live_furniture_visual_asset_with_textures(
            furniture,
            geometry_furniture.as_ref().unwrap_or(furniture),
            object.id.as_str(),
            &mut texture_catalog,
        )? {
            Some(projected) => projected,
            None => project_unresolved_furniture_placeholder(object)?,
        };
        projected.scene_object.visible = object.effective_visible;
        if asset_ids.insert(projected.visual_asset.visual_asset_id) {
            visual_assets.push(projected.visual_asset);
        }
        for texture_asset in projected.texture_assets {
            match texture_assets.get(&texture_asset.texture_asset_id) {
                Some(existing) if existing != &texture_asset => {
                    return Err(live_ipc::LiveIpcError::Invalid(
                        "Texture Visual Asset identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    texture_assets.insert(texture_asset.texture_asset_id, texture_asset);
                }
            }
        }
        material_bindings.extend(projected.material_bindings);
        for payload in projected.payloads {
            match payload_names.get(&payload.logical_name) {
                Some(existing) if existing != &payload => {
                    return Err(live_ipc::LiveIpcError::Invalid(format!(
                        "content-addressed payload {} is inconsistent",
                        payload.logical_name
                    )));
                }
                Some(_) => {}
                None => {
                    payload_names.insert(payload.logical_name.clone(), payload);
                }
            }
        }
        migrated_source_ids.push(object.id.as_str().to_owned());
        scene_objects.push(projected.scene_object);
    }
    payloads.extend(payload_names.into_values());
    let scene_object_groups = state
        .groups
        .iter()
        .map(|group| live_ipc::SceneObjectGroup {
            scene_object_id: group.id.as_str().to_owned(),
            parent_scene_object_id: group
                .parent_group_id
                .as_ref()
                .map(|id| id.as_str().to_owned()),
            child_scene_object_ids: group
                .child_ids
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
            visible: group.effective_visible,
        })
        .collect();
    let interaction = live_ipc::SceneInteractionState {
        hovered_scene_object_id: state
            .interaction
            .hovered_leaf
            .as_ref()
            .map(|id| id.as_str().to_owned()),
        selected_scene_object_ids: state
            .interaction
            .selected_roots
            .iter()
            // The host keeps 2D selection when 3D editing is disabled, but
            // deliberately emits no highlights. The wire contract requires
            // every selected visible leaf to have a matching highlight.
            .filter(|_| !state.interaction.highlighted_leaves.is_empty())
            .map(|id| id.as_str().to_owned())
            .collect(),
        highlighted_scene_object_ids: state
            .interaction
            .highlighted_leaves
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
    };
    Ok(LiveFurnitureSceneProjection {
        visual_assets,
        scene_objects,
        scene_object_groups,
        interaction,
        texture_assets: texture_assets.into_values().collect(),
        material_bindings,
        payloads,
        migrated_source_ids,
    })
}

/// Reuses prepared Visual Assets for transform, visibility, or hierarchy changes.
/// The caller must establish that each leaf has unchanged local geometry and
/// appearance. This function never traverses meshes or encodes textures.
pub fn reproject_live_furniture_state(
    furniture: &SceneFurnitureModels,
    state: &FurnitureSceneState,
    previous: &LiveFurnitureSceneProjection,
) -> Option<LiveFurnitureSceneProjection> {
    if previous.scene_objects.len() != state.objects.len() {
        return None;
    }
    let mut result = previous.clone();
    let basis = glam::Mat4::from_cols(glam::Vec4::X, glam::Vec4::Z, glam::Vec4::Y, glam::Vec4::W);
    let previous_objects = previous
        .scene_objects
        .iter()
        .map(|object| (object.scene_object_id.as_str(), object))
        .collect::<BTreeMap<_, _>>();
    let instances = furniture
        .instances
        .iter()
        .map(|instance| (instance.source_id.as_str(), instance))
        .collect::<BTreeMap<_, _>>();
    let mut objects = Vec::with_capacity(state.objects.len());
    for object in &state.objects {
        let mut projected = (*previous_objects.get(object.id.as_str())?).clone();
        let placement = instances
            .get(object.id.as_str())
            .map_or_else(|| object.transform.matrix(), |instance| instance.placement);
        let (scale, rotation, translation) =
            (basis * placement * basis).to_scale_rotation_translation();
        projected.transform = live_ipc::SceneObjectTransform {
            translation_cm: translation.to_array(),
            rotation_xyzw: rotation.normalize().to_array(),
            scale: scale.to_array(),
        };
        projected.visible = object.effective_visible;
        objects.push(projected);
    }
    let scene_object_groups = state
        .groups
        .iter()
        .map(|group| live_ipc::SceneObjectGroup {
            scene_object_id: group.id.as_str().to_owned(),
            parent_scene_object_id: group
                .parent_group_id
                .as_ref()
                .map(|id| id.as_str().to_owned()),
            child_scene_object_ids: group
                .child_ids
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
            visible: group.effective_visible,
        })
        .collect();
    let interaction = live_ipc::SceneInteractionState {
        hovered_scene_object_id: state
            .interaction
            .hovered_leaf
            .as_ref()
            .map(|id| id.as_str().to_owned()),
        selected_scene_object_ids: state
            .interaction
            .selected_roots
            .iter()
            // The host keeps 2D selection when 3D editing is disabled, but
            // deliberately emits no highlights. The wire contract requires
            // every selected visible leaf to have a matching highlight.
            .filter(|_| !state.interaction.highlighted_leaves.is_empty())
            .map(|id| id.as_str().to_owned())
            .collect(),
        highlighted_scene_object_ids: state
            .interaction
            .highlighted_leaves
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
    };
    result.scene_objects = objects;
    result.scene_object_groups = scene_object_groups;
    result.interaction = interaction;
    Some(result)
}

fn project_unresolved_furniture_placeholder(
    object: &sh3d_scene::FurnitureObjectState,
) -> Result<LiveFurnitureProjection, live_ipc::LiveIpcError> {
    let corners = [
        glam::Vec3::new(-0.5, -0.5, -0.5),
        glam::Vec3::new(0.5, -0.5, -0.5),
        glam::Vec3::new(0.5, 0.5, -0.5),
        glam::Vec3::new(-0.5, 0.5, -0.5),
        glam::Vec3::new(-0.5, -0.5, 0.5),
        glam::Vec3::new(0.5, -0.5, 0.5),
        glam::Vec3::new(0.5, 0.5, 0.5),
        glam::Vec3::new(-0.5, 0.5, 0.5),
    ];
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [3, 7, 6],
        [3, 6, 2],
        [0, 4, 7],
        [0, 7, 3],
        [1, 2, 6],
        [1, 6, 5],
    ];
    let triangles = faces
        .into_iter()
        .enumerate()
        .map(|(key, indices)| {
            let [a, b, c] = indices.map(|index| corners[index]);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            RasterTriangle {
                key: key as u64,
                vertices: [a, b, c].map(|position_world_cm| RasterVertex {
                    position_world_cm,
                    normal_world: normal,
                }),
                color: glam::Vec4::new(0.72, 0.72, 0.72, 1.0),
                cull_face: RasterCullFace::Back,
            }
        })
        .collect::<Vec<_>>();
    let empty_textures =
        BindingIndex::new(&[], |binding: &RasterTextureBinding| binding.triangle_key);
    let empty_materials =
        BindingIndex::new(&[], |binding: &RasterMaterialBinding| binding.triangle_key);
    let empty_slots = BindingIndex::new(&[], |binding: &RasterAppearanceSlotBinding| {
        binding.triangle_key
    });
    let runs = vec![triangles.as_slice()];
    let builders = build_triangle_sections(
        &runs,
        &empty_textures,
        &empty_materials,
        &empty_slots,
        &[],
        &[],
        &[],
    );
    let mut packed = io::Cursor::new(Vec::new());
    let mut sections = write_geometry(&mut packed, vec![("placeholder".to_owned(), builders)])?;
    let geometry = packed.into_inner();
    let revision = live_ipc::Sha256Digest::of(&geometry);
    let geometry_file = format!("visual-placeholder-{revision}.bin");
    let packed_sections = sections.remove("placeholder").unwrap_or_default();
    let visual_asset = live_ipc::VisualAsset::from_geometry(
        geometry_file.clone(),
        packed_sections.clone(),
        &geometry,
    )?;
    let basis = glam::Mat4::from_cols(glam::Vec4::X, glam::Vec4::Z, glam::Vec4::Y, glam::Vec4::W);
    let unreal_placement = basis * object.transform.matrix() * basis;
    let (scale, rotation, translation) = unreal_placement.to_scale_rotation_translation();
    Ok(LiveFurnitureProjection {
        scene_object: live_ipc::SceneObject {
            scene_object_id: object.id.as_str().to_owned(),
            visual_asset_id: visual_asset.visual_asset_id,
            transform: live_ipc::SceneObjectTransform {
                translation_cm: translation.to_array(),
                rotation_xyzw: rotation.normalize().to_array(),
                scale: scale.to_array(),
            },
            visible: object.effective_visible,
        },
        texture_assets: Vec::new(),
        material_bindings: live_ipc::project_material_bindings(
            object.id.as_str(),
            &packed_sections,
            &[],
        )?,
        visual_asset,
        payloads: vec![live_ipc::ImmutablePayload {
            logical_name: geometry_file,
            kind: live_ipc::PayloadKind::GeometryBin,
            format_version: 1,
            bytes: geometry.into(),
        }],
    })
}

pub fn project_live_furniture_visual_asset(
    furniture: &SceneFurnitureModels,
    source_id: &str,
) -> Result<Option<LiveFurnitureProjection>, live_ipc::LiveIpcError> {
    project_live_furniture_visual_asset_with_textures(furniture, furniture, source_id, &mut None)
}

fn project_live_furniture_visual_asset_with_textures(
    furniture: &SceneFurnitureModels,
    geometry_furniture: &SceneFurnitureModels,
    source_id: &str,
    texture_catalog: &mut Option<FurnitureTextureCatalog>,
) -> Result<Option<LiveFurnitureProjection>, live_ipc::LiveIpcError> {
    let Some(instance) = furniture
        .instances
        .iter()
        .find(|instance| instance.source_id.as_str() == source_id)
    else {
        return Ok(None);
    };
    let Some(mut local) =
        RasterScene::from_furniture_instance_local(geometry_furniture, &instance.source_id)
    else {
        return Ok(None);
    };
    #[cfg(test)]
    FURNITURE_RASTER_TEXTURE_BYTES_COPIED.with(|count| {
        count.set(count.get() + local.textures.iter().map(|t| t.rgba.len()).sum::<usize>())
    });
    if local.triangles.is_empty() {
        return Ok(None);
    }

    if texture_catalog.is_none() {
        let textures = if geometry_furniture.textures.is_empty() {
            let textures = furniture
                .textures
                .iter()
                .map(|texture| sh3d_render::RasterTexture {
                    key: texture.key.clone(),
                    width: texture.width,
                    height: texture.height,
                    rgba: texture.rgba.clone(),
                })
                .collect::<Vec<_>>();
            #[cfg(test)]
            FURNITURE_RASTER_TEXTURE_BYTES_COPIED.with(|count| {
                count.set(count.get() + textures.iter().map(|t| t.rgba.len()).sum::<usize>())
            });
            textures
        } else {
            std::mem::take(&mut local.textures)
        };
        let projected = ProjectedTextureCatalog::new(&textures, None)?;
        *texture_catalog = Some(FurnitureTextureCatalog {
            textures,
            projected,
        });
    }
    let texture_catalog = texture_catalog.as_ref().expect("prepared texture catalog");
    let mut payloads = Vec::new();
    let texture_files = &texture_catalog.projected.texture_files;
    let encoded_textures = &texture_catalog.projected.encoded_textures;
    let texture_bindings =
        BindingIndex::new(&local.texture_bindings, |binding| binding.triangle_key);
    let material_bindings =
        BindingIndex::new(&local.material_bindings, |binding| binding.triangle_key);
    let appearance_slot_bindings = BindingIndex::new(&local.appearance_slot_bindings, |binding| {
        binding.triangle_key
    });
    let texture_alpha_modes = &texture_catalog.projected.texture_alpha_modes;
    let runs = vec![local.triangles.as_slice()];
    let builders = build_triangle_sections(
        &runs,
        &texture_bindings,
        &material_bindings,
        &appearance_slot_bindings,
        &texture_alpha_modes,
        &texture_files,
        &texture_catalog.textures,
    );
    let mut packed = io::Cursor::new(Vec::new());
    let mut sections = write_geometry(&mut packed, vec![("visual".to_owned(), builders)])?;
    let geometry = packed.into_inner();
    let geometry_revision = live_ipc::Sha256Digest::of(&geometry);
    let geometry_file = format!("visual-geometry-{geometry_revision}.bin");
    let packed_sections = sections.remove("visual").unwrap_or_default();
    let referenced_textures = packed_sections
        .iter()
        .flat_map(|section| section.material.texture_files())
        .cloned()
        .collect::<BTreeSet<_>>();
    let visual_asset = live_ipc::VisualAsset::from_geometry(
        geometry_file.clone(),
        packed_sections.clone(),
        &geometry,
    )?;
    payloads.push(live_ipc::ImmutablePayload {
        logical_name: geometry_file,
        kind: live_ipc::PayloadKind::GeometryBin,
        format_version: 1,
        bytes: geometry.into(),
    });
    for name in referenced_textures {
        if let Some(bytes) = encoded_textures.get(&name) {
            payloads.push(live_ipc::ImmutablePayload {
                logical_name: name.clone(),
                kind: live_ipc::PayloadKind::TexturePng,
                format_version: 1,
                bytes: Arc::clone(bytes),
            });
        }
    }

    let basis = glam::Mat4::from_cols(glam::Vec4::X, glam::Vec4::Z, glam::Vec4::Y, glam::Vec4::W);
    let unreal_placement = basis * instance.placement * basis;
    let (scale, rotation, translation) = unreal_placement.to_scale_rotation_translation();
    let scene_object = live_ipc::SceneObject {
        scene_object_id: source_id.to_owned(),
        visual_asset_id: visual_asset.visual_asset_id,
        transform: live_ipc::SceneObjectTransform {
            translation_cm: translation.to_array(),
            rotation_xyzw: rotation.normalize().to_array(),
            scale: scale.to_array(),
        },
        visible: true,
    };
    let texture_assets = live_ipc::project_texture_assets(&payloads);
    let material_bindings =
        live_ipc::project_material_bindings(source_id, &packed_sections, &texture_assets)?;
    Ok(Some(LiveFurnitureProjection {
        visual_asset,
        scene_object,
        texture_assets,
        material_bindings,
        payloads,
    }))
}

impl SceneExportState {
    #[must_use]
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }
}

/// Builds the compatibility header carried by a Scene Object protocol
/// publication without repacking the raster scene into world-space triangles.
///
/// Protocol v3 still carries environment and light state in the scene header,
/// and its verifier requires one geometry payload. With every renderable home
/// object migrated to a local Visual Asset, the compatibility geometry is an
/// intentionally inert marker and the group list is empty.
pub fn project_scene_object_protocol_snapshot(
    sequence: u64,
    scene_key: [u64; 7],
    graph: &SceneGraph,
) -> io::Result<(UnrealSceneSnapshot, live_ipc::ImmutablePayload)> {
    let environment = project_live_environment(graph);
    let lights = project_live_lights(graph);
    let geometry_file = "scene-object-compatibility-v3.bin".to_owned();
    let snapshot = UnrealSceneSnapshot {
        protocol_version: PROTOCOL_VERSION,
        sequence,
        base_sequence: 0,
        coordinate_system: "Unreal centimetres: X=plan X, Y=plan Y, Z=elevation".to_owned(),
        source_scene_key: scene_key,
        rendering: UnrealRenderingFeatures::default(),
        environment_revision: hex64(stable_value_hash(&environment)?),
        environment,
        geometry_file: geometry_file.clone(),
        groups: Vec::new(),
        retained_groups: Vec::new(),
        lights_revision: hex64(stable_value_hash(&lights)?),
        lights,
    };
    let payload = live_ipc::ImmutablePayload {
        logical_name: geometry_file,
        kind: live_ipc::PayloadKind::GeometryBin,
        format_version: 1,
        bytes: Arc::from(*b"SH3D"),
    };
    Ok((snapshot, payload))
}

/// Writes a complete, versioned scene file. Texture files are immutable inside
/// the per-process session, so Unreal never observes a partially-written PNG.
pub fn write_scene_snapshot(
    session_dir: &Path,
    sequence: u64,
    scene_key: [u64; 7],
    scene: &RasterScene,
    graph: &SceneGraph,
) -> io::Result<PathBuf> {
    write_scene_delta(session_dir, sequence, scene_key, scene, graph, None).map(|(path, _)| path)
}

/// Writes the scene as an update of `base`, or as a full snapshot when the
/// viewer holds no generation this export can build on.
///
/// Only the mesh groups whose triangles actually changed are re-packed and
/// written, so moving one piece of furniture costs one object's geometry
/// instead of the whole home.
pub fn write_scene_delta(
    session_dir: &Path,
    sequence: u64,
    scene_key: [u64; 7],
    scene: &RasterScene,
    graph: &SceneGraph,
    base: Option<&SceneExportState>,
) -> io::Result<(PathBuf, SceneExportState)> {
    // These files are also intermediate artifacts for immutable publications.
    // A format transition must supply every group to the validated wrapper.
    let scene_format_version = if scene
        .material_bindings
        .iter()
        .any(|binding| binding.optical_surface.is_some())
    {
        OPTICAL_SCENE_FORMAT_VERSION
    } else { PROTOCOL_VERSION };
    let base = base.filter(|base| base.scene_format_version == scene_format_version);
    fs::create_dir_all(session_dir)?;
    let texture_files = write_textures(session_dir, scene)?;
    let texture_bindings =
        BindingIndex::new(&scene.texture_bindings, |binding| binding.triangle_key);
    let material_bindings =
        BindingIndex::new(&scene.material_bindings, |binding| binding.triangle_key);
    let appearance_slot_bindings = BindingIndex::new(&scene.appearance_slot_bindings, |binding| {
        binding.triangle_key
    });
    // Classifying a texture scans its whole alpha channel, so it is done once
    // per texture rather than once per section that uses it.
    let texture_alpha_modes = scene
        .textures
        .par_iter()
        .map(texture_alpha_mode)
        .collect::<Vec<_>>();

    // Triangles of one home object, which may reach the scene as several runs.
    let mut runs_by_group = BTreeMap::<String, Vec<&[sh3d_render::RasterTriangle]>>::new();
    for (group, triangles) in group_triangle_runs(scene) {
        runs_by_group
            .entry(group_key(group))
            .or_default()
            .push(triangles);
    }

    // Hashing the source triangles is what decides which objects are rebuilt, so
    // it deliberately runs before the far more expensive vertex de-duplication:
    // unchanged objects never pay for packing at all.
    let mut revisions = runs_by_group
        .par_iter()
        .map(|(key, runs)| {
            let mut hash = FNV_OFFSET;
            for triangles in runs {
                let mut run_hash = FNV_OFFSET;
                for triangle in *triangles {
                    let texture = texture_bindings.get(triangle.key);
                    let material = material_bindings.get(triangle.key);
                    run_hash = hash_triangle(
                        run_hash,
                        triangle,
                        texture,
                        material,
                        texture
                            .and_then(|binding| texture_files.get(binding.texture_index))
                            .map(String::as_str),
                    );
                }
                hash = hash_u64(hash, run_hash);
            }
            (key.clone(), hash)
        })
        .collect::<BTreeMap<String, u64>>();
    if !scene.line_segments.is_empty() {
        revisions.insert(LINE_GROUP_KEY.to_owned(), hash_line_segments(scene));
    }

    let environment = project_live_environment(graph);
    let lights = project_live_lights(graph);
    let environment_revision = stable_value_hash(&environment)?;
    let lights_revision = stable_value_hash(&lights)?;
    let mut dynamic_groups = BTreeSet::new();
    collect_dynamic_groups(&graph.root, &mut dynamic_groups);

    let mut retained_groups = Vec::new();
    if let Some(base) = base {
        for (key, revision) in &revisions {
            if base.groups.get(key) == Some(revision) {
                retained_groups.push(key.clone());
            }
        }
    }
    let retained = retained_groups.iter().cloned().collect::<BTreeSet<_>>();

    // Each object is packed independently, so a full first load spreads across
    // cores and an edit only pays for the objects that changed.
    let mut builders = runs_by_group
        .par_iter()
        .filter(|(key, _)| !retained.contains(*key))
        .map(|(key, runs)| {
            (
                key.clone(),
                build_triangle_sections(
                    runs,
                    &texture_bindings,
                    &material_bindings,
                    &appearance_slot_bindings,
                    &texture_alpha_modes,
                    &texture_files,
                    &scene.textures,
                ),
            )
        })
        .collect::<Vec<_>>();
    if !scene.line_segments.is_empty() && !retained.contains(LINE_GROUP_KEY) {
        builders.push((
            LINE_GROUP_KEY.to_owned(),
            build_line_sections(&scene.line_segments),
        ));
    }

    let geometry_file = format!("geometry-{sequence:016x}.bin");
    let mut sections_by_group = write_geometry_file(&session_dir.join(&geometry_file), builders)?;
    let groups = revisions
        .iter()
        .filter(|(key, _)| !retained.contains(*key))
        .map(|(key, revision)| UnrealMeshGroup {
            key: key.clone(),
            revision: hex64(*revision),
            dynamic: dynamic_groups.contains(key),
            sections: sections_by_group.remove(key).unwrap_or_default(),
        })
        .collect::<Vec<_>>();
    let snapshot = UnrealSceneSnapshot {
        protocol_version: scene_format_version,
        sequence,
        base_sequence: base.map_or(0, |base| base.sequence),
        coordinate_system: "Unreal centimetres: X=plan X, Y=plan Y, Z=elevation".to_owned(),
        source_scene_key: scene_key,
        rendering: UnrealRenderingFeatures::default(),
        environment_revision: hex64(environment_revision),
        environment,
        geometry_file,
        groups,
        retained_groups,
        lights_revision: hex64(lights_revision),
        lights,
    };
    let file_name = format!("scene-{sequence:016x}.json");
    let path = session_dir.join(file_name);
    write_json(&path, &snapshot)?;
    Ok((
        path,
        SceneExportState {
            sequence,
            scene_format_version,
            groups: revisions,
            environment_revision,
            lights_revision,
        },
    ))
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Looks a sparse per-triangle binding up by triangle key.
///
/// The raster scene emits its bindings in triangle order, so the common case is
/// a binary search over the original slice instead of a map with one node per
/// triangle - which, on a real home, is hundreds of thousands of allocations on
/// every edit. A producer that breaks the ordering still works, through a map.
struct BindingIndex<'a, T> {
    sorted: Option<&'a [T]>,
    map: BTreeMap<u64, &'a T>,
    key_of: fn(&T) -> u64,
}

impl<'a, T> BindingIndex<'a, T> {
    fn new(items: &'a [T], key_of: fn(&T) -> u64) -> Self {
        if items
            .windows(2)
            .all(|pair| key_of(&pair[0]) < key_of(&pair[1]))
        {
            Self {
                sorted: Some(items),
                map: BTreeMap::new(),
                key_of,
            }
        } else {
            Self {
                sorted: None,
                map: items.iter().map(|item| (key_of(item), item)).collect(),
                key_of,
            }
        }
    }

    fn get(&self, key: u64) -> Option<&'a T> {
        match self.sorted {
            Some(items) => items
                .binary_search_by_key(&key, |item| (self.key_of)(item))
                .ok()
                .map(|index| &items[index]),
            None => self.map.get(&key).copied(),
        }
    }
}

fn hex64(value: u64) -> String {
    format!("{value:016x}")
}

fn group_key(group: u64) -> String {
    format!("g-{group:016x}")
}

fn collect_dynamic_groups(node: &SceneNode, output: &mut BTreeSet<String>) {
    if matches!(node.kind, SceneNodeKind::Furniture(_))
        && let Some(source_id) = node.source_id.as_ref()
    {
        output.insert(group_key(sh3d_render::raster_group_id(source_id)));
    }
    for child in &node.children {
        collect_dynamic_groups(child, output);
    }
}

/// Iterates the triangles of the scene grouped by their owning home object.
///
/// Producers that do not publish ownership fall back to a single group, which
/// degrades to the previous whole-scene rebuild instead of producing wrong
/// incremental updates.
fn group_triangle_runs(scene: &RasterScene) -> Vec<(u64, &[sh3d_render::RasterTriangle])> {
    if scene.triangle_groups.is_empty() {
        return if scene.triangles.is_empty() {
            Vec::new()
        } else {
            vec![(0, scene.triangles.as_slice())]
        };
    }
    let mut runs = Vec::with_capacity(scene.triangle_groups.len());
    let mut covered = 0_usize;
    for group in &scene.triangle_groups {
        if group.first_triangle > covered
            && let Some(gap) = scene.triangles.get(covered..group.first_triangle)
        {
            runs.push((0, gap));
        }
        let end = group.first_triangle.saturating_add(group.triangle_count);
        if let Some(run) = scene.triangles.get(group.first_triangle..end) {
            runs.push((group.group, run));
            covered = end;
        }
    }
    if let Some(tail) = scene.triangles.get(covered..)
        && !tail.is_empty()
    {
        runs.push((0, tail));
    }
    runs
}

fn build_triangle_sections(
    runs: &[&[sh3d_render::RasterTriangle]],
    texture_bindings: &BindingIndex<'_, RasterTextureBinding>,
    material_bindings: &BindingIndex<'_, RasterMaterialBinding>,
    appearance_slot_bindings: &BindingIndex<'_, RasterAppearanceSlotBinding>,
    texture_alpha_modes: &[TextureAlphaMode],
    texture_files: &[String],
    textures: &[sh3d_render::RasterTexture],
) -> BTreeMap<MaterialKey, SectionBuilder> {
    let mut builders = BTreeMap::<MaterialKey, SectionBuilder>::new();
    // Raster catalogs may repeat the same image index. Material grouping uses
    // the published content identity, not those incidental duplicate indices.
    let unique_textures: BTreeMap<_, _> = texture_files
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(index, name)| (name, index))
        .collect();
    let texture_identity = |index: usize| {
        texture_files
            .get(index)
            .and_then(|name| unique_textures.get(name.as_str()))
            .copied()
    };
    for triangles in runs {
        for triangle in *triangles {
            let texture = texture_bindings.get(triangle.key);
            let material = material_bindings.get(triangle.key);
            let mut alpha = texture
                .and_then(|binding| texture_alpha_modes.get(binding.texture_index))
                .copied()
                .unwrap_or(TextureAlphaMode::Opaque);
            if alpha != TextureAlphaMode::Opaque
                && let Some(binding) = texture
                && let Some(image) = textures.get(binding.texture_index)
                && sh3d_render::texture_region_is_opaque(image, binding.texture_coordinates)
            {
                alpha = TextureAlphaMode::Opaque;
            }
            let mut key = material_key(
                appearance_slot_bindings.get(triangle.key),
                triangle.color[3],
                alpha,
                triangle.cull_face,
                material.is_some_and(|binding| binding.opacity_texture_index.is_some()),
                material.is_some_and(|binding| binding.thin_translucent),
            );
            key.surface_material = Some(SectionMaterialKey {
                color: linear_material_color(triangle.color.to_array(), material).map(f32::to_bits),
                texture: texture.and_then(|binding| texture_identity(binding.texture_index)),
                parameters: material.map(|binding| SectionMaterialParameters {
                    optical_surface: binding
                        .optical_surface
                        .map(|optical| (optical.mode, optical.index_of_refraction.to_bits())),
                    ambient: binding.ambient_rgb.to_array().map(f32::to_bits),
                    specular: binding.specular_rgb.to_array().map(f32::to_bits),
                    shininess: binding.shininess.to_bits(),
                    roughness: binding.roughness.to_bits(),
                    metallic: binding.metallic.to_bits(),
                    technical_textures: [
                        binding.normal_texture_index,
                        binding.roughness_texture_index,
                        binding.metallic_texture_index,
                        binding.occlusion_texture_index,
                        binding.emissive_texture_index,
                        binding.opacity_texture_index,
                        binding.height_texture_index,
                    ]
                    .map(|index| index.and_then(texture_identity)),
                    emissive_color_linear: binding
                        .emissive_color_linear
                        .map(|v| v.to_array().map(f32::to_bits)),
                }),
            });
            let texture_file = texture
                .and_then(|binding| texture_files.get(binding.texture_index))
                .cloned();
            let builder = builders.entry(key).or_insert_with(|| SectionBuilder {
                material: unreal_material(
                    triangle.color.to_array(),
                    texture_file,
                    material,
                    Some(texture_files),
                    triangle.cull_face,
                    alpha,
                ),
                positions_cm: Vec::new(),
                normals: Vec::new(),
                uv0: Vec::new(),
                indices: Vec::new(),
                vertex_indices: FxHashMap::default(),
            });
            for index in triangle_corner_order(triangle.cull_face) {
                let vertex = &triangle.vertices[index];
                let position = to_unreal(vertex.position_world_cm);
                let normal = to_unreal_direction(vertex.normal_world);
                let uv = texture.map_or([0.0, 0.0], |binding| {
                    let uv = binding.texture_coordinates[index];
                    // Scene/OBJ UVs have their origin at the bottom. Unreal
                    // samples the unchanged PNG from the top, as glTF does.
                    [uv.x, 1.0 - uv.y]
                });
                let packed = PackedVertexKey {
                    position: position.map(f32::to_bits),
                    normal: normal.map(f32::to_bits),
                    uv: uv.map(f32::to_bits),
                };
                let vertex_index = if let Some(index) = builder.vertex_indices.get(&packed) {
                    *index
                } else {
                    let index = builder.positions_cm.len() as u32;
                    builder.positions_cm.push(position);
                    builder.normals.push(normal);
                    builder.uv0.push(uv);
                    builder.vertex_indices.insert(packed, index);
                    index
                };
                builder.indices.push(vertex_index);
            }
        }
    }
    for builder in builders.values_mut() {
        rebase_section_uvs(&mut builder.uv0);
    }
    builders
}

/// Shifts a section's UVs by whole texture repeats so they start inside the
/// first tile.
///
/// Textures wrap, so an integer shift leaves the appearance unchanged. It does
/// matter to Unreal though: ground meshes mirror Java's texture origin 50 km
/// away from the home, which puts their UVs near 100,000. Static meshes store
/// UVs as half floats by default, which top out at 65,504, so those UVs
/// collapse and the ground renders as one flat colour instead of grass.
fn rebase_section_uvs(uvs: &mut [[f32; 2]]) {
    let mut minimum = [f32::INFINITY; 2];
    for uv in uvs.iter() {
        minimum[0] = minimum[0].min(uv[0]);
        minimum[1] = minimum[1].min(uv[1]);
    }
    let shift = minimum.map(f32::floor);
    if !shift.iter().all(|value| value.is_finite()) || shift == [0.0, 0.0] {
        return;
    }
    for uv in uvs.iter_mut() {
        uv[0] -= shift[0];
        uv[1] -= shift[1];
    }
}

fn hash_bytes(hash: u64, bytes: &[u8]) -> u64 {
    let mut hash = hash;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Mixes one 64-bit word into the running hash.
///
/// A real home publishes millions of floats on every edit, and hashing each of
/// them one byte at a time is a visible part of an export. This mixes a whole
/// word per step while keeping the avalanche behaviour a change detector needs.
fn hash_u64(hash: u64, value: u64) -> u64 {
    let mut mixed = hash ^ value;
    mixed = mixed.wrapping_mul(0xff51_afd7_ed55_8ccd);
    mixed ^= mixed >> 33;
    mixed = mixed.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    mixed ^ (mixed >> 29)
}

fn hash_f32(hash: u64, value: f32) -> u64 {
    hash_u64(hash, u64::from(value.to_bits()))
}

/// Mixes a pair of floats as one word, halving the hashing steps of a vertex.
fn hash_f32x2(hash: u64, first: f32, second: f32) -> u64 {
    hash_u64(
        hash,
        u64::from(first.to_bits()) | (u64::from(second.to_bits()) << 32),
    )
}

fn hash_triangle(
    hash: u64,
    triangle: &sh3d_render::RasterTriangle,
    texture: Option<&RasterTextureBinding>,
    material: Option<&RasterMaterialBinding>,
    texture_file: Option<&str>,
) -> u64 {
    // The triangle key is deliberately excluded: it is a running index, so an
    // edit to an earlier object would otherwise renumber and dirty every group
    // behind it.
    let mut hash = hash;
    for vertex in &triangle.vertices {
        let position = vertex.position_world_cm;
        let normal = vertex.normal_world;
        hash = hash_f32x2(hash, position.x, position.y);
        hash = hash_f32x2(hash, position.z, normal.x);
        hash = hash_f32x2(hash, normal.y, normal.z);
    }
    hash = hash_f32x2(hash, triangle.color.x, triangle.color.y);
    hash = hash_f32x2(hash, triangle.color.z, triangle.color.w);
    hash = hash_u64(hash, triangle.cull_face as u64);
    if let Some(texture) = texture {
        for coordinate in texture.texture_coordinates {
            hash = hash_f32x2(hash, coordinate.x, coordinate.y);
        }
        hash = hash_bytes(hash, texture_file.unwrap_or_default().as_bytes());
    }
    if let Some(material) = material {
        if material.base_color_encoding == sh3d_render::RasterColorEncoding::Srgb {
            // The same numeric RGB can be authored linear Kd or packed Home
            // paint. Only the latter adds identity; default legacy hashes stay exact.
            hash = hash_bytes(hash, b"base-color-srgb");
        }
        hash = hash_f32x2(hash, material.ambient_rgb.x, material.ambient_rgb.y);
        hash = hash_f32x2(hash, material.ambient_rgb.z, material.specular_rgb.x);
        hash = hash_f32x2(hash, material.specular_rgb.y, material.specular_rgb.z);
        hash = hash_f32(hash, material.shininess);
        hash = hash_f32(hash, material.roughness);
        hash = hash_f32(hash, material.metallic);
        if material.thin_translucent {
            hash = hash_bytes(hash, b"thin_translucent");
        }
        if let Some(optical) = material.optical_surface {
            hash = hash_bytes(hash, b"authored-optical-surface");
            hash = hash_u64(hash, optical.mode as u64);
            hash = hash_f32(hash, optical.index_of_refraction);
        }
        if let Some(color) = material.emissive_color_linear {
            hash = hash_bytes(hash, b"authored-linear-emission");
            hash = hash_f32x2(hash, color.x, color.y);
            hash = hash_f32(hash, color.z);
        }
        for index in [
            material.normal_texture_index,
            material.roughness_texture_index,
            material.metallic_texture_index,
            material.occlusion_texture_index,
            material.emissive_texture_index,
            material.opacity_texture_index,
        ] {
            hash = hash_u64(hash, index.map_or(u64::MAX, |index| index as u64));
        }
    }
    hash
}

fn hash_line_segments(scene: &RasterScene) -> u64 {
    scene
        .line_segments
        .iter()
        .fold(FNV_OFFSET, |mut hash, line| {
            for vertex in &line.vertices {
                let position = vertex.position_world_cm;
                hash = hash_f32x2(hash, position.x, position.y);
                hash = hash_f32(hash, position.z);
            }
            hash = hash_f32x2(hash, line.color.x, line.color.y);
            hash = hash_f32x2(hash, line.color.z, line.color.w);
            hash_u64(
                hash,
                line.texture_index.map_or(u64::MAX, |index| index as u64),
            )
        })
}

/// Unreal's runtime scene loader consumes triangle sections, while the shared
/// scene represents OBJ lines and 3D furniture selection boxes as line
/// segments. Turn each segment into a narrow square prism. This keeps protocol
/// v3 backward-compatible (it is just another ordinary mesh group) and gives
/// the Unreal viewport the same selection feedback as wgpu and the CPU raster.
fn build_line_sections(
    lines: &[sh3d_render::RasterLineSegment],
) -> BTreeMap<MaterialKey, SectionBuilder> {
    let mut builders = BTreeMap::<MaterialKey, SectionBuilder>::new();
    for line in lines {
        let color = line.color.to_array();
        let cull_face = sh3d_render::RasterCullFace::None;
        let key = material_key(
            None,
            color[3],
            TextureAlphaMode::Opaque,
            cull_face,
            false,
            false,
        );
        let builder = builders.entry(key).or_insert_with(|| {
            let mut material =
                unreal_material(color, None, None, None, cull_face, TextureAlphaMode::Opaque);
            material.casts_shadow = false;
            SectionBuilder {
                material,
                positions_cm: Vec::new(),
                normals: Vec::new(),
                uv0: Vec::new(),
                indices: Vec::new(),
                vertex_indices: FxHashMap::default(),
            }
        });

        let start = glam::Vec3::from_array(to_unreal(line.vertices[0].position_world_cm));
        let end = glam::Vec3::from_array(to_unreal(line.vertices[1].position_world_cm));
        let direction = end - start;
        if !direction.is_finite() || direction.length_squared() <= f32::EPSILON {
            continue;
        }
        let direction = direction.normalize();
        let reference = if direction.z.abs() < 0.9 {
            glam::Vec3::Z
        } else {
            glam::Vec3::Y
        };
        let side = direction.cross(reference).normalize() * UNREAL_LINE_HALF_WIDTH_CM;
        let up = side.cross(direction).normalize() * UNREAL_LINE_HALF_WIDTH_CM;
        let corners = [
            start - side - up,
            start + side - up,
            start + side + up,
            start - side + up,
            end - side - up,
            end + side - up,
            end + side + up,
            end - side + up,
        ];
        for face in [
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
            [0, 3, 2, 1],
            [4, 5, 6, 7],
        ] {
            append_line_quad(builder, corners.map(|point| point.to_array()), face);
        }
    }
    builders
}

fn append_line_quad(builder: &mut SectionBuilder, corners: [[f32; 3]; 8], face: [usize; 4]) {
    let points = face.map(|index| glam::Vec3::from_array(corners[index]));
    let normal = (points[1] - points[0])
        .cross(points[2] - points[0])
        .normalize_or_zero()
        .to_array();
    let first = builder.positions_cm.len() as u32;
    builder
        .positions_cm
        .extend(points.map(|point| point.to_array()));
    builder.normals.extend([normal; 4]);
    builder.uv0.extend([[0.0, 0.0]; 4]);
    builder
        .indices
        .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
}

fn stable_value_hash(value: &impl Serialize) -> io::Result<u64> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    Ok(stable_bytes_hash(&bytes))
}

fn write_geometry_file(
    path: &Path,
    builders: Vec<(String, BTreeMap<MaterialKey, SectionBuilder>)>,
) -> io::Result<BTreeMap<String, Vec<UnrealMeshSection>>> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    let sections = write_geometry(&mut writer, builders)?;
    writer.flush()?;
    Ok(sections)
}

fn write_geometry(
    writer: &mut (impl Write + Seek),
    builders: Vec<(String, BTreeMap<MaterialKey, SectionBuilder>)>,
) -> io::Result<BTreeMap<String, Vec<UnrealMeshSection>>> {
    let mut sections = BTreeMap::<String, Vec<UnrealMeshSection>>::new();
    for (group, group_builders) in builders {
        for builder in group_builders.into_values() {
            let vertex_count = u32::try_from(builder.positions_cm.len()).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unreal section has too many vertices",
                )
            })?;
            if builder.normals.len() != builder.positions_cm.len()
                || builder.uv0.len() != builder.positions_cm.len()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unreal section vertex channels have mismatched lengths",
                ));
            }
            let index_count = u32::try_from(builder.indices.len()).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unreal section has too many indices",
                )
            })?;
            let vertex_byte_offset = writer.stream_position()?;
            for ((position, normal), uv) in builder
                .positions_cm
                .iter()
                .zip(&builder.normals)
                .zip(&builder.uv0)
            {
                for value in position.iter().chain(normal).chain(uv) {
                    writer.write_all(&value.to_le_bytes())?;
                }
            }
            let index_byte_offset = writer.stream_position()?;
            for index in &builder.indices {
                writer.write_all(&index.to_le_bytes())?;
            }
            let group_sections = sections.entry(group.clone()).or_default();
            let name = format!("{group}-s{:03}", group_sections.len());
            group_sections.push(UnrealMeshSection {
                name,
                vertex_count,
                index_count,
                vertex_byte_offset,
                index_byte_offset,
                material: builder.material,
            });
        }
    }
    Ok(sections)
}

pub fn write_camera_snapshot(
    session_dir: &Path,
    sequence: u64,
    camera: &SceneCamera,
    sun_sky: Option<&PhotoSunSky>,
) -> io::Result<PathBuf> {
    let snapshot = camera_snapshot(sequence, camera, sun_sky);
    write_camera_snapshot_value(session_dir, &snapshot)
}

/// Builds the small, owned camera payload separately from publishing it. This
/// lets UI integrations hand serialization and file I/O to a bridge worker.
#[must_use]
pub fn camera_snapshot(
    sequence: u64,
    camera: &SceneCamera,
    sun_sky: Option<&PhotoSunSky>,
) -> UnrealCameraSnapshot {
    let matrix = camera.transform.matrix();
    UnrealCameraSnapshot {
        protocol_version: PROTOCOL_VERSION,
        sequence,
        kind: match camera.kind {
            SceneCameraKind::Top => "top",
            SceneCameraKind::Observer => "observer",
        }
        .to_owned(),
        position_cm: to_unreal(camera.transform.translation_cm),
        forward: to_unreal_direction(matrix.transform_vector3(glam::Vec3::NEG_Z)),
        up: to_unreal_direction(matrix.transform_vector3(glam::Vec3::Y)),
        horizontal_field_of_view_degrees: camera.field_of_view_radians.to_degrees(),
        projection_offset: camera.projection_offset,
        time_epoch_millis: camera.time_epoch_millis,
        sun_direction: sun_sky.map(|sun| to_unreal_direction(sun.sun_direction_world)),
        sun_color_linear: sun_sky.map(|sun| sun.sun_color_rgb.to_array()),
        daylight: sun_sky.map(|sun| sun.daylight),
    }
}

/// Reads back a scene payload, for tools and acceptance tests that inspect what
/// the viewer is being handed.
pub fn read_scene_snapshot(path: &Path) -> io::Result<UnrealSceneSnapshot> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// Writes a prebuilt camera payload. Versioned camera files are immutable, so
/// no replacement or temporary file is required.
pub fn write_camera_snapshot_value(
    session_dir: &Path,
    snapshot: &UnrealCameraSnapshot,
) -> io::Result<PathBuf> {
    fs::create_dir_all(session_dir)?;
    let path = session_dir.join(format!("camera-{:016x}.json", snapshot.sequence));
    write_json(&path, snapshot)?;
    Ok(path)
}

/// Publishes the pad's pointer state for the Unreal HUD. The file is swapped
/// in atomically so the renderer never observes a partially written state.
pub fn publish_navigation_state(
    session_dir: &Path,
    state: &UnrealNavigationState,
) -> io::Result<PathBuf> {
    fs::create_dir_all(session_dir)?;
    let destination = session_dir.join(NAVIGATION_STATE_FILE);
    let temporary = session_dir.join("navigation-state.next.json");
    write_json(&temporary, state)?;
    replace_file(&temporary, &destination)?;
    Ok(destination)
}

pub fn read_renderer_status(session_dir: &Path) -> io::Result<UnrealRendererStatus> {
    let bytes = fs::read(session_dir.join(RENDERER_STATUS_FILE))?;
    let status = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    Ok(status)
}

pub fn read_camera_feedback(session_dir: &Path) -> io::Result<UnrealCameraFeedback> {
    let bytes = fs::read(session_dir.join(CAMERA_FEEDBACK_FILE))?;
    let feedback = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    Ok(feedback)
}

/// Asks the viewer for one still of its current view. The file is swapped in
/// atomically; the viewer answers each new sequence once.
pub fn publish_print_capture_request(
    session_dir: &Path,
    request: &UnrealPrintCaptureRequest,
) -> io::Result<PathBuf> {
    fs::create_dir_all(session_dir)?;
    let destination = session_dir.join(PRINT_CAPTURE_REQUEST_FILE);
    let temporary = session_dir.join("print-capture-request.next.json");
    write_json(&temporary, request)?;
    replace_file(&temporary, &destination)?;
    Ok(destination)
}

pub fn read_print_capture_result(session_dir: &Path) -> io::Result<UnrealPrintCaptureResult> {
    let bytes = fs::read(session_dir.join(PRINT_CAPTURE_RESULT_FILE))?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

/// The only image name the host accepts for a print capture sequence, so a
/// result can never point outside the session directory.
#[must_use]
pub fn print_capture_file_name(sequence: u64) -> String {
    format!("print-capture-{sequence:016x}.png")
}

/// Decodes and removes the still a successful result points to.
pub fn take_print_capture_image(
    session_dir: &Path,
    result: &UnrealPrintCaptureResult,
) -> io::Result<UnrealPrintStill> {
    if !result.error.is_empty() {
        return Err(io::Error::other(result.error.clone()));
    }
    if result.file != print_capture_file_name(result.sequence) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected print capture file name",
        ));
    }
    let path = session_dir.join(&result.file);
    let bytes = fs::read(&path);
    let _ = fs::remove_file(&path);
    let bytes = bytes?;
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let (width, height) =
        image::ImageReader::with_format(io::Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|error| invalid(error.to_string()))?;
    if width == 0
        || height == 0
        || width > MAX_PRINT_CAPTURE_DIMENSION
        || height > MAX_PRINT_CAPTURE_DIMENSION
    {
        return Err(invalid(format!(
            "print capture size {width}x{height} is out of range"
        )));
    }
    if (result.width, result.height) != (width, height) {
        return Err(invalid(format!(
            "print capture is {width}x{height}, expected {}x{}",
            result.width, result.height
        )));
    }
    let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|error| invalid(error.to_string()))?
        .to_rgba8()
        .into_raw();
    Ok(UnrealPrintStill {
        width,
        height,
        rgba,
    })
}

fn write_textures(session_dir: &Path, scene: &RasterScene) -> io::Result<Vec<String>> {
    let texture_dir = session_dir.join("textures");
    fs::create_dir_all(&texture_dir)?;
    scene
        .textures
        .iter()
        .enumerate()
        .map(|(index, texture)| {
            let file_name = format!(
                "texture-{index:04}-{:016x}.png",
                stable_bytes_hash(&texture.rgba)
            );
            let relative = format!("textures/{file_name}");
            let path = texture_dir.join(file_name);
            if !path.exists() {
                fs::write(&path, encode_texture_png(texture)?)?;
            }
            Ok(relative)
        })
        .collect()
}

/// Encodes validated RGBA texture bytes for immutable live-protocol payloads.
pub fn encode_rgba_texture_png(width: u32, height: u32, rgba: &[u8]) -> io::Result<Vec<u8>> {
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid RGBA texture size"))?;
    let mut encoded = io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(io::Error::other)?;
    Ok(encoded.into_inner())
}

#[cfg(test)]
std::thread_local! {
    static TEXTURE_PNG_ENCODINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FURNITURE_RASTER_TEXTURE_BYTES_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn encode_texture_png(texture: &sh3d_render::RasterTexture) -> io::Result<Vec<u8>> {
    #[cfg(test)]
    TEXTURE_PNG_ENCODINGS.with(|count| count.set(count.get() + 1));
    // UV conversion applies to every scene texture, including label planes.
    // Flipping label pixels here as well would undo that conversion.
    encode_rgba_texture_png(texture.width, texture.height, &texture.rgba)
}

/// Publication-local preparation of immutable texture pixels. Resource keys
/// and material channels may differ while decoded images are identical. The
/// raw digest avoids repeated compression, but wire identity still comes from
/// the unchanged PNG encoder and its content-addressed output bytes.
struct ProjectedTextureCatalog {
    texture_alpha_modes: Vec<TextureAlphaMode>,
    texture_files: Vec<String>,
    encoded_textures: BTreeMap<String, Arc<[u8]>>,
}

struct FurnitureTextureCatalog {
    textures: Vec<sh3d_render::RasterTexture>,
    projected: ProjectedTextureCatalog,
}

impl ProjectedTextureCatalog {
    fn new(
        textures: &[sh3d_render::RasterTexture],
        used: Option<&BTreeSet<usize>>,
    ) -> Result<Self, live_ipc::LiveIpcError> {
        let mut result = Self {
            texture_alpha_modes: Vec::with_capacity(textures.len()),
            texture_files: Vec::with_capacity(textures.len()),
            encoded_textures: BTreeMap::new(),
        };
        let mut content = BTreeMap::new();
        for (index, texture) in textures.iter().enumerate() {
            if used.is_some_and(|used| !used.contains(&index)) {
                result.texture_files.push(String::new());
                result.texture_alpha_modes.push(TextureAlphaMode::Opaque);
                continue;
            }
            let key = (
                texture.width,
                texture.height,
                live_ipc::Sha256Digest::of(&texture.rgba),
            );
            let (name, alpha) = match content.get(&key) {
                Some(prepared) => prepared,
                None => {
                    let bytes = encode_texture_png(texture)?;
                    let digest = live_ipc::Sha256Digest::of(&bytes);
                    let name = format!("visual-texture-{digest}.png");
                    result.encoded_textures.insert(name.clone(), bytes.into());
                    content
                        .entry(key)
                        .or_insert((name, texture_alpha_mode(texture)))
                }
            };
            result.texture_files.push(name.clone());
            result.texture_alpha_modes.push(*alpha);
        }
        Ok(result)
    }
}

fn material_key(
    appearance_slot: Option<&RasterAppearanceSlotBinding>,
    opacity: f32,
    texture_alpha_mode: TextureAlphaMode,
    cull_face: sh3d_render::RasterCullFace,
    has_opacity_map: bool,
    thin_translucent: bool,
) -> MaterialKey {
    let alpha_family =
        if opacity < 0.999 || texture_alpha_mode == TextureAlphaMode::Blended || has_opacity_map {
            2
        } else if texture_alpha_mode == TextureAlphaMode::Masked {
            1
        } else {
            0
        };
    MaterialKey {
        appearance_slot: appearance_slot.map_or(0, |slot| slot.appearance_slot),
        alpha_family,
        two_sided: matches!(cull_face, sh3d_render::RasterCullFace::None),
        thin_translucent: thin_translucent && opacity > 0.0 && opacity < 0.999,
        surface_material: None,
    }
}

fn unreal_material(
    color: [f32; 4],
    texture_file: Option<String>,
    material: Option<&RasterMaterialBinding>,
    texture_files: Option<&[String]>,
    cull_face: sh3d_render::RasterCullFace,
    texture_alpha_mode: TextureAlphaMode,
) -> UnrealMaterial {
    let color = linear_material_color(color, material);
    let shininess = material.map_or(0.0, |value| value.shininess.clamp(0.0, 128.0));
    let specular_rgb = material.map_or(glam::Vec3::splat(0.5), |value| value.specular_rgb);
    let has_opacity_map = material.is_some_and(|value| value.opacity_texture_index.is_some());
    let alpha_mode =
        if color[3] < 0.999 || texture_alpha_mode == TextureAlphaMode::Blended || has_opacity_map {
            UnrealAlphaMode::Translucent
        } else if texture_alpha_mode == TextureAlphaMode::Masked {
            UnrealAlphaMode::Masked
        } else {
            UnrealAlphaMode::Opaque
        };
    let technical = |index: Option<usize>| {
        texture_files
            .and_then(|files| index.and_then(|index| files.get(index)))
            .cloned()
    };
    let roughness_texture_index = material.and_then(|value| value.roughness_texture_index);
    let metallic_texture_index = material.and_then(|value| value.metallic_texture_index);
    UnrealMaterial {
        optical_surface: material.and_then(|value| value.optical_surface),
        base_color_linear: color,
        alpha_mode,
        thin_translucent: material.is_some_and(|value| value.thin_translucent)
            && color[3] > 0.0
            && color[3] < 0.999,
        roughness: material.map_or(
            (1.0 - (shininess / 128.0).sqrt()).clamp(0.04, 1.0),
            |value| value.roughness.clamp(0.04, 1.0),
        ),
        specular: specular_rgb.max_element().clamp(0.0, 1.0),
        metallic: material.map_or(0.0, |value| value.metallic.clamp(0.0, 1.0)),
        opacity: color[3].clamp(0.0, 1.0),
        two_sided: matches!(cull_face, sh3d_render::RasterCullFace::None),
        casts_shadow: alpha_mode != UnrealAlphaMode::Translucent,
        texture_file,
        normal_texture_file: technical(material.and_then(|value| value.normal_texture_index)),
        roughness_texture_file: technical(roughness_texture_index),
        metallic_texture_file: technical(metallic_texture_index),
        metallic_roughness_packed: roughness_texture_index.is_some()
            && roughness_texture_index == metallic_texture_index,
        occlusion_texture_file: technical(material.and_then(|value| value.occlusion_texture_index)),
        emissive_texture_file: technical(material.and_then(|value| value.emissive_texture_index)),
        emissive_color_linear: material
            .and_then(|value| value.emissive_color_linear)
            .map(|color| color.to_array()),
        opacity_texture_file: technical(material.and_then(|value| value.opacity_texture_index)),
        height_texture_file: technical(material.and_then(|value| value.height_texture_index)),
    }
}

fn linear_material_color(color: [f32; 4], material: Option<&RasterMaterialBinding>) -> [f32; 4] {
    material.map_or(color, |binding| {
        binding.base_color_encoding.to_linear(glam::Vec4::from_array(color)).to_array()
    })
}

fn texture_alpha_mode(texture: &sh3d_render::RasterTexture) -> TextureAlphaMode {
    let mut has_transparency = false;
    let mut has_fractional_alpha = false;
    for alpha in texture.rgba.iter().skip(3).step_by(4).copied() {
        has_transparency |= alpha < sh3d_render::OPAQUE_TEXTURE_ALPHA;
        has_fractional_alpha |= alpha != 0 && alpha < sh3d_render::OPAQUE_TEXTURE_ALPHA;
        if has_fractional_alpha {
            return TextureAlphaMode::Blended;
        }
    }
    if has_transparency {
        TextureAlphaMode::Masked
    } else {
        TextureAlphaMode::Opaque
    }
}

/// Projects the canonical independently addressable light registry.
#[must_use]
pub fn project_live_lights(graph: &SceneGraph) -> Vec<UnrealLight> {
    fn visit(node: &SceneNode, output: &mut Vec<UnrealLight>) {
        if let SceneNodeKind::Light(light) = &node.kind {
            let intensity = light.color_rgb.max_element().max(0.0);
            let color_linear = if intensity > f32::EPSILON {
                (light.color_rgb / intensity).to_array()
            } else {
                [0.0; 3]
            };
            let position_cm = matches!(light.kind, SceneLightKind::Point)
                .then(|| to_unreal(node.transform.translation_cm));
            let attenuation_radius_cm = match light.influencing_scope {
                SceneLightScope::Sphere { radius_cm, .. } => Some(radius_cm.clamp(1.0, 1.0e7)),
                SceneLightScope::Box {
                    minimum_world_cm,
                    maximum_world_cm,
                } => {
                    let from_min = (node.transform.translation_cm - minimum_world_cm).abs();
                    let from_max = (maximum_world_cm - node.transform.translation_cm).abs();
                    Some(from_min.max(from_max).length().clamp(1.0, 1.0e7))
                }
            };
            output.push(UnrealLight {
                light_id: node.key.clone(),
                kind: match light.kind {
                    SceneLightKind::Directional => "directional",
                    SceneLightKind::Ambient => "ambient",
                    SceneLightKind::Point => "point",
                }
                .to_owned(),
                owner_id: light.owner_id.as_ref().map(ToString::to_string),
                visible: node.visibility.effective,
                intensity,
                color_linear,
                position_cm,
                direction: light.direction.map(to_unreal_direction),
                source_radius_cm: light.diameter_cm.map(|diameter| diameter / 2.0),
                attenuation_radius_cm,
            });
        }
        for child in &node.children {
            visit(child, output);
        }
    }

    let mut lights = Vec::new();
    visit(&graph.root, &mut lights);
    lights.sort_by(|left, right| left.light_id.cmp(&right.light_id));
    lights
}

/// Projects independently mutable environment state without camera or sun
/// data, so those high-frequency changes never invalidate static resources.
#[must_use]
pub fn project_live_environment(graph: &SceneGraph) -> UnrealEnvironment {
    let environment = &graph.environment;
    let terrain_presented = environment.terrain_hash.is_some();
    // The shipped viewer understands "subron" as geometry-owned ground.
    // Keep that compatibility signal when terrain hides the surroundings:
    // older viewers ignore the terrain flags and otherwise draw a flat pad
    // over below-zero terrain and ground-following architecture. This only
    // selects the viewer's environment path; it does not select or load the
    // Subron assets, or change the home's surroundings preference.
    let surroundings_preset = if terrain_presented && environment.terrain_hide_surroundings {
        "subron".to_owned()
    } else {
        environment.surroundings_preset.clone()
    };
    UnrealEnvironment {
        realistic_sky: environment.realistic_sky.clone(),
        surroundings_preset,
        surroundings_vegetation_instances: environment.surroundings_vegetation_instances.clone(),
        site_boundary: environment.site_boundary,
        terrain_presented,
        hide_surroundings: environment.terrain_hide_surroundings,
        ground_color_linear: rgb_u32(environment.ground_color),
        sky_color_linear: rgb_u32(environment.sky_color),
        light_color_linear: rgb_u32(environment.light_color),
        drawing_mode: drawing_mode_name(environment.drawing_mode).to_owned(),
        walls_alpha: environment.walls_alpha,
    }
}

fn drawing_mode_name(mode: SceneDrawingMode) -> &'static str {
    match mode {
        SceneDrawingMode::Fill => "fill",
        SceneDrawingMode::Outline => "outline",
        SceneDrawingMode::FillAndOutline => "fill-and-outline",
    }
}

fn rgb_u32(color: u32) -> [f32; 3] {
    [
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
    ]
}

fn to_unreal(value: glam::Vec3) -> [f32; 3] {
    [value.x, value.z, value.y]
}

/// Order in which a raster triangle's corners are emitted to Unreal.
///
/// Sweet Home 3D's scene keeps a single winding and expresses "show the other
/// side" through the cull face, exactly like the Java3D `PolygonAttributes` it
/// is ported from. Unreal has no equivalent per-material cull face for the
/// runtime meshes built by the viewer, so the front-culled case is baked into
/// the geometry by swapping the last two corners.
fn triangle_corner_order(cull_face: sh3d_render::RasterCullFace) -> [usize; 3] {
    if matches!(cull_face, sh3d_render::RasterCullFace::Front) {
        [0, 2, 1]
    } else {
        [0, 1, 2]
    }
}

fn to_unreal_direction(value: glam::Vec3) -> [f32; 3] {
    let value = value.normalize_or_zero();
    [value.x, value.z, value.y]
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, value).map_err(io::Error::other)?;
    writer.flush()
}

#[cfg(not(windows))]
fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(temporary, destination)
}

#[cfg(windows)]
fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    use std::time::{Duration, Instant};

    // The viewer polls the destination, so the replace can land while it
    // holds the file open for reading; Windows then refuses the rename with a
    // sharing violation or access-denied error. That is a momentary conflict,
    // not a failure of the capture: wait it out briefly before giving up.
    const RETRY_WINDOW: Duration = Duration::from_secs(2);
    const RETRY_INTERVAL: Duration = Duration::from_millis(5);
    let started = Instant::now();
    loop {
        match move_file_replacing(temporary, destination) {
            Err(error)
                if is_windows_sharing_conflict(&error) && started.elapsed() < RETRY_WINDOW =>
            {
                std::thread::sleep(RETRY_INTERVAL);
            }
            result => return result,
        }
    }
}

#[cfg(windows)]
fn is_windows_sharing_conflict(error: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    matches!(
        error.raw_os_error(),
        Some(code) if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_SHARING_VIOLATION as i32
    )
}

#[cfg(windows)]
fn move_file_replacing(temporary: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let temporary = temporary
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let destination = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        MoveFileExW(
            temporary.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn stable_bytes_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Whether the process `process_id` is still running. Unknown on platforms
/// without a cheap query, which report `true`.
#[cfg(not(windows))]
#[must_use]
pub fn process_running(process_id: u32) -> bool {
    let _ = process_id;
    true
}

/// Whether the process `process_id` is still running.
#[cfg(windows)]
#[must_use]
pub fn process_running(process_id: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject,
    };

    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
            0,
            process_id,
        )
    };
    if handle.is_null() {
        // Access denied still means the process exists; a missing process
        // fails with ERROR_INVALID_PARAMETER.
        return io::Error::last_os_error().raw_os_error() == Some(5);
    }
    let running = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
    unsafe { CloseHandle(handle) };
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_info_visibility_is_optional_for_legacy_payloads() {
        let legacy = br#"{"protocol_version":3,"sequence":1,"hovered":"","pressed":""}"#;
        let mut state: UnrealNavigationState = serde_json::from_slice(legacy).unwrap();
        assert_eq!(state.info_panel_visible, None);
        assert!(
            !serde_json::to_value(&state)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("info_panel_visible")
        );
        state.info_panel_visible = Some(true);
        let encoded = serde_json::to_vec(&state).unwrap();
        assert_eq!(
            serde_json::from_slice::<UnrealNavigationState>(&encoded)
                .unwrap()
                .info_panel_visible,
            Some(true)
        );
    }
    use glam::{Mat4, Vec2, Vec3, Vec4};
    use sh3d_core::{
        DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, Level, LightData, LightSource,
        Room, Site, Terrain, Wall,
    };
    use sh3d_render::{
        RasterCullFace, RasterLineSegment, RasterLineVertex, RasterTriangle, RasterTriangleGroup,
        RasterVertex,
    };
    use sh3d_scene::{
        ModelCullFace, ModelPrimitive, SceneFurnitureModelInstance, SceneFurnitureModels,
        SceneModelAsset, SceneModelBounds, SceneModelMaterial, SceneModelMeshPart,
        SceneModelVertex,
    };

    #[test]
    fn authored_optics_distinct_iors_do_not_merge_the_same_paint_slot() {
        use sh3d_scene::{OpticalSurface, OpticalSurfaceMode};
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new(
            "chair", "chair", 100.0, 100.0, 100.0,
        ));
        let graph = SceneGraph::from_home(&home);
        let mut models = one_furniture_model(Mat4::IDENTITY);
        let asset = &mut std::sync::Arc::make_mut(&mut models.assets)[0];
        asset.materials[0].opacity = 0.24;
        asset.materials[0].optical_surface = Some(OpticalSurface {
            mode: OpticalSurfaceMode::Solid,
            index_of_refraction: 1.5,
        });
        asset.materials.push(asset.materials[0].clone());
        asset.materials[1]
            .optical_surface
            .as_mut()
            .unwrap()
            .index_of_refraction = 1.33;
        let mut second = asset.parts[0].clone();
        second.material_slot = 1;
        asset.parts.push(second);
        let mut scene = RasterScene::from_scene(&graph, &models);
        scene.appearance_slot_bindings.clear(); // Both material bindings share the same paint slot.
        let builders = build_triangle_sections(
            &[&scene.triangles],
            &BindingIndex::new(&scene.texture_bindings, |b| b.triangle_key),
            &BindingIndex::new(&scene.material_bindings, |b| b.triangle_key),
            &BindingIndex::new(&scene.appearance_slot_bindings, |b| b.triangle_key),
            &[],
            &[],
            &[],
        );
        assert_eq!(builders.len(), 2);
        let iors = builders
            .values()
            .map(|b| {
                b.material
                    .optical_surface
                    .unwrap()
                    .index_of_refraction
                    .to_bits()
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            iors,
            BTreeSet::from([1.33_f32.to_bits(), 1.5_f32.to_bits()])
        );
    }

    #[test]
    fn authored_optics_intermediate_files_wrap_in_validated_manifests_and_transition_fully() {
        use sh3d_scene::{OpticalSurface, OpticalSurfaceMode};
        let temporary = tempfile::tempdir().unwrap();
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new(
            "chair", "chair", 100., 100., 100.,
        ));
        let graph = SceneGraph::from_home(&home);
        let mut models = one_furniture_model(Mat4::IDENTITY);
        std::sync::Arc::make_mut(&mut models.assets)[0].materials[0].opacity = 0.24;
        let legacy = RasterScene::from_scene(&graph, &models);
        let baseline_dir = temporary.path().join("baseline");
        let (baseline, mut state) =
            write_scene_delta(&baseline_dir, 1, [0; 7], &legacy, &graph, None).unwrap();
        let baseline_bytes = fs::read(baseline).unwrap();
        let mut generation = 1;
        for mode in [OpticalSurfaceMode::Thin, OpticalSurfaceMode::Solid] {
            generation += 1;
            let material = &mut std::sync::Arc::make_mut(&mut models.assets)[0].materials[0];
            material.optical_surface = Some(OpticalSurface {
                    mode,
                    index_of_refraction: 1.5,
                });
            material.thin_translucent = mode == OpticalSurfaceMode::Thin;
            let explicit = RasterScene::from_scene(&graph, &models);
            let (path, next) = write_scene_delta(&baseline_dir, generation, [0; 7], &explicit, &graph, Some(&state)).unwrap();
            let snapshot = read_scene_snapshot(&path).unwrap();
            assert_eq!(snapshot.protocol_version, 4);
            if state.scene_format_version == 3 {
                assert_eq!(snapshot.base_sequence, 0);
                assert!(snapshot.retained_groups.is_empty());
            }
            // The actual subron/workshop callers wrap a full raw artifact in
            // CompleteScenePublication before supplying its validated manifest.
            let full = write_scene_snapshot(&temporary.path().join("wrapper"), generation, [0; 7], &explicit, &graph).unwrap();
            let full = read_scene_snapshot(&full).unwrap();
            let payload = live_ipc::ImmutablePayload {
                logical_name: full.geometry_file.clone(), kind: live_ipc::PayloadKind::GeometryBin,
                format_version: 1, bytes: fs::read(temporary.path().join("wrapper").join(&full.geometry_file)).unwrap().into(),
            };
            let publication = live_ipc::CompleteScenePublication::new(live_ipc::ModelGeneration(generation), full, vec![payload]).unwrap();
            let reference = live_ipc::write_immutable_snapshot(temporary.path(), &publication).unwrap();
            let restored = live_ipc::read_immutable_snapshot(temporary.path(), &reference).unwrap();
            assert_eq!(restored.scene.protocol_version, 4);
            assert!(restored.material_bindings.is_empty());
            let descriptor = restored.scene.groups.iter().flat_map(|g| &g.sections)
                .find_map(|section| section.material.optical_surface).unwrap();
            assert_eq!(descriptor.mode, mode);
            assert_eq!(descriptor.index_of_refraction, 1.5);
            state = next;
        }
        let material = &mut std::sync::Arc::make_mut(&mut models.assets)[0].materials[0];
        material.optical_surface = None;
        material.thin_translucent = false;
        let restored_legacy = RasterScene::from_scene(&graph, &models);
        let (path, _) = write_scene_delta(&baseline_dir, generation + 1, [0; 7], &restored_legacy, &graph, Some(&state)).unwrap();
        let snapshot = read_scene_snapshot(&path).unwrap();
        assert_eq!(snapshot.protocol_version, 3);
        assert_eq!(snapshot.base_sequence, 0);
        assert!(snapshot.retained_groups.is_empty());
        let output = write_scene_snapshot(
            &temporary.path().join("legacy"),
            1,
            [0; 7],
            &restored_legacy,
            &graph,
        )
        .unwrap();
        assert_eq!(fs::read(output).unwrap(), baseline_bytes);
    }

    #[test]
    fn color_encoding_identity_invalidates_numeric_rgb_alias_in_scene_delta() {
        let temporary = tempfile::tempdir().unwrap();
        let mut home = Home::default();
        home.furniture.push(HomePieceOfFurniture::new("chair", "chair", 100., 100., 100.));
        let graph = SceneGraph::from_home(&home);
        let models = one_furniture_model(Mat4::IDENTITY);
        let linear = RasterScene::from_scene(&graph, &models);
        assert!(linear.material_bindings.iter().all(|m| m.base_color_encoding == sh3d_render::RasterColorEncoding::Linear));
        let (path, base) = write_scene_delta(temporary.path(), 1, [0; 7], &linear, &graph, None).unwrap();
        let original = read_scene_snapshot(&path).unwrap();
        let mut srgb = linear.clone();
        for material in &mut srgb.material_bindings { material.base_color_encoding = sh3d_render::RasterColorEncoding::Srgb; }
        assert_eq!(linear.triangles, srgb.triangles);
        let (path, srgb_base) = write_scene_delta(temporary.path(), 2, [0; 7], &srgb, &graph, Some(&base)).unwrap();
        let decoded = read_scene_snapshot(&path).unwrap();
        assert_eq!(decoded.base_sequence, 1);
        assert!(!decoded.groups.is_empty(), "encoding alone changes actual diffuse material");
        assert!(decoded.retained_groups.is_empty());
        let before = original.groups[0].sections[0].material.base_color_linear;
        let after = decoded.groups[0].sections[0].material.base_color_linear;
        assert_ne!(before, after);
        assert_eq!(before[3], after[3]);
        let (path, _) = write_scene_delta(temporary.path(), 3, [0; 7], &linear, &graph, Some(&srgb_base)).unwrap();
        let returned = read_scene_snapshot(&path).unwrap();
        assert_eq!(returned.groups[0].revision, original.groups[0].revision, "default Linear identity remains exact");
        assert_eq!(returned.groups[0].sections[0].material, original.groups[0].sections[0].material);
    }

    fn one_furniture_model(placement: Mat4) -> SceneFurnitureModels {
        let asset = SceneModelAsset {
            key: "chair-model".to_owned(),
            locator: "chair.obj".to_owned(),
            import_hash: 7,
            bounds: SceneModelBounds {
                minimum: Vec3::ZERO,
                maximum: Vec3::ONE,
            },
            materials: vec![SceneModelMaterial {
                optical_surface: None,
                name: "chair".to_owned(),
                ambient: [0.2; 3],
                diffuse: [0.8, 0.6, 0.4],
                specular: [0.1; 3],
                shininess: 8.0,
                roughness: 0.75,
                metallic: 0.0,
                opacity: 1.0,
                illumination_model: Some(2),
                thin_translucent: false,
                diffuse_texture: None,
                diffuse_texture_index: None,
                normal_texture_index: None,
                roughness_texture_index: None,
                metallic_texture_index: None,
                occlusion_texture_index: None,
                emissive_texture_index: None,
                emissive_color_linear: None,
                opacity_texture_index: None,
            }],
            parts: vec![SceneModelMeshPart {
                group_name: "chair".to_owned(),
                shape_name: "seat".to_owned(),
                material_slot: 0,
                primitive: ModelPrimitive::Triangles,
                vertices: vec![
                    SceneModelVertex {
                        position: Vec3::ZERO,
                        normal: Some(Vec3::Y),
                        texture_coordinate: Some(Vec2::ZERO),
                    },
                    SceneModelVertex {
                        position: Vec3::X,
                        normal: Some(Vec3::Y),
                        texture_coordinate: Some(Vec2::X),
                    },
                    SceneModelVertex {
                        position: Vec3::Z,
                        normal: Some(Vec3::Y),
                        texture_coordinate: Some(Vec2::Y),
                    },
                ],
                indices: vec![0, 1, 2],
                strip_lengths: Vec::new(),
                generated_texture_coordinates: false,
            }],
        };
        SceneFurnitureModels {
            assets: vec![asset].into(),
            instances: vec![SceneFurnitureModelInstance {
                source_id: "chair".into(),
                locator: "chair.obj".to_owned(),
                asset_index: 0,
                normalization: Mat4::IDENTITY,
                placement,
                model_to_world: placement,
                world_bounds: SceneModelBounds {
                    minimum: Vec3::ZERO,
                    maximum: Vec3::ONE,
                },
                cull_face: ModelCullFace::Back,
                mirrored: false,
                back_face_shown: false,
                model_flags: None,
                color_override: None,
                texture_override: None,
                texture_override_index: None,
                texture_override_mapping: None,
                piece_size_cm: Vec3::ONE,
                shininess_override: None,
                material_overrides: Vec::new(),
                declared_model_size: None,
                resolved_model_size: 1,
                model_size_matches: None,
            }],
            ..SceneFurnitureModels::default()
        }
    }

    fn architecture_home(wall_offset: f32, wall_length: f32) -> Home {
        let mut home = Home::default();
        home.walls.push(Wall {
            id: "wall".into(),
            x_start: wall_offset,
            y_start: 0.0,
            x_end: wall_offset + wall_length,
            y_end: 0.0,
            thickness: 10.0,
            height: Some(250.0),
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: Some(0xaaaaaa),
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: Some(0xaaaaaa),
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: true,
            pattern: None,
            top_color: Some(0xaaaaaa),
            properties: BTreeMap::new(),
        });
        home.rooms.push(Room {
            id: "room".into(),
            points: vec![
                Vec2::new(0.0, 20.0),
                Vec2::new(100.0, 20.0),
                Vec2::new(100.0, 100.0),
                Vec2::new(0.0, 100.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: false,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: Some(0xbbbbbb),
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: false,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: false,
            level_id: None,
            properties: BTreeMap::new(),
        });
        home
    }

    fn architecture_wall(id: &str, start: Vec2, end: Vec2) -> Wall {
        let mut wall = architecture_home(0.0, 100.0).walls.remove(0);
        wall.id = id.into();
        wall.x_start = start.x;
        wall.y_start = start.y;
        wall.x_end = end.x;
        wall.y_end = end.y;
        wall
    }

    fn architecture_room(id: &str, points: Vec<Vec2>) -> Room {
        let mut room = architecture_home(0.0, 100.0).rooms.remove(0);
        room.id = id.into();
        room.points = points;
        room
    }

    fn changed_architecture_ids(before: &Home, after: &Home) -> Vec<String> {
        let before = architecture_projection(before)
            .scene_objects
            .into_iter()
            .map(|object| (object.scene_object_id.clone(), object))
            .collect::<BTreeMap<_, _>>();
        architecture_projection(after)
            .scene_objects
            .into_iter()
            .filter(|object| before.get(&object.scene_object_id) != Some(object))
            .map(|object| object.scene_object_id)
            .collect()
    }

    fn architecture_projection(home: &Home) -> LiveArchitectureProjection {
        let graph = SceneGraph::from_home(home);
        let raster = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
        project_live_architecture(&graph, &raster).unwrap()
    }

    #[test]
    fn visible_labels_publish_incrementally_without_changing_wall_or_room_assets() {
        let mut home = architecture_home(0.0, 100.0);
        home.labels.push(sh3d_core::Label {
            id: "text".into(),
            properties: Default::default(),
            text: "Visible text".into(),
            x: 50.0,
            y: 70.0,
            style: Some(sh3d_core::TextStyle {
                font_name: None,
                font_size: 24.0,
                bold: false,
                italic: false,
                alignment: Default::default(),
            }),
            color: Some(0xCC2233),
            outline_color: None,
            angle: 0.0,
            pitch: Some(0.0),
            elevation: 0.0,
            level_id: None,
        });
        let before = architecture_projection(&home);
        let text = before
            .scene_objects
            .iter()
            .find(|o| o.scene_object_id == "architecture:label:text")
            .unwrap();
        assert!(!before.texture_assets.is_empty());
        home.labels[0].text = "Updated text".into();
        assert_eq!(
            changed_architecture_ids(
                &{
                    let mut old = home.clone();
                    old.labels[0].text = "Visible text".into();
                    old
                },
                &home
            ),
            vec!["architecture:label:text"]
        );
        home.labels[0].pitch = None;
        let hidden = architecture_projection(&home);
        assert!(
            hidden
                .hidden_scene_object_ids
                .contains(&text.scene_object_id)
        );
        assert!(
            !hidden
                .scene_objects
                .iter()
                .any(|o| o.scene_object_id == text.scene_object_id)
        );
        for object in before
            .scene_objects
            .iter()
            .filter(|o| o.scene_object_id != text.scene_object_id)
        {
            assert!(
                hidden.scene_objects.contains(object),
                "unrelated objects retain their visual assets"
            );
        }
    }

    #[test]
    fn native_label_texture_preserves_upright_text_and_ignores_unowned_textures() {
        let texture = sh3d_render::RasterTexture {
            key: "label3d:test".into(),
            width: 1,
            height: 2,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let png = encode_texture_png(&texture).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.as_raw(), texture.rgba.as_slice());
        let home = architecture_home(0.0, 100.0);
        let graph = SceneGraph::from_home(&home);
        let mut scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
        // This deliberately invalid, unused furniture texture must never be
        // decoded or encoded while projecting architecture or editing text.
        scene.textures.push(sh3d_render::RasterTexture {
            key: "unrelated".into(),
            width: 99,
            height: 99,
            rgba: vec![],
        });
        assert!(
            project_live_architecture(&graph, &scene)
                .unwrap()
                .texture_assets
                .is_empty()
        );
    }

    #[test]
    fn architecture_projection_publishes_every_technical_texture_of_a_finish() {
        let home = architecture_home(0.0, 100.0);
        let graph = SceneGraph::from_home(&home);
        let mut scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
        let wall_key = scene
            .triangle_groups
            .iter()
            .find(|run| run.group != 0 && run.triangle_count > 0)
            .map(|run| scene.triangles[run.first_triangle].key)
            .expect("the test home owns at least one wall or room triangle");
        let first = scene.textures.len();
        for (shade, name) in [(64u8, "normal"), (128, "roughness"), (192, "height")] {
            scene.textures.push(sh3d_render::RasterTexture {
                key: format!("finish:{name}"),
                width: 1,
                height: 1,
                rgba: vec![shade, shade, 255, 255],
            });
        }
        scene.material_bindings.push(RasterMaterialBinding {
            base_color_encoding: Default::default(),
            optical_surface: None,
            triangle_key: wall_key,
            ambient_rgb: Vec3::splat(0.2),
            specular_rgb: Vec3::splat(0.5),
            shininess: 64.0,
            roughness: 0.5,
            metallic: 0.0,
            normal_texture_index: Some(first),
            roughness_texture_index: Some(first + 1),
            metallic_texture_index: None,
            occlusion_texture_index: None,
            emissive_texture_index: None,
            emissive_color_linear: None,
            opacity_texture_index: None,
            height_texture_index: Some(first + 2),
            thin_translucent: false,
        });
        let projection = project_live_architecture(&graph, &scene)
            .expect("every referenced technical texture is published as a payload");
        let referenced = projection
            .material_bindings
            .iter()
            .flat_map(|binding| binding.state.technical_texture_asset_ids.keys().cloned())
            .collect::<BTreeSet<_>>();
        assert!(referenced.contains("height"), "{referenced:?}");
        assert!(referenced.contains("normal"), "{referenced:?}");
        assert_eq!(projection.texture_assets.len(), 3);
    }

    #[test]
    fn architecture_projection_encodes_identical_texture_pixels_once() {
        let graph = SceneGraph::from_home(&architecture_home(0.0, 100.0));
        let mut scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
        let wall_key = scene
            .triangle_groups
            .iter()
            .find(|run| run.group != 0 && run.triangle_count > 0)
            .map(|run| scene.triangles[run.first_triangle].key)
            .unwrap();
        for name in ["normal", "roughness", "height"] {
            scene.textures.push(sh3d_render::RasterTexture {
                key: name.into(),
                width: 1,
                height: 1,
                rgba: vec![128, 128, 255, 255],
            });
        }
        scene
            .material_bindings
            .retain(|b| b.triangle_key != wall_key);
        scene.material_bindings.push(RasterMaterialBinding {
            base_color_encoding: Default::default(),
            optical_surface: None,
            triangle_key: wall_key,
            ambient_rgb: Vec3::splat(0.2),
            specular_rgb: Vec3::splat(0.5),
            shininess: 64.0,
            roughness: 0.5,
            metallic: 0.0,
            normal_texture_index: Some(0),
            roughness_texture_index: Some(1),
            metallic_texture_index: None,
            occlusion_texture_index: None,
            height_texture_index: Some(2),
            thin_translucent: false,
            emissive_texture_index: None,
            emissive_color_linear: None,
            opacity_texture_index: None,
        });
        TEXTURE_PNG_ENCODINGS.with(|count| count.set(0));
        let projected = project_live_architecture(&graph, &scene).unwrap();
        assert_eq!(projected.texture_assets.len(), 1);
        TEXTURE_PNG_ENCODINGS.with(|count| {
            assert_eq!(
                count.get(),
                1,
                "identical pixels under different technical names must be compressed once"
            )
        });
    }

    fn two_textured_furniture_instances() -> (SceneFurnitureModels, FurnitureSceneState) {
        use sh3d_scene::{
            FurnitureObjectState, SceneFurnitureClass, SceneModelTexture, SceneTransform,
        };
        let mut models = one_furniture_model(Mat4::IDENTITY);
        models.textures = Arc::new(
            ["first-archive/fabric", "second-archive/fabric"]
                .map(|key| SceneModelTexture {
                    key: key.into(),
                    source_name: "fabric.png".into(),
                    source_hash: 1,
                    width: 2,
                    height: 1,
                    rgba: vec![40, 80, 120, 255, 160, 120, 80, 255],
                    has_alpha: false,
                })
                .to_vec(),
        );
        let asset = &mut Arc::make_mut(&mut models.assets)[0];
        asset.materials[0].diffuse_texture_index = Some(0);
        asset.materials[0].normal_texture_index = Some(1);
        let mut second = models.instances[0].clone();
        second.source_id = "second".into();
        models.instances.push(second);
        let state = FurnitureSceneState {
            objects: models
                .instances
                .iter()
                .enumerate()
                .map(|(index, instance)| FurnitureObjectState {
                    id: instance.source_id.clone(),
                    parent_group_id: None,
                    class: SceneFurnitureClass::Piece,
                    transform: SceneTransform::IDENTITY,
                    effective_visible: true,
                    model_instance_index: Some(index),
                })
                .collect(),
            groups: Vec::new(),
            interaction: Default::default(),
        };
        (models, state)
    }

    #[test]
    fn furniture_publication_encodes_shared_texture_content_once_across_instances() {
        let (models, state) = two_textured_furniture_instances();
        TEXTURE_PNG_ENCODINGS.with(|count| count.set(0));
        let projected = project_live_furniture_scene(&models, &state).unwrap();
        assert_eq!(projected.texture_assets.len(), 1);
        let texture_payload = projected
            .payloads
            .iter()
            .find(|p| p.kind == live_ipc::PayloadKind::TexturePng)
            .unwrap();
        let expected = encode_rgba_texture_png(2, 1, &models.textures[0].rgba).unwrap();
        assert_eq!(
            texture_payload.bytes.as_ref(),
            expected.as_slice(),
            "PNG bytes and canonical asset IDs must remain unchanged"
        );
        assert_eq!(
            projected.texture_assets[0].texture_asset_id,
            live_ipc::Sha256Digest::of(&expected)
        );
        TEXTURE_PNG_ENCODINGS.with(|count| assert_eq!(count.get(), 1,
            "the publication must share compression across model names, technical slots and furniture instances"));
    }

    #[test]
    fn furniture_emission_map_reaches_typed_binding_without_reencoding_shared_pixels() {
        let (mut models, state) = two_textured_furniture_instances();
        let before = project_live_furniture_scene(&models, &state).unwrap();
        Arc::make_mut(&mut models.assets)[0].materials[0].emissive_texture_index = Some(1);
        TEXTURE_PNG_ENCODINGS.with(|count| count.set(0));
        let emitted = project_live_furniture_scene(&models, &state).unwrap();
        assert_eq!(emitted.texture_assets, before.texture_assets);
        let texture = &emitted.texture_assets[0];
        let payload = emitted
            .payloads
            .iter()
            .find(|payload| {
                payload.kind == live_ipc::PayloadKind::TexturePng
                    && payload.logical_name == texture.texture_file
            })
            .unwrap();
        assert_eq!(
            texture.texture_asset_id,
            live_ipc::Sha256Digest::of(&payload.bytes)
        );
        assert_eq!(
            image::load_from_memory(&payload.bytes)
                .unwrap()
                .to_rgba8()
                .as_raw(),
            &models.textures[1].rgba
        );
        assert_eq!(emitted.material_bindings.len(), 2);
        for (binding, original) in emitted
            .material_bindings
            .iter()
            .zip(&before.material_bindings)
        {
            assert_eq!(binding.material_binding_id, original.material_binding_id);
            assert_eq!(binding.family, original.family);
            assert_eq!(
                binding.state.technical_texture_asset_ids["emissive"],
                texture.texture_asset_id
            );
            assert_eq!(
                binding.state.technical_texture_asset_ids["emissive"],
                binding.state.technical_texture_asset_ids["normal"]
            );
            assert_eq!(
                binding.state.texture_asset_id,
                Some(texture.texture_asset_id)
            );
        }
        TEXTURE_PNG_ENCODINGS.with(|count| assert_eq!(count.get(), 1));
    }

    #[test]
    fn actual_pendant_and_sconce_ke_reach_authoritative_materials_unchanged() {
        use sh3d_core::ContentProperty;
        use sh3d_scene::{
            FurnitureModelOptions, Sh3dArchiveModelResolver, project_furniture_models,
        };
        let models_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/design-demo/models");
        // Portable Homes carry nested texture siblings in an archive. Use the
        // actual repository bytes through the same production resolver seam.
        let temporary = tempfile::tempdir().unwrap();
        let archive_path = temporary.path().join("actual-bedroom-assets.zip");
        let mut archive = zip::ZipWriter::new(File::create(&archive_path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut texture_files = BTreeSet::new();
        for name in ["bedroom_pendant", "bedside_reading_sconce", "dining_chair"] {
            for extension in ["obj", "mtl"] {
                let file = format!("{name}.{extension}");
                let bytes = fs::read(models_path.join(&file)).unwrap();
                if extension == "mtl" {
                    for line in std::str::from_utf8(&bytes).unwrap().lines() {
                        if let Some((role, file)) = line.split_once(' ')
                            && (role.starts_with("map_") || role == "bump")
                        {
                            texture_files.insert(file.to_owned());
                        }
                    }
                }
                archive
                    .start_file(format!("models/{file}"), options)
                    .unwrap();
                io::Write::write_all(&mut archive, &bytes).unwrap();
            }
        }
        for texture in texture_files {
            archive
                .start_file(format!("models/{texture}"), options)
                .unwrap();
            io::Write::write_all(&mut archive, &fs::read(models_path.join(texture)).unwrap())
                .unwrap();
        }
        archive.finish().unwrap();
        let mut home = Home::default();
        for (name, width, depth, height) in [
            ("bedroom_pendant", 29.0, 5.0, 245.75),
            ("bedside_reading_sconce", 7.0, 8.21, 38.0),
            ("dining_chair", 64.15, 55.1, 77.0),
        ] {
            let mut piece = HomePieceOfFurniture::new(name, name, width, depth, height);
            piece.model = Some(ContentProperty(format!("models/{name}.obj")));
            home.furniture.push(piece);
        }
        let models = project_furniture_models(
            &home,
            &Sh3dArchiveModelResolver::new(&archive_path),
            &FurnitureModelOptions::default(),
        );
        assert!(models.issues.is_empty(), "{:?}", models.issues);
        assert!(
            models.texture_issues.is_empty(),
            "{:?}",
            models.texture_issues
        );
        let graph = SceneGraph::from_home(&home);
        let state = FurnitureSceneState::project(&home, &graph, &models, None, false);
        let projection = project_live_furniture_scene(&models, &state).unwrap();
        let (header, inert) = project_scene_object_protocol_snapshot(1, [0; 7], &graph).unwrap();
        let complete = live_ipc::CompleteScenePublication::new_with_materials(
            live_ipc::ModelGeneration(1),
            header,
            projection.visual_assets.clone(),
            projection.scene_objects.clone(),
            projection.scene_object_groups.clone(),
            projection.interaction.clone(),
            projection.texture_assets.clone(),
            projection.material_bindings.clone(),
            projection.payloads.iter().cloned().chain([inert]).collect(),
        )
        .unwrap();
        let recovery = live_ipc::write_immutable_snapshot(temporary.path(), &complete).unwrap();
        let restored = live_ipc::read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.material_bindings, projection.material_bindings);
        assert_eq!(restored.texture_assets, projection.texture_assets);
        for name in ["bedroom_pendant", "bedside_reading_sconce"] {
            let instance = models
                .instances
                .iter()
                .find(|instance| instance.source_id.as_str() == name)
                .unwrap();
            let material = models.assets[instance.asset_index]
                .materials
                .iter()
                .find(|material| material.name == "warm_light")
                .unwrap();
            assert_eq!(material.emissive_color_linear, Some([4.0, 2.92, 1.64]));
            let texture_index = material.emissive_texture_index.unwrap();
            let expected_png = encode_rgba_texture_png(
                models.textures[texture_index].width,
                models.textures[texture_index].height,
                &models.textures[texture_index].rgba,
            )
            .unwrap();
            let expected_id = live_ipc::Sha256Digest::of(&expected_png);
            let emission = projection
                .material_bindings
                .iter()
                .filter(|binding| {
                    binding.scene_object_id == name && binding.state.emissive_color_linear.is_some()
                })
                .collect::<Vec<_>>();
            assert_eq!(emission.len(), 1, "{name}");
            assert_eq!(
                emission[0].state.emissive_color_linear,
                Some([4.0, 2.92, 1.64])
            );
            assert_eq!(
                emission[0].state.technical_texture_asset_ids["emissive"],
                expected_id
            );
            let texture = projection
                .texture_assets
                .iter()
                .find(|texture| texture.texture_asset_id == expected_id)
                .unwrap();
            let payload = projection
                .payloads
                .iter()
                .find(|payload| payload.logical_name == texture.texture_file)
                .unwrap();
            assert_eq!(payload.bytes.as_ref(), expected_png.as_slice());
        }
        assert!(
            projection
                .material_bindings
                .iter()
                .filter(|binding| binding.scene_object_id == "dining_chair")
                .all(|binding| binding.state.emissive_color_linear.is_none())
        );
        let mut changed = models.clone();
        for asset in Arc::make_mut(&mut changed.assets) {
            for material in &mut asset.materials {
                if material.emissive_color_linear.is_some() {
                    material.emissive_color_linear = Some([8.0, 5.84, 3.28]);
                }
            }
        }
        assert_ne!(models.semantic_hash64(), changed.semantic_hash64());
        let brighter = project_live_furniture_scene(&changed, &state).unwrap();
        assert_eq!(projection.texture_assets, brighter.texture_assets);
        for (before, after) in projection
            .material_bindings
            .iter()
            .zip(&brighter.material_bindings)
        {
            assert_eq!(before.material_binding_id, after.material_binding_id);
            assert_eq!(before.family, after.family);
            if before.state.emissive_color_linear.is_some() {
                assert_eq!(after.state.emissive_color_linear, Some([8.0, 5.84, 3.28]));
            } else {
                assert_eq!(before, after);
            }
        }
    }

    #[test]
    fn furniture_publication_copies_decoded_texture_catalog_once() {
        let (models, state) = two_textured_furniture_instances();
        let catalog_bytes = models.textures.iter().map(|t| t.rgba.len()).sum::<usize>();
        FURNITURE_RASTER_TEXTURE_BYTES_COPIED.with(|count| count.set(0));
        project_live_furniture_scene(&models, &state).unwrap();
        FURNITURE_RASTER_TEXTURE_BYTES_COPIED.with(|count| {
            assert_eq!(count.get(), catalog_bytes,
                "furniture leaves must share one decoded-pixel catalog rather than copying it per leaf")
        });
    }

    fn assert_furniture_publication_matches_individual_assets(
        models: &SceneFurnitureModels,
        state: &FurnitureSceneState,
    ) {
        let batch = project_live_furniture_scene(models, state).unwrap();
        for object in &state.objects {
            let individual = project_live_furniture_visual_asset(models, object.id.as_str())
                .unwrap()
                .unwrap();
            assert!(batch.visual_assets.contains(&individual.visual_asset));
            assert!(batch.scene_objects.contains(&individual.scene_object));
            assert_eq!(
                batch
                    .material_bindings
                    .iter()
                    .filter(|binding| binding.scene_object_id == object.id.as_str())
                    .cloned()
                    .collect::<Vec<_>>(),
                individual.material_bindings
            );
            for texture in individual.texture_assets {
                assert!(batch.texture_assets.contains(&texture));
            }
            for payload in individual.payloads {
                assert!(
                    batch.payloads.contains(&payload),
                    "all geometry and PNG bytes must match the standalone constructor"
                );
            }
        }
    }

    #[test]
    fn shared_furniture_texture_pixels_preserve_alpha_and_local_geometry() {
        let (mut models, state) = two_textured_furniture_instances();
        Arc::make_mut(&mut models.textures)[0].rgba[7] = 0;
        models.instances[0].normalization = Mat4::from_scale(Vec3::new(80., 40., 100.));
        models.instances[1].placement = Mat4::from_translation(Vec3::new(150., 0., 20.));
        assert_furniture_publication_matches_individual_assets(&models, &state);
        let projected = project_live_furniture_scene(&models, &state).unwrap();
        assert!(
            projected
                .visual_assets
                .iter()
                .flat_map(|asset| &asset.sections)
                .any(|section| section.family.alpha_mode == UnrealAlphaMode::Masked),
            "the shared pixels must still determine texture alpha sections"
        );
    }

    #[test]
    fn shared_furniture_catalog_preserves_custom_finishes_and_height_maps() {
        let (mut models, state) = two_textured_furniture_instances();
        let before = project_live_furniture_visual_asset(&models, "chair")
            .unwrap()
            .unwrap();
        models.finishes.push(sh3d_scene::SceneFinishBinding {
            source_id: "chair".into(),
            slot: None,
            finish: sh3d_core::finishes::Finish {
                tint: [0.7, 0.8, 0.9],
                glossiness: 0.8,
                mesh_depth_cm: 2.0,
                size_cm: [1.0; 2],
                ..Default::default()
            },
            normal: Some(1),
            roughness: None,
            metallic: None,
            ao: None,
            height: Some(1),
        });
        let finished = project_live_furniture_visual_asset(&models, "chair")
            .unwrap()
            .unwrap();
        assert_ne!(
            before.material_bindings, finished.material_bindings,
            "the regression fixture must exercise actual finish material changes"
        );
        assert!(finished.material_bindings.iter().any(|binding| {
            binding
                .state
                .technical_texture_asset_ids
                .contains_key("height")
        }));
        assert_furniture_publication_matches_individual_assets(&models, &state);
    }

    #[test]
    fn texture_publication_preserves_dimensions_and_new_pixels_even_with_reused_resource_keys() {
        let (mut models, state) = two_textured_furniture_instances();
        let images = Arc::make_mut(&mut models.textures);
        images[0].key = "same-name".into();
        images[1].key = "same-name".into();
        images[1].width = 1;
        images[1].height = 2;
        TEXTURE_PNG_ENCODINGS.with(|count| count.set(0));
        let before = project_live_furniture_scene(&models, &state).unwrap();
        let expected_ids = models
            .textures
            .iter()
            .map(|t| {
                live_ipc::Sha256Digest::of(
                    &encode_rgba_texture_png(t.width, t.height, &t.rgba).unwrap(),
                )
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            before
                .texture_assets
                .iter()
                .map(|t| t.texture_asset_id)
                .collect::<BTreeSet<_>>(),
            expected_ids
        );
        TEXTURE_PNG_ENCODINGS
            .with(|count| assert_eq!(count.get(), 2, "dimensions are part of raw image identity"));

        let images = Arc::make_mut(&mut models.textures);
        images[1].rgba[0] ^= 255;
        TEXTURE_PNG_ENCODINGS.with(|count| count.set(0));
        let after = project_live_furniture_scene(&models, &state).unwrap();
        let expected_ids = models
            .textures
            .iter()
            .map(|t| {
                live_ipc::Sha256Digest::of(
                    &encode_rgba_texture_png(t.width, t.height, &t.rgba).unwrap(),
                )
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            after
                .texture_assets
                .iter()
                .map(|t| t.texture_asset_id)
                .collect::<BTreeSet<_>>(),
            expected_ids
        );
        assert_ne!(
            before.texture_assets, after.texture_assets,
            "the cache must not carry stale images into another publication"
        );
        TEXTURE_PNG_ENCODINGS.with(|count| assert_eq!(count.get(), 2));
    }

    #[test]
    fn displaced_wall_publishes_unique_materials_and_changed_visual_geometry() {
        let home = architecture_home(0.0, 100.0);
        let graph = SceneGraph::from_home(&home);
        let mut scene = RasterScene::from_scene(&graph, &SceneFurnitureModels::default());
        let before = project_live_architecture(&graph, &scene).unwrap();
        scene.textures.push(sh3d_render::RasterTexture {
            key: "height".into(),
            width: 2,
            height: 2,
            rgba: vec![
                32, 32, 32, 255, 224, 224, 224, 255, 32, 32, 32, 255, 224, 224, 224, 255,
            ],
        });
        for t in &scene.triangles {
            if scene.appearance_slot_bindings.iter().any(|b| {
                b.triangle_key == t.key
                    && b.appearance_slot == sh3d_scene::SceneMaterialSlot::WallLeft as u64
            }) {
                scene.texture_bindings.push(RasterTextureBinding {
                    triangle_key: t.key,
                    texture_index: 0,
                    texture_coordinates: t
                        .vertices
                        .map(|v| Vec2::new(v.position_world_cm.x, v.position_world_cm.y) / 20.0),
                });
            }
        }
        let original_caps = scene
            .texture_bindings
            .iter()
            .filter(|uv| {
                let p = uv.texture_coordinates;
                (p[1] - p[0]).perp_dot(p[2] - p[0]).abs() < 1e-10
            })
            .map(|uv| {
                scene
                    .triangles
                    .iter()
                    .find(|t| t.key == uv.triangle_key)
                    .unwrap()
                    .vertices
            })
            .collect::<Vec<_>>();
        assert_eq!(original_caps.len(), 4);
        let surfaces = sh3d_scene::SceneSurfaceTextures {
            finishes: vec![sh3d_scene::SceneFinishBinding {
                source_id: "wall".into(),
                slot: Some(sh3d_scene::SceneMaterialSlot::WallLeft),
                finish: sh3d_core::finishes::Finish {
                    mesh_depth_cm: 2.0,
                    size_cm: [20.0; 2],
                    ..Default::default()
                },
                normal: None,
                roughness: None,
                metallic: None,
                ao: None,
                height: Some(0),
            }],
            ..Default::default()
        };
        sh3d_render::apply_finishes(&mut scene, &surfaces, 0);
        assert!(scene.triangles.len() > 100);
        let after = project_live_architecture(&graph, &scene).unwrap();
        let wall_asset = |p: &LiveArchitectureProjection| {
            p.scene_objects
                .iter()
                .find(|o| o.scene_object_id == "architecture:wall:wall")
                .unwrap()
                .visual_asset_id
                .clone()
        };
        assert_ne!(wall_asset(&before), wall_asset(&after));
        let ids = after
            .material_bindings
            .iter()
            .map(|b| &b.material_binding_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(ids.len(), after.material_bindings.len());
        // Degenerate-UV wall end caps are intentionally not displaced. Preserve
        // their authored state instead of merging it into the baked face state.
        let retained = scene
            .material_bindings
            .iter()
            .filter(|b| b.height_texture_index.is_some())
            .map(|b| {
                let t = scene
                    .triangles
                    .iter()
                    .find(|t| t.key == b.triangle_key)
                    .unwrap();
                let uv = scene
                    .texture_bindings
                    .iter()
                    .find(|uv| uv.triangle_key == t.key)
                    .unwrap()
                    .texture_coordinates;
                assert!((uv[1] - uv[0]).perp_dot(uv[2] - uv[0]).abs() < 1e-10);
                t.vertices
            })
            .collect::<Vec<_>>();
        assert_eq!(
            retained, original_caps,
            "only unchanged end caps can retain parallax metadata"
        );
        let bindings = after
            .material_bindings
            .iter()
            .filter(|b| b.state.technical_texture_asset_ids.contains_key("height"))
            .collect::<Vec<_>>();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].scene_object_id, "architecture:wall:wall");
        let object = after
            .scene_objects
            .iter()
            .find(|o| o.scene_object_id == bindings[0].scene_object_id)
            .unwrap();
        let asset = after
            .visual_assets
            .iter()
            .find(|a| a.visual_asset_id == object.visual_asset_id)
            .unwrap();
        assert_eq!(
            asset.sections[bindings[0].section_index as usize].index_count,
            12
        );
    }

    #[test]
    fn floor_grout_publishes_distinct_authoritative_materials_on_the_same_room_owner() {
        use sh3d_core::finishes::{
            self, Finish, Surface, SurfaceTarget, TileJointGrout, TileJoints,
        };
        let directory = tempfile::tempdir().unwrap();
        let mut maps = finishes::FinishMaps::new();
        for (name, rgba) in [
            ("base", [220, 216, 204, 255]),
            ("normal", [128, 128, 255, 255]),
            ("roughness", [21, 21, 21, 255]),
        ] {
            let path = directory.path().join(format!("{name}.png"));
            image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba))
                .save(&path)
                .unwrap();
            maps.insert(
                name.into(),
                sh3d_core::ContentProperty(path.to_string_lossy().into_owned()),
            );
        }
        let mut home = architecture_home(0.0, 100.0);
        home.walls.clear();
        home.rooms[0].points = vec![
            Vec2::ZERO,
            Vec2::new(230., 0.),
            Vec2::new(230., 450.),
            Vec2::new(0., 450.),
        ];
        let mut finish = Finish {
            size_cm: [100., 200.],
            offset_cm: [30., -70.],
            glossiness: 0.92,
            tile_joints: Some(TileJoints {
                width_cm: 0.25,
                depth_cm: 0.02,
                bevel_cm: 0.05,
                pitch_cm: None,
                grout: None,
            }),
            ..Default::default()
        };
        let target = SurfaceTarget {
            id: "room".into(),
            surface: Surface::Floor,
        };
        let project = |home: &Home| {
            let graph = SceneGraph::from_home(home);
            let surfaces = sh3d_scene::project_surface_textures(
                home,
                &graph,
                &sh3d_scene::Sh3dArchiveModelResolver::external(),
                &Default::default(),
            );
            assert!(surfaces.issues.is_empty(), "{:?}", surfaces.issues);
            let raster = RasterScene::from_scene_with_surface_textures(
                &graph,
                &Default::default(),
                &surfaces,
            );
            (project_live_architecture(&graph, &raster).unwrap(), raster)
        };
        finishes::apply(&mut home, &[target.clone()], &finish, &maps).unwrap();
        let (before, before_raster) = project(&home);
        assert_eq!(before.material_bindings.len(), 1);
        // Missing and explicit null retain the pre-grout Finish and publication.
        let old_json = serde_json::to_string(&finish).unwrap();
        assert!(!old_json.contains("grout"));
        let null_json = old_json.replace("\"bevel_cm\":0.05", "\"bevel_cm\":0.05,\"grout\":null");
        let null: Finish = serde_json::from_str(&null_json).unwrap();
        assert_eq!(null, finish);
        finishes::apply(&mut home, &[target.clone()], &null, &maps).unwrap();
        let (null_projection, null_raster) = project(&home);
        assert_eq!(before_raster, null_raster);
        assert_eq!(before.visual_assets, null_projection.visual_assets);
        assert_eq!(before.material_bindings, null_projection.material_bindings);
        assert_eq!(before.payloads, null_projection.payloads);

        finish.tile_joints.as_mut().unwrap().grout = Some(TileJointGrout {
            color_linear: [0.25, 0.23, 0.20],
            roughness: 0.65,
        });
        finishes::apply(&mut home, &[target], &finish, &maps).unwrap();
        let (after, after_raster) = project(&home);
        assert_eq!(before.scene_objects.len(), 1);
        assert_eq!(after.scene_objects.len(), 1);
        assert_eq!(
            after.scene_objects[0].scene_object_id,
            "architecture:room:room"
        );
        assert_eq!(after.material_bindings.len(), 2);
        assert_eq!(
            after
                .material_bindings
                .iter()
                .map(|b| b.material_binding_id)
                .collect::<BTreeSet<_>>()
                .len(),
            2
        );
        let grout = after
            .material_bindings
            .iter()
            .find(|b| b.state.base_color_linear == [0.25, 0.23, 0.20, 1.0])
            .unwrap();
        assert_eq!(grout.state.roughness, 0.65);
        assert_eq!(grout.state.specular, 0.5);
        assert!(grout.state.technical_texture_asset_ids.is_empty());
        assert_eq!(grout.family.alpha_mode, UnrealAlphaMode::Opaque);
        assert!(
            !grout.family.two_sided && grout.family.casts_shadow && !grout.family.thin_translucent
        );
        let stone = after
            .material_bindings
            .iter()
            .find(|b| b.material_binding_id != grout.material_binding_id)
            .unwrap();
        assert_eq!(stone.state, before.material_bindings[0].state);
        assert_ne!(grout.state.texture_asset_id, stone.state.texture_asset_id);
        assert_eq!(before_raster.triangle_groups, after_raster.triangle_groups);
        assert_eq!(
            before_raster.appearance_slot_bindings,
            after_raster.appearance_slot_bindings
        );
        assert_eq!(before_raster.triangles.len(), after_raster.triangles.len());
        for (a, b) in before_raster.triangles.iter().zip(&after_raster.triangles) {
            assert_eq!(a.vertices, b.vertices);
        }
        let again = project(&home).0;
        assert_eq!(after.visual_assets, again.visual_assets);
        assert_eq!(after.material_bindings, again.material_bindings);
        assert_eq!(after.payloads, again.payloads);
        // The authoritative wire retains both exact material states and IDs.
        assert_eq!(
            serde_json::from_value::<Vec<live_ipc::MaterialBinding>>(
                serde_json::to_value(&after.material_bindings).unwrap()
            )
            .unwrap(),
            after.material_bindings
        );
    }

    #[test]
    fn exact_material_grouping_keeps_uniform_legacy_section_bytes_and_deduplicates_identical_maps()
    {
        let home = architecture_home(0.0, 100.0);
        let graph = SceneGraph::from_home(&home);
        let scene = RasterScene::from_scene(&graph, &Default::default());
        let texture = BindingIndex::new(&scene.texture_bindings, |b| b.triangle_key);
        let material = BindingIndex::new(&scene.material_bindings, |b| b.triangle_key);
        let slot = BindingIndex::new(&scene.appearance_slot_bindings, |b| b.triangle_key);
        for (_, run) in group_triangle_runs(&scene) {
            let actual = build_triangle_sections(&[run], &texture, &material, &slot, &[], &[], &[]);
            let mut old = BTreeMap::new();
            for (mut key, builder) in actual {
                key.surface_material = None;
                assert!(
                    old.insert(key, builder).is_none(),
                    "uniform legacy appearance must keep one section"
                );
            }
            let actual = build_triangle_sections(&[run], &texture, &material, &slot, &[], &[], &[]);
            let mut actual_bytes = io::Cursor::new(Vec::new());
            let mut old_bytes = io::Cursor::new(Vec::new());
            let a = write_geometry(&mut actual_bytes, vec![("owner".into(), actual)]).unwrap();
            let b = write_geometry(&mut old_bytes, vec![("owner".into(), old)]).unwrap();
            assert_eq!(actual_bytes.into_inner(), old_bytes.into_inner());
            assert_eq!(a, b);
        }
        let mut scene = single_triangle_scene(RasterCullFace::Back);
        let mut second = scene.triangles[0].clone();
        second.key = 1;
        scene.triangles.push(second);
        scene.texture_bindings = vec![
            RasterTextureBinding {
                triangle_key: 0,
                texture_index: 0,
                texture_coordinates: [Vec2::ZERO, Vec2::X, Vec2::Y],
            },
            RasterTextureBinding {
                triangle_key: 1,
                texture_index: 1,
                texture_coordinates: [Vec2::ZERO, Vec2::X, Vec2::Y],
            },
        ];
        let texture = BindingIndex::new(&scene.texture_bindings, |b| b.triangle_key);
        let material = BindingIndex::new(&scene.material_bindings, |b| b.triangle_key);
        let slot = BindingIndex::new(&scene.appearance_slot_bindings, |b| b.triangle_key);
        let same = build_triangle_sections(
            &[&scene.triangles],
            &texture,
            &material,
            &slot,
            &[TextureAlphaMode::Opaque; 2],
            &["same.png".into(), "same.png".into()],
            &[],
        );
        assert_eq!(
            same.len(),
            1,
            "duplicate catalog records must not create extra draw sections"
        );
    }

    #[test]
    fn architecture_projection_has_stable_local_wall_and_room_ownership() {
        let before = architecture_projection(&architecture_home(0.0, 100.0));
        let translated = architecture_projection(&architecture_home(50.0, 100.0));
        assert_eq!(
            before
                .scene_objects
                .iter()
                .map(|object| object.scene_object_id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "architecture:room:room",
                "architecture:wall-trace:wall",
                "architecture:wall:wall"
            ]
        );
        let before_wall = before
            .scene_objects
            .iter()
            .find(|object| object.scene_object_id == "architecture:wall:wall")
            .unwrap();
        let translated_wall = translated
            .scene_objects
            .iter()
            .find(|object| object.scene_object_id == "architecture:wall:wall")
            .unwrap();
        assert_eq!(before_wall.visual_asset_id, translated_wall.visual_asset_id);
        assert_ne!(before_wall.transform, translated_wall.transform);
        assert_eq!(before.migrated_source_ids, vec!["room", "wall"]);

        let resized = architecture_projection(&architecture_home(0.0, 140.0));
        let resized_wall = resized
            .scene_objects
            .iter()
            .find(|object| object.scene_object_id == "architecture:wall:wall")
            .unwrap();
        assert_ne!(before_wall.visual_asset_id, resized_wall.visual_asset_id);
        let before_room = before
            .scene_objects
            .iter()
            .find(|object| object.scene_object_id == "architecture:room:room")
            .unwrap();
        let resized_room = resized
            .scene_objects
            .iter()
            .find(|object| object.scene_object_id == "architecture:room:room")
            .unwrap();
        assert_eq!(before_room, resized_room, "unrelated room remains stable");

        let mut hidden_graph = SceneGraph::from_home(&architecture_home(0.0, 100.0));
        let hidden_wall = hidden_graph
            .root
            .children
            .iter_mut()
            .find(|node| matches!(node.kind, SceneNodeKind::Wall(_)))
            .unwrap();
        hidden_wall.visibility.effective = false;
        let hidden_raster =
            RasterScene::from_scene(&hidden_graph, &SceneFurnitureModels::default());
        let hidden = project_live_architecture(&hidden_graph, &hidden_raster).unwrap();
        assert_eq!(
            hidden.hidden_scene_object_ids,
            vec!["architecture:wall-trace:wall", "architecture:wall:wall"]
        );
        assert_eq!(hidden.migrated_source_ids, vec!["room", "wall"]);
        assert!(
            hidden
                .scene_objects
                .iter()
                .all(|object| object.scene_object_id != "architecture:wall:wall")
        );
    }

    #[test]
    fn disabled_3d_editing_does_not_send_unhighlighted_selection() {
        let mut home = Home::default();
        home.furniture.push(sh3d_core::HomePieceOfFurniture::new(
            "chair", "Chair", 60.0, 60.0, 90.0,
        ));
        home.set_selected_items(vec!["chair".into()]);
        let graph = SceneGraph::from_home(&home);
        let models = SceneFurnitureModels::default();
        let state = sh3d_scene::FurnitureSceneState::project(&home, &graph, &models, None, false);
        assert_eq!(state.interaction.selected_roots.len(), 1);
        let projection = project_live_furniture_scene(&models, &state).unwrap();
        assert!(projection.interaction.selected_scene_object_ids.is_empty());
        assert!(
            projection
                .interaction
                .highlighted_scene_object_ids
                .is_empty()
        );
    }

    #[test]
    fn global_wall_alpha_is_environment_state_not_local_architecture_content() {
        let mut opaque_home = architecture_home(0.0, 100.0);
        opaque_home.environment.walls_alpha = 0.0;
        let opaque = architecture_projection(&opaque_home);
        let opaque_environment = project_live_environment(&SceneGraph::from_home(&opaque_home));
        for transparency in [0.35, 0.65, 1.0] {
            let mut translucent_home = opaque_home.clone();
            translucent_home.environment.walls_alpha = transparency;
            let translucent = architecture_projection(&translucent_home);
            assert_eq!(opaque.visual_assets, translucent.visual_assets);
            assert_eq!(opaque.scene_objects, translucent.scene_objects);
            assert_eq!(opaque.material_bindings, translucent.material_bindings);
            assert_eq!(opaque.payloads, translucent.payloads);

            let translucent_environment =
                project_live_environment(&SceneGraph::from_home(&translucent_home));
            assert_ne!(
                opaque_environment.walls_alpha,
                translucent_environment.walls_alpha
            );
        }
    }

    #[test]
    fn sketched_terrain_ground_is_published_as_live_architecture() {
        struct GrassResolver(Vec<u8>);
        impl sh3d_scene::ModelContentResolver for GrassResolver {
            fn resolve_model(
                &self,
                locator: &str,
            ) -> Result<sh3d_scene::ResolvedModelContent, String> {
                Ok(sh3d_scene::ResolvedModelContent::new(
                    locator,
                    self.0.clone(),
                    Default::default(),
                    self.0.len() as u64,
                ))
            }
        }
        let mut home = architecture_home(0.0, 100.0);
        home.site = Some(Site {
            x: -1000.0,
            y: -1000.0,
            width: 3000.0,
            depth: 3000.0,
            ..Site::default()
        });
        home.environment.ground_texture = Some(sh3d_core::HomeTexture {
            catalog_id: None,
            name: "grass".into(),
            creator: None,
            image: sh3d_core::ContentProperty("grass.png".into()),
            width: 50.0,
            height: 50.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        });
        let mut terrain = Terrain::default();
        let sketch = &mut terrain.existing.sketch;
        sketch.add_point(sh3d_core::terrain::PlanPoint::new(-800.0, -800.0), 0.0);
        sketch.add_point(sh3d_core::terrain::PlanPoint::new(-800.0, 1800.0), 0.0);
        sketch.add_point(sh3d_core::terrain::PlanPoint::new(1800.0, 1800.0), -300.0);
        home.terrain = Some(terrain);
        let graph = SceneGraph::from_home(&home);
        let grass = encode_rgba_texture_png(2, 2, &[0, 128, 0, 255].repeat(4)).unwrap();
        let environment = sh3d_scene::project_environment_3d(
            &home,
            &graph,
            &GrassResolver(grass),
            &sh3d_scene::Environment3dOptions::default(),
        );
        assert!(environment.issues.is_empty(), "{:?}", environment.issues);
        let site_meshes = environment
            .meshes
            .iter()
            .filter(|mesh| mesh.key.starts_with("site:"))
            .map(|mesh| (mesh.key.clone(), mesh.indices.len() / 3))
            .collect::<Vec<_>>();
        assert!(
            !site_meshes.is_empty(),
            "sketched terrain must project ground meshes: {environment:?}"
        );
        let raster = RasterScene::from_scene_with_environment(
            &graph,
            &SceneFurnitureModels::default(),
            &environment,
        );
        let live = project_live_environment(&graph);
        assert!(live.terrain_presented, "{site_meshes:?}");
        let architecture = project_live_architecture(&graph, &raster).unwrap();
        let ground_objects = architecture
            .scene_objects
            .iter()
            .filter(|object| {
                object
                    .scene_object_id
                    .starts_with("architecture:surroundings:site:")
            })
            .collect::<Vec<_>>();
        assert!(
            !ground_objects.is_empty(),
            "the sketched ground must reach Unreal as scene objects; meshes {site_meshes:?}, objects {:?}",
            architecture
                .scene_objects
                .iter()
                .map(|object| object.scene_object_id.as_str())
                .collect::<Vec<_>>()
        );
        for object in ground_objects {
            let asset = architecture
                .visual_assets
                .iter()
                .find(|asset| asset.visual_asset_id == object.visual_asset_id)
                .unwrap();
            assert!(
                asset.sections.iter().any(|section| section.index_count > 0),
                "{} has no triangles",
                object.scene_object_id
            );
            let payload = architecture
                .payloads
                .iter()
                .find(|payload| payload.logical_name == asset.geometry_file)
                .unwrap();
            for section in &asset.sections {
                let uvs = packed_section_uvs(&payload.bytes, section);
                // Unreal stores static mesh UVs as half floats unless the
                // asset opts into full precision, so anything past 65,504
                // becomes infinity and the texture degenerates.
                const HALF_FLOAT_MAX: f32 = 65_504.0;
                for uv in &uvs {
                    assert!(
                        uv.iter()
                            .all(|value| (0.0..=HALF_FLOAT_MAX).contains(value)),
                        "{}/{} publishes UV {uv:?} outside Unreal's half-float range",
                        object.scene_object_id,
                        section.name
                    );
                }
                if object.scene_object_id == "architecture:surroundings:site:terrain:ground" {
                    let span = uvs
                        .iter()
                        .map(|uv| uv[0])
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), u| {
                            (low.min(u), high.max(u))
                        });
                    assert!(
                        span.1 - span.0 > 1.0,
                        "the ground must keep tiling its texture after rebasing: {span:?}"
                    );
                }
            }
        }
    }

    fn packed_section_uvs(bytes: &[u8], section: &live_ipc::VisualAssetSection) -> Vec<[f32; 2]> {
        const VERTEX_BYTES: usize = 8 * 4;
        let start = usize::try_from(section.vertex_byte_offset).unwrap();
        (0..section.vertex_count as usize)
            .map(|vertex| {
                let base = start + vertex * VERTEX_BYTES + 6 * 4;
                let read = |offset: usize| {
                    f32::from_le_bytes(bytes[base + offset..base + offset + 4].try_into().unwrap())
                };
                [read(0), read(4)]
            })
            .collect()
    }

    #[test]
    fn section_uvs_are_rebased_by_whole_texture_repeats() {
        let mut uvs = vec![[99_993.25, -3.5], [100_056.0, -2.0]];
        rebase_section_uvs(&mut uvs);
        assert_eq!(uvs, vec![[0.25, 0.5], [63.0, 2.0]]);

        let mut inside_first_tile = vec![[0.2, 0.9], [0.8, 0.1]];
        rebase_section_uvs(&mut inside_first_tile);
        assert_eq!(inside_first_tile, vec![[0.2, 0.9], [0.8, 0.1]]);

        let mut empty: Vec<[f32; 2]> = Vec::new();
        rebase_section_uvs(&mut empty);
        assert!(empty.is_empty());
    }

    #[test]
    fn terrain_environment_flags_are_optional_and_projected_for_unreal() {
        let mut home = Home::default();
        home.site = Some(Site::default());
        home.terrain = Some(Terrain::default());
        home.terrain.as_mut().unwrap().display.hide_surroundings = true;
        let empty = project_live_environment(&SceneGraph::from_home(&home));
        let empty_json = serde_json::to_string(&empty).unwrap();
        assert!(!empty.terrain_presented);
        assert!(!empty.hide_surroundings);
        assert!(!empty_json.contains("terrain_presented"));
        assert!(!empty_json.contains("hide_surroundings"));

        home.terrain
            .as_mut()
            .unwrap()
            .existing
            .regions
            .push(sh3d_core::terrain::ElevationRegion {
                id: "ground".into(),
                boundary: vec![
                    sh3d_core::terrain::PlanPoint::new(-500.0, -500.0),
                    sh3d_core::terrain::PlanPoint::new(500.0, -500.0),
                    sh3d_core::terrain::PlanPoint::new(500.0, 500.0),
                    sh3d_core::terrain::PlanPoint::new(-500.0, 500.0),
                ],
                surface: sh3d_core::terrain::GradeSurface::Flat { elevation: 0.0 },
                enabled: true,
            });
        let environment = project_live_environment(&SceneGraph::from_home(&home));
        assert!(environment.terrain_presented);
        assert!(environment.hide_surroundings);
        // Packaged viewers predating the terrain flags only suppress their
        // built-in ground for published surroundings. They must not bury a
        // below-zero slope (and its attached paving) under that flat pad.
        assert_eq!(environment.surroundings_preset, "subron");
        assert_eq!(home.environment.surroundings_preset(), "default");
        // Presenting sketched terrain swaps the ground meshes: the host must
        // route it as a complete publication, never an Environment State Update.
        assert!(empty.requires_geometry_publication(&environment));
        let mut recolored = environment.clone();
        recolored.ground_color_linear = [0.1, 0.2, 0.3];
        assert!(!environment.requires_geometry_publication(&recolored));

        let json = serde_json::to_value(&environment).unwrap();
        assert_eq!(json["terrain_presented"], true);
        assert_eq!(json["hide_surroundings"], true);

        let mut old_snapshot = json;
        old_snapshot
            .as_object_mut()
            .unwrap()
            .remove("terrain_presented");
        old_snapshot
            .as_object_mut()
            .unwrap()
            .remove("hide_surroundings");
        let decoded: UnrealEnvironment = serde_json::from_value(old_snapshot).unwrap();
        assert!(!decoded.terrain_presented);
        assert!(!decoded.hide_surroundings);

        home.terrain.as_mut().unwrap().display.visible_3d = false;
        let hidden = project_live_environment(&SceneGraph::from_home(&home));
        let hidden_json = serde_json::to_string(&hidden).unwrap();
        assert!(!hidden.terrain_presented);
        assert!(!hidden.hide_surroundings);
        assert!(!hidden_json.contains("terrain_presented"));
        assert!(!hidden_json.contains("hide_surroundings"));
        assert_eq!(hidden.surroundings_preset, empty.surroundings_preset);
    }

    #[test]
    fn architecture_projection_diff_includes_join_opening_and_room_dependencies() {
        let mut joined = Home::default();
        let mut first = architecture_wall("first", Vec2::ZERO, Vec2::new(100.0, 0.0));
        let mut second = architecture_wall("second", Vec2::new(100.0, 0.0), Vec2::new(200.0, 0.0));
        first.wall_at_end_id = Some("second".into());
        second.wall_at_start_id = Some("first".into());
        joined.walls.extend([
            first,
            second,
            architecture_wall("unrelated", Vec2::new(0.0, 100.0), Vec2::new(100.0, 100.0)),
        ]);
        let mut thicker = joined.clone();
        thicker.walls[0].y_start = 30.0;
        assert_eq!(
            changed_architecture_ids(&joined, &thicker),
            vec![
                "architecture:wall-trace:first".to_owned(),
                "architecture:wall-trace:second".to_owned(),
                "architecture:wall:first".to_owned(),
                "architecture:wall:second".to_owned(),
            ]
        );

        let mut opening = Home::default();
        opening.walls.extend([
            architecture_wall("cut", Vec2::ZERO, Vec2::new(200.0, 0.0)),
            architecture_wall("far", Vec2::new(0.0, 100.0), Vec2::new(200.0, 100.0)),
        ]);
        let mut door = HomePieceOfFurniture::new("door", "Door", 40.0, 20.0, 200.0);
        door.x = 60.0;
        door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
        opening.furniture.push(door);
        let mut resized_opening = opening.clone();
        resized_opening.furniture[0].width = 70.0;
        assert_eq!(
            changed_architecture_ids(&opening, &resized_opening),
            vec!["architecture:wall-trace:cut", "architecture:wall:cut"]
        );

        let mut rooms = Home::default();
        rooms.rooms.extend([
            architecture_room(
                "under",
                vec![
                    Vec2::ZERO,
                    Vec2::new(100.0, 0.0),
                    Vec2::new(100.0, 100.0),
                    Vec2::new(0.0, 100.0),
                ],
            ),
            architecture_room(
                "over",
                vec![
                    Vec2::new(50.0, 0.0),
                    Vec2::new(150.0, 0.0),
                    Vec2::new(150.0, 100.0),
                    Vec2::new(50.0, 100.0),
                ],
            ),
            architecture_room(
                "far",
                vec![
                    Vec2::new(300.0, 0.0),
                    Vec2::new(400.0, 0.0),
                    Vec2::new(400.0, 100.0),
                    Vec2::new(300.0, 100.0),
                ],
            ),
        ]);
        let mut changed_rooms = rooms.clone();
        changed_rooms.rooms[1].points[0].x = 25.0;
        assert_eq!(
            changed_architecture_ids(&rooms, &changed_rooms),
            vec![
                "architecture:room:over".to_owned(),
                "architecture:room:under".to_owned(),
            ]
        );
    }

    #[test]
    fn live_furniture_projection_keeps_asset_identity_when_only_placement_changes() {
        let before =
            project_live_furniture_visual_asset(&one_furniture_model(Mat4::IDENTITY), "chair")
                .unwrap()
                .unwrap();
        let moved = project_live_furniture_visual_asset(
            &one_furniture_model(
                Mat4::from_translation(Vec3::new(100.0, 20.0, 50.0)) * Mat4::from_rotation_y(0.5),
            ),
            "chair",
        )
        .unwrap()
        .unwrap();

        assert_eq!(before.visual_asset, moved.visual_asset);
        assert_eq!(before.payloads, moved.payloads);
        assert_ne!(before.scene_object.transform, moved.scene_object.transform);
        assert_eq!(
            before.scene_object.visual_asset_id,
            moved.scene_object.visual_asset_id
        );
    }

    #[test]
    fn packed_architecture_paint_publishes_linear_color_and_recolors_without_geometry_changes() {
        let mut home = architecture_home(0.0, 100.0);
        home.walls[0].left_side_color = Some(0x686967);
        home.walls[0].right_side_color = Some(0x686967);
        home.walls[0].top_color = Some(0x686967);
        let before = architecture_projection(&home);
        let wall_bindings = before.material_bindings.iter().filter(|binding| {
            binding.scene_object_id == "architecture:wall:wall"
        }).collect::<Vec<_>>();
        assert!(!wall_bindings.is_empty());
        for binding in &wall_bindings {
            for (actual, expected) in binding.state.base_color_linear[..3].iter()
                .zip([0.13843162, 0.14126329, 0.13563333])
            {
                assert!((actual - expected).abs() < 1e-7);
            }
            assert_eq!(binding.state.base_color_linear[3], 1.0);
        }
        let original = home.clone();
        home.walls[0].left_side_color = Some(0x272727);
        home.walls[0].right_side_color = Some(0x272727);
        home.walls[0].top_color = Some(0x272727);
        let changed = architecture_projection(&home);
        assert_eq!(before.visual_assets, changed.visual_assets);
        assert_eq!(before.payloads, changed.payloads);
        assert_eq!(before.scene_objects, changed.scene_objects);
        assert_ne!(before.material_bindings, changed.material_bindings);
        for binding in changed.material_bindings.iter().filter(|binding| {
            binding.scene_object_id == "architecture:room:room"
        }) {
            assert!(before.material_bindings.contains(binding));
        }
        assert_eq!(before.material_bindings, architecture_projection(&original).material_bindings);
    }

    #[test]
    fn packed_furniture_overrides_decode_once_while_imported_kd_and_emission_remain_exact() {
        let mut models = one_furniture_model(Mat4::IDENTITY);
        let raw = [104.0 / 255.0, 105.0 / 255.0, 103.0 / 255.0];
        let material = &mut std::sync::Arc::make_mut(&mut models.assets)[0].materials[0];
        material.diffuse = raw;
        material.opacity = 0.24;
        material.emissive_color_linear = Some([4.0, 3.6, 2.7]);
        let imported = project_live_furniture_visual_asset(&models, "chair").unwrap().unwrap();
        assert_eq!(imported.material_bindings[0].state.base_color_linear, [raw[0], raw[1], raw[2], 0.24]);
        assert_eq!(imported.material_bindings[0].state.emissive_color_linear, Some([4.0, 3.6, 2.7]));
        models.instances[0].color_override = Some(0x686967);
        let painted = project_live_furniture_visual_asset(&models, "chair").unwrap().unwrap();
        let expected = sh3d_render::RasterColorEncoding::Srgb.to_linear(Vec3::from_array(raw).extend(0.24)).to_array();
        assert_eq!(painted.material_bindings[0].state.base_color_linear, expected);
        assert_eq!(painted.material_bindings[0].state.emissive_color_linear, Some([4.0, 3.6, 2.7]));
        assert_eq!(imported.visual_asset, painted.visual_asset);
        assert_eq!(imported.payloads, painted.payloads);
        models.instances[0].color_override = None;
        models.instances[0].material_overrides.push(sh3d_scene::SceneModelMaterialOverride {
            name: "chair".into(), key: None, color: Some(0xff686967),
            texture_locator: None, texture_index: None, texture_mapping: None, shininess: None,
        });
        let named = project_live_furniture_visual_asset(&models, "chair").unwrap().unwrap();
        assert_eq!(named.material_bindings[0].state.base_color_linear, expected);
        assert_eq!(named.visual_asset, imported.visual_asset);
        models.instances[0].material_overrides.clear();
        let restored = project_live_furniture_visual_asset(&models, "chair").unwrap().unwrap();
        assert_eq!(restored.material_bindings, imported.material_bindings);
        std::sync::Arc::make_mut(&mut models.textures).push(sh3d_scene::SceneModelTexture {
            key: "authored-albedo".into(), source_name: "authored-albedo".into(), source_hash: 7,
            width: 1, height: 1, rgba: vec![104, 105, 103, 255], has_alpha: false,
        });
        models.instances[0].texture_override_mapping = Some(sh3d_scene::SceneModelTextureMapping {
            texture_index: 0,
            scaled_transform: sh3d_scene::SceneTextureTransform { matrix: glam::Mat3::IDENTITY },
            unscaled_transform: sh3d_scene::SceneTextureTransform { matrix: glam::Mat3::IDENTITY },
            left_to_right_oriented: true,
        });
        let textured = project_live_furniture_visual_asset(&models, "chair").unwrap().unwrap();
        assert_eq!(textured.material_bindings[0].state.base_color_linear, [1.0, 1.0, 1.0, 0.24]);
        assert!(textured.material_bindings[0].state.texture_asset_id.is_some());
        assert_eq!(models.textures[0].rgba, [104, 105, 103, 255]);
    }

    #[test]
    fn finish_tint_replaces_paint_provenance_with_linear_without_double_decode() {
        let home = architecture_home(0.0, 100.0);
        let graph = SceneGraph::from_home(&home);
        let mut raster = RasterScene::from_scene(&graph, &Default::default());
        let before = raster.triangles.clone();
        let surfaces = sh3d_scene::SceneSurfaceTextures {
            finishes: vec![sh3d_scene::SceneFinishBinding {
                source_id: "wall".into(), slot: None,
                finish: sh3d_core::finishes::Finish { tint: [0.4, 0.5, 0.6], ..Default::default() },
                normal: None, roughness: None, metallic: None, ao: None, height: None,
            }],
            ..Default::default()
        };
        sh3d_render::apply_finishes(&mut raster, &surfaces, 0);
        for (old, new) in before.iter().zip(&raster.triangles) {
            assert_eq!(old.vertices, new.vertices);
        }
        let projected = project_live_architecture(&graph, &raster).unwrap();
        for binding in projected.material_bindings.iter().filter(|binding| {
            binding.scene_object_id == "architecture:wall:wall"
        }) {
            assert_eq!(binding.state.base_color_linear, [0.4_f32.powf(2.2), 0.5_f32.powf(2.2), 0.6_f32.powf(2.2), 1.0]);
        }
    }

    #[test]
    fn equal_numeric_linear_and_srgb_materials_keep_distinct_native_sections() {
        let graph = SceneGraph::from_home(&architecture_home(0.0, 100.0));
        let architecture = RasterScene::from_scene(&graph, &Default::default());
        let mut scene = single_triangle_scene(RasterCullFace::Back);
        scene.triangles[0].key = 0;
        scene.triangles[0].color = glam::Vec4::new(0.4, 0.4, 0.4, 1.0);
        let mut second = scene.triangles[0].clone();
        second.key = 1;
        scene.triangles.push(second);
        let mut linear = architecture.material_bindings[0];
        linear.triangle_key = 0;
        linear.base_color_encoding = sh3d_render::RasterColorEncoding::Linear;
        let mut srgb = linear;
        srgb.triangle_key = 1;
        srgb.base_color_encoding = sh3d_render::RasterColorEncoding::Srgb;
        scene.material_bindings = vec![linear, srgb];
        let texture = BindingIndex::new(&scene.texture_bindings, |b| b.triangle_key);
        let material = BindingIndex::new(&scene.material_bindings, |b| b.triangle_key);
        let slot = BindingIndex::new(&scene.appearance_slot_bindings, |b| b.triangle_key);
        let builders = build_triangle_sections(&[&scene.triangles], &texture, &material, &slot, &[], &[], &[]);
        assert_eq!(builders.len(), 2);
        let colors = builders.values().map(|builder| builder.material.base_color_linear[0].to_bits()).collect::<BTreeSet<_>>();
        assert_eq!(colors, BTreeSet::from([0.4_f32.to_bits(), ((0.4_f32 + 0.055) / 1.055).powf(2.4).to_bits()]));
    }

    #[test]
    fn two_material_sections_keep_geometry_identity_when_parameters_change() {
        let mut before_models = one_furniture_model(Mat4::IDENTITY);
        let asset = &mut std::sync::Arc::make_mut(&mut before_models.assets)[0];
        let mut second_material = asset.materials[0].clone();
        second_material.name = "legs".to_owned();
        second_material.diffuse = [0.2, 0.3, 0.9];
        second_material.specular = [0.8; 3];
        second_material.shininess = 96.0;
        asset.materials.push(second_material);
        let mut second_part = asset.parts[0].clone();
        second_part.group_name = "legs".to_owned();
        second_part.shape_name = "leg".to_owned();
        second_part.material_slot = 1;
        for vertex in &mut second_part.vertices {
            vertex.position += Vec3::splat(2.0);
        }
        asset.parts.push(second_part);

        let before = project_live_furniture_visual_asset(&before_models, "chair")
            .unwrap()
            .unwrap();
        let mut changed_models = before_models.clone();
        changed_models.instances[0].color_override = Some(0x44_88_cc);
        changed_models.instances[0].shininess_override = Some(0.9);
        let changed = project_live_furniture_visual_asset(&changed_models, "chair")
            .unwrap()
            .unwrap();

        assert_eq!(before.visual_asset.sections.len(), 2);
        assert_eq!(changed.visual_asset.sections.len(), 2);
        assert_eq!(before.visual_asset, changed.visual_asset);
        assert_eq!(before.payloads[0], changed.payloads[0]);
        assert_ne!(before.material_bindings, changed.material_bindings);
    }

    #[test]
    fn all_furniture_projection_deduplicates_assets_and_preserves_hierarchy_and_interaction() {
        use sh3d_scene::{
            FurnitureGroupState, FurnitureInteractionState, FurnitureObjectState,
            FurnitureSceneState, SceneFurnitureClass, SceneTransform,
        };

        let mut models = one_furniture_model(Mat4::IDENTITY);
        let mut lamp_instance = models.instances[0].clone();
        lamp_instance.source_id = "lamp".into();
        lamp_instance.placement = Mat4::from_translation(Vec3::new(50.0, 0.0, 0.0));
        lamp_instance.model_to_world = lamp_instance.placement;
        lamp_instance.color_override = Some(0x00_ff_00);
        models.instances.push(lamp_instance);
        let state = FurnitureSceneState {
            objects: vec![
                FurnitureObjectState {
                    id: "chair".into(),
                    parent_group_id: Some("group".into()),
                    class: SceneFurnitureClass::Piece,
                    transform: SceneTransform::IDENTITY,
                    effective_visible: true,
                    model_instance_index: Some(0),
                },
                FurnitureObjectState {
                    id: "lamp".into(),
                    parent_group_id: Some("group".into()),
                    class: SceneFurnitureClass::Light,
                    transform: SceneTransform::IDENTITY,
                    effective_visible: false,
                    model_instance_index: Some(1),
                },
                FurnitureObjectState {
                    id: "unresolved".into(),
                    parent_group_id: Some("group".into()),
                    class: SceneFurnitureClass::ShelfUnit,
                    transform: SceneTransform {
                        translation_cm: Vec3::new(10.0, 20.0, 30.0),
                        scale: Vec3::new(40.0, 80.0, 20.0),
                        ..SceneTransform::IDENTITY
                    },
                    effective_visible: true,
                    model_instance_index: None,
                },
            ],
            groups: vec![FurnitureGroupState {
                id: "group".into(),
                parent_group_id: None,
                child_ids: vec!["chair".into(), "lamp".into(), "unresolved".into()],
                effective_visible: true,
            }],
            interaction: FurnitureInteractionState {
                hovered_leaf: Some("chair".into()),
                selected_roots: vec!["group".into()],
                highlighted_leaves: vec!["chair".into(), "lamp".into(), "unresolved".into()],
            },
        };

        let projected = project_live_furniture_scene(&models, &state).unwrap();
        assert_eq!(projected.visual_assets.len(), 2);
        assert_eq!(projected.scene_objects.len(), 3);
        assert!(projected.scene_objects[0].visible);
        assert!(!projected.scene_objects[1].visible);
        assert_eq!(projected.scene_object_groups[0].scene_object_id, "group");
        assert_eq!(
            projected.interaction.selected_scene_object_ids,
            vec!["group"]
        );
        assert_eq!(
            projected.migrated_source_ids,
            vec![
                "chair".to_owned(),
                "lamp".to_owned(),
                "unresolved".to_owned(),
            ]
        );
        assert_eq!(
            projected
                .payloads
                .iter()
                .filter(|payload| payload.kind == live_ipc::PayloadKind::GeometryBin)
                .count(),
            2
        );
        assert_eq!(
            projected.scene_objects[0].visual_asset_id, projected.scene_objects[1].visual_asset_id,
            "instances with different parameters still share geometry"
        );
        let chair_material = projected
            .material_bindings
            .iter()
            .find(|binding| binding.scene_object_id == "chair")
            .unwrap();
        let lamp_material = projected
            .material_bindings
            .iter()
            .find(|binding| binding.scene_object_id == "lamp")
            .unwrap();
        assert_ne!(
            chair_material.state.base_color_linear, lamp_material.state.base_color_linear,
            "per-instance overrides must not be lost during asset deduplication"
        );

        let mut moved_models = models.clone();
        moved_models.instances[0].placement = Mat4::from_scale_rotation_translation(
            Vec3::new(1.0, 2.0, 1.0),
            glam::Quat::from_rotation_y(0.7),
            Vec3::new(80.0, 15.0, -45.0),
        );
        let mut moved_state = state.clone();
        moved_state.objects[1].effective_visible = true;
        moved_state.objects[2].transform.translation_cm.x += 25.0;
        moved_state.groups.clear();
        for object in &mut moved_state.objects {
            object.parent_group_id = None;
        }
        moved_state.interaction.selected_roots = vec!["chair".into()];
        moved_state.interaction.highlighted_leaves = vec!["chair".into()];
        let fresh = project_live_furniture_scene(&moved_models, &moved_state).unwrap();
        let reused =
            reproject_live_furniture_state(&moved_models, &moved_state, &projected).unwrap();
        assert_eq!(
            reused, fresh,
            "state projection must match complete projection"
        );
        assert!(
            reused
                .payloads
                .iter()
                .zip(&projected.payloads)
                .all(|(current, previous)| std::sync::Arc::ptr_eq(&current.bytes, &previous.bytes)),
            "state edits retain the prepared mesh and texture bytes"
        );
    }

    /// Two one-triangle objects, so an edit to one can be shown to leave the
    /// other alone.
    fn two_object_scene(second_offset: f32) -> RasterScene {
        let triangle = |key: u64, x: f32| RasterTriangle {
            key,
            vertices: [
                RasterVertex {
                    position_world_cm: Vec3::new(x, 0.0, 0.0),
                    normal_world: Vec3::Y,
                },
                RasterVertex {
                    position_world_cm: Vec3::new(x + 10.0, 0.0, 0.0),
                    normal_world: Vec3::Y,
                },
                RasterVertex {
                    position_world_cm: Vec3::new(x, 0.0, 10.0),
                    normal_world: Vec3::Y,
                },
            ],
            color: Vec4::new(0.5, 0.5, 0.5, 1.0),
            cull_face: RasterCullFace::Back,
        };
        RasterScene {
            triangles: vec![triangle(0, 0.0), triangle(1, 100.0 + second_offset)],
            triangle_groups: vec![
                RasterTriangleGroup {
                    group: 11,
                    first_triangle: 0,
                    triangle_count: 1,
                },
                RasterTriangleGroup {
                    group: 22,
                    first_triangle: 1,
                    triangle_count: 1,
                },
            ],
            ..RasterScene::default()
        }
    }

    #[test]
    fn moving_one_object_republishes_only_that_object() {
        let temporary = tempfile::tempdir().unwrap();
        let graph = SceneGraph::from_home(&Home::default());

        let (_, base) = write_scene_delta(
            temporary.path(),
            1,
            [0; 7],
            &two_object_scene(0.0),
            &graph,
            None,
        )
        .unwrap();
        assert_eq!(base.group_count(), 2);

        let moved = two_object_scene(25.0);
        let (path, next) =
            write_scene_delta(temporary.path(), 2, [0; 7], &moved, &graph, Some(&base)).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

        assert_eq!(decoded.base_sequence, 1);
        assert_eq!(decoded.retained_groups, vec![group_key(11)]);
        assert_eq!(decoded.groups.len(), 1, "only the moved object is rebuilt");
        assert_eq!(decoded.groups[0].key, group_key(22));
        assert_eq!(
            next.group_count(),
            2,
            "the state still describes both objects"
        );

        // The unchanged object is not packed at all, so the delta's geometry is
        // strictly smaller than a full snapshot of the same scene.
        let delta_bytes = fs::metadata(temporary.path().join(&decoded.geometry_file))
            .unwrap()
            .len();
        let (full_path, _) =
            write_scene_delta(temporary.path(), 3, [0; 7], &moved, &graph, None).unwrap();
        let full: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(full_path).unwrap()).unwrap();
        let full_bytes = fs::metadata(temporary.path().join(&full.geometry_file))
            .unwrap()
            .len();
        assert!(
            delta_bytes < full_bytes,
            "delta wrote {delta_bytes} bytes, full snapshot wrote {full_bytes}"
        );
        assert_eq!(full.base_sequence, 0);
        assert_eq!(full.groups.len(), 2);
        assert!(full.retained_groups.is_empty());
    }

    #[test]
    fn furniture_groups_are_published_as_dynamic_geometry() {
        let temporary = tempfile::tempdir().unwrap();
        let mut home = Home::default();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        let group = sh3d_render::raster_group_id(&piece.id);
        home.furniture.push(piece);
        let graph = SceneGraph::from_home(&home);
        let mut scene = two_object_scene(0.0);
        scene.triangles.truncate(1);
        scene.triangle_groups = vec![RasterTriangleGroup {
            group,
            first_triangle: 0,
            triangle_count: 1,
        }];

        let (path, _) =
            write_scene_delta(temporary.path(), 1, [0; 7], &scene, &graph, None).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();

        assert_eq!(decoded.groups.len(), 1);
        assert!(decoded.groups[0].dynamic);
    }

    #[test]
    fn line_segments_are_exported_as_a_protocol_v3_mesh_group() {
        let temporary = tempfile::tempdir().unwrap();
        let graph = SceneGraph::from_home(&Home::default());
        let mut scene = two_object_scene(0.0);
        scene.line_segments.push(RasterLineSegment {
            key: 2,
            vertices: [
                RasterLineVertex {
                    position_world_cm: Vec3::new(10.0, 20.0, 30.0),
                    texture_coordinate: Vec2::ZERO,
                },
                RasterLineVertex {
                    position_world_cm: Vec3::new(40.0, 50.0, 60.0),
                    texture_coordinate: Vec2::ZERO,
                },
            ],
            color: Vec4::new(0.0, 0.0, 0.7102, 1.0),
            texture_index: None,
        });

        let (path, state) =
            write_scene_delta(temporary.path(), 1, [0; 7], &scene, &graph, None).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let line_group = decoded
            .groups
            .iter()
            .find(|group| group.key == LINE_GROUP_KEY)
            .expect("selection lines must reach Unreal as a normal v3 mesh group");

        assert_eq!(state.group_count(), 3);
        assert_eq!(line_group.sections.len(), 1);
        assert_eq!(line_group.sections[0].vertex_count, 24);
        assert_eq!(line_group.sections[0].index_count, 36);
        assert_eq!(
            line_group.sections[0].material.base_color_linear,
            [0.0, 0.0, 0.7102, 1.0]
        );
        assert!(!line_group.sections[0].material.casts_shadow);
        assert!(
            fs::metadata(temporary.path().join(&decoded.geometry_file))
                .unwrap()
                .len()
                > 0
        );
    }

    #[test]
    fn an_unchanged_scene_retains_every_group() {
        let temporary = tempfile::tempdir().unwrap();
        let graph = SceneGraph::from_home(&Home::default());
        let scene = two_object_scene(0.0);
        let (_, base) =
            write_scene_delta(temporary.path(), 1, [0; 7], &scene, &graph, None).unwrap();
        let (path, _) =
            write_scene_delta(temporary.path(), 2, [0; 7], &scene, &graph, Some(&base)).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(decoded.groups.is_empty());
        assert_eq!(decoded.retained_groups.len(), 2);
    }

    /// Minimal stand-in for the Unreal viewer: it keeps the packed geometry of
    /// every group it built and applies updates the way the actor does.
    #[derive(Default)]
    struct ReferenceViewer {
        groups: BTreeMap<String, Vec<Vec<u8>>>,
        sequence: u64,
        needs_full_scene: bool,
    }

    impl ReferenceViewer {
        fn apply(&mut self, session: &Path, path: &Path) {
            let snapshot: UnrealSceneSnapshot =
                serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(snapshot.protocol_version, PROTOCOL_VERSION);
            if snapshot.base_sequence != 0 && snapshot.base_sequence != self.sequence {
                self.needs_full_scene = true;
                return;
            }
            let geometry = fs::read(session.join(&snapshot.geometry_file)).unwrap_or_default();
            let mut live = snapshot
                .retained_groups
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>();
            if snapshot.base_sequence == 0 {
                self.groups.clear();
                live.clear();
            }
            for group in &snapshot.groups {
                live.insert(group.key.clone());
                let sections = group
                    .sections
                    .iter()
                    .map(|section| {
                        let start = section.vertex_byte_offset as usize;
                        let end = start + section.vertex_count as usize * 8 * 4;
                        geometry[start..end].to_vec()
                    })
                    .collect();
                self.groups.insert(group.key.clone(), sections);
            }
            self.groups.retain(|key, _| live.contains(key));
            self.sequence = snapshot.sequence;
            self.needs_full_scene = false;
        }
    }

    #[test]
    fn a_chain_of_deltas_rebuilds_exactly_what_a_full_snapshot_would() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let graph = SceneGraph::from_home(&Home::default());

        let mut viewer = ReferenceViewer::default();
        let (path, mut state) =
            write_scene_delta(session, 1, [0; 7], &two_object_scene(0.0), &graph, None).unwrap();
        viewer.apply(session, &path);
        assert_eq!(viewer.groups.len(), 2);

        // Three successive edits, each published as an update of the generation
        // the viewer confirmed.
        for (sequence, offset) in [(2, 5.0), (3, 11.0), (4, 17.5)] {
            let scene = two_object_scene(offset);
            let (path, next) =
                write_scene_delta(session, sequence, [0; 7], &scene, &graph, Some(&state)).unwrap();
            viewer.apply(session, &path);
            assert!(!viewer.needs_full_scene);
            assert_eq!(viewer.sequence, sequence);
            state = next;
        }

        let mut reference = ReferenceViewer::default();
        let (full, _) =
            write_scene_delta(session, 5, [0; 7], &two_object_scene(17.5), &graph, None).unwrap();
        reference.apply(session, &full);
        assert_eq!(
            viewer.groups, reference.groups,
            "incremental updates must leave the viewer holding the same geometry as a full rebuild"
        );
    }

    #[test]
    fn an_update_without_its_base_is_refused_instead_of_half_applied() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let graph = SceneGraph::from_home(&Home::default());
        let (_, state) =
            write_scene_delta(session, 1, [0; 7], &two_object_scene(0.0), &graph, None).unwrap();

        // A viewer that restarted holds nothing, so the delta the host built on
        // generation 1 cannot be applied.
        let (delta, _) = write_scene_delta(
            session,
            2,
            [0; 7],
            &two_object_scene(9.0),
            &graph,
            Some(&state),
        )
        .unwrap();
        let mut restarted = ReferenceViewer::default();
        restarted.apply(session, &delta);
        assert!(restarted.needs_full_scene);
        assert!(restarted.groups.is_empty());

        let (full, _) =
            write_scene_delta(session, 3, [0; 7], &two_object_scene(9.0), &graph, None).unwrap();
        restarted.apply(session, &full);
        assert!(!restarted.needs_full_scene);
        assert_eq!(restarted.groups.len(), 2);
    }

    #[test]
    fn a_deleted_object_disappears_from_the_update() {
        let temporary = tempfile::tempdir().unwrap();
        let graph = SceneGraph::from_home(&Home::default());
        let (_, base) = write_scene_delta(
            temporary.path(),
            1,
            [0; 7],
            &two_object_scene(0.0),
            &graph,
            None,
        )
        .unwrap();
        let mut remaining = two_object_scene(0.0);
        remaining.triangles.truncate(1);
        remaining.triangle_groups.truncate(1);
        let (path, next) =
            write_scene_delta(temporary.path(), 2, [0; 7], &remaining, &graph, Some(&base))
                .unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(next.group_count(), 1);
        assert!(decoded.groups.is_empty());
        assert_eq!(decoded.retained_groups, vec![group_key(11)]);
    }

    #[test]
    fn environment_and_light_revisions_track_their_content() {
        let temporary = tempfile::tempdir().unwrap();
        let mut home = Home::default();
        let graph = SceneGraph::from_home(&home);
        let scene = two_object_scene(0.0);
        let (first, _) =
            write_scene_delta(temporary.path(), 1, [0; 7], &scene, &graph, None).unwrap();
        let first: UnrealSceneSnapshot = serde_json::from_slice(&fs::read(first).unwrap()).unwrap();

        home.environment.ground_color = 0x00_FF_00;
        let recolored = SceneGraph::from_home(&home);
        let (second, _) =
            write_scene_delta(temporary.path(), 2, [0; 7], &scene, &recolored, None).unwrap();
        let second: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(second).unwrap()).unwrap();

        assert_ne!(first.environment_revision, second.environment_revision);
        assert_eq!(first.lights_revision, second.lights_revision);
    }

    #[test]
    fn explicit_vegetation_metadata_projects_in_home_axes_and_invalidates_static_environment() {
        let mut home = Home::default();
        let empty = project_live_environment(&SceneGraph::from_home(&home));
        let json = serde_json::to_value(&empty).unwrap();
        assert!(json.get("surroundings_vegetation_instances").is_none());
        let old: UnrealEnvironment = serde_json::from_value(json).unwrap();
        assert!(old.surroundings_vegetation_instances.is_empty());
        let tree = sh3d_core::SurroundingsVegetationInstance {
            id: "tree".into(),
            resource_key: sh3d_core::BROADLEAF_TREE_SMALL_02_RESOURCE_KEY.into(),
            position_cm: [-420.0, 1040.0, -25.0],
            yaw_radians: 0.28,
            scale: 1.25,
        };
        home.environment
            .set_surroundings_vegetation_instances(&[tree.clone()])
            .unwrap();
        let graph = SceneGraph::from_home(&home);
        let planted = project_live_environment(&graph);
        assert_eq!(planted.surroundings_vegetation_instances, vec![tree]);
        assert!(empty.requires_geometry_publication(&planted));
        assert_ne!(
            stable_value_hash(&empty).unwrap(),
            stable_value_hash(&planted).unwrap()
        );
        let decoded: UnrealEnvironment =
            serde_json::from_slice(&serde_json::to_vec(&planted).unwrap()).unwrap();
        assert_eq!(decoded, planted);
        let mut changed = planted.clone();
        changed.surroundings_vegetation_instances[0].scale += 0.1;
        assert!(planted.requires_geometry_publication(&changed));
        let mut camera_changed = graph.clone();
        camera_changed.camera.time_epoch_millis += 86400000;
        assert_eq!(project_live_environment(&camera_changed), planted);
        let mut relit = planted.clone();
        relit.sky_color_linear = [0.2, 0.3, 0.4];
        assert!(!planted.requires_geometry_publication(&relit));
    }

    #[test]
    fn live_light_and_environment_projection_has_stable_identity_and_ignores_camera_time() {
        let graph = SceneGraph::from_home(&Home::default());
        let lights = project_live_lights(&graph);
        assert!(!lights.is_empty());
        assert_eq!(
            lights
                .iter()
                .map(|light| light.light_id.as_str())
                .collect::<BTreeSet<_>>()
                .len(),
            lights.len()
        );
        let environment = project_live_environment(&graph);

        let mut camera_changed = graph.clone();
        camera_changed.camera.time_epoch_millis += 86_400_000;
        assert_eq!(project_live_lights(&camera_changed), lights);
        assert_eq!(project_live_environment(&camera_changed), environment);
    }

    #[test]
    fn live_point_light_uses_scaled_source_radius_and_box_influence_extent() {
        let mut home = Home::default();
        home.environment.subpart_size_under_light = 10.0;
        home.levels.push(Level {
            id: "ground".into(),
            properties: BTreeMap::new(),
            name: "Ground".to_owned(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 240.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        let mut room = architecture_room(
            "lit-room",
            vec![
                Vec2::ZERO,
                Vec2::new(200.0, 0.0),
                Vec2::new(200.0, 100.0),
                Vec2::new(0.0, 100.0),
            ],
        );
        room.level_id = Some("ground".into());
        home.rooms.push(room);
        let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 100.0, 40.0, 80.0);
        lamp.x = 50.0;
        lamp.y = 50.0;
        lamp.level_id = Some("ground".into());
        lamp.kind = FurnitureKind::Light(LightData {
            power: 1.0,
            light_sources: vec![LightSource {
                x: 0.5,
                y: 0.5,
                z: 0.5,
                color: 0xff_ff_ff,
                diameter: Some(0.25),
            }],
            light_source_material_names: Vec::new(),
        });
        home.furniture.push(lamp);

        let before = project_live_lights(&SceneGraph::from_home(&home))
            .into_iter()
            .find(|light| light.light_id == "furniture-light:lamp:0")
            .unwrap();
        assert_eq!(before.source_radius_cm, Some(12.5));
        let before_range = before.attenuation_radius_cm.unwrap();
        let expected_before_range = Vec3::new(150.1, 200.1, 50.1).length();
        assert!((before_range - expected_before_range).abs() < 0.01);

        home.rooms[0].points[1].x = 400.0;
        home.rooms[0].points[2].x = 400.0;
        let resized = project_live_lights(&SceneGraph::from_home(&home))
            .into_iter()
            .find(|light| light.light_id == "furniture-light:lamp:0")
            .unwrap();
        assert_eq!(resized.light_id, before.light_id);
        let expected_resized_range = Vec3::new(350.1, 200.1, 50.1).length();
        assert!((resized.attenuation_radius_cm.unwrap() - expected_resized_range).abs() < 0.01);
    }

    #[test]
    fn exports_unreal_axes_and_modern_renderer_contract() {
        let temporary = tempfile::tempdir().unwrap();
        let graph = SceneGraph::from_home(&Home::default());
        let scene = RasterScene {
            triangles: vec![RasterTriangle {
                key: 7,
                vertices: [
                    RasterVertex {
                        position_world_cm: Vec3::new(10.0, 20.0, 30.0),
                        normal_world: Vec3::Y,
                    },
                    RasterVertex {
                        position_world_cm: Vec3::new(40.0, 20.0, 30.0),
                        normal_world: Vec3::Y,
                    },
                    RasterVertex {
                        position_world_cm: Vec3::new(10.0, 20.0, 60.0),
                        normal_world: Vec3::Y,
                    },
                ],
                color: Vec4::new(0.2, 0.4, 0.6, 1.0),
                cull_face: RasterCullFace::Back,
            }],
            texture_bindings: vec![sh3d_render::RasterTextureBinding {
                triangle_key: 7,
                texture_index: 0,
                texture_coordinates: [Vec2::ZERO, Vec2::X, Vec2::Y],
            }],
            textures: vec![sh3d_render::RasterTexture {
                key: "tiny".to_owned(),
                width: 1,
                height: 1,
                rgba: vec![255, 255, 255, 255],
            }],
            ..RasterScene::default()
        };
        let path = write_scene_snapshot(temporary.path(), 1, [1; 7], &scene, &graph).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let section = &decoded.groups[0].sections[0];
        assert_eq!(section.vertex_count, 3);
        assert_eq!(section.index_count, 3);
        let geometry = fs::read(temporary.path().join(&decoded.geometry_file)).unwrap();
        let read_f32 =
            |offset: usize| f32::from_le_bytes(geometry[offset..offset + 4].try_into().unwrap());
        let vertex_offset = section.vertex_byte_offset as usize;
        assert_eq!(
            [read_f32(vertex_offset + 24), read_f32(vertex_offset + 28)],
            [0.0, 1.0],
            "OBJ bottom-origin UVs must address the same texels in Unreal's top-origin images"
        );
        assert_eq!(
            [
                read_f32(vertex_offset),
                read_f32(vertex_offset + 4),
                read_f32(vertex_offset + 8),
            ],
            [10.0, 30.0, 20.0]
        );
        assert_eq!(
            [
                read_f32(vertex_offset + 12),
                read_f32(vertex_offset + 16),
                read_f32(vertex_offset + 20),
            ],
            [0.0, 0.0, 1.0]
        );
        assert!(decoded.rendering.lumen_global_illumination);
        assert!(decoded.rendering.nanite);
        assert!(decoded.rendering.megalights);
        assert!(
            temporary
                .path()
                .join("textures")
                .read_dir()
                .unwrap()
                .next()
                .is_some()
        );
    }

    /// Unreal is left handed: the visible face of a triangle points opposite to
    /// the right-hand-rule cross product of its winding. Both cull modes must
    /// therefore end up with a winding whose visible side is the side the
    /// exported shading normals point at, otherwise the surface is either
    /// culled away or lit from behind and rendered black.
    fn unreal_visible_side(vertices: [[f32; 3]; 3]) -> Vec3 {
        let a = Vec3::from(vertices[0]);
        let b = Vec3::from(vertices[1]);
        let c = Vec3::from(vertices[2]);
        -(b - a).cross(c - a).normalize()
    }

    fn exported_triangle(session: &Path, section: &UnrealMeshSection) -> [[f32; 3]; 3] {
        let geometry = fs::read(session.join("geometry-0000000000000001.bin")).unwrap();
        let read_f32 =
            |offset: usize| f32::from_le_bytes(geometry[offset..offset + 4].try_into().unwrap());
        let read_u32 =
            |offset: usize| u32::from_le_bytes(geometry[offset..offset + 4].try_into().unwrap());
        let mut corners = [[0.0f32; 3]; 3];
        for (corner, slot) in corners.iter_mut().enumerate() {
            let vertex = read_u32(section.index_byte_offset as usize + corner * 4) as usize;
            let offset = section.vertex_byte_offset as usize + vertex * 8 * 4;
            *slot = [read_f32(offset), read_f32(offset + 4), read_f32(offset + 8)];
        }
        corners
    }

    fn single_triangle_scene(cull_face: RasterCullFace) -> RasterScene {
        // A floor quad corner wound counter-clockwise around its +Y (upward)
        // Sweet Home 3D normal, which is the winding the scene builder emits.
        let normal = Vec3::Y;
        RasterScene {
            triangles: vec![RasterTriangle {
                key: 1,
                vertices: [
                    RasterVertex {
                        position_world_cm: Vec3::new(0.0, 0.0, 0.0),
                        normal_world: normal,
                    },
                    RasterVertex {
                        position_world_cm: Vec3::new(100.0, 0.0, 0.0),
                        normal_world: normal,
                    },
                    RasterVertex {
                        position_world_cm: Vec3::new(0.0, 0.0, -100.0),
                        normal_world: normal,
                    },
                ],
                color: Vec4::new(0.5, 0.5, 0.5, 1.0),
                cull_face,
            }],
            ..RasterScene::default()
        }
    }

    #[test]
    fn front_culled_triangles_are_rewound_for_unreal_back_face_culling() {
        let graph = SceneGraph::from_home(&Home::default());

        // Back culling: Sweet Home 3D shows the side its normals point at, and
        // the winding already agrees, so the corner order must be preserved.
        let temporary = tempfile::tempdir().unwrap();
        let scene = single_triangle_scene(RasterCullFace::Back);
        let path = write_scene_snapshot(temporary.path(), 1, [0; 7], &scene, &graph).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let corners = exported_triangle(temporary.path(), &decoded.groups[0].sections[0]);
        assert!(
            unreal_visible_side(corners).dot(Vec3::Z) > 0.99,
            "back-culled floor must stay visible from above, got {corners:?}"
        );

        // Front culling marks mirrored pieces and mirrored wall openings. Unreal
        // cannot cull front faces per material here, so the exported winding is
        // reversed and the very same side stays visible and correctly lit.
        let temporary = tempfile::tempdir().unwrap();
        let scene = single_triangle_scene(RasterCullFace::Front);
        let path = write_scene_snapshot(temporary.path(), 1, [0; 7], &scene, &graph).unwrap();
        let decoded: UnrealSceneSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let mirrored = exported_triangle(temporary.path(), &decoded.groups[0].sections[0]);
        assert!(
            unreal_visible_side(mirrored).dot(Vec3::Z) < -0.99,
            "front-culled floor must become visible from below, got {mirrored:?}"
        );
        assert_ne!(corners[1], mirrored[1], "winding was not reversed");
    }

    #[test]
    fn authored_back_face_normals_survive_publication_and_mirror_composition() {
        struct PanelResolver;
        impl sh3d_scene::ModelContentResolver for PanelResolver {
            fn resolve_model(&self, _: &str) -> Result<sh3d_scene::ResolvedModelContent, String> {
                Ok(sh3d_scene::ResolvedModelContent::new(
                    "panel.obj",
                    b"v -1 -0.4 -1\nv 1 0 -1\nv 1 0.4 1\nv -1 0 1\nvn -1 5 -1\nf 1//1 3//1 2//1\nf 1//1 4//1 3//1\n".to_vec(),
                    Default::default(),
                    101,
                ))
            }
        }
        for mirrored in [false, true] {
            let mut centered_asset = None;
            for (legacy_back, flags, back_face) in [
                (false, None, false),
                (true, None, true),
                (false, Some(1), true),
                (true, Some(0), false),
            ] {
                let mut home = Home::default();
                let mut piece = HomePieceOfFurniture::new("panel", "Panel", 80., 40., 60.);
                piece.model = Some(sh3d_core::ContentProperty("panel.obj".into()));
                piece.model_mirrored = mirrored;
                piece.back_face_shown = legacy_back;
                piece.model_flags = flags;
                piece.angle = 0.4;
                home.furniture.push(piece);
                let models = sh3d_scene::project_furniture_models(
                    &home,
                    &PanelResolver,
                    &sh3d_scene::FurnitureModelOptions::default(),
                );
                assert!(models.issues.is_empty(), "{:?}", models.issues);
                let instance = &models.instances[0];
                assert_eq!(instance.back_face_shown, back_face);
                let publication = project_live_furniture_visual_asset(&models, "panel")
                    .unwrap()
                    .unwrap();
                let section = &publication.visual_asset.sections[0];
                let geometry = &publication
                    .payloads
                    .iter()
                    .find(|payload| payload.logical_name == publication.visual_asset.geometry_file)
                    .unwrap()
                    .bytes;
                let read_f32 = |offset: usize| {
                    f32::from_le_bytes(geometry[offset..offset + 4].try_into().unwrap())
                };
                let read_u32 = |offset: usize| {
                    u32::from_le_bytes(geometry[offset..offset + 4].try_into().unwrap())
                };
                let original_normal = (glam::Mat3::from_mat4(instance.normalization)
                    .inverse()
                    .transpose()
                    * Vec3::new(-1., 5., -1.))
                .normalize();
                let original_unreal =
                    Vec3::new(original_normal.x, original_normal.z, original_normal.y);
                let intended_normal = if back_face {
                    -original_unreal
                } else {
                    original_unreal
                };
                let mut corners = [[0.; 3]; 3];
                for (corner, position) in corners.iter_mut().enumerate() {
                    let vertex = read_u32(section.index_byte_offset as usize + corner * 4) as usize;
                    let offset = section.vertex_byte_offset as usize + vertex * 32;
                    *position = [read_f32(offset), read_f32(offset + 4), read_f32(offset + 8)];
                    let normal = Vec3::new(
                        read_f32(offset + 12),
                        read_f32(offset + 16),
                        read_f32(offset + 20),
                    );
                    assert!(
                        normal.dot(intended_normal) > 0.9999,
                        "published normal must select the authored side: mirrored={mirrored}, legacy={legacy_back}, flags={flags:?}, normal={normal:?}"
                    );
                }
                // Native coherent alignment uses the supplied normal as its
                // target. Remaining disagreement must come only from mirror
                // compensation baked into the producer's local corner order.
                let agreement = unreal_visible_side(corners).dot(intended_normal);
                assert_eq!(
                    agreement < 0.,
                    mirrored,
                    "intentional backside must not look like a winding defect"
                );
                let placement = glam::Mat3::from_mat4(instance.placement);
                let original_world =
                    (placement.inverse().transpose() * original_normal).normalize();
                let expected_world = if back_face {
                    -original_world
                } else {
                    original_world
                };
                let basis = glam::Mat3::from_cols(Vec3::X, Vec3::Z, Vec3::Y);
                let native_placement = basis * placement * basis;
                let published_world =
                    (native_placement.inverse().transpose() * intended_normal).normalize();
                assert!(published_world.dot(basis * expected_world) > 0.9999);
                if !back_face {
                    if let Some(default_asset) = centered_asset {
                        assert_eq!(
                            publication.visual_asset.visual_asset_id, default_asset,
                            "explicit false flags retain default geometry identity"
                        );
                    } else {
                        centered_asset = Some(publication.visual_asset.visual_asset_id);
                    }
                }
            }
        }
    }

    #[test]
    fn camera_snapshot_carries_project_time_sun_into_unreal_axes() {
        let temporary = tempfile::tempdir().unwrap();
        let home = Home::default();
        let camera = SceneCamera::from_home(&home);
        let sun = PhotoSunSky::from_home_camera(&home, &home.top_camera).unwrap();
        let path = write_camera_snapshot(temporary.path(), 9, &camera, Some(&sun)).unwrap();
        let decoded: UnrealCameraSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(decoded.sequence, 9);
        assert_eq!(decoded.daylight, Some(sun.daylight));
        assert_eq!(
            decoded.sun_direction,
            Some(to_unreal_direction(sun.sun_direction_world))
        );
    }

    #[test]
    fn renderer_ready_handshake_is_typed_and_versioned() {
        let temporary = tempfile::tempdir().unwrap();
        let expected = UnrealRendererStatus {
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
            section_count: 123,
            triangle_count: 611_666,
            scene_sequence: 3,
            camera_sequence: 4,
            needs_full_scene: false,
            rebuilt_groups: 2,
            retained_groups: 80,
            scene_build_micros: 4_400,
            visual_asset_count: 33,
            scene_object_count: 92,
            stable_light_count: 5,
            active_publication_generation: "0000000000000003".to_owned(),
            active_publication_sha256:
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
            last_live_rejection: String::new(),
            viewport_sequence: "0000000000000001".to_owned(),
            convergence_gate: "0000000000000003".to_owned(),
            quality_mode: "Settled".to_owned(),
            lumen_hit_lighting: true,
            lumen_mode: "hit_lighting".to_owned(),
            physical_width: 640,
            physical_height: 360,
            internal_width: 1280,
            internal_height: 720,
            rendering_suspended: false,
            print_capture: false,
            cinematic_capture: true,
            path_tracing: true,
            cinematic_capture_active: false,
            dedicated_video_memory: 8_589_934_592,
            message: "ready".to_owned(),
        };
        fs::write(
            temporary.path().join(RENDERER_STATUS_FILE),
            serde_json::to_vec(&expected).unwrap(),
        )
        .unwrap();
        assert_eq!(read_renderer_status(temporary.path()).unwrap(), expected);
        assert_eq!(expected.active_live_publication_generation(), Some(3));
    }

    #[test]
    fn print_capture_handshake_accepts_only_the_sequenced_still() {
        let temporary = tempfile::tempdir().unwrap();
        let session = temporary.path();
        let request = UnrealPrintCaptureRequest {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
        };
        let path = publish_print_capture_request(session, &request).unwrap();
        assert_eq!(path, session.join(PRINT_CAPTURE_REQUEST_FILE));
        let published: UnrealPrintCaptureRequest =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(published, request);
        assert!(!session.join("print-capture-request.next.json").exists());

        let rgba = [255, 0, 0, 255, 0, 0, 255, 128];
        fs::write(
            session.join(print_capture_file_name(7)),
            encode_rgba_texture_png(2, 1, &rgba).unwrap(),
        )
        .unwrap();
        let result = UnrealPrintCaptureResult {
            protocol_version: PROTOCOL_VERSION,
            sequence: 7,
            file: "print-capture-0000000000000007.png".to_owned(),
            width: 2,
            height: 1,
            error: String::new(),
        };
        fs::write(
            session.join(PRINT_CAPTURE_RESULT_FILE),
            serde_json::to_vec(&result).unwrap(),
        )
        .unwrap();
        assert_eq!(read_print_capture_result(session).unwrap(), result);
        let still = take_print_capture_image(session, &result).unwrap();
        assert_eq!((still.width, still.height), (2, 1));
        assert_eq!(still.rgba, rgba);
        assert!(!session.join(&result.file).exists());

        let escaping = UnrealPrintCaptureResult {
            file: "../print-capture-0000000000000007.png".to_owned(),
            ..result.clone()
        };
        assert!(take_print_capture_image(session, &escaping).is_err());
        let failed = UnrealPrintCaptureResult {
            error: "rendering is suspended".to_owned(),
            ..result.clone()
        };
        assert_eq!(
            take_print_capture_image(session, &failed)
                .unwrap_err()
                .to_string(),
            "rendering is suspended"
        );
        fs::write(
            session.join(print_capture_file_name(7)),
            encode_rgba_texture_png(2, 1, &rgba).unwrap(),
        )
        .unwrap();
        let mismatched = UnrealPrintCaptureResult { width: 4, ..result };
        assert!(take_print_capture_image(session, &mismatched).is_err());
        assert!(!session.join(print_capture_file_name(7)).exists());
    }

    #[test]
    fn atlas_glass_and_wood_export_as_separate_shadow_families() {
        let mut texture = sh3d_render::RasterTexture {
            key: "mixed".into(),
            width: 8,
            height: 8,
            rgba: vec![254; 8 * 8 * 4],
        };
        for y in 0..8 {
            for x in 4..8 {
                texture.rgba[(y * 8 + x) * 4 + 3] = 128;
            }
        }
        let scene = RasterScene {
            textures: vec![texture],
            triangles: (0..2)
                .map(|key| RasterTriangle {
                    key,
                    color: Vec4::ONE,
                    cull_face: RasterCullFace::Back,
                    vertices: [Vec3::ZERO, Vec3::X, Vec3::Y].map(|position_world_cm| {
                        RasterVertex {
                            position_world_cm,
                            normal_world: Vec3::Z,
                        }
                    }),
                })
                .collect(),
            texture_bindings: (0..2)
                .map(|key| RasterTextureBinding {
                    triangle_key: key,
                    texture_index: 0,
                    texture_coordinates: [Vec2::new(if key == 0 { 0.25 } else { 0.75 }, 0.5); 3],
                })
                .collect(),
            ..Default::default()
        };
        let folder = tempfile::tempdir().unwrap();
        let path = write_scene_snapshot(
            folder.path(),
            1,
            [0; 7],
            &scene,
            &SceneGraph::from_home(&Home::default()),
        )
        .unwrap();
        let exported = read_scene_snapshot(&path).unwrap();
        let sections = &exported.groups[0].sections;
        assert_eq!(sections.len(), 2);
        let wood = sections
            .iter()
            .find(|s| s.material.alpha_mode == UnrealAlphaMode::Opaque)
            .unwrap();
        let glass = sections
            .iter()
            .find(|s| s.material.alpha_mode == UnrealAlphaMode::Translucent)
            .unwrap();
        assert!(wood.material.casts_shadow);
        assert!(!glass.material.casts_shadow);
        assert_eq!(wood.index_count, 3);
        assert_eq!(glass.index_count, 3);
        assert_eq!(wood.material.texture_file, glass.material.texture_file);
    }

    #[test]
    fn texture_alpha_selects_masked_or_translucent_unreal_materials() {
        let texture = |alpha: Vec<u8>| sh3d_render::RasterTexture {
            key: "alpha".to_owned(),
            width: alpha.len() as u32,
            height: 1,
            rgba: alpha
                .into_iter()
                .flat_map(|alpha| [255, 255, 255, alpha])
                .collect(),
        };
        assert_eq!(
            texture_alpha_mode(&texture(vec![254, 255])),
            TextureAlphaMode::Opaque
        );
        assert_eq!(
            texture_alpha_mode(&texture(vec![0, 255])),
            TextureAlphaMode::Masked
        );
        assert_eq!(
            texture_alpha_mode(&texture(vec![128, 255])),
            TextureAlphaMode::Blended
        );
        let masked = unreal_material(
            [1.0, 1.0, 1.0, 1.0],
            None,
            None,
            None,
            RasterCullFace::Back,
            TextureAlphaMode::Masked,
        );
        assert_eq!(masked.alpha_mode, UnrealAlphaMode::Masked);
        assert!(masked.casts_shadow, "alpha-tested surfaces retain shadows");

        let glass = unreal_material(
            [1.0, 1.0, 1.0, 0.5],
            None,
            None,
            None,
            RasterCullFace::Back,
            TextureAlphaMode::Opaque,
        );
        assert_eq!(glass.alpha_mode, UnrealAlphaMode::Translucent);
        assert!(!glass.casts_shadow, "glass must transmit exterior light");

        let textured_glass = unreal_material(
            [1.0, 1.0, 1.0, 1.0],
            Some("glass.png".to_owned()),
            None,
            None,
            RasterCullFace::Back,
            TextureAlphaMode::Blended,
        );
        assert_eq!(textured_glass.alpha_mode, UnrealAlphaMode::Translucent);
        assert!(!textured_glass.casts_shadow);

        let opaque = unreal_material(
            [1.0, 1.0, 1.0, 1.0],
            None,
            None,
            None,
            RasterCullFace::Back,
            TextureAlphaMode::Opaque,
        );
        assert_eq!(opaque.alpha_mode, UnrealAlphaMode::Opaque);
        assert!(opaque.casts_shadow, "ordinary solid surfaces keep shadows");
    }

    #[test]
    fn optical_shader_intent_survives_furniture_projection_and_preserves_alpha_families() {
        let mut models = one_furniture_model(Mat4::IDENTITY);
        let mut home = Home::default();
        home.furniture
            .push(HomePieceOfFurniture::new("chair", "Chair", 1., 1., 1.));
        let graph = SceneGraph::from_home(&home);
        for (opacity, intent, texture_alpha, expected_alpha, expected_optical) in [
            (
                0.5,
                true,
                TextureAlphaMode::Opaque,
                UnrealAlphaMode::Translucent,
                true,
            ),
            (
                0.5,
                false,
                TextureAlphaMode::Opaque,
                UnrealAlphaMode::Translucent,
                false,
            ),
            (
                1.0,
                false,
                TextureAlphaMode::Masked,
                UnrealAlphaMode::Masked,
                false,
            ),
            (
                1.0,
                true,
                TextureAlphaMode::Opaque,
                UnrealAlphaMode::Opaque,
                false,
            ),
            (
                0.0,
                true,
                TextureAlphaMode::Opaque,
                UnrealAlphaMode::Translucent,
                false,
            ),
        ] {
            let assets = std::sync::Arc::make_mut(&mut models.assets);
            assets[0].materials[0].opacity = opacity;
            assets[0].materials[0].thin_translucent = intent;
            let raster = RasterScene::from_scene(&graph, &models);
            let binding = &raster.material_bindings[0];
            assert_eq!(binding.thin_translucent, intent);
            let material = unreal_material(
                [1.0, 1.0, 1.0, opacity],
                None,
                Some(binding),
                None,
                RasterCullFace::Back,
                texture_alpha,
            );
            assert_eq!(material.alpha_mode, expected_alpha);
            assert_eq!(material.thin_translucent, expected_optical);
            assert_eq!(
                material.casts_shadow,
                expected_alpha != UnrealAlphaMode::Translucent
            );
        }
        let generic = material_key(
            None,
            0.5,
            TextureAlphaMode::Opaque,
            RasterCullFace::Back,
            false,
            false,
        );
        let optical = material_key(
            None,
            0.5,
            TextureAlphaMode::Opaque,
            RasterCullFace::Back,
            false,
            true,
        );
        assert_ne!(
            generic, optical,
            "glass and cloth cannot share a compiled parent section"
        );
    }

    #[test]
    fn technical_pbr_maps_are_preserved_in_unreal_materials() {
        let files = [
            "normal.png",
            "roughness.png",
            "metallic.png",
            "occlusion.png",
            "emissive.png",
            "opacity.png",
            "height.png",
        ]
        .map(str::to_owned);
        let binding = RasterMaterialBinding {
            base_color_encoding: Default::default(),
            optical_surface: None,
            triangle_key: 1,
            ambient_rgb: Vec3::splat(0.2),
            specular_rgb: Vec3::splat(0.5),
            shininess: 64.0,
            roughness: 0.25,
            metallic: 0.75,
            normal_texture_index: Some(0),
            roughness_texture_index: Some(1),
            metallic_texture_index: Some(2),
            occlusion_texture_index: Some(3),
            emissive_texture_index: Some(4),
            emissive_color_linear: None,
            opacity_texture_index: Some(5),
            height_texture_index: Some(6),
            thin_translucent: false,
        };

        let material = unreal_material(
            [1.0; 4],
            None,
            Some(&binding),
            Some(&files),
            RasterCullFace::Back,
            TextureAlphaMode::Opaque,
        );

        assert_eq!(material.normal_texture_file.as_deref(), Some("normal.png"));
        assert_eq!(
            material.roughness_texture_file.as_deref(),
            Some("roughness.png")
        );
        assert_eq!(
            material.metallic_texture_file.as_deref(),
            Some("metallic.png")
        );
        assert_eq!(
            material.occlusion_texture_file.as_deref(),
            Some("occlusion.png")
        );
        assert_eq!(
            material.emissive_texture_file.as_deref(),
            Some("emissive.png")
        );
        assert_eq!(
            material.opacity_texture_file.as_deref(),
            Some("opacity.png")
        );
        assert_eq!(material.height_texture_file.as_deref(), Some("height.png"));
        assert!(!material.metallic_roughness_packed);
        assert_eq!(material.alpha_mode, UnrealAlphaMode::Translucent);
        assert!(!material.casts_shadow);
        assert_eq!(material.texture_files().count(), 7);

        let packed_binding = RasterMaterialBinding {
            metallic_texture_index: Some(1),
            ..binding
        };
        let packed = unreal_material(
            [1.0; 4],
            None,
            Some(&packed_binding),
            Some(&files),
            RasterCullFace::Back,
            TextureAlphaMode::Opaque,
        );
        assert!(packed.metallic_roughness_packed);
        assert_eq!(packed.metallic_texture_file, packed.roughness_texture_file);
        assert_ne!(
            material_key(
                None,
                1.0,
                TextureAlphaMode::Opaque,
                RasterCullFace::Back,
                false,
                false,
            ),
            material_key(
                None,
                1.0,
                TextureAlphaMode::Opaque,
                RasterCullFace::Back,
                true,
                false,
            ),
            "opacity-mapped geometry must select the translucent shader family"
        );
    }

    /// The viewer polls the handshake files, so a publish can land while it
    /// holds one open; the replace must wait for the reader instead of
    /// failing the capture.
    #[cfg(windows)]
    #[test]
    fn replace_file_waits_for_a_reader_that_denies_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let temporary = tempfile::tempdir().unwrap();
        let destination = temporary.path().join("cinematic-capture-request.json");
        let next = temporary.path().join("cinematic-capture-request.next.json");
        fs::write(&destination, b"old").unwrap();
        fs::write(&next, b"new").unwrap();
        // A reader without FILE_SHARE_DELETE, like Unreal's file manager.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&destination)
            .unwrap();
        assert!(
            is_windows_sharing_conflict(&move_file_replacing(&next, &destination).unwrap_err()),
            "an open reader must make the one-shot replace fail with a sharing conflict"
        );
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(reader);
        });
        replace_file(&next, &destination).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"new");
        assert!(!next.exists());
    }

    #[test]
    fn unreal_project_configures_the_58_archviz_rendering_profiles() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../unreal/SweetHome3DUnreal");
        let project = fs::read_to_string(root.join("SweetHome3DUnreal.uproject")).unwrap();
        assert!(project.contains("\"EngineAssociation\": \"5.8\""));
        let engine = fs::read_to_string(root.join("Config/DefaultEngine.ini")).unwrap();
        for setting in [
            "r.DynamicGlobalIlluminationMethod=0",
            "r.ReflectionMethod=2",
            "r.Lumen.HardwareRayTracing=False",
            "r.Lumen.DiffuseIndirect.Allow=0",
            "r.Lumen.Reflections.Allow=0",
            "r.Nanite.ProjectEnabled=True",
            "r.Shadow.Virtual.Enable=0",
            "r.MegaLights.Allowed=0",
            "r.MegaLights.EnableForProject=1",
            "r.AntiAliasingMethod=2",
            "r.Substrate=False",
            "r.VolumetricCloud=0",
            "r.ScreenPercentage=85",
            "r.DynamicRes.OperationMode=1",
            "r.DynamicRes.FrameTimeBudget=16.67",
            "r.DynamicRes.MinScreenPercentage=65",
            "r.DynamicRes.MaxScreenPercentage=85",
            "AspectRatioAxisConstraint=AspectRatio_MaintainXFOV",
        ] {
            assert!(engine.contains(setting), "missing Unreal setting {setting}");
        }
        // `UProjectPackagingSettings` is `config=Game`: the cooker only honours
        // these when they live in DefaultGame.ini, not DefaultEngine.ini.
        let game = fs::read_to_string(root.join("Config/DefaultGame.ini")).unwrap();
        assert!(
            !engine.contains("[/Script/UnrealEd.ProjectPackagingSettings]"),
            "packaging settings in DefaultEngine.ini are silently ignored by the cooker"
        );
        for setting in [
            "[/Script/UnrealEd.ProjectPackagingSettings]",
            "+DirectoriesToAlwaysCook=(Path=\"/Engine/BasicShapes\")",
            "+DirectoriesToAlwaysCook=(Path=\"/Engine/EngineSky/VolumetricClouds\")",
            "ApplocalPrerequisitesDirectory=(Path=\"$(EngineDir)/Binaries/ThirdParty/AppLocalDependencies\")",
        ] {
            assert!(
                game.contains(setting),
                "missing Unreal packaging setting {setting}"
            );
        }
        let bootstrap =
            fs::read_to_string(root.join("Content/Python/bootstrap_project.py")).unwrap();
        for fragment in [
            "M_SH3D_Opaque",
            "M_SH3D_Masked",
            "M_SH3D_Translucent",
            "MetallicRoughnessPacked",
            "NormalTexture",
            "OpacityTexture",
            "TLM_SURFACE_PER_PIXEL_LIGHTING",
            "cast_ray_traced_shadows",
            "SM_SH3D_NaniteTerrain",
            "set_nanite_settings",
            "Sh3dBootstrapLibrary.finish_nanite_build",
            "LevelEditorSubsystem",
            "UnrealEditorSubsystem",
        ] {
            assert!(
                bootstrap.contains(fragment),
                "missing bootstrap feature {fragment}"
            );
        }
        assert!(!bootstrap.contains("EditorLevelLibrary"));
        let packaging = fs::read_to_string(root.join("Scripts/Package.ps1")).unwrap();
        assert!(packaging.contains("& $Build SweetHome3DUnrealEditor"));
        assert!(packaging.contains("\"-ExecutePythonScript=$Bootstrap\""));
        assert!(packaging.contains("\"-project=$Project\""));
        assert!(packaging.contains("$CookDirectoryArgument"));
        assert!(packaging.contains("Content\\Environment"));
        assert!(packaging.contains("Content\\Materials"));
        assert!(packaging.contains("\"-archivedirectory=$Archive\""));
        assert!(packaging.contains("-prereqs"));
        assert!(packaging.contains("\"-applocaldirectory=$AppLocalDependenciesRoot\""));
        assert!(packaging.contains("AppLocalDependencies"));
        assert!(packaging.contains("Win64\\x64\\Microsoft.VC.CRT"));
        assert!(packaging.contains("14.50.35719.0"));
        assert!(packaging.contains("finally"));
        let runtime =
            fs::read_to_string(root.join("Source/SweetHome3DUnreal/Private/Sh3dSceneActor.cpp"))
                .unwrap();
        for fragment in [
            "geometry_file",
            "HasValidNaniteData()",
            "nanite_terrain",
            "nanite_rocks",
            "nanite_canopies",
            "SM_SH3D_NaniteRock",
            "SM_SH3D_NaniteCanopy",
            "r.MegaLights.EnableForProject",
            "r.MegaLights.Supported",
            "r.MegaLights.HardwareRayTracing",
            "RequestedQuality.Equals(TEXT(\"Cinematic\")",
            "RequestedQuality.Equals(TEXT(\"Balanced\")",
            "r.DynamicRes.OperationMode",
            "r.DynamicRes.FrameTimeBudget",
            "DequeueCompleteScene",
            "renderer-status.json",
            "casts_shadow",
            "SetCastShadow(bCastsShadow)",
            "SetAffectDynamicIndirectLighting(bStandardShadow)",
            "SetAffectDistanceFieldLighting(bStandardShadow)",
            "#include \"RenderUtils.h\"",
            "BuildParams.bCommitMeshDescription = false",
        ] {
            assert!(
                runtime.contains(fragment),
                "missing Unreal runtime feature {fragment}"
            );
        }
        assert!(!runtime.contains("PollManifest"));
        assert!(!runtime.contains("manifest.json"));
        assert!(!runtime.contains("StaticMesh->NaniteSettings.bEnabled"));
        assert!(!runtime.contains("RayTracingDefinitions.h"));
        let publisher = fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dAsyncJsonPublisher.cpp"),
        )
        .unwrap();
        assert!(publisher.contains("MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH"));
        assert!(
            !publisher.contains("PlatformFile.DeleteFile(*FinalPath);\n        if"),
            "Windows status and camera publication must not expose a delete-before-move gap"
        );
        let controller = fs::read_to_string(
            root.join("Source/SweetHome3DUnreal/Private/Sh3dViewerPlayerController.cpp"),
        )
        .unwrap();
        assert!(
            controller.contains("Json == LastNavigationStateJson"),
            "same-sized navigation states must not depend on coarse file timestamps"
        );
    }

    /// The live home is rebuilt through `BuildFromMeshDescriptions`, which
    /// cannot generate the mesh distance fields Lumen turns into surface cache
    /// cards. Only full hit lighting evaluates material and lights at the ray
    /// hit, so it is what makes daylight through the windows reach the rooms.
    /// Mode 2 is "hit lighting for reflections" and leaves diffuse global
    /// illumination — every interior — resolving against an empty cache.
    #[test]
    fn unreal_viewer_lights_interiors_without_lumen_surface_cache_cards() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../unreal/SweetHome3DUnreal");
        let engine = fs::read_to_string(root.join("Config/DefaultEngine.ini")).unwrap();
        for setting in [
            "r.Lumen.HardwareRayTracing.LightingMode=1",
            "r.Lumen.TraceMeshSDFs=0",
            "r.RayTracing.Culling=0",
        ] {
            assert!(engine.contains(setting), "missing Unreal setting {setting}");
        }
        assert!(
            !engine.contains("r.Lumen.HardwareRayTracing.LightingMode=2"),
            "hit lighting for reflections leaves diffuse global illumination unlit"
        );

        let runtime =
            fs::read_to_string(root.join("Source/SweetHome3DUnreal/Private/Sh3dSceneActor.cpp"))
                .unwrap();
        for fragment in [
            // `[SystemSettings]` outranks ECVF_SetByGameSetting, so runtime
            // overrides have to be written with ECVF_SetByCode to survive.
            "ECVF_SetByCode",
            "ELumenRayLightingModeOverride::HitLighting",
            "ConfigureLumenForRuntimeGeometry",
            // Sweet Home 3D exports four directional lights and one ambient
            // light; dropping them left homes without lamps entirely unlit.
            "Kind == TEXT(\"ambient\")",
            "Kind == TEXT(\"directional\")",
            // Ground bounce through a window is the main interior light path.
            "bLowerHemisphereIsBlack = false",
        ] {
            assert!(
                runtime.contains(fragment),
                "missing Unreal lighting fix {fragment}"
            );
        }
        assert!(
            !runtime.contains("Set(Value, ECVF_SetByGameSetting)"),
            "game settings are silently overridden by the project ini"
        );
    }
}
