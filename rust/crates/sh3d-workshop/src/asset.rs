//! The editable furniture asset produced by the Furniture Workshop.
//!
//! Generated meshes arrive in arbitrary units and orientations, so this module
//! keeps the geometry, its material definitions, and its texture images in one
//! editable value. Sweet Home 3D scales a piece's model into the declared
//! width/depth/height box, so the workshop tracks real-world centimeter
//! dimensions separately from the mesh's own coordinate space and only uses the
//! mesh bounds to keep those dimensions proportional.
//!
//! Axis convention matches both glTF 2.0 and the Sweet Home 3D model space:
//! `X` is width, `Y` is height, and `Z` is depth.

use glam::{Mat3, Vec2, Vec3};

/// Smallest catalog dimension accepted by the furniture pipeline.
pub const MIN_DIMENSION_CM: f32 = 0.001;

/// Largest catalog dimension the workshop will propose.
pub const MAX_DIMENSION_CM: f32 = 100_000.0;

/// Bounded limits applied to generated assets before allocations grow.
#[derive(Clone, Copy, Debug)]
pub struct AssetLimits {
    pub max_meshes: usize,
    pub max_vertices: usize,
    pub max_indices: usize,
    pub max_materials: usize,
    pub max_textures: usize,
    pub max_texture_bytes: usize,
}

impl Default for AssetLimits {
    fn default() -> Self {
        Self {
            max_meshes: 4_096,
            max_vertices: 4_000_000,
            max_indices: 12_000_000,
            max_materials: 4_096,
            max_textures: 512,
            max_texture_bytes: 64 * 1024 * 1024,
        }
    }
}

/// An encoded texture image carried alongside the geometry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkshopTexture {
    /// Bundle-relative file name, including its extension.
    pub name: String,
    pub bytes: Vec<u8>,
}

impl WorkshopTexture {
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            bytes,
        }
    }

    /// Returns the file extension implied by the encoded image header.
    #[must_use]
    pub fn detected_extension(bytes: &[u8]) -> &'static str {
        const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        if bytes.starts_with(&PNG) {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "jpg"
        } else {
            "png"
        }
    }
}

/// A Phong-style material definition, matching what OBJ/MTL can express.
///
/// Generated assets are usually authored as metallic-roughness PBR. The
/// workshop keeps the original PBR channels so they survive editing and can be
/// reported to the user, and projects them to the Phong channels that the
/// Sweet Home 3D renderer and the MTL format actually consume.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkshopMaterial {
    pub name: String,
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub shininess: f32,
    pub opacity: f32,
    /// Whether the base-color texture's alpha participates in rendering.
    pub texture_alpha: bool,
    /// glTF MASK materials discard texels below this threshold.
    pub alpha_cutoff: Option<f32>,
    /// Index into [`WorkshopAsset::textures`].
    pub diffuse_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub occlusion_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    /// Source metallic factor, retained for display and re-projection.
    pub metallic: f32,
    /// Source roughness factor, retained for display and re-projection.
    pub roughness: f32,
}

impl Default for WorkshopMaterial {
    fn default() -> Self {
        Self {
            name: "material".to_owned(),
            diffuse: [0.8, 0.8, 0.8],
            specular: [0.0, 0.0, 0.0],
            shininess: 1.0,
            opacity: 1.0,
            texture_alpha: true,
            alpha_cutoff: None,
            diffuse_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            metallic: 0.0,
            roughness: 1.0,
        }
    }
}

impl WorkshopMaterial {
    /// Builds a material from metallic-roughness inputs.
    ///
    /// Metals carry their color in the specular channel and darken their
    /// diffuse channel, and roughness maps inversely to the Phong exponent.
    #[must_use]
    pub fn from_physical(
        name: impl Into<String>,
        base_color: [f32; 4],
        metallic: f32,
        roughness: f32,
    ) -> Self {
        let metallic = metallic.clamp(0.0, 1.0);
        let roughness = roughness.clamp(0.0, 1.0);
        let color = [
            base_color[0].clamp(0.0, 1.0),
            base_color[1].clamp(0.0, 1.0),
            base_color[2].clamp(0.0, 1.0),
        ];
        let diffuse = color.map(|channel| channel * (1.0 - metallic));
        let dielectric = 0.04 * (1.0 - roughness);
        let specular = [
            color[0].mul_add(metallic, dielectric * (1.0 - metallic)),
            color[1].mul_add(metallic, dielectric * (1.0 - metallic)),
            color[2].mul_add(metallic, dielectric * (1.0 - metallic)),
        ];
        Self {
            name: name.into(),
            diffuse,
            specular,
            shininess: shininess_from_roughness(roughness),
            opacity: base_color[3].clamp(0.0, 1.0),
            texture_alpha: true,
            alpha_cutoff: None,
            diffuse_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
            occlusion_texture: None,
            emissive_texture: None,
            metallic,
            roughness,
        }
    }

    /// Re-projects the Phong channels after a metallic or roughness edit.
    pub fn set_physical(&mut self, metallic: f32, roughness: f32) {
        let base = self.base_color();
        let projected = Self::from_physical(self.name.clone(), base, metallic, roughness);
        self.diffuse = projected.diffuse;
        self.specular = projected.specular;
        self.shininess = projected.shininess;
        self.metallic = projected.metallic;
        self.roughness = projected.roughness;
        self.preserve_mapped_base_color(base);
    }

    /// Recovers the base color that produced the current diffuse channel.
    #[must_use]
    pub fn base_color(&self) -> [f32; 4] {
        if self.diffuse_texture.is_some() {
            return [
                self.diffuse[0],
                self.diffuse[1],
                self.diffuse[2],
                self.opacity,
            ];
        }
        let scale = 1.0 - self.metallic;
        let color = if scale > f32::EPSILON {
            [
                self.diffuse[0] / scale,
                self.diffuse[1] / scale,
                self.diffuse[2] / scale,
            ]
        } else {
            self.specular
        };
        [
            color[0].clamp(0.0, 1.0),
            color[1].clamp(0.0, 1.0),
            color[2].clamp(0.0, 1.0),
            self.opacity,
        ]
    }

    /// Replaces the base color while preserving the metallic/roughness split.
    pub fn set_base_color(&mut self, color: [f32; 3]) {
        let opacity = self.opacity;
        let projected = Self::from_physical(
            self.name.clone(),
            [color[0], color[1], color[2], opacity],
            self.metallic,
            self.roughness,
        );
        self.diffuse = projected.diffuse;
        self.specular = projected.specular;
        self.preserve_mapped_base_color([color[0], color[1], color[2], opacity]);
    }

    /// A Phong preview cannot reflect an environment. Retain textured base
    /// colour instead of erasing it for glTF's default metallicFactor of one.
    /// Full physical factors remain available in the PBR material channels.
    pub(crate) fn preserve_mapped_base_color(&mut self, color: [f32; 4]) {
        if self.diffuse_texture.is_some() {
            self.diffuse = [color[0], color[1], color[2]];
            self.specular = [0.04; 3];
            self.shininess = 32.0;
        }
    }
}

fn shininess_from_roughness(roughness: f32) -> f32 {
    // The usual glTF-to-Phong approximation, clamped to the exponent range
    // that MTL viewers and the Sweet Home 3D renderer treat as meaningful.
    let roughness = roughness.clamp(0.0, 1.0);
    let alpha = (roughness * roughness).max(1.0e-4);
    (2.0 / alpha - 2.0).clamp(1.0, 1000.0)
}

/// One triangle mesh bound to a single material.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkshopMesh {
    pub name: String,
    /// Index into [`WorkshopAsset::materials`].
    pub material: Option<usize>,
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub texture_coordinates: Vec<Vec2>,
    pub indices: Vec<u32>,
}

impl WorkshopMesh {
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    #[must_use]
    pub fn has_texture_coordinates(&self) -> bool {
        self.texture_coordinates.len() == self.positions.len()
            && !self.texture_coordinates.is_empty()
    }

    #[must_use]
    pub fn has_normals(&self) -> bool {
        self.normals.len() == self.positions.len() && !self.normals.is_empty()
    }

    /// Generates area-weighted vertex normals when the source omitted them.
    pub fn generate_normals(&mut self) {
        if self.has_normals() {
            return;
        }
        let mut normals = vec![Vec3::ZERO; self.positions.len()];
        for triangle in self.indices.chunks_exact(3) {
            let [a, b, c] = [
                triangle[0] as usize,
                triangle[1] as usize,
                triangle[2] as usize,
            ];
            let Some(((first, second), third)) = self
                .positions
                .get(a)
                .zip(self.positions.get(b))
                .zip(self.positions.get(c))
            else {
                continue;
            };
            // The un-normalized cross product is already area weighted.
            let face = (*second - *first).cross(*third - *first);
            normals[a] += face;
            normals[b] += face;
            normals[c] += face;
        }
        self.normals = normals
            .into_iter()
            .map(|normal| normal.try_normalize().unwrap_or(Vec3::Y))
            .collect();
    }
}

/// An axis-aligned bounding box in mesh coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetBounds {
    pub minimum: Vec3,
    pub maximum: Vec3,
}

impl AssetBounds {
    #[must_use]
    pub fn size(&self) -> Vec3 {
        (self.maximum - self.minimum).max(Vec3::ZERO)
    }

    #[must_use]
    pub fn center(&self) -> Vec3 {
        (self.minimum + self.maximum) * 0.5
    }
}

/// Real-world catalog dimensions in centimeters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssetDimensions {
    pub width: f32,
    pub depth: f32,
    pub height: f32,
}

impl AssetDimensions {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            width: clamp_dimension(self.width),
            depth: clamp_dimension(self.depth),
            height: clamp_dimension(self.height),
        }
    }
}

fn clamp_dimension(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_DIMENSION_CM, MAX_DIMENSION_CM)
    } else {
        MIN_DIMENSION_CM
    }
}

/// A complete generated furniture asset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkshopAsset {
    pub meshes: Vec<WorkshopMesh>,
    pub materials: Vec<WorkshopMaterial>,
    pub textures: Vec<WorkshopTexture>,
}

impl WorkshopAsset {
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.meshes.iter().map(|mesh| mesh.positions.len()).sum()
    }

    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.meshes.iter().map(WorkshopMesh::triangle_count).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triangle_count() == 0
    }

    #[must_use]
    pub fn bounds(&self) -> Option<AssetBounds> {
        let mut minimum = Vec3::splat(f32::INFINITY);
        let mut maximum = Vec3::splat(f32::NEG_INFINITY);
        let mut found = false;
        for position in self
            .meshes
            .iter()
            .flat_map(|mesh| mesh.positions.iter())
            .filter(|position| position.is_finite())
        {
            minimum = minimum.min(*position);
            maximum = maximum.max(*position);
            found = true;
        }
        found.then_some(AssetBounds { minimum, maximum })
    }

    /// Returns the proportional centimeter dimensions implied by the mesh
    /// bounds when the asset's largest axis is `largest_dimension` long.
    #[must_use]
    pub fn proportional_dimensions(&self, largest_dimension: f32) -> AssetDimensions {
        let size = self.bounds().map_or(Vec3::ONE, |bounds| bounds.size());
        let largest = size.max_element();
        let scale = if largest > f32::EPSILON {
            clamp_dimension(largest_dimension) / largest
        } else {
            1.0
        };
        AssetDimensions {
            width: size.x * scale,
            depth: size.z * scale,
            height: size.y * scale,
        }
        .clamped()
    }

    /// Applies a rotation to every position and normal.
    pub fn rotate(&mut self, rotation: Mat3) {
        // A non-uniform or mirrored basis needs the inverse transpose so that
        // normals stay perpendicular to the rotated surface.
        let normal_matrix = rotation.inverse().transpose();
        for mesh in &mut self.meshes {
            for position in &mut mesh.positions {
                *position = rotation * *position;
            }
            for normal in &mut mesh.normals {
                *normal = (normal_matrix * *normal).try_normalize().unwrap_or(Vec3::Y);
            }
        }
    }

    /// Centers the asset horizontally and rests it on the `Y = 0` ground plane,
    /// which is where Sweet Home 3D expects a piece's model origin to sit.
    pub fn center_on_ground(&mut self) {
        let Some(bounds) = self.bounds() else {
            return;
        };
        let center = bounds.center();
        let offset = Vec3::new(center.x, bounds.minimum.y, center.z);
        if offset.abs().max_element() <= f32::EPSILON {
            return;
        }
        for mesh in &mut self.meshes {
            for position in &mut mesh.positions {
                *position -= offset;
            }
        }
    }

    /// Applies one source photograph to the model with a front orthographic
    /// projection. This is the reliable texture fallback for geometry-only
    /// generators: every vertex receives a UV from its X/Y position and every
    /// material references the same source atlas.
    pub fn apply_front_projection_texture(&mut self, texture: WorkshopTexture) {
        let Some(bounds) = self.bounds() else {
            return;
        };
        let size = bounds.size();
        let width = size.x.max(f32::EPSILON);
        let height = size.y.max(f32::EPSILON);
        let texture_index = self.textures.len();
        self.textures.push(texture);

        if self.materials.is_empty() {
            self.materials.push(WorkshopMaterial {
                name: "source-photo".to_owned(),
                ..WorkshopMaterial::default()
            });
        }
        for material in &mut self.materials {
            let base = material.base_color();
            material.diffuse_texture = Some(texture_index);
            material.preserve_mapped_base_color(base);
        }
        for mesh in &mut self.meshes {
            if mesh
                .material
                .is_none_or(|index| index >= self.materials.len())
            {
                mesh.material = Some(0);
            }
            mesh.texture_coordinates = mesh
                .positions
                .iter()
                .map(|position| {
                    Vec2::new(
                        ((position.x - bounds.minimum.x) / width).clamp(0.0, 1.0),
                        (1.0 - (position.y - bounds.minimum.y) / height).clamp(0.0, 1.0),
                    )
                })
                .collect();
        }
    }

    /// Reduces untextured geometry toward the requested triangle target.
    /// Baked UVs and normals must stay on their original triangles. A
    /// position-only simplifier changes texture interpolation even when it
    /// preserves chart boundaries. Textured models are reduced by the model
    /// backend before UV unwrapping and texture baking instead.
    pub fn simplify_to_triangle_budget(&mut self, triangle_budget: usize) {
        let source_triangles = self.triangle_count();
        if source_triangles <= triangle_budget || triangle_budget == 0 {
            return;
        }
        for mesh in &mut self.meshes {
            if mesh.has_texture_coordinates()
                && mesh
                    .material
                    .and_then(|index| self.materials.get(index))
                    .is_some_and(|material| {
                        [
                            material.diffuse_texture,
                            material.normal_texture,
                            material.metallic_roughness_texture,
                            material.occlusion_texture,
                            material.emissive_texture,
                        ]
                        .iter()
                        .any(Option::is_some)
                    })
            {
                continue;
            }
            let triangles = mesh.triangle_count();
            if triangles == 0 {
                continue;
            }
            let target_triangles = ((triangle_budget as u128 * triangles as u128)
                / source_triangles as u128)
                .max(1) as usize;
            if triangles <= target_triangles {
                continue;
            }
            let positions = mesh
                .positions
                .iter()
                .map(|position| position.to_array())
                .collect::<Vec<_>>();
            let mut simplified = vec![0_u32; mesh.indices.len()];
            let target_indices = target_triangles.saturating_mul(3);
            let mut count = meshopt_rs::simplify::simplify(
                &mut simplified,
                &mesh.indices,
                &positions,
                target_indices,
                0.05,
            );
            if count > target_indices.saturating_add(target_indices / 10) {
                count = meshopt_rs::simplify::simplify_sloppy(
                    &mut simplified,
                    &mesh.indices,
                    &positions,
                    target_indices,
                );
            }
            simplified.truncate(count - count % 3);
            compact_mesh_vertices(mesh, simplified);
            mesh.generate_normals();
        }
    }

    /// Scales the mesh so its largest axis measures `largest_dimension`.
    pub fn normalize_scale(&mut self, largest_dimension: f32) {
        let Some(bounds) = self.bounds() else {
            return;
        };
        let largest = bounds.size().max_element();
        if largest <= f32::EPSILON {
            return;
        }
        let scale = clamp_dimension(largest_dimension) / largest;
        for mesh in &mut self.meshes {
            for position in &mut mesh.positions {
                *position *= scale;
            }
        }
    }

    /// A preview copy with the exact proportions of the declared catalog box.
    #[must_use]
    pub fn with_dimensions(&self, dimensions: AssetDimensions) -> Self {
        let mut asset = self.clone();
        let Some(bounds) = asset.bounds() else {
            return asset;
        };
        let size = bounds.size();
        let target = Vec3::new(dimensions.width, dimensions.height, dimensions.depth);
        let maximum = target.max_element().max(0.1);
        let scale = target / maximum / size.max(Vec3::splat(1.0e-6));
        for mesh in &mut asset.meshes {
            for position in &mut mesh.positions {
                *position *= scale;
            }
            for normal in &mut mesh.normals {
                *normal = (*normal / scale).normalize_or_zero();
            }
        }
        asset.center_on_ground();
        asset
    }

    /// Fills in missing normals for every mesh.
    pub fn generate_missing_normals(&mut self) {
        for mesh in &mut self.meshes {
            mesh.generate_normals();
        }
    }

    /// Drops degenerate meshes and remaps the surviving material indices.
    pub fn prune(&mut self) {
        self.meshes
            .retain(|mesh| mesh.triangle_count() > 0 && !mesh.positions.is_empty());
        let used = self
            .meshes
            .iter()
            .filter_map(|mesh| mesh.material)
            .collect::<std::collections::BTreeSet<_>>();
        if used.len() == self.materials.len() {
            return;
        }
        let mut remapped = Vec::with_capacity(used.len());
        let mut mapping = std::collections::BTreeMap::new();
        for index in used {
            if let Some(material) = self.materials.get(index) {
                mapping.insert(index, remapped.len());
                remapped.push(material.clone());
            }
        }
        for mesh in &mut self.meshes {
            mesh.material = mesh.material.and_then(|index| mapping.get(&index).copied());
        }
        self.materials = remapped;
    }

    /// Replaces a material's texture image, adding it to the asset when new.
    pub fn set_material_texture(&mut self, material: usize, texture: Option<WorkshopTexture>) {
        let Some(texture) = texture else {
            if let Some(material) = self.materials.get_mut(material) {
                let base = material.base_color();
                material.diffuse_texture = None;
                material.set_base_color([base[0], base[1], base[2]]);
            }
            return;
        };
        if self.materials.get(material).is_none() {
            return;
        }
        let index = self
            .textures
            .iter()
            .position(|candidate| candidate.bytes == texture.bytes)
            .unwrap_or_else(|| {
                self.textures.push(texture);
                self.textures.len() - 1
            });
        if let Some(material) = self.materials.get_mut(material) {
            let base = material.base_color();
            material.diffuse_texture = Some(index);
            material.preserve_mapped_base_color(base);
        }
    }

    /// A native result must bind a color image to geometry with usable UVs.
    #[must_use]
    pub fn has_textured_geometry(&self) -> bool {
        self.meshes.iter().any(|mesh| {
            mesh.has_texture_coordinates()
                && mesh
                    .material
                    .and_then(|i| self.materials.get(i))
                    .and_then(|m| m.diffuse_texture)
                    .and_then(|i| self.textures.get(i))
                    .is_some()
        })
    }

    /// Reports which textures are still referenced by a material.
    #[must_use]
    pub fn referenced_textures(&self) -> std::collections::BTreeSet<usize> {
        self.materials
            .iter()
            .flat_map(|material| {
                [
                    material.diffuse_texture,
                    material.normal_texture,
                    material.metallic_roughness_texture,
                    material.occlusion_texture,
                    material.emissive_texture,
                ]
            })
            .flatten()
            .collect()
    }

    /// Validates the asset against bounded limits.
    pub fn validate(&self, limits: &AssetLimits) -> Result<(), AssetError> {
        if self.meshes.len() > limits.max_meshes {
            return Err(AssetError::Limit("mesh count"));
        }
        if self.materials.len() > limits.max_materials {
            return Err(AssetError::Limit("material count"));
        }
        if self.textures.len() > limits.max_textures {
            return Err(AssetError::Limit("texture count"));
        }
        let mut vertices = 0usize;
        let mut indices = 0usize;
        for mesh in &self.meshes {
            vertices = vertices
                .checked_add(mesh.positions.len())
                .ok_or(AssetError::Limit("vertex count"))?;
            indices = indices
                .checked_add(mesh.indices.len())
                .ok_or(AssetError::Limit("index count"))?;
            if vertices > limits.max_vertices {
                return Err(AssetError::Limit("vertex count"));
            }
            if indices > limits.max_indices {
                return Err(AssetError::Limit("index count"));
            }
            if mesh.indices.len() % 3 != 0 {
                return Err(AssetError::NonTriangular);
            }
            if let Some(material) = mesh.material
                && material >= self.materials.len()
            {
                return Err(AssetError::UnknownMaterial(material));
            }
            let vertex_count = mesh.positions.len() as u32;
            if mesh.indices.iter().any(|index| *index >= vertex_count) {
                return Err(AssetError::IndexOutOfRange);
            }
        }
        for texture in &self.textures {
            if texture.bytes.len() > limits.max_texture_bytes {
                return Err(AssetError::Limit("texture bytes"));
            }
        }
        for material in &self.materials {
            for texture in [
                material.diffuse_texture,
                material.normal_texture,
                material.metallic_roughness_texture,
                material.occlusion_texture,
                material.emissive_texture,
            ]
            .into_iter()
            .flatten()
            {
                if texture >= self.textures.len() {
                    return Err(AssetError::UnknownTexture(texture));
                }
            }
        }
        Ok(())
    }
}

fn compact_mesh_vertices(mesh: &mut WorkshopMesh, indices: Vec<u32>) {
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut positions = Vec::new();
    let mut normals = mesh.has_normals().then(Vec::new);
    let mut texture_coordinates = mesh.has_texture_coordinates().then(Vec::new);
    let mut compact_indices = Vec::with_capacity(indices.len());
    for old in indices {
        let old_index = old as usize;
        if old_index >= mesh.positions.len() {
            continue;
        }
        let new_index = if remap[old_index] == u32::MAX {
            let new_index = positions.len() as u32;
            remap[old_index] = new_index;
            positions.push(mesh.positions[old_index]);
            if let Some(compact) = &mut normals {
                compact.push(mesh.normals[old_index]);
            }
            if let Some(compact) = &mut texture_coordinates {
                compact.push(mesh.texture_coordinates[old_index]);
            }
            new_index
        } else {
            remap[old_index]
        };
        compact_indices.push(new_index);
    }
    mesh.positions = positions;
    mesh.normals = normals.unwrap_or_default();
    mesh.texture_coordinates = texture_coordinates.unwrap_or_default();
    mesh.indices = compact_indices;
}

/// A structural problem in a generated asset.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AssetError {
    #[error("generated asset exceeds the bounded {0}")]
    Limit(&'static str),
    #[error("generated asset contains a non-triangular primitive")]
    NonTriangular,
    #[error("generated asset references unknown material {0}")]
    UnknownMaterial(usize),
    #[error("generated asset references unknown texture {0}")]
    UnknownTexture(usize),
    #[error("generated asset contains an out-of-range vertex index")]
    IndexOutOfRange,
    #[error("generated asset contains no geometry")]
    Empty,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_target_preserves_an_already_baked_texture() {
        let mut mesh = WorkshopMesh {
            material: Some(0),
            ..Default::default()
        };
        for y in 0..9 {
            for x in 0..9 {
                let u = x as f32 / 8.;
                let v = y as f32 / 8.;
                mesh.positions.push(Vec3::new(u, v, 0.));
                mesh.normals.push(Vec3::Z);
                mesh.texture_coordinates.push(Vec2::new(u * u, v * v));
            }
        }
        for y in 0..8 {
            for x in 0..8 {
                let a = y * 9 + x;
                mesh.indices.extend([a, a + 1, a + 10, a, a + 10, a + 9]);
            }
        }
        let image = image::RgbaImage::from_fn(32, 32, |x, y| {
            image::Rgba(if (x / 4 + y / 4) % 2 == 0 {
                [220, 40, 20, 255]
            } else {
                [20, 50, 220, 255]
            })
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let mut asset = WorkshopAsset {
            meshes: vec![mesh],
            materials: vec![WorkshopMaterial {
                diffuse_texture: Some(0),
                ..Default::default()
            }],
            textures: vec![WorkshopTexture::new("atlas.png", bytes.into_inner())],
        };
        let options = crate::PreviewOptions {
            width: 96,
            height: 96,
            yaw: 0.,
            pitch: 0.,
            ..Default::default()
        };
        let before = crate::render_preview(&asset, &options);
        asset.simplify_to_triangle_budget(8);
        assert!(
            crate::render_preview(&asset, &options) == before,
            "reducing geometry after the texture bake changed where atlas colors appear"
        );
    }

    fn triangle_asset() -> WorkshopAsset {
        WorkshopAsset {
            meshes: vec![WorkshopMesh {
                name: "mesh".to_owned(),
                material: Some(0),
                positions: vec![
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(2.0, 0.0, 0.0),
                    Vec3::new(0.0, 4.0, 1.0),
                ],
                normals: Vec::new(),
                texture_coordinates: Vec::new(),
                indices: vec![0, 1, 2],
            }],
            materials: vec![WorkshopMaterial::default()],
            textures: Vec::new(),
        }
    }

    #[test]
    fn bounds_and_proportional_dimensions_follow_the_mesh_aspect_ratio() {
        let asset = triangle_asset();
        let bounds = asset.bounds().expect("bounds");
        assert_eq!(bounds.minimum, Vec3::ZERO);
        assert_eq!(bounds.maximum, Vec3::new(2.0, 4.0, 1.0));

        // The largest axis is Y, so a 200 cm height scales X to 100 and Z to 50.
        let dimensions = asset.proportional_dimensions(200.0);
        assert!((dimensions.height - 200.0).abs() < 1.0e-3);
        assert!((dimensions.width - 100.0).abs() < 1.0e-3);
        assert!((dimensions.depth - 50.0).abs() < 1.0e-3);
    }

    #[test]
    fn generated_normals_are_unit_length_and_face_the_triangle_plane() {
        let mut asset = triangle_asset();
        assert!(!asset.meshes[0].has_normals());
        asset.generate_missing_normals();

        let mesh = &asset.meshes[0];
        assert!(mesh.has_normals());
        let expected = (Vec3::new(2.0, 0.0, 0.0) - Vec3::ZERO)
            .cross(Vec3::new(0.0, 4.0, 1.0) - Vec3::ZERO)
            .normalize();
        for normal in &mesh.normals {
            assert!((normal.length() - 1.0).abs() < 1.0e-5);
            assert!((*normal - expected).length() < 1.0e-5);
        }
    }

    #[test]
    fn centering_rests_the_asset_on_the_ground_plane_and_centers_its_footprint() {
        let mut asset = triangle_asset();
        asset.center_on_ground();
        let bounds = asset.bounds().expect("bounds");

        assert!(bounds.minimum.y.abs() < 1.0e-6);
        assert!(bounds.center().x.abs() < 1.0e-6);
        assert!(bounds.center().z.abs() < 1.0e-6);
    }

    #[test]
    fn metallic_materials_move_their_color_into_the_specular_channel() {
        let metal = WorkshopMaterial::from_physical("metal", [0.9, 0.6, 0.2, 1.0], 1.0, 0.2);
        assert_eq!(metal.diffuse, [0.0, 0.0, 0.0]);
        assert!((metal.specular[0] - 0.9).abs() < 1.0e-6);

        let plastic = WorkshopMaterial::from_physical("plastic", [0.9, 0.6, 0.2, 1.0], 0.0, 1.0);
        assert!((plastic.diffuse[0] - 0.9).abs() < 1.0e-6);
        assert_eq!(plastic.specular, [0.0, 0.0, 0.0]);
        // Fully rough surfaces collapse to the lowest meaningful exponent.
        assert!((plastic.shininess - 1.0).abs() < 1.0e-6);

        // Smoother surfaces raise the exponent monotonically.
        let glossy = WorkshopMaterial::from_physical("glossy", [0.5; 4], 0.0, 0.1);
        assert!(glossy.shininess > plastic.shininess);
    }

    #[test]
    fn editing_the_physical_channels_round_trips_the_base_color() {
        let mut material = WorkshopMaterial::from_physical("wood", [0.4, 0.3, 0.1, 1.0], 0.0, 0.8);
        material.set_physical(1.0, 0.3);

        let recovered = material.base_color();
        assert!((recovered[0] - 0.4).abs() < 1.0e-5);
        assert!((recovered[1] - 0.3).abs() < 1.0e-5);
        assert!((recovered[2] - 0.1).abs() < 1.0e-5);
    }

    #[test]
    fn validation_rejects_structurally_invalid_assets() {
        let limits = AssetLimits::default();
        assert!(triangle_asset().validate(&limits).is_ok());

        let mut out_of_range = triangle_asset();
        out_of_range.meshes[0].indices = vec![0, 1, 9];
        assert_eq!(
            out_of_range.validate(&limits),
            Err(AssetError::IndexOutOfRange)
        );

        let mut unknown_material = triangle_asset();
        unknown_material.meshes[0].material = Some(4);
        assert_eq!(
            unknown_material.validate(&limits),
            Err(AssetError::UnknownMaterial(4))
        );

        let mut partial_triangle = triangle_asset();
        partial_triangle.meshes[0].indices = vec![0, 1];
        assert_eq!(
            partial_triangle.validate(&limits),
            Err(AssetError::NonTriangular)
        );

        let mut unknown_texture = triangle_asset();
        unknown_texture.materials[0].diffuse_texture = Some(0);
        assert_eq!(
            unknown_texture.validate(&limits),
            Err(AssetError::UnknownTexture(0))
        );
    }

    #[test]
    fn pruning_drops_empty_meshes_and_compacts_material_indices() {
        let mut asset = triangle_asset();
        asset.materials.push(WorkshopMaterial {
            name: "unused".to_owned(),
            ..WorkshopMaterial::default()
        });
        asset.meshes.push(WorkshopMesh::default());
        asset.meshes[0].material = Some(1);

        asset.prune();

        assert_eq!(asset.meshes.len(), 1);
        assert_eq!(asset.materials.len(), 1);
        assert_eq!(asset.materials[0].name, "unused");
        assert_eq!(asset.meshes[0].material, Some(0));
    }

    #[test]
    fn assigning_the_same_texture_twice_reuses_one_stored_image() {
        let mut asset = triangle_asset();
        asset.materials.push(WorkshopMaterial::default());

        asset.set_material_texture(0, Some(WorkshopTexture::new("a.png", vec![1, 2, 3])));
        asset.set_material_texture(1, Some(WorkshopTexture::new("b.png", vec![1, 2, 3])));

        assert_eq!(asset.textures.len(), 1);
        assert_eq!(asset.materials[0].diffuse_texture, Some(0));
        assert_eq!(asset.materials[1].diffuse_texture, Some(0));
        assert_eq!(asset.referenced_textures().len(), 1);

        asset.set_material_texture(0, None);
        assert_eq!(asset.materials[0].diffuse_texture, None);
    }

    #[test]
    fn assigning_and_clearing_a_texture_preserves_physical_base_color() {
        let mut asset = triangle_asset();
        asset.materials[0] =
            WorkshopMaterial::from_physical("gold", [0.8, 0.5, 0.2, 1.0], 1.0, 0.3);
        asset.set_material_texture(0, Some(WorkshopTexture::new("color.png", vec![1])));
        assert_eq!(asset.materials[0].base_color(), [0.8, 0.5, 0.2, 1.0]);
        assert_eq!(asset.materials[0].diffuse, [0.8, 0.5, 0.2]);
        asset.set_material_texture(0, None);
        assert_eq!(asset.materials[0].base_color(), [0.8, 0.5, 0.2, 1.0]);
        assert_eq!(asset.materials[0].diffuse, [0.0; 3]);
    }

    #[test]
    fn rotation_keeps_normals_perpendicular_to_the_rotated_surface() {
        let mut asset = triangle_asset();
        asset.generate_missing_normals();
        let before = asset.meshes[0].normals[0];

        let rotation = Mat3::from_rotation_x(std::f32::consts::FRAC_PI_2);
        asset.rotate(rotation);

        let after = asset.meshes[0].normals[0];
        assert!((after.length() - 1.0).abs() < 1.0e-5);
        assert!((after - rotation * before).length() < 1.0e-5);
    }
}
