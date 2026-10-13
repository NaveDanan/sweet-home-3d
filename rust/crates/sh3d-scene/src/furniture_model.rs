//! Furniture model projection derived from `ModelManager` and
//! `HomePieceOfFurniture3D` in Sweet Home 3D r9047.
//!
//! OBJ, COLLADA 1.4 / KMZ, 3DS, and classic LWS/LWOB are implemented through
//! `sh3d-import` with content-signature detection for numeric SH3D entries.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use glam::{Mat3, Mat4, Vec2, Vec3};
use sh3d_content::ContentRef;
use sh3d_core::{FurnitureKind, Home, HomeMaterial, HomePieceOfFurniture, ObjectId};
use sh3d_import::{
    ImportOptions, ImportedGeometry, ImportedModel, Material, ResourceMap,
    import_3ds_archive_bytes, import_3ds_bytes, import_dae_archive_bytes, import_dae_bytes,
    import_lws_archive_bytes, import_lws_bytes, import_obj_archive_bytes, import_obj_bytes,
};

use crate::surface_texture::{scaled_transform, unscaled_transform};
use crate::texture::{content_hash64, decode_texture};
use crate::{SceneModelTexture, SceneTextureIssue, SceneTextureTransform, TextureDecodeOptions};

const MINIMUM_MODEL_SIZE: f32 = 0.001;

/// Explicit boundaries of the current renderer-neutral model projection.
pub const FURNITURE_MODEL_COMPATIBILITY_GAPS: &[&str] = &[
    "LWS motion/keyframe hierarchies are flattened after Lw3dLoader's first-frame transforms",
    "LWS accepts classic FORM/LWOB only; LWO2, sequences, bones, scene lights/cameras/fog/backdrop, and procedural textures aren't represented",
    "LWS surface luminosity and ObjDissolve aren't mapped to emission radiance or per-instance dissolve",
    "COLLADA is flattened after DAELoader transforms; named deformable node hierarchy edits aren't retained",
    "3DS keyframe hierarchies are flattened after Max3DSLoader's first-frame transforms",
    "HIDE_EDGE_COLOR_MATERIAL and non-default source polygon cull modes aren't represented yet",
];

#[derive(Clone, Debug, Default)]
pub struct FurnitureModelOptions {
    pub import: ImportOptions,
    pub texture_decode: TextureDecodeOptions,
}

/// Fully owned content returned by a renderer-independent resolver.
/// `source_name` is the path visible within `resources`, not a host path.
#[derive(Clone, Debug)]
pub struct ResolvedModelContent {
    pub source_name: String,
    pub bytes: Vec<u8>,
    pub resources: ResourceMap,
    /// Java `Content.getSize()`, which includes multipart siblings.
    pub logical_size: u64,
}

impl ResolvedModelContent {
    #[must_use]
    pub fn new(
        source_name: impl Into<String>,
        bytes: Vec<u8>,
        resources: ResourceMap,
        logical_size: u64,
    ) -> Self {
        Self {
            source_name: source_name.into(),
            bytes,
            resources,
            logical_size,
        }
    }
}

/// Resolves the logical `ContentProperty` string stored on furniture.
/// Implementations may read a `.sh3d`, a catalog cache, or application storage.
pub trait ModelContentResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String>;

    /// Resolves a standalone `HomeTexture` image. The default keeps existing
    /// resolvers source-compatible and uses their general multipart lookup.
    fn resolve_texture(&self, locator: &str) -> Result<Vec<u8>, String> {
        self.resolve_model(locator).map(|content| content.bytes)
    }
}

/// Read-only resolver for numeric and multipart entries in a `.sh3d` archive.
/// It uses `HomeURLContent` top-level-directory scope, so a locator such as
/// `9/texturableBox.obj` receives `9/texturableBox.mtl` as a sibling resource.
///
/// Furniture dropped from the catalog keeps pointing at its original library
/// until the home is saved, so absolute paths, `file:` URLs and `jar:...!/entry`
/// URLs are resolved against that external location with the multipart scope
/// Java's `ResourceURLContent` uses. Without those, every catalog piece would
/// fail to resolve and fall back to its untextured bounding box.
#[derive(Clone, Debug)]
pub struct Sh3dArchiveModelResolver {
    archive: Option<PathBuf>,
    embedded: std::sync::Arc<std::sync::Mutex<sh3d_content::EmbeddedContentCache>>,
}

impl Sh3dArchiveModelResolver {
    #[must_use]
    pub fn new(archive: impl Into<PathBuf>) -> Self {
        Self {
            archive: Some(archive.into()),
            embedded: Default::default(),
        }
    }

    /// Resolver for a home that has no `.sh3d` file yet. Only self-describing
    /// locators (absolute paths and URLs) can be resolved.
    #[must_use]
    pub fn external() -> Self {
        Self {
            archive: None,
            embedded: Default::default(),
        }
    }

    #[must_use]
    pub fn archive(&self) -> Option<&Path> {
        self.archive.as_deref()
    }

    fn content_ref(&self, locator: &str) -> Result<ContentRef, String> {
        if has_url_scheme(locator) {
            let content = ContentRef::parse_url(locator).map_err(|error| error.to_string())?;
            return Ok(match content.locator() {
                // `parse_url` yields single-entry scope; catalog libraries store
                // each model beside its `.mtl` and textures in one directory.
                sh3d_content::ContentLocator::ZipEntry { archive, entry } => {
                    ContentRef::multipart_zip_entry(archive, entry)
                }
                sh3d_content::ContentLocator::File(path) => ContentRef::multipart_file(path),
                sh3d_content::ContentLocator::Url(_) => content,
            });
        }
        let path = Path::new(locator);
        if path.is_absolute() {
            return Ok(ContentRef::multipart_file(path));
        }
        self.archive
            .as_ref()
            .map(|archive| ContentRef::home_entry(archive, locator))
            .ok_or_else(|| {
                format!("model entry {locator:?} needs a home archive that hasn't been saved yet")
            })
    }
}

/// Java's `URLContent` treats any `scheme:` prefix as a URL. A bare Windows
/// drive letter is a path, not a scheme, so single-character prefixes are not
/// accepted here.
fn has_url_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(scheme, _)| {
        let mut bytes = scheme.bytes();
        bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
            && scheme.len() > 1
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

impl ModelContentResolver for Sh3dArchiveModelResolver {
    fn resolve_model(&self, locator: &str) -> Result<ResolvedModelContent, String> {
        let content = self.content_ref(locator)?;
        let (logical_size, embedded) = self
            .embedded
            .lock()
            .map_err(|_| "model content cache lock poisoned".to_owned())?
            .read(&content)
            .map_err(|error| error.to_string())?;
        let selected_suffix = embedded.selected_suffix.trim_start_matches('/');
        let source_name = if selected_suffix.is_empty() {
            locator
                .rsplit_once('/')
                .map_or(locator, |(_, name)| name)
                .to_owned()
        } else {
            selected_suffix.to_owned()
        };
        let selected_entry_suffix = embedded.selected_suffix.as_str();
        let mut selected = None;
        let mut resources = ResourceMap::default();
        for entry in embedded.entries {
            let name = entry.suffix.trim_start_matches('/');
            let is_selected = entry.suffix == selected_entry_suffix
                || selected_entry_suffix.is_empty() && entry.suffix.is_empty();
            if is_selected {
                selected = Some(entry.bytes.clone());
            }
            let resource_name = if name.is_empty() { &source_name } else { name };
            resources
                .insert(resource_name, entry.bytes)
                .map_err(|error| error.to_string())?;
        }
        let bytes =
            selected.ok_or_else(|| format!("selected model entry {locator:?} is absent"))?;
        Ok(ResolvedModelContent::new(
            source_name,
            bytes,
            resources,
            logical_size,
        ))
    }

    /// A standalone image never needs its siblings, so it is read directly
    /// instead of paying for the multipart directory walk `resolve_model` does.
    fn resolve_texture(&self, locator: &str) -> Result<Vec<u8>, String> {
        self.content_ref(locator)?
            .read_bytes()
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ModelCullFace {
    Back,
    Front,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ModelPrimitive {
    Triangles,
    LineStrips,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneModelVertex {
    pub position: Vec3,
    pub normal: Option<Vec3>,
    pub texture_coordinate: Option<Vec2>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneModelMeshPart {
    pub group_name: String,
    pub shape_name: String,
    pub material_slot: usize,
    pub primitive: ModelPrimitive,
    pub vertices: Vec<SceneModelVertex>,
    /// Triangle indices for triangles; empty for line strips.
    pub indices: Vec<u32>,
    /// Source strip vertex counts for lines; empty for triangles.
    pub strip_lengths: Vec<u32>,
    pub generated_texture_coordinates: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneModelMaterial {
    pub optical_surface: Option<crate::OpticalSurface>,
    pub name: String,
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub shininess: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub opacity: f32,
    pub illumination_model: Option<i32>,
    /// Optical transmission intent for clear panes and crystal. Generic
    /// fractional alpha (cloth, water, or alpha maps) does not imply glass.
    pub thin_translucent: bool,
    pub diffuse_texture: Option<String>,
    /// Index into [`SceneFurnitureModels::textures`]. `None` preserves the
    /// material-color fallback if a resource is absent or can't be decoded.
    pub diffuse_texture_index: Option<usize>,
    pub normal_texture_index: Option<usize>,
    pub roughness_texture_index: Option<usize>,
    pub metallic_texture_index: Option<usize>,
    pub occlusion_texture_index: Option<usize>,
    pub emissive_texture_index: Option<usize>,
    /// Unnormalized authored linear HDR radiance; None preserves map-only gain.
    pub emissive_color_linear: Option<[f32; 3]>,
    pub opacity_texture_index: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneModelAsset {
    pub key: String,
    pub locator: String,
    pub import_hash: u64,
    pub bounds: SceneModelBounds,
    pub materials: Vec<SceneModelMaterial>,
    pub parts: Vec<SceneModelMeshPart>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneModelBounds {
    pub minimum: Vec3,
    pub maximum: Vec3,
}

impl SceneModelBounds {
    #[must_use]
    pub fn size(self) -> Vec3 {
        self.maximum - self.minimum
    }

    #[must_use]
    pub fn center(self) -> Vec3 {
        (self.minimum + self.maximum) * 0.5
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneModelMaterialOverride {
    pub name: String,
    pub key: Option<String>,
    pub color: Option<u32>,
    pub texture_locator: Option<String>,
    pub texture_index: Option<usize>,
    pub texture_mapping: Option<SceneModelTextureMapping>,
    pub shininess: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneModelTextureMapping {
    pub texture_index: usize,
    pub scaled_transform: SceneTextureTransform,
    pub unscaled_transform: SceneTextureTransform,
    pub left_to_right_oriented: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneFurnitureModelInstance {
    pub source_id: ObjectId,
    pub locator: String,
    pub asset_index: usize,
    /// Raw OBJ to normalized unit-box coordinates.
    pub normalization: Mat4,
    /// Normalized unit-box to Java world coordinates.
    pub placement: Mat4,
    /// `placement * normalization`.
    pub model_to_world: Mat4,
    pub world_bounds: SceneModelBounds,
    pub cull_face: ModelCullFace,
    pub mirrored: bool,
    pub back_face_shown: bool,
    pub model_flags: Option<i32>,
    pub color_override: Option<u32>,
    pub texture_override: Option<String>,
    pub texture_override_index: Option<usize>,
    pub texture_override_mapping: Option<SceneModelTextureMapping>,
    pub piece_size_cm: Vec3,
    pub shininess_override: Option<f32>,
    pub material_overrides: Vec<SceneModelMaterialOverride>,
    pub declared_model_size: Option<u64>,
    pub resolved_model_size: u64,
    pub model_size_matches: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneModelIssueKind {
    Resolve,
    UnsupportedFormat,
    Import,
    EmptyGeometry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneModelIssue {
    pub source_id: ObjectId,
    pub locator: String,
    pub kind: SceneModelIssueKind,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFurnitureModels {
    pub finishes: Vec<crate::SceneFinishBinding>,
    pub finish_texture_start: Option<usize>,
    pub assets: std::sync::Arc<Vec<SceneModelAsset>>,
    pub instances: Vec<SceneFurnitureModelInstance>,
    pub textures: std::sync::Arc<Vec<SceneModelTexture>>,
    pub texture_issues: Vec<SceneTextureIssue>,
    pub issues: Vec<SceneModelIssue>,
    /// Logical content sizes retained even while the last instance is deleted.
    pub asset_sizes: BTreeMap<String, u64>,
    /// Source state used to skip unchanged instances during asset projection.
    pub source_furniture: BTreeMap<ObjectId, HomePieceOfFurniture>,
    pub source_levels: Vec<sh3d_core::Level>,
}

impl SceneFurnitureModels {
    /// Generated UVs preserve a texture's physical size as a piece is resized.
    /// Authored model UVs can reuse geometry and change only the object scale.
    pub fn has_size_dependent_texture_coordinates(
        &self,
        instance: &SceneFurnitureModelInstance,
    ) -> bool {
        instance.texture_override_mapping.is_some()
            || instance
                .material_overrides
                .iter()
                .any(|material| material.texture_mapping.is_some())
            || self.assets[instance.asset_index].parts.iter().any(|part| {
                part.generated_texture_coordinates
                    && self.assets[instance.asset_index]
                        .materials
                        .get(part.material_slot)
                        .is_some_and(|material| material.diffuse_texture_index.is_some())
            })
    }

    /// Updates placements and cached material parameters without decoding,
    /// copying, or hashing Visual Assets. The caller checks that geometry,
    /// texture references, and material visibility are unchanged.
    pub fn with_cached_state(&self, home: &Home) -> Self {
        let mut result = self.clone();
        result
            .issues
            .retain(|issue| issue.source_id != "surroundings-models");
        let authored = match crate::authored_surroundings::pieces(home) {
            Ok(pieces) => pieces,
            Err(message) => {
                result.issues.push(authored_surroundings_issue(message));
                Vec::new()
            }
        };
        let filtered;
        let home = if home.site.is_some() {
            filtered = home.on_site_home();
            &filtered
        } else {
            home
        };
        let pieces = furniture_leaves(&home.furniture)
            .into_iter()
            .chain(authored.iter())
            .map(|piece| (&piece.id, piece))
            .collect::<BTreeMap<_, _>>();
        result
            .instances
            .retain(|instance| pieces.contains_key(&instance.source_id));
        for instance in &mut result.instances {
            let Some(piece) = pieces.get(&instance.source_id) else {
                continue;
            };
            if self.source_furniture.get(&instance.source_id) == Some(*piece)
                && self.source_levels == home.levels
            {
                continue;
            }
            let asset = &result.assets[instance.asset_index];
            let normalized = NormalizedModel {
                matrix: instance.normalization,
            };
            let next = placement(asset, normalized, home, piece);
            if next != instance.placement {
                instance.placement = next;
                instance.model_to_world = next * instance.normalization;
                instance.world_bounds = transformed_asset_bounds(asset, instance.model_to_world)
                    .expect("a loaded model has bounds");
                instance.piece_size_cm = Vec3::new(piece.width, piece.height, piece.depth);
                instance.mirrored = piece.model_mirrored;
                instance.cull_face = if piece.model_mirrored ^ instance.back_face_shown {
                    ModelCullFace::Front
                } else {
                    ModelCullFace::Back
                };
            }
            instance.color_override = piece.color;
            instance.shininess_override = piece.shininess;
            instance.material_overrides = piece
                .materials
                .iter()
                .map(|material| {
                    let texture_index = material.texture.as_ref().and_then(|texture| {
                        result
                            .textures
                            .iter()
                            .position(|candidate| candidate.source_name == texture.image.0)
                    });
                    material_override(material, texture_index, &mut result.texture_issues)
                })
                .collect();
        }
        result.source_furniture = pieces
            .into_iter()
            .map(|(id, piece)| (id.clone(), piece.clone()))
            .collect();
        result.source_levels = home.levels.clone();
        result
    }

    /// Stable hash over assets, instances, transforms and material slots.
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut writer = ModelHash::default();
        writer.text("SH3D-FURNITURE-MODELS-v4");
        writer.text(&format!("{:?}", self.finishes));
        writer.usize(self.assets.len());
        for asset in self.assets.iter() {
            writer.text(&asset.key);
            writer.text(&asset.locator);
            writer.u64(asset.import_hash);
            writer.bounds(asset.bounds);
            writer.usize(asset.materials.len());
            for material in &asset.materials {
                writer.text(&material.name);
                for value in material
                    .ambient
                    .iter()
                    .chain(material.diffuse.iter())
                    .chain(material.specular.iter())
                {
                    writer.f32(*value);
                }
                writer.f32(material.shininess);
                writer.f32(material.roughness);
                writer.f32(material.metallic);
                writer.f32(material.opacity);
                writer.option_i32(material.illumination_model);
                writer.option_text(material.diffuse_texture.as_deref());
                writer.option_usize(material.diffuse_texture_index);
                writer.option_usize(material.normal_texture_index);
                writer.option_usize(material.roughness_texture_index);
                writer.option_usize(material.metallic_texture_index);
                writer.option_usize(material.occlusion_texture_index);
                writer.option_usize(material.emissive_texture_index);
                writer.option_usize(material.opacity_texture_index);
                if material.thin_translucent {
                    writer.text("thin_translucent");
                }
                if let Some(optical) = material.optical_surface {
                    writer.text("authored-optical-surface");
                    writer.byte(optical.mode as u8);
                    writer.f32(optical.index_of_refraction);
                }
                if let Some(color) = material.emissive_color_linear {
                    writer.text("authored-linear-emission");
                    for value in color {
                        writer.f32(value);
                    }
                }
            }
            writer.usize(asset.parts.len());
            for part in &asset.parts {
                writer.text(&part.group_name);
                writer.text(&part.shape_name);
                writer.usize(part.material_slot);
                writer.byte(part.primitive as u8);
                writer.byte(u8::from(part.generated_texture_coordinates));
                writer.usize(part.vertices.len());
                for vertex in &part.vertices {
                    writer.vec3(vertex.position);
                    writer.option_vec3(vertex.normal);
                    writer.option_vec2(vertex.texture_coordinate);
                }
                writer.usize(part.indices.len());
                for index in &part.indices {
                    writer.u32(*index);
                }
                writer.usize(part.strip_lengths.len());
                for length in &part.strip_lengths {
                    writer.u32(*length);
                }
            }
        }
        writer.usize(self.textures.len());
        for texture in self.textures.iter() {
            writer.text(&texture.key);
            writer.text(&texture.source_name);
            writer.u64(texture.source_hash);
            writer.u32(texture.width);
            writer.u32(texture.height);
            writer.bytes(&texture.rgba);
            writer.byte(u8::from(texture.has_alpha));
        }
        writer.usize(self.instances.len());
        for instance in &self.instances {
            writer.text(&instance.source_id.to_string());
            writer.text(&instance.locator);
            writer.usize(instance.asset_index);
            writer.mat4(instance.normalization);
            writer.mat4(instance.placement);
            writer.bounds(instance.world_bounds);
            writer.byte(instance.cull_face as u8);
            writer.byte(u8::from(instance.mirrored));
            writer.byte(u8::from(instance.back_face_shown));
            writer.option_i32(instance.model_flags);
            writer.option_u32(instance.color_override);
            writer.option_text(instance.texture_override.as_deref());
            writer.option_usize(instance.texture_override_index);
            writer.option_texture_mapping(instance.texture_override_mapping);
            writer.vec3(instance.piece_size_cm);
            writer.option_f32(instance.shininess_override);
            writer.usize(instance.material_overrides.len());
            for material in &instance.material_overrides {
                writer.text(&material.name);
                writer.option_text(material.key.as_deref());
                writer.option_u32(material.color);
                writer.option_text(material.texture_locator.as_deref());
                writer.option_usize(material.texture_index);
                writer.option_texture_mapping(material.texture_mapping);
                writer.option_f32(material.shininess);
            }
            writer.option_u64(instance.declared_model_size);
            writer.u64(instance.resolved_model_size);
        }
        writer.usize(self.texture_issues.len());
        for issue in &self.texture_issues {
            writer.text(&issue.locator);
            writer.text(&issue.message);
        }
        writer.usize(self.issues.len());
        for issue in &self.issues {
            writer.text(&issue.source_id.to_string());
            writer.text(&issue.locator);
            writer.byte(issue.kind as u8);
            writer.text(&issue.message);
        }
        writer.finish()
    }
}

fn authored_surroundings_issue(message: String) -> SceneModelIssue {
    SceneModelIssue {
        source_id: "surroundings-models".into(),
        locator: sh3d_core::SURROUNDINGS_MODEL_INSTANCES_PROPERTY.into(),
        kind: SceneModelIssueKind::Resolve,
        message,
    }
}

/// Loads non-group on-Site furniture, followed by authored Surroundings models.
/// Assets are deduplicated by logical locator; placements use Java normalization.
#[must_use]
pub fn project_furniture_models(
    home: &Home,
    resolver: &impl ModelContentResolver,
    options: &FurnitureModelOptions,
) -> SceneFurnitureModels {
    project_furniture_models_reusing(home, resolver, options, None)
}

/// Reprojects instance state while retaining decoded assets from this home.
/// Call on a worker: copying mesh buffers and calculating bounds may be costly.
/// The caller must discard the cache when the content archive or import options
/// change. Asset indices stay stable across ordinary edits, undo, and redo.
#[must_use]
pub fn project_furniture_models_reusing(
    home: &Home,
    resolver: &impl ModelContentResolver,
    options: &FurnitureModelOptions,
    previous: Option<&SceneFurnitureModels>,
) -> SceneFurnitureModels {
    let mut result = previous.cloned().unwrap_or_default();
    if let Some(start) = result.finish_texture_start.take() {
        std::sync::Arc::make_mut(&mut result.textures).truncate(start);
    }
    let previous_instances = result
        .instances
        .iter()
        .cloned()
        .map(|instance| (instance.source_id.clone(), instance))
        .collect::<BTreeMap<_, _>>();
    let mut cache = BTreeMap::<String, Result<CachedAsset, CachedFailure>>::new();
    for (index, asset) in result.assets.iter().enumerate() {
        if !asset.key.contains(":transformed:") {
            let logical_size = result
                .asset_sizes
                .get(&asset.locator)
                .copied()
                .unwrap_or_else(|| {
                    result
                        .instances
                        .iter()
                        .find(|instance| instance.locator == asset.locator)
                        .map_or(0, |instance| instance.resolved_model_size)
                });
            cache.insert(
                asset.locator.clone(),
                Ok(CachedAsset {
                    index,
                    logical_size,
                }),
            );
        }
    }
    result.instances.clear();
    result.issues.clear();
    let mut transformed_asset_cache = BTreeMap::<(usize, Vec<(String, [u32; 12])>), usize>::new();
    let mut texture_cache: BTreeMap<String, Result<usize, String>> = result
        .textures
        .iter()
        .enumerate()
        .map(|(index, texture)| (texture.source_name.clone(), Ok(index)))
        .collect();
    let authored = match crate::authored_surroundings::pieces(home) {
        Ok(pieces) => pieces,
        Err(message) => {
            result.issues.push(authored_surroundings_issue(message));
            Vec::new()
        }
    };
    let filtered;
    let home = if home.site.is_some() {
        filtered = home.on_site_home();
        &filtered
    } else {
        home
    };
    let pieces: Vec<_> = furniture_leaves(&home.furniture)
        .into_iter()
        .chain(authored.iter())
        .collect();
    for piece in pieces.iter().copied() {
        if result.source_furniture.get(&piece.id) == Some(piece)
            && result.source_levels == home.levels
            && let Some(instance) = previous_instances.get(&piece.id)
        {
            result.instances.push(instance.clone());
            continue;
        }
        let Some(model) = &piece.model else {
            continue;
        };
        let locator = model.0.clone();
        if crate::is_quarantined_asset_locator(&locator) {
            result.issues.push(SceneModelIssue {
                source_id: piece.id.clone(),
                locator,
                kind: SceneModelIssueKind::Resolve,
                message: "asset remains quarantined until its licence is accepted".to_owned(),
            });
            continue;
        }
        let cached = if let Some(cached) = cache.get(&locator) {
            cached.clone()
        } else {
            let loaded = load_asset(
                &locator,
                resolver,
                options,
                result.assets.len(),
                result.textures.len(),
            )
            .map(|asset| {
                let index = result.assets.len();
                result
                    .asset_sizes
                    .insert(locator.clone(), asset.logical_size);
                std::sync::Arc::make_mut(&mut result.textures).extend(asset.textures);
                result.texture_issues.extend(asset.texture_issues);
                std::sync::Arc::make_mut(&mut result.assets).push(asset.asset);
                CachedAsset {
                    index,
                    logical_size: asset.logical_size,
                }
            });
            let cache_value = loaded;
            cache.insert(locator.clone(), cache_value.clone());
            cache_value
        };
        match cached {
            Ok(cached_asset) => {
                let asset_index = if piece.transformations.is_empty() {
                    cached_asset.index
                } else {
                    let key = (
                        cached_asset.index,
                        piece
                            .transformations
                            .iter()
                            .map(|transformation| {
                                (
                                    transformation.name.clone(),
                                    transformation.matrix.map(f32::to_bits),
                                )
                            })
                            .collect(),
                    );
                    if let Some(index) = transformed_asset_cache.get(&key) {
                        *index
                    } else {
                        let asset_key = format!(
                            "{}:transformed:{}",
                            result.assets[cached_asset.index].key,
                            asset_transform_key(piece)
                        );
                        let index = if let Some(index) = result
                            .assets
                            .iter()
                            .position(|asset| asset.key == asset_key)
                        {
                            index
                        } else {
                            let index = result.assets.len();
                            let transformed = apply_model_transformations(
                                &result.assets[cached_asset.index],
                                piece,
                            );
                            std::sync::Arc::make_mut(&mut result.assets).push(transformed);
                            index
                        };
                        transformed_asset_cache.insert(key, index);
                        index
                    }
                };
                let logical_size = cached_asset.logical_size;
                let asset = &result.assets[asset_index];
                let normalized = normalization(asset, piece);
                let placement = placement(asset, normalized, home, piece);
                let model_to_world = placement * normalized.matrix;
                let world_bounds = transformed_asset_bounds(asset, model_to_world)
                    .expect("nonempty model asset retains bounds");
                let back_face_shown = piece
                    .model_flags
                    .map_or(piece.back_face_shown, |flags| flags & 1 != 0);
                let texture_override = piece
                    .texture
                    .as_ref()
                    .map(|texture| texture.image.0.clone());
                let texture_override_index = texture_override.as_deref().and_then(|locator| {
                    resolve_standalone_texture(
                        locator,
                        resolver,
                        options,
                        &mut result,
                        &mut texture_cache,
                    )
                });
                let texture_override_mapping = piece.texture.as_ref().and_then(|texture| {
                    texture_mapping(texture, texture_override_index, &mut result.texture_issues)
                });
                let material_overrides = piece
                    .materials
                    .iter()
                    .map(|material| {
                        let texture_index = material.texture.as_ref().and_then(|texture| {
                            resolve_standalone_texture(
                                &texture.image.0,
                                resolver,
                                options,
                                &mut result,
                                &mut texture_cache,
                            )
                        });
                        material_override(material, texture_index, &mut result.texture_issues)
                    })
                    .collect();
                result.instances.push(SceneFurnitureModelInstance {
                    source_id: piece.id.clone(),
                    locator,
                    asset_index,
                    normalization: normalized.matrix,
                    placement,
                    model_to_world,
                    world_bounds,
                    cull_face: if piece.model_mirrored ^ back_face_shown {
                        ModelCullFace::Front
                    } else {
                        ModelCullFace::Back
                    },
                    mirrored: piece.model_mirrored,
                    back_face_shown,
                    model_flags: piece.model_flags,
                    color_override: piece.color,
                    texture_override,
                    texture_override_index,
                    texture_override_mapping,
                    piece_size_cm: Vec3::new(piece.width, piece.height, piece.depth),
                    shininess_override: piece.shininess,
                    material_overrides,
                    declared_model_size: piece.model_size,
                    resolved_model_size: logical_size,
                    model_size_matches: piece.model_size.map(|size| size == logical_size),
                });
            }
            Err(failure) => result.issues.push(SceneModelIssue {
                source_id: piece.id.clone(),
                locator,
                kind: failure.kind,
                message: failure.message,
            }),
        }
    }
    result.source_furniture = pieces
        .into_iter()
        .map(|piece| (piece.id.clone(), piece.clone()))
        .collect();
    result.source_levels = home.levels.clone();
    let mut finish_home = Home::default();
    finish_home.furniture = home.furniture.clone();
    let mut finishes = crate::SceneSurfaceTextures::default();
    crate::finishes::project(
        &finish_home,
        resolver,
        &crate::SurfaceTextureOptions {
            decode: options.texture_decode.clone(),
        },
        &mut finishes,
    );
    result.finish_texture_start = Some(result.textures.len());
    let textures = std::sync::Arc::make_mut(&mut result.textures);
    for binding in &mut finishes.finishes {
        for index in [
            &mut binding.normal,
            &mut binding.roughness,
            &mut binding.metallic,
            &mut binding.ao,
        ] {
            if let Some(i) = *index {
                let texture = &finishes.textures[i];
                *index = Some(
                    if let Some(existing) = textures.iter().position(|t| t.key == texture.key) {
                        existing
                    } else {
                        let next = textures.len();
                        textures.push(texture.clone());
                        next
                    },
                );
            }
        }
    }
    result.finishes = finishes.finishes;
    result
}

#[derive(Clone, Copy, Debug)]
struct CachedAsset {
    index: usize,
    logical_size: u64,
}

#[derive(Clone, Debug)]
struct CachedFailure {
    kind: SceneModelIssueKind,
    message: String,
}

struct LoadedAsset {
    asset: SceneModelAsset,
    textures: Vec<SceneModelTexture>,
    texture_issues: Vec<SceneTextureIssue>,
    logical_size: u64,
}

fn load_asset(
    locator: &str,
    resolver: &impl ModelContentResolver,
    options: &FurnitureModelOptions,
    index: usize,
    texture_index_offset: usize,
) -> Result<LoadedAsset, CachedFailure> {
    let content = resolver
        .resolve_model(locator)
        .map_err(|message| CachedFailure {
            kind: SceneModelIssueKind::Resolve,
            message,
        })?;
    let lower_name = content.source_name.to_ascii_lowercase();
    let archive = is_zip(&content.bytes);
    let imported = if archive {
        match import_obj_archive_bytes(&content.bytes, None, &options.import) {
            Ok(model) => Ok(model),
            Err(sh3d_import::ImportError::NoObjEntry) => {
                match import_dae_archive_bytes(&content.bytes, None, &options.import) {
                    Ok(model) => Ok(model),
                    Err(sh3d_import::ImportError::NoDaeEntry) => {
                        match import_3ds_archive_bytes(&content.bytes, None, &options.import) {
                            Ok(model) => Ok(model),
                            Err(sh3d_import::ImportError::No3dsEntry) => {
                                import_lws_archive_bytes(&content.bytes, None, &options.import)
                            }
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    } else if is_3ds(&content.bytes) || lower_name.ends_with(".3ds") {
        import_3ds_bytes(
            &content.bytes,
            &content.source_name,
            &content.resources,
            &options.import,
        )
    } else if is_dae(&content.bytes) || lower_name.ends_with(".dae") {
        import_dae_bytes(
            &content.bytes,
            &content.source_name,
            &content.resources,
            &options.import,
        )
    } else if is_lws(&content.bytes) || lower_name.ends_with(".lws") {
        import_lws_bytes(
            &content.bytes,
            &content.source_name,
            &content.resources,
            &options.import,
        )
    } else {
        import_obj_bytes(
            &content.bytes,
            &content.source_name,
            &content.resources,
            &options.import,
        )
    }
    .map_err(|error| CachedFailure {
        kind: if archive && matches!(error, sh3d_import::ImportError::NoLwsEntry) {
            SceneModelIssueKind::UnsupportedFormat
        } else {
            SceneModelIssueKind::Import
        },
        message: error.to_string(),
    })?;
    let converted = convert_asset(
        locator,
        index,
        imported,
        texture_index_offset,
        &options.texture_decode,
    )
    .ok_or_else(|| CachedFailure {
        kind: SceneModelIssueKind::EmptyGeometry,
        message: "model contains no renderable vertices".into(),
    })?;
    Ok(LoadedAsset {
        asset: converted.asset,
        textures: converted.textures,
        texture_issues: converted.texture_issues,
        logical_size: content.logical_size,
    })
}

struct ConvertedAsset {
    asset: SceneModelAsset,
    textures: Vec<SceneModelTexture>,
    texture_issues: Vec<SceneTextureIssue>,
}

fn convert_asset(
    locator: &str,
    index: usize,
    model: ImportedModel,
    texture_index_offset: usize,
    texture_options: &TextureDecodeOptions,
) -> Option<ConvertedAsset> {
    let import_hash = model.canonical_hash();
    let mut textures = Vec::new();
    let mut texture_issues = Vec::new();
    let mut texture_cache = BTreeMap::new();
    let materials = model
        .materials
        .iter()
        .map(|material| {
            convert_material(
                material,
                texture_index_offset,
                texture_options,
                &mut textures,
                &mut texture_issues,
                &mut texture_cache,
            )
        })
        .collect();
    let slots: BTreeMap<_, _> = model
        .materials
        .iter()
        .enumerate()
        .map(|(index, material)| (material.name.as_str(), index))
        .collect();
    let mut parts = Vec::new();
    for group in model.groups {
        for shape in group.shapes {
            let material_slot = slots.get(shape.material.as_str()).copied().unwrap_or(0);
            let generated_texture_coordinates = shape.generated_texture_coordinates;
            let (primitive, vertices, indices, strip_lengths) = match shape.geometry {
                ImportedGeometry::Triangles(mesh) => (
                    ModelPrimitive::Triangles,
                    mesh.vertices
                        .into_iter()
                        .map(|vertex| {
                            let position = vertex.position;
                            SceneModelVertex {
                                position,
                                normal: Some(vertex.normal),
                                texture_coordinate: vertex.texture_coordinate.or_else(|| {
                                    generated_texture_coordinates
                                        .then_some(Vec2::new(position.x, position.y))
                                }),
                            }
                        })
                        .collect(),
                    mesh.indices,
                    Vec::new(),
                ),
                ImportedGeometry::Lines(lines) => {
                    let mut vertices = Vec::new();
                    let mut strip_lengths = Vec::with_capacity(lines.strips.len());
                    for strip in lines.strips {
                        strip_lengths.push(u32::try_from(strip.len()).unwrap_or(u32::MAX));
                        vertices.extend(strip.into_iter().map(|vertex| SceneModelVertex {
                            position: vertex.position,
                            normal: None,
                            texture_coordinate: vertex.texture_coordinate,
                        }));
                    }
                    (
                        ModelPrimitive::LineStrips,
                        vertices,
                        Vec::new(),
                        strip_lengths,
                    )
                }
            };
            parts.push(SceneModelMeshPart {
                group_name: group.name.clone(),
                shape_name: shape.name,
                material_slot,
                primitive,
                vertices,
                indices,
                strip_lengths,
                generated_texture_coordinates,
            });
        }
    }
    let bounds = bounds_of_vertices(
        parts
            .iter()
            .flat_map(|part| part.vertices.iter().map(|vertex| vertex.position)),
    )?;
    Some(ConvertedAsset {
        asset: SceneModelAsset {
            key: format!("model:{index}:{import_hash:016x}"),
            locator: locator.to_owned(),
            import_hash,
            bounds,
            materials,
            parts,
        },
        textures,
        texture_issues,
    })
}

fn convert_material(
    material: &Material,
    texture_index_offset: usize,
    options: &TextureDecodeOptions,
    textures: &mut Vec<SceneModelTexture>,
    issues: &mut Vec<SceneTextureIssue>,
    cache: &mut BTreeMap<(u64, u64), Result<usize, String>>,
) -> SceneModelMaterial {
    let mut resolve = |texture: Option<&sh3d_import::TextureResource>| {
        texture.and_then(|texture| {
            let key = (texture.content_hash, texture.byte_len);
            let decoded = if let Some(cached) = cache.get(&key) {
                cached.clone()
            } else {
                let decoded =
                    decode_texture(&texture.name, &texture.bytes, texture.content_hash, options)
                        .map(|decoded| {
                            let index = texture_index_offset + textures.len();
                            textures.push(decoded);
                            index
                        });
                cache.insert(key, decoded.clone());
                decoded
            };
            match decoded {
                Ok(index) => Some(index),
                Err(message) => {
                    if !issues.iter().any(|issue| issue.locator == texture.name) {
                        issues.push(SceneTextureIssue {
                            locator: texture.name.clone(),
                            message,
                        });
                    }

                    None
                }
            }
        })
    };
    let diffuse_texture_index = resolve(material.diffuse_map.as_ref());
    let normal_texture_index = resolve(material.normal_map.as_ref());
    let roughness_texture_index = resolve(material.roughness_map.as_ref());
    let metallic_texture_index = resolve(material.metallic_map.as_ref());
    let occlusion_texture_index = resolve(material.occlusion_map.as_ref());
    let emissive_texture_index = resolve(material.emissive_map.as_ref());
    let opacity_texture_index = resolve(material.opacity_map.as_ref());
    SceneModelMaterial {
        optical_surface: material
            .optical_surface_mode
            .zip(material.optical_density)
            .map(|(mode, index_of_refraction)| crate::OpticalSurface {
                mode,
                index_of_refraction,
            }),
        name: material.name.clone(),
        ambient: material.ambient,
        diffuse: material.diffuse,
        specular: material.specular,
        shininess: material.shininess,
        roughness: material.roughness,
        metallic: material.metallic,
        opacity: material.opacity,
        illumination_model: material.illumination_model,
        thin_translucent: material.optical_surface_mode.map_or_else(
            || {
                optical_transmission_intent(
                    &material.name,
                    material.opacity,
                    material.illumination_model,
                )
            },
            |mode| mode == crate::OpticalSurfaceMode::Thin,
        ),
        diffuse_texture: material
            .diffuse_map
            .as_ref()
            .map(|texture| texture.name.clone()),
        diffuse_texture_index,
        normal_texture_index,
        roughness_texture_index,
        metallic_texture_index,
        occlusion_texture_index,
        emissive_texture_index,
        emissive_color_linear: material.emissive_color_linear,
        opacity_texture_index,
    }
}

fn optical_transmission_intent(name: &str, opacity: f32, illumination_model: Option<i32>) -> bool {
    if !(opacity > 0.0 && opacity < 0.999) {
        return false;
    }
    // OBJ illumination models 4/6/7/9 explicitly request transparency/refraction.
    // Legacy SH3D glass resources often use 1/3, so their optical names matter.
    let lowercase = name.to_ascii_lowercase();
    matches!(illumination_model, Some(4 | 6 | 7 | 9))
        || ["glass", "crystal", "verre", "vitre"]
            .iter()
            .any(|token| lowercase.contains(token))
}

fn apply_model_transformations(
    source: &SceneModelAsset,
    piece: &HomePieceOfFurniture,
) -> SceneModelAsset {
    let mut asset = source.clone();
    asset.key = format!("{}:transformed:{}", source.key, asset_transform_key(piece));
    let hierarchy =
        crate::ModelJointHierarchy::new(source.parts.iter().map(|p| p.group_name.as_str()));
    for part in &mut asset.parts {
        let transform = crate::model_joint_transform(
            &hierarchy.chain(&part.group_name),
            &piece.transformations,
        );
        if transform == Mat4::IDENTITY {
            continue;
        }
        let linear = Mat3::from_mat4(transform);
        let normal_transform =
            (linear.determinant().abs() > f32::EPSILON).then(|| linear.inverse().transpose());
        for vertex in &mut part.vertices {
            vertex.position = transform.transform_point3(vertex.position);
            if let Some(normal) = vertex.normal
                && let Some(normal_transform) = normal_transform
            {
                vertex.normal = Some((normal_transform * normal).normalize_or_zero());
            }
        }
    }
    asset.bounds = bounds_of_vertices(
        asset
            .parts
            .iter()
            .flat_map(|part| part.vertices.iter().map(|vertex| vertex.position)),
    )
    .expect("a transformed nonempty model remains nonempty");
    asset
}

fn asset_transform_key(piece: &HomePieceOfFurniture) -> String {
    piece
        .transformations
        .iter()
        .flat_map(|transformation| {
            transformation
                .name
                .bytes()
                .map(u32::from)
                .chain(std::iter::once(u32::MAX))
                .chain(transformation.matrix.into_iter().map(f32::to_bits))
        })
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, value| {
            (hash ^ u64::from(value)).wrapping_mul(0x100_0000_01b3)
        })
        .to_string()
}

fn resolve_standalone_texture(
    locator: &str,
    resolver: &impl ModelContentResolver,
    options: &FurnitureModelOptions,
    result: &mut SceneFurnitureModels,
    cache: &mut BTreeMap<String, Result<usize, String>>,
) -> Option<usize> {
    if crate::is_quarantined_asset_locator(locator) {
        if !result
            .texture_issues
            .iter()
            .any(|issue| issue.locator == locator)
        {
            result.texture_issues.push(SceneTextureIssue {
                locator: locator.to_owned(),
                message: "asset remains quarantined until its licence is accepted".to_owned(),
            });
        }
        return None;
    }
    let decoded = if let Some(cached) = cache.get(locator) {
        cached.clone()
    } else {
        let decoded = resolver
            .resolve_texture(locator)
            .and_then(|bytes| {
                let hash = content_hash64(&bytes);
                decode_texture(locator, &bytes, hash, &options.texture_decode)
            })
            .map(|texture| {
                let index = result.textures.len();
                std::sync::Arc::make_mut(&mut result.textures).push(texture);
                index
            });
        cache.insert(locator.to_owned(), decoded.clone());
        decoded
    };
    match decoded {
        Ok(index) => Some(index),
        Err(message) => {
            if !result
                .texture_issues
                .iter()
                .any(|issue| issue.locator == locator)
            {
                result.texture_issues.push(SceneTextureIssue {
                    locator: locator.to_owned(),
                    message,
                });
            }
            None
        }
    }
}

fn material_override(
    material: &HomeMaterial,
    texture_index: Option<usize>,
    issues: &mut Vec<SceneTextureIssue>,
) -> SceneModelMaterialOverride {
    SceneModelMaterialOverride {
        name: material.name.clone(),
        key: material.key.clone(),
        color: material.color,
        texture_locator: material
            .texture
            .as_ref()
            .map(|texture| texture.image.0.clone()),
        texture_index,
        texture_mapping: material
            .texture
            .as_ref()
            .and_then(|texture| texture_mapping(texture, texture_index, issues)),
        shininess: material.shininess,
    }
}

fn texture_mapping(
    texture: &sh3d_core::HomeTexture,
    texture_index: Option<usize>,
    issues: &mut Vec<SceneTextureIssue>,
) -> Option<SceneModelTextureMapping> {
    let texture_index = texture_index?;
    match (scaled_transform(texture), unscaled_transform(texture)) {
        (Ok(scaled_transform), Ok(unscaled_transform)) => Some(SceneModelTextureMapping {
            texture_index,
            scaled_transform,
            unscaled_transform,
            left_to_right_oriented: texture.left_to_right_oriented,
        }),
        (scaled, unscaled) => {
            let message = scaled
                .err()
                .or_else(|| unscaled.err())
                .unwrap_or_else(|| "invalid HomeTexture transform".into());
            issues.push(SceneTextureIssue {
                locator: texture.image.0.clone(),
                message,
            });
            None
        }
    }
}

#[derive(Clone, Copy)]
struct NormalizedModel {
    matrix: Mat4,
}

fn normalization(asset: &SceneModelAsset, piece: &HomePieceOfFurniture) -> NormalizedModel {
    // ModelManager: translate raw model to its bounds center, then rotate.
    let center_translation = Mat4::from_translation(-asset.bounds.center());
    let rotation = model_rotation(piece.model_rotation);
    let rotated = rotation * center_translation;
    let rotated_bounds = transformed_asset_bounds(asset, rotated).expect("asset isn't empty");
    let centered_rotation = if piece.model_centered_at_origin.unwrap_or(true) {
        Mat4::from_translation(-rotated_bounds.center()) * rotated
    } else {
        rotated
    };
    let rotated_size = rotated_bounds.size();
    let scale = Vec3::new(
        1.0 / rotated_size.x.max(MINIMUM_MODEL_SIZE),
        1.0 / rotated_size.y.max(MINIMUM_MODEL_SIZE),
        1.0 / rotated_size.z.max(MINIMUM_MODEL_SIZE),
    );
    let matrix = Mat4::from_scale(scale) * centered_rotation;
    NormalizedModel { matrix }
}

fn placement(
    asset: &SceneModelAsset,
    normalized: NormalizedModel,
    home: &Home,
    piece: &HomePieceOfFurniture,
) -> Mat4 {
    let piece_width = if piece.model_mirrored {
        -piece.width
    } else {
        piece.width
    };
    let scale = Mat4::from_scale(Vec3::new(piece_width, piece.height, piece.depth));
    let horizontally_rotated = piece.pitch != 0.0 || piece.roll != 0.0;
    let (model_transform, height) = if horizontally_rotated {
        // Java multiplication order is Rz(roll) * Rx(pitch) * S.
        let horizontal =
            Mat4::from_rotation_z(-piece.roll) * Mat4::from_rotation_x(-piece.pitch) * scale;
        let bounds = transformed_asset_bounds(asset, horizontal * normalized.matrix)
            .expect("normalized asset isn't empty");
        let centered = Mat4::from_translation(-bounds.center()) * horizontal;
        (centered, bounds.size().y.max(MINIMUM_MODEL_SIZE))
    } else {
        (scale, piece.height)
    };
    let level_elevation = piece
        .level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or(0.0, |level| level.elevation);
    let vertical = Mat4::from_rotation_y(-piece.angle) * model_transform;
    Mat4::from_translation(Vec3::new(
        piece.x,
        level_elevation + piece.elevation + height / 2.0,
        piece.y,
    )) * vertical
}

fn model_rotation(values: [f32; 9]) -> Mat4 {
    // Home stores rows; glam constructors accept columns.
    Mat4::from_mat3(Mat3::from_cols(
        Vec3::new(values[0], values[3], values[6]),
        Vec3::new(values[1], values[4], values[7]),
        Vec3::new(values[2], values[5], values[8]),
    ))
}

fn transformed_asset_bounds(asset: &SceneModelAsset, transform: Mat4) -> Option<SceneModelBounds> {
    bounds_of_vertices(asset.parts.iter().flat_map(|part| {
        part.vertices
            .iter()
            .map(move |vertex| transform.transform_point3(vertex.position))
    }))
}

fn bounds_of_vertices(vertices: impl IntoIterator<Item = Vec3>) -> Option<SceneModelBounds> {
    let mut minimum = Vec3::splat(f32::INFINITY);
    let mut maximum = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;
    for vertex in vertices {
        minimum = minimum.min(vertex);
        maximum = maximum.max(vertex);
        any = true;
    }
    any.then_some(SceneModelBounds { minimum, maximum })
}

fn furniture_leaves(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn visit<'a>(piece: &'a HomePieceOfFurniture, output: &mut Vec<&'a HomePieceOfFurniture>) {
        if matches!(piece.kind, FurnitureKind::Group) {
            for child in &piece.children {
                visit(child, output);
            }
        } else {
            output.push(piece);
        }
    }
    let mut leaves = Vec::new();
    for piece in furniture {
        visit(piece, &mut leaves);
    }
    leaves
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && matches!(
            bytes[..4],
            [b'P', b'K', 3, 4] | [b'P', b'K', 5, 6] | [b'P', b'K', 7, 8]
        )
}

fn is_lws(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(512)];
    let ascii = String::from_utf8_lossy(prefix).to_ascii_uppercase();
    ascii.trim_start().starts_with("LWSC")
}

fn is_3ds(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x4d, 0x4d])
        || bytes.starts_with(&[0xaa, 0x3d])
        || bytes.starts_with(&[0x3d, 0xc2])
        || bytes.starts_with(&[0x3d, 0x3d])
}

fn is_dae(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(1024)];
    String::from_utf8_lossy(prefix)
        .to_ascii_uppercase()
        .contains("<COLLADA")
}

struct ModelHash(u64);

impl Default for ModelHash {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl ModelHash {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn byte(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn usize(&mut self, value: usize) {
        self.u64(value as u64);
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn text(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }

    fn vec2(&mut self, value: Vec2) {
        self.f32(value.x);
        self.f32(value.y);
    }

    fn option_texture_mapping(&mut self, value: Option<SceneModelTextureMapping>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.usize(value.texture_index);
            for component in value.scaled_transform.matrix.to_cols_array() {
                self.f32(component);
            }
            for component in value.unscaled_transform.matrix.to_cols_array() {
                self.f32(component);
            }
            self.byte(u8::from(value.left_to_right_oriented));
        }
    }

    fn vec3(&mut self, value: Vec3) {
        self.f32(value.x);
        self.f32(value.y);
        self.f32(value.z);
    }

    fn mat4(&mut self, value: Mat4) {
        for component in value.to_cols_array() {
            self.f32(component);
        }
    }

    fn bounds(&mut self, value: SceneModelBounds) {
        self.vec3(value.minimum);
        self.vec3(value.maximum);
    }

    fn option_text(&mut self, value: Option<&str>) {
        if let Some(value) = value {
            self.byte(1);
            self.text(value);
        } else {
            self.byte(0);
        }
    }

    fn option_vec2(&mut self, value: Option<Vec2>) {
        if let Some(value) = value {
            self.byte(1);
            self.vec2(value);
        } else {
            self.byte(0);
        }
    }

    fn option_vec3(&mut self, value: Option<Vec3>) {
        if let Some(value) = value {
            self.byte(1);
            self.vec3(value);
        } else {
            self.byte(0);
        }
    }

    fn option_f32(&mut self, value: Option<f32>) {
        if let Some(value) = value {
            self.byte(1);
            self.f32(value);
        } else {
            self.byte(0);
        }
    }

    fn option_i32(&mut self, value: Option<i32>) {
        if let Some(value) = value {
            self.byte(1);
            self.bytes(&value.to_le_bytes());
        } else {
            self.byte(0);
        }
    }

    fn option_u32(&mut self, value: Option<u32>) {
        if let Some(value) = value {
            self.byte(1);
            self.u32(value);
        } else {
            self.byte(0);
        }
    }

    fn option_u64(&mut self, value: Option<u64>) {
        if let Some(value) = value {
            self.byte(1);
            self.u64(value);
        } else {
            self.byte(0);
        }
    }

    fn option_usize(&mut self, value: Option<usize>) {
        if let Some(value) = value {
            self.byte(1);
            self.usize(value);
        } else {
            self.byte(0);
        }
    }

    fn finish(self) -> u64 {
        self.0
    }
}
