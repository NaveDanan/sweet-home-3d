//! Deterministic Wavefront OBJ / MTL, COLLADA 1.4, 3DS, and LightWave import compatible
//! with Sweet Home 3D's Java loaders (7.5, source revision r9047).
//!
//! The importer preserves OBJ coordinates, group insertion order, Java's
//! contiguous shape batching, negative indices, polygon triangulation, lines,
//! smoothing state, explicit normals, and MTL appearance assignment. It can
//! resolve companion MTL and texture resources from a directory, an in-memory
//! resource set, or a ZIP/JAR-style archive.
//!
//! Deliberate current gaps are exposed in [`ImportDiagnostics::compatibility_gaps`]:
//! Java 3D's full built-in named material palette isn't embedded yet; image bytes are carried for a
//! bounded downstream decoder; and generated smooth normals approximate Java 3D's 90-degree
//! crease clustering by averaging incident polygon normals.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use thiserror::Error;

/// Java source used as the behavioral oracle.
pub const ORACLE_REVISION: &str = "Sweet Home 3D 7.5 r9047 OBJLoader";

/// Java COLLADA source used as the behavioral oracle.
pub const DAE_ORACLE_REVISION: &str = "Sweet Home 3D 7.5 r9047 DAELoader";

/// Java 3DS source used as the behavioral oracle.
pub const MAX3DS_ORACLE_REVISION: &str = "Sweet Home 3D 7.5 r9047 Max3DSLoader";

/// Java3D LightWave source bundled with the Sweet Home 3D source snapshot.
pub const LWS_ORACLE_REVISION: &str =
    "Sweet Home 3D 7.5 r9047 j3dutils.jar B7ED0C0C...65515 Lw3dLoader / J3dLwoParser";

/// Defensive limits applied before allocations grow with untrusted input.
#[derive(Clone, Debug)]
pub struct ImportLimits {
    pub max_input_bytes: usize,
    pub max_archive_entries: usize,
    pub max_archive_uncompressed_bytes: u64,
    pub max_vertices: usize,
    pub max_texture_coordinates: usize,
    pub max_normals: usize,
    pub max_primitives: usize,
    pub max_polygon_vertices: usize,
    pub max_materials: usize,
    pub max_logical_line_bytes: usize,
    pub max_xml_elements: usize,
    pub max_binary_chunks: usize,
    pub max_keyframe_nodes: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 256 * 1024 * 1024,
            max_archive_entries: 16_384,
            max_archive_uncompressed_bytes: 512 * 1024 * 1024,
            max_vertices: 8_000_000,
            max_texture_coordinates: 8_000_000,
            max_normals: 8_000_000,
            max_primitives: 8_000_000,
            max_polygon_vertices: 65_536,
            max_materials: 65_536,
            max_logical_line_bytes: 4 * 1024 * 1024,
            max_xml_elements: 2_000_000,
            max_binary_chunks: 2_000_000,
            max_keyframe_nodes: 1_000_000,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    pub limits: ImportLimits,
}

/// A normalized, deterministic resource set for byte or archive imports.
#[derive(Clone, Debug, Default)]
pub struct ResourceMap {
    files: BTreeMap<String, Vec<u8>>,
}

impl ResourceMap {
    pub fn insert(&mut self, name: impl AsRef<str>, bytes: Vec<u8>) -> Result<(), ImportError> {
        let name = normalize_resource_name(name.as_ref())?;
        self.files.insert(name, bytes);
        Ok(())
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        normalize_resource_name(name)
            .ok()
            .and_then(|name| self.files.get(&name))
            .map(Vec::as_slice)
    }

    /// Returns a resource with Java `Max3DSLoader`'s archive fallback, which
    /// searches texture entries case-insensitively within the same folder.
    #[must_use]
    pub fn get_case_insensitive(&self, name: &str) -> Option<&[u8]> {
        let normalized = normalize_resource_name(name).ok()?;
        self.files
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(&normalized))
            .map(|(_, bytes)| bytes.as_slice())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }
}

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("I/O error while reading {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("OBJ/MTL format error at line {line}: {message}")]
    Format { line: usize, message: String },
    #[error("DAE format error: {0}")]
    DaeFormat(String),
    #[error("3DS format error: {0}")]
    Max3dsFormat(String),
    #[error("LWS/LWOB format error: {0}")]
    LwsFormat(String),
    #[error("resource limit exceeded: {0}")]
    Limit(&'static str),
    #[error("unsafe or invalid resource name: {0}")]
    InvalidResourceName(String),
    #[error("archive contains no OBJ entry")]
    NoObjEntry,
    #[error("archive OBJ entry not found: {0}")]
    ObjEntryNotFound(String),
    #[error("archive contains no DAE entry")]
    NoDaeEntry,
    #[error("archive DAE entry not found: {0}")]
    DaeEntryNotFound(String),
    #[error("archive contains no 3DS entry")]
    No3dsEntry,
    #[error("archive 3DS entry not found: {0}")]
    ThreeDsEntryNotFound(String),
    #[error("archive contains no LWS entry")]
    NoLwsEntry,
    #[error("archive LWS entry not found: {0}")]
    LwsEntryNotFound(String),
    #[error("polygon triangulation failed at OBJ line {0}")]
    Triangulation(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedModel {
    pub groups: Vec<ImportedGroup>,
    pub materials: Vec<Material>,
    pub bounds: Option<ModelBounds>,
    pub diagnostics: ImportDiagnostics,
}

impl ImportedModel {
    /// Stable FNV-1a digest over semantic geometry and appearance values.
    /// This intentionally excludes source paths and warning prose.
    #[must_use]
    pub fn canonical_hash(&self) -> u64 {
        let mut hash = SemanticHasher::default();
        hash.text("sh3d-import-v1");
        hash.usize(self.materials.len());
        for material in &self.materials {
            material.hash_into(&mut hash);
        }
        hash.usize(self.groups.len());
        for group in &self.groups {
            hash.text(&group.name);
            hash.usize(group.shapes.len());
            for shape in &group.shapes {
                hash.text(&shape.name);
                hash.text(&shape.material);
                hash.byte(u8::from(shape.generated_texture_coordinates));
                match &shape.geometry {
                    ImportedGeometry::Triangles(mesh) => {
                        hash.byte(0);
                        hash.byte(u8::from(mesh.smooth));
                        hash.byte(u8::from(mesh.supplied_normals));
                        hash.usize(mesh.vertices.len());
                        for vertex in &mesh.vertices {
                            hash.vec3(vertex.position);
                            hash.vec3(vertex.normal);
                            hash.option_vec2(vertex.texture_coordinate);
                        }
                        hash.usize(mesh.indices.len());
                        for index in &mesh.indices {
                            hash.bytes(&index.to_le_bytes());
                        }
                    }
                    ImportedGeometry::Lines(lines) => {
                        hash.byte(1);
                        hash.usize(lines.strips.len());
                        for strip in &lines.strips {
                            hash.bytes(&(strip.len() as u64).to_le_bytes());
                            for vertex in strip {
                                hash.vec3(vertex.position);
                                hash.option_vec2(vertex.texture_coordinate);
                            }
                        }
                    }
                }
            }
        }
        hash.0
    }

    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.groups
            .iter()
            .flat_map(|group| &group.shapes)
            .map(|shape| match &shape.geometry {
                ImportedGeometry::Triangles(mesh) => mesh.indices.len() / 3,
                ImportedGeometry::Lines(_) => 0,
            })
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedGroup {
    pub name: String,
    pub shapes: Vec<ImportedShape>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedShape {
    /// Java names the first shape after its group and later batches `group_i`,
    /// where `i` is the batch's first source-geometry index.
    pub name: String,
    /// Resolved material name. Unknown OBJ names resolve to `default` as in Java.
    pub material: String,
    pub generated_texture_coordinates: bool,
    pub geometry: ImportedGeometry,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImportedGeometry {
    Triangles(TriangleMesh),
    Lines(LineMesh),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TriangleMesh {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
    pub smooth: bool,
    pub supplied_normals: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub texture_coordinate: Option<Vec2>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineMesh {
    pub strips: Vec<Vec<LineVertex>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineVertex {
    pub position: Vec3,
    pub texture_coordinate: Option<Vec2>,
}

/// Explicit authoring intent; Ni or legacy glass names alone do not imply it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum OpticalSurfaceMode {
    Thin,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalSurface {
    pub mode: OpticalSurfaceMode,
    pub index_of_refraction: f32,
}

impl OpticalSurface {
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.index_of_refraction.is_finite() && (1.0..=3.0).contains(&self.index_of_refraction)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub shininess: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub optical_density: Option<f32>,
    pub optical_surface_mode: Option<OpticalSurfaceMode>,
    pub sharpness: Option<f32>,
    pub illumination_model: Option<i32>,
    pub lighting_enabled: bool,
    pub opacity: f32,
    pub diffuse_map: Option<TextureResource>,
    pub normal_map: Option<TextureResource>,
    pub roughness_map: Option<TextureResource>,
    pub metallic_map: Option<TextureResource>,
    pub occlusion_map: Option<TextureResource>,
    /// Authored linear HDR emission. None retains map-only unit gain and the
    /// unlit fallback when no emission map exists. Values are not normalized.
    pub emissive_color_linear: Option<[f32; 3]>,
    pub emissive_map: Option<TextureResource>,
    pub opacity_map: Option<TextureResource>,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: "default".into(),
            ambient: [0.4; 3],
            diffuse: [0.7102, 0.7020, 0.6531],
            specular: [0.3; 3],
            shininess: 128.0,
            roughness: 0.0,
            metallic: 0.0,
            optical_density: None,
            optical_surface_mode: None,
            sharpness: None,
            illumination_model: Some(2),
            lighting_enabled: true,
            opacity: 1.0,
            diffuse_map: None,
            normal_map: None,
            roughness_map: None,
            metallic_map: None,
            occlusion_map: None,
            emissive_color_linear: None,
            emissive_map: None,
            opacity_map: None,
        }
    }
}

impl Material {
    fn java3d_default(name: String) -> Self {
        Self {
            name,
            ambient: [0.2; 3],
            diffuse: [1.0; 3],
            specular: [1.0; 3],
            shininess: 64.0,
            roughness: 1.0 - (64.0_f32 / 128.0).sqrt(),
            metallic: 0.0,
            optical_density: None,
            optical_surface_mode: None,
            sharpness: None,
            illumination_model: None,
            lighting_enabled: true,
            opacity: 1.0,
            diffuse_map: None,
            normal_map: None,
            roughness_map: None,
            metallic_map: None,
            occlusion_map: None,
            emissive_color_linear: None,
            emissive_map: None,
            opacity_map: None,
        }
    }

    fn hash_into(&self, hash: &mut SemanticHasher) {
        hash.text(&self.name);
        for value in self
            .ambient
            .iter()
            .chain(self.diffuse.iter())
            .chain(self.specular.iter())
        {
            hash.bytes(&value.to_bits().to_le_bytes());
        }
        hash.bytes(&self.shininess.to_bits().to_le_bytes());
        hash.bytes(&self.roughness.to_bits().to_le_bytes());
        hash.bytes(&self.metallic.to_bits().to_le_bytes());
        hash.option_f32(self.optical_density);
        hash.option_f32(self.sharpness);
        match self.illumination_model {
            Some(value) => {
                hash.byte(1);
                hash.bytes(&value.to_le_bytes());
            }
            None => hash.byte(0),
        }
        hash.byte(u8::from(self.lighting_enabled));
        hash.bytes(&self.opacity.to_bits().to_le_bytes());
        for map in [
            &self.diffuse_map,
            &self.normal_map,
            &self.roughness_map,
            &self.metallic_map,
            &self.occlusion_map,
            &self.emissive_map,
            &self.opacity_map,
        ] {
            if let Some(map) = map {
                hash.byte(1);
                hash.text(&map.name);
                hash.bytes(&map.byte_len.to_le_bytes());
                hash.bytes(&map.content_hash.to_le_bytes());
            } else {
                hash.byte(0);
            }
        }
        // Absent emission keeps the historical semantic bytes unchanged.
        if let Some(color) = self.emissive_color_linear {
            hash.text("authored-linear-emission");
            for value in color {
                hash.bytes(&value.to_bits().to_le_bytes());
            }
        }
        if let Some(mode) = self.optical_surface_mode {
            hash.text("authored-optical-surface");
            hash.byte(mode as u8);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureResource {
    pub name: String,
    pub byte_len: u64,
    pub content_hash: u64,
    /// Bounded bytes resolved by the same directory/archive lookup as Java's
    /// `OBJLoader.readTexture`. Decoding remains a consumer responsibility.
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelBounds {
    pub minimum: Vec3,
    pub maximum: Vec3,
    pub size: Vec3,
    pub largest_dimension: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportWarning {
    pub line: Option<usize>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportDiagnostics {
    pub source_name: String,
    pub source_bytes: u64,
    pub positions_read: usize,
    pub texture_coordinates_read: usize,
    pub normals_read: usize,
    pub source_primitives: usize,
    pub warnings: Vec<ImportWarning>,
    pub compatibility_gaps: &'static [&'static str],
}

const COMPATIBILITY_GAPS: &[&str] = &[
    "Java 3D's complete built-in named material palette isn't embedded; unknown names use default",
    "texture resources are resolved and carried but image pixels are decoded by consumers",
    "generated smooth normals average incident polygons without Java 3D's exact crease clustering",
    "map_Kd options are ignored exactly like OBJLoader; only its last-word/whole-name lookup is retained",
];

/// Imports an OBJ and resolves resources relative to its directory.
pub fn import_obj_path(
    path: impl AsRef<Path>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let path = path.as_ref();
    let bytes = read_limited_file(path, options.limits.max_input_bytes)?;
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let source_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model.obj");
    parse_obj(&bytes, source_name, options, |name| {
        read_relative_resource(root, name, options.limits.max_input_bytes)
    })
}

/// Imports OBJ bytes with companion resources supplied under normalized names.
pub fn import_obj_bytes(
    bytes: &[u8],
    source_name: &str,
    resources: &ResourceMap,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if bytes.len() > options.limits.max_input_bytes {
        return Err(ImportError::Limit("OBJ input bytes"));
    }
    let source_name = normalize_resource_name(source_name)?;
    parse_obj(bytes, &source_name, options, |name| {
        resources.get(name).map(<[u8]>::to_vec)
    })
}

/// Imports an OBJ stored in a ZIP/JAR archive. If `obj_entry` is absent, the
/// first `.obj` entry in archive order is selected. A KMZ containing only DAE
/// returns [`ImportError::NoObjEntry`] rather than silently using another loader.
pub fn import_obj_archive<R: Read + Seek>(
    reader: R,
    obj_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let mut archive = zip::ZipArchive::new(reader)?;
    if archive.len() > options.limits.max_archive_entries {
        return Err(ImportError::Limit("archive entry count"));
    }
    let mut resources = ResourceMap::default();
    let mut archive_order = Vec::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        total = total
            .checked_add(entry.size())
            .ok_or(ImportError::Limit("archive uncompressed bytes"))?;
        if total > options.limits.max_archive_uncompressed_bytes {
            return Err(ImportError::Limit("archive uncompressed bytes"));
        }
        let name = normalize_resource_name(entry.name())?;
        let size =
            usize::try_from(entry.size()).map_err(|_| ImportError::Limit("archive entry bytes"))?;
        if size > options.limits.max_input_bytes {
            return Err(ImportError::Limit("archive entry bytes"));
        }
        let mut bytes = Vec::with_capacity(size);
        let read_limit =
            u64::try_from(options.limits.max_input_bytes.saturating_add(1)).unwrap_or(u64::MAX);
        entry
            .take(read_limit)
            .read_to_end(&mut bytes)
            .map_err(|source| ImportError::Io {
                path: PathBuf::from(&name),
                source,
            })?;
        if bytes.len() > options.limits.max_input_bytes {
            return Err(ImportError::Limit("archive entry bytes"));
        }
        archive_order.push(name.clone());
        resources.files.insert(name, bytes);
    }
    let selected = if let Some(entry) = obj_entry {
        let entry = normalize_resource_name(entry)?;
        if resources.files.contains_key(&entry) {
            entry
        } else {
            return Err(ImportError::ObjEntryNotFound(entry));
        }
    } else {
        archive_order
            .into_iter()
            .find(|name| name.to_ascii_lowercase().ends_with(".obj"))
            .ok_or(ImportError::NoObjEntry)?
    };
    let bytes = resources
        .files
        .get(&selected)
        .expect("selected archive entry exists")
        .clone();
    import_obj_bytes(&bytes, &selected, &resources, options)
}

/// Convenience wrapper for a ZIP already held in memory.
pub fn import_obj_archive_bytes(
    bytes: &[u8],
    obj_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        > options.limits.max_archive_uncompressed_bytes
    {
        return Err(ImportError::Limit("archive input bytes"));
    }
    import_obj_archive(Cursor::new(bytes), obj_entry, options)
}

/// Imports a COLLADA 1.4 model and resolves image resources relative to it.
pub fn import_dae_path(
    path: impl AsRef<Path>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let path = path.as_ref();
    let bytes = read_limited_file(path, options.limits.max_input_bytes)?;
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let source_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model.dae");
    dae::parse_dae(&bytes, source_name, options, |name| {
        read_relative_resource(root, name, options.limits.max_input_bytes)
    })
}

/// Imports COLLADA bytes with companion resources supplied under normalized names.
pub fn import_dae_bytes(
    bytes: &[u8],
    source_name: &str,
    resources: &ResourceMap,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if bytes.len() > options.limits.max_input_bytes {
        return Err(ImportError::Limit("DAE input bytes"));
    }
    let source_name = normalize_resource_name(source_name)?;
    dae::parse_dae(bytes, &source_name, options, |name| {
        resources.get(name).map(<[u8]>::to_vec)
    })
}

/// Imports a DAE stored in a ZIP/KMZ archive. The first `.dae` entry in archive
/// order is selected unless `dae_entry` explicitly names one.
pub fn import_dae_archive<R: Read + Seek>(
    reader: R,
    dae_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let (resources, order) = read_archive_resources(reader, options)?;
    let selected = if let Some(entry) = dae_entry {
        let entry = normalize_resource_name(entry)?;
        if resources.files.contains_key(&entry) {
            entry
        } else {
            return Err(ImportError::DaeEntryNotFound(entry));
        }
    } else {
        order
            .into_iter()
            .find(|name| name.to_ascii_lowercase().ends_with(".dae"))
            .ok_or(ImportError::NoDaeEntry)?
    };
    let bytes = resources
        .files
        .get(&selected)
        .expect("selected archive entry exists")
        .clone();
    import_dae_bytes(&bytes, &selected, &resources, options)
}

/// Convenience wrapper for a ZIP or KMZ already held in memory.
pub fn import_dae_archive_bytes(
    bytes: &[u8],
    dae_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        > options.limits.max_archive_uncompressed_bytes
    {
        return Err(ImportError::Limit("archive input bytes"));
    }
    import_dae_archive(Cursor::new(bytes), dae_entry, options)
}

/// Imports a 3DS model and resolves texture resources relative to it.
pub fn import_3ds_path(
    path: impl AsRef<Path>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let path = path.as_ref();
    let bytes = read_limited_file(path, options.limits.max_input_bytes)?;
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let source_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model.3ds");
    max3ds::parse_max3ds(&bytes, source_name, options, |name| {
        read_relative_resource(root, name, options.limits.max_input_bytes).or_else(|| {
            read_relative_resource_ignore_case(root, name, options.limits.max_input_bytes)
        })
    })
}

/// Imports 3DS bytes with companion resources supplied under normalized names.
pub fn import_3ds_bytes(
    bytes: &[u8],
    source_name: &str,
    resources: &ResourceMap,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if bytes.len() > options.limits.max_input_bytes {
        return Err(ImportError::Limit("3DS input bytes"));
    }
    let source_name = normalize_resource_name(source_name)?;
    max3ds::parse_max3ds(bytes, &source_name, options, |name| {
        resources.get_case_insensitive(name).map(<[u8]>::to_vec)
    })
}

/// Imports a 3DS entry from a ZIP/JAR archive, selecting the first `.3ds`
/// entry in archive order unless `three_ds_entry` is supplied.
pub fn import_3ds_archive<R: Read + Seek>(
    reader: R,
    three_ds_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let (resources, order) = read_archive_resources(reader, options)?;
    let selected = if let Some(entry) = three_ds_entry {
        let entry = normalize_resource_name(entry)?;
        resources
            .files
            .keys()
            .find(|name| name.eq_ignore_ascii_case(&entry))
            .cloned()
            .ok_or(ImportError::ThreeDsEntryNotFound(entry))?
    } else {
        order
            .into_iter()
            .find(|name| name.to_ascii_lowercase().ends_with(".3ds"))
            .ok_or(ImportError::No3dsEntry)?
    };
    let bytes = resources
        .files
        .get(&selected)
        .expect("selected archive entry exists")
        .clone();
    import_3ds_bytes(&bytes, &selected, &resources, options)
}

/// Convenience wrapper for a ZIP already held in memory.
pub fn import_3ds_archive_bytes(
    bytes: &[u8],
    three_ds_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        > options.limits.max_archive_uncompressed_bytes
    {
        return Err(ImportError::Limit("archive input bytes"));
    }
    import_3ds_archive(Cursor::new(bytes), three_ds_entry, options)
}

/// Imports a LightWave Scene and resolves its classic `FORM/LWOB` objects and
/// images. Animation is projected at the first motion key; exact omissions are
/// returned in [`ImportDiagnostics::compatibility_gaps`].
pub fn import_lws_path(
    path: impl AsRef<Path>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let path = path.as_ref();
    let bytes = read_limited_file(path, options.limits.max_input_bytes)?;
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let source_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("model.lws");
    lws::parse_lws(&bytes, source_name, options, |name| {
        read_relative_resource(root, name, options.limits.max_input_bytes).or_else(|| {
            read_relative_resource_ignore_case(root, name, options.limits.max_input_bytes)
        })
    })
}

/// Imports LightWave Scene bytes with companion LWOB / image resources supplied
/// by normalized name. Relative resources use case-insensitive archive-style
/// fallback for numeric and multipart SH3D content.
pub fn import_lws_bytes(
    bytes: &[u8],
    source_name: &str,
    resources: &ResourceMap,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if bytes.len() > options.limits.max_input_bytes {
        return Err(ImportError::Limit("LWS input bytes"));
    }
    let source_name = normalize_resource_name(source_name)?;
    lws::parse_lws(bytes, &source_name, options, |name| {
        resources.get_case_insensitive(name).map(<[u8]>::to_vec)
    })
}

/// Imports the first LightWave Scene in archive order unless one is selected.
pub fn import_lws_archive<R: Read + Seek>(
    reader: R,
    lws_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    let (resources, order) = read_archive_resources(reader, options)?;
    let selected = if let Some(entry) = lws_entry {
        let entry = normalize_resource_name(entry)?;
        resources
            .files
            .keys()
            .find(|name| name.eq_ignore_ascii_case(&entry))
            .cloned()
            .ok_or(ImportError::LwsEntryNotFound(entry))?
    } else {
        order
            .into_iter()
            .find(|name| name.to_ascii_lowercase().ends_with(".lws"))
            .ok_or(ImportError::NoLwsEntry)?
    };
    let bytes = resources
        .files
        .get(&selected)
        .expect("selected archive entry exists")
        .clone();
    import_lws_bytes(&bytes, &selected, &resources, options)
}

/// Convenience wrapper for a ZIP/JAR-style archive already held in memory.
pub fn import_lws_archive_bytes(
    bytes: &[u8],
    lws_entry: Option<&str>,
    options: &ImportOptions,
) -> Result<ImportedModel, ImportError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX)
        > options.limits.max_archive_uncompressed_bytes
    {
        return Err(ImportError::Limit("archive input bytes"));
    }
    import_lws_archive(Cursor::new(bytes), lws_entry, options)
}

fn read_archive_resources<R: Read + Seek>(
    reader: R,
    options: &ImportOptions,
) -> Result<(ResourceMap, Vec<String>), ImportError> {
    let mut archive = zip::ZipArchive::new(reader)?;
    if archive.len() > options.limits.max_archive_entries {
        return Err(ImportError::Limit("archive entry count"));
    }
    let mut resources = ResourceMap::default();
    let mut archive_order = Vec::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        total = total
            .checked_add(entry.size())
            .ok_or(ImportError::Limit("archive uncompressed bytes"))?;
        if total > options.limits.max_archive_uncompressed_bytes {
            return Err(ImportError::Limit("archive uncompressed bytes"));
        }
        let name = normalize_resource_name(entry.name())?;
        let size =
            usize::try_from(entry.size()).map_err(|_| ImportError::Limit("archive entry bytes"))?;
        if size > options.limits.max_input_bytes {
            return Err(ImportError::Limit("archive entry bytes"));
        }
        let mut bytes = Vec::with_capacity(size);
        let read_limit =
            u64::try_from(options.limits.max_input_bytes.saturating_add(1)).unwrap_or(u64::MAX);
        entry
            .take(read_limit)
            .read_to_end(&mut bytes)
            .map_err(|source| ImportError::Io {
                path: PathBuf::from(&name),
                source,
            })?;
        if bytes.len() > options.limits.max_input_bytes {
            return Err(ImportError::Limit("archive entry bytes"));
        }
        archive_order.push(name.clone());
        resources.files.insert(name, bytes);
    }
    Ok((resources, archive_order))
}

fn read_limited_file(path: &Path, limit: usize) -> Result<Vec<u8>, ImportError> {
    let metadata = fs::metadata(path).map_err(|source| ImportError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if metadata.len() > limit as u64 {
        return Err(ImportError::Limit("input bytes"));
    }
    let bytes = fs::read(path).map_err(|source| ImportError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if bytes.len() > limit {
        return Err(ImportError::Limit("input bytes"));
    }
    Ok(bytes)
}

fn read_relative_resource(root: &Path, name: &str, limit: usize) -> Option<Vec<u8>> {
    let normalized = normalize_resource_name(name).ok()?;
    let mut path = root.to_path_buf();
    for component in normalized.split('/') {
        path.push(component);
    }
    read_limited_file(&path, limit).ok()
}

fn read_relative_resource_ignore_case(root: &Path, name: &str, limit: usize) -> Option<Vec<u8>> {
    let normalized = normalize_resource_name(name).ok()?;
    let (parent, file_name) = normalized.rsplit_once('/').unwrap_or(("", &normalized));
    let mut directory = root.to_path_buf();
    for component in parent.split('/').filter(|component| !component.is_empty()) {
        directory.push(component);
    }
    let found = fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(file_name)
        })?;
    read_limited_file(&found.path(), limit).ok()
}

fn normalize_resource_name(name: &str) -> Result<String, ImportError> {
    let replaced = name.replace('\\', "/");
    if replaced.starts_with('/') || replaced.contains(':') {
        return Err(ImportError::InvalidResourceName(name.into()));
    }
    let mut components = Vec::new();
    for component in replaced.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if components.pop().is_none() {
                    return Err(ImportError::InvalidResourceName(name.into()));
                }
            }
            value => components.push(value),
        }
    }
    if components.is_empty() {
        return Err(ImportError::InvalidResourceName(name.into()));
    }
    Ok(components.join("/"))
}

fn resolve_resource_name(base: &str, relative: &str) -> Result<String, ImportError> {
    let parent = base.rsplit_once('/').map_or("", |(parent, _)| parent);
    let joined = if parent.is_empty() {
        relative.to_owned()
    } else {
        format!("{parent}/{relative}")
    };
    normalize_resource_name(&joined)
}

struct SemanticHasher(u64);

impl Default for SemanticHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl SemanticHasher {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn byte(&mut self, byte: u8) {
        self.bytes(&[byte]);
    }

    fn text(&mut self, value: &str) {
        self.bytes(&(value.len() as u64).to_le_bytes());
        self.bytes(value.as_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.bytes(&(value as u64).to_le_bytes());
    }

    fn vec3(&mut self, value: Vec3) {
        for component in value.to_array() {
            self.bytes(&component.to_bits().to_le_bytes());
        }
    }

    fn option_vec2(&mut self, value: Option<Vec2>) {
        if let Some(value) = value {
            self.byte(1);
            for component in value.to_array() {
                self.bytes(&component.to_bits().to_le_bytes());
            }
        } else {
            self.byte(0);
        }
    }

    fn option_f32(&mut self, value: Option<f32>) {
        if let Some(value) = value {
            self.byte(1);
            self.bytes(&value.to_bits().to_le_bytes());
        } else {
            self.byte(0);
        }
    }
}

mod dae;
mod lws;
mod max3ds;
mod parser;
use parser::parse_obj;
