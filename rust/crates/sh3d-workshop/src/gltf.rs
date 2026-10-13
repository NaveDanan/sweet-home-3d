//! A bounded glTF 2.0 / GLB reader for generated furniture assets.
//!
//! Open-source image-to-3D models almost universally export GLB, so this
//! module turns that container into the editable [`WorkshopAsset`]. It is
//! deliberately narrow: it reads the triangle geometry, the flattened node
//! transforms, the metallic-roughness material channels, and the embedded
//! texture images that a generated asset actually carries. Anything outside
//! that scope is reported rather than silently approximated.
//!
//! Every allocation is bounded before it happens, and buffer reads are range
//! checked, because the bytes arrive from an external inference server.

use crate::asset::{
    AssetError, AssetLimits, WorkshopAsset, WorkshopMaterial, WorkshopMesh, WorkshopTexture,
};
use base64::Engine;
use glam::{Mat4, Quat, Vec2, Vec3};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

const GLB_MAGIC: u32 = 0x4654_6C67;
const GLB_JSON_CHUNK: u32 = 0x4E4F_534A;
const GLB_BIN_CHUNK: u32 = 0x004E_4942;
const GLB_HEADER_BYTES: usize = 12;
const GLB_CHUNK_HEADER_BYTES: usize = 8;

const COMPONENT_BYTE: u32 = 5120;
const COMPONENT_UNSIGNED_BYTE: u32 = 5121;
const COMPONENT_SHORT: u32 = 5122;
const COMPONENT_UNSIGNED_SHORT: u32 = 5123;
const COMPONENT_UNSIGNED_INT: u32 = 5125;
const COMPONENT_FLOAT: u32 = 5126;

const MODE_TRIANGLES: u32 = 4;
const MAX_NODE_DEPTH: usize = 256;
const MAX_EXTERNAL_URI_BYTES: usize = 1024;

/// Bounded limits applied while decoding a glTF document.
#[derive(Clone, Copy, Debug)]
pub struct GltfLimits {
    pub max_input_bytes: usize,
    pub max_nodes: usize,
    pub max_primitives: usize,
    pub asset: AssetLimits,
}

impl Default for GltfLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 512 * 1024 * 1024,
            max_nodes: 200_000,
            max_primitives: 100_000,
            asset: AssetLimits::default(),
        }
    }
}

/// A failure while decoding generated glTF content.
#[derive(Debug, Error)]
pub enum GltfError {
    #[error("glTF input is truncated or empty")]
    Truncated,
    #[error("not a glTF 2.0 binary container")]
    NotGlb,
    #[error("unsupported glTF version {0}")]
    UnsupportedVersion(u32),
    #[error("invalid glTF JSON: {0}")]
    Json(String),
    #[error("glTF buffer {0} is missing or uses an unsupported external URI")]
    ExternalBuffer(usize),
    #[error("glTF image {0} is missing or uses an unsupported external URI")]
    ExternalImage(usize),
    #[error("invalid base64 payload in glTF {0}")]
    Base64(&'static str),
    #[error("glTF {kind} index {index} is out of range")]
    IndexOutOfRange { kind: &'static str, index: usize },
    #[error("glTF accessor {0} reads outside its buffer view")]
    AccessorOutOfRange(usize),
    #[error("glTF accessor {index} has unsupported component type {component_type}")]
    UnsupportedComponentType { index: usize, component_type: u32 },
    #[error("glTF accessor {index} has unsupported type {kind:?}")]
    UnsupportedAccessorType { index: usize, kind: String },
    #[error("glTF accessor {0} uses sparse storage, which the workshop doesn't read")]
    SparseAccessor(usize),
    #[error("glTF exceeds the bounded {0}")]
    Limit(&'static str),
    #[error("glTF node hierarchy is deeper than {0} levels")]
    DepthLimit(usize),
    #[error("glTF contains unsupported active or animated content: {0}")]
    ActiveContent(&'static str),
    #[error("the generated asset contains no triangle geometry")]
    NoGeometry,
    #[error(transparent)]
    Asset(#[from] AssetError),
}

/// Non-fatal observations recorded while decoding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GltfDiagnostics {
    /// Primitives skipped because they were not triangle lists.
    pub skipped_non_triangle_primitives: usize,
    /// Primitives skipped because they carried no POSITION attribute.
    pub skipped_positionless_primitives: usize,
    /// Texture images that could not be decoded and were dropped.
    pub dropped_images: usize,
    /// Material texture channels beyond base color that were not carried over.
    pub ignored_texture_channels: Vec<String>,
}

/// A decoded glTF document.
#[derive(Clone, Debug)]
pub struct DecodedGltf {
    pub asset: WorkshopAsset,
    pub diagnostics: GltfDiagnostics,
    pub texture_bindings: Vec<GltfTextureBinding>,
    /// The `asset.generator` string the exporting tool recorded, when present.
    pub generator: Option<String>,
    /// Independent scene branches after single-child exporter wrappers.
    /// These are candidates: a user may keep a multi-part object together.
    pub groups: Vec<GltfSceneGroup>,
}

#[derive(Clone, Debug)]
pub struct GltfSceneGroup {
    pub name: String,
    pub mesh_indices: Vec<usize>,
}

impl DecodedGltf {
    /// Keeps each source branch's materials and images, without pulling in
    /// another branch's surfaces or splitting one object by material.
    pub fn separate_groups(&self) -> Vec<(String, Self)> {
        self.groups
            .iter()
            .map(|group| {
                let mut asset = WorkshopAsset {
                    meshes: group
                        .mesh_indices
                        .iter()
                        .map(|&i| self.asset.meshes[i].clone())
                        .collect(),
                    materials: Vec::new(),
                    textures: Vec::new(),
                };
                let mut materials = BTreeMap::new();
                let mut textures = BTreeMap::new();
                for mesh in &mut asset.meshes {
                    mesh.material = mesh.material.map(|old| {
                        *materials.entry(old).or_insert_with(|| {
                            let mut material = self.asset.materials[old].clone();
                            for index in [
                                &mut material.diffuse_texture,
                                &mut material.normal_texture,
                                &mut material.metallic_roughness_texture,
                                &mut material.occlusion_texture,
                                &mut material.emissive_texture,
                            ] {
                                *index = index.map(|old| {
                                    *textures.entry(old).or_insert_with(|| {
                                        asset.textures.push(self.asset.textures[old].clone());
                                        asset.textures.len() - 1
                                    })
                                });
                            }
                            asset.materials.push(material);
                            asset.materials.len() - 1
                        })
                    });
                }
                let bindings = self
                    .texture_bindings
                    .iter()
                    .filter_map(|binding| {
                        Some(GltfTextureBinding {
                            material_index: *materials.get(&binding.material_index)?,
                            texture_index: *textures.get(&binding.texture_index)?,
                            role: binding.role,
                        })
                    })
                    .collect();
                (
                    group.name.clone(),
                    Self {
                        asset,
                        diagnostics: self.diagnostics.clone(),
                        texture_bindings: bindings,
                        generator: self.generator.clone(),
                        groups: Vec::new(),
                    },
                )
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GltfTextureRole {
    BaseColor,
    Normal,
    MetallicRoughness,
    Occlusion,
    Emissive,
    Opacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GltfTextureBinding {
    pub material_index: usize,
    pub texture_index: usize,
    pub role: GltfTextureRole,
}

/// Supplies the bytes of a file a `.gltf` document references beside itself,
/// keyed by the relative path [`external_uri_relative_path`] produced.
///
/// Returning `None` rejects the reference, which is what the self-contained
/// [`decode_gltf`] entry point does for every external URI.
pub type GltfExternalFiles<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// Decodes a GLB container or a self-contained `.gltf` JSON document.
///
/// External `.bin` buffers and image files are rejected; use
/// [`decode_gltf_with_external_files`] when the document was unpacked
/// alongside them.
pub fn decode_gltf(bytes: &[u8], limits: &GltfLimits) -> Result<DecodedGltf, GltfError> {
    decode_gltf_with_external_files(bytes, limits, &|_| None)
}

/// Decodes a glTF document that may reference `.bin` buffers and images
/// sitting beside it, resolving those through `files`.
///
/// Only references that survive [`external_uri_relative_path`] reach `files`,
/// so a resolver may join the path it is given straight onto the directory the
/// document was unpacked into.
pub fn decode_gltf_with_external_files(
    bytes: &[u8],
    limits: &GltfLimits,
    files: GltfExternalFiles<'_>,
) -> Result<DecodedGltf, GltfError> {
    if bytes.len() > limits.max_input_bytes {
        return Err(GltfError::Limit("input bytes"));
    }
    if bytes.is_empty() {
        return Err(GltfError::Truncated);
    }
    let (json, binary) = split_container(bytes)?;
    let document: Document =
        serde_json::from_slice(json).map_err(|error| GltfError::Json(error.to_string()))?;
    // Sibling files arrive from the same untrusted place as the document, so
    // what the container already spent is deducted from their allowance and
    // the whole unpacked asset stays inside one budget.
    let external_budget = limits.max_input_bytes - bytes.len();
    decode_document(&document, binary, limits, external_budget, files)
}

/// Turns a glTF external reference into a relative path that is safe to join
/// onto the directory the document was unpacked into, or rejects it.
///
/// glTF URIs are percent-encoded, so `textures/base%20color.png` has to become
/// `textures/base color.png` before it will match an unpacked file. Anything
/// that could escape that directory — an absolute path, a Windows drive
/// letter, a `..` segment, or a URI carrying its own scheme such as `http:` or
/// `file:` — is rejected instead, so a hostile document cannot reach out of
/// the archive it arrived in.
pub fn external_uri_relative_path(uri: &str) -> Option<String> {
    // A scheme means the reference points somewhere other than a sibling file.
    // This is checked before decoding so that a percent-escaped colon cannot
    // reintroduce one, and only up to the first separator so that a path
    // segment legitimately containing a colon is not mistaken for a scheme.
    let leading = uri.split(['/', '\\']).next().unwrap_or(uri);
    if leading.contains(':') {
        return None;
    }
    // A fragment or query is meaningless for a file beside the document.
    let uri = uri.split(['?', '#']).next().unwrap_or_default();
    let decoded = percent_decode(uri)?;
    if decoded.starts_with('/') || decoded.starts_with('\\') {
        return None;
    }
    let mut segments = Vec::new();
    for segment in decoded.split(['/', '\\']) {
        match segment {
            // Trailing or doubled separators are noise rather than an attack.
            "" | "." => continue,
            ".." => return None,
            // A colon that survived decoding is a Windows drive letter or an
            // alternate data stream, and joining either onto the unpack
            // directory would discard it.
            _ if segment.contains(':') => return None,
            _ => segments.push(segment),
        }
    }
    let path = segments.join("/");
    if path.is_empty() || path.len() > MAX_EXTERNAL_URI_BYTES {
        return None;
    }
    Some(path)
}

/// Decodes the `%XX` escapes a glTF URI uses, rejecting malformed input and
/// any escape that would smuggle a separator or a NUL past the checks above.
fn percent_decode(uri: &str) -> Option<String> {
    if uri.len() > MAX_EXTERNAL_URI_BYTES {
        return None;
    }
    let bytes = uri.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let digits = uri.get(index + 1..index + 3)?;
                let value = u8::from_str_radix(digits, 16).ok()?;
                if value == 0 {
                    return None;
                }
                decoded.push(value);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

/// Splits a GLB container into its JSON and BIN chunks, or accepts raw JSON.
fn split_container(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), GltfError> {
    if bytes.len() < 4 || read_u32(bytes, 0)? != GLB_MAGIC {
        // A plain `.gltf` document is JSON, so accept it when it parses later.
        return if bytes.contains(&b'{') {
            Ok((bytes, None))
        } else {
            Err(GltfError::NotGlb)
        };
    }
    if bytes.len() < GLB_HEADER_BYTES {
        return Err(GltfError::Truncated);
    }
    let version = read_u32(bytes, 4)?;
    if version != 2 {
        return Err(GltfError::UnsupportedVersion(version));
    }
    // The declared total length may legitimately be shorter than the file when
    // a tool appends padding, so clamp instead of trusting it outright.
    let declared = read_u32(bytes, 8)? as usize;
    let end = declared.min(bytes.len()).max(GLB_HEADER_BYTES);

    let mut json = None;
    let mut binary = None;
    let mut offset = GLB_HEADER_BYTES;
    while offset + GLB_CHUNK_HEADER_BYTES <= end {
        let length = read_u32(bytes, offset)? as usize;
        let kind = read_u32(bytes, offset + 4)?;
        let start = offset + GLB_CHUNK_HEADER_BYTES;
        let stop = start.checked_add(length).ok_or(GltfError::Truncated)?;
        if stop > end {
            return Err(GltfError::Truncated);
        }
        match kind {
            GLB_JSON_CHUNK if json.is_none() => json = Some(&bytes[start..stop]),
            GLB_BIN_CHUNK if binary.is_none() => binary = Some(&bytes[start..stop]),
            _ => {}
        }
        // Chunks are padded to a four byte boundary.
        offset = stop + (4 - stop % 4) % 4;
    }
    json.map(|json| (json, binary)).ok_or(GltfError::Truncated)
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, GltfError> {
    bytes
        .get(offset..offset + 4)
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(GltfError::Truncated)
}

fn decode_document(
    document: &Document,
    binary: Option<&[u8]>,
    limits: &GltfLimits,
    external_budget: usize,
    files: GltfExternalFiles<'_>,
) -> Result<DecodedGltf, GltfError> {
    if !document.animations.is_empty() {
        return Err(GltfError::ActiveContent("animations"));
    }
    if !document.skins.is_empty() || document.nodes.iter().any(|node| node.skin.is_some()) {
        return Err(GltfError::ActiveContent("skeletal skins"));
    }
    if document.nodes.len() > limits.max_nodes {
        return Err(GltfError::Limit("node count"));
    }
    let buffers = resolve_buffers(document, binary, external_budget, files)?;
    let mut diagnostics = GltfDiagnostics::default();
    let (textures, image_indices) =
        decode_images(document, &buffers, limits, &mut diagnostics, files)?;
    let (materials, texture_bindings) =
        decode_materials(document, &image_indices, &mut diagnostics);

    let flattened = flattened_nodes(document, limits)?;
    let mut mesh_nodes = Vec::new();
    let mut meshes = Vec::new();
    for (node, transform) in flattened {
        let Some(mesh_index) = document.nodes[node].mesh else {
            continue;
        };
        let mesh = document
            .meshes
            .get(mesh_index)
            .ok_or(GltfError::IndexOutOfRange {
                kind: "mesh",
                index: mesh_index,
            })?;
        for (position, primitive) in mesh.primitives.iter().enumerate() {
            if meshes.len() >= limits.max_primitives {
                return Err(GltfError::Limit("primitive count"));
            }
            if primitive.mode.unwrap_or(MODE_TRIANGLES) != MODE_TRIANGLES {
                diagnostics.skipped_non_triangle_primitives += 1;
                continue;
            }
            let Some(decoded) = decode_primitive(
                document,
                &buffers,
                primitive,
                transform,
                mesh.name.as_deref().unwrap_or("mesh"),
                position,
                &mut diagnostics,
            )?
            else {
                continue;
            };
            if decoded.triangle_count() > 0 {
                mesh_nodes.push(node);
                meshes.push(decoded);
            }
        }
    }

    let mut asset = WorkshopAsset {
        meshes,
        materials,
        textures,
    };
    // Keep material indices stable for texture bindings and group extraction.
    if asset.is_empty() {
        return Err(GltfError::NoGeometry);
    }
    asset.generate_missing_normals();
    asset.validate(&limits.asset)?;
    Ok(DecodedGltf {
        asset,
        diagnostics,
        texture_bindings,
        generator: document.asset.generator.clone(),
        groups: scene_groups(document, &mesh_nodes),
    })
}

fn scene_groups(document: &Document, mesh_nodes: &[usize]) -> Vec<GltfSceneGroup> {
    let mut roots = document
        .scene
        .and_then(|i| document.scenes.get(i))
        .or_else(|| document.scenes.first())
        .map_or_else(|| root_nodes(document), |scene| scene.nodes.clone());
    let mut visited = BTreeSet::new();
    while roots.len() == 1 {
        let index = roots[0];
        if !visited.insert(index) {
            return Vec::new();
        }
        let Some(node) = document.nodes.get(index) else {
            return Vec::new();
        };
        if node.mesh.is_some() || node.children.is_empty() {
            return Vec::new();
        }
        roots = node.children.clone();
    }
    let mut assigned = BTreeSet::new();
    let groups = roots
        .into_iter()
        .filter_map(|root| {
            let mut descendants = BTreeSet::new();
            let mut stack = vec![root];
            while let Some(index) = stack.pop() {
                if !descendants.insert(index) {
                    continue;
                }
                if let Some(node) = document.nodes.get(index) {
                    stack.extend(&node.children);
                }
            }
            let mesh_indices = mesh_nodes
                .iter()
                .enumerate()
                .filter(|(i, node)| descendants.contains(node) && assigned.insert(*i))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if mesh_indices.is_empty() {
                return None;
            }
            Some(GltfSceneGroup {
                name: document.nodes[root]
                    .name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| format!("Object {}", root + 1)),
                mesh_indices,
            })
        })
        .collect::<Vec<_>>();
    if groups.len() > 1 && assigned.len() == mesh_nodes.len() {
        groups
    } else {
        Vec::new()
    }
}

/// Resolves every buffer to its bytes, accepting the GLB chunk, data URIs, and
/// `.bin` files sitting beside a `.gltf` document.
fn resolve_buffers(
    document: &Document,
    binary: Option<&[u8]>,
    external_budget: usize,
    files: GltfExternalFiles<'_>,
) -> Result<Vec<Vec<u8>>, GltfError> {
    let mut resolved = Vec::with_capacity(document.buffers.len());
    let mut remaining = external_budget;
    for (index, buffer) in document.buffers.iter().enumerate() {
        let bytes = match buffer.uri.as_deref() {
            None => binary.unwrap_or_default().to_vec(),
            Some(uri) if uri.starts_with("data:") => decode_data_uri(uri, "buffer")?,
            Some(uri) => {
                let bytes = external_uri_relative_path(uri)
                    .and_then(|path| files(&path))
                    .ok_or(GltfError::ExternalBuffer(index))?;
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or(GltfError::Limit("external buffer bytes"))?;
                bytes
            }
        };
        resolved.push(bytes);
    }
    Ok(resolved)
}

fn decode_data_uri(uri: &str, kind: &'static str) -> Result<Vec<u8>, GltfError> {
    let payload = uri
        .split_once(";base64,")
        .map(|(_, payload)| payload)
        .ok_or(GltfError::Base64(kind))?;
    base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|_| GltfError::Base64(kind))
}

/// Decodes embedded texture images, keeping only those `image` can read.
fn decode_images(
    document: &Document,
    buffers: &[Vec<u8>],
    limits: &GltfLimits,
    diagnostics: &mut GltfDiagnostics,
    files: GltfExternalFiles<'_>,
) -> Result<(Vec<WorkshopTexture>, Vec<Option<usize>>), GltfError> {
    if document.images.len() > limits.asset.max_textures {
        return Err(GltfError::Limit("image count"));
    }
    let mut textures: Vec<WorkshopTexture> = Vec::new();
    let mut indices = Vec::with_capacity(document.images.len());
    for (index, image) in document.images.iter().enumerate() {
        let bytes = match (image.uri.as_deref(), image.buffer_view) {
            (Some(uri), _) if uri.starts_with("data:") => decode_data_uri(uri, "image")?,
            (Some(uri), _) => external_uri_relative_path(uri)
                .and_then(|path| files(&path))
                .ok_or(GltfError::ExternalImage(index))?,
            (None, Some(view)) => buffer_view_bytes(document, buffers, view)?.to_vec(),
            (None, None) => {
                diagnostics.dropped_images += 1;
                indices.push(None);
                continue;
            }
        };
        if bytes.len() > limits.asset.max_texture_bytes {
            return Err(GltfError::Limit("texture bytes"));
        }
        // A texture that the renderer cannot decode would fail later during
        // catalog import, so drop it here and record why.
        if image::guess_format(&bytes).is_err() {
            diagnostics.dropped_images += 1;
            indices.push(None);
            continue;
        }
        let extension = WorkshopTexture::detected_extension(&bytes);
        let name = image
            .name
            .as_deref()
            .map(sanitize_file_stem)
            .filter(|name| !name.is_empty())
            // An unpacked document usually names its images only through the
            // file it points at, and that stem is what the user recognises.
            .or_else(|| {
                image
                    .uri
                    .as_deref()
                    .filter(|uri| !uri.starts_with("data:"))
                    .and_then(external_uri_relative_path)
                    .and_then(|path| {
                        std::path::Path::new(&path)
                            .file_stem()
                            .map(|stem| sanitize_file_stem(&stem.to_string_lossy()))
                    })
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_else(|| format!("texture-{index}"));
        let texture_index = textures
            .iter()
            .position(|texture| texture.bytes == bytes)
            .unwrap_or_else(|| {
                let index = textures.len();
                textures.push(WorkshopTexture::new(format!("{name}.{extension}"), bytes));
                index
            });
        indices.push(Some(texture_index));
    }
    Ok((textures, indices))
}

fn sanitize_file_stem(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .take(64)
        .collect()
}

fn decode_materials(
    document: &Document,
    image_indices: &[Option<usize>],
    diagnostics: &mut GltfDiagnostics,
) -> (Vec<WorkshopMaterial>, Vec<GltfTextureBinding>) {
    let mut bindings = Vec::new();
    let materials = document
        .materials
        .iter()
        .enumerate()
        .map(|(index, material)| {
            let physical = material.pbr_metallic_roughness.clone().unwrap_or_default();
            let name = material
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .map_or_else(|| format!("material-{index}"), sanitize_file_stem);
            let mut decoded = WorkshopMaterial::from_physical(
                name,
                physical.base_color_factor,
                physical.metallic_factor,
                physical.roughness_factor,
            );
            decoded.diffuse_texture = physical
                .base_color_texture
                .and_then(|reference| document.textures.get(reference.index))
                .and_then(TextureDefinition::source_image)
                .and_then(|source| image_indices.get(source).copied().flatten());
            decoded.normal_texture =
                resolved_texture(document, image_indices, material.normal_texture);
            decoded.metallic_roughness_texture =
                resolved_texture(document, image_indices, physical.metallic_roughness_texture);
            // A metallicFactor of 1 multiplies the MR texture; it does not
            // mean every texel is solid metal. Phong's scalar Kd/Ks cannot
            // represent this map. Keep its visible base colour in the Phong
            // fallback, while the original factors/maps remain in the PBR
            // manifest and original GLB for physically based renderers.
            decoded.preserve_mapped_base_color(physical.base_color_factor);
            decoded.texture_alpha =
                matches!(material.alpha_mode.as_deref(), Some("BLEND" | "MASK"));
            decoded.alpha_cutoff = (material.alpha_mode.as_deref() == Some("MASK"))
                .then_some(material.alpha_cutoff.unwrap_or(0.5).clamp(0.0, 1.0));
            if !decoded.texture_alpha {
                decoded.opacity = 1.0;
            }
            decoded.occlusion_texture =
                resolved_texture(document, image_indices, material.occlusion_texture);
            decoded.emissive_texture =
                resolved_texture(document, image_indices, material.emissive_texture);
            for (texture_index, role) in [
                (decoded.diffuse_texture, GltfTextureRole::BaseColor),
                (decoded.normal_texture, GltfTextureRole::Normal),
                (
                    decoded.metallic_roughness_texture,
                    GltfTextureRole::MetallicRoughness,
                ),
                (decoded.occlusion_texture, GltfTextureRole::Occlusion),
                (decoded.emissive_texture, GltfTextureRole::Emissive),
            ] {
                if let Some(texture_index) = texture_index {
                    bindings.push(GltfTextureBinding {
                        material_index: index,
                        texture_index,
                        role,
                    });
                }
            }
            decoded
        })
        .collect();
    diagnostics.ignored_texture_channels.clear();
    (materials, bindings)
}

fn resolved_texture(
    document: &Document,
    image_indices: &[Option<usize>],
    reference: Option<TextureReference>,
) -> Option<usize> {
    reference
        .and_then(|reference| document.textures.get(reference.index))
        .and_then(TextureDefinition::source_image)
        .and_then(|source| image_indices.get(source).copied().flatten())
}

/// Flattens the default scene into `(node index, world transform)` pairs.
fn flattened_nodes(
    document: &Document,
    limits: &GltfLimits,
) -> Result<Vec<(usize, Mat4)>, GltfError> {
    let roots = document
        .scene
        .and_then(|scene| document.scenes.get(scene))
        .map(|scene| scene.nodes.clone())
        .or_else(|| document.scenes.first().map(|scene| scene.nodes.clone()))
        // A document without a scene still has usable nodes; walking every
        // node would double-count children, so only start from the roots.
        .unwrap_or_else(|| root_nodes(document));

    let mut flattened = Vec::new();
    let mut stack = roots
        .into_iter()
        .map(|node| (node, Mat4::IDENTITY, 0usize))
        .collect::<Vec<_>>();
    let mut visited = vec![false; document.nodes.len()];
    while let Some((index, parent, depth)) = stack.pop() {
        if depth > MAX_NODE_DEPTH {
            return Err(GltfError::DepthLimit(MAX_NODE_DEPTH));
        }
        let node = document
            .nodes
            .get(index)
            .ok_or(GltfError::IndexOutOfRange {
                kind: "node",
                index,
            })?;
        // Generated documents are trees, but a malformed cycle must not hang.
        if std::mem::replace(&mut visited[index], true) {
            continue;
        }
        if flattened.len() >= limits.max_nodes {
            return Err(GltfError::Limit("node count"));
        }
        let transform = parent * node.local_transform();
        flattened.push((index, transform));
        for child in &node.children {
            stack.push((*child, transform, depth + 1));
        }
    }
    Ok(flattened)
}

fn root_nodes(document: &Document) -> Vec<usize> {
    let children = document
        .nodes
        .iter()
        .flat_map(|node| node.children.iter().copied())
        .collect::<BTreeSet<_>>();
    (0..document.nodes.len())
        .filter(|index| !children.contains(index))
        .collect()
}

fn decode_primitive(
    document: &Document,
    buffers: &[Vec<u8>],
    primitive: &Primitive,
    transform: Mat4,
    mesh_name: &str,
    position: usize,
    diagnostics: &mut GltfDiagnostics,
) -> Result<Option<WorkshopMesh>, GltfError> {
    let Some(position_accessor) = primitive.attributes.get("POSITION").copied() else {
        diagnostics.skipped_positionless_primitives += 1;
        return Ok(None);
    };
    let positions = read_vec3(document, buffers, position_accessor)?
        .into_iter()
        .map(|value| transform.transform_point3(value))
        .collect::<Vec<_>>();
    if positions.is_empty() {
        diagnostics.skipped_positionless_primitives += 1;
        return Ok(None);
    }

    // Normals follow the inverse transpose so non-uniform scaling stays correct.
    let normal_matrix = glam::Mat3::from_mat4(transform).inverse().transpose();
    let normals = match primitive.attributes.get("NORMAL").copied() {
        Some(accessor) => read_vec3(document, buffers, accessor)?
            .into_iter()
            .map(|normal| (normal_matrix * normal).try_normalize().unwrap_or(Vec3::Y))
            .collect(),
        None => Vec::new(),
    };
    let texture_coordinates = match primitive.attributes.get("TEXCOORD_0").copied() {
        Some(accessor) => read_vec2(document, buffers, accessor)?,
        None => Vec::new(),
    };

    let indices = match primitive.indices {
        Some(accessor) => read_indices(document, buffers, accessor)?,
        None => (0..positions.len() as u32).collect(),
    };
    let vertex_count = positions.len() as u32;
    // Triangle fans of a partial triangle are malformed; trim rather than fail
    // so one bad primitive doesn't lose an otherwise usable asset.
    let mut indices = indices;
    indices.truncate(indices.len() - indices.len() % 3);
    indices.retain(|index| *index < vertex_count);
    indices.truncate(indices.len() - indices.len() % 3);
    if indices.is_empty() {
        return Ok(None);
    }

    Ok(Some(WorkshopMesh {
        name: format!("{}-{position}", sanitize_file_stem(mesh_name)),
        material: primitive.material,
        // An attribute that doesn't cover every vertex is unusable, so it is
        // dropped rather than partially applied.
        normals: if normals.len() == positions.len() {
            normals
        } else {
            Vec::new()
        },
        texture_coordinates: if texture_coordinates.len() == positions.len() {
            texture_coordinates
        } else {
            Vec::new()
        },
        positions,
        indices,
    }))
}

fn buffer_view_bytes<'a>(
    document: &Document,
    buffers: &'a [Vec<u8>],
    index: usize,
) -> Result<&'a [u8], GltfError> {
    let view = document
        .buffer_views
        .get(index)
        .ok_or(GltfError::IndexOutOfRange {
            kind: "bufferView",
            index,
        })?;
    let buffer = buffers.get(view.buffer).ok_or(GltfError::IndexOutOfRange {
        kind: "buffer",
        index: view.buffer,
    })?;
    let start = view.byte_offset;
    let end = start
        .checked_add(view.byte_length)
        .ok_or(GltfError::AccessorOutOfRange(index))?;
    buffer
        .get(start..end)
        .ok_or(GltfError::AccessorOutOfRange(index))
}

/// Reads one accessor as tightly packed `f32` components.
fn read_float_components(
    document: &Document,
    buffers: &[Vec<u8>],
    index: usize,
    components: usize,
    kind: &str,
) -> Result<Vec<f32>, GltfError> {
    let accessor = document
        .accessors
        .get(index)
        .ok_or(GltfError::IndexOutOfRange {
            kind: "accessor",
            index,
        })?;
    if accessor.sparse.is_some() {
        return Err(GltfError::SparseAccessor(index));
    }
    if accessor.kind != kind {
        return Err(GltfError::UnsupportedAccessorType {
            index,
            kind: accessor.kind.clone(),
        });
    }
    let Some(view_index) = accessor.buffer_view else {
        // An accessor without a view reads as zeros by specification.
        return Ok(vec![0.0; accessor.count * components]);
    };
    let view = document
        .buffer_views
        .get(view_index)
        .ok_or(GltfError::IndexOutOfRange {
            kind: "bufferView",
            index: view_index,
        })?;
    let bytes = buffer_view_bytes(document, buffers, view_index)?;
    let component_size = component_size(index, accessor.component_type)?;
    let element_size = component_size * components;
    let stride = view.byte_stride.unwrap_or(element_size).max(element_size);

    let mut values = Vec::with_capacity(accessor.count.saturating_mul(components).min(1 << 24));
    for element in 0..accessor.count {
        let offset = accessor
            .byte_offset
            .checked_add(element.checked_mul(stride).ok_or(GltfError::Truncated)?)
            .ok_or(GltfError::Truncated)?;
        for component in 0..components {
            let at = offset + component * component_size;
            let slice = bytes
                .get(at..at + component_size)
                .ok_or(GltfError::AccessorOutOfRange(index))?;
            values.push(read_component(
                slice,
                accessor.component_type,
                accessor.normalized,
            ));
        }
    }
    Ok(values)
}

fn component_size(index: usize, component_type: u32) -> Result<usize, GltfError> {
    match component_type {
        COMPONENT_BYTE | COMPONENT_UNSIGNED_BYTE => Ok(1),
        COMPONENT_SHORT | COMPONENT_UNSIGNED_SHORT => Ok(2),
        COMPONENT_UNSIGNED_INT | COMPONENT_FLOAT => Ok(4),
        component_type => Err(GltfError::UnsupportedComponentType {
            index,
            component_type,
        }),
    }
}

fn read_component(bytes: &[u8], component_type: u32, normalized: bool) -> f32 {
    match component_type {
        COMPONENT_FLOAT => f32::from_le_bytes(bytes.try_into().unwrap_or([0; 4])),
        COMPONENT_UNSIGNED_BYTE => {
            let value = f32::from(bytes[0]);
            if normalized { value / 255.0 } else { value }
        }
        COMPONENT_BYTE => {
            let value = f32::from(bytes[0] as i8);
            if normalized {
                (value / 127.0).max(-1.0)
            } else {
                value
            }
        }
        COMPONENT_UNSIGNED_SHORT => {
            let value = f32::from(u16::from_le_bytes(bytes.try_into().unwrap_or([0; 2])));
            if normalized { value / 65_535.0 } else { value }
        }
        COMPONENT_SHORT => {
            let value = f32::from(i16::from_le_bytes(bytes.try_into().unwrap_or([0; 2])));
            if normalized {
                (value / 32_767.0).max(-1.0)
            } else {
                value
            }
        }
        COMPONENT_UNSIGNED_INT => u32::from_le_bytes(bytes.try_into().unwrap_or([0; 4])) as f32,
        _ => 0.0,
    }
}

fn read_vec3(
    document: &Document,
    buffers: &[Vec<u8>],
    index: usize,
) -> Result<Vec<Vec3>, GltfError> {
    Ok(read_float_components(document, buffers, index, 3, "VEC3")?
        .chunks_exact(3)
        .map(|value| Vec3::new(value[0], value[1], value[2]))
        .collect())
}

fn read_vec2(
    document: &Document,
    buffers: &[Vec<u8>],
    index: usize,
) -> Result<Vec<Vec2>, GltfError> {
    Ok(read_float_components(document, buffers, index, 2, "VEC2")?
        .chunks_exact(2)
        .map(|value| Vec2::new(value[0], value[1]))
        .collect())
}

fn read_indices(
    document: &Document,
    buffers: &[Vec<u8>],
    index: usize,
) -> Result<Vec<u32>, GltfError> {
    Ok(
        read_float_components(document, buffers, index, 1, "SCALAR")?
            .into_iter()
            .map(|value| value.max(0.0) as u32)
            .collect(),
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    #[serde(default)]
    asset: AssetMetadata,
    #[serde(default)]
    scene: Option<usize>,
    #[serde(default)]
    scenes: Vec<Scene>,
    #[serde(default)]
    nodes: Vec<Node>,
    #[serde(default)]
    skins: Vec<serde_json::Value>,
    #[serde(default)]
    animations: Vec<serde_json::Value>,
    #[serde(default)]
    meshes: Vec<Mesh>,
    #[serde(default)]
    materials: Vec<MaterialDefinition>,
    #[serde(default)]
    textures: Vec<TextureDefinition>,
    #[serde(default)]
    images: Vec<ImageDefinition>,
    #[serde(default)]
    accessors: Vec<Accessor>,
    #[serde(default)]
    buffer_views: Vec<BufferView>,
    #[serde(default)]
    buffers: Vec<Buffer>,
}

#[derive(Debug, Default, Deserialize)]
struct AssetMetadata {
    #[serde(default)]
    generator: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Scene {
    #[serde(default)]
    nodes: Vec<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct Node {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    mesh: Option<usize>,
    #[serde(default)]
    skin: Option<usize>,
    #[serde(default)]
    children: Vec<usize>,
    #[serde(default)]
    matrix: Option<[f32; 16]>,
    #[serde(default)]
    translation: Option<[f32; 3]>,
    #[serde(default)]
    rotation: Option<[f32; 4]>,
    #[serde(default)]
    scale: Option<[f32; 3]>,
}

impl Node {
    fn local_transform(&self) -> Mat4 {
        if let Some(matrix) = self.matrix {
            // glTF stores matrices in column-major order, like glam.
            return Mat4::from_cols_array(&matrix);
        }
        let translation = self.translation.map_or(Vec3::ZERO, Vec3::from);
        let rotation = self
            .rotation
            .map_or(Quat::IDENTITY, |value| {
                Quat::from_xyzw(value[0], value[1], value[2], value[3])
            })
            .normalize();
        let scale = self.scale.map_or(Vec3::ONE, Vec3::from);
        Mat4::from_scale_rotation_translation(scale, rotation, translation)
    }
}

#[derive(Debug, Default, Deserialize)]
struct Mesh {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    primitives: Vec<Primitive>,
}

#[derive(Debug, Default, Deserialize)]
struct Primitive {
    #[serde(default)]
    attributes: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    indices: Option<usize>,
    #[serde(default)]
    material: Option<usize>,
    #[serde(default)]
    mode: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaterialDefinition {
    #[serde(default)]
    alpha_mode: Option<String>,
    #[serde(default)]
    alpha_cutoff: Option<f32>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pbr_metallic_roughness: Option<PbrMetallicRoughness>,
    #[serde(default)]
    normal_texture: Option<TextureReference>,
    #[serde(default)]
    occlusion_texture: Option<TextureReference>,
    #[serde(default)]
    emissive_texture: Option<TextureReference>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PbrMetallicRoughness {
    #[serde(default = "default_base_color")]
    base_color_factor: [f32; 4],
    #[serde(default = "default_factor")]
    metallic_factor: f32,
    #[serde(default = "default_factor")]
    roughness_factor: f32,
    #[serde(default)]
    base_color_texture: Option<TextureReference>,
    #[serde(default)]
    metallic_roughness_texture: Option<TextureReference>,
}

impl Default for PbrMetallicRoughness {
    fn default() -> Self {
        Self {
            base_color_factor: default_base_color(),
            metallic_factor: default_factor(),
            roughness_factor: default_factor(),
            base_color_texture: None,
            metallic_roughness_texture: None,
        }
    }
}

const fn default_base_color() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}

const fn default_factor() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
struct TextureReference {
    #[serde(default)]
    index: usize,
}

#[derive(Debug, Default, Deserialize)]
struct TextureDefinition {
    #[serde(default)]
    source: Option<usize>,
    #[serde(default)]
    extensions: Option<TextureExtensions>,
}

impl TextureDefinition {
    /// Resolves the image index, honoring `EXT_texture_webp`.
    ///
    /// TRELLIS.2 exports its atlases with `extension_webp=True`, which moves
    /// the image reference into the extension block and leaves `source` unset.
    fn source_image(&self) -> Option<usize> {
        self.source.or_else(|| {
            self.extensions
                .as_ref()
                .and_then(|extensions| extensions.webp.as_ref())
                .map(|webp| webp.source)
        })
    }
}

#[derive(Debug, Default, Deserialize)]
struct TextureExtensions {
    #[serde(rename = "EXT_texture_webp", default)]
    webp: Option<TextureSource>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
struct TextureSource {
    #[serde(default)]
    source: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageDefinition {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    uri: Option<String>,
    #[serde(default)]
    buffer_view: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    #[serde(default)]
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    #[serde(default)]
    component_type: u32,
    #[serde(default)]
    count: usize,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    normalized: bool,
    #[serde(default)]
    sparse: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BufferView {
    #[serde(default)]
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    #[serde(default)]
    byte_length: usize,
    #[serde(default)]
    byte_stride: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Buffer {
    #[serde(default)]
    uri: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TriangleGlb, glb_container};

    #[test]
    fn decodes_a_binary_container_with_node_transforms_applied() {
        let glb = TriangleGlb::default()
            .with_translation([10.0, 0.0, 0.0])
            .build();
        let decoded = decode_gltf(&glb, &GltfLimits::default()).expect("decode");

        assert_eq!(decoded.asset.triangle_count(), 1);
        let bounds = decoded.asset.bounds().expect("bounds");
        // The node translation must be baked into the positions.
        assert!((bounds.minimum.x - 10.0).abs() < 1.0e-5);
        assert!((bounds.maximum.x - 11.0).abs() < 1.0e-5);
        assert_eq!(decoded.generator.as_deref(), Some("sh3d-workshop-test"));
    }

    #[test]
    fn decodes_scaled_nodes_and_keeps_normals_unit_length() {
        let glb = TriangleGlb::default().with_scale([2.0, 4.0, 1.0]).build();
        let decoded = decode_gltf(&glb, &GltfLimits::default()).expect("decode");

        let bounds = decoded.asset.bounds().expect("bounds");
        assert!((bounds.maximum.x - 2.0).abs() < 1.0e-5);
        assert!((bounds.maximum.y - 4.0).abs() < 1.0e-5);
        for normal in &decoded.asset.meshes[0].normals {
            assert!((normal.length() - 1.0).abs() < 1.0e-4);
        }
    }

    #[test]
    fn reads_metallic_roughness_channels_into_the_material() {
        let glb = TriangleGlb::default()
            .with_material([0.25, 0.5, 0.75, 1.0], 1.0, 0.25)
            .build();
        let decoded = decode_gltf(&glb, &GltfLimits::default()).expect("decode");

        let material = &decoded.asset.materials[0];
        assert!((material.metallic - 1.0).abs() < 1.0e-6);
        assert!((material.roughness - 0.25).abs() < 1.0e-6);
        // A fully metallic surface carries its color in the specular channel.
        assert!((material.specular[2] - 0.75).abs() < 1.0e-5);
        assert_eq!(material.diffuse, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn mapped_metallic_factors_preserve_colour_through_editing_and_export() {
        let fixture =
            TriangleGlb::default().with_texture(crate::testing::solid_png(2, 2, [180, 120, 70]));
        let mut document: serde_json::Value =
            serde_json::from_str(&fixture.build_json_with_data_uri()).unwrap();
        document["materials"][0]["pbrMetallicRoughness"]["metallicFactor"] = 1.0.into();
        document["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] =
            serde_json::json!([0.8, 0.6, 0.4, 1.0]);
        document["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"] =
            serde_json::json!({"index":0});
        let mut decoded = decode_gltf(
            &serde_json::to_vec(&document).unwrap(),
            &GltfLimits::default(),
        )
        .unwrap();
        let material = &mut decoded.asset.materials[0];
        assert_eq!(material.diffuse, [0.8, 0.6, 0.4]);
        assert_eq!(material.base_color(), [0.8, 0.6, 0.4, 1.0]);
        material.set_physical(0.5, 0.25);
        assert_eq!(material.base_color(), [0.8, 0.6, 0.4, 1.0]);
        material.set_base_color([0.5, 0.4, 0.3]);
        assert_eq!(material.diffuse, [0.5, 0.4, 0.3]);
        let bundle = crate::write_bundle(&decoded.asset, &crate::BundleOptions::default()).unwrap();
        let mtl = bundle
            .files
            .iter()
            .find(|(name, _)| name.ends_with(".mtl"))
            .unwrap()
            .1;
        assert!(String::from_utf8_lossy(mtl).contains("Kd 0.5 0.4 0.3"));
    }

    #[test]
    fn default_metallic_factor_does_not_erase_a_simple_rgb_texture() {
        let fixture =
            TriangleGlb::default().with_texture(crate::testing::solid_png(2, 2, [180, 120, 70]));
        let mut document: serde_json::Value =
            serde_json::from_str(&fixture.build_json_with_data_uri()).unwrap();
        document["materials"][0]["pbrMetallicRoughness"]
            .as_object_mut()
            .unwrap()
            .remove("metallicFactor");
        let mut decoded = decode_gltf(
            &serde_json::to_vec(&document).unwrap(),
            &GltfLimits::default(),
        )
        .unwrap();
        let material = &mut decoded.asset.materials[0];
        assert_eq!(material.metallic, 1.0);
        assert_eq!(material.diffuse, [1.0; 3]);
        material.set_physical(0.5, 0.6);
        assert_eq!(material.base_color(), [1.0; 4]);
    }

    #[test]
    fn rejects_documents_without_triangle_geometry() {
        let glb = TriangleGlb::default().with_mode(1).build();
        assert!(matches!(
            decode_gltf(&glb, &GltfLimits::default()),
            Err(GltfError::NoGeometry)
        ));
    }

    #[test]
    fn rejects_truncated_and_foreign_containers() {
        assert!(matches!(
            decode_gltf(&[], &GltfLimits::default()),
            Err(GltfError::Truncated)
        ));
        assert!(matches!(
            decode_gltf(b"not a model", &GltfLimits::default()),
            Err(GltfError::NotGlb)
        ));

        let mut truncated = TriangleGlb::default().build();
        truncated.truncate(GLB_HEADER_BYTES + 4);
        assert!(decode_gltf(&truncated, &GltfLimits::default()).is_err());
    }

    #[test]
    fn rejects_an_accessor_that_reads_past_its_buffer_view() {
        let glb = TriangleGlb::default().with_overlong_accessor().build();
        assert!(matches!(
            decode_gltf(&glb, &GltfLimits::default()),
            Err(GltfError::AccessorOutOfRange(_))
        ));
    }

    #[test]
    fn rejects_external_buffer_references() {
        let glb = TriangleGlb::default().with_external_buffer().build();
        assert!(matches!(
            decode_gltf(&glb, &GltfLimits::default()),
            Err(GltfError::ExternalBuffer(0))
        ));
    }

    #[test]
    fn an_unpacked_document_reads_its_sibling_buffer_and_texture() {
        let unpacked = TriangleGlb::default()
            .with_texture(crate::testing::solid_png(2, 2, [180, 140, 90]))
            .build_unpacked();
        // Without a resolver the same document is still refused, so unpacked
        // support never loosens the self-contained entry point.
        assert!(matches!(
            decode_gltf(unpacked.document.as_bytes(), &GltfLimits::default()),
            Err(GltfError::ExternalBuffer(0))
        ));

        let decoded = decode_gltf_with_external_files(
            unpacked.document.as_bytes(),
            &GltfLimits::default(),
            &|path| unpacked.resolve(path),
        )
        .expect("the unpacked document decodes");
        assert!(!decoded.asset.meshes.is_empty());
        assert_eq!(decoded.asset.textures.len(), 1);
        // The texture is named after the file it came from, not its index.
        assert_eq!(decoded.asset.textures[0].name, "wood-surface.png");
        assert!(
            decoded
                .texture_bindings
                .iter()
                .any(|binding| binding.role == GltfTextureRole::BaseColor)
        );
    }

    #[test]
    fn a_missing_sibling_file_fails_instead_of_decoding_partially() {
        let unpacked = TriangleGlb::default()
            .with_texture(crate::testing::solid_png(2, 2, [10, 20, 30]))
            .build_unpacked();
        assert!(matches!(
            decode_gltf_with_external_files(
                unpacked.document.as_bytes(),
                &GltfLimits::default(),
                &|path| (path != crate::testing::EXTERNAL_TEXTURE_PATH)
                    .then(|| unpacked.resolve(path))
                    .flatten(),
            ),
            Err(GltfError::ExternalImage(0))
        ));
    }

    #[test]
    fn an_external_buffer_shares_the_container_byte_budget() {
        let unpacked = TriangleGlb::default().build_unpacked();
        let limits = GltfLimits {
            max_input_bytes: unpacked.document.len() + 8,
            ..GltfLimits::default()
        };
        assert!(matches!(
            decode_gltf_with_external_files(unpacked.document.as_bytes(), &limits, &|path| {
                unpacked.resolve(path)
            }),
            Err(GltfError::Limit("external buffer bytes"))
        ));
    }

    #[test]
    fn external_references_that_leave_the_document_directory_are_refused() {
        for hostile in [
            "../secrets.bin",
            "..\\secrets.bin",
            "textures/../../secrets.bin",
            "%2E%2E%2Fsecrets.bin",
            "/etc/passwd",
            "\\\\host\\share\\secrets.bin",
            "C%3A/Windows/system.ini",
            "file:///etc/passwd",
            "http://example.com/model.bin",
            "data:application/octet-stream;base64,AAAA",
            "textures/nul%00.png",
            "",
            ".",
        ] {
            assert_eq!(
                external_uri_relative_path(hostile),
                None,
                "{hostile} should be refused"
            );
        }
    }

    #[test]
    fn ordinary_external_references_normalise_to_a_relative_path() {
        for (uri, expected) in [
            ("scene.bin", "scene.bin"),
            ("textures/wood%20surface.png", "textures/wood surface.png"),
            ("textures\\wood.png", "textures/wood.png"),
            ("./textures//wood.png", "textures/wood.png"),
            ("textures/wood.png?v=2", "textures/wood.png"),
        ] {
            assert_eq!(
                external_uri_relative_path(uri).as_deref(),
                Some(expected),
                "{uri} should normalise"
            );
        }
    }

    #[test]
    fn enforces_the_input_byte_limit_before_parsing() {
        let glb = TriangleGlb::default().build();
        let limits = GltfLimits {
            max_input_bytes: 8,
            ..GltfLimits::default()
        };
        assert!(matches!(
            decode_gltf(&glb, &limits),
            Err(GltfError::Limit("input bytes"))
        ));
    }

    #[test]
    fn a_cyclic_node_graph_terminates_instead_of_hanging() {
        let glb = TriangleGlb::default().with_node_cycle().build();
        // The cycle must not prevent the reachable geometry from decoding.
        let decoded = decode_gltf(&glb, &GltfLimits::default()).expect("decode");
        assert_eq!(decoded.asset.triangle_count(), 1);
    }

    #[test]
    fn plain_json_documents_with_data_uri_buffers_decode() {
        let json = TriangleGlb::default().build_json_with_data_uri();
        let decoded = decode_gltf(json.as_bytes(), &GltfLimits::default()).expect("decode");
        assert_eq!(decoded.asset.triangle_count(), 1);
    }

    #[test]
    fn rejects_animation_and_skeletal_content_before_geometry_decode() {
        for (field, value) in [
            (
                "animations",
                serde_json::json!([{"channels": [], "samplers": []}]),
            ),
            ("skins", serde_json::json!([{"joints": [0]}])),
        ] {
            let mut document: serde_json::Value =
                serde_json::from_str(&TriangleGlb::default().build_json_with_data_uri()).unwrap();
            document[field] = value;
            let bytes = serde_json::to_vec(&document).unwrap();

            assert!(matches!(
                decode_gltf(&bytes, &GltfLimits::default()),
                Err(GltfError::ActiveContent(_))
            ));
        }
    }

    #[test]
    fn records_semantic_pbr_texture_roles_and_keeps_technical_maps_attached() {
        let role_fields = [
            ("normalTexture", GltfTextureRole::Normal),
            ("occlusionTexture", GltfTextureRole::Occlusion),
            ("emissiveTexture", GltfTextureRole::Emissive),
        ];
        for (field, expected) in role_fields {
            let mut document: serde_json::Value = serde_json::from_str(
                &TriangleGlb::default()
                    .with_texture(crate::testing::solid_png(2, 2, [80, 120, 160]))
                    .build_json_with_data_uri(),
            )
            .unwrap();
            let material = &mut document["materials"][0];
            material["pbrMetallicRoughness"]
                .as_object_mut()
                .unwrap()
                .remove("baseColorTexture");
            material[field] = serde_json::json!({"index": 0});

            let decoded = decode_gltf(
                &serde_json::to_vec(&document).unwrap(),
                &GltfLimits::default(),
            )
            .unwrap();
            assert_eq!(decoded.texture_bindings[0].role, expected);
            assert_eq!(decoded.asset.textures.len(), 1);
        }
    }

    #[test]
    fn identical_image_bytes_share_one_texture_index() {
        let mut document: serde_json::Value = serde_json::from_str(
            &TriangleGlb::default()
                .with_texture(crate::testing::solid_png(2, 2, [30, 60, 90]))
                .build_json_with_data_uri(),
        )
        .unwrap();
        let duplicate = document["images"][0].clone();
        document["images"].as_array_mut().unwrap().push(duplicate);
        document["textures"] = serde_json::json!([{"source": 0}, {"source": 1}]);
        document["materials"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "second",
                "pbrMetallicRoughness": {"baseColorTexture": {"index": 1}}
            }));

        let decoded = decode_gltf(
            &serde_json::to_vec(&document).unwrap(),
            &GltfLimits::default(),
        )
        .unwrap();

        assert_eq!(decoded.asset.textures.len(), 1);
        assert_eq!(decoded.texture_bindings.len(), 2);
        assert!(
            decoded
                .texture_bindings
                .iter()
                .all(|binding| binding.texture_index == 0)
        );
    }

    #[test]
    fn glb_chunk_padding_is_skipped_between_chunks() {
        // A JSON chunk whose length is not a multiple of four must still allow
        // the BIN chunk that follows its padding to be found.
        let glb = glb_container(br#"{"asset":{"version":"2.0"}} "#, Some(&[1, 2, 3, 4]));
        assert!(matches!(
            decode_gltf(&glb, &GltfLimits::default()),
            Err(GltfError::NoGeometry)
        ));
    }
    #[test]
    fn material_alpha_modes_preserve_glass_and_opaque_semantics() {
        for (mode, texture_alpha, cutoff, opacity) in [
            ("OPAQUE", false, None, 1.0),
            ("BLEND", true, None, 0.4),
            ("MASK", true, Some(0.3), 0.4),
        ] {
            let mut document: serde_json::Value =
                serde_json::from_str(&TriangleGlb::default().build_json_with_data_uri()).unwrap();
            document["materials"][0]["alphaMode"] = serde_json::json!(mode);
            document["materials"][0]["alphaCutoff"] = serde_json::json!(0.3);
            document["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] =
                serde_json::json!([1.0, 1.0, 1.0, 0.4]);
            let decoded = decode_gltf(
                &serde_json::to_vec(&document).unwrap(),
                &GltfLimits::default(),
            )
            .unwrap();
            let material = &decoded.asset.materials[0];
            assert_eq!(material.texture_alpha, texture_alpha);
            assert_eq!(material.alpha_cutoff, cutoff);
            assert_eq!(material.opacity, opacity);
        }
    }
}
