//! Versioned live transport for the packaged Unreal viewport.
//!
//! Control messages are deliberately small JSON frames. Geometry and textures
//! travel in immutable mappings, and the same publication is retained as an
//! immutable file snapshot for startup and recovery.

use crate::{PROTOCOL_VERSION, UnrealAlphaMode, UnrealMeshSection, UnrealSceneSnapshot};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use thiserror::Error;

pub const ENVELOPE_VERSION: u16 = 1;
pub const LIVE_PROTOCOL_VERSION: u16 = 1;
pub const MMAP_HEADER_VERSION: u16 = 1;
pub const MMAP_HEADER_SIZE: usize = 128;
pub const FILE_SNAPSHOT_VERSION: u16 = 1;
// Large grouped-home Geometry Updates carry section/material metadata (mesh
// bytes still travel through mappings). Keep this bound in sync with Unreal.
pub const MAX_CONTROL_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MMAP_MAGIC: &[u8; 8] = b"SH3DMM01";

#[derive(Debug, Error)]
pub enum LiveIpcError {
    #[error("live IPC I/O: {0}")]
    Io(#[from] io::Error),
    #[error("live IPC JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("live IPC frame is {actual} bytes; limit is {limit}")]
    FrameTooLarge { actual: usize, limit: usize },
    #[error("invalid live IPC data: {0}")]
    Invalid(String),
    #[error("live IPC adapter: {0}")]
    Adapter(String),
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[(byte >> 4) as usize] as char);
        encoded.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn decode_hex<const N: usize>(value: &str, label: &str) -> Result<[u8; N], String> {
    if value.len() != N * 2 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "{label} must contain exactly {} hexadecimal characters",
            N * 2
        ));
    }
    let mut decoded = [0_u8; N];
    for (index, slot) in decoded.iter_mut().enumerate() {
        let pair = &value[index * 2..index * 2 + 2];
        *slot = u8::from_str_radix(pair, 16).map_err(|_| format!("invalid {label}"))?;
    }
    Ok(decoded)
}

macro_rules! byte_id {
    ($name:ident, $length:expr, $label:literal) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; $length]);

        impl $name {
            #[must_use]
            pub const fn from_bytes(bytes: [u8; $length]) -> Self {
                Self(bytes)
            }

            #[must_use]
            pub const fn as_bytes(&self) -> &[u8; $length] {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&encode_hex(&self.0))
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(&encode_hex(&self.0))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                decode_hex::<$length>(&value, $label)
                    .map(Self)
                    .map_err(serde::de::Error::custom)
            }
        }
    };
}

byte_id!(SessionId, 16, "session id");
byte_id!(MappingId, 16, "mapping id");
byte_id!(Sha256Digest, 32, "SHA-256 digest");

impl SessionId {
    #[must_use]
    pub fn random() -> Self {
        Self(*uuid::Uuid::new_v4().as_bytes())
    }
}

impl MappingId {
    #[must_use]
    pub fn random() -> Self {
        Self(*uuid::Uuid::new_v4().as_bytes())
    }
}

impl Sha256Digest {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

macro_rules! hex_u64 {
    ($name:ident, $label:literal) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u64);

        impl $name {
            pub const ZERO: Self = Self(0);

            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{:016x}", self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(&format!("{:016x}", self.0))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                if value.len() != 16 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(serde::de::Error::custom(concat!(
                        $label,
                        " must contain exactly 16 hexadecimal characters"
                    )));
                }
                u64::from_str_radix(&value, 16)
                    .map(Self)
                    .map_err(serde::de::Error::custom)
            }
        }
    };
}

hex_u64!(ModelGeneration, "model generation");
hex_u64!(MessageSequence, "message sequence");
hex_u64!(CameraSequence, "camera sequence");
hex_u64!(ObjectStateSequence, "object state sequence");
hex_u64!(GeometrySequence, "geometry sequence");
hex_u64!(MaterialSequence, "material sequence");
hex_u64!(LightSequence, "light sequence");
hex_u64!(EnvironmentSequence, "environment sequence");
hex_u64!(ViewportSequence, "viewport sequence");

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveCameraKind {
    Top,
    Observer,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CameraSunState {
    pub direction: [f32; 3],
    pub color_linear: [f32; 3],
    pub daylight: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CameraStateUpdate {
    pub camera_sequence: CameraSequence,
    pub camera_kind: LiveCameraKind,
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub horizontal_field_of_view_degrees: f32,
    #[serde(default, skip_serializing_if = "crate::projection_offset_is_zero")]
    pub projection_offset: [f32; 2],
    pub time_epoch_millis: i64,
    pub sun: Option<CameraSunState>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CameraFeedback {
    pub feedback_sequence: CameraSequence,
    pub source_camera_sequence: CameraSequence,
    pub camera_kind: LiveCameraKind,
    pub position_cm: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub horizontal_field_of_view_degrees: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CameraFeedbackMode {
    EmbeddedHostAuthoritative,
    StandaloneDiagnostic,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ViewportQuality {
    Interactive,
    Settled,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ViewportStateUpdate {
    pub viewport_sequence: ViewportSequence,
    pub quality: ViewportQuality,
    pub visible: bool,
    pub render_suspended: bool,
    pub physical_size: [u32; 2],
    pub internal_size: [u32; 2],
    pub convergence_gate: ModelGeneration,
    #[serde(default)]
    pub cut_walls: Vec<String>,
    #[serde(default)]
    pub hidden_objects: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneObjectTransform {
    pub translation_cm: [f32; 3],
    pub rotation_xyzw: [f32; 4],
    pub scale: [f32; 3],
}

impl SceneObjectTransform {
    pub const IDENTITY: Self = Self {
        translation_cm: [0.0; 3],
        rotation_xyzw: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0; 3],
    };
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VisualAsset {
    pub visual_asset_id: Sha256Digest,
    pub geometry_revision: Sha256Digest,
    pub geometry_file: String,
    pub sections: Vec<VisualAssetSection>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VisualAssetSection {
    pub name: String,
    pub vertex_count: u32,
    pub index_count: u32,
    pub vertex_byte_offset: u64,
    pub index_byte_offset: u64,
    pub family: MaterialShaderFamily,
}

impl VisualAsset {
    pub fn from_geometry(
        geometry_file: String,
        sections: Vec<UnrealMeshSection>,
        geometry: &[u8],
    ) -> Result<Self, LiveIpcError> {
        let geometry_revision = Sha256Digest::of(geometry);
        let sections = sections
            .into_iter()
            .map(|section| VisualAssetSection {
                name: section.name,
                vertex_count: section.vertex_count,
                index_count: section.index_count,
                vertex_byte_offset: section.vertex_byte_offset,
                index_byte_offset: section.index_byte_offset,
                family: MaterialShaderFamily {
                    optical_surface: section.material.optical_surface.map(|optical| optical.mode),
                    alpha_mode: section.material.alpha_mode,
                    thin_translucent: section.material.thin_translucent,
                    two_sided: section.material.two_sided,
                    casts_shadow: section.material.casts_shadow,
                },
            })
            .collect::<Vec<_>>();
        let visual_asset_id = visual_asset_digest(geometry_revision, &geometry_file, &sections)?;
        Ok(Self {
            visual_asset_id,
            geometry_revision,
            geometry_file,
            sections,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneObject {
    pub scene_object_id: String,
    pub visual_asset_id: Sha256Digest,
    pub transform: SceneObjectTransform,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MaterialShaderFamily {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optical_surface: Option<sh3d_scene::OpticalSurfaceMode>,
    pub alpha_mode: UnrealAlphaMode,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub thin_translucent: bool,
    pub two_sided: bool,
    pub casts_shadow: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_of_refraction: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive_color_linear: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub technical_texture_asset_ids: BTreeMap<String, Sha256Digest>,
    #[serde(default)]
    pub metallic_roughness_packed: bool,
    pub base_color_linear: [f32; 4],
    pub roughness: f32,
    pub specular: f32,
    pub metallic: f32,
    pub opacity: f32,
    pub texture_asset_id: Option<Sha256Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TextureVisualAsset {
    pub texture_asset_id: Sha256Digest,
    pub texture_file: String,
    pub texture_revision: Sha256Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialBinding {
    pub material_binding_id: Sha256Digest,
    pub scene_object_id: String,
    pub section_index: u32,
    pub family: MaterialShaderFamily,
    pub state: MaterialState,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialStateUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_format_version: Option<u32>,
    pub material_sequence: MaterialSequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub changed_material_bindings: Vec<MaterialBinding>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LightStateUpdate {
    pub light_sequence: LightSequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub upserted_lights: Vec<crate::UnrealLight>,
    pub deleted_light_ids: Vec<String>,
    pub retained_light_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentResource {
    Ground,
    Sky,
    AmbientLighting,
    Walls,
    DrawingMode,
}

impl EnvironmentResource {
    const ALL: [Self; 5] = [
        Self::Ground,
        Self::Sky,
        Self::AmbientLighting,
        Self::Walls,
        Self::DrawingMode,
    ];
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentStateUpdate {
    pub environment_sequence: EnvironmentSequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub environment: crate::UnrealEnvironment,
    pub changed_resources: Vec<EnvironmentResource>,
    pub retained_resources: Vec<EnvironmentResource>,
}

pub fn project_material_bindings(
    scene_object_id: &str,
    sections: &[UnrealMeshSection],
    texture_assets: &[TextureVisualAsset],
) -> Result<Vec<MaterialBinding>, LiveIpcError> {
    let mut bindings = Vec::new();
    let textures = texture_assets
        .iter()
        .map(|asset| (asset.texture_file.as_str(), asset.texture_asset_id))
        .collect::<BTreeMap<_, _>>();
    for (section_index, section) in sections.iter().enumerate() {
        let material = &section.material;
        let technical_texture_asset_ids = [
            ("normal", material.normal_texture_file.as_ref()),
            ("roughness", material.roughness_texture_file.as_ref()),
            ("metallic", material.metallic_texture_file.as_ref()),
            ("ao", material.occlusion_texture_file.as_ref()),
            ("height", material.height_texture_file.as_ref()),
            ("emissive", material.emissive_texture_file.as_ref()),
        ]
        .into_iter()
        .filter_map(|(map, file)| file.map(|file| (map, file)))
        .map(|(map, file)| {
            textures
                .get(file.as_str())
                .copied()
                .map(|id| (map.to_owned(), id))
                .ok_or_else(|| {
                    LiveIpcError::Invalid(
                        "material references an unknown technical Texture Visual Asset".into(),
                    )
                })
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
        bindings.push(MaterialBinding {
            material_binding_id: material_binding_digest(scene_object_id, section_index as u32),
            scene_object_id: scene_object_id.to_owned(),
            section_index: section_index as u32,
            family: MaterialShaderFamily {
                optical_surface: material.optical_surface.map(|optical| optical.mode),
                alpha_mode: material.alpha_mode,
                thin_translucent: material.thin_translucent,
                two_sided: material.two_sided,
                casts_shadow: material.casts_shadow,
            },
            state: MaterialState {
                index_of_refraction: material
                    .optical_surface
                    .map(|optical| optical.index_of_refraction),
                emissive_color_linear: material.emissive_color_linear,
                metallic_roughness_packed: material.metallic_roughness_packed,
                technical_texture_asset_ids,
                base_color_linear: material.base_color_linear,
                roughness: material.roughness,
                specular: material.specular,
                metallic: material.metallic,
                opacity: material.opacity,
                texture_asset_id: material
                    .texture_file
                    .as_deref()
                    .map(|name| {
                        textures.get(name).copied().ok_or_else(|| {
                            LiveIpcError::Invalid(
                                "material references an unknown Texture Visual Asset".to_owned(),
                            )
                        })
                    })
                    .transpose()?,
            },
        });
    }
    Ok(bindings)
}

pub fn project_texture_assets(payloads: &[ImmutablePayload]) -> Vec<TextureVisualAsset> {
    let mut assets = payloads
        .iter()
        .filter(|payload| payload.kind == PayloadKind::TexturePng)
        .map(|payload| {
            let revision = Sha256Digest::of(&payload.bytes);
            TextureVisualAsset {
                texture_asset_id: revision,
                texture_file: payload.logical_name.clone(),
                texture_revision: revision,
            }
        })
        .collect::<Vec<_>>();
    assets.sort_by_key(|asset| asset.texture_asset_id);
    assets.dedup_by_key(|asset| asset.texture_asset_id);
    assets
}

fn material_binding_digest(scene_object_id: &str, section_index: u32) -> Sha256Digest {
    let mut hash = Sha256::new();
    hash.update(b"SH3D-MATERIAL-BINDING-1\0");
    hash.update((scene_object_id.len() as u64).to_le_bytes());
    hash.update(scene_object_id.as_bytes());
    hash.update(section_index.to_le_bytes());
    Sha256Digest(hash.finalize().into())
}

fn default_material_bindings(
    visual_assets: &[VisualAsset],
    scene_objects: &[SceneObject],
) -> Vec<MaterialBinding> {
    let assets = visual_assets
        .iter()
        .map(|asset| (asset.visual_asset_id, asset))
        .collect::<BTreeMap<_, _>>();
    scene_objects
        .iter()
        .flat_map(|object| {
            assets
                .get(&object.visual_asset_id)
                .into_iter()
                .flat_map(move |asset| {
                    asset
                        .sections
                        .iter()
                        .enumerate()
                        .map(move |(index, section)| MaterialBinding {
                            material_binding_id: material_binding_digest(
                                &object.scene_object_id,
                                index as u32,
                            ),
                            scene_object_id: object.scene_object_id.clone(),
                            section_index: index as u32,
                            family: section.family,
                            state: MaterialState {
                                index_of_refraction: None,
                                emissive_color_linear: None,
                                technical_texture_asset_ids: BTreeMap::new(),
                                metallic_roughness_packed: false,
                                base_color_linear: [1.0; 4],
                                roughness: 0.5,
                                specular: 0.5,
                                metallic: 0.0,
                                opacity: 1.0,
                                texture_asset_id: None,
                            },
                        })
                })
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneObjectGroup {
    pub scene_object_id: String,
    pub parent_scene_object_id: Option<String>,
    pub child_scene_object_ids: Vec<String>,
    pub visible: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneInteractionState {
    pub hovered_scene_object_id: Option<String>,
    pub selected_scene_object_ids: Vec<String>,
    pub highlighted_scene_object_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneObjectStateUpdate {
    pub state_sequence: ObjectStateSequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub scene_object: SceneObject,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneObjectStateBatch {
    pub state_sequence: ObjectStateSequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub changed_scene_objects: Vec<SceneObject>,
    pub changed_scene_object_groups: Vec<SceneObjectGroup>,
    /// Absolute hierarchy replacement for grouping/ungrouping, including an
    /// empty list to remove the last group. Renderable leaves stay unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_scene_object_groups: Option<Vec<SceneObjectGroup>>,
    pub interaction: SceneInteractionState,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GeometryUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_format_version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_scene_object_groups: Option<Vec<SceneObjectGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction: Option<SceneInteractionState>,
    pub geometry_sequence: GeometrySequence,
    pub publication: PublicationIdentity,
    pub base_publication: PublicationIdentity,
    pub visual_assets: Vec<VisualAsset>,
    pub texture_assets: Vec<TextureVisualAsset>,
    pub upserted_scene_objects: Vec<SceneObject>,
    pub deleted_scene_object_ids: Vec<String>,
    pub changed_material_bindings: Vec<MaterialBinding>,
    pub payloads: Vec<MappedPayloadRef>,
    pub recovery: FileSnapshotRef,
}

/// Incremental furniture additions, deletions, and complete replacement state
/// for objects affected by structural material or geometry changes.
#[derive(Clone, Debug, PartialEq)]
pub struct FurnitureGeometryProjection {
    pub replacement_scene_object_groups: Option<Vec<SceneObjectGroup>>,
    pub interaction: Option<SceneInteractionState>,
    pub visual_assets: Vec<VisualAsset>,
    pub texture_assets: Vec<TextureVisualAsset>,
    pub scene_objects: Vec<SceneObject>,
    pub deleted_scene_object_ids: Vec<String>,
    pub material_bindings: Vec<MaterialBinding>,
    pub payloads: Vec<ImmutablePayload>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Envelope<M> {
    pub envelope_version: u16,
    pub protocol_version: u16,
    pub session_id: SessionId,
    pub model_generation: ModelGeneration,
    pub message_sequence: MessageSequence,
    pub reply_to: Option<MessageSequence>,
    pub message: M,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
// The inline offer is intentional: boxing it would leak a Rust allocation
// detail into the public protocol model while leaving the JSON wire unchanged.
#[allow(clippy::large_enum_variant)]
pub enum HostMessage {
    Hello {
        supported_versions: Vec<u16>,
        latest: Option<PublicationIdentity>,
    },
    ProtocolSelected {
        selected_version: u16,
    },
    CameraFeedbackMode {
        mode: CameraFeedbackMode,
    },
    CameraStateUpdate(CameraStateUpdate),
    ViewportStateUpdate(ViewportStateUpdate),
    SceneObjectStateUpdate(SceneObjectStateUpdate),
    SceneObjectStateBatch(SceneObjectStateBatch),
    GeometryUpdate(GeometryUpdate),
    MaterialStateUpdate(MaterialStateUpdate),
    LightStateUpdate(LightStateUpdate),
    EnvironmentStateUpdate(EnvironmentStateUpdate),
    CompleteScene(CompleteSceneOffer),
    SnapshotAvailable(FileSnapshotRef),
    Incompatible {
        host_versions: Vec<u16>,
        viewer_versions: Vec<u16>,
    },
    ProtocolError {
        code: ProtocolErrorCode,
        detail: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum ViewerMessage {
    Hello {
        supported_versions: Vec<u16>,
        selected_version: Option<u16>,
        applied: Option<PublicationIdentity>,
    },
    SceneUsable {
        publication: PublicationIdentity,
        section_count: u32,
        triangle_count: u64,
    },
    RecoveryRequested {
        reason: RecoveryReason,
        applied: Option<PublicationIdentity>,
    },
    CameraFeedback(CameraFeedback),
    ProtocolError {
        code: ProtocolErrorCode,
        detail: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolErrorCode {
    MalformedFrame,
    WrongSession,
    WrongVersion,
    StaleMessage,
    InvalidPayload,
    InvalidScene,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryReason {
    LiveChannelUnavailable,
    MissingGeneration,
    InvalidPayload,
    ViewerRestarted,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[repr(u16)]
pub enum PayloadKind {
    GeometryBin = 1,
    TexturePng = 2,
}

impl TryFrom<u16> for PayloadKind {
    type Error = LiveIpcError;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::GeometryBin),
            2 => Ok(Self::TexturePng),
            _ => Err(LiveIpcError::Invalid(format!(
                "unknown mapped payload kind {value}"
            ))),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PublicationIdentity {
    pub model_generation: ModelGeneration,
    pub publication_sha256: Sha256Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MappedPayloadRef {
    pub logical_name: String,
    pub kind: PayloadKind,
    pub payload_format_version: u16,
    pub mapping_name: String,
    pub mapping_id: MappingId,
    pub mapped_length: u64,
    pub payload_offset: u64,
    pub payload_length: u64,
    pub payload_sha256: Sha256Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileSnapshotRef {
    pub snapshot_format_version: u16,
    pub publication: PublicationIdentity,
    pub manifest_name: String,
    pub manifest_length: u64,
    pub manifest_sha256: Sha256Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CompleteSceneOffer {
    pub publication: PublicationIdentity,
    pub scene_format_version: u32,
    pub scene: UnrealSceneSnapshot,
    pub visual_assets: Vec<VisualAsset>,
    pub scene_objects: Vec<SceneObject>,
    pub scene_object_groups: Vec<SceneObjectGroup>,
    pub interaction: SceneInteractionState,
    pub texture_assets: Vec<TextureVisualAsset>,
    pub material_bindings: Vec<MaterialBinding>,
    pub payloads: Vec<MappedPayloadRef>,
    pub recovery: FileSnapshotRef,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImmutablePayload {
    pub logical_name: String,
    pub kind: PayloadKind,
    pub format_version: u16,
    pub bytes: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompleteScenePublication {
    pub publication: PublicationIdentity,
    pub scene: UnrealSceneSnapshot,
    pub visual_assets: Vec<VisualAsset>,
    pub scene_objects: Vec<SceneObject>,
    pub scene_object_groups: Vec<SceneObjectGroup>,
    pub interaction: SceneInteractionState,
    pub texture_assets: Vec<TextureVisualAsset>,
    pub material_bindings: Vec<MaterialBinding>,
    pub payloads: Vec<ImmutablePayload>,
}

impl CompleteScenePublication {
    pub fn new(
        model_generation: ModelGeneration,
        scene: UnrealSceneSnapshot,
        payloads: Vec<ImmutablePayload>,
    ) -> Result<Self, LiveIpcError> {
        Self::new_with_local_scene(model_generation, scene, Vec::new(), Vec::new(), payloads)
    }

    pub fn new_with_local_scene(
        model_generation: ModelGeneration,
        scene: UnrealSceneSnapshot,
        visual_assets: Vec<VisualAsset>,
        scene_objects: Vec<SceneObject>,
        payloads: Vec<ImmutablePayload>,
    ) -> Result<Self, LiveIpcError> {
        Self::new_with_furniture_scene(
            model_generation,
            scene,
            visual_assets,
            scene_objects,
            Vec::new(),
            SceneInteractionState::default(),
            payloads,
        )
    }

    pub fn new_with_furniture_scene(
        model_generation: ModelGeneration,
        scene: UnrealSceneSnapshot,
        visual_assets: Vec<VisualAsset>,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
        payloads: Vec<ImmutablePayload>,
    ) -> Result<Self, LiveIpcError> {
        let texture_assets = project_texture_assets(&payloads);
        let material_bindings = default_material_bindings(&visual_assets, &scene_objects);
        Self::new_with_materials(
            model_generation,
            scene,
            visual_assets,
            scene_objects,
            scene_object_groups,
            interaction,
            texture_assets,
            material_bindings,
            payloads,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_materials(
        model_generation: ModelGeneration,
        mut scene: UnrealSceneSnapshot,
        visual_assets: Vec<VisualAsset>,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
        texture_assets: Vec<TextureVisualAsset>,
        material_bindings: Vec<MaterialBinding>,
        payloads: Vec<ImmutablePayload>,
    ) -> Result<Self, LiveIpcError> {
        if matches!(
            scene.protocol_version,
            PROTOCOL_VERSION | crate::OPTICAL_SCENE_FORMAT_VERSION
        ) {
            scene.protocol_version = required_scene_format(&scene, &material_bindings);
        }
        let publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &scene,
                &visual_assets,
                &scene_objects,
                &scene_object_groups,
                &interaction,
                &texture_assets,
                &material_bindings,
                &payloads,
            )?,
        };
        Ok(Self {
            publication,
            scene,
            visual_assets,
            scene_objects,
            scene_object_groups,
            interaction,
            texture_assets,
            material_bindings,
            payloads,
        })
    }
}

fn required_scene_format(scene: &UnrealSceneSnapshot, bindings: &[MaterialBinding]) -> u32 {
    if bindings
        .iter()
        .any(|binding| binding.family.optical_surface.is_some())
        || scene
            .groups
            .iter()
            .flat_map(|group| &group.sections)
            .any(|section| section.material.optical_surface.is_some())
    {
        crate::OPTICAL_SCENE_FORMAT_VERSION
    } else {
        PROTOCOL_VERSION
    }
}

fn update_scene_format(version: u32) -> Option<u32> {
    (version == crate::OPTICAL_SCENE_FORMAT_VERSION).then_some(version)
}

fn valid_optics(version: u32, family: MaterialShaderFamily, state: &MaterialState) -> bool {
    match (family.optical_surface, state.index_of_refraction) {
        (None, None) => true,
        (Some(mode), Some(index_of_refraction)) => {
            version == crate::OPTICAL_SCENE_FORMAT_VERSION
                && sh3d_scene::OpticalSurface {
                    mode,
                    index_of_refraction,
                }
                .is_valid()
                && family.alpha_mode == UnrealAlphaMode::Translucent
                && state.opacity > 0.0
                && state.opacity < 0.999
                && family.thin_translucent == (mode == sh3d_scene::OpticalSurfaceMode::Thin)
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn publication_digest(
    scene: &UnrealSceneSnapshot,
    visual_assets: &[VisualAsset],
    scene_objects: &[SceneObject],
    scene_object_groups: &[SceneObjectGroup],
    interaction: &SceneInteractionState,
    texture_assets: &[TextureVisualAsset],
    material_bindings: &[MaterialBinding],
    payloads: &[ImmutablePayload],
) -> Result<Sha256Digest, LiveIpcError> {
    let scene_json = serde_json::to_vec(scene)?;
    let assets_json = serde_json::to_vec(visual_assets)?;
    let objects_json = serde_json::to_vec(scene_objects)?;
    let groups_json = serde_json::to_vec(scene_object_groups)?;
    let interaction_json = serde_json::to_vec(interaction)?;
    let texture_assets_json = serde_json::to_vec(texture_assets)?;
    let material_bindings_json = serde_json::to_vec(material_bindings)?;
    let mut ordered = payloads.iter().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.logical_name.cmp(&right.logical_name));
    let mut hash = Sha256::new();
    hash.update(b"SH3D-LIVE-COMPLETE-1\0");
    hash.update((scene_json.len() as u64).to_le_bytes());
    hash.update(scene_json);
    hash.update((assets_json.len() as u64).to_le_bytes());
    hash.update(assets_json);
    hash.update((objects_json.len() as u64).to_le_bytes());
    hash.update(objects_json);
    hash.update((groups_json.len() as u64).to_le_bytes());
    hash.update(groups_json);
    hash.update((interaction_json.len() as u64).to_le_bytes());
    hash.update(interaction_json);
    hash.update((texture_assets_json.len() as u64).to_le_bytes());
    hash.update(texture_assets_json);
    hash.update((material_bindings_json.len() as u64).to_le_bytes());
    hash.update(material_bindings_json);
    for payload in ordered {
        hash.update((payload.logical_name.len() as u64).to_le_bytes());
        hash.update(payload.logical_name.as_bytes());
        hash.update((payload.kind as u16).to_le_bytes());
        hash.update(payload.format_version.to_le_bytes());
        hash.update((payload.bytes.len() as u64).to_le_bytes());
        hash.update(Sha256Digest::of(&payload.bytes).as_bytes());
    }
    Ok(Sha256Digest(hash.finalize().into()))
}

fn canonical_publication_identity(
    model_generation: ModelGeneration,
    publication: &CompleteScenePublication,
) -> Result<PublicationIdentity, LiveIpcError> {
    Ok(PublicationIdentity {
        model_generation,
        publication_sha256: publication_digest(
            &publication.scene,
            &publication.visual_assets,
            &publication.scene_objects,
            &publication.scene_object_groups,
            &publication.interaction,
            &publication.texture_assets,
            &publication.material_bindings,
            &publication.payloads,
        )?,
    })
}

fn digest_json<T: Serialize>(value: &T) -> Result<String, LiveIpcError> {
    Ok(Sha256Digest::of(&serde_json::to_vec(value)?).to_string())
}

fn complete_offer_without_mappings(
    canonical: &CompleteScenePublication,
    recovery: FileSnapshotRef,
) -> CompleteSceneOffer {
    CompleteSceneOffer {
        publication: canonical.publication.clone(),
        scene_format_version: canonical.scene.protocol_version,
        scene: canonical.scene.clone(),
        visual_assets: canonical.visual_assets.clone(),
        scene_objects: canonical.scene_objects.clone(),
        scene_object_groups: canonical.scene_object_groups.clone(),
        interaction: canonical.interaction.clone(),
        texture_assets: canonical.texture_assets.clone(),
        material_bindings: canonical.material_bindings.clone(),
        payloads: Vec::new(),
        recovery,
    }
}

fn visual_asset_digest(
    geometry_revision: Sha256Digest,
    geometry_file: &str,
    sections: &[VisualAssetSection],
) -> Result<Sha256Digest, LiveIpcError> {
    let family_layout = sections
        .iter()
        .map(|section| {
            (
                section.name.as_str(),
                section.vertex_count,
                section.index_count,
                section.vertex_byte_offset,
                section.index_byte_offset,
                section.family,
            )
        })
        .collect::<Vec<_>>();
    let descriptor = serde_json::to_vec(&(geometry_revision, geometry_file, family_layout))?;
    let mut hash = Sha256::new();
    hash.update(b"SH3D-VISUAL-ASSET-2\0");
    hash.update(descriptor);
    Ok(Sha256Digest(hash.finalize().into()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedPayloadHeader {
    pub header_version: u16,
    pub kind: PayloadKind,
    pub payload_format_version: u32,
    pub model_generation: ModelGeneration,
    pub mapping_id: MappingId,
    pub publication_sha256: Sha256Digest,
    pub payload_sha256: Sha256Digest,
    pub payload_length: u64,
}

impl MappedPayloadHeader {
    #[must_use]
    pub fn encode(&self) -> [u8; MMAP_HEADER_SIZE] {
        let mut encoded = [0_u8; MMAP_HEADER_SIZE];
        encoded[0..8].copy_from_slice(MMAP_MAGIC);
        encoded[8..10].copy_from_slice(&self.header_version.to_le_bytes());
        encoded[10..12].copy_from_slice(&(self.kind as u16).to_le_bytes());
        encoded[12..16].copy_from_slice(&self.payload_format_version.to_le_bytes());
        encoded[16..24].copy_from_slice(&self.model_generation.0.to_le_bytes());
        encoded[24..40].copy_from_slice(self.mapping_id.as_bytes());
        encoded[40..72].copy_from_slice(self.publication_sha256.as_bytes());
        encoded[72..104].copy_from_slice(self.payload_sha256.as_bytes());
        encoded[104..112].copy_from_slice(&self.payload_length.to_le_bytes());
        encoded
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LiveIpcError> {
        if bytes.len() < MMAP_HEADER_SIZE {
            return Err(LiveIpcError::Invalid(
                "truncated mapped payload header".to_owned(),
            ));
        }
        if &bytes[0..8] != MMAP_MAGIC {
            return Err(LiveIpcError::Invalid(
                "mapped payload magic mismatch".to_owned(),
            ));
        }
        if bytes[112..128].iter().any(|byte| *byte != 0) {
            return Err(LiveIpcError::Invalid(
                "mapped payload reserved bytes are nonzero".to_owned(),
            ));
        }
        let header_version = u16::from_le_bytes(bytes[8..10].try_into().unwrap());
        if header_version != MMAP_HEADER_VERSION {
            return Err(LiveIpcError::Invalid(format!(
                "unsupported mapped payload header version {header_version}"
            )));
        }
        Ok(Self {
            header_version,
            kind: PayloadKind::try_from(u16::from_le_bytes(bytes[10..12].try_into().unwrap()))?,
            payload_format_version: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
            model_generation: ModelGeneration(u64::from_le_bytes(
                bytes[16..24].try_into().unwrap(),
            )),
            mapping_id: MappingId::from_bytes(bytes[24..40].try_into().unwrap()),
            publication_sha256: Sha256Digest::from_bytes(bytes[40..72].try_into().unwrap()),
            payload_sha256: Sha256Digest::from_bytes(bytes[72..104].try_into().unwrap()),
            payload_length: u64::from_le_bytes(bytes[104..112].try_into().unwrap()),
        })
    }
}

pub fn validate_mapped_payload<'a>(
    reference: &MappedPayloadRef,
    publication: &PublicationIdentity,
    mapped: &'a [u8],
) -> Result<&'a [u8], LiveIpcError> {
    let expected_mapped_length = (MMAP_HEADER_SIZE as u64)
        .checked_add(reference.payload_length)
        .ok_or_else(|| LiveIpcError::Invalid("mapped payload length overflow".to_owned()))?;
    if reference.payload_offset != MMAP_HEADER_SIZE as u64
        || reference.mapped_length != expected_mapped_length
        || mapped.len() as u64 != reference.mapped_length
    {
        return Err(LiveIpcError::Invalid(
            "mapped payload length mismatch".to_owned(),
        ));
    }
    let header = MappedPayloadHeader::decode(mapped)?;
    if header.mapping_id != reference.mapping_id
        || header.kind != reference.kind
        || header.payload_format_version != u32::from(reference.payload_format_version)
        || header.model_generation != publication.model_generation
        || header.publication_sha256 != publication.publication_sha256
        || header.payload_sha256 != reference.payload_sha256
        || header.payload_length != reference.payload_length
    {
        return Err(LiveIpcError::Invalid(
            "mapped payload identity mismatch".to_owned(),
        ));
    }
    let payload = &mapped[MMAP_HEADER_SIZE..];
    if Sha256Digest::of(payload) != reference.payload_sha256 {
        return Err(LiveIpcError::Invalid(
            "mapped payload SHA-256 mismatch".to_owned(),
        ));
    }
    Ok(payload)
}

pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, LiveIpcError> {
    let json = serde_json::to_vec(value)?;
    if json.len() > MAX_CONTROL_FRAME_BYTES {
        return Err(LiveIpcError::FrameTooLarge {
            actual: json.len(),
            limit: MAX_CONTROL_FRAME_BYTES,
        });
    }
    let mut frame = Vec::with_capacity(4 + json.len());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&json);
    Ok(frame)
}

pub fn decode_frame<T: DeserializeOwned>(frame: &[u8]) -> Result<T, LiveIpcError> {
    if frame.len() < 4 {
        return Err(LiveIpcError::Invalid(
            "truncated control frame header".to_owned(),
        ));
    }
    let length = u32::from_le_bytes(frame[0..4].try_into().unwrap()) as usize;
    if length > MAX_CONTROL_FRAME_BYTES {
        return Err(LiveIpcError::FrameTooLarge {
            actual: length,
            limit: MAX_CONTROL_FRAME_BYTES,
        });
    }
    if frame.len() != length + 4 {
        return Err(LiveIpcError::Invalid(
            "control frame length mismatch".to_owned(),
        ));
    }
    Ok(serde_json::from_slice(&frame[4..])?)
}

#[derive(Default)]
struct FrameAccumulator {
    bytes: Vec<u8>,
}

impl FrameAccumulator {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, LiveIpcError> {
        self.bytes.extend_from_slice(bytes);
        let mut frames = Vec::new();
        loop {
            if self.bytes.len() < 4 {
                break;
            }
            let length = u32::from_le_bytes(self.bytes[0..4].try_into().unwrap()) as usize;
            if length > MAX_CONTROL_FRAME_BYTES {
                return Err(LiveIpcError::FrameTooLarge {
                    actual: length,
                    limit: MAX_CONTROL_FRAME_BYTES,
                });
            }
            let total = length + 4;
            if self.bytes.len() < total {
                break;
            }
            frames.push(self.bytes.drain(..total).collect());
        }
        Ok(frames)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveIpcAdapterEvent {
    Connected,
    Frame(Vec<u8>),
    Disconnected,
}

pub trait LiveIpcAdapter: Send {
    fn try_next_event(&mut self) -> Result<Option<LiveIpcAdapterEvent>, LiveIpcError>;
    fn send_frame(&mut self, frame: Vec<u8>) -> Result<(), LiveIpcError>;
    fn publish_mapping(
        &mut self,
        mapping_id: MappingId,
        bytes: &[u8],
    ) -> Result<String, LiveIpcError>;
    fn release_mapping(&mut self, mapping_id: MappingId);
    fn disconnect(&mut self);
}

#[derive(Clone, Debug)]
pub struct LiveIpcLimits {
    pub max_payload_count: usize,
    pub max_payload_bytes: u64,
}

impl Default for LiveIpcLimits {
    fn default() -> Self {
        Self {
            max_payload_count: 16_384,
            max_payload_bytes: 8 * 1024 * 1024 * 1024,
        }
    }
}

pub struct LiveSceneConfig {
    pub session_id: SessionId,
    pub snapshot_root: PathBuf,
    pub supported_versions: Vec<u16>,
    pub limits: LiveIpcLimits,
    pub camera_feedback_mode: CameraFeedbackMode,
    adapter: Box<dyn LiveIpcAdapter>,
}

impl LiveSceneConfig {
    #[must_use]
    pub fn new(
        session_id: SessionId,
        snapshot_root: PathBuf,
        adapter: Box<dyn LiveIpcAdapter>,
    ) -> Self {
        Self {
            session_id,
            snapshot_root,
            supported_versions: vec![LIVE_PROTOCOL_VERSION],
            limits: LiveIpcLimits::default(),
            camera_feedback_mode: CameraFeedbackMode::EmbeddedHostAuthoritative,
            adapter,
        }
    }

    #[must_use]
    pub fn pipe_name(&self) -> String {
        format!(r"\\.\pipe\SweetHome3D.LiveViewport.{}", self.session_id)
    }

    #[cfg(windows)]
    pub fn windows(session_id: SessionId, snapshot_root: PathBuf) -> Result<Self, LiveIpcError> {
        let adapter = WindowsLiveIpcAdapter::new(session_id)?;
        Ok(Self::new(session_id, snapshot_root, Box::new(adapter)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiveSceneEvent {
    Negotiated(u16),
    GenerationUsable(PublicationIdentity),
    RecoveryRequested(RecoveryReason),
    CameraFeedback(CameraFeedback),
    Incompatible {
        host_versions: Vec<u16>,
        viewer_versions: Vec<u16>,
    },
    Disconnected,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
struct PendingCameraState {
    model_generation: ModelGeneration,
    update: CameraStateUpdate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingViewportState {
    model_generation: ModelGeneration,
    update: ViewportStateUpdate,
}

pub struct LiveSceneBridge {
    session_id: SessionId,
    snapshot_root: PathBuf,
    supported_versions: Vec<u16>,
    limits: LiveIpcLimits,
    camera_feedback_mode: CameraFeedbackMode,
    adapter: Box<dyn LiveIpcAdapter>,
    connected: bool,
    selected_version: Option<u16>,
    next_host_sequence: u64,
    last_viewer_sequence: u64,
    latest: Option<CompleteSceneOffer>,
    latest_publication: Option<CompleteScenePublication>,
    latest_mapping_ids: Vec<MappingId>,
    usable: Option<PublicationIdentity>,
    recovery_reported_for: Option<PublicationIdentity>,
    deferred_reconnect_replay_at: Option<Instant>,
    latest_camera: Option<PendingCameraState>,
    pending_camera: Option<PendingCameraState>,
    latest_viewport: Option<PendingViewportState>,
    pending_viewport: Option<PendingViewportState>,
    last_feedback_sequence: CameraSequence,
    last_object_state_sequence: ObjectStateSequence,
    last_material_sequence: MaterialSequence,
    last_light_sequence: LightSequence,
    last_environment_sequence: EnvironmentSequence,
    last_geometry_sequence: GeometrySequence,
    pending_events: VecDeque<LiveSceneEvent>,
}

impl LiveSceneBridge {
    pub fn open(config: LiveSceneConfig) -> Result<Self, LiveIpcError> {
        fs::create_dir_all(&config.snapshot_root)?;
        if config.supported_versions.is_empty() {
            return Err(LiveIpcError::Invalid(
                "host has no supported live protocol version".to_owned(),
            ));
        }
        Ok(Self {
            session_id: config.session_id,
            snapshot_root: config.snapshot_root,
            supported_versions: config.supported_versions,
            limits: config.limits,
            camera_feedback_mode: config.camera_feedback_mode,
            adapter: config.adapter,
            connected: false,
            selected_version: None,
            next_host_sequence: 0,
            last_viewer_sequence: 0,
            latest: None,
            latest_publication: None,
            latest_mapping_ids: Vec::new(),
            usable: None,
            recovery_reported_for: None,
            deferred_reconnect_replay_at: None,
            latest_camera: None,
            pending_camera: None,
            latest_viewport: None,
            pending_viewport: None,
            last_feedback_sequence: CameraSequence::ZERO,
            last_object_state_sequence: ObjectStateSequence::ZERO,
            last_material_sequence: MaterialSequence::ZERO,
            last_light_sequence: LightSequence::ZERO,
            last_environment_sequence: EnvironmentSequence::ZERO,
            last_geometry_sequence: GeometrySequence::ZERO,
            pending_events: VecDeque::new(),
        })
    }

    pub fn submit_complete(
        &mut self,
        publication: CompleteScenePublication,
    ) -> Result<(), LiveIpcError> {
        validate_complete_publication(&publication, &self.limits)?;
        if let Some(latest) = &self.latest {
            if publication.publication == latest.publication {
                return Ok(());
            }
            if publication.publication.model_generation <= latest.publication.model_generation {
                return Err(LiveIpcError::Invalid(
                    "complete publication does not advance Model Generation".to_owned(),
                ));
            }
        }

        let recovery = write_immutable_snapshot(&self.snapshot_root, &publication)?;
        let mut mapping_ids = Vec::with_capacity(publication.payloads.len());
        let mut mapped_payloads = Vec::with_capacity(publication.payloads.len());
        for payload in &publication.payloads {
            let mapping_id = MappingId::random();
            let payload_sha256 = Sha256Digest::of(&payload.bytes);
            let header = MappedPayloadHeader {
                header_version: MMAP_HEADER_VERSION,
                kind: payload.kind,
                payload_format_version: u32::from(payload.format_version),
                model_generation: publication.publication.model_generation,
                mapping_id,
                publication_sha256: publication.publication.publication_sha256,
                payload_sha256,
                payload_length: payload.bytes.len() as u64,
            };
            let mut mapped = Vec::with_capacity(MMAP_HEADER_SIZE + payload.bytes.len());
            mapped.extend_from_slice(&header.encode());
            mapped.extend_from_slice(&payload.bytes);
            let mapping_name = match self.adapter.publish_mapping(mapping_id, &mapped) {
                Ok(name) => name,
                Err(error) => {
                    for id in mapping_ids {
                        self.adapter.release_mapping(id);
                    }
                    return Err(error);
                }
            };
            mapping_ids.push(mapping_id);
            mapped_payloads.push(MappedPayloadRef {
                logical_name: payload.logical_name.clone(),
                kind: payload.kind,
                payload_format_version: payload.format_version,
                mapping_name,
                mapping_id,
                mapped_length: mapped.len() as u64,
                payload_offset: MMAP_HEADER_SIZE as u64,
                payload_length: payload.bytes.len() as u64,
                payload_sha256,
            });
        }

        for mapping_id in self.latest_mapping_ids.drain(..) {
            self.adapter.release_mapping(mapping_id);
        }
        let offer = CompleteSceneOffer {
            publication: publication.publication.clone(),
            scene_format_version: publication.scene.protocol_version,
            scene: publication.scene.clone(),
            visual_assets: publication.visual_assets.clone(),
            scene_objects: publication.scene_objects.clone(),
            scene_object_groups: publication.scene_object_groups.clone(),
            interaction: publication.interaction.clone(),
            texture_assets: publication.texture_assets.clone(),
            material_bindings: publication.material_bindings.clone(),
            payloads: mapped_payloads,
            recovery,
        };
        self.latest_mapping_ids = mapping_ids;
        self.latest = Some(offer.clone());
        self.latest_publication = Some(publication);
        self.last_object_state_sequence = ObjectStateSequence::ZERO;
        self.last_material_sequence = MaterialSequence::ZERO;
        self.last_light_sequence = LightSequence::ZERO;
        self.last_environment_sequence = EnvironmentSequence::ZERO;
        self.last_geometry_sequence = GeometrySequence::ZERO;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                offer.publication.model_generation,
                None,
                HostMessage::CompleteScene(offer),
            )?;
        }
        Ok(())
    }

    /// Publishes an absolute transform/visibility update for an existing local
    /// Scene Object without creating a geometry mapping.
    ///
    /// The base complete generation must already be usable. The bridge folds
    /// the update into its canonical immutable snapshot before sending it, so
    /// reconnect and missed-generation recovery restore the same object state.
    pub fn submit_scene_object(
        &mut self,
        model_generation: ModelGeneration,
        state_sequence: ObjectStateSequence,
        scene_object: SceneObject,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        validate_scene_object(&scene_object)?;
        if state_sequence == ObjectStateSequence::ZERO {
            return Err(LiveIpcError::Invalid(
                "object state sequence zero is invalid".to_owned(),
            ));
        }
        if state_sequence <= self.last_object_state_sequence {
            let latest = self.latest_publication.as_ref().ok_or_else(|| {
                LiveIpcError::Invalid("object state has no complete publication".to_owned())
            })?;
            let identical = state_sequence == self.last_object_state_sequence
                && model_generation == latest.publication.model_generation
                && latest
                    .scene_objects
                    .iter()
                    .any(|object| object == &scene_object);
            if identical {
                return Ok(latest.publication.clone());
            }
            return Err(LiveIpcError::Invalid(
                "stale object State Update".to_owned(),
            ));
        }

        let base = self
            .latest_publication
            .as_ref()
            .ok_or_else(|| {
                LiveIpcError::Invalid("object state has no complete publication".to_owned())
            })?
            .publication
            .clone();
        if model_generation <= base.model_generation {
            return Err(LiveIpcError::Invalid(
                "object State Update does not advance Model Generation".to_owned(),
            ));
        }
        if self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "object State Update base generation is not usable".to_owned(),
            ));
        }
        let mut canonical = self
            .latest_publication
            .as_ref()
            .expect("latest publication was checked")
            .clone();
        let current = canonical
            .scene_objects
            .iter_mut()
            .find(|object| object.scene_object_id == scene_object.scene_object_id)
            .ok_or_else(|| LiveIpcError::Invalid("unknown local Scene Object".to_owned()))?;
        if current.visual_asset_id != scene_object.visual_asset_id {
            return Err(LiveIpcError::Invalid(
                "transform State Update changes Visual Asset identity".to_owned(),
            ));
        }
        *current = scene_object.clone();
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &canonical.scene,
                &canonical.visual_assets,
                &canonical.scene_objects,
                &canonical.scene_object_groups,
                &canonical.interaction,
                &canonical.texture_assets,
                &canonical.material_bindings,
                &canonical.payloads,
            )?,
        };
        validate_complete_publication(&canonical, &self.limits)?;
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;
        let update = SceneObjectStateUpdate {
            state_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            scene_object,
        };
        self.latest = Some(CompleteSceneOffer {
            publication: canonical.publication.clone(),
            scene_format_version: canonical.scene.protocol_version,
            scene: canonical.scene.clone(),
            visual_assets: canonical.visual_assets.clone(),
            scene_objects: canonical.scene_objects.clone(),
            scene_object_groups: canonical.scene_object_groups.clone(),
            interaction: canonical.interaction.clone(),
            texture_assets: canonical.texture_assets.clone(),
            material_bindings: canonical.material_bindings.clone(),
            payloads: Vec::new(),
            recovery,
        });
        self.latest_publication = Some(canonical);
        self.last_object_state_sequence = state_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                model_generation,
                None,
                HostMessage::SceneObjectStateUpdate(update),
            )?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Publishes an ordered absolute batch of local Scene Object transforms,
    /// visibility, and host-authoritative interaction state. Geometry and
    /// Visual Asset identities must remain unchanged.
    pub fn submit_scene_objects(
        &mut self,
        model_generation: ModelGeneration,
        state_sequence: ObjectStateSequence,
        scene_objects: Vec<SceneObject>,
        scene_object_groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if state_sequence == ObjectStateSequence::ZERO {
            return Err(LiveIpcError::Invalid(
                "object state sequence zero is invalid".to_owned(),
            ));
        }
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("object state has no complete publication".to_owned())
        })?;
        let latest_state_objects = latest
            .scene_objects
            .iter()
            .filter(|object| !object.scene_object_id.starts_with("architecture:"))
            .collect::<Vec<_>>();
        if state_sequence <= self.last_object_state_sequence {
            let identical = state_sequence == self.last_object_state_sequence
                && model_generation == latest.publication.model_generation
                && scene_objects
                    .iter()
                    .eq(latest_state_objects.iter().copied())
                && scene_object_groups == latest.scene_object_groups
                && interaction == latest.interaction;
            if identical {
                return Ok(latest.publication.clone());
            }
            return Err(LiveIpcError::Invalid(
                "stale object State Update".to_owned(),
            ));
        }
        let base = latest.publication.clone();
        if model_generation <= base.model_generation {
            return Err(LiveIpcError::Invalid(
                "object State Update does not advance Model Generation".to_owned(),
            ));
        }
        if self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "object State Update base generation is not usable".to_owned(),
            ));
        }
        if scene_objects.len() != latest_state_objects.len() {
            return Err(LiveIpcError::Invalid(
                "object State Update changes the Scene Object set".to_owned(),
            ));
        }
        let incoming: BTreeMap<_, _> = scene_objects
            .iter()
            .map(|object| (object.scene_object_id.as_str(), object))
            .collect();
        if incoming.len() != scene_objects.len() {
            return Err(LiveIpcError::Invalid(
                "object State Update duplicates Scene Object identities".to_owned(),
            ));
        }
        let mut changed_scene_objects = Vec::new();
        for current in latest_state_objects {
            let next = incoming
                .get(current.scene_object_id.as_str())
                .ok_or_else(|| {
                    LiveIpcError::Invalid(
                        "object State Update changes the Scene Object set".to_owned(),
                    )
                })?;
            validate_scene_object(next)?;
            if current.visual_asset_id != next.visual_asset_id {
                return Err(LiveIpcError::Invalid(
                    "object State Update changes Visual Asset identity".to_owned(),
                ));
            }
            if current != *next {
                changed_scene_objects.push((*next).clone());
            }
        }
        let incoming_groups: BTreeMap<_, _> = scene_object_groups
            .iter()
            .map(|group| (group.scene_object_id.as_str(), group))
            .collect();
        if incoming_groups.len() != scene_object_groups.len() {
            return Err(LiveIpcError::Invalid(
                "object State Update duplicates Scene Object group identities".to_owned(),
            ));
        }
        let hierarchy_changed = scene_object_groups.len() != latest.scene_object_groups.len()
            || latest.scene_object_groups.iter().any(|current| {
                incoming_groups
                    .get(current.scene_object_id.as_str())
                    .is_none_or(|next| {
                        current.parent_scene_object_id != next.parent_scene_object_id
                            || current.child_scene_object_ids != next.child_scene_object_ids
                    })
            });
        let replacement_scene_object_groups =
            hierarchy_changed.then(|| scene_object_groups.clone());
        let changed_scene_object_groups = if hierarchy_changed {
            Vec::new()
        } else {
            latest
                .scene_object_groups
                .iter()
                .filter_map(|current| {
                    let next = incoming_groups[current.scene_object_id.as_str()];
                    (current != next).then(|| next.clone())
                })
                .collect()
        };

        let mut canonical = latest.clone();
        for current in &mut canonical.scene_objects {
            if current.scene_object_id.starts_with("architecture:") {
                continue;
            }
            *current = (*incoming
                .get(current.scene_object_id.as_str())
                .expect("furniture Scene Object set was validated"))
            .clone();
        }
        canonical.scene_object_groups = scene_object_groups;
        canonical.interaction = interaction.clone();
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &canonical.scene,
                &canonical.visual_assets,
                &canonical.scene_objects,
                &canonical.scene_object_groups,
                &canonical.interaction,
                &canonical.texture_assets,
                &canonical.material_bindings,
                &canonical.payloads,
            )?,
        };
        validate_complete_publication(&canonical, &self.limits)?;
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;
        let update = SceneObjectStateBatch {
            state_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            changed_scene_objects,
            changed_scene_object_groups,
            replacement_scene_object_groups,
            interaction,
        };
        self.latest = Some(CompleteSceneOffer {
            publication: canonical.publication.clone(),
            scene_format_version: canonical.scene.protocol_version,
            scene: canonical.scene.clone(),
            visual_assets: canonical.visual_assets.clone(),
            scene_objects: canonical.scene_objects.clone(),
            scene_object_groups: canonical.scene_object_groups.clone(),
            interaction: canonical.interaction.clone(),
            texture_assets: canonical.texture_assets.clone(),
            material_bindings: canonical.material_bindings.clone(),
            payloads: Vec::new(),
            recovery,
        });
        self.latest_publication = Some(canonical);
        self.last_object_state_sequence = state_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                model_generation,
                None,
                HostMessage::SceneObjectStateBatch(update),
            )?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Publishes absolute per-object material parameters for the existing
    /// object-slot binding set. Shader-family or uncached-texture changes are
    /// structural and must use `submit_geometry` instead.
    pub fn submit_materials(
        &mut self,
        model_generation: ModelGeneration,
        material_sequence: MaterialSequence,
        material_bindings: Vec<MaterialBinding>,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if material_sequence == MaterialSequence::ZERO {
            return Err(LiveIpcError::Invalid(
                "material sequence zero is invalid".to_owned(),
            ));
        }
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("Material State Update has no complete publication".to_owned())
        })?;
        if material_sequence <= self.last_material_sequence {
            let identical = material_sequence == self.last_material_sequence
                && model_generation == latest.publication.model_generation
                && material_bindings == latest.material_bindings;
            if identical {
                return Ok(latest.publication.clone());
            }
            return Err(LiveIpcError::Invalid(
                "stale Material State Update".to_owned(),
            ));
        }
        let base = latest.publication.clone();
        if model_generation <= base.model_generation {
            return Err(LiveIpcError::Invalid(
                "Material State Update does not advance Model Generation".to_owned(),
            ));
        }
        if self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "Material State Update base generation is not usable".to_owned(),
            ));
        }
        let current = latest
            .material_bindings
            .iter()
            .map(|binding| (binding.material_binding_id, binding))
            .collect::<BTreeMap<_, _>>();
        let incoming = material_bindings
            .iter()
            .map(|binding| (binding.material_binding_id, binding))
            .collect::<BTreeMap<_, _>>();
        if current.len() != latest.material_bindings.len()
            || incoming.len() != material_bindings.len()
            || current.len() != incoming.len()
        {
            return Err(LiveIpcError::Invalid(
                "Material State Update changes the binding set".to_owned(),
            ));
        }
        let cached_textures = latest
            .texture_assets
            .iter()
            .map(|asset| asset.texture_asset_id)
            .collect::<BTreeSet<_>>();
        let mut changed_material_bindings = Vec::new();
        for (id, current_binding) in current {
            let next = incoming.get(&id).copied().ok_or_else(|| {
                LiveIpcError::Invalid("Material State Update changes the binding set".to_owned())
            })?;
            if current_binding.scene_object_id != next.scene_object_id
                || current_binding.section_index != next.section_index
                || current_binding.family != next.family
            {
                return Err(LiveIpcError::Invalid(
                    "Material State Update changes shader family or slot identity".to_owned(),
                ));
            }
            if next
                .state
                .technical_texture_asset_ids
                .values()
                .any(|id| !cached_textures.contains(id))
            {
                return Err(LiveIpcError::Invalid(
                    "Material State Update references uncached PBR textures".into(),
                ));
            }
            if next
                .state
                .texture_asset_id
                .is_some_and(|id| !cached_textures.contains(&id))
            {
                return Err(LiveIpcError::Invalid(
                    "Material State Update references uncached texture content".to_owned(),
                ));
            }
            if current_binding != next {
                changed_material_bindings.push(next.clone());
            }
        }

        let mut canonical = latest.clone();
        canonical.material_bindings = material_bindings;
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &canonical.scene,
                &canonical.visual_assets,
                &canonical.scene_objects,
                &canonical.scene_object_groups,
                &canonical.interaction,
                &canonical.texture_assets,
                &canonical.material_bindings,
                &canonical.payloads,
            )?,
        };
        validate_complete_publication(&canonical, &self.limits)?;
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;
        let update = MaterialStateUpdate {
            scene_format_version: update_scene_format(canonical.scene.protocol_version),
            material_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            changed_material_bindings,
        };
        self.latest = Some(CompleteSceneOffer {
            publication: canonical.publication.clone(),
            scene_format_version: canonical.scene.protocol_version,
            scene: canonical.scene.clone(),
            visual_assets: canonical.visual_assets.clone(),
            scene_objects: canonical.scene_objects.clone(),
            scene_object_groups: canonical.scene_object_groups.clone(),
            interaction: canonical.interaction.clone(),
            texture_assets: canonical.texture_assets.clone(),
            material_bindings: canonical.material_bindings.clone(),
            payloads: Vec::new(),
            recovery,
        });
        self.latest_publication = Some(canonical);
        self.last_material_sequence = material_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                model_generation,
                None,
                HostMessage::MaterialStateUpdate(update),
            )?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Applies an absolute light registry and derives stable create, update,
    /// delete, and retained identity diagnostics without scene payloads.
    pub fn submit_lights(
        &mut self,
        model_generation: ModelGeneration,
        light_sequence: LightSequence,
        mut lights: Vec<crate::UnrealLight>,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if light_sequence == LightSequence::ZERO {
            return Err(LiveIpcError::Invalid(
                "light sequence zero is invalid".to_owned(),
            ));
        }
        lights.sort_by(|left, right| left.light_id.cmp(&right.light_id));
        validate_lights(&lights)?;
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("Light State Update has no complete publication".to_owned())
        })?;
        if light_sequence <= self.last_light_sequence {
            let mut current = latest.scene.lights.clone();
            current.sort_by(|left, right| left.light_id.cmp(&right.light_id));
            if light_sequence == self.last_light_sequence
                && model_generation == latest.publication.model_generation
                && lights == current
            {
                return Ok(latest.publication.clone());
            }
            return Err(LiveIpcError::Invalid("stale Light State Update".to_owned()));
        }
        let base = latest.publication.clone();
        if model_generation <= base.model_generation || self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "Light State Update base generation is not usable or does not advance".to_owned(),
            ));
        }
        let current = latest
            .scene
            .lights
            .iter()
            .map(|light| (light.light_id.as_str(), light))
            .collect::<BTreeMap<_, _>>();
        let incoming = lights
            .iter()
            .map(|light| (light.light_id.as_str(), light))
            .collect::<BTreeMap<_, _>>();
        for (light_id, next) in &incoming {
            if let Some(previous) = current.get(light_id)
                && (previous.owner_id != next.owner_id || previous.kind != next.kind)
            {
                return Err(LiveIpcError::Invalid(
                    "changing light owner or kind requires delete/create with a new light identity"
                        .to_owned(),
                ));
            }
        }
        let upserted_lights = lights
            .iter()
            .filter(|light| current.get(light.light_id.as_str()).copied() != Some(*light))
            .cloned()
            .collect::<Vec<_>>();
        let deleted_light_ids = current
            .keys()
            .filter(|id| !incoming.contains_key(**id))
            .map(|id| (*id).to_owned())
            .collect::<Vec<_>>();
        let retained_light_ids = lights
            .iter()
            .filter(|light| current.get(light.light_id.as_str()).copied() == Some(*light))
            .map(|light| light.light_id.clone())
            .collect::<Vec<_>>();

        let mut canonical = latest.clone();
        canonical.scene.lights = lights;
        canonical.scene.lights_revision = digest_json(&canonical.scene.lights)?;
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = canonical_publication_identity(model_generation, &canonical)?;
        validate_complete_publication(&canonical, &self.limits)?;
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;
        let update = LightStateUpdate {
            light_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            upserted_lights,
            deleted_light_ids,
            retained_light_ids,
        };
        self.latest = Some(complete_offer_without_mappings(&canonical, recovery));
        self.latest_publication = Some(canonical);
        self.last_light_sequence = light_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                model_generation,
                None,
                HostMessage::LightStateUpdate(update),
            )?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Applies independently scoped environment settings while retaining all
    /// light, geometry, asset, material, texture, and interaction registries.
    pub fn submit_environment(
        &mut self,
        model_generation: ModelGeneration,
        environment_sequence: EnvironmentSequence,
        environment: crate::UnrealEnvironment,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if environment_sequence == EnvironmentSequence::ZERO {
            return Err(LiveIpcError::Invalid(
                "environment sequence zero is invalid".to_owned(),
            ));
        }
        validate_environment(&environment)?;
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("Environment State Update has no complete publication".to_owned())
        })?;
        if environment_sequence <= self.last_environment_sequence {
            if environment_sequence == self.last_environment_sequence
                && model_generation == latest.publication.model_generation
                && environment == latest.scene.environment
            {
                return Ok(latest.publication.clone());
            }
            return Err(LiveIpcError::Invalid(
                "stale Environment State Update".to_owned(),
            ));
        }
        let base = latest.publication.clone();
        if model_generation <= base.model_generation || self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "Environment State Update base generation is not usable or does not advance"
                    .to_owned(),
            ));
        }
        let current = &latest.scene.environment;
        if current.requires_geometry_publication(&environment) {
            return Err(LiveIpcError::Invalid(
                "Surroundings or terrain presentation changes require a complete geometry publication".to_owned(),
            ));
        }
        let mut changed_resources = Vec::new();
        if current.ground_color_linear != environment.ground_color_linear {
            changed_resources.push(EnvironmentResource::Ground);
        }
        if current.sky_color_linear != environment.sky_color_linear
            || current.realistic_sky != environment.realistic_sky {
            changed_resources.push(EnvironmentResource::Sky);
        }
        if current.light_color_linear != environment.light_color_linear {
            changed_resources.push(EnvironmentResource::AmbientLighting);
        }
        if current.walls_alpha != environment.walls_alpha {
            changed_resources.push(EnvironmentResource::Walls);
        }
        if current.drawing_mode != environment.drawing_mode {
            changed_resources.push(EnvironmentResource::DrawingMode);
        }
        let changed = changed_resources.iter().copied().collect::<BTreeSet<_>>();
        let retained_resources = EnvironmentResource::ALL
            .into_iter()
            .filter(|resource| !changed.contains(resource))
            .collect::<Vec<_>>();

        let mut canonical = latest.clone();
        canonical.scene.environment = environment.clone();
        canonical.scene.environment_revision = digest_json(&environment)?;
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = canonical_publication_identity(model_generation, &canonical)?;
        validate_complete_publication(&canonical, &self.limits)?;
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;
        let update = EnvironmentStateUpdate {
            environment_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            environment,
            changed_resources,
            retained_resources,
        };
        self.latest = Some(complete_offer_without_mappings(&canonical, recovery));
        self.latest_publication = Some(canonical);
        self.last_environment_sequence = environment_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(
                model_generation,
                None,
                HostMessage::EnvironmentStateUpdate(update),
            )?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Applies structural furniture additions, deletions, and material changes
    /// while preserving every unrelated object, hierarchy, and interaction
    /// entry in the canonical publication.
    pub fn submit_furniture_geometry(
        &mut self,
        model_generation: ModelGeneration,
        geometry_sequence: GeometrySequence,
        projection: FurnitureGeometryProjection,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if geometry_sequence == GeometrySequence::ZERO
            || geometry_sequence <= self.last_geometry_sequence
        {
            return Err(LiveIpcError::Invalid(
                "stale or zero Geometry Update sequence".to_owned(),
            ));
        }
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("Geometry Update has no complete publication".to_owned())
        })?;
        let base = latest.publication.clone();
        if model_generation <= base.model_generation || self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "Geometry Update base generation is not usable or does not advance".to_owned(),
            ));
        }
        let targets = projection
            .scene_objects
            .iter()
            .map(|object| object.scene_object_id.as_str())
            .collect::<BTreeSet<_>>();
        let deleted = projection
            .deleted_scene_object_ids
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        if (targets.is_empty() && deleted.is_empty())
            || targets.len() != projection.scene_objects.len()
            || deleted.len() != projection.deleted_scene_object_ids.len()
            || deleted.iter().any(|id| {
                targets.contains(id)
                    || !latest
                        .scene_objects
                        .iter()
                        .any(|object| object.scene_object_id == **id)
            })
            || projection
                .material_bindings
                .iter()
                .any(|binding| !targets.contains(binding.scene_object_id.as_str()))
        {
            return Err(LiveIpcError::Invalid(
                "targeted Geometry Update has invalid Scene Object ownership".to_owned(),
            ));
        }
        let projected_assets = projection
            .visual_assets
            .iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        if projected_assets.len() != projection.visual_assets.len() {
            return Err(LiveIpcError::Invalid(
                "targeted Geometry Update duplicates Visual Assets".to_owned(),
            ));
        }
        let current_assets = latest
            .visual_assets
            .iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        for object in &projection.scene_objects {
            validate_scene_object(object)?;
            if !projected_assets.contains_key(&object.visual_asset_id)
                && !current_assets.contains_key(&object.visual_asset_id)
            {
                return Err(LiveIpcError::Invalid(
                    "targeted Geometry Update references an unknown Visual Asset".to_owned(),
                ));
            }
        }

        let old_payload_names = latest
            .payloads
            .iter()
            .map(|payload| payload.logical_name.as_str())
            .collect::<BTreeSet<_>>();
        let old_texture_ids = latest
            .texture_assets
            .iter()
            .map(|asset| asset.texture_asset_id)
            .collect::<BTreeSet<_>>();
        let mut canonical = latest.clone();
        if let Some(groups) = &projection.replacement_scene_object_groups {
            canonical.scene_object_groups = groups.clone();
        }
        if let Some(interaction) = &projection.interaction {
            canonical.interaction = interaction.clone();
        }
        canonical
            .scene_objects
            .retain(|object| !deleted.contains(object.scene_object_id.as_str()));
        let incoming_objects = projection
            .scene_objects
            .iter()
            .map(|object| (object.scene_object_id.as_str(), object))
            .collect::<BTreeMap<_, _>>();
        for object in &mut canonical.scene_objects {
            if let Some(next) = incoming_objects.get(object.scene_object_id.as_str()) {
                *object = (*next).clone();
            }
        }
        let existing_object_ids = canonical
            .scene_objects
            .iter()
            .map(|object| object.scene_object_id.clone())
            .collect::<BTreeSet<_>>();
        canonical.scene_objects.extend(
            projection
                .scene_objects
                .iter()
                .filter(|object| !existing_object_ids.contains(&object.scene_object_id))
                .cloned(),
        );
        canonical.material_bindings.retain(|binding| {
            !targets.contains(binding.scene_object_id.as_str())
                && !deleted.contains(binding.scene_object_id.as_str())
        });
        canonical
            .material_bindings
            .extend(projection.material_bindings.clone());

        let mut assets = canonical
            .visual_assets
            .into_iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        for asset in projection.visual_assets {
            match assets.get(&asset.visual_asset_id) {
                Some(existing) if existing != &asset => {
                    return Err(LiveIpcError::Invalid(
                        "Visual Asset identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    assets.insert(asset.visual_asset_id, asset);
                }
            }
        }
        let referenced_asset_ids = canonical
            .scene_objects
            .iter()
            .map(|object| object.visual_asset_id)
            .collect::<BTreeSet<_>>();
        canonical.visual_assets = assets
            .into_iter()
            .filter_map(|(id, asset)| referenced_asset_ids.contains(&id).then_some(asset))
            .collect();

        let mut textures = canonical
            .texture_assets
            .into_iter()
            .map(|asset| (asset.texture_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        for asset in projection.texture_assets {
            match textures.get(&asset.texture_asset_id) {
                Some(existing) if existing != &asset => {
                    return Err(LiveIpcError::Invalid(
                        "Texture Visual Asset identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    textures.insert(asset.texture_asset_id, asset);
                }
            }
        }
        canonical.texture_assets = textures.into_values().collect();

        let mut payloads = canonical
            .payloads
            .into_iter()
            .map(|payload| (payload.logical_name.clone(), payload))
            .collect::<BTreeMap<_, _>>();
        for payload in projection.payloads {
            match payloads.get(&payload.logical_name) {
                Some(existing) if existing != &payload => {
                    return Err(LiveIpcError::Invalid(
                        "Geometry Update payload identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    payloads.insert(payload.logical_name.clone(), payload);
                }
            }
        }
        let mut required = BTreeSet::from([canonical.scene.geometry_file.as_str()]);
        for group in &canonical.scene.groups {
            for section in &group.sections {
                for texture in section.material.texture_files().map(String::as_str) {
                    required.insert(texture);
                }
            }
        }
        required.extend(
            canonical
                .visual_assets
                .iter()
                .map(|asset| asset.geometry_file.as_str()),
        );
        required.extend(
            canonical
                .texture_assets
                .iter()
                .map(|asset| asset.texture_file.as_str()),
        );
        canonical.payloads = payloads
            .into_iter()
            .filter_map(|(name, payload)| required.contains(name.as_str()).then_some(payload))
            .collect();
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &canonical.scene,
                &canonical.visual_assets,
                &canonical.scene_objects,
                &canonical.scene_object_groups,
                &canonical.interaction,
                &canonical.texture_assets,
                &canonical.material_bindings,
                &canonical.payloads,
            )?,
        };
        validate_complete_publication(&canonical, &self.limits)?;
        if canonical.scene.protocol_version != latest.scene.protocol_version {
            let identity = canonical.publication.clone();
            self.submit_complete(canonical)?;
            return Ok(identity);
        }
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;

        let mapped_names = canonical
            .visual_assets
            .iter()
            .filter(|asset| {
                targets.iter().any(|id| {
                    canonical.scene_objects.iter().any(|object| {
                        object.scene_object_id == **id
                            && object.visual_asset_id == asset.visual_asset_id
                    })
                }) && !old_payload_names.contains(asset.geometry_file.as_str())
            })
            .map(|asset| asset.geometry_file.as_str())
            .chain(
                canonical
                    .texture_assets
                    .iter()
                    .filter(|asset| !old_texture_ids.contains(&asset.texture_asset_id))
                    .map(|asset| asset.texture_file.as_str()),
            )
            .collect::<BTreeSet<_>>();
        let mapped_source = canonical
            .payloads
            .iter()
            .filter(|payload| mapped_names.contains(payload.logical_name.as_str()))
            .collect::<Vec<_>>();
        let mut mapping_ids = Vec::new();
        let mut mapped_payloads = Vec::new();
        for payload in mapped_source {
            let mapping_id = MappingId::random();
            let payload_sha256 = Sha256Digest::of(&payload.bytes);
            let header = MappedPayloadHeader {
                header_version: MMAP_HEADER_VERSION,
                kind: payload.kind,
                payload_format_version: u32::from(payload.format_version),
                model_generation,
                mapping_id,
                publication_sha256: canonical.publication.publication_sha256,
                payload_sha256,
                payload_length: payload.bytes.len() as u64,
            };
            let mut mapped = Vec::with_capacity(MMAP_HEADER_SIZE + payload.bytes.len());
            mapped.extend_from_slice(&header.encode());
            mapped.extend_from_slice(&payload.bytes);
            let mapping_name = self.adapter.publish_mapping(mapping_id, &mapped)?;
            mapping_ids.push(mapping_id);
            mapped_payloads.push(MappedPayloadRef {
                logical_name: payload.logical_name.clone(),
                kind: payload.kind,
                payload_format_version: payload.format_version,
                mapping_name,
                mapping_id,
                mapped_length: mapped.len() as u64,
                payload_offset: MMAP_HEADER_SIZE as u64,
                payload_length: payload.bytes.len() as u64,
                payload_sha256,
            });
        }
        for id in self.latest_mapping_ids.drain(..) {
            self.adapter.release_mapping(id);
        }
        self.latest_mapping_ids = mapping_ids;
        let update_assets = canonical
            .visual_assets
            .iter()
            .filter(|asset| {
                projection
                    .scene_objects
                    .iter()
                    .any(|object| object.visual_asset_id == asset.visual_asset_id)
            })
            .cloned()
            .collect();
        let update = GeometryUpdate {
            scene_format_version: update_scene_format(canonical.scene.protocol_version),
            replacement_scene_object_groups: projection.replacement_scene_object_groups,
            interaction: projection.interaction,
            geometry_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            visual_assets: update_assets,
            texture_assets: canonical
                .texture_assets
                .iter()
                .filter(|asset| !old_texture_ids.contains(&asset.texture_asset_id))
                .cloned()
                .collect(),
            upserted_scene_objects: projection.scene_objects,
            deleted_scene_object_ids: projection.deleted_scene_object_ids,
            changed_material_bindings: projection.material_bindings,
            payloads: mapped_payloads,
            recovery: recovery.clone(),
        };
        self.latest = Some(CompleteSceneOffer {
            publication: canonical.publication.clone(),
            scene_format_version: canonical.scene.protocol_version,
            scene: canonical.scene.clone(),
            visual_assets: canonical.visual_assets.clone(),
            scene_objects: canonical.scene_objects.clone(),
            scene_object_groups: canonical.scene_object_groups.clone(),
            interaction: canonical.interaction.clone(),
            texture_assets: canonical.texture_assets.clone(),
            material_bindings: canonical.material_bindings.clone(),
            payloads: Vec::new(),
            recovery,
        });
        self.latest_publication = Some(canonical);
        self.last_geometry_sequence = geometry_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(model_generation, None, HostMessage::GeometryUpdate(update))?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Replaces, adds, and deletes only stable local architecture Scene
    /// Objects. The caller supplies the complete current architecture
    /// projection; the bridge derives the affected set and canonical recovery.
    pub fn submit_geometry(
        &mut self,
        model_generation: ModelGeneration,
        geometry_sequence: GeometrySequence,
        projection: crate::LiveArchitectureProjection,
    ) -> Result<PublicationIdentity, LiveIpcError> {
        if geometry_sequence == GeometrySequence::ZERO
            || geometry_sequence <= self.last_geometry_sequence
        {
            return Err(LiveIpcError::Invalid(
                "stale or zero Geometry Update sequence".to_owned(),
            ));
        }
        let latest = self.latest_publication.as_ref().ok_or_else(|| {
            LiveIpcError::Invalid("Geometry Update has no complete publication".to_owned())
        })?;
        let base = latest.publication.clone();
        if model_generation <= base.model_generation {
            return Err(LiveIpcError::Invalid(
                "Geometry Update does not advance Model Generation".to_owned(),
            ));
        }
        if self.usable.as_ref() != Some(&base) {
            return Err(LiveIpcError::Invalid(
                "Geometry Update base generation is not usable".to_owned(),
            ));
        }

        let mut projected_scene_objects = projection.scene_objects;
        for hidden_id in &projection.hidden_scene_object_ids {
            if !hidden_id.starts_with("architecture:")
                || projected_scene_objects
                    .iter()
                    .any(|object| &object.scene_object_id == hidden_id)
            {
                continue;
            }
            if let Some(current) = latest
                .scene_objects
                .iter()
                .find(|object| &object.scene_object_id == hidden_id)
            {
                let mut hidden = current.clone();
                hidden.visible = false;
                projected_scene_objects.push(hidden);
            }
        }
        let next_object_ids = projected_scene_objects
            .iter()
            .map(|object| object.scene_object_id.clone())
            .collect::<BTreeSet<_>>();
        if next_object_ids.len() != projected_scene_objects.len()
            || projected_scene_objects
                .iter()
                .any(|object| !object.scene_object_id.starts_with("architecture:"))
        {
            return Err(LiveIpcError::Invalid(
                "Geometry Update has duplicate or non-architecture Scene Objects".to_owned(),
            ));
        }
        let projection_assets = projection
            .visual_assets
            .iter()
            .map(|asset| (asset.visual_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        let current_asset_ids = latest
            .visual_assets
            .iter()
            .map(|asset| asset.visual_asset_id)
            .collect::<BTreeSet<_>>();
        if projection_assets.len() != projection.visual_assets.len()
            || projected_scene_objects.iter().any(|object| {
                !projection_assets.contains_key(&object.visual_asset_id)
                    && !current_asset_ids.contains(&object.visual_asset_id)
            })
        {
            return Err(LiveIpcError::Invalid(
                "Geometry Update has duplicate or missing Visual Assets".to_owned(),
            ));
        }
        let projection_payloads = projection
            .payloads
            .iter()
            .map(|payload| (payload.logical_name.as_str(), payload))
            .collect::<BTreeMap<_, _>>();
        if projection_payloads.len() != projection.payloads.len() {
            return Err(LiveIpcError::Invalid(
                "Geometry Update duplicates payload names".to_owned(),
            ));
        }

        let current_architecture = latest
            .scene_objects
            .iter()
            .filter(|object| object.scene_object_id.starts_with("architecture:"))
            .map(|object| (object.scene_object_id.as_str(), object))
            .collect::<BTreeMap<_, _>>();
        let old_payload_names = latest
            .payloads
            .iter()
            .map(|payload| payload.logical_name.as_str())
            .collect::<BTreeSet<_>>();
        let mut upserted_scene_objects = projected_scene_objects
            .iter()
            .filter(|object| {
                current_architecture
                    .get(object.scene_object_id.as_str())
                    .copied()
                    != Some(*object)
            })
            .cloned()
            .collect::<Vec<_>>();
        let deleted_scene_object_ids = current_architecture
            .keys()
            .filter(|id| !next_object_ids.contains(**id))
            .map(|id| (*id).to_owned())
            .collect::<Vec<_>>();

        if projection
            .material_bindings
            .iter()
            .any(|binding| !binding.scene_object_id.starts_with("architecture:"))
        {
            return Err(LiveIpcError::Invalid(
                "Geometry Update has non-architecture Material Bindings".to_owned(),
            ));
        }
        let current_architecture_bindings = latest
            .material_bindings
            .iter()
            .filter(|binding| binding.scene_object_id.starts_with("architecture:"))
            .map(|binding| (binding.material_binding_id, binding))
            .collect::<BTreeMap<_, _>>();
        let changed_material_bindings = projection
            .material_bindings
            .iter()
            .filter(|binding| {
                current_architecture_bindings
                    .get(&binding.material_binding_id)
                    .copied()
                    != Some(*binding)
            })
            .cloned()
            .collect::<Vec<_>>();
        let affected_material_objects = changed_material_bindings
            .iter()
            .map(|binding| binding.scene_object_id.as_str())
            .collect::<BTreeSet<_>>();
        for object in &projected_scene_objects {
            if affected_material_objects.contains(object.scene_object_id.as_str())
                && !upserted_scene_objects
                    .iter()
                    .any(|upserted| upserted.scene_object_id == object.scene_object_id)
            {
                upserted_scene_objects.push(object.clone());
            }
        }

        let mut canonical = latest.clone();
        canonical
            .scene_objects
            .retain(|object| !object.scene_object_id.starts_with("architecture:"));
        canonical.scene_objects.extend(projected_scene_objects);
        let projected_binding_objects = projection
            .material_bindings
            .iter()
            .map(|binding| binding.scene_object_id.as_str())
            .collect::<BTreeSet<_>>();
        canonical.material_bindings.retain(|binding| {
            !binding.scene_object_id.starts_with("architecture:")
                || (next_object_ids.contains(binding.scene_object_id.as_str())
                    && !projected_binding_objects.contains(binding.scene_object_id.as_str()))
        });
        canonical
            .material_bindings
            .extend(projection.material_bindings.clone());
        let referenced_assets = canonical
            .scene_objects
            .iter()
            .map(|object| object.visual_asset_id)
            .collect::<BTreeSet<_>>();
        let mut assets = canonical
            .visual_assets
            .into_iter()
            .filter(|asset| referenced_assets.contains(&asset.visual_asset_id))
            .collect::<Vec<_>>();
        let mut asset_ids = assets
            .iter()
            .map(|asset| asset.visual_asset_id)
            .collect::<BTreeSet<_>>();
        for asset in projection.visual_assets {
            if referenced_assets.contains(&asset.visual_asset_id)
                && asset_ids.insert(asset.visual_asset_id)
            {
                assets.push(asset);
            }
        }
        canonical.visual_assets = assets;
        let old_texture_ids = canonical
            .texture_assets
            .iter()
            .map(|asset| asset.texture_asset_id)
            .collect::<BTreeSet<_>>();
        let mut texture_assets = canonical
            .texture_assets
            .into_iter()
            .map(|asset| (asset.texture_asset_id, asset))
            .collect::<BTreeMap<_, _>>();
        for asset in projection.texture_assets {
            match texture_assets.get(&asset.texture_asset_id) {
                Some(existing) if existing != &asset => {
                    return Err(LiveIpcError::Invalid(
                        "Texture Visual Asset identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    texture_assets.insert(asset.texture_asset_id, asset);
                }
            }
        }
        canonical.texture_assets = texture_assets.into_values().collect();

        let mut required_payloads = BTreeSet::from([canonical.scene.geometry_file.as_str()]);
        for section in canonical
            .scene
            .groups
            .iter()
            .flat_map(|group| &group.sections)
        {
            for texture in section.material.texture_files().map(String::as_str) {
                required_payloads.insert(texture);
            }
        }
        for asset in &canonical.visual_assets {
            required_payloads.insert(asset.geometry_file.as_str());
        }
        for texture in &canonical.texture_assets {
            required_payloads.insert(texture.texture_file.as_str());
        }
        let mut payload_by_name = canonical
            .payloads
            .into_iter()
            .map(|payload| (payload.logical_name.clone(), payload))
            .collect::<BTreeMap<_, _>>();
        for payload in projection.payloads {
            match payload_by_name.get(&payload.logical_name) {
                Some(existing) if existing != &payload => {
                    return Err(LiveIpcError::Invalid(
                        "Geometry Update payload identity collision".to_owned(),
                    ));
                }
                Some(_) => {}
                None => {
                    payload_by_name.insert(payload.logical_name.clone(), payload);
                }
            }
        }
        canonical.payloads = payload_by_name
            .into_iter()
            .filter_map(|(name, payload)| {
                required_payloads.contains(name.as_str()).then_some(payload)
            })
            .collect();
        canonical.scene.sequence = model_generation.0;
        canonical.scene.protocol_version =
            required_scene_format(&canonical.scene, &canonical.material_bindings);
        canonical.publication = PublicationIdentity {
            model_generation,
            publication_sha256: publication_digest(
                &canonical.scene,
                &canonical.visual_assets,
                &canonical.scene_objects,
                &canonical.scene_object_groups,
                &canonical.interaction,
                &canonical.texture_assets,
                &canonical.material_bindings,
                &canonical.payloads,
            )?,
        };
        validate_complete_publication(&canonical, &self.limits)?;
        if canonical.scene.protocol_version != latest.scene.protocol_version {
            let identity = canonical.publication.clone();
            self.submit_complete(canonical)?;
            return Ok(identity);
        }
        let recovery = write_immutable_snapshot(&self.snapshot_root, &canonical)?;

        let upsert_asset_ids = upserted_scene_objects
            .iter()
            .map(|object| object.visual_asset_id)
            .collect::<BTreeSet<_>>();
        let visual_assets = canonical
            .visual_assets
            .iter()
            .filter(|asset| upsert_asset_ids.contains(&asset.visual_asset_id))
            .cloned()
            .collect::<Vec<_>>();
        let mut mapped_names = BTreeSet::new();
        for asset in &visual_assets {
            if !old_payload_names.contains(asset.geometry_file.as_str()) {
                mapped_names.insert(asset.geometry_file.as_str());
            }
        }
        mapped_names.extend(
            canonical
                .texture_assets
                .iter()
                .filter(|asset| !old_texture_ids.contains(&asset.texture_asset_id))
                .map(|asset| asset.texture_file.as_str()),
        );
        let mapped_source = canonical
            .payloads
            .iter()
            .filter(|payload| mapped_names.contains(payload.logical_name.as_str()))
            .collect::<Vec<_>>();
        let mut mapping_ids = Vec::with_capacity(mapped_source.len());
        let mut mapped_payloads = Vec::with_capacity(mapped_source.len());
        for payload in mapped_source {
            let mapping_id = MappingId::random();
            let payload_sha256 = Sha256Digest::of(&payload.bytes);
            let header = MappedPayloadHeader {
                header_version: MMAP_HEADER_VERSION,
                kind: payload.kind,
                payload_format_version: u32::from(payload.format_version),
                model_generation,
                mapping_id,
                publication_sha256: canonical.publication.publication_sha256,
                payload_sha256,
                payload_length: payload.bytes.len() as u64,
            };
            let mut mapped = Vec::with_capacity(MMAP_HEADER_SIZE + payload.bytes.len());
            mapped.extend_from_slice(&header.encode());
            mapped.extend_from_slice(&payload.bytes);
            let mapping_name = match self.adapter.publish_mapping(mapping_id, &mapped) {
                Ok(name) => name,
                Err(error) => {
                    for id in mapping_ids {
                        self.adapter.release_mapping(id);
                    }
                    return Err(error);
                }
            };
            mapping_ids.push(mapping_id);
            mapped_payloads.push(MappedPayloadRef {
                logical_name: payload.logical_name.clone(),
                kind: payload.kind,
                payload_format_version: payload.format_version,
                mapping_name,
                mapping_id,
                mapped_length: mapped.len() as u64,
                payload_offset: MMAP_HEADER_SIZE as u64,
                payload_length: payload.bytes.len() as u64,
                payload_sha256,
            });
        }
        for mapping_id in self.latest_mapping_ids.drain(..) {
            self.adapter.release_mapping(mapping_id);
        }
        self.latest_mapping_ids = mapping_ids;
        let update = GeometryUpdate {
            scene_format_version: update_scene_format(canonical.scene.protocol_version),
            replacement_scene_object_groups: None,
            interaction: None,
            geometry_sequence,
            publication: canonical.publication.clone(),
            base_publication: base,
            visual_assets,
            texture_assets: canonical
                .texture_assets
                .iter()
                .filter(|asset| !old_texture_ids.contains(&asset.texture_asset_id))
                .cloned()
                .collect(),
            upserted_scene_objects,
            deleted_scene_object_ids,
            changed_material_bindings,
            payloads: mapped_payloads,
            recovery: recovery.clone(),
        };
        self.latest = Some(CompleteSceneOffer {
            publication: canonical.publication.clone(),
            scene_format_version: canonical.scene.protocol_version,
            scene: canonical.scene.clone(),
            visual_assets: canonical.visual_assets.clone(),
            scene_objects: canonical.scene_objects.clone(),
            scene_object_groups: canonical.scene_object_groups.clone(),
            interaction: canonical.interaction.clone(),
            texture_assets: canonical.texture_assets.clone(),
            material_bindings: canonical.material_bindings.clone(),
            payloads: Vec::new(),
            recovery,
        });
        self.latest_publication = Some(canonical);
        self.last_geometry_sequence = geometry_sequence;
        self.recovery_reported_for = None;
        if self.selected_version.is_some() {
            self.send_host(model_generation, None, HostMessage::GeometryUpdate(update))?;
        }
        Ok(self
            .latest_publication
            .as_ref()
            .expect("canonical publication was stored")
            .publication
            .clone())
    }

    /// Queues an authoritative camera State Update.
    ///
    /// Samples are ordered by `camera_sequence`. Multiple accepted samples
    /// submitted before the bridge is drained collapse to the newest one.
    pub fn submit_camera(
        &mut self,
        model_generation: ModelGeneration,
        update: CameraStateUpdate,
    ) -> Result<(), LiveIpcError> {
        validate_camera_state(&update)?;
        if model_generation == ModelGeneration::ZERO {
            return Err(LiveIpcError::Invalid(
                "camera State Update has Model Generation zero".to_owned(),
            ));
        }
        if let Some(latest) = &self.latest_camera {
            if update.camera_sequence < latest.update.camera_sequence
                || model_generation < latest.model_generation
            {
                return Err(LiveIpcError::Invalid(
                    "stale camera State Update".to_owned(),
                ));
            }
            if update.camera_sequence == latest.update.camera_sequence {
                if model_generation == latest.model_generation && update == latest.update {
                    return Ok(());
                }
                return Err(LiveIpcError::Invalid(
                    "camera sequence identifies different state".to_owned(),
                ));
            }
        }
        let pending = PendingCameraState {
            model_generation,
            update,
        };
        self.latest_camera = Some(pending.clone());
        self.pending_camera = Some(pending);
        Ok(())
    }

    /// Queues the newest adaptive-quality and panel state. Intermediate input,
    /// resize, and quality samples are superseded before they reach the viewer.
    pub fn submit_viewport(
        &mut self,
        model_generation: ModelGeneration,
        update: ViewportStateUpdate,
    ) -> Result<(), LiveIpcError> {
        validate_viewport_state(model_generation, &update)?;
        if let Some(latest) = &self.latest_viewport {
            if update.viewport_sequence < latest.update.viewport_sequence
                || model_generation < latest.model_generation
            {
                return Err(LiveIpcError::Invalid(
                    "stale viewport State Update".to_owned(),
                ));
            }
            if update.viewport_sequence == latest.update.viewport_sequence {
                if model_generation == latest.model_generation && update == latest.update {
                    return Ok(());
                }
                return Err(LiveIpcError::Invalid(
                    "viewport sequence identifies different state".to_owned(),
                ));
            }
        }
        let pending = PendingViewportState {
            model_generation,
            update,
        };
        self.latest_viewport = Some(pending.clone());
        self.pending_viewport = Some(pending);
        Ok(())
    }

    pub fn drain_events(&mut self) -> Vec<LiveSceneEvent> {
        if self
            .deferred_reconnect_replay_at
            .is_some_and(|not_before| Instant::now() >= not_before)
        {
            self.deferred_reconnect_replay_at = None;
            if let Err(error) = self.replay_after_selection() {
                self.pending_events
                    .push_back(LiveSceneEvent::Failed(error.to_string()));
            }
        }
        loop {
            match self.adapter.try_next_event() {
                Ok(Some(event)) => {
                    if let Err(error) = self.handle_adapter_event(event) {
                        self.pending_events
                            .push_back(LiveSceneEvent::Failed(error.to_string()));
                        self.adapter.disconnect();
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    self.pending_events
                        .push_back(LiveSceneEvent::Failed(error.to_string()));
                    break;
                }
            }
        }
        if self.deferred_reconnect_replay_at.is_none()
            && let Err(error) = self.flush_camera()
        {
            self.pending_events
                .push_back(LiveSceneEvent::Failed(error.to_string()));
        }
        if self.deferred_reconnect_replay_at.is_none()
            && let Err(error) = self.flush_viewport()
        {
            self.pending_events
                .push_back(LiveSceneEvent::Failed(error.to_string()));
        }
        self.pending_events.drain(..).collect()
    }

    fn handle_adapter_event(&mut self, event: LiveIpcAdapterEvent) -> Result<(), LiveIpcError> {
        match event {
            LiveIpcAdapterEvent::Connected => {
                self.connected = true;
                self.selected_version = None;
                self.last_viewer_sequence = 0;
                self.deferred_reconnect_replay_at = None;
                self.send_host(
                    ModelGeneration::ZERO,
                    None,
                    HostMessage::Hello {
                        supported_versions: self.supported_versions.clone(),
                        latest: self.latest.as_ref().map(|offer| offer.publication.clone()),
                    },
                )
            }
            LiveIpcAdapterEvent::Frame(frame) => {
                let envelope: Envelope<ViewerMessage> = decode_frame(&frame)?;
                self.handle_viewer(envelope)
            }
            LiveIpcAdapterEvent::Disconnected => {
                self.connected = false;
                self.selected_version = None;
                self.last_viewer_sequence = 0;
                self.deferred_reconnect_replay_at = None;
                self.pending_events.push_back(LiveSceneEvent::Disconnected);
                Ok(())
            }
        }
    }

    fn handle_viewer(&mut self, envelope: Envelope<ViewerMessage>) -> Result<(), LiveIpcError> {
        if envelope.envelope_version != ENVELOPE_VERSION {
            return Err(LiveIpcError::Invalid(
                "control envelope version mismatch".to_owned(),
            ));
        }
        if envelope.session_id != self.session_id {
            return Err(LiveIpcError::Invalid(
                "control envelope session mismatch".to_owned(),
            ));
        }
        if envelope.message_sequence.0 == 0 {
            return Err(LiveIpcError::Invalid(
                "message sequence zero is invalid".to_owned(),
            ));
        }
        if envelope.message_sequence.0 <= self.last_viewer_sequence {
            return Ok(());
        }
        self.last_viewer_sequence = envelope.message_sequence.0;
        let reply_to = Some(envelope.message_sequence);
        match envelope.message {
            ViewerMessage::Hello {
                supported_versions,
                selected_version,
                applied,
            } => {
                if envelope.protocol_version != 0 || self.selected_version.is_some() {
                    return Err(LiveIpcError::Invalid("unexpected viewer hello".to_owned()));
                }
                let common = self
                    .supported_versions
                    .iter()
                    .filter(|version| supported_versions.contains(version))
                    .copied()
                    .max();
                if common.is_none() || selected_version != common {
                    self.send_host(
                        ModelGeneration::ZERO,
                        reply_to,
                        HostMessage::Incompatible {
                            host_versions: self.supported_versions.clone(),
                            viewer_versions: supported_versions.clone(),
                        },
                    )?;
                    self.pending_events.push_back(LiveSceneEvent::Incompatible {
                        host_versions: self.supported_versions.clone(),
                        viewer_versions: supported_versions,
                    });
                    self.adapter.disconnect();
                    return Ok(());
                }
                let selected = common.unwrap();
                self.selected_version = Some(selected);
                self.pending_events
                    .push_back(LiveSceneEvent::Negotiated(selected));
                self.send_host(
                    ModelGeneration::ZERO,
                    reply_to,
                    HostMessage::ProtocolSelected {
                        selected_version: selected,
                    },
                )?;
                self.send_host(
                    ModelGeneration::ZERO,
                    None,
                    HostMessage::CameraFeedbackMode {
                        mode: self.camera_feedback_mode,
                    },
                )?;
                if let Some(latest) = self.latest.clone() {
                    if applied.as_ref() == Some(&latest.publication) {
                        self.note_usable(latest.publication);
                    } else if latest.payloads.is_empty() || self.latest_mapping_ids.is_empty() {
                        self.deferred_reconnect_replay_at =
                            Some(Instant::now() + Duration::from_millis(20));
                    } else {
                        self.send_host(
                            latest.publication.model_generation,
                            None,
                            HostMessage::CompleteScene(latest),
                        )?;
                    }
                }
                if self.deferred_reconnect_replay_at.is_none() {
                    if let Some(camera) = self.latest_camera.clone() {
                        self.send_camera(camera)?;
                        self.pending_camera = None;
                    }
                    if let Some(viewport) = self.latest_viewport.clone() {
                        self.send_viewport(viewport)?;
                        self.pending_viewport = None;
                    }
                }
                Ok(())
            }
            ViewerMessage::SceneUsable { publication, .. } => {
                self.require_selected(envelope.protocol_version)?;
                if envelope.model_generation != publication.model_generation {
                    return Err(LiveIpcError::Invalid(
                        "acknowledgement generation mismatch".to_owned(),
                    ));
                }
                let Some(latest) = &self.latest else {
                    return Err(LiveIpcError::Invalid(
                        "acknowledgement has no publication".to_owned(),
                    ));
                };
                if latest.publication != publication {
                    return Err(LiveIpcError::Invalid(
                        "acknowledgement publication mismatch".to_owned(),
                    ));
                }
                self.note_usable(publication);
                for mapping_id in self.latest_mapping_ids.drain(..) {
                    self.adapter.release_mapping(mapping_id);
                }
                Ok(())
            }
            ViewerMessage::RecoveryRequested { reason, .. } => {
                self.require_selected(envelope.protocol_version)?;
                let latest = self.latest.as_ref().ok_or_else(|| {
                    LiveIpcError::Invalid("recovery requested before a publication".to_owned())
                })?;
                // The viewer has declared that its live scene is no longer
                // usable. Even when recovery restores the same publication
                // identity, the next SceneUsable is a fresh convergence event.
                self.usable = None;
                if self.recovery_reported_for.as_ref() != Some(&latest.publication) {
                    self.recovery_reported_for = Some(latest.publication.clone());
                    self.pending_events
                        .push_back(LiveSceneEvent::RecoveryRequested(reason));
                }
                self.send_host(
                    latest.publication.model_generation,
                    reply_to,
                    HostMessage::SnapshotAvailable(latest.recovery.clone()),
                )
            }
            ViewerMessage::CameraFeedback(feedback) => {
                self.require_selected(envelope.protocol_version)?;
                validate_camera_feedback(&feedback)?;
                if self.camera_feedback_mode == CameraFeedbackMode::EmbeddedHostAuthoritative {
                    return Ok(());
                }
                if feedback.feedback_sequence <= self.last_feedback_sequence {
                    return Ok(());
                }
                if let Some(latest) = &self.latest_camera
                    && (feedback.source_camera_sequence < latest.update.camera_sequence
                        || envelope.model_generation < latest.model_generation)
                {
                    return Ok(());
                }
                self.last_feedback_sequence = feedback.feedback_sequence;
                self.pending_events
                    .push_back(LiveSceneEvent::CameraFeedback(feedback));
                Ok(())
            }
            ViewerMessage::ProtocolError { code, detail } => {
                self.pending_events
                    .push_back(LiveSceneEvent::Failed(format!(
                        "viewer protocol error {code:?}: {detail}"
                    )));
                Ok(())
            }
        }
    }

    fn require_selected(&self, version: u16) -> Result<(), LiveIpcError> {
        if self.selected_version != Some(version) {
            return Err(LiveIpcError::Invalid(
                "message uses an unselected protocol version".to_owned(),
            ));
        }
        Ok(())
    }

    fn replay_after_selection(&mut self) -> Result<(), LiveIpcError> {
        if let Some(latest) = self.latest.clone() {
            self.send_host(
                latest.publication.model_generation,
                None,
                HostMessage::SnapshotAvailable(latest.recovery),
            )?;
        }
        if let Some(camera) = self.latest_camera.clone() {
            self.send_camera(camera)?;
            self.pending_camera = None;
        }
        if let Some(viewport) = self.latest_viewport.clone() {
            self.send_viewport(viewport)?;
            self.pending_viewport = None;
        }
        Ok(())
    }

    fn note_usable(&mut self, publication: PublicationIdentity) {
        if self.usable.as_ref() != Some(&publication) {
            self.usable = Some(publication.clone());
            self.pending_events
                .push_back(LiveSceneEvent::GenerationUsable(publication.clone()));
        }
        if let Some(viewport) = self.latest_viewport.as_ref()
            && viewport.model_generation == publication.model_generation
            && viewport.update.convergence_gate == publication.model_generation
        {
            // A recovery snapshot and its retained viewport state travel as
            // separate frames. Replay the viewport after SceneUsable so a
            // settled request cannot be gated while the snapshot is still
            // being applied on the game thread.
            self.pending_viewport = Some(viewport.clone());
        }
    }

    fn flush_camera(&mut self) -> Result<(), LiveIpcError> {
        if self.selected_version.is_none() {
            return Ok(());
        }
        if let Some(camera) = self.pending_camera.take() {
            self.send_camera(camera)?;
        }
        Ok(())
    }

    fn send_camera(&mut self, camera: PendingCameraState) -> Result<(), LiveIpcError> {
        self.send_host(
            camera.model_generation,
            None,
            HostMessage::CameraStateUpdate(camera.update),
        )
    }

    fn flush_viewport(&mut self) -> Result<(), LiveIpcError> {
        if self.selected_version.is_none() {
            return Ok(());
        }
        if let Some(viewport) = self.pending_viewport.take() {
            self.send_viewport(viewport)?;
        }
        Ok(())
    }

    fn send_viewport(&mut self, viewport: PendingViewportState) -> Result<(), LiveIpcError> {
        self.send_host(
            viewport.model_generation,
            None,
            HostMessage::ViewportStateUpdate(viewport.update),
        )
    }

    fn send_host(
        &mut self,
        model_generation: ModelGeneration,
        reply_to: Option<MessageSequence>,
        message: HostMessage,
    ) -> Result<(), LiveIpcError> {
        self.next_host_sequence = self.next_host_sequence.wrapping_add(1).max(1);
        let handshake = matches!(
            message,
            HostMessage::Hello { .. } | HostMessage::Incompatible { .. }
        );
        let mut envelope = Envelope {
            envelope_version: ENVELOPE_VERSION,
            protocol_version: if handshake {
                0
            } else {
                self.selected_version.unwrap_or(0)
            },
            session_id: self.session_id,
            model_generation,
            message_sequence: MessageSequence(self.next_host_sequence),
            reply_to,
            message,
        };
        let frame = match encode_frame(&envelope) {
            Ok(frame) => frame,
            Err(error @ LiveIpcError::FrameTooLarge { .. }) => {
                let recovery = match &envelope.message {
                    HostMessage::CompleteScene(offer) => offer.recovery.clone(),
                    _ => return Err(error),
                };
                // Complete Scene metadata grows with the object registries and
                // may exceed the control-channel cap even though all large
                // binary payloads are mapped. The immutable snapshot is the
                // equivalent bounded control message for that publication.
                envelope.message = HostMessage::SnapshotAvailable(recovery);
                encode_frame(&envelope)?
            }
            Err(error) => return Err(error),
        };
        self.adapter.send_frame(frame)
    }
}

fn validate_viewport_state(
    model_generation: ModelGeneration,
    update: &ViewportStateUpdate,
) -> Result<(), LiveIpcError> {
    if model_generation == ModelGeneration::ZERO
        || update.viewport_sequence == ViewportSequence::ZERO
        || update.convergence_gate != model_generation
        || update.physical_size.contains(&0)
        || update.internal_size.contains(&0)
        || (update.visible && !update.render_suspended && update.internal_size[1] < 720)
        || (!update.visible && !update.render_suspended)
    {
        return Err(LiveIpcError::Invalid(
            "viewport State Update has invalid generation, sequence, visibility, or resolution"
                .to_owned(),
        ));
    }
    Ok(())
}

fn validate_complete_publication(
    publication: &CompleteScenePublication,
    limits: &LiveIpcLimits,
) -> Result<(), LiveIpcError> {
    validate_lights(&publication.scene.lights)?;
    validate_environment(&publication.scene.environment)?;
    if !matches!(
        publication.scene.protocol_version,
        PROTOCOL_VERSION | crate::OPTICAL_SCENE_FORMAT_VERSION
    ) || publication.publication.model_generation == ModelGeneration::ZERO
        || publication.scene.sequence != publication.publication.model_generation.0
        || publication.scene.base_sequence != 0
        || !publication.scene.retained_groups.is_empty()
    {
        return Err(LiveIpcError::Invalid(
            "complete scene version, generation, or base is invalid".to_owned(),
        ));
    }
    if publication_digest(
        &publication.scene,
        &publication.visual_assets,
        &publication.scene_objects,
        &publication.scene_object_groups,
        &publication.interaction,
        &publication.texture_assets,
        &publication.material_bindings,
        &publication.payloads,
    )? != publication.publication.publication_sha256
    {
        return Err(LiveIpcError::Invalid(
            "complete publication digest mismatch".to_owned(),
        ));
    }
    if publication.payloads.len() > limits.max_payload_count {
        return Err(LiveIpcError::Invalid(
            "complete scene has too many payloads".to_owned(),
        ));
    }
    let mut total_bytes = 0_u64;
    let mut payloads = BTreeMap::new();
    for payload in &publication.payloads {
        validate_logical_name(&payload.logical_name)?;
        total_bytes = total_bytes
            .checked_add(payload.bytes.len() as u64)
            .ok_or_else(|| {
                LiveIpcError::Invalid("complete scene byte count overflow".to_owned())
            })?;
        if total_bytes > limits.max_payload_bytes {
            return Err(LiveIpcError::Invalid(
                "complete scene payload bytes exceed limit".to_owned(),
            ));
        }
        if payload.format_version != 1
            || payloads
                .insert(payload.logical_name.as_str(), payload)
                .is_some()
        {
            return Err(LiveIpcError::Invalid(
                "duplicate or unsupported scene payload".to_owned(),
            ));
        }
    }
    let geometry = payloads
        .get(publication.scene.geometry_file.as_str())
        .filter(|payload| payload.kind == PayloadKind::GeometryBin)
        .ok_or_else(|| {
            LiveIpcError::Invalid("complete scene geometry payload is missing".to_owned())
        })?;
    let mut expected = BTreeSet::from([publication.scene.geometry_file.as_str()]);
    let mut group_keys = BTreeSet::new();
    for group in &publication.scene.groups {
        if group.key.is_empty() || !group_keys.insert(group.key.as_str()) {
            return Err(LiveIpcError::Invalid(
                "Scene Object keys are empty or duplicated".to_owned(),
            ));
        }
        for section in &group.sections {
            let vertex_bytes = u64::from(section.vertex_count)
                .checked_mul(8 * 4)
                .and_then(|length| section.vertex_byte_offset.checked_add(length))
                .ok_or_else(|| {
                    LiveIpcError::Invalid("geometry vertex range overflow".to_owned())
                })?;
            let index_bytes = u64::from(section.index_count)
                .checked_mul(4)
                .and_then(|length| section.index_byte_offset.checked_add(length))
                .ok_or_else(|| LiveIpcError::Invalid("geometry index range overflow".to_owned()))?;
            if vertex_bytes > geometry.bytes.len() as u64
                || index_bytes > geometry.bytes.len() as u64
            {
                return Err(LiveIpcError::Invalid(
                    "geometry section exceeds payload".to_owned(),
                ));
            }
            let material = &section.material;
            if !material
                .base_color_linear
                .iter()
                .all(|value| value.is_finite())
                || ![
                    material.roughness,
                    material.specular,
                    material.metallic,
                    material.opacity,
                ]
                .iter()
                .all(|value| value.is_finite())
                || material.emissive_color_linear.is_some_and(|color| {
                    color.iter().any(|value| !value.is_finite() || *value < 0.0)
                })
                || material.optical_surface.is_some_and(|optical| {
                    publication.scene.protocol_version != crate::OPTICAL_SCENE_FORMAT_VERSION
                        || !optical.is_valid()
                        || material.alpha_mode != UnrealAlphaMode::Translucent
                        || !(material.opacity > 0.0 && material.opacity < 0.999)
                        || material.thin_translucent
                            != (optical.mode == sh3d_scene::OpticalSurfaceMode::Thin)
                })
            {
                return Err(LiveIpcError::Invalid(
                    "material contains a non-finite value".to_owned(),
                ));
            }
            for texture in material.texture_files().map(String::as_str) {
                expected.insert(texture);
                if !payloads
                    .get(texture)
                    .is_some_and(|payload| payload.kind == PayloadKind::TexturePng)
                {
                    return Err(LiveIpcError::Invalid(
                        "scene texture payload is missing".to_owned(),
                    ));
                }
            }
        }
    }
    let mut asset_ids = BTreeSet::new();
    for asset in &publication.visual_assets {
        validate_logical_name(&asset.geometry_file)?;
        if !asset_ids.insert(asset.visual_asset_id) {
            return Err(LiveIpcError::Invalid(
                "Visual Asset identities are duplicated".to_owned(),
            ));
        }
        let geometry = payloads
            .get(asset.geometry_file.as_str())
            .filter(|payload| payload.kind == PayloadKind::GeometryBin)
            .ok_or_else(|| LiveIpcError::Invalid("Visual Asset geometry is missing".to_owned()))?;
        if Sha256Digest::of(&geometry.bytes) != asset.geometry_revision
            || visual_asset_digest(
                asset.geometry_revision,
                &asset.geometry_file,
                &asset.sections,
            )? != asset.visual_asset_id
        {
            return Err(LiveIpcError::Invalid(
                "Visual Asset content identity mismatch".to_owned(),
            ));
        }
        expected.insert(asset.geometry_file.as_str());
        validate_asset_sections(asset, geometry)?;
    }
    let mut object_ids = BTreeSet::new();
    for object in &publication.scene_objects {
        validate_scene_object(object)?;
        if !object_ids.insert(object.scene_object_id.as_str()) {
            return Err(LiveIpcError::Invalid(
                "local Scene Object identities are duplicated".to_owned(),
            ));
        }
        if !asset_ids.contains(&object.visual_asset_id) {
            return Err(LiveIpcError::Invalid(
                "local Scene Object references an unknown Visual Asset".to_owned(),
            ));
        }
    }
    let mut texture_ids = BTreeSet::new();
    for texture in &publication.texture_assets {
        validate_logical_name(&texture.texture_file)?;
        let payload = payloads
            .get(texture.texture_file.as_str())
            .filter(|payload| payload.kind == PayloadKind::TexturePng)
            .ok_or_else(|| {
                LiveIpcError::Invalid("Texture Visual Asset payload is missing".to_owned())
            })?;
        let revision = Sha256Digest::of(&payload.bytes);
        if revision != texture.texture_revision
            || revision != texture.texture_asset_id
            || !texture_ids.insert(texture.texture_asset_id)
        {
            return Err(LiveIpcError::Invalid(
                "Texture Visual Asset content identity mismatch".to_owned(),
            ));
        }
        expected.insert(texture.texture_file.as_str());
    }
    let objects = publication
        .scene_objects
        .iter()
        .map(|object| (object.scene_object_id.as_str(), object))
        .collect::<BTreeMap<_, _>>();
    let assets = publication
        .visual_assets
        .iter()
        .map(|asset| (asset.visual_asset_id, asset))
        .collect::<BTreeMap<_, _>>();
    let mut binding_ids = BTreeSet::new();
    for binding in &publication.material_bindings {
        let object = objects
            .get(binding.scene_object_id.as_str())
            .ok_or_else(|| {
                LiveIpcError::Invalid(
                    "Material Binding references an unknown Scene Object".to_owned(),
                )
            })?;
        let asset = assets
            .get(&object.visual_asset_id)
            .expect("Scene Object assets were validated");
        let section = asset
            .sections
            .get(binding.section_index as usize)
            .ok_or_else(|| {
                LiveIpcError::Invalid("Material Binding references an unknown section".to_owned())
            })?;
        if binding.material_binding_id
            != material_binding_digest(&binding.scene_object_id, binding.section_index)
            || binding.family != section.family
            || !valid_optics(
                publication.scene.protocol_version,
                binding.family,
                &binding.state,
            )
            || !binding_ids.insert(binding.material_binding_id)
            || !binding
                .state
                .base_color_linear
                .iter()
                .all(|value| value.is_finite())
            || ![
                binding.state.roughness,
                binding.state.specular,
                binding.state.metallic,
                binding.state.opacity,
            ]
            .iter()
            .all(|value| value.is_finite())
            || binding.state.opacity < 0.0
            || binding.state.opacity > 1.0
            || binding
                .state
                .emissive_color_linear
                .is_some_and(|color| color.iter().any(|value| !value.is_finite() || *value < 0.0))
            || (binding.family.thin_translucent
                && (binding.family.alpha_mode != UnrealAlphaMode::Translucent
                    || binding.state.opacity <= 0.0
                    || binding.state.opacity >= 0.999))
            || (matches!(
                binding.family.alpha_mode,
                UnrealAlphaMode::Opaque | UnrealAlphaMode::Masked
            ) && binding.state.opacity < 0.999)
            || binding
                .state
                .technical_texture_asset_ids
                .values()
                .any(|id| !texture_ids.contains(id))
            || binding
                .state
                .texture_asset_id
                .is_some_and(|id| !texture_ids.contains(&id))
        {
            return Err(LiveIpcError::Invalid(
                "Material Binding is invalid".to_owned(),
            ));
        }
    }
    let expected_binding_ids = publication
        .scene_objects
        .iter()
        .flat_map(|object| {
            assets
                .get(&object.visual_asset_id)
                .into_iter()
                .flat_map(move |asset| {
                    (0..asset.sections.len()).map(move |section_index| {
                        material_binding_digest(&object.scene_object_id, section_index as u32)
                    })
                })
        })
        .collect::<BTreeSet<_>>();
    if binding_ids != expected_binding_ids {
        return Err(LiveIpcError::Invalid(
            "Material Binding set does not cover every Scene Object slot".to_owned(),
        ));
    }
    let mut group_ids = BTreeSet::new();
    for group in &publication.scene_object_groups {
        if group.scene_object_id.is_empty()
            || object_ids.contains(group.scene_object_id.as_str())
            || !group_ids.insert(group.scene_object_id.as_str())
        {
            return Err(LiveIpcError::Invalid(
                "local Scene Object group identities are empty or duplicated".to_owned(),
            ));
        }
    }
    for group in &publication.scene_object_groups {
        if group
            .parent_scene_object_id
            .as_deref()
            .is_some_and(|parent| !group_ids.contains(parent))
            || group.child_scene_object_ids.iter().any(|child| {
                !object_ids.contains(child.as_str()) && !group_ids.contains(child.as_str())
            })
        {
            return Err(LiveIpcError::Invalid(
                "local Scene Object hierarchy references an unknown identity".to_owned(),
            ));
        }
    }
    if publication
        .interaction
        .hovered_scene_object_id
        .as_deref()
        .is_some_and(|id| !object_ids.contains(id))
        || publication
            .interaction
            .highlighted_scene_object_ids
            .iter()
            .any(|id| !object_ids.contains(id.as_str()))
        || publication
            .interaction
            .selected_scene_object_ids
            .iter()
            .any(|id| !object_ids.contains(id.as_str()) && !group_ids.contains(id.as_str()))
    {
        return Err(LiveIpcError::Invalid(
            "interaction references an unknown local Scene Object".to_owned(),
        ));
    }
    if payloads.keys().copied().collect::<BTreeSet<_>>() != expected {
        return Err(LiveIpcError::Invalid(
            "complete scene contains unreferenced payloads".to_owned(),
        ));
    }
    let environment = &publication.scene.environment;
    if !environment
        .ground_color_linear
        .iter()
        .chain(environment.sky_color_linear.iter())
        .chain(environment.light_color_linear.iter())
        .all(|value| value.is_finite())
        || !environment.walls_alpha.is_finite()
    {
        return Err(LiveIpcError::Invalid(
            "environment contains a non-finite value".to_owned(),
        ));
    }
    for light in &publication.scene.lights {
        let finite = light
            .color_linear
            .iter()
            .chain(light.position_cm.iter().flatten())
            .chain(light.direction.iter().flatten())
            .all(|value| value.is_finite())
            && light.source_radius_cm.is_none_or(f32::is_finite)
            && light.attenuation_radius_cm.is_none_or(f32::is_finite);
        if !finite {
            return Err(LiveIpcError::Invalid(
                "light contains a non-finite value".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_lights(lights: &[crate::UnrealLight]) -> Result<(), LiveIpcError> {
    let mut ids = BTreeSet::new();
    for light in lights {
        if light.light_id.is_empty()
            || light.light_id.trim() != light.light_id
            || !ids.insert(light.light_id.as_str())
            || light.kind.is_empty()
            || !light.color_linear.iter().all(|value| value.is_finite())
            || !light.intensity.is_finite()
            || light.intensity < 0.0
            || !light
                .position_cm
                .iter()
                .flatten()
                .all(|value| value.is_finite())
            || !light
                .direction
                .iter()
                .flatten()
                .all(|value| value.is_finite())
            || !light
                .source_radius_cm
                .is_none_or(|value| value.is_finite() && value >= 0.0)
            || !light
                .attenuation_radius_cm
                .is_none_or(|value| value.is_finite() && (1.0..=1.0e7).contains(&value))
            || match light.kind.as_str() {
                "point" => light.position_cm.is_none(),
                "directional" => light.direction.is_none(),
                "ambient" => false,
                _ => true,
            }
        {
            return Err(LiveIpcError::Invalid(
                "light identity or parameters are invalid".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_environment(environment: &crate::UnrealEnvironment) -> Result<(), LiveIpcError> {
    if let Some(sky) = &environment.realistic_sky {
        sky.validate().map_err(LiveIpcError::Invalid)?;
    }
    sh3d_core::validate_surroundings_vegetation_instances(
        &environment.surroundings_vegetation_instances,
    )
    .map_err(LiveIpcError::Invalid)?;
    if environment.drawing_mode.is_empty()
        || !environment
            .ground_color_linear
            .iter()
            .chain(environment.sky_color_linear.iter())
            .chain(environment.light_color_linear.iter())
            .all(|value| value.is_finite())
        || !environment.walls_alpha.is_finite()
        || !(0.0..=1.0).contains(&environment.walls_alpha)
    {
        return Err(LiveIpcError::Invalid(
            "environment contains invalid settings".to_owned(),
        ));
    }
    Ok(())
}

fn validate_asset_sections(
    asset: &VisualAsset,
    geometry: &ImmutablePayload,
) -> Result<(), LiveIpcError> {
    for section in &asset.sections {
        let vertex_end = u64::from(section.vertex_count)
            .checked_mul(8 * 4)
            .and_then(|length| section.vertex_byte_offset.checked_add(length))
            .ok_or_else(|| LiveIpcError::Invalid("geometry vertex range overflow".to_owned()))?;
        let index_end = u64::from(section.index_count)
            .checked_mul(4)
            .and_then(|length| section.index_byte_offset.checked_add(length))
            .ok_or_else(|| LiveIpcError::Invalid("geometry index range overflow".to_owned()))?;
        if vertex_end > geometry.bytes.len() as u64 || index_end > geometry.bytes.len() as u64 {
            return Err(LiveIpcError::Invalid(
                "Visual Asset section exceeds geometry payload".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_scene_object(object: &SceneObject) -> Result<(), LiveIpcError> {
    if object.scene_object_id.is_empty() || object.scene_object_id.trim() != object.scene_object_id
    {
        return Err(LiveIpcError::Invalid(
            "local Scene Object identity is empty or padded".to_owned(),
        ));
    }
    let transform = object.transform;
    if !transform
        .translation_cm
        .iter()
        .chain(transform.rotation_xyzw.iter())
        .chain(transform.scale.iter())
        .all(|value| value.is_finite())
        || transform
            .scale
            .iter()
            .any(|value| value.abs() <= f32::EPSILON)
    {
        return Err(LiveIpcError::Invalid(
            "local Scene Object transform is invalid".to_owned(),
        ));
    }
    let quaternion_length = transform
        .rotation_xyzw
        .iter()
        .map(|value| value * value)
        .sum::<f32>();
    if (quaternion_length - 1.0).abs() > 0.001 {
        return Err(LiveIpcError::Invalid(
            "local Scene Object rotation is not normalized".to_owned(),
        ));
    }
    Ok(())
}

fn validate_camera_state(update: &CameraStateUpdate) -> Result<(), LiveIpcError> {
    if !update
        .projection_offset
        .iter()
        .all(|value| value.is_finite())
    {
        return Err(LiveIpcError::Invalid(
            "camera projection offset must be finite".to_owned(),
        ));
    }
    if update.camera_sequence == CameraSequence::ZERO {
        return Err(LiveIpcError::Invalid(
            "camera sequence zero is invalid".to_owned(),
        ));
    }
    validate_camera_vectors(
        update.position_cm,
        update.forward,
        update.up,
        update.horizontal_field_of_view_degrees,
    )?;
    if let Some(sun) = update.sun
        && (!sun
            .direction
            .iter()
            .chain(sun.color_linear.iter())
            .all(|value| value.is_finite())
            || vector_length_squared(sun.direction) <= f32::EPSILON)
    {
        return Err(LiveIpcError::Invalid(
            "camera sun state is invalid".to_owned(),
        ));
    }
    Ok(())
}

fn validate_camera_feedback(feedback: &CameraFeedback) -> Result<(), LiveIpcError> {
    if feedback.feedback_sequence == CameraSequence::ZERO {
        return Err(LiveIpcError::Invalid(
            "camera feedback sequence zero is invalid".to_owned(),
        ));
    }
    validate_camera_vectors(
        feedback.position_cm,
        feedback.forward,
        feedback.up,
        feedback.horizontal_field_of_view_degrees,
    )
}

fn validate_camera_vectors(
    position: [f32; 3],
    forward: [f32; 3],
    up: [f32; 3],
    horizontal_field_of_view_degrees: f32,
) -> Result<(), LiveIpcError> {
    if !position
        .iter()
        .chain(forward.iter())
        .chain(up.iter())
        .all(|value| value.is_finite())
        || !horizontal_field_of_view_degrees.is_finite()
        || !(1.0..179.0).contains(&horizontal_field_of_view_degrees)
        || vector_length_squared(forward) <= f32::EPSILON
        || vector_length_squared(up) <= f32::EPSILON
    {
        return Err(LiveIpcError::Invalid(
            "camera pose or lens is invalid".to_owned(),
        ));
    }
    let dot = forward[0] * up[0] + forward[1] * up[1] + forward[2] * up[2];
    let normalized_dot =
        dot.abs() / (vector_length_squared(forward).sqrt() * vector_length_squared(up).sqrt());
    if normalized_dot > 0.999 {
        return Err(LiveIpcError::Invalid(
            "camera forward and up vectors are collinear".to_owned(),
        ));
    }
    Ok(())
}

fn vector_length_squared(vector: [f32; 3]) -> f32 {
    vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]
}

fn validate_logical_name(name: &str) -> Result<(), LiveIpcError> {
    if name.is_empty()
        || Path::new(name).components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(LiveIpcError::Invalid(
            "unsafe payload logical name".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImmutableSnapshotManifest {
    snapshot_format_version: u16,
    publication: PublicationIdentity,
    scene_format_version: u32,
    scene: UnrealSceneSnapshot,
    visual_assets: Vec<VisualAsset>,
    scene_objects: Vec<SceneObject>,
    scene_object_groups: Vec<SceneObjectGroup>,
    interaction: SceneInteractionState,
    texture_assets: Vec<TextureVisualAsset>,
    material_bindings: Vec<MaterialBinding>,
    payloads: Vec<SnapshotPayloadRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotPayloadRef {
    logical_name: String,
    kind: PayloadKind,
    payload_format_version: u16,
    file_name: String,
    payload_length: u64,
    payload_sha256: Sha256Digest,
}

pub fn write_immutable_snapshot(
    root: &Path,
    publication: &CompleteScenePublication,
) -> Result<FileSnapshotRef, LiveIpcError> {
    validate_complete_publication(publication, &LiveIpcLimits::default())?;
    fs::create_dir_all(root)?;
    let mut refs = Vec::with_capacity(publication.payloads.len());
    for payload in &publication.payloads {
        let digest = Sha256Digest::of(&payload.bytes);
        let extension = match payload.kind {
            PayloadKind::GeometryBin => "bin",
            PayloadKind::TexturePng => "png",
        };
        let file_name = format!("payload-{digest}.{extension}");
        write_immutable_file(&root.join(&file_name), &payload.bytes)?;
        refs.push(SnapshotPayloadRef {
            logical_name: payload.logical_name.clone(),
            kind: payload.kind,
            payload_format_version: payload.format_version,
            file_name,
            payload_length: payload.bytes.len() as u64,
            payload_sha256: digest,
        });
    }
    refs.sort_by(|left, right| left.logical_name.cmp(&right.logical_name));
    let manifest = ImmutableSnapshotManifest {
        snapshot_format_version: FILE_SNAPSHOT_VERSION,
        publication: publication.publication.clone(),
        scene_format_version: publication.scene.protocol_version,
        scene: publication.scene.clone(),
        visual_assets: publication.visual_assets.clone(),
        scene_objects: publication.scene_objects.clone(),
        scene_object_groups: publication.scene_object_groups.clone(),
        interaction: publication.interaction.clone(),
        texture_assets: publication.texture_assets.clone(),
        material_bindings: publication.material_bindings.clone(),
        payloads: refs,
    };
    let bytes = serde_json::to_vec(&manifest)?;
    let manifest_sha256 = Sha256Digest::of(&bytes);
    let manifest_name = format!(
        "snapshot-{}-{}.json",
        publication.publication.model_generation, publication.publication.publication_sha256
    );
    write_immutable_file(&root.join(&manifest_name), &bytes)?;
    Ok(FileSnapshotRef {
        snapshot_format_version: FILE_SNAPSHOT_VERSION,
        publication: publication.publication.clone(),
        manifest_name,
        manifest_length: bytes.len() as u64,
        manifest_sha256,
    })
}

pub fn read_immutable_snapshot(
    root: &Path,
    reference: &FileSnapshotRef,
) -> Result<CompleteScenePublication, LiveIpcError> {
    if reference.snapshot_format_version != FILE_SNAPSHOT_VERSION {
        return Err(LiveIpcError::Invalid(
            "unsupported file snapshot version".to_owned(),
        ));
    }
    let manifest_path = safe_snapshot_path(root, &reference.manifest_name)?;
    let bytes = fs::read(manifest_path)?;
    if bytes.len() as u64 != reference.manifest_length
        || Sha256Digest::of(&bytes) != reference.manifest_sha256
    {
        return Err(LiveIpcError::Invalid(
            "file snapshot manifest mismatch".to_owned(),
        ));
    }
    let manifest: ImmutableSnapshotManifest = serde_json::from_slice(&bytes)?;
    if manifest.snapshot_format_version != FILE_SNAPSHOT_VERSION
        || !matches!(
            manifest.scene_format_version,
            PROTOCOL_VERSION | crate::OPTICAL_SCENE_FORMAT_VERSION
        )
        || manifest.scene_format_version != manifest.scene.protocol_version
        || manifest.publication != reference.publication
    {
        return Err(LiveIpcError::Invalid(
            "file snapshot identity mismatch".to_owned(),
        ));
    }
    let mut payloads = Vec::with_capacity(manifest.payloads.len());
    for payload in manifest.payloads {
        let path = safe_snapshot_path(root, &payload.file_name)?;
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != payload.payload_length
            || Sha256Digest::of(&bytes) != payload.payload_sha256
        {
            return Err(LiveIpcError::Invalid(
                "file snapshot payload mismatch".to_owned(),
            ));
        }
        payloads.push(ImmutablePayload {
            logical_name: payload.logical_name,
            kind: payload.kind,
            format_version: payload.payload_format_version,
            bytes: bytes.into(),
        });
    }
    let publication = CompleteScenePublication {
        publication: manifest.publication,
        scene: manifest.scene,
        visual_assets: manifest.visual_assets,
        scene_objects: manifest.scene_objects,
        scene_object_groups: manifest.scene_object_groups,
        interaction: manifest.interaction,
        texture_assets: manifest.texture_assets,
        material_bindings: manifest.material_bindings,
        payloads,
    };
    validate_complete_publication(&publication, &LiveIpcLimits::default())?;
    Ok(publication)
}

fn safe_snapshot_path(root: &Path, name: &str) -> Result<PathBuf, LiveIpcError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || Path::new(name).components().count() != 1
        || !matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err(LiveIpcError::Invalid("unsafe snapshot filename".to_owned()));
    }
    let root = root.canonicalize()?;
    let path = root.join(name);
    let resolved = path.canonicalize()?;
    if !resolved.starts_with(&root) {
        return Err(LiveIpcError::Invalid(
            "snapshot file escapes its root".to_owned(),
        ));
    }
    Ok(resolved)
}

fn write_immutable_file(path: &Path, bytes: &[u8]) -> Result<(), LiveIpcError> {
    if path.exists() {
        let existing = fs::read(path)?;
        if existing == bytes {
            return Ok(());
        }
        return Err(LiveIpcError::Invalid(format!(
            "immutable snapshot file changed: {}",
            path.display()
        )));
    }
    let temporary = path.with_extension(format!(
        "{}.next-{}",
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("tmp"),
        MappingId::random()
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    Ok(())
}

#[derive(Default)]
struct InMemoryState {
    host_events: VecDeque<LiveIpcAdapterEvent>,
    viewer_frames: VecDeque<Vec<u8>>,
    mappings: BTreeMap<MappingId, Vec<u8>>,
}

pub struct InMemoryLiveIpcAdapter {
    state: Arc<Mutex<InMemoryState>>,
}

#[derive(Clone)]
pub struct InMemoryLiveIpcPeer {
    session_id: SessionId,
    state: Arc<Mutex<InMemoryState>>,
    next_sequence: Arc<Mutex<u64>>,
}

impl InMemoryLiveIpcAdapter {
    #[must_use]
    pub fn pair(session_id: SessionId) -> (Self, InMemoryLiveIpcPeer) {
        let state = Arc::new(Mutex::new(InMemoryState::default()));
        (
            Self {
                state: Arc::clone(&state),
            },
            InMemoryLiveIpcPeer {
                session_id,
                state,
                next_sequence: Arc::new(Mutex::new(0)),
            },
        )
    }
}

impl LiveIpcAdapter for InMemoryLiveIpcAdapter {
    fn try_next_event(&mut self) -> Result<Option<LiveIpcAdapterEvent>, LiveIpcError> {
        Ok(self.state.lock().unwrap().host_events.pop_front())
    }

    fn send_frame(&mut self, frame: Vec<u8>) -> Result<(), LiveIpcError> {
        self.state.lock().unwrap().viewer_frames.push_back(frame);
        Ok(())
    }

    fn publish_mapping(
        &mut self,
        mapping_id: MappingId,
        bytes: &[u8],
    ) -> Result<String, LiveIpcError> {
        self.state
            .lock()
            .unwrap()
            .mappings
            .insert(mapping_id, bytes.to_vec());
        Ok(format!("memory:{mapping_id}"))
    }

    fn release_mapping(&mut self, mapping_id: MappingId) {
        self.state.lock().unwrap().mappings.remove(&mapping_id);
    }

    fn disconnect(&mut self) {}
}

impl InMemoryLiveIpcPeer {
    pub fn connect(&self) {
        let mut state = self.state.lock().unwrap();
        state.host_events.push_back(LiveIpcAdapterEvent::Connected);
    }

    pub fn disconnect(&self) {
        self.state
            .lock()
            .unwrap()
            .host_events
            .push_back(LiveIpcAdapterEvent::Disconnected);
    }

    pub fn receive(&self) -> Result<Option<Envelope<HostMessage>>, LiveIpcError> {
        self.state
            .lock()
            .unwrap()
            .viewer_frames
            .pop_front()
            .map(|frame| decode_frame(&frame))
            .transpose()
    }

    pub fn send(
        &self,
        protocol_version: u16,
        model_generation: ModelGeneration,
        message: ViewerMessage,
    ) -> Result<(), LiveIpcError> {
        let mut sequence = self.next_sequence.lock().unwrap();
        *sequence = sequence.wrapping_add(1).max(1);
        let envelope = Envelope {
            envelope_version: ENVELOPE_VERSION,
            protocol_version,
            session_id: self.session_id,
            model_generation,
            message_sequence: MessageSequence(*sequence),
            reply_to: None,
            message,
        };
        self.state
            .lock()
            .unwrap()
            .host_events
            .push_back(LiveIpcAdapterEvent::Frame(encode_frame(&envelope)?));
        Ok(())
    }

    pub fn mapping(&self, reference: &MappedPayloadRef) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .mappings
            .get(&reference.mapping_id)
            .cloned()
    }

    #[must_use]
    pub fn mapping_count(&self) -> usize {
        self.state.lock().unwrap().mappings.len()
    }

    pub fn corrupt_mapping(&self, mapping_id: MappingId, offset: usize) {
        if let Some(mapping) = self.state.lock().unwrap().mappings.get_mut(&mapping_id)
            && let Some(byte) = mapping.get_mut(offset)
        {
            *byte ^= 0xff;
        }
    }

    pub fn truncate_mapping(&self, mapping_id: MappingId, length: usize) {
        if let Some(mapping) = self.state.lock().unwrap().mappings.get_mut(&mapping_id) {
            mapping.truncate(length);
        }
    }
}

#[cfg(windows)]
struct WindowsOverlapped {
    value: Box<windows_sys::Win32::System::IO::OVERLAPPED>,
    event: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl WindowsOverlapped {
    fn new() -> Result<Self, LiveIpcError> {
        use std::ptr;
        use windows_sys::Win32::System::Threading::CreateEventW;

        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let mut value = Box::new(windows_sys::Win32::System::IO::OVERLAPPED::default());
        value.hEvent = event;
        Ok(Self { value, event })
    }
}

#[cfg(windows)]
impl Drop for WindowsOverlapped {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.event);
        }
    }
}

#[cfg(windows)]
struct PendingWindowsRead {
    operation: WindowsOverlapped,
    buffer: Box<[u8]>,
}

#[cfg(windows)]
struct PendingWindowsWrite {
    operation: WindowsOverlapped,
    bytes: Vec<u8>,
}

#[cfg(windows)]
struct WindowsMapping(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WindowsMapping {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Windows named-pipe and pagefile-mapping adapter used by the packaged viewer.
///
/// All pipe operations are overlapped and are advanced by `try_next_event`, so
/// opening the host never blocks while the viewer process is starting.
#[cfg(windows)]
pub struct WindowsLiveIpcAdapter {
    session_id: SessionId,
    pipe: windows_sys::Win32::Foundation::HANDLE,
    connecting: Option<WindowsOverlapped>,
    connected: bool,
    read: Option<PendingWindowsRead>,
    write: Option<PendingWindowsWrite>,
    outgoing: VecDeque<Vec<u8>>,
    incoming: VecDeque<LiveIpcAdapterEvent>,
    accumulator: FrameAccumulator,
    mappings: BTreeMap<MappingId, WindowsMapping>,
}

// Handles and their overlapped buffers are owned by the adapter and are only
// touched through `&mut self`; moving that ownership to a bridge worker is safe.
#[cfg(windows)]
unsafe impl Send for WindowsLiveIpcAdapter {}

#[cfg(windows)]
impl WindowsLiveIpcAdapter {
    pub fn new(session_id: SessionId) -> Result<Self, LiveIpcError> {
        use std::ptr;
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX},
            System::Pipes::{
                CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
                PIPE_WAIT,
            },
        };

        let pipe_name = wide(&format!(r"\\.\pipe\SweetHome3D.LiveViewport.{session_id}"));
        // A null SECURITY_ATTRIBUTES uses the creator token's default DACL.
        // Together with local-only pipe mode this restricts the endpoint to
        // the launching user's security context without broad world access.
        let pipe = unsafe {
            CreateNamedPipeW(
                pipe_name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        let mut adapter = Self {
            session_id,
            pipe,
            connecting: None,
            connected: false,
            read: None,
            write: None,
            outgoing: VecDeque::new(),
            incoming: VecDeque::new(),
            accumulator: FrameAccumulator::default(),
            mappings: BTreeMap::new(),
        };
        if let Err(error) = adapter.begin_connect() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(pipe);
            }
            return Err(error);
        }
        Ok(adapter)
    }

    #[must_use]
    pub fn pipe_name(&self) -> String {
        format!(r"\\.\pipe\SweetHome3D.LiveViewport.{}", self.session_id)
    }

    fn begin_connect(&mut self) -> Result<(), LiveIpcError> {
        use windows_sys::Win32::{
            Foundation::{ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError},
            System::Pipes::ConnectNamedPipe,
        };

        let mut operation = WindowsOverlapped::new()?;
        let connected = unsafe { ConnectNamedPipe(self.pipe, operation.value.as_mut()) };
        if connected != 0 {
            self.connected = true;
            self.incoming.push_back(LiveIpcAdapterEvent::Connected);
            return Ok(());
        }
        match unsafe { GetLastError() } {
            ERROR_IO_PENDING => {
                self.connecting = Some(operation);
                Ok(())
            }
            ERROR_PIPE_CONNECTED => {
                self.connected = true;
                self.incoming.push_back(LiveIpcAdapterEvent::Connected);
                Ok(())
            }
            _ => Err(io::Error::last_os_error().into()),
        }
    }

    fn pump(&mut self) -> Result<(), LiveIpcError> {
        if let Some(operation) = self.connecting.take() {
            match overlapped_result(self.pipe, &operation)? {
                None => self.connecting = Some(operation),
                Some(_) => {
                    self.connected = true;
                    self.incoming.push_back(LiveIpcAdapterEvent::Connected);
                }
            }
        }
        if !self.connected {
            return Ok(());
        }

        if let Some(read) = self.read.take() {
            match overlapped_result(self.pipe, &read.operation) {
                Ok(None) => self.read = Some(read),
                Ok(Some(0)) => {
                    self.reset_connection()?;
                    return Ok(());
                }
                Ok(Some(length)) => {
                    for frame in self.accumulator.push(&read.buffer[..length as usize])? {
                        self.incoming.push_back(LiveIpcAdapterEvent::Frame(frame));
                    }
                }
                Err(error) if broken_pipe(&error) => {
                    self.reset_connection()?;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
        if self.read.is_none() && self.connected {
            self.start_read()?;
        }

        if let Some(write) = self.write.take() {
            match overlapped_result(self.pipe, &write.operation) {
                Ok(None) => self.write = Some(write),
                Ok(Some(length)) if length as usize == write.bytes.len() => {}
                Ok(Some(_)) => {
                    return Err(LiveIpcError::Adapter(
                        "named-pipe write completed partially".to_owned(),
                    ));
                }
                Err(error) if broken_pipe(&error) => {
                    self.outgoing.push_front(write.bytes);
                    self.reset_connection()?;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
        if self.write.is_none()
            && self.connected
            && let Some(bytes) = self.outgoing.pop_front()
        {
            self.start_write(bytes)?;
        }
        Ok(())
    }

    fn start_read(&mut self) -> Result<(), LiveIpcError> {
        use std::ptr;
        use windows_sys::Win32::{
            Foundation::{ERROR_IO_PENDING, GetLastError},
            Storage::FileSystem::ReadFile,
        };

        let mut read = PendingWindowsRead {
            operation: WindowsOverlapped::new()?,
            buffer: vec![0_u8; 64 * 1024].into_boxed_slice(),
        };
        let started = unsafe {
            ReadFile(
                self.pipe,
                read.buffer.as_mut_ptr(),
                read.buffer.len() as u32,
                ptr::null_mut(),
                read.operation.value.as_mut(),
            )
        };
        if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
            let error = io::Error::last_os_error();
            if broken_pipe(&LiveIpcError::Io(io::Error::from_raw_os_error(
                error.raw_os_error().unwrap_or_default(),
            ))) {
                return self.reset_connection();
            }
            return Err(error.into());
        }
        self.read = Some(read);
        Ok(())
    }

    fn start_write(&mut self, bytes: Vec<u8>) -> Result<(), LiveIpcError> {
        use std::ptr;
        use windows_sys::Win32::{
            Foundation::{ERROR_IO_PENDING, GetLastError},
            Storage::FileSystem::WriteFile,
        };

        let mut write = PendingWindowsWrite {
            operation: WindowsOverlapped::new()?,
            bytes,
        };
        let started = unsafe {
            WriteFile(
                self.pipe,
                write.bytes.as_ptr(),
                write.bytes.len() as u32,
                ptr::null_mut(),
                write.operation.value.as_mut(),
            )
        };
        if started == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
            let error = io::Error::last_os_error();
            self.outgoing.push_front(write.bytes);
            if matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(109 | 232)
            ) {
                return self.reset_connection();
            }
            return Err(error.into());
        }
        self.write = Some(write);
        Ok(())
    }

    fn reset_connection(&mut self) -> Result<(), LiveIpcError> {
        use windows_sys::Win32::System::Pipes::DisconnectNamedPipe;

        self.cancel_pending_io();
        unsafe {
            DisconnectNamedPipe(self.pipe);
        }
        let was_connected = self.connected;
        self.connected = false;
        self.connecting = None;
        self.read = None;
        // Wire frames belong to the negotiated connection that encoded them.
        // Replaying one ahead of the next Hello would make a restarted viewer
        // see a versioned message before protocol selection. LiveSceneBridge
        // retains canonical scene, camera, and viewport state and republishes
        // it after the new connection negotiates.
        self.write = None;
        self.outgoing.clear();
        self.accumulator = FrameAccumulator::default();
        if was_connected {
            self.incoming.push_back(LiveIpcAdapterEvent::Disconnected);
        }
        self.begin_connect()
    }

    fn cancel_pending_io(&self) {
        use std::ptr;
        use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult};

        unsafe {
            CancelIoEx(self.pipe, ptr::null());
        }
        let operations = self
            .connecting
            .iter()
            .map(|operation| operation.value.as_ref())
            .chain(self.read.iter().map(|read| read.operation.value.as_ref()))
            .chain(
                self.write
                    .iter()
                    .map(|write| write.operation.value.as_ref()),
            );
        for operation in operations {
            let mut transferred = 0_u32;
            // Cancellation is asynchronous. Waiting here is what makes it safe
            // to release the OVERLAPPED structure and its read/write buffer.
            unsafe {
                GetOverlappedResult(self.pipe, operation, &mut transferred, 1);
            }
        }
    }
}

#[cfg(windows)]
impl LiveIpcAdapter for WindowsLiveIpcAdapter {
    fn try_next_event(&mut self) -> Result<Option<LiveIpcAdapterEvent>, LiveIpcError> {
        if let Some(event) = self.incoming.pop_front() {
            return Ok(Some(event));
        }
        self.pump()?;
        Ok(self.incoming.pop_front())
    }

    fn send_frame(&mut self, frame: Vec<u8>) -> Result<(), LiveIpcError> {
        if frame.len() > MAX_CONTROL_FRAME_BYTES + 4 {
            return Err(LiveIpcError::FrameTooLarge {
                actual: frame.len() - 4,
                limit: MAX_CONTROL_FRAME_BYTES,
            });
        }
        self.outgoing.push_back(frame);
        self.pump()
    }

    fn publish_mapping(
        &mut self,
        mapping_id: MappingId,
        bytes: &[u8],
    ) -> Result<String, LiveIpcError> {
        use std::{ptr, slice};
        use windows_sys::Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
            System::Memory::{
                CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
            },
        };

        if bytes.is_empty() {
            return Err(LiveIpcError::Invalid(
                "cannot publish an empty mapping".to_owned(),
            ));
        }
        let name = format!(
            r"Local\SweetHome3D.LiveViewport.{}.{}",
            self.session_id, mapping_id
        );
        let wide_name = wide(&name);
        let length = bytes.len() as u64;
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE,
                (length >> 32) as u32,
                length as u32,
                wide_name.as_ptr(),
            )
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            return Err(LiveIpcError::Adapter(
                "mapping identity already exists".to_owned(),
            ));
        }
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, bytes.len()) };
        if view.Value.is_null() {
            let error = io::Error::last_os_error();
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(handle);
            }
            return Err(error.into());
        }
        unsafe {
            slice::from_raw_parts_mut(view.Value.cast::<u8>(), bytes.len()).copy_from_slice(bytes);
            UnmapViewOfFile(view);
        }
        self.mappings.insert(mapping_id, WindowsMapping(handle));
        Ok(name)
    }

    fn release_mapping(&mut self, mapping_id: MappingId) {
        self.mappings.remove(&mapping_id);
    }

    fn disconnect(&mut self) {
        let _ = self.reset_connection();
    }
}

#[cfg(windows)]
impl Drop for WindowsLiveIpcAdapter {
    fn drop(&mut self) {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Pipes::DisconnectNamedPipe};

        self.cancel_pending_io();
        unsafe {
            DisconnectNamedPipe(self.pipe);
            CloseHandle(self.pipe);
        }
    }
}

#[cfg(windows)]
fn overlapped_result(
    handle: windows_sys::Win32::Foundation::HANDLE,
    operation: &WindowsOverlapped,
) -> Result<Option<u32>, LiveIpcError> {
    use windows_sys::Win32::{
        Foundation::{ERROR_IO_INCOMPLETE, GetLastError},
        System::IO::GetOverlappedResult,
    };

    let mut transferred = 0_u32;
    let complete =
        unsafe { GetOverlappedResult(handle, operation.value.as_ref(), &mut transferred, 0) };
    if complete != 0 {
        return Ok(Some(transferred));
    }
    if unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
        Ok(None)
    } else {
        Err(io::Error::last_os_error().into())
    }
}

#[cfg(windows)]
fn broken_pipe(error: &LiveIpcError) -> bool {
    matches!(
        error,
        LiveIpcError::Io(error)
            if matches!(error.raw_os_error().map(|code| code as u32), Some(109 | 232))
    )
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        UnrealAlphaMode, UnrealEnvironment, UnrealMaterial, UnrealMeshGroup, UnrealMeshSection,
        UnrealRenderingFeatures,
    };

    fn test_light(id: &str, color_linear: [f32; 3]) -> crate::UnrealLight {
        crate::UnrealLight {
            light_id: id.to_owned(),
            kind: "point".to_owned(),
            owner_id: Some("owner".to_owned()),
            visible: true,
            intensity: 1.0,
            color_linear,
            position_cm: Some([0.0; 3]),
            direction: None,
            source_radius_cm: Some(5.0),
            attenuation_radius_cm: Some(1_000.0),
        }
    }

    #[test]
    fn live_material_preserves_packed_channels_and_detail_asset_ids() {
        let mut draft = publication(1);
        let material = &mut draft.scene.groups[0].sections[0].material;
        material.normal_texture_file = Some("normal.png".into());
        material.roughness_texture_file = Some("arm.png".into());
        material.metallic_texture_file = Some("arm.png".into());
        material.metallic_roughness_packed = true;
        let textures = ["normal.png", "arm.png"].map(|name| {
            let id = Sha256Digest::of(name.as_bytes());
            TextureVisualAsset {
                texture_asset_id: id,
                texture_file: name.into(),
                texture_revision: id,
            }
        });
        let bindings =
            project_material_bindings("wall", &draft.scene.groups[0].sections, &textures).unwrap();
        let state = &bindings[0].state;
        assert!(state.metallic_roughness_packed);
        assert_eq!(
            state.technical_texture_asset_ids["normal"],
            textures[0].texture_asset_id
        );
        assert_eq!(
            state.technical_texture_asset_ids["roughness"],
            state.technical_texture_asset_ids["metallic"]
        );
        let roundtrip: MaterialState =
            serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap();
        assert_eq!(&roundtrip, state);
        assert!(
            project_material_bindings("wall", &draft.scene.groups[0].sections, &textures[1..])
                .is_err()
        );
    }

    #[test]
    fn typed_emissive_texture_survives_complete_update_and_recovery() {
        let mut initial = local_publication(1);
        let legacy_binding_id = initial.material_bindings[0].material_binding_id;
        let legacy_visual_id = initial.visual_assets[0].visual_asset_id;
        let mut sections = initial.scene.groups[0].sections.clone();
        sections[0].material.emissive_texture_file = Some("warm-light.png".into());
        sections[0].material.emissive_color_linear = Some([4.0, 2.92, 1.64]);
        // Two real colour PNGs exercise content-addressed source bytes, rather
        // than merely asserting that a compatibility JSON filename survived.
        for (file, pixel) in [
            ("warm-light.png", [255, 186, 105, 255]),
            ("cool-light.png", [90, 150, 255, 255]),
        ] {
            let mut encoded = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba(pixel)))
                .write_to(&mut encoded, image::ImageFormat::Png)
                .unwrap();
            initial.payloads.push(ImmutablePayload {
                logical_name: file.to_owned(),
                kind: PayloadKind::TexturePng,
                format_version: 1,
                bytes: encoded.into_inner().into(),
            });
        }
        initial.texture_assets = project_texture_assets(&initial.payloads);
        let emission_id = |file: &str| {
            initial
                .texture_assets
                .iter()
                .find(|asset| asset.texture_file == file)
                .unwrap()
                .texture_asset_id
        };
        let warm_id = emission_id("warm-light.png");
        let cool_id = emission_id("cool-light.png");
        initial.material_bindings =
            project_material_bindings("chair", &sections, &initial.texture_assets).unwrap();
        assert_eq!(
            initial.material_bindings[0].material_binding_id,
            legacy_binding_id
        );
        assert_eq!(initial.visual_assets[0].visual_asset_id, legacy_visual_id);
        assert!(
            initial.material_bindings[0]
                .state
                .texture_asset_id
                .is_none()
        );
        assert_eq!(
            initial.material_bindings[0]
                .state
                .technical_texture_asset_ids["emissive"],
            warm_id
        );
        assert!(project_material_bindings("chair", &sections, &[]).is_err());
        let initial = CompleteScenePublication::new_with_materials(
            ModelGeneration(1),
            initial.scene,
            initial.visual_assets,
            initial.scene_objects,
            initial.scene_object_groups,
            initial.interaction,
            initial.texture_assets,
            initial.material_bindings,
            initial.payloads,
        )
        .unwrap();
        let (temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        assert!(
            offer.scene.groups[0].sections[0]
                .material
                .emissive_texture_file
                .is_none()
        );
        assert_eq!(
            offer.material_bindings[0].state.technical_texture_asset_ids["emissive"],
            warm_id
        );
        let warm_asset = offer
            .texture_assets
            .iter()
            .find(|asset| asset.texture_asset_id == warm_id)
            .unwrap();
        let payload = offer
            .payloads
            .iter()
            .find(|payload| payload.logical_name == warm_asset.texture_file)
            .unwrap();
        assert_eq!(payload.payload_sha256, warm_id);
        let complete_restored = read_immutable_snapshot(temporary.path(), &offer.recovery).unwrap();
        let pixel = image::load_from_memory(
            &complete_restored
                .payloads
                .iter()
                .find(|payload| payload.logical_name == "warm-light.png")
                .unwrap()
                .bytes,
        )
        .unwrap()
        .to_rgba8();
        assert_eq!(pixel.get_pixel(0, 0).0, [255, 186, 105, 255]);
        assert_eq!(complete_restored.material_bindings, offer.material_bindings);
        assert_eq!(
            complete_restored.material_bindings[0]
                .state
                .emissive_color_linear,
            Some([4.0, 2.92, 1.64])
        );
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let mut changed = offer.material_bindings.clone();
        changed[0].state.emissive_color_linear = Some([8.0, 5.84, 3.28]);
        changed[0]
            .state
            .technical_texture_asset_ids
            .insert("emissive".into(), cool_id);
        let updated = bridge
            .submit_materials(ModelGeneration(2), MaterialSequence(1), changed.clone())
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::MaterialStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.changed_material_bindings, changed);
        assert_ne!(
            update.publication.publication_sha256,
            offer.publication.publication_sha256
        );
        assert_eq!(
            update.changed_material_bindings[0].material_binding_id,
            legacy_binding_id
        );
        assert_eq!(peer.mapping_count(), 0);
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.publication, updated);
        assert_eq!(restored.material_bindings, changed);
        assert_eq!(restored.visual_assets[0].visual_asset_id, legacy_visual_id);
        let mut invalid = changed.clone();
        invalid[0]
            .state
            .technical_texture_asset_ids
            .insert("emissive".into(), Sha256Digest::of(b"uncached-light"));
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::SceneUsable {
                publication: updated,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert!(matches!(
            bridge.submit_materials(ModelGeneration(3), MaterialSequence(2), invalid),
            Err(LiveIpcError::Invalid(reason)) if reason.contains("uncached PBR textures")
        ));
        for bad in [
            [-1.0, 0.0, 0.0],
            [f32::INFINITY, 0.0, 0.0],
            [f32::NAN, 0.0, 0.0],
        ] {
            let mut invalid = changed.clone();
            invalid[0].state.emissive_color_linear = Some(bad);
            assert!(
                bridge
                    .submit_materials(ModelGeneration(3), MaterialSequence(2), invalid)
                    .is_err()
            );
        }
        changed[0].state.emissive_color_linear = Some([0.0; 3]);
        bridge
            .submit_materials(ModelGeneration(3), MaterialSequence(2), changed.clone())
            .unwrap();
        let zero = match peer.receive().unwrap().unwrap().message {
            HostMessage::MaterialStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(zero.changed_material_bindings, changed);
        assert_eq!(
            zero.changed_material_bindings[0]
                .state
                .emissive_color_linear,
            Some([0.0; 3])
        );
        assert!(
            zero.changed_material_bindings[0]
                .state
                .technical_texture_asset_ids
                .contains_key("emissive")
        );
        assert_eq!(peer.mapping_count(), 0);
        let default = local_publication(1);
        let json = serde_json::to_value(&default.material_bindings[0]).unwrap();
        assert!(json["state"].get("technical_texture_asset_ids").is_none());
        assert!(json["family"].get("thin_translucent").is_none());
        assert!(json["state"].get("emissive_color_linear").is_none());
        let mut explicit_null = json["state"].clone();
        explicit_null["emissive_color_linear"] = serde_json::Value::Null;
        let decoded: MaterialState = serde_json::from_value(explicit_null).unwrap();
        assert_eq!(decoded.emissive_color_linear, None);
    }

    #[test]
    fn optical_family_roundtrips_and_invalidates_parent_identity_without_changing_geometry() {
        let legacy = publication(1);
        let mut section = legacy.scene.groups[0].sections[0].clone();
        let json = serde_json::to_value(&section.material).unwrap();
        assert!(json.get("thin_translucent").is_none());
        let decoded: UnrealMaterial = serde_json::from_value(json).unwrap();
        assert!(!decoded.thin_translucent);
        let legacy_asset = VisualAsset::from_geometry(
            "optical.bin".into(),
            vec![section.clone()],
            &legacy.payloads[0].bytes,
        )
        .unwrap();
        let legacy_family = legacy_asset.sections[0].family;
        let json = serde_json::to_value(legacy_family).unwrap();
        assert!(json.get("thin_translucent").is_none());
        let decoded: MaterialShaderFamily = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, legacy_family);

        section.material.alpha_mode = UnrealAlphaMode::Translucent;
        section.material.opacity = 0.5;
        section.material.base_color_linear[3] = 0.5;
        section.material.casts_shadow = false;
        let generic = VisualAsset::from_geometry(
            "optical.bin".into(),
            vec![section.clone()],
            &legacy.payloads[0].bytes,
        )
        .unwrap();
        section.material.thin_translucent = true;
        let optical = VisualAsset::from_geometry(
            "optical.bin".into(),
            vec![section.clone()],
            &legacy.payloads[0].bytes,
        )
        .unwrap();
        assert_eq!(optical.geometry_revision, generic.geometry_revision);
        assert_ne!(optical.visual_asset_id, generic.visual_asset_id);
        assert!(optical.sections[0].family.thin_translucent);
        let bindings = project_material_bindings("glass", &[section], &[]).unwrap();
        assert!(bindings[0].family.thin_translucent);
        let decoded: MaterialBinding =
            serde_json::from_slice(&serde_json::to_vec(&bindings[0]).unwrap()).unwrap();
        assert_eq!(decoded, bindings[0]);
    }

    fn publication(generation: u64) -> CompleteScenePublication {
        let geometry = vec![0_u8; 3 * 8 * 4 + 3 * 4];
        let scene = UnrealSceneSnapshot {
            protocol_version: PROTOCOL_VERSION,
            sequence: generation,
            base_sequence: 0,
            coordinate_system: "Unreal centimetres".to_owned(),
            source_scene_key: [generation; 7],
            rendering: UnrealRenderingFeatures::default(),
            environment_revision: "1".to_owned(),
            environment: UnrealEnvironment {
                realistic_sky: None,
                surroundings_preset: "default".to_owned(),
                surroundings_vegetation_instances: Vec::new(),
                site_boundary: None,
                terrain_presented: false,
                hide_surroundings: false,
                ground_color_linear: [0.1; 3],
                sky_color_linear: [0.2; 3],
                light_color_linear: [0.3; 3],
                drawing_mode: "fill".to_owned(),
                walls_alpha: 1.0,
            },
            geometry_file: "geometry.bin".to_owned(),
            groups: vec![UnrealMeshGroup {
                key: "piece-1".to_owned(),
                revision: "1".to_owned(),
                dynamic: true,
                sections: vec![UnrealMeshSection {
                    name: "section".to_owned(),
                    vertex_count: 3,
                    index_count: 3,
                    vertex_byte_offset: 0,
                    index_byte_offset: (3 * 8 * 4) as u64,
                    material: UnrealMaterial {
                        optical_surface: None,
                        base_color_linear: [1.0; 4],
                        alpha_mode: UnrealAlphaMode::Opaque,
                        thin_translucent: false,
                        roughness: 0.5,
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
                    },
                }],
            }],
            retained_groups: Vec::new(),
            lights_revision: "1".to_owned(),
            lights: Vec::new(),
        };
        CompleteScenePublication::new(
            ModelGeneration(generation),
            scene,
            vec![ImmutablePayload {
                logical_name: "geometry.bin".to_owned(),
                kind: PayloadKind::GeometryBin,
                format_version: 1,
                bytes: geometry.into(),
            }],
        )
        .unwrap()
    }

    fn authored_optics_publication(
        generation: u64,
        mode: Option<sh3d_scene::OpticalSurfaceMode>,
        ior: f32,
    ) -> CompleteScenePublication {
        let mut legacy = local_publication(generation);
        let mut section = legacy.scene.groups[0].sections[0].clone();
        section.material.optical_surface = mode.map(|mode| sh3d_scene::OpticalSurface {
            mode,
            index_of_refraction: ior,
        });
        section.material.thin_translucent = mode == Some(sh3d_scene::OpticalSurfaceMode::Thin);
        section.material.alpha_mode = UnrealAlphaMode::Translucent;
        section.material.opacity = 0.24;
        section.material.base_color_linear[3] = 0.24;
        section.material.casts_shadow = false;
        let geometry = legacy
            .payloads
            .iter()
            .find(|p| p.logical_name == "visual-chair.bin")
            .unwrap();
        let asset = VisualAsset::from_geometry(
            geometry.logical_name.clone(),
            vec![section.clone()],
            &geometry.bytes,
        )
        .unwrap();
        legacy.scene_objects[0].visual_asset_id = asset.visual_asset_id;
        legacy.visual_assets = vec![asset];
        legacy.material_bindings = project_material_bindings("chair", &[section], &[]).unwrap();
        CompleteScenePublication::new_with_materials(
            ModelGeneration(generation),
            legacy.scene,
            legacy.visual_assets,
            legacy.scene_objects,
            legacy.scene_object_groups,
            legacy.interaction,
            legacy.texture_assets,
            legacy.material_bindings,
            legacy.payloads,
        )
        .unwrap()
    }

    #[test]
    fn authored_optics_framed_transitions_scalar_state_and_recovery_use_format_four() {
        use sh3d_scene::OpticalSurfaceMode;
        let (temporary, mut host, peer) = bridge();
        let legacy = authored_optics_publication(1, None, 1.5);
        let legacy_json = serde_json::to_value(&legacy.material_bindings[0]).unwrap();
        assert!(legacy_json["family"].get("optical_surface").is_none());
        assert!(legacy_json["state"].get("index_of_refraction").is_none());
        host.submit_complete(legacy).unwrap();
        negotiate(&mut host, &peer);
        let initial = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("{message:?}"),
        };
        assert_eq!(initial.scene_format_version, 3);
        let mark_usable = |host: &mut LiveSceneBridge, identity: PublicationIdentity| {
            peer.send(
                LIVE_PROTOCOL_VERSION,
                identity.model_generation,
                ViewerMessage::SceneUsable {
                    publication: identity,
                    section_count: 2,
                    triangle_count: 2,
                },
            )
            .unwrap();
            host.drain_events();
        };
        mark_usable(&mut host, initial.publication);
        let explicit = authored_optics_publication(2, Some(OpticalSurfaceMode::Solid), 1.5);
        let geometry_update =
            |publication: &CompleteScenePublication| FurnitureGeometryProjection {
                replacement_scene_object_groups: None,
                interaction: None,
                visual_assets: publication.visual_assets.clone(),
                scene_objects: publication.scene_objects.clone(),
                texture_assets: publication.texture_assets.clone(),
                material_bindings: publication.material_bindings.clone(),
                payloads: publication.payloads.clone(),
                deleted_scene_object_ids: Vec::new(),
            };
        host.submit_furniture_geometry(
            ModelGeneration(2),
            GeometrySequence(1),
            geometry_update(&explicit),
        )
        .unwrap();
        let full = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("transition must be full: {message:?}"),
        };
        assert_eq!(full.scene_format_version, 4);
        assert_eq!(full.scene.protocol_version, 4);
        assert_eq!(
            full.material_bindings[0].family.optical_surface,
            Some(OpticalSurfaceMode::Solid)
        );
        let restored = read_immutable_snapshot(temporary.path(), &full.recovery).unwrap();
        assert_eq!(restored.scene.protocol_version, 4);
        let manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(temporary.path().join(&full.recovery.manifest_name)).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["scene_format_version"], 4);
        // The legacy reader's pre-field gate rejects this before any optics is installed.
        assert_ne!(manifest["scene_format_version"], PROTOCOL_VERSION);
        mark_usable(&mut host, full.publication.clone());
        let mut changed = full.material_bindings.clone();
        changed[0].state.index_of_refraction = Some(1.33);
        let scalar = host
            .submit_materials(ModelGeneration(3), MaterialSequence(1), changed.clone())
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::MaterialStateUpdate(update) => update,
            message => panic!("{message:?}"),
        };
        assert_eq!(update.scene_format_version, Some(4));
        assert_eq!(
            update.changed_material_bindings[0]
                .state
                .index_of_refraction,
            Some(1.33)
        );
        assert_eq!(
            host.latest_publication.as_ref().unwrap().visual_assets,
            restored.visual_assets
        );
        assert_eq!(
            host.latest_publication.as_ref().unwrap().payloads,
            restored.payloads
        );
        let recovery = host.latest.as_ref().unwrap().recovery.clone();
        let recovered = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(recovered.material_bindings, changed);
        mark_usable(&mut host, scalar.clone());
        for value in [Some(f32::NAN), Some(0.99), Some(3.01), None] {
            let mut invalid = changed.clone();
            invalid[0].state.index_of_refraction = value;
            assert!(
                host.submit_materials(ModelGeneration(4), MaterialSequence(2), invalid)
                    .is_err()
            );
            assert_eq!(
                host.latest_publication.as_ref().unwrap().publication,
                scalar
            );
        }
        let mut downgraded = recovered.clone();
        downgraded.scene.protocol_version = 3;
        downgraded.publication =
            canonical_publication_identity(ModelGeneration(3), &downgraded).unwrap();
        assert!(validate_complete_publication(&downgraded, &LiveIpcLimits::default()).is_err());
        // A mode change on an accepted 4 base can be targeted, retaining the format gate.
        let thin = authored_optics_publication(4, Some(OpticalSurfaceMode::Thin), 1.33);
        host.submit_furniture_geometry(
            ModelGeneration(4),
            GeometrySequence(2),
            geometry_update(&thin),
        )
        .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("{message:?}"),
        };
        assert_eq!(update.scene_format_version, Some(4));
        mark_usable(&mut host, update.publication);
        let legacy = authored_optics_publication(5, None, 1.5);
        host.submit_furniture_geometry(
            ModelGeneration(5),
            GeometrySequence(3),
            geometry_update(&legacy),
        )
        .unwrap();
        let returned = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("return must be full: {message:?}"),
        };
        assert_eq!(returned.scene_format_version, 3);
        assert_eq!(returned.scene.protocol_version, 3);
    }

    fn local_publication(generation: u64) -> CompleteScenePublication {
        let compatibility = publication(generation);
        let local_bytes: Arc<[u8]> = vec![0_u8; 3 * 8 * 4 + 3 * 4].into();
        let sections = compatibility.scene.groups[0].sections.clone();
        let asset =
            VisualAsset::from_geometry("visual-chair.bin".to_owned(), sections, &local_bytes)
                .unwrap();
        let object = SceneObject {
            scene_object_id: "chair".to_owned(),
            visual_asset_id: asset.visual_asset_id,
            transform: SceneObjectTransform::IDENTITY,
            visible: true,
        };
        let mut payloads = compatibility.payloads;
        payloads.push(ImmutablePayload {
            logical_name: asset.geometry_file.clone(),
            kind: PayloadKind::GeometryBin,
            format_version: 1,
            bytes: local_bytes,
        });
        CompleteScenePublication::new_with_local_scene(
            ModelGeneration(generation),
            compatibility.scene,
            vec![asset],
            vec![object],
            payloads,
        )
        .unwrap()
    }

    fn furniture_publication(generation: u64) -> CompleteScenePublication {
        let local = local_publication(generation);
        let chair = local.scene_objects[0].clone();
        let mut lamp = chair.clone();
        lamp.scene_object_id = "lamp".to_owned();
        CompleteScenePublication::new_with_furniture_scene(
            ModelGeneration(generation),
            local.scene,
            local.visual_assets,
            vec![chair, lamp],
            vec![SceneObjectGroup {
                scene_object_id: "group".to_owned(),
                parent_scene_object_id: None,
                child_scene_object_ids: vec!["chair".to_owned(), "lamp".to_owned()],
                visible: true,
            }],
            SceneInteractionState::default(),
            local.payloads,
        )
        .unwrap()
    }

    fn architecture_projection_for_test(marker: u8) -> crate::LiveArchitectureProjection {
        let bytes: Arc<[u8]> = {
            let mut bytes = vec![0_u8; 3 * 8 * 4 + 3 * 4];
            bytes[0] = marker;
            bytes.into()
        };
        let sections = publication(1).scene.groups[0].sections.clone();
        let material_bindings =
            project_material_bindings("architecture:wall:wall", &sections, &[]).unwrap();
        let asset =
            VisualAsset::from_geometry(format!("architecture-{marker}.bin"), sections, &bytes)
                .unwrap();
        crate::LiveArchitectureProjection {
            visual_assets: vec![asset.clone()],
            scene_objects: vec![SceneObject {
                scene_object_id: "architecture:wall:wall".to_owned(),
                visual_asset_id: asset.visual_asset_id,
                transform: SceneObjectTransform::IDENTITY,
                visible: true,
            }],
            texture_assets: Vec::new(),
            material_bindings,
            payloads: vec![ImmutablePayload {
                logical_name: asset.geometry_file,
                kind: PayloadKind::GeometryBin,
                format_version: 1,
                bytes,
            }],
            migrated_source_ids: vec!["wall".to_owned()],
            hidden_scene_object_ids: Vec::new(),
        }
    }

    fn local_and_architecture_publication(generation: u64) -> CompleteScenePublication {
        let local = local_publication(generation);
        let architecture = architecture_projection_for_test(1);
        CompleteScenePublication::new_with_furniture_scene(
            ModelGeneration(generation),
            local.scene,
            local
                .visual_assets
                .into_iter()
                .chain(architecture.visual_assets)
                .collect(),
            local
                .scene_objects
                .into_iter()
                .chain(architecture.scene_objects)
                .collect(),
            local.scene_object_groups,
            local.interaction,
            local
                .payloads
                .into_iter()
                .chain(architecture.payloads)
                .collect(),
        )
        .unwrap()
    }

    fn bridge() -> (tempfile::TempDir, LiveSceneBridge, InMemoryLiveIpcPeer) {
        let temporary = tempfile::tempdir().unwrap();
        let session = SessionId::from_bytes([7; 16]);
        let (adapter, peer) = InMemoryLiveIpcAdapter::pair(session);
        let config =
            LiveSceneConfig::new(session, temporary.path().to_path_buf(), Box::new(adapter));
        (temporary, LiveSceneBridge::open(config).unwrap(), peer)
    }

    fn negotiate(bridge: &mut LiveSceneBridge, peer: &InMemoryLiveIpcPeer) -> CameraFeedbackMode {
        peer.connect();
        assert!(bridge.drain_events().is_empty());
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::Hello { .. }
        ));
        peer.send(
            0,
            ModelGeneration::ZERO,
            ViewerMessage::Hello {
                supported_versions: vec![LIVE_PROTOCOL_VERSION],
                selected_version: Some(LIVE_PROTOCOL_VERSION),
                applied: None,
            },
        )
        .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::Negotiated(LIVE_PROTOCOL_VERSION)]
        );
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ProtocolSelected { .. }
        ));
        match peer.receive().unwrap().unwrap().message {
            HostMessage::CameraFeedbackMode { mode } => mode,
            message => panic!("unexpected post-negotiation message {message:?}"),
        }
    }

    #[test]
    fn frame_round_trip_preserves_fixed_width_identifiers() {
        let envelope = Envelope {
            envelope_version: ENVELOPE_VERSION,
            protocol_version: 0,
            session_id: SessionId::from_bytes([0xab; 16]),
            model_generation: ModelGeneration(u64::MAX),
            message_sequence: MessageSequence(u64::MAX - 1),
            reply_to: None,
            message: HostMessage::Hello {
                supported_versions: vec![1],
                latest: None,
            },
        };
        let frame = encode_frame(&envelope).unwrap();
        let json = std::str::from_utf8(&frame[4..]).unwrap();
        assert!(json.contains("ffffffffffffffff"));
        assert_eq!(
            decode_frame::<Envelope<HostMessage>>(&frame).unwrap(),
            envelope
        );

        let mut accumulator = FrameAccumulator::default();
        assert!(accumulator.push(&frame[..3]).unwrap().is_empty());
        let mut remainder = frame[3..].to_vec();
        remainder.extend_from_slice(&frame);
        let frames = accumulator.push(&remainder).unwrap();
        assert_eq!(frames, vec![frame.clone(), frame]);
    }

    #[test]
    fn mapped_header_rejects_corruption_and_truncation() {
        let publication = publication(3);
        let mapping_id = MappingId::from_bytes([4; 16]);
        let bytes = publication.payloads[0].bytes.as_ref();
        let digest = Sha256Digest::of(bytes);
        let header = MappedPayloadHeader {
            header_version: MMAP_HEADER_VERSION,
            kind: PayloadKind::GeometryBin,
            payload_format_version: 1,
            model_generation: ModelGeneration(3),
            mapping_id,
            publication_sha256: publication.publication.publication_sha256,
            payload_sha256: digest,
            payload_length: bytes.len() as u64,
        };
        let mut mapped = header.encode().to_vec();
        mapped.extend_from_slice(bytes);
        let reference = MappedPayloadRef {
            logical_name: "geometry.bin".to_owned(),
            kind: PayloadKind::GeometryBin,
            payload_format_version: 1,
            mapping_name: "test".to_owned(),
            mapping_id,
            mapped_length: mapped.len() as u64,
            payload_offset: MMAP_HEADER_SIZE as u64,
            payload_length: bytes.len() as u64,
            payload_sha256: digest,
        };
        assert_eq!(
            validate_mapped_payload(&reference, &publication.publication, &mapped).unwrap(),
            bytes
        );
        let valid = mapped.clone();
        let mut corrupt = mapped.clone();
        corrupt[MMAP_HEADER_SIZE] ^= 1;
        assert!(validate_mapped_payload(&reference, &publication.publication, &corrupt).is_err());
        mapped.pop();
        assert!(validate_mapped_payload(&reference, &publication.publication, &mapped).is_err());

        let mut stale = reference.clone();
        stale.mapping_id = MappingId::from_bytes([9; 16]);
        assert!(validate_mapped_payload(&stale, &publication.publication, &valid).is_err());
        let mut wrong_version = reference.clone();
        wrong_version.payload_format_version = 2;
        assert!(validate_mapped_payload(&wrong_version, &publication.publication, &valid).is_err());
    }

    #[test]
    fn unsupported_version_is_explicit() {
        let (_temporary, mut bridge, peer) = bridge();
        peer.connect();
        bridge.drain_events();
        peer.receive().unwrap().unwrap();
        peer.send(
            0,
            ModelGeneration::ZERO,
            ViewerMessage::Hello {
                supported_versions: vec![99],
                selected_version: None,
                applied: None,
            },
        )
        .unwrap();
        assert!(matches!(
            bridge.drain_events().as_slice(),
            [LiveSceneEvent::Incompatible { .. }]
        ));
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::Incompatible { .. }
        ));
    }

    #[test]
    fn complete_scene_is_mapped_and_acknowledged_once() {
        let (_temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        let mapped = peer.mapping(&offer.payloads[0]).unwrap();
        assert!(validate_mapped_payload(&offer.payloads[0], &offer.publication, &mapped).is_ok());
        for _ in 0..2 {
            peer.send(
                LIVE_PROTOCOL_VERSION,
                offer.publication.model_generation,
                ViewerMessage::SceneUsable {
                    publication: offer.publication.clone(),
                    section_count: 1,
                    triangle_count: 1,
                },
            )
            .unwrap();
            let events = bridge.drain_events();
            if events.is_empty() {
                continue;
            }
            assert_eq!(
                events,
                vec![LiveSceneEvent::GenerationUsable(offer.publication.clone())]
            );
        }
    }

    #[test]
    fn scene_object_transform_advances_canonical_snapshot_without_republishing_geometry() {
        let (temporary, mut bridge, peer) = bridge();
        let initial = local_publication(1);
        let initial_asset = initial.visual_assets[0].clone();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(offer.visual_assets, vec![initial_asset.clone()]);
        assert_eq!(offer.scene_objects.len(), 1);
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert_eq!(peer.mapping_count(), 0);

        let mut moved = offer.scene_objects[0].clone();
        moved.transform.translation_cm = [125.0, 80.0, 20.0];
        moved.transform.rotation_xyzw = [0.0, 0.0, 0.247_403_96, 0.968_912_4];
        let publication = bridge
            .submit_scene_object(ModelGeneration(2), ObjectStateSequence(1), moved.clone())
            .unwrap();
        let envelope = peer.receive().unwrap().unwrap();
        assert_eq!(envelope.model_generation, ModelGeneration(2));
        let update = match envelope.message {
            HostMessage::SceneObjectStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.publication, publication);
        assert_eq!(update.base_publication.model_generation, ModelGeneration(1));
        assert_eq!(update.state_sequence, ObjectStateSequence(1));
        assert_eq!(update.scene_object, moved);
        assert_eq!(peer.mapping_count(), 0, "a transform has no scene payload");

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.publication, publication);
        assert_eq!(restored.visual_assets, vec![initial_asset]);
        assert_eq!(restored.scene_objects, vec![moved]);
    }

    #[test]
    fn furniture_state_batch_is_absolute_ordered_and_recoverable_without_geometry_mapping() {
        let (temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(furniture_publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert_eq!(peer.mapping_count(), 0);

        let mut objects = offer.scene_objects.clone();
        objects[0].transform.translation_cm = [50.0, 0.0, 0.0];
        objects[1].visible = false;
        let mut groups = offer.scene_object_groups.clone();
        groups[0].visible = false;
        let interaction = SceneInteractionState {
            hovered_scene_object_id: Some("chair".to_owned()),
            selected_scene_object_ids: vec!["group".to_owned()],
            highlighted_scene_object_ids: vec!["chair".to_owned(), "lamp".to_owned()],
        };
        let publication = bridge
            .submit_scene_objects(
                ModelGeneration(2),
                ObjectStateSequence(1),
                objects.clone(),
                groups.clone(),
                interaction.clone(),
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::SceneObjectStateBatch(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.base_publication, offer.publication);
        assert_eq!(update.publication, publication);
        assert_eq!(update.changed_scene_objects, objects);
        assert_eq!(update.changed_scene_object_groups, groups);
        assert_eq!(update.interaction, interaction);
        assert_eq!(peer.mapping_count(), 0);

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        assert!(matches!(
            bridge.drain_events().as_slice(),
            [LiveSceneEvent::RecoveryRequested { .. }]
        ));
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(recovery) => recovery,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.scene_objects, objects);
        assert_eq!(restored.scene_object_groups, groups);
        assert_eq!(restored.interaction, interaction);

        assert!(
            bridge
                .submit_scene_objects(
                    ModelGeneration(3),
                    ObjectStateSequence(1),
                    restored.scene_objects,
                    restored.scene_object_groups,
                    restored.interaction,
                )
                .is_err()
        );
    }

    #[test]
    fn cached_material_parameters_advance_without_mapping_and_recover_canonically() {
        let (temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(local_publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        let mut bindings = offer.material_bindings.clone();
        bindings[0].state.base_color_linear = [0.2, 0.4, 0.8, 1.0];
        bindings[0].state.roughness = 0.25;
        let publication = bridge
            .submit_materials(ModelGeneration(2), MaterialSequence(1), bindings.clone())
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::MaterialStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.base_publication, offer.publication);
        assert_eq!(update.publication, publication);
        assert_eq!(update.changed_material_bindings, bindings);
        assert_eq!(peer.mapping_count(), 0);

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::SceneUsable {
                publication: publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let mut wrong_family = bindings.clone();
        wrong_family[0].family.two_sided = true;
        assert!(matches!(
            bridge.submit_materials(ModelGeneration(3), MaterialSequence(2), wrong_family),
            Err(LiveIpcError::Invalid(reason))
                if reason.contains("shader family or slot identity")
        ));
        let mut crosses_family = bindings.clone();
        crosses_family[0].state.opacity = 0.5;
        assert!(
            bridge
                .submit_materials(ModelGeneration(3), MaterialSequence(2), crosses_family)
                .is_err()
        );

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.material_bindings, bindings);
    }

    #[test]
    fn large_geometry_metadata_remains_a_targeted_update() {
        let (_temporary, mut bridge, peer) = bridge();
        let initial = local_publication(1);
        let geometry = initial
            .payloads
            .iter()
            .find(|payload| payload.logical_name == "visual-chair.bin")
            .unwrap()
            .bytes
            .clone();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        let mut section = publication(1).scene.groups[0].sections[0].clone();
        section.name = "section".repeat(200_000);
        section.material.alpha_mode = UnrealAlphaMode::Translucent;
        section.material.opacity = 0.5;
        section.material.casts_shadow = false;
        let family_asset =
            VisualAsset::from_geometry("visual-chair.bin".to_owned(), vec![section], &geometry)
                .unwrap();
        let mut object = offer.scene_objects[0].clone();
        object.visual_asset_id = family_asset.visual_asset_id;
        let mut binding = offer.material_bindings[0].clone();
        binding.family = family_asset.sections[0].family;
        binding.state.opacity = 0.5;
        let family_publication = bridge
            .submit_furniture_geometry(
                ModelGeneration(2),
                GeometrySequence(1),
                FurnitureGeometryProjection {
                    replacement_scene_object_groups: None,
                    interaction: None,
                    visual_assets: vec![family_asset],
                    texture_assets: Vec::new(),
                    scene_objects: vec![object.clone()],
                    deleted_scene_object_ids: Vec::new(),
                    material_bindings: vec![binding.clone()],
                    payloads: Vec::new(),
                },
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.upserted_scene_objects, vec![object]);
        assert_eq!(update.changed_material_bindings, vec![binding]);
        assert!(update.payloads.is_empty());

        assert!(serde_json::to_vec(&update).unwrap().len() > 1024 * 1024);
        assert_eq!(family_publication.model_generation, ModelGeneration(2));
        let frame = encode_frame(&HostMessage::GeometryUpdate(update.clone())).unwrap();
        let mut accumulator = FrameAccumulator::default();
        let mut decoded = Vec::new();
        for chunk in frame.chunks(8192) {
            decoded.extend(accumulator.push(chunk).unwrap());
        }
        assert_eq!(decoded.len(), 1);
        assert_eq!(
            decode_frame::<HostMessage>(&decoded[0]).unwrap(),
            HostMessage::GeometryUpdate(update)
        );
        let native = include_str!(
            "../../../unreal/SweetHome3DUnreal/Source/SweetHome3DUnreal/Public/Sh3dLiveBridge.h"
        );
        assert!(native.contains("MaximumControlJsonBytes = 16 * 1024 * 1024"));
        let oversized = ((MAX_CONTROL_FRAME_BYTES + 1) as u32).to_le_bytes();
        assert!(matches!(
            FrameAccumulator::default().push(&oversized),
            Err(LiveIpcError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn furniture_shader_family_uses_targeted_geometry_update() {
        let (_temporary, mut bridge, peer) = bridge();
        let initial = local_publication(1);
        let geometry = initial
            .payloads
            .iter()
            .find(|payload| payload.logical_name == "visual-chair.bin")
            .unwrap()
            .bytes
            .clone();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        let mut section = publication(1).scene.groups[0].sections[0].clone();
        section.material.alpha_mode = UnrealAlphaMode::Translucent;
        section.material.opacity = 0.5;
        section.material.casts_shadow = false;
        let family_asset =
            VisualAsset::from_geometry("visual-chair.bin".to_owned(), vec![section], &geometry)
                .unwrap();
        let mut object = offer.scene_objects[0].clone();
        object.visual_asset_id = family_asset.visual_asset_id;
        let mut binding = offer.material_bindings[0].clone();
        binding.family = family_asset.sections[0].family;
        binding.state.opacity = 0.5;
        let family_publication = bridge
            .submit_furniture_geometry(
                ModelGeneration(2),
                GeometrySequence(1),
                FurnitureGeometryProjection {
                    replacement_scene_object_groups: None,
                    interaction: None,
                    visual_assets: vec![family_asset],
                    texture_assets: Vec::new(),
                    scene_objects: vec![object.clone()],
                    deleted_scene_object_ids: Vec::new(),
                    material_bindings: vec![binding.clone()],
                    payloads: Vec::new(),
                },
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.upserted_scene_objects, vec![object]);
        assert_eq!(update.changed_material_bindings, vec![binding]);
        assert!(update.payloads.is_empty());

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::SceneUsable {
                publication: family_publication,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let texture_bytes: Arc<[u8]> = b"new-png-content".as_slice().into();
        let texture_id = Sha256Digest::of(&texture_bytes);
        let texture = TextureVisualAsset {
            texture_asset_id: texture_id,
            texture_file: format!("visual-texture-{texture_id}.png"),
            texture_revision: texture_id,
        };
        let mut textured_binding = update.changed_material_bindings[0].clone();
        textured_binding.state.texture_asset_id = Some(texture_id);
        let texture_publication = bridge
            .submit_furniture_geometry(
                ModelGeneration(3),
                GeometrySequence(2),
                FurnitureGeometryProjection {
                    replacement_scene_object_groups: None,
                    interaction: None,
                    visual_assets: Vec::new(),
                    texture_assets: vec![texture.clone()],
                    scene_objects: update.upserted_scene_objects.clone(),
                    deleted_scene_object_ids: Vec::new(),
                    material_bindings: vec![textured_binding.clone()],
                    payloads: vec![ImmutablePayload {
                        logical_name: texture.texture_file.clone(),
                        kind: PayloadKind::TexturePng,
                        format_version: 1,
                        bytes: texture_bytes,
                    }],
                },
            )
            .unwrap();
        let texture_update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(texture_update.texture_assets, vec![texture]);
        assert_eq!(
            texture_update.changed_material_bindings,
            vec![textured_binding]
        );
        assert_eq!(texture_update.payloads.len(), 1);

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(3),
            ViewerMessage::SceneUsable {
                publication: texture_publication,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let mut cached = texture_update.changed_material_bindings;
        cached[0].state.base_color_linear = [0.8, 0.2, 0.1, 0.5];
        bridge
            .submit_materials(ModelGeneration(4), MaterialSequence(1), cached.clone())
            .unwrap();
        let cached_update = match peer.receive().unwrap().unwrap().message {
            HostMessage::MaterialStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(cached_update.changed_material_bindings, cached);
        assert_eq!(peer.mapping_count(), 0);
    }

    #[test]
    fn texture_visual_assets_deduplicate_exact_content() {
        let bytes: Arc<[u8]> = b"same-png-content".as_slice().into();
        let assets = project_texture_assets(&[
            ImmutablePayload {
                logical_name: "first.png".to_owned(),
                kind: PayloadKind::TexturePng,
                format_version: 1,
                bytes: bytes.clone(),
            },
            ImmutablePayload {
                logical_name: "second.png".to_owned(),
                kind: PayloadKind::TexturePng,
                format_version: 1,
                bytes,
            },
        ]);
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].texture_asset_id, assets[0].texture_revision);
    }

    #[test]
    fn one_light_crud_update_retains_unaffected_identity_and_recovers() {
        let (temporary, mut bridge, peer) = bridge();
        let mut initial = publication(1);
        initial.scene.lights = vec![
            test_light("key", [1.0, 0.8, 0.6]),
            test_light("retained", [0.2, 0.3, 0.4]),
            test_light("deleted", [0.5; 3]),
        ];
        initial.scene.lights_revision = "initial".to_owned();
        initial =
            CompleteScenePublication::new(ModelGeneration(1), initial.scene, initial.payloads)
                .unwrap();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        for structural_change in ["owner", "kind"] {
            let mut invalid = offer.scene.lights.clone();
            let light = invalid
                .iter_mut()
                .find(|light| light.light_id == "key")
                .unwrap();
            if structural_change == "owner" {
                light.owner_id = Some("different-owner".to_owned());
            } else {
                light.kind = "ambient".to_owned();
            }
            assert!(matches!(
                bridge.submit_lights(ModelGeneration(2), LightSequence(1), invalid),
                Err(LiveIpcError::Invalid(reason))
                    if reason.contains("delete/create")
            ));
        }

        let mut changed = test_light("key", [0.1, 0.9, 0.2]);
        changed.position_cm = Some([20.0, 30.0, 40.0]);
        changed.direction = Some([0.0, -1.0, 0.0]);
        changed.source_radius_cm = Some(12.0);
        changed.attenuation_radius_cm = Some(2_500.0);
        changed.visible = false;
        changed.intensity = 2.5;
        let created = test_light("created", [0.7; 3]);
        let publication = bridge
            .submit_lights(
                ModelGeneration(2),
                LightSequence(1),
                vec![
                    changed.clone(),
                    offer.scene.lights[1].clone(),
                    created.clone(),
                ],
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::LightStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.upserted_lights, vec![created, changed.clone()]);
        assert_eq!(update.deleted_light_ids, vec!["deleted"]);
        assert_eq!(update.retained_light_ids, vec!["retained"]);
        assert_eq!(peer.mapping_count(), 0);

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.publication, publication);
        assert_eq!(
            restored.scene.lights,
            vec![
                test_light("created", [0.7; 3]),
                changed,
                offer.scene.lights[1].clone(),
            ]
        );
    }

    #[test]
    fn vegetation_survives_typed_environment_update_and_recovery_but_placement_requires_geometry() {
        let (temporary, mut bridge, peer) = bridge();
        let mut draft = publication(1);
        let tree = sh3d_core::SurroundingsVegetationInstance {
            id: "tree".into(),
            resource_key: sh3d_core::BROADLEAF_TREE_SMALL_02_RESOURCE_KEY.into(),
            position_cm: [-420.0, 1040.0, 0.0],
            yaw_radians: 0.28,
            scale: 1.0,
        };
        draft.scene.environment.surroundings_vegetation_instances = vec![tree.clone()];
        let initial =
            CompleteScenePublication::new(ModelGeneration(1), draft.scene, draft.payloads).unwrap();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(
            offer.scene.environment.surroundings_vegetation_instances,
            vec![tree.clone()]
        );
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let mut changed = offer.scene.environment.clone();
        changed.surroundings_vegetation_instances[0].position_cm[0] -= 100.0;
        assert!(
            matches!(bridge.submit_environment(ModelGeneration(2),EnvironmentSequence(1),changed),
            Err(LiveIpcError::Invalid(reason)) if reason.contains("complete geometry publication"))
        );
        let mut invalid = offer.scene.environment.clone();
        invalid.surroundings_vegetation_instances[0].scale = 0.0;
        assert!(
            bridge
                .submit_environment(ModelGeneration(2), EnvironmentSequence(1), invalid)
                .is_err()
        );
        let mut relit = offer.scene.environment.clone();
        relit.sky_color_linear = [0.2, 0.3, 0.4];
        let identity = bridge
            .submit_environment(ModelGeneration(2), EnvironmentSequence(1), relit.clone())
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::EnvironmentStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(
            update.environment.surroundings_vegetation_instances,
            vec![tree]
        );
        assert_eq!(update.changed_resources, vec![EnvironmentResource::Sky]);
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let reference = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &reference).unwrap();
        assert_eq!(restored.publication, identity);
        assert_eq!(restored.scene.environment, relit);
    }

    #[test]
    fn realistic_sky_only_updates_the_sky_resource_without_geometry_payloads() {
        let (_temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(local_publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(LIVE_PROTOCOL_VERSION, ModelGeneration(1), ViewerMessage::SceneUsable {
            publication: offer.publication.clone(), section_count: 1, triangle_count: 1,
        }).unwrap();
        bridge.drain_events();
        let mut home = sh3d_core::Home::default();
        home.environment.set_sky_settings(&sh3d_core::sky::SkySettings {
            enabled: true, ..Default::default()
        }).unwrap();
        let mut environment = offer.scene.environment.clone();
        environment.realistic_sky = sh3d_core::sky::SkySimulation::from_home(&home);
        bridge.submit_environment(ModelGeneration(2), EnvironmentSequence(1), environment).unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::EnvironmentStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.changed_resources, vec![EnvironmentResource::Sky]);
        assert_eq!(update.retained_resources.len(), 4);
        assert_eq!(peer.mapping_count(), 0);
        assert!(update.environment.realistic_sky.is_some());
    }

    #[test]
    fn one_environment_setting_updates_without_recreating_static_resources() {
        let (temporary, mut bridge, peer) = bridge();
        let initial = local_publication(1);
        let assets = initial.visual_assets.clone();
        let objects = initial.scene_objects.clone();
        bridge.submit_complete(initial).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        let mut camera = camera(1, 0.0);
        camera.time_epoch_millis = 1_700_000_000_000;
        camera.sun = Some(CameraSunState {
            direction: [0.1, -0.8, 0.3],
            color_linear: [1.0, 0.8, 0.6],
            daylight: true,
        });
        bridge.submit_camera(ModelGeneration(1), camera).unwrap();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraStateUpdate(_)
        ));
        assert_eq!(peer.mapping_count(), 0);

        let mut environment = offer.scene.environment.clone();
        environment.sky_color_linear = [0.05, 0.1, 0.4];
        let publication = bridge
            .submit_environment(
                ModelGeneration(2),
                EnvironmentSequence(1),
                environment.clone(),
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::EnvironmentStateUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.changed_resources, vec![EnvironmentResource::Sky]);
        assert_eq!(
            update.retained_resources,
            vec![
                EnvironmentResource::Ground,
                EnvironmentResource::AmbientLighting,
                EnvironmentResource::Walls,
                EnvironmentResource::DrawingMode,
            ]
        );
        assert_eq!(peer.mapping_count(), 0);

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert_eq!(restored.publication, publication);
        assert_eq!(restored.scene.environment, environment);
        assert_eq!(restored.visual_assets, assets);
        assert_eq!(restored.scene_objects, objects);
    }

    #[test]
    fn geometry_update_replaces_and_deletes_only_architecture_with_canonical_recovery() {
        let (temporary, mut bridge, peer) = bridge();
        bridge
            .submit_complete(local_and_architecture_publication(1))
            .unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            message => panic!("unexpected message {message:?}"),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication.clone(),
                section_count: 2,
                triangle_count: 2,
            },
        )
        .unwrap();
        bridge.drain_events();

        let publication = bridge
            .submit_geometry(
                ModelGeneration(2),
                GeometrySequence(1),
                architecture_projection_for_test(2),
            )
            .unwrap();
        let update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(update.publication, publication);
        assert_eq!(update.upserted_scene_objects.len(), 1);
        assert_eq!(update.visual_assets.len(), 1);
        assert!(update.deleted_scene_object_ids.is_empty());
        assert_eq!(update.payloads.len(), 1);
        let mapped = peer.mapping(&update.payloads[0]).unwrap();
        validate_mapped_payload(&update.payloads[0], &update.publication, &mapped).unwrap();
        let restored = read_immutable_snapshot(temporary.path(), &update.recovery).unwrap();
        assert!(
            restored
                .scene_objects
                .iter()
                .any(|object| object.scene_object_id == "chair")
        );
        assert_eq!(
            restored
                .scene_objects
                .iter()
                .filter(|object| object.scene_object_id.starts_with("architecture:"))
                .count(),
            1
        );

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::SceneUsable {
                publication,
                section_count: 2,
                triangle_count: 2,
            },
        )
        .unwrap();
        bridge.drain_events();
        let hidden = crate::LiveArchitectureProjection {
            visual_assets: Vec::new(),
            scene_objects: Vec::new(),
            texture_assets: Vec::new(),
            material_bindings: Vec::new(),
            payloads: Vec::new(),
            migrated_source_ids: vec!["wall".to_owned()],
            hidden_scene_object_ids: vec!["architecture:wall:wall".to_owned()],
        };
        let hidden_publication = bridge
            .submit_geometry(ModelGeneration(3), GeometrySequence(2), hidden)
            .unwrap();
        let hidden_update = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(hidden_update.upserted_scene_objects.len(), 1);
        assert!(!hidden_update.upserted_scene_objects[0].visible);
        assert_eq!(hidden_update.visual_assets.len(), 1);
        assert!(hidden_update.payloads.is_empty());
        assert!(hidden_update.deleted_scene_object_ids.is_empty());
        let restored_hidden =
            read_immutable_snapshot(temporary.path(), &hidden_update.recovery).unwrap();
        assert!(
            !restored_hidden
                .scene_objects
                .iter()
                .find(|object| object.scene_object_id == "architecture:wall:wall")
                .unwrap()
                .visible
        );
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(3),
            ViewerMessage::SceneUsable {
                publication: hidden_publication,
                section_count: 2,
                triangle_count: 2,
            },
        )
        .unwrap();
        bridge.drain_events();
        let empty = crate::LiveArchitectureProjection {
            visual_assets: Vec::new(),
            scene_objects: Vec::new(),
            texture_assets: Vec::new(),
            material_bindings: Vec::new(),
            payloads: Vec::new(),
            migrated_source_ids: Vec::new(),
            hidden_scene_object_ids: Vec::new(),
        };
        bridge
            .submit_geometry(ModelGeneration(4), GeometrySequence(3), empty)
            .unwrap();
        let deleted = match peer.receive().unwrap().unwrap().message {
            HostMessage::GeometryUpdate(update) => update,
            message => panic!("unexpected message {message:?}"),
        };
        assert_eq!(
            deleted.deleted_scene_object_ids,
            vec!["architecture:wall:wall"]
        );
        assert!(deleted.upserted_scene_objects.is_empty());
        assert!(deleted.payloads.is_empty());
        let restored = read_immutable_snapshot(temporary.path(), &deleted.recovery).unwrap();
        assert!(
            restored
                .scene_objects
                .iter()
                .all(|object| !object.scene_object_id.starts_with("architecture:"))
        );
        assert!(
            restored
                .scene_objects
                .iter()
                .any(|object| object.scene_object_id == "chair")
        );
    }

    #[test]
    fn reconnect_during_pending_geometry_update_uses_verified_snapshot() {
        let (_temporary, mut bridge, peer) = bridge();
        bridge
            .submit_complete(local_and_architecture_publication(1))
            .unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            _ => unreachable!(),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication,
                section_count: 2,
                triangle_count: 2,
            },
        )
        .unwrap();
        bridge.drain_events();
        bridge
            .submit_geometry(
                ModelGeneration(2),
                GeometrySequence(1),
                architecture_projection_for_test(2),
            )
            .unwrap();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::GeometryUpdate(_)
        ));

        peer.disconnect();
        bridge.drain_events();
        peer.connect();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::Hello { .. }
        ));
        peer.send(
            0,
            ModelGeneration::ZERO,
            ViewerMessage::Hello {
                supported_versions: vec![LIVE_PROTOCOL_VERSION],
                selected_version: Some(LIVE_PROTOCOL_VERSION),
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ProtocolSelected { .. }
        ));
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraFeedbackMode { .. }
        ));
        assert!(peer.receive().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(25));
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::SnapshotAvailable(_)
        ));
    }

    #[test]
    fn furniture_batch_preserves_canonical_architecture_objects() {
        let (temporary, mut bridge, peer) = bridge();
        bridge
            .submit_complete(local_and_architecture_publication(1))
            .unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            _ => unreachable!(),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication,
                section_count: 2,
                triangle_count: 2,
            },
        )
        .unwrap();
        bridge.drain_events();
        let mut furniture = offer
            .scene_objects
            .into_iter()
            .filter(|object| !object.scene_object_id.starts_with("architecture:"))
            .collect::<Vec<_>>();
        furniture[0].transform.translation_cm[0] = 25.0;
        bridge
            .submit_scene_objects(
                ModelGeneration(2),
                ObjectStateSequence(1),
                furniture,
                Vec::new(),
                SceneInteractionState::default(),
            )
            .unwrap();
        match peer.receive().unwrap().unwrap().message {
            HostMessage::SceneObjectStateBatch(_) => {}
            message => panic!("unexpected message {message:?}"),
        }
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::MissingGeneration,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        let recovery = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("unexpected message {message:?}"),
        };
        let restored = read_immutable_snapshot(temporary.path(), &recovery).unwrap();
        assert!(
            restored
                .scene_objects
                .iter()
                .any(|object| object.scene_object_id == "architecture:wall:wall")
        );
    }

    #[test]
    fn object_state_rejects_stale_sequences_and_visual_asset_replacement() {
        let (_temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(local_publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            _ => unreachable!(),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: offer.publication,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();

        let mut moved = offer.scene_objects[0].clone();
        moved.transform.translation_cm[0] = 25.0;
        let next = bridge
            .submit_scene_object(ModelGeneration(2), ObjectStateSequence(2), moved.clone())
            .unwrap();
        assert_eq!(
            bridge
                .submit_scene_object(ModelGeneration(2), ObjectStateSequence(2), moved.clone())
                .unwrap(),
            next,
            "an identical retry is idempotent"
        );
        assert!(
            bridge
                .submit_scene_object(ModelGeneration(3), ObjectStateSequence(1), moved.clone())
                .is_err()
        );
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::SceneObjectStateUpdate(_)
        ));
        assert!(peer.receive().unwrap().is_none());

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(2),
            ViewerMessage::SceneUsable {
                publication: next,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        moved.visual_asset_id = Sha256Digest::of(b"different asset");
        assert!(
            bridge
                .submit_scene_object(ModelGeneration(3), ObjectStateSequence(3), moved)
                .is_err()
        );
        assert!(peer.receive().unwrap().is_none());
    }

    #[test]
    fn sha256_wire_digest_matches_the_standard_cross_codec_vector() {
        assert_eq!(
            Sha256Digest::of(b"abc").to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn recovery_uses_an_immutable_verified_snapshot() {
        let (temporary, mut bridge, peer) = bridge();
        let expected = publication(1);
        bridge.submit_complete(expected.clone()).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            _ => unreachable!(),
        };
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::InvalidPayload,
                applied: None,
            },
        )
        .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::RecoveryRequested(
                RecoveryReason::InvalidPayload
            )]
        );
        let reference = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            _ => unreachable!(),
        };
        assert_eq!(reference, offer.recovery);
        assert_eq!(
            read_immutable_snapshot(temporary.path(), &reference).unwrap(),
            expected
        );
        let manifest = temporary.path().join(&reference.manifest_name);
        let manifest_bytes = fs::read(&manifest).unwrap();
        assert_eq!(manifest_bytes.len() as u64, reference.manifest_length);
        assert_eq!(
            Sha256Digest::of(&manifest_bytes),
            reference.manifest_sha256,
            "the recovery reference must sign the exact immutable bytes read by Unreal"
        );

        let mut traversal = reference.clone();
        traversal.manifest_name = "../snapshot.json".to_owned();
        assert!(read_immutable_snapshot(temporary.path(), &traversal).is_err());

        fs::write(manifest, b"truncated").unwrap();
        assert!(read_immutable_snapshot(temporary.path(), &reference).is_err());
    }

    #[test]
    fn recovered_snapshot_must_be_acknowledged_after_live_scene_was_usable() {
        let (_temporary, mut bridge, peer) = bridge();
        bridge.submit_complete(publication(1)).unwrap();
        negotiate(&mut bridge, &peer);
        let offer = match peer.receive().unwrap().unwrap().message {
            HostMessage::CompleteScene(offer) => offer,
            _ => unreachable!(),
        };
        let acknowledge = || ViewerMessage::SceneUsable {
            publication: offer.publication.clone(),
            section_count: 1,
            triangle_count: 1,
        };
        peer.send(LIVE_PROTOCOL_VERSION, ModelGeneration(1), acknowledge())
            .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::GenerationUsable(offer.publication.clone())]
        );

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::ViewerRestarted,
                applied: None,
            },
        )
        .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::RecoveryRequested(
                RecoveryReason::ViewerRestarted
            )]
        );
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::SnapshotAvailable(_)
        ));

        peer.send(LIVE_PROTOCOL_VERSION, ModelGeneration(1), acknowledge())
            .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::GenerationUsable(offer.publication)]
        );
    }

    #[test]
    fn reconnect_with_applied_identity_does_not_republish() {
        let (_temporary, mut bridge, peer) = bridge();
        let expected = publication(1);
        bridge.submit_complete(expected.clone()).unwrap();
        negotiate(&mut bridge, &peer);
        peer.receive().unwrap().unwrap();
        peer.disconnect();
        assert_eq!(bridge.drain_events(), vec![LiveSceneEvent::Disconnected]);
        peer.connect();
        bridge.drain_events();
        peer.receive().unwrap().unwrap();
        peer.send(
            0,
            ModelGeneration::ZERO,
            ViewerMessage::Hello {
                supported_versions: vec![1],
                selected_version: Some(1),
                applied: Some(expected.publication.clone()),
            },
        )
        .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![
                LiveSceneEvent::Negotiated(1),
                LiveSceneEvent::GenerationUsable(expected.publication)
            ]
        );
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ProtocolSelected { .. }
        ));
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraFeedbackMode { .. }
        ));
        assert!(peer.receive().unwrap().is_none());
    }

    #[test]
    fn recovery_replays_settled_viewport_after_scene_is_usable() {
        let (_temporary, mut bridge, peer) = bridge();
        let expected = local_publication(1);
        bridge.submit_complete(expected.clone()).unwrap();
        negotiate(&mut bridge, &peer);
        peer.receive().unwrap().unwrap();
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: expected.publication.clone(),
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        let settled = ViewportStateUpdate {
            viewport_sequence: ViewportSequence(1),
            quality: ViewportQuality::Settled,
            visible: true,
            render_suspended: false,
            physical_size: [640, 360],
            internal_size: [1280, 720],
            convergence_gate: ModelGeneration(1),
            cut_walls: vec!["wall-a".into()],
            hidden_objects: vec!["window-a".into()],
        };
        bridge
            .submit_viewport(ModelGeneration(1), settled.clone())
            .unwrap();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ViewportStateUpdate(update) if update == settled
        ));

        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::RecoveryRequested {
                reason: RecoveryReason::ViewerRestarted,
                applied: None,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::SnapshotAvailable(_)
        ));
        peer.send(
            LIVE_PROTOCOL_VERSION,
            ModelGeneration(1),
            ViewerMessage::SceneUsable {
                publication: expected.publication,
                section_count: 1,
                triangle_count: 1,
            },
        )
        .unwrap();
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ViewportStateUpdate(update) if update == settled
        ));
    }

    #[test]
    fn oversized_complete_scene_uses_snapshot_on_submit_and_reconnect() {
        let (temporary, mut bridge, peer) = bridge();
        negotiate(&mut bridge, &peer);

        let initial = publication(1);
        let mut scene = initial.scene;
        scene.environment.drawing_mode = "x".repeat(MAX_CONTROL_FRAME_BYTES + 1);
        let expected =
            CompleteScenePublication::new(ModelGeneration(1), scene, initial.payloads).unwrap();
        bridge.submit_complete(expected.clone()).unwrap();
        let first = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("oversized complete scene was sent as {message:?}"),
        };
        assert_eq!(
            read_immutable_snapshot(temporary.path(), &first).unwrap(),
            expected
        );

        peer.disconnect();
        assert_eq!(bridge.drain_events(), vec![LiveSceneEvent::Disconnected]);
        peer.connect();
        assert!(bridge.drain_events().is_empty());
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::Hello { .. }
        ));
        peer.send(
            0,
            ModelGeneration::ZERO,
            ViewerMessage::Hello {
                supported_versions: vec![LIVE_PROTOCOL_VERSION],
                selected_version: Some(LIVE_PROTOCOL_VERSION),
                applied: None,
            },
        )
        .unwrap();
        assert_eq!(
            bridge.drain_events(),
            vec![LiveSceneEvent::Negotiated(LIVE_PROTOCOL_VERSION)]
        );
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::ProtocolSelected { .. }
        ));
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraFeedbackMode { .. }
        ));
        let reconnect = match peer.receive().unwrap().unwrap().message {
            HostMessage::SnapshotAvailable(reference) => reference,
            message => panic!("reconnect sent oversized complete scene as {message:?}"),
        };
        assert_eq!(reconnect, first);
    }

    fn camera(sequence: u64, x: f32) -> CameraStateUpdate {
        CameraStateUpdate {
            camera_sequence: CameraSequence(sequence),
            camera_kind: LiveCameraKind::Observer,
            position_cm: [x, 20.0, 30.0],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            horizontal_field_of_view_degrees: 60.0,
            projection_offset: [0.0; 2],
            time_epoch_millis: 1_700_000_000_000,
            sun: Some(CameraSunState {
                direction: [0.0, 0.0, 1.0],
                color_linear: [1.0, 0.9, 0.8],
                daylight: true,
            }),
        }
    }

    #[test]
    fn camera_projection_has_legacy_defaults_and_rejects_nonfinite_state() {
        let centered = camera(1, 0.0);
        let legacy = serde_json::to_value(&centered).unwrap();
        assert!(legacy.get("projection_offset").is_none());
        assert_eq!(
            serde_json::from_value::<CameraStateUpdate>(legacy).unwrap(),
            centered
        );
        let mut shifted = centered.clone();
        shifted.projection_offset = [0.125, -0.25];
        validate_camera_state(&shifted).unwrap();
        let payload = serde_json::to_vec(&shifted).unwrap();
        assert_eq!(
            serde_json::from_slice::<CameraStateUpdate>(&payload).unwrap(),
            shifted
        );
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            shifted.projection_offset[1] = invalid;
            assert!(validate_camera_state(&shifted).is_err());
        }
    }

    #[test]
    fn camera_state_updates_coalesce_to_the_newest_without_scene_payloads() {
        let (_temporary, mut bridge, peer) = bridge();
        assert_eq!(
            negotiate(&mut bridge, &peer),
            CameraFeedbackMode::EmbeddedHostAuthoritative
        );

        bridge
            .submit_camera(ModelGeneration(7), camera(1, 100.0))
            .unwrap();
        let mut newest = camera(2, 200.0);
        newest.projection_offset = [0.125, -0.25];
        bridge
            .submit_camera(ModelGeneration(7), newest.clone())
            .unwrap();
        assert!(bridge.drain_events().is_empty());
        let envelope = peer.receive().unwrap().unwrap();
        assert_eq!(envelope.model_generation, ModelGeneration(7));
        assert_eq!(envelope.message, HostMessage::CameraStateUpdate(newest));
        assert!(peer.receive().unwrap().is_none());
        assert_eq!(peer.mapping_count(), 0);
    }

    #[test]
    fn shifted_camera_replays_after_viewer_restart_without_geometry_payloads() {
        let (_temporary, mut bridge, peer) = bridge();
        negotiate(&mut bridge, &peer);
        let mut shifted = camera(9, 250.0);
        shifted.projection_offset = [0.125, -0.25];
        bridge
            .submit_camera(ModelGeneration(7), shifted.clone())
            .unwrap();
        bridge.drain_events();
        assert_eq!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraStateUpdate(shifted.clone())
        );
        peer.disconnect();
        assert_eq!(bridge.drain_events(), vec![LiveSceneEvent::Disconnected]);
        negotiate(&mut bridge, &peer);
        assert_eq!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraStateUpdate(shifted)
        );
        assert!(peer.receive().unwrap().is_none());
        assert_eq!(peer.mapping_count(), 0);
    }

    #[test]
    fn stale_camera_state_is_rejected_but_an_identical_retry_is_idempotent() {
        let (_temporary, mut bridge, peer) = bridge();
        negotiate(&mut bridge, &peer);
        let newest = camera(3, 300.0);
        bridge
            .submit_camera(ModelGeneration(8), newest.clone())
            .unwrap();
        bridge.submit_camera(ModelGeneration(8), newest).unwrap();
        assert!(
            bridge
                .submit_camera(ModelGeneration(8), camera(2, 200.0))
                .is_err()
        );
        bridge.drain_events();
        assert!(matches!(
            peer.receive().unwrap().unwrap().message,
            HostMessage::CameraStateUpdate(CameraStateUpdate {
                camera_sequence: CameraSequence(3),
                ..
            })
        ));
        assert!(peer.receive().unwrap().is_none());
    }

    #[test]
    fn embedded_authority_suppresses_feedback_while_diagnostic_mode_publishes_it() {
        let feedback = CameraFeedback {
            feedback_sequence: CameraSequence(1),
            source_camera_sequence: CameraSequence(1),
            camera_kind: LiveCameraKind::Observer,
            position_cm: [4.0, 5.0, 6.0],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            horizontal_field_of_view_degrees: 55.0,
        };

        let (_temporary, mut embedded, embedded_peer) = bridge();
        negotiate(&mut embedded, &embedded_peer);
        embedded
            .submit_camera(ModelGeneration(1), camera(1, 100.0))
            .unwrap();
        embedded.drain_events();
        embedded_peer.receive().unwrap().unwrap();
        embedded_peer
            .send(
                LIVE_PROTOCOL_VERSION,
                ModelGeneration(1),
                ViewerMessage::CameraFeedback(feedback.clone()),
            )
            .unwrap();
        assert!(embedded.drain_events().is_empty());

        let temporary = tempfile::tempdir().unwrap();
        let session = SessionId::from_bytes([8; 16]);
        let (adapter, diagnostic_peer) = InMemoryLiveIpcAdapter::pair(session);
        let mut config =
            LiveSceneConfig::new(session, temporary.path().to_path_buf(), Box::new(adapter));
        config.camera_feedback_mode = CameraFeedbackMode::StandaloneDiagnostic;
        let mut diagnostic = LiveSceneBridge::open(config).unwrap();
        assert_eq!(
            negotiate(&mut diagnostic, &diagnostic_peer),
            CameraFeedbackMode::StandaloneDiagnostic
        );
        diagnostic
            .submit_camera(ModelGeneration(1), camera(1, 100.0))
            .unwrap();
        diagnostic.drain_events();
        diagnostic_peer.receive().unwrap().unwrap();
        diagnostic_peer
            .send(
                LIVE_PROTOCOL_VERSION,
                ModelGeneration(1),
                ViewerMessage::CameraFeedback(feedback.clone()),
            )
            .unwrap();
        assert_eq!(
            diagnostic.drain_events(),
            vec![LiveSceneEvent::CameraFeedback(feedback.clone())]
        );
        diagnostic_peer
            .send(
                LIVE_PROTOCOL_VERSION,
                ModelGeneration(1),
                ViewerMessage::CameraFeedback(feedback),
            )
            .unwrap();
        assert!(diagnostic.drain_events().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_adapter_publishes_a_read_only_openable_pagefile_mapping() {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile},
        };

        let session = SessionId::random();
        let mut adapter = WindowsLiveIpcAdapter::new(session).unwrap();
        let mapping_id = MappingId::random();
        let expected = b"mapped bytes";
        let name = adapter.publish_mapping(mapping_id, expected).unwrap();
        let name = wide(&name);
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
        assert!(!handle.is_null());
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, expected.len()) };
        assert!(!view.Value.is_null());
        let actual =
            unsafe { std::slice::from_raw_parts(view.Value.cast::<u8>(), expected.len()).to_vec() };
        assert_eq!(actual, expected);
        unsafe {
            UnmapViewOfFile(view);
            CloseHandle(handle);
        }
        adapter.release_mapping(mapping_id);
        let reopened = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
        assert!(reopened.is_null(), "mapping outlived every owning handle");
    }

    #[cfg(windows)]
    #[test]
    fn windows_adapter_exchanges_framed_bytes_over_its_named_pipe() {
        use std::{ptr, thread, time::Duration};
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{CreateFileW, OPEN_EXISTING, ReadFile, WriteFile},
        };

        let mut adapter = WindowsLiveIpcAdapter::new(SessionId::random()).unwrap();
        let pipe_name = wide(&adapter.pipe_name());
        let client = unsafe {
            CreateFileW(
                pipe_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert_ne!(client, INVALID_HANDLE_VALUE);

        let connected = (0..100).any(|_| {
            if matches!(
                adapter.try_next_event(),
                Ok(Some(LiveIpcAdapterEvent::Connected))
            ) {
                true
            } else {
                thread::sleep(Duration::from_millis(1));
                false
            }
        });
        assert!(connected);

        let host_frame = encode_frame(&"host-to-viewer").unwrap();
        adapter.send_frame(host_frame.clone()).unwrap();
        let mut received = vec![0_u8; host_frame.len()];
        let mut read = 0_u32;
        assert_ne!(
            unsafe {
                ReadFile(
                    client,
                    received.as_mut_ptr(),
                    received.len() as u32,
                    &mut read,
                    ptr::null_mut(),
                )
            },
            0
        );
        assert_eq!(&received[..read as usize], host_frame);

        let viewer_frame = encode_frame(&"viewer-to-host").unwrap();
        let mut written = 0_u32;
        assert_ne!(
            unsafe {
                WriteFile(
                    client,
                    viewer_frame.as_ptr(),
                    viewer_frame.len() as u32,
                    &mut written,
                    ptr::null_mut(),
                )
            },
            0
        );
        assert_eq!(written as usize, viewer_frame.len());
        let received = (0..100).find_map(|_| match adapter.try_next_event() {
            Ok(Some(LiveIpcAdapterEvent::Frame(frame))) => Some(frame),
            Ok(_) => {
                thread::sleep(Duration::from_millis(1));
                None
            }
            Err(error) => panic!("pipe receive failed: {error}"),
        });
        assert_eq!(received.as_deref(), Some(viewer_frame.as_slice()));
        unsafe {
            CloseHandle(client);
        }

        let disconnected = (0..100).any(|_| {
            if matches!(
                adapter.try_next_event(),
                Ok(Some(LiveIpcAdapterEvent::Disconnected))
            ) {
                true
            } else {
                thread::sleep(Duration::from_millis(1));
                false
            }
        });
        assert!(disconnected);

        let restarted_client = unsafe {
            CreateFileW(
                pipe_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert_ne!(restarted_client, INVALID_HANDLE_VALUE);
        let reconnected = (0..100).any(|_| {
            if matches!(
                adapter.try_next_event(),
                Ok(Some(LiveIpcAdapterEvent::Connected))
            ) {
                true
            } else {
                thread::sleep(Duration::from_millis(1));
                false
            }
        });
        assert!(reconnected);
        let restarted_frame = encode_frame(&"restarted-viewer-to-host").unwrap();
        let mut restarted_written = 0_u32;
        assert_ne!(
            unsafe {
                WriteFile(
                    restarted_client,
                    restarted_frame.as_ptr(),
                    restarted_frame.len() as u32,
                    &mut restarted_written,
                    ptr::null_mut(),
                )
            },
            0
        );
        let restarted_received = (0..100).find_map(|_| match adapter.try_next_event() {
            Ok(Some(LiveIpcAdapterEvent::Frame(frame))) => Some(frame),
            Ok(_) => {
                thread::sleep(Duration::from_millis(1));
                None
            }
            Err(error) => panic!("restarted pipe receive failed: {error}"),
        });
        assert_eq!(
            restarted_received.as_deref(),
            Some(restarted_frame.as_slice())
        );
        unsafe {
            CloseHandle(restarted_client);
        }
    }
}
