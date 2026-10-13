//! Deterministic CPU fallback rasterizer for the 3D viewport.
//!
//! Input and camera transforms use Sweet Home 3D's Java coordinates: X is plan
//! X, Y is elevation, and Z is plan Y. Camera space looks along negative Z.
//! The default 2.5 cm front clip is the base value used by
//! `HomeComponent3D.updateView` in r9047.

use geo::{BooleanOps, ConvexHull, Coord, LineString, MultiPoint, MultiPolygon, Point, Polygon};
use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};
use rayon::prelude::*;
use sh3d_core::{Camera, FurnitureKind, Home, HomePieceOfFurniture, ObjectId};
use sh3d_scene::{
    ModelCullFace, ModelPrimitive, SceneCamera, SceneEnvironment3d, SceneFurnitureModelInstance,
    SceneFurnitureModels, SceneGraph, SceneLightKind, SceneLightScope, SceneMeshPart,
    SceneModelAsset, SceneModelMeshPart, SceneModelTextureMapping, SceneNode, SceneNodeKind,
    SceneSurfaceTextures, SceneTextureTransform, project_model_opening_meshes,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use thiserror::Error;

pub const JAVA_NEAR_CLIP_CM: f32 = 2.5;
pub const JAVA_FRONT_BACK_RATIO: f32 = 500_000.0;

/// Deliberate gaps in the deterministic CPU fallback. Callers may use this to
/// decide when a richer renderer is required instead of silently assuming
/// parity with Java 3D.
pub const CPU_RASTER_COMPATIBILITY_GAPS: &[&str] = &[
    "Java Material emissive color, separate lighting-enable flags, and two-sided lighting aren't evaluated",
    "visibility shadows are a deterministic CPU extension; r9047 Java3D preview lights don't cast geometry shadows",
    "visibility shadows treat transparent triangles as non-blocking and don't alpha-test blocker textures",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RasterCullFace {
    Back,
    Front,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterVertex {
    pub position_world_cm: Vec3,
    pub normal_world: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterTriangle {
    pub key: u64,
    pub vertices: [RasterVertex; 3],
    /// Java fixed-function component RGB and opacity, clamped to `0..=1`.
    pub color: Vec4,
    pub cull_face: RasterCullFace,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterLineVertex {
    pub position_world_cm: Vec3,
    pub texture_coordinate: Vec2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterLineSegment {
    pub key: u64,
    pub vertices: [RasterLineVertex; 2],
    pub color: Vec4,
    pub texture_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterBackgroundVertex {
    pub direction_world: Vec3,
    pub texture_coordinate: Vec2,
    pub color: Vec4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterBackgroundTriangle {
    pub key: u64,
    pub vertices: [RasterBackgroundVertex; 3],
    pub color: Vec4,
    pub texture_index: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RasterScene {
    pub triangles: Vec<RasterTriangle>,
    pub line_segments: Vec<RasterLineSegment>,
    /// Camera-centred Java `Background` geometry, rasterized at the far plane.
    pub background_triangles: Vec<RasterBackgroundTriangle>,
    /// When present this is the Java sky color beneath alpha sky texels.
    pub clear_color_override: Option<Vec4>,
    /// Retained for serialized diagnostics produced by older callers.
    pub omitted_line_parts: usize,
    pub textures: Vec<RasterTexture>,
    /// Sparse UV bindings keyed to triangles keep raw color-only input small.
    pub texture_bindings: Vec<RasterTextureBinding>,
    /// Sparse Java material channels keyed to triangles. Legacy lighting does
    /// not consult these bindings, preserving color-only raster bytes.
    pub material_bindings: Vec<RasterMaterialBinding>,
    /// Stable appearance-slot identity keyed to triangles. Unlike material
    /// parameters, this survives color, PBR, and texture-content edits.
    pub appearance_slot_bindings: Vec<RasterAppearanceSlotBinding>,
    /// Owner group of every entry of `triangles`, in the same order. Incremental
    /// renderers rebuild only the groups whose triangles actually changed, so
    /// moving one piece of furniture no longer invalidates the whole scene.
    /// Producers that do not track object identity leave this empty.
    pub triangle_groups: Vec<RasterTriangleGroup>,
    /// Stable scenery owners, retained by the live renderer independently of home objects.
    pub surroundings_groups: std::collections::BTreeMap<u64, String>,
}

/// Stable identity of the home object a triangle belongs to.
///
/// `RasterScene` triangles are ordered by object, so the owner of a triangle is
/// stored once per contiguous run instead of once per triangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterTriangleGroup {
    /// Stable hash of the owning [`ObjectId`], or `0` for scene-wide geometry
    /// such as the ground, the sky and projected furniture shadows.
    pub group: u64,
    /// Index of the first triangle of the run inside `RasterScene::triangles`.
    pub first_triangle: usize,
    /// Number of triangles in the run.
    pub triangle_count: usize,
}

/// Hashes an object id into the stable group id used by incremental renderers.
///
/// `0` is reserved for geometry that belongs to no home object, so a real
/// object never collapses onto it.
#[must_use]
pub fn raster_group_id(id: &ObjectId) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in id.as_str().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if hash == 0 { 1 } else { hash }
}

/// Apply complete PBR finishes to the existing geometry and physical UVs.
pub fn apply_finishes(
    scene: &mut RasterScene,
    surfaces: &SceneSurfaceTextures,
    texture_offset: usize,
) {
    let slots = scene
        .appearance_slot_bindings
        .iter()
        .map(|s| (s.triangle_key, s.appearance_slot))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut parameters = std::collections::BTreeMap::new();
    for finish in &surfaces.finishes {
        let group = raster_group_id(&finish.source_id);
        for range in scene.triangle_groups.iter().filter(|r| r.group == group) {
            for index in range.first_triangle..range.first_triangle + range.triangle_count {
                let triangle = &mut scene.triangles[index];
                if finish
                    .slot
                    .is_some_and(|slot| slots.get(&triangle.key) != Some(&(slot as u64)))
                {
                    continue;
                }
                triangle.color.x = finish.finish.tint[0].powf(2.2);
                triangle.color.y = finish.finish.tint[1].powf(2.2);
                triangle.color.z = finish.finish.tint[2].powf(2.2);
                parameters.insert(triangle.key, finish);
            }
        }
    }
    for material in &mut scene.material_bindings {
        if let Some(f) = parameters.get(&material.triangle_key) {
            material.base_color_encoding = RasterColorEncoding::Linear;
            material.roughness = (1.0 - f.finish.glossiness).clamp(0.04, 1.0);
            material.metallic = f.finish.metallic;
            material.normal_texture_index = f.normal.map(|i| texture_offset + i);
            material.roughness_texture_index = f.roughness.map(|i| texture_offset + i);
            material.metallic_texture_index = f.metallic.map(|i| texture_offset + i);
            material.occlusion_texture_index = f.ao.map(|i| texture_offset + i);
            material.height_texture_index = f.height.map(|i| texture_offset + i);
        }
    }
    crate::finish_tile_joints::apply(scene, surfaces);
    crate::finish_displacement::apply(scene, surfaces, texture_offset);
}

impl RasterScene {
    /// Resolves one furniture instance into normalized local coordinates.
    ///
    /// The returned geometry and appearance are independent of the piece's
    /// world placement. Live renderers can therefore cache it as a visual
    /// asset and publish placement changes separately.
    #[must_use]
    pub fn from_furniture_instance_local(
        furniture: &SceneFurnitureModels,
        source_id: &ObjectId,
    ) -> Option<Self> {
        let instance = furniture
            .instances
            .iter()
            .find(|instance| &instance.source_id == source_id)?;
        let asset = furniture.assets.get(instance.asset_index)?;
        let mut scene = Self {
            textures: furniture
                .textures
                .iter()
                .map(|texture| RasterTexture {
                    key: texture.key.clone(),
                    width: texture.width,
                    height: texture.height,
                    rgba: texture.rgba.clone(),
                })
                .collect(),
            ..Self::default()
        };
        let mut key = 0;
        append_furniture_instance(
            &mut scene,
            instance,
            asset,
            instance.normalization,
            &mut key,
        );
        apply_finishes(
            &mut scene,
            &SceneSurfaceTextures {
                finishes: furniture.finishes.clone(),
                ..Default::default()
            },
            0,
        );
        Some(scene)
    }

    /// Rebuild only one object's appearance/UV data against already uploaded
    /// furniture textures. Texture indices retain their original meaning.
    #[must_use]
    pub fn furniture_instance_geometry(
        furniture: &SceneFurnitureModels,
        source_id: &ObjectId,
    ) -> Option<Self> {
        let instance = furniture
            .instances
            .iter()
            .find(|instance| &instance.source_id == source_id)?;
        let asset = furniture.assets.get(instance.asset_index)?;
        let mut scene = Self::default();
        append_furniture_instance(&mut scene, instance, asset, instance.model_to_world, &mut 0);
        Some(scene)
    }

    /// Records that every triangle pushed since `first_triangle` belongs to
    /// `group`, merging with the previous run when the owner is unchanged.
    pub(crate) fn close_triangle_group(&mut self, group: u64, first_triangle: usize) {
        let triangle_count = self.triangles.len().saturating_sub(first_triangle);
        if triangle_count == 0 {
            return;
        }
        if let Some(last) = self.triangle_groups.last_mut()
            && last.group == group
            && last.first_triangle + last.triangle_count == first_triangle
        {
            last.triangle_count += triangle_count;
            return;
        }
        self.triangle_groups.push(RasterTriangleGroup {
            group,
            first_triangle,
            triangle_count,
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterTexture {
    pub key: String,
    pub width: u32,
    pub height: u32,
    /// Top-to-bottom row-major straight-alpha RGBA8 pixels.
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterTextureBinding {
    pub triangle_key: u64,
    pub texture_index: usize,
    pub texture_coordinates: [Vec2; 3],
}

/// Encoding of the resolved diffuse multiplier. Legacy raster previews retain
/// its numeric values; linear-light adapters decode packed Home paint once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RasterColorEncoding {
    #[default]
    Linear,
    Srgb,
}

impl RasterColorEncoding {
    pub fn to_linear(self, color: Vec4) -> Vec4 {
        if self == Self::Linear {
            return color;
        }
        let decode = |value: f32| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        Vec4::new(decode(color.x), decode(color.y), decode(color.z), color.w)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterMaterialBinding {
    pub base_color_encoding: RasterColorEncoding,
    pub optical_surface: Option<sh3d_scene::OpticalSurface>,
    pub triangle_key: u64,
    /// Clear optical transmission, distinct from generic fractional alpha.
    pub thin_translucent: bool,
    pub ambient_rgb: Vec3,
    pub specular_rgb: Vec3,
    /// Java3D `Material` exponent in `0..=128`.
    pub shininess: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub normal_texture_index: Option<usize>,
    pub roughness_texture_index: Option<usize>,
    pub metallic_texture_index: Option<usize>,
    pub occlusion_texture_index: Option<usize>,
    pub emissive_texture_index: Option<usize>,
    /// Authored linear HDR radiance, multiplied by the emission map if present.
    pub emissive_color_linear: Option<Vec3>,
    pub opacity_texture_index: Option<usize>,
    /// Grayscale height map used for parallax by renderers that support it.
    pub height_texture_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterAppearanceSlotBinding {
    pub triangle_key: u64,
    pub appearance_slot: u64,
}

fn append_furniture_instance(
    scene: &mut RasterScene,
    instance: &SceneFurnitureModelInstance,
    asset: &SceneModelAsset,
    model_to_output: Mat4,
    key: &mut u64,
) {
    let group = raster_group_id(&instance.source_id);
    let group_first_triangle = scene.triangles.len();
    let normal_transform = normal_matrix(model_to_output);
    for (part_index, part) in asset.parts.iter().enumerate() {
        // Java's material visibility is independent of whole-piece paint.
        if asset
            .materials
            .get(part.material_slot)
            .is_some_and(|material| {
                instance.material_overrides.iter().any(|override_| {
                    override_.name == material.name
                        && override_
                            .color
                            .is_some_and(|color| color & 0xff00_0000 == 0)
                })
            })
        {
            continue;
        }
        if part.primitive == ModelPrimitive::LineStrips {
            let appearance = furniture_appearance(instance, asset, part);
            let mut start = 0_usize;
            for strip_length in &part.strip_lengths {
                let end = start.saturating_add(*strip_length as usize);
                let Some(strip) = part.vertices.get(start..end) else {
                    break;
                };
                for pair in strip.windows(2) {
                    scene.line_segments.push(RasterLineSegment {
                        key: *key,
                        vertices: [pair[0], pair[1]].map(|vertex| RasterLineVertex {
                            position_world_cm: model_to_output.transform_point3(vertex.position),
                            texture_coordinate: furniture_texture_coordinate(
                                appearance.texture,
                                vertex.position,
                                vertex.texture_coordinate,
                                asset,
                                instance,
                            ),
                        }),
                        color: appearance.color.extend(appearance.opacity),
                        texture_index: appearance.texture.map(|texture| texture.texture_index),
                    });
                    *key += 1;
                }
                start = end;
            }
            continue;
        }
        let appearance = furniture_appearance(instance, asset, part);
        for triangle in part.indices.chunks_exact(3) {
            let mut vertices = [RasterVertex {
                position_world_cm: Vec3::ZERO,
                normal_world: Vec3::Y,
            }; 3];
            let mut texture_coordinates = [Vec2::ZERO; 3];
            let mut valid = true;
            for ((destination, texture_coordinate), index) in vertices
                .iter_mut()
                .zip(&mut texture_coordinates)
                .zip(triangle)
            {
                let Some(vertex) = usize::try_from(*index)
                    .ok()
                    .and_then(|index| part.vertices.get(index))
                else {
                    valid = false;
                    break;
                };
                destination.position_world_cm = model_to_output.transform_point3(vertex.position);
                let normal_world = vertex.normal.map_or(Vec3::Y, |normal| {
                    (normal_transform * normal).normalize_or_zero()
                });
                // Java selects both the visible and lit side for authored back
                // faces. Mirroring already belongs to the normal transform.
                destination.normal_world = if instance.back_face_shown {
                    -normal_world
                } else {
                    normal_world
                };
                *texture_coordinate = furniture_texture_coordinate(
                    appearance.texture,
                    vertex.position,
                    vertex.texture_coordinate,
                    asset,
                    instance,
                );
            }
            if valid {
                scene.triangles.push(RasterTriangle {
                    key: *key,
                    vertices,
                    color: appearance.color.extend(appearance.opacity),
                    cull_face: match instance.cull_face {
                        ModelCullFace::Back => RasterCullFace::Back,
                        ModelCullFace::Front => RasterCullFace::Front,
                        ModelCullFace::None => RasterCullFace::None,
                    },
                });
                scene.material_bindings.push(RasterMaterialBinding {
                    base_color_encoding: appearance.color_encoding,
                    optical_surface: appearance.optical_surface,
                    triangle_key: *key,
                    ambient_rgb: appearance.ambient,
                    specular_rgb: appearance.specular,
                    shininess: appearance.shininess,
                    roughness: appearance.roughness,
                    metallic: appearance.metallic,
                    normal_texture_index: appearance.normal_texture_index,
                    roughness_texture_index: appearance.roughness_texture_index,
                    metallic_texture_index: appearance.metallic_texture_index,
                    occlusion_texture_index: appearance.occlusion_texture_index,
                    emissive_texture_index: appearance.emissive_texture_index,
                    emissive_color_linear: appearance.emissive_color_linear,
                    opacity_texture_index: appearance.opacity_texture_index,
                    height_texture_index: None,
                    thin_translucent: appearance.thin_translucent,
                });
                scene
                    .appearance_slot_bindings
                    .push(RasterAppearanceSlotBinding {
                        triangle_key: *key,
                        appearance_slot: part_index as u64,
                    });
                if let Some(texture) = appearance.texture {
                    scene.texture_bindings.push(RasterTextureBinding {
                        triangle_key: *key,
                        texture_index: texture.texture_index,
                        texture_coordinates,
                    });
                }
                *key += 1;
            }
        }
    }
    scene.close_triangle_group(group, group_first_triangle);
}

impl RasterScene {
    /// Converts room/wall meshes and loaded furniture instances.
    #[must_use]
    pub fn from_scene(graph: &SceneGraph, furniture: &SceneFurnitureModels) -> Self {
        Self::from_scene_internal(graph, furniture, None, None)
    }

    /// Adds resolved room and wall textures without changing the color-only
    /// constructor used by existing callers.
    #[must_use]
    pub fn from_scene_with_surface_textures(
        graph: &SceneGraph,
        furniture: &SceneFurnitureModels,
        surfaces: &SceneSurfaceTextures,
    ) -> Self {
        Self::from_scene_internal(graph, furniture, Some(surfaces), None)
    }

    /// Adds Java ground, sky and optional plan-image-on-ground projection.
    #[must_use]
    pub fn from_scene_with_environment(
        graph: &SceneGraph,
        furniture: &SceneFurnitureModels,
        environment: &SceneEnvironment3d,
    ) -> Self {
        Self::from_scene_internal(graph, furniture, None, Some(environment))
    }

    /// Full additive constructor for resolved object and environment textures.
    #[must_use]
    pub fn from_scene_with_surface_textures_and_environment(
        graph: &SceneGraph,
        furniture: &SceneFurnitureModels,
        surfaces: &SceneSurfaceTextures,
        environment: &SceneEnvironment3d,
    ) -> Self {
        Self::from_scene_internal(graph, furniture, Some(surfaces), Some(environment))
    }

    fn from_scene_internal(
        graph: &SceneGraph,
        furniture: &SceneFurnitureModels,
        surfaces: Option<&SceneSurfaceTextures>,
        environment: Option<&SceneEnvironment3d>,
    ) -> Self {
        let mut scene = Self {
            textures: furniture
                .textures
                .iter()
                .map(|texture| RasterTexture {
                    key: texture.key.clone(),
                    width: texture.width,
                    height: texture.height,
                    rgba: texture.rgba.clone(),
                })
                .collect(),
            ..Self::default()
        };
        let surface_texture_offset = scene.textures.len();
        if let Some(surfaces) = surfaces {
            scene
                .textures
                .extend(surfaces.textures.iter().map(|texture| RasterTexture {
                    key: texture.key.clone(),
                    width: texture.width,
                    height: texture.height,
                    rgba: texture.rgba.clone(),
                }));
        }
        let environment_texture_offset = scene.textures.len();
        if let Some(environment) = environment {
            scene.textures.extend(
                environment
                    .textures
                    .iter()
                    .chain(environment.surroundings_textures.iter())
                    .map(|texture| RasterTexture {
                        key: texture.key.clone(),
                        width: texture.width,
                        height: texture.height,
                        rgba: texture.rgba.clone(),
                    }),
            );
            scene.clear_color_override = Some(packed_rgb(graph.environment.sky_color).extend(1.0));
        }
        let surface_bindings = surfaces
            .into_iter()
            .flat_map(|surfaces| &surfaces.bindings)
            .map(|binding| (binding.mesh_key.as_str(), binding))
            .collect::<BTreeMap<_, _>>();
        let mut key = 0_u64;
        let mut visible_source_ids = BTreeSet::new();
        collect_visible_source_ids(&graph.root, &mut visible_source_ids);
        for mesh in graph.geometry.meshes() {
            if !visible_source_ids.contains(&mesh.source_id) {
                continue;
            }
            let group = raster_group_id(&mesh.source_id);
            let group_first_triangle = scene.triangles.len();
            let opacity = if matches!(
                mesh.part,
                SceneMeshPart::WallLeftSide
                    | SceneMeshPart::WallRightSide
                    | SceneMeshPart::WallStartCap
                    | SceneMeshPart::WallEndCap
                    | SceneMeshPart::WallTop
                    | SceneMeshPart::WallBottom
                    | SceneMeshPart::WallOpeningReveal
                    | SceneMeshPart::WallLeftBaseboard
                    | SceneMeshPart::WallRightBaseboard
            ) {
                1.0 - graph.environment.walls_alpha.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let surface_binding = surface_bindings.get(mesh.key.as_str()).copied();
            // Room3D and Wall3D replace the surface material with Java's
            // default white material whenever a HomeTexture is present.
            let rgb = if surface_binding.is_some() {
                Vec3::ONE
            } else {
                packed_rgb(mesh.material.color.unwrap_or(0xB0_B0_B0))
            };
            let material = RasterMaterialBinding {
                base_color_encoding: if surface_binding.is_some() {
                    RasterColorEncoding::Linear
                } else {
                    RasterColorEncoding::Srgb
                },
                ..java_surface_material(rgb, mesh.material.shininess, surface_binding.is_some())
            };
            for triangle in mesh.indices.chunks_exact(3) {
                let Some(vertices) = indexed_vertices(
                    triangle,
                    &mesh.vertices,
                    |vertex| vertex.position_cm,
                    |vertex| vertex.normal,
                ) else {
                    continue;
                };
                scene.triangles.push(RasterTriangle {
                    key,
                    vertices,
                    color: rgb.extend(opacity),
                    cull_face: RasterCullFace::Back,
                });
                scene.material_bindings.push(RasterMaterialBinding {
                    triangle_key: key,
                    ..material
                });
                scene
                    .appearance_slot_bindings
                    .push(RasterAppearanceSlotBinding {
                        triangle_key: key,
                        appearance_slot: mesh.material.slot as u64,
                    });
                if let Some(binding) = surface_binding
                    && let Some(texture_coordinates) =
                        indexed_texture_coordinates(triangle, &mesh.vertices, |vertex| {
                            binding.transform.transform(vertex.texture_uv_cm)
                        })
                {
                    scene.texture_bindings.push(RasterTextureBinding {
                        triangle_key: key,
                        texture_index: surface_texture_offset + binding.texture_index,
                        texture_coordinates,
                    });
                }
                key += 1;
            }
            scene.close_triangle_group(group, group_first_triangle);
        }
        for mesh in project_model_opening_meshes(graph, furniture) {
            if !visible_source_ids.contains(&mesh.source_id) {
                continue;
            }
            let group = raster_group_id(&mesh.source_id);
            let group_first_triangle = scene.triangles.len();
            let surface_binding = graph.geometry.meshes().find_map(|source| {
                (source.source_id == mesh.source_id && source.material.slot == mesh.material.slot)
                    .then(|| surface_bindings.get(source.key.as_str()).copied())
                    .flatten()
            });
            let rgb = if surface_binding.is_some() {
                Vec3::ONE
            } else {
                packed_rgb(mesh.material.color.unwrap_or(0xB0_B0_B0))
            };
            let material = RasterMaterialBinding {
                base_color_encoding: if surface_binding.is_some() {
                    RasterColorEncoding::Linear
                } else {
                    RasterColorEncoding::Srgb
                },
                ..java_surface_material(rgb, mesh.material.shininess, surface_binding.is_some())
            };
            for triangle in mesh.indices.chunks_exact(3) {
                let Some(vertices) = indexed_vertices(
                    triangle,
                    &mesh.vertices,
                    |vertex| vertex.position_cm,
                    |vertex| vertex.normal,
                ) else {
                    continue;
                };
                scene.triangles.push(RasterTriangle {
                    key,
                    vertices,
                    color: rgb.extend(1.0 - graph.environment.walls_alpha.clamp(0.0, 1.0)),
                    cull_face: RasterCullFace::Back,
                });
                scene.material_bindings.push(RasterMaterialBinding {
                    triangle_key: key,
                    ..material
                });
                scene
                    .appearance_slot_bindings
                    .push(RasterAppearanceSlotBinding {
                        triangle_key: key,
                        appearance_slot: mesh.material.slot as u64,
                    });
                if let Some(binding) = surface_binding
                    && let Some(texture_coordinates) =
                        indexed_texture_coordinates(triangle, &mesh.vertices, |vertex| {
                            binding.transform.transform(vertex.texture_uv_cm)
                        })
                {
                    scene.texture_bindings.push(RasterTextureBinding {
                        triangle_key: key,
                        texture_index: surface_texture_offset + binding.texture_index,
                        texture_coordinates,
                    });
                }
                key += 1;
            }
            scene.close_triangle_group(group, group_first_triangle);
        }

        for instance in &furniture.instances {
            if !visible_source_ids.contains(&instance.source_id) {
                continue;
            }
            let Some(asset) = furniture.assets.get(instance.asset_index) else {
                continue;
            };
            append_furniture_instance(
                &mut scene,
                instance,
                asset,
                instance.model_to_world,
                &mut key,
            );
        }
        if let Some(environment) = environment {
            append_environment(
                &mut scene,
                environment,
                environment_texture_offset,
                &mut key,
            );
        }
        crate::label3d::append_labels(&mut scene, graph, &mut key);
        if let Some(surfaces) = surfaces {
            apply_finishes(&mut scene, surfaces, surface_texture_offset);
        }
        scene
    }

    /// Adds the translucent furniture footprints used by Java video quality 1.
    pub fn add_floor_furniture_shadows(
        &mut self,
        home: &Home,
        furniture: &SceneFurnitureModels,
    ) -> usize {
        let instances = furniture
            .instances
            .iter()
            .map(|instance| (&instance.source_id, instance))
            .collect::<BTreeMap<_, _>>();
        let mut areas_by_elevation = Vec::<(f32, MultiPolygon<f64>)>::new();
        for piece in furniture_leaves(&home.furniture) {
            if !piece.visible
                || piece.elevation != 0.0
                || piece.door_or_window
                || matches!(
                    piece.kind,
                    FurnitureKind::DoorOrWindow(_) | FurnitureKind::Light(_)
                )
            {
                continue;
            }
            let Some(elevation) = shadow_level_elevation(home, piece) else {
                continue;
            };
            let area = instances
                .get(&piece.id)
                .and_then(|instance| projected_furniture_area(instance, furniture))
                .or_else(|| piece_shadow_rectangle(piece));
            let Some(area) = area.filter(|area| !area.0.is_empty()) else {
                continue;
            };
            if let Some((_, level_area)) = areas_by_elevation
                .iter_mut()
                .find(|(candidate, _)| candidate.total_cmp(&elevation).is_eq())
            {
                *level_area = level_area.union(&area);
            } else {
                areas_by_elevation.push((elevation, area));
            }
        }
        areas_by_elevation.sort_by(|left, right| left.0.total_cmp(&right.0));

        let mut key = self
            .triangles
            .iter()
            .map(|triangle| triangle.key)
            .chain(self.line_segments.iter().map(|line| line.key))
            .chain(
                self.background_triangles
                    .iter()
                    .map(|triangle| triangle.key),
            )
            .max()
            .map_or(0, |key| key.saturating_add(1));
        let initial_count = self.triangles.len();
        for (elevation, area) in areas_by_elevation {
            append_shadow_area(self, &area, elevation + 0.49, &mut key);
        }
        self.close_triangle_group(0, initial_count);
        self.triangles.len() - initial_count
    }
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

fn shadow_level_elevation(home: &Home, piece: &HomePieceOfFurniture) -> Option<f32> {
    let Some(level_id) = &piece.level_id else {
        return Some(0.0);
    };
    home.levels
        .iter()
        .find(|level| &level.id == level_id)
        .filter(|level| level.visible && level.viewable)
        .map(|level| level.elevation)
}

fn projected_furniture_area(
    instance: &SceneFurnitureModelInstance,
    furniture: &SceneFurnitureModels,
) -> Option<MultiPolygon<f64>> {
    let asset = furniture.assets.get(instance.asset_index)?;
    let visible_parts = asset.parts.iter().filter(|part| {
        part.primitive == ModelPrimitive::Triangles
            && asset
                .materials
                .get(part.material_slot)
                .is_none_or(|material| material.opacity > 0.0)
    });
    let vertex_count = visible_parts
        .clone()
        .map(|part| part.vertices.len())
        .sum::<usize>();
    if vertex_count >= 10_000 {
        let points = visible_parts
            .flat_map(|part| &part.vertices)
            .filter_map(|vertex| {
                let point = instance.model_to_world.transform_point3(vertex.position);
                point
                    .is_finite()
                    .then_some(Point::new(f64::from(point.x), f64::from(point.z)))
            })
            .collect::<Vec<_>>();
        return (points.len() >= 3)
            .then(|| MultiPoint(points).convex_hull())
            .filter(|polygon| polygon.exterior().0.len() >= 4)
            .map(|polygon| MultiPolygon(vec![polygon]));
    }

    let mut area = MultiPolygon(Vec::new());
    for part in visible_parts {
        for indices in part.indices.chunks_exact(3) {
            let Some(points) = indices
                .iter()
                .map(|index| {
                    usize::try_from(*index)
                        .ok()
                        .and_then(|index| part.vertices.get(index))
                        .map(|vertex| instance.model_to_world.transform_point3(vertex.position))
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if points.iter().any(|point| !point.is_finite()) {
                continue;
            }
            let projected = points
                .iter()
                .map(|point| Coord {
                    x: f64::from(point.x),
                    y: f64::from(point.z),
                })
                .collect::<Vec<_>>();
            let cross = (projected[1].x - projected[0].x) * (projected[2].y - projected[1].y)
                - (projected[1].y - projected[0].y) * (projected[2].x - projected[1].x);
            if cross <= 0.0 {
                continue;
            }
            let polygon = Polygon::new(
                LineString(vec![projected[0], projected[1], projected[2], projected[0]]),
                Vec::new(),
            );
            area = area.union(&MultiPolygon(vec![polygon]));
        }
    }
    Some(area)
}

fn piece_shadow_rectangle(piece: &HomePieceOfFurniture) -> Option<MultiPolygon<f64>> {
    let points = piece.points();
    points.iter().all(|point| point.is_finite()).then(|| {
        let mut ring = points
            .iter()
            .map(|point| Coord {
                x: f64::from(point.x),
                y: f64::from(point.y),
            })
            .collect::<Vec<_>>();
        ring.push(ring[0]);
        MultiPolygon(vec![Polygon::new(LineString(ring), Vec::new())])
    })
}

fn append_shadow_area(
    scene: &mut RasterScene,
    area: &MultiPolygon<f64>,
    elevation: f32,
    key: &mut u64,
) {
    for polygon in &area.0 {
        let mut coordinates = Vec::new();
        let mut holes = Vec::new();
        append_ring_coordinates(polygon.exterior(), &mut coordinates);
        for interior in polygon.interiors() {
            holes.push(coordinates.len() / 2);
            append_ring_coordinates(interior, &mut coordinates);
        }
        let Ok(indices) = earcutr::earcut(&coordinates, &holes, 2) else {
            continue;
        };
        for triangle in indices.chunks_exact(3) {
            let vertices = [triangle[0], triangle[1], triangle[2]].map(|index| RasterVertex {
                position_world_cm: Vec3::new(
                    coordinates[index * 2] as f32,
                    elevation,
                    coordinates[index * 2 + 1] as f32,
                ),
                normal_world: Vec3::Y,
            });
            scene.triangles.push(RasterTriangle {
                key: *key,
                vertices,
                color: Vec4::new(0.0, 0.0, 0.0, 0.3),
                cull_face: RasterCullFace::None,
            });
            *key = key.saturating_add(1);
        }
    }
}

fn append_ring_coordinates(ring: &LineString<f64>, coordinates: &mut Vec<f64>) {
    let end = ring.0.len().saturating_sub(1);
    for coordinate in &ring.0[..end] {
        coordinates.extend([coordinate.x, coordinate.y]);
    }
}

fn append_environment(
    scene: &mut RasterScene,
    environment: &SceneEnvironment3d,
    texture_offset: usize,
    key: &mut u64,
) {
    for mesh in environment
        .meshes
        .iter()
        .chain(environment.surroundings.iter())
    {
        let texture_offset = texture_offset
            + if mesh.kind == sh3d_scene::SceneEnvironmentMeshKind::Surroundings {
                environment.textures.len()
            } else {
                0
            };
        let first_triangle = scene.triangles.len();
        let surroundings_slot = (mesh.kind == sh3d_scene::SceneEnvironmentMeshKind::Surroundings
            || mesh.key.starts_with("site:"))
        .then(|| raster_group_id(&ObjectId::from(mesh.key.as_str())));
        if let Some(group) = surroundings_slot {
            scene.surroundings_groups.insert(group, mesh.key.clone());
        }
        for indices in mesh.indices.chunks_exact(3) {
            let Some(vertices) = indexed_environment_vertices(indices, &mesh.vertices) else {
                continue;
            };
            let texture_index = mesh.texture_index.map(|index| texture_offset + index);
            if mesh.camera_centered {
                scene.background_triangles.push(RasterBackgroundTriangle {
                    key: *key,
                    vertices: vertices.map(|(vertex, uv, color)| RasterBackgroundVertex {
                        direction_world: vertex.position_world_cm,
                        texture_coordinate: uv,
                        color: color.extend(1.0),
                    }),
                    color: mesh.color_rgb.extend(1.0),
                    texture_index,
                });
            } else {
                // The Unreal exporter batches by appearance identity, not RGB.
                // Shipped scenery must not inherit the first ground material.
                if let Some(appearance_slot) = surroundings_slot {
                    scene
                        .appearance_slot_bindings
                        .push(RasterAppearanceSlotBinding {
                            triangle_key: *key,
                            appearance_slot,
                        });
                }
                scene.triangles.push(RasterTriangle {
                    key: *key,
                    vertices: vertices.map(|(vertex, _, _)| vertex),
                    color: mesh.color_rgb.extend(1.0),
                    cull_face: if mesh.material.as_ref().is_some_and(|m| m.two_sided) {
                        RasterCullFace::None
                    } else {
                        RasterCullFace::Back
                    },
                });
                if let Some(material) = &mesh.material {
                    scene.material_bindings.push(RasterMaterialBinding {
                        triangle_key: *key,
                        roughness: material.roughness,
                        metallic: material.metallic,
                        specular_rgb: Vec3::splat(0.5),
                        normal_texture_index: material
                            .normal_texture_index
                            .map(|i| texture_offset + i),
                        ..java_surface_material(mesh.color_rgb, 0.0, texture_index.is_some())
                    });
                }
                if let Some(texture_index) = texture_index {
                    scene.texture_bindings.push(RasterTextureBinding {
                        triangle_key: *key,
                        texture_index,
                        texture_coordinates: vertices.map(|(_, uv, _)| uv),
                    });
                }
            }
            *key += 1;
        }
        scene.close_triangle_group(surroundings_slot.unwrap_or(0), first_triangle);
    }
}

fn indexed_environment_vertices(
    triangle: &[u32],
    vertices: &[sh3d_scene::SceneEnvironmentVertex],
) -> Option<[(RasterVertex, Vec2, Vec3); 3]> {
    let mut output = [(
        RasterVertex {
            position_world_cm: Vec3::ZERO,
            normal_world: Vec3::Y,
        },
        Vec2::ZERO,
        Vec3::ONE,
    ); 3];
    for (destination, index) in output.iter_mut().zip(triangle) {
        let source = usize::try_from(*index)
            .ok()
            .and_then(|index| vertices.get(index))?;
        destination.0 = RasterVertex {
            position_world_cm: source.position_or_direction,
            normal_world: source.normal,
        };
        destination.1 = source.texture_coordinate;
        destination.2 = source.color_rgb.unwrap_or(Vec3::ONE);
    }
    Some(output)
}

#[derive(Clone, Copy)]
struct FurnitureAppearance {
    color_encoding: RasterColorEncoding,
    optical_surface: Option<sh3d_scene::OpticalSurface>,
    color: Vec3,
    ambient: Vec3,
    specular: Vec3,
    shininess: f32,
    roughness: f32,
    metallic: f32,
    normal_texture_index: Option<usize>,
    roughness_texture_index: Option<usize>,
    metallic_texture_index: Option<usize>,
    occlusion_texture_index: Option<usize>,
    emissive_texture_index: Option<usize>,
    emissive_color_linear: Option<Vec3>,
    opacity_texture_index: Option<usize>,
    opacity: f32,
    thin_translucent: bool,
    texture: Option<FurnitureTextureAppearance>,
}

#[derive(Clone, Copy)]
struct FurnitureTextureAppearance {
    texture_index: usize,
    transform: Option<SceneTextureTransform>,
    generated: bool,
    left_to_right_oriented: bool,
}

fn furniture_appearance(
    instance: &SceneFurnitureModelInstance,
    asset: &SceneModelAsset,
    part: &SceneModelMeshPart,
) -> FurnitureAppearance {
    let material = asset.materials.get(part.material_slot);
    let mut fallback = FurnitureAppearance {
        color_encoding: RasterColorEncoding::Linear,
        optical_surface: material.and_then(|material| material.optical_surface),
        color: material
            .map(|material| Vec3::from_array(material.diffuse))
            .unwrap_or(Vec3::splat(0.7)),
        ambient: material
            .map(|material| Vec3::from_array(material.ambient))
            .unwrap_or(Vec3::splat(0.2)),
        specular: material
            .map(|material| Vec3::from_array(material.specular))
            .unwrap_or(Vec3::ZERO),
        shininess: material.map_or(1.0, |material| material.shininess.clamp(0.0, 128.0)),
        roughness: material.map_or(1.0, |material| material.roughness.clamp(0.0, 1.0)),
        metallic: material.map_or(0.0, |material| material.metallic.clamp(0.0, 1.0)),
        normal_texture_index: material.and_then(|material| material.normal_texture_index),
        roughness_texture_index: material.and_then(|material| material.roughness_texture_index),
        metallic_texture_index: material.and_then(|material| material.metallic_texture_index),
        occlusion_texture_index: material.and_then(|material| material.occlusion_texture_index),
        emissive_texture_index: material.and_then(|material| material.emissive_texture_index),
        emissive_color_linear: material
            .and_then(|material| material.emissive_color_linear)
            .map(Vec3::from_array),
        opacity_texture_index: material.and_then(|material| material.opacity_texture_index),
        opacity: material.map_or(1.0, |material| material.opacity),
        thin_translucent: material.is_some_and(|material| material.thin_translucent),
        texture: material
            .and_then(|material| material.diffuse_texture_index)
            .map(|texture_index| FurnitureTextureAppearance {
                texture_index,
                transform: None,
                generated: part.generated_texture_coordinates,
                left_to_right_oriented: true,
            }),
    };
    let window_pane = part.shape_name.starts_with("sweethome3d_window_pane");
    if window_pane && fallback.optical_surface.is_none() {
        // ModelManager.updateShapeNamesAndWindowPanesTransparency installs
        // Java's shared 50% transparency attributes on named panes whenever
        // the imported appearance didn't already provide transparency. Our
        // normalized model material has no "attributes were absent" bit, but
        // an opacity of one is exactly the importer-default case that needs
        // that Java fallback. Preserve authored translucent panes as-is.
        if fallback.opacity >= 0.999 {
            fallback.opacity = 0.5;
        }
        // The named pane convention is explicit glass intent, including the
        // legacy importer-default opaque material that receives Java's50% alpha.
        fallback.thin_translucent = fallback.opacity > 0.0 && fallback.opacity < 0.999;
    }
    if let Some(color) = instance.color_override {
        if window_pane {
            return furniture_default_shininess(fallback, instance);
        }
        let rgb = packed_rgb(color);
        let shininess = instance.shininess_override.unwrap_or(0.0).clamp(0.0, 1.0);
        return FurnitureAppearance {
            color: rgb,
            color_encoding: RasterColorEncoding::Srgb,
            ambient: rgb,
            specular: Vec3::splat(shininess),
            shininess: (shininess * 128.0).max(1.0),
            texture: None,
            ..fallback
        };
    }
    if let Some(mapping) = instance.texture_override_mapping {
        if window_pane {
            return furniture_default_shininess(fallback, instance);
        }
        let shininess = instance.shininess_override.unwrap_or(0.0).clamp(0.0, 1.0);
        return FurnitureAppearance {
            color: Vec3::ONE,
            ambient: Vec3::splat(0.2),
            specular: Vec3::splat(shininess),
            shininess: (shininess * 128.0).max(1.0),
            texture: Some(home_texture_appearance(mapping, true, true)),
            ..fallback
        };
    }
    let Some(material_name) = material.map(|material| material.name.as_str()) else {
        return furniture_default_shininess(fallback, instance);
    };
    let Some(material_override) = instance.material_overrides.iter().find(|candidate| {
        candidate.key.as_deref().map_or_else(
            || candidate.name == material_name,
            |key| key == material_name,
        )
    }) else {
        return if instance.material_overrides.is_empty() {
            furniture_default_shininess(fallback, instance)
        } else {
            fallback
        };
    };
    if let Some(color) = material_override
        .color
        .filter(|color| color & 0xff00_0000 != 0)
    {
        let rgb = packed_rgb(color);
        let shininess = material_override
            .shininess
            .unwrap_or(fallback.shininess / 128.0)
            .clamp(0.0, 1.0);
        FurnitureAppearance {
            color: rgb,
            color_encoding: RasterColorEncoding::Srgb,
            ambient: rgb,
            specular: Vec3::splat(shininess),
            shininess: (shininess * 128.0).max(1.0),
            texture: None,
            ..fallback
        }
    } else if material_override.color.is_none()
        && let Some(mapping) = material_override.texture_mapping
    {
        let shininess = material_override
            .shininess
            .unwrap_or(fallback.shininess / 128.0)
            .clamp(0.0, 1.0);
        FurnitureAppearance {
            color: Vec3::ONE,
            ambient: Vec3::splat(0.2),
            specular: Vec3::splat(shininess),
            shininess: (shininess * 128.0).max(1.0),
            texture: Some(home_texture_appearance(
                mapping,
                !part
                    .vertices
                    .iter()
                    .all(|vertex| vertex.texture_coordinate.is_some()),
                false,
            )),
            ..fallback
        }
    } else if let Some(shininess) = material_override.shininess {
        let shininess = shininess.clamp(0.0, 1.0);
        FurnitureAppearance {
            specular: Vec3::splat(shininess),
            shininess: (shininess * 128.0).max(1.0),
            ..fallback
        }
    } else {
        fallback
    }
}

fn home_texture_appearance(
    mapping: SceneModelTextureMapping,
    generated: bool,
    whole_piece: bool,
) -> FurnitureTextureAppearance {
    FurnitureTextureAppearance {
        texture_index: mapping.texture_index,
        transform: Some(if generated || whole_piece {
            mapping.scaled_transform
        } else {
            mapping.unscaled_transform
        }),
        generated: generated || whole_piece,
        left_to_right_oriented: mapping.left_to_right_oriented,
    }
}

fn furniture_texture_coordinate(
    texture: Option<FurnitureTextureAppearance>,
    position: Vec3,
    explicit: Option<Vec2>,
    asset: &SceneModelAsset,
    instance: &SceneFurnitureModelInstance,
) -> Vec2 {
    let Some(texture) = texture else {
        return Vec2::ZERO;
    };
    let coordinate = if texture.generated {
        generated_furniture_texture_coordinate(
            position,
            asset.bounds,
            instance.piece_size_cm,
            texture.left_to_right_oriented,
        )
    } else {
        explicit.unwrap_or(Vec2::new(position.x, position.y))
    };
    texture
        .transform
        .map_or(coordinate, |transform| transform.transform(coordinate))
}

fn generated_furniture_texture_coordinate(
    position: Vec3,
    bounds: sh3d_scene::SceneModelBounds,
    piece_size: Vec3,
    left_to_right_oriented: bool,
) -> Vec2 {
    let size = bounds.size().max(Vec3::splat(0.001));
    let scale = piece_size / size;
    let s_offset = if left_to_right_oriented {
        -bounds.minimum.x * scale.x
    } else {
        0.0
    };
    let t_offset = if left_to_right_oriented {
        -bounds.minimum.y * scale.y + bounds.maximum.z * scale.z
    } else {
        0.0
    };
    Vec2::new(
        position.x * scale.x + s_offset,
        position.y * scale.y - position.z * scale.z + t_offset,
    )
}

fn furniture_default_shininess(
    fallback: FurnitureAppearance,
    instance: &SceneFurnitureModelInstance,
) -> FurnitureAppearance {
    instance.shininess_override.map_or(fallback, |shininess| {
        let shininess = shininess.clamp(0.0, 1.0);
        FurnitureAppearance {
            specular: Vec3::splat(shininess),
            shininess: shininess * 128.0,
            ..fallback
        }
    })
}

fn java_surface_material(
    diffuse_rgb: Vec3,
    shininess: f32,
    textured: bool,
) -> RasterMaterialBinding {
    let shininess = shininess.clamp(0.0, 1.0);
    RasterMaterialBinding {
        base_color_encoding: RasterColorEncoding::Linear,
        optical_surface: None,
        triangle_key: 0,
        ambient_rgb: if textured {
            Vec3::splat(0.2)
        } else {
            diffuse_rgb
        },
        specular_rgb: Vec3::splat(shininess),
        shininess: (shininess * 128.0).max(1.0),
        roughness: (1.0 - shininess.sqrt()).clamp(0.0, 1.0),
        metallic: 0.0,
        normal_texture_index: None,
        roughness_texture_index: None,
        metallic_texture_index: None,
        occlusion_texture_index: None,
        emissive_texture_index: None,
        emissive_color_linear: None,
        opacity_texture_index: None,
        height_texture_index: None,
        thin_translucent: false,
    }
}

fn collect_visible_source_ids(node: &SceneNode, visible: &mut BTreeSet<sh3d_core::ObjectId>) {
    if node.visibility.effective
        && matches!(
            node.kind,
            SceneNodeKind::Wall(_) | SceneNodeKind::Room(_) | SceneNodeKind::Furniture(_)
        )
        && let Some(source_id) = &node.source_id
    {
        visible.insert(source_id.clone());
    }
    for child in &node.children {
        collect_visible_source_ids(child, visible);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterCamera {
    /// Java world coordinates to a camera space looking down negative Z.
    pub world_to_view: Mat4,
    /// Horizontal Java 3D field of view.
    pub horizontal_field_of_view_radians: f32,
    pub projection_offset: [f32; 2],
    pub near_clip_cm: f32,
    pub far_clip_cm: f32,
}

impl RasterCamera {
    #[must_use]
    pub fn new(world_to_view: Mat4, horizontal_field_of_view_radians: f32) -> Self {
        Self {
            world_to_view,
            horizontal_field_of_view_radians,
            projection_offset: [0.0; 2],
            near_clip_cm: JAVA_NEAR_CLIP_CM,
            far_clip_cm: JAVA_NEAR_CLIP_CM * JAVA_FRONT_BACK_RATIO,
        }
    }

    #[must_use]
    pub fn from_scene_camera(camera: &SceneCamera) -> Self {
        let mut projected = Self::new(
            camera.transform.matrix().inverse(),
            camera.field_of_view_radians,
        );
        projected.projection_offset = camera.projection_offset;
        projected
    }

    #[must_use]
    pub fn from_home_camera(camera: &Camera) -> Self {
        let camera_to_world = Mat4::from_translation(Vec3::new(camera.x, camera.z, camera.y))
            * Mat4::from_rotation_y(-camera.yaw + std::f32::consts::PI)
            * Mat4::from_rotation_x(-camera.pitch);
        let field_of_view = if camera.field_of_view == 0.0 {
            std::f32::consts::PI * 63.0 / 180.0
        } else {
            camera.field_of_view
        };
        let mut projected = Self::new(camera_to_world.inverse(), field_of_view);
        projected.projection_offset = camera.projection_offset();
        projected
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterLighting {
    pub ambient: f32,
    pub diffuse: f32,
    /// World-space direction from the surface toward the light.
    pub direction_to_light_world: Vec3,
}

impl Default for RasterLighting {
    fn default() -> Self {
        Self {
            ambient: 0.35,
            diffuse: 0.65,
            direction_to_light_world: Vec3::new(-0.35, 0.8, 0.45).normalize(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterDirectionalLight {
    pub color_rgb: Vec3,
    /// World-space direction from the surface toward the light. Java's stored
    /// `DirectionalLight` direction is negated while projecting this value.
    pub direction_to_light_world: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterPointLight {
    pub color_rgb: Vec3,
    pub position_world_cm: Vec3,
    /// Java3D constant, linear, and quadratic attenuation coefficients.
    pub attenuation: Vec3,
    pub influencing_scope: SceneLightScope,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterLightingRig {
    pub ambient_rgb: Vec3,
    pub directional: Vec<RasterDirectionalLight>,
    pub points: Vec<RasterPointLight>,
}

impl RasterLightingRig {
    /// Extracts the four r9047 default directional lights and ambient light
    /// already color-scaled by `HomeEnvironment.lightColor` in `SceneGraph`.
    #[must_use]
    pub fn from_scene(graph: &SceneGraph) -> Self {
        let mut ambient_rgb = Vec3::ZERO;
        let mut directional = Vec::new();
        let mut points = Vec::new();
        collect_scene_lights(&graph.root, &mut ambient_rgb, &mut directional, &mut points);
        Self {
            ambient_rgb,
            directional,
            points,
        }
    }
}

fn collect_scene_lights(
    node: &SceneNode,
    ambient_rgb: &mut Vec3,
    directional: &mut Vec<RasterDirectionalLight>,
    points: &mut Vec<RasterPointLight>,
) {
    if node.visibility.effective
        && let SceneNodeKind::Light(light) = &node.kind
    {
        match light.kind {
            SceneLightKind::Ambient => *ambient_rgb += light.color_rgb,
            SceneLightKind::Directional => {
                if let Some(direction) = light.direction {
                    directional.push(RasterDirectionalLight {
                        color_rgb: light.color_rgb,
                        direction_to_light_world: -direction.normalize_or_zero(),
                    });
                }
            }
            SceneLightKind::Point => {
                if let Some(attenuation) = light.attenuation {
                    points.push(RasterPointLight {
                        color_rgb: light.color_rgb,
                        position_world_cm: node.transform.translation_cm,
                        attenuation,
                        influencing_scope: light.influencing_scope,
                    });
                }
            }
        }
    }
    for child in &node.children {
        collect_scene_lights(child, ambient_rgb, directional, points);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RasterJavaPreviewFeatures {
    pub point_lights: bool,
    pub specular_highlights: bool,
    /// Cast one deterministic hard visibility ray per direct-light fragment.
    /// This is an opt-in CPU extension, not an r9047 Java3D preview feature.
    pub visibility_shadows: bool,
}

impl RasterJavaPreviewFeatures {
    pub const ALL: Self = Self {
        point_lights: true,
        specular_highlights: true,
        visibility_shadows: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: usize,
    pub max_triangles: usize,
    pub max_textures: usize,
    pub max_texture_bytes: usize,
    pub max_transparent_fragments: usize,
    pub max_transparent_fragments_per_pixel: usize,
    pub max_point_lights: usize,
    pub max_shadow_bvh_nodes: usize,
    pub max_shadow_rays: usize,
    pub max_shadow_triangle_tests: usize,
}

impl Default for RasterLimits {
    fn default() -> Self {
        Self {
            max_width: 4_096,
            max_height: 4_096,
            max_pixels: 16_777_216,
            max_triangles: 2_000_000,
            max_textures: 65_536,
            max_texture_bytes: 256 * 1024 * 1024,
            max_transparent_fragments: 8_000_000,
            max_transparent_fragments_per_pixel: 256,
            max_point_lights: 256,
            max_shadow_bvh_nodes: 4_000_000,
            max_shadow_rays: 8_000_000,
            max_shadow_triangle_tests: 128_000_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RasterOptions {
    pub width: u32,
    pub height: u32,
    pub clear_color: Vec4,
    pub lighting: RasterLighting,
    /// Optional Java multi-directional rig. `None` preserves legacy scalar
    /// lighting for raw raster inputs.
    pub lighting_rig: Option<RasterLightingRig>,
    /// Opt-in higher-fidelity channels. All fields default to false so the
    /// established ambient/directional and texture/alpha goldens are stable.
    pub java_preview_features: RasterJavaPreviewFeatures,
    /// Fragments at or below this sampled alpha don't update color or depth.
    pub alpha_test_threshold: f32,
    /// Parallel execution is the default; serial mode is retained for
    /// byte-identical regression checks and constrained hosts.
    pub parallelism: RasterParallelism,
    pub limits: RasterLimits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RasterParallelism {
    Serial,
    #[default]
    Parallel,
}

impl Default for RasterOptions {
    fn default() -> Self {
        Self {
            width: 640,
            height: 480,
            clear_color: Vec4::new(0.78, 0.86, 0.94, 1.0),
            lighting: RasterLighting::default(),
            lighting_rig: None,
            java_preview_features: RasterJavaPreviewFeatures::default(),
            alpha_test_threshold: 0.0,
            parallelism: RasterParallelism::default(),
            limits: RasterLimits::default(),
        }
    }
}

impl RasterOptions {
    /// Enables the Java r9047 environment-scaled light rig additively.
    #[must_use]
    pub fn with_java_scene_lighting(mut self, graph: &SceneGraph) -> Self {
        self.lighting_rig = Some(RasterLightingRig::from_scene(graph));
        self
    }

    /// Enables point lights, Java material highlights, and deterministic hard
    /// visibility shadows while retaining `with_java_scene_lighting` as the
    /// byte-compatible r9047 ambient/directional entry point.
    #[must_use]
    pub fn with_java_preview_lighting(mut self, graph: &SceneGraph) -> Self {
        self.lighting_rig = Some(RasterLightingRig::from_scene(graph));
        self.java_preview_features = RasterJavaPreviewFeatures::ALL;
        self
    }

    /// Selects individual higher-fidelity channels for bounded callers and
    /// tests without changing the scene-derived light rig.
    #[must_use]
    pub fn with_java_preview_features(mut self, features: RasterJavaPreviewFeatures) -> Self {
        self.java_preview_features = features;
        self
    }

    /// Scales only the requested output dimensions. This is opt-in so photo,
    /// print, export, and existing raster callers retain their original size.
    pub fn with_resolution_scale(mut self, scale: f32) -> Result<Self, RasterError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(RasterError::InvalidResolutionScale);
        }
        self.width = ((self.width as f32 * scale).round() as u32).max(1);
        self.height = ((self.height as f32 * scale).round() as u32).max(1);
        Ok(self)
    }

    #[must_use]
    pub fn with_parallelism(mut self, parallelism: RasterParallelism) -> Self {
        self.parallelism = parallelism;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RasterDiagnostics {
    pub input_triangles: usize,
    pub near_clipped_triangles: usize,
    pub emitted_triangles: usize,
    pub shaded_fragments: usize,
    pub transparent_fragments: usize,
    pub textured_fragments: usize,
    pub alpha_tested_fragments: usize,
    pub point_lights: usize,
    pub shadow_bvh_nodes: usize,
    pub shadow_rays: usize,
    pub shadow_triangle_tests: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterImage {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha, row-major RGBA8 pixels suitable for an egui texture.
    pub rgba: Vec<u8>,
    pub diagnostics: RasterDiagnostics,
}

impl RasterImage {
    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        self.rgba.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RasterError {
    #[error("raster dimensions must be nonzero")]
    EmptyViewport,
    #[error("raster limit exceeded: {0}")]
    Limit(&'static str),
    #[error("camera parameters aren't finite or valid")]
    InvalidCamera,
    #[error("raster resolution scale must be finite and greater than zero")]
    InvalidResolutionScale,
    #[error("triangle {key} contains a non-finite position, normal, or color")]
    NonFiniteTriangle { key: u64 },
    #[error("texture {index} has invalid dimensions or RGBA storage")]
    InvalidTexture { index: usize },
    #[error("texture binding for triangle {key} is invalid or duplicated")]
    InvalidTextureBinding { key: u64 },
    #[error("triangle key {key} is duplicated")]
    DuplicateTriangleKey { key: u64 },
}

#[derive(Clone, Copy)]
struct ViewVertex {
    position: Vec3,
    normal: Vec3,
    texture_coordinate: Vec2,
    color: Vec4,
}

#[derive(Clone, Copy)]
struct ScreenVertex {
    point: Vec2,
    depth: f32,
    position: Vec3,
    normal: Vec3,
    texture_coordinate: Vec2,
    color: Vec4,
}

#[derive(Clone, Copy)]
struct TransparentFragment {
    depth: f32,
    key: u64,
    color: Vec4,
}

#[derive(Clone, Copy)]
struct PreparedTriangle {
    vertices: [ScreenVertex; 3],
    key: u64,
    base_color: Vec4,
    texture_index: Option<usize>,
    material: Option<RasterMaterialBinding>,
    lighting_enabled: bool,
    area: f32,
    min_x: u32,
    max_x: u32,
    min_y: u32,
    max_y: u32,
}

#[derive(Clone, Copy)]
struct PreparedLine {
    vertices: [ScreenVertex; 2],
    key: u64,
    base_color: Vec4,
    texture_index: Option<usize>,
}

#[derive(Default)]
struct PreparedTriangleChunk {
    triangles: Vec<PreparedTriangle>,
    near_clipped_triangles: usize,
    emitted_triangles: usize,
}

#[derive(Default)]
struct PreparedLineChunk {
    lines: Vec<PreparedLine>,
    emitted_triangles: usize,
}

struct ClippedPolygon {
    vertices: [ViewVertex; 8],
    len: usize,
}

impl ClippedPolygon {
    fn triangle(vertices: [ViewVertex; 3]) -> Self {
        let mut polygon = Self {
            vertices: [vertices[0]; 8],
            len: 3,
        };
        polygon.vertices[..3].copy_from_slice(&vertices);
        polygon
    }

    fn as_slice(&self) -> &[ViewVertex] {
        &self.vertices[..self.len]
    }
}

struct RasterBand {
    start_y: u32,
    end_y: u32,
    opaque_colors: Vec<Vec4>,
    opaque_depth: Vec<f32>,
    opaque_owner: Vec<u64>,
    transparent: SparseTransparentFragments,
    diagnostics: RasterDiagnostics,
}

#[derive(Default)]
struct RasterWorkCounters {
    transparent_fragments: AtomicUsize,
    shadow_rays: AtomicUsize,
    shadow_triangle_tests: AtomicUsize,
}

fn reserve_limited_work(
    counter: &AtomicUsize,
    limit: usize,
    error: &'static str,
) -> Result<(), RasterError> {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            (count < limit).then_some(count + 1)
        })
        .map(|_| ())
        .map_err(|_| RasterError::Limit(error))
}

impl RasterBand {
    fn new(start_y: u32, end_y: u32, width: u32, clear: Vec4) -> Self {
        let pixel_count = (end_y - start_y) as usize * width as usize;
        Self {
            start_y,
            end_y,
            opaque_colors: vec![clear; pixel_count],
            opaque_depth: vec![f32::INFINITY; pixel_count],
            opaque_owner: vec![u64::MAX; pixel_count],
            transparent: SparseTransparentFragments::new(pixel_count),
            diagnostics: RasterDiagnostics::default(),
        }
    }

    fn pixel_index(&self, x: u32, y: u32, width: u32) -> usize {
        (y - self.start_y) as usize * width as usize + x as usize
    }
}

struct TransparentPixelFragments {
    pixel: usize,
    fragments: Vec<TransparentFragment>,
}

struct SparseTransparentFragments {
    bucket_by_pixel: Vec<usize>,
    buckets: Vec<TransparentPixelFragments>,
}

impl SparseTransparentFragments {
    const EMPTY_BUCKET: usize = usize::MAX;

    fn new(pixel_count: usize) -> Self {
        Self {
            bucket_by_pixel: vec![Self::EMPTY_BUCKET; pixel_count],
            buckets: Vec::new(),
        }
    }

    fn len(&self, pixel: usize) -> usize {
        let bucket = self.bucket_by_pixel[pixel];
        if bucket == Self::EMPTY_BUCKET {
            0
        } else {
            self.buckets[bucket].fragments.len()
        }
    }

    fn push(&mut self, pixel: usize, fragment: TransparentFragment) {
        let mut bucket = self.bucket_by_pixel[pixel];
        if bucket == Self::EMPTY_BUCKET {
            bucket = self.buckets.len();
            self.bucket_by_pixel[pixel] = bucket;
            self.buckets.push(TransparentPixelFragments {
                pixel,
                fragments: Vec::new(),
            });
        }
        self.buckets[bucket].fragments.push(fragment);
    }
}

struct ViewLightingRig {
    view_to_world: Mat4,
    ambient_rgb: Vec3,
    directional: Vec<(Vec3, Vec3)>,
    points: Vec<(Vec3, Vec3, Vec3, SceneLightScope)>,
}

const SHADOW_EPSILON_CM: f32 = 0.01;
const SHADOW_BVH_LEAF_TRIANGLES: usize = 8;
const PREPARE_CHUNK_TRIANGLES: usize = 2_048;
const MIN_RASTER_BAND_ROWS: u32 = 16;

#[derive(Clone, Copy)]
struct ShadowRay {
    origin: Vec3,
    direction: Vec3,
}

#[derive(Clone, Copy)]
struct ShadowBounds {
    minimum: Vec3,
    maximum: Vec3,
}

impl ShadowBounds {
    fn triangle(triangle: &ShadowTriangle) -> Self {
        Self {
            minimum: triangle
                .positions
                .iter()
                .copied()
                .reduce(Vec3::min)
                .unwrap_or(Vec3::ZERO),
            maximum: triangle
                .positions
                .iter()
                .copied()
                .reduce(Vec3::max)
                .unwrap_or(Vec3::ZERO),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            minimum: self.minimum.min(other.minimum),
            maximum: self.maximum.max(other.maximum),
        }
    }

    fn centroid(self) -> Vec3 {
        (self.minimum + self.maximum) * 0.5
    }

    fn intersects(self, ray: ShadowRay, mut minimum: f32, mut maximum: f32) -> bool {
        for axis in 0..3 {
            if ray.direction[axis].abs() <= f32::EPSILON {
                if ray.origin[axis] < self.minimum[axis] || ray.origin[axis] > self.maximum[axis] {
                    return false;
                }
                continue;
            }
            let inverse = 1.0 / ray.direction[axis];
            let mut near = (self.minimum[axis] - ray.origin[axis]) * inverse;
            let mut far = (self.maximum[axis] - ray.origin[axis]) * inverse;
            if inverse < 0.0 {
                std::mem::swap(&mut near, &mut far);
            }
            minimum = minimum.max(near);
            maximum = maximum.min(far);
            if maximum < minimum {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy)]
struct ShadowTriangle {
    key: u64,
    positions: [Vec3; 3],
    cull_face: RasterCullFace,
}

enum ShadowBvhNode {
    Leaf {
        bounds: ShadowBounds,
        triangles: Vec<usize>,
    },
    Branch {
        bounds: ShadowBounds,
        left: Box<ShadowBvhNode>,
        right: Box<ShadowBvhNode>,
    },
}

struct ShadowBvh {
    triangles: Vec<ShadowTriangle>,
    root: Option<ShadowBvhNode>,
    node_count: usize,
}

impl ShadowBvh {
    fn build(scene: &RasterScene, world_to_view: Mat4) -> Self {
        let triangles = scene
            .triangles
            .iter()
            .filter(|triangle| triangle.color.w >= 1.0)
            .map(|triangle| ShadowTriangle {
                key: triangle.key,
                positions: triangle
                    .vertices
                    .map(|vertex| world_to_view.transform_point3(vertex.position_world_cm)),
                cull_face: triangle.cull_face,
            })
            .collect::<Vec<_>>();
        let indices = (0..triangles.len()).collect::<Vec<_>>();
        let root = (!indices.is_empty()).then(|| ShadowBvhNode::build(&triangles, indices));
        let node_count = root.as_ref().map_or(0, ShadowBvhNode::node_count);
        Self {
            triangles,
            root,
            node_count,
        }
    }

    fn occluded(
        &self,
        ray: ShadowRay,
        maximum: f32,
        source_key: u64,
        options: &RasterOptions,
        diagnostics: &mut RasterDiagnostics,
        work: &RasterWorkCounters,
    ) -> Result<bool, RasterError> {
        reserve_limited_work(
            &work.shadow_rays,
            options.limits.max_shadow_rays,
            "shadow ray count",
        )?;
        diagnostics.shadow_rays += 1;
        self.root.as_ref().map_or(Ok(false), |root| {
            root.occluded(
                &self.triangles,
                ray,
                SHADOW_EPSILON_CM,
                maximum,
                source_key,
                options,
                diagnostics,
                work,
            )
        })
    }
}

impl ShadowBvhNode {
    fn build(triangles: &[ShadowTriangle], mut indices: Vec<usize>) -> Self {
        let mut bounds = ShadowBounds::triangle(&triangles[indices[0]]);
        for index in &indices[1..] {
            bounds = bounds.union(ShadowBounds::triangle(&triangles[*index]));
        }
        if indices.len() <= SHADOW_BVH_LEAF_TRIANGLES {
            return Self::Leaf {
                bounds,
                triangles: indices,
            };
        }
        let size = bounds.maximum - bounds.minimum;
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        indices.sort_by(|left, right| {
            ShadowBounds::triangle(&triangles[*left]).centroid()[axis]
                .total_cmp(&ShadowBounds::triangle(&triangles[*right]).centroid()[axis])
                .then_with(|| triangles[*left].key.cmp(&triangles[*right].key))
        });
        let right = indices.split_off(indices.len() / 2);
        Self::Branch {
            bounds,
            left: Box::new(Self::build(triangles, indices)),
            right: Box::new(Self::build(triangles, right)),
        }
    }

    fn node_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Branch { left, right, .. } => 1 + left.node_count() + right.node_count(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn occluded(
        &self,
        triangles: &[ShadowTriangle],
        ray: ShadowRay,
        minimum: f32,
        maximum: f32,
        source_key: u64,
        options: &RasterOptions,
        diagnostics: &mut RasterDiagnostics,
        work: &RasterWorkCounters,
    ) -> Result<bool, RasterError> {
        let bounds = match self {
            Self::Leaf { bounds, .. } | Self::Branch { bounds, .. } => *bounds,
        };
        if !bounds.intersects(ray, minimum, maximum) {
            return Ok(false);
        }
        match self {
            Self::Leaf {
                triangles: indices, ..
            } => {
                for index in indices {
                    let triangle = &triangles[*index];
                    if triangle.key == source_key {
                        continue;
                    }
                    reserve_limited_work(
                        &work.shadow_triangle_tests,
                        options.limits.max_shadow_triangle_tests,
                        "shadow triangle test count",
                    )?;
                    diagnostics.shadow_triangle_tests += 1;
                    if shadow_intersects_triangle(triangle, ray, minimum, maximum) {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Self::Branch { left, right, .. } => {
                if left.occluded(
                    triangles,
                    ray,
                    minimum,
                    maximum,
                    source_key,
                    options,
                    diagnostics,
                    work,
                )? {
                    return Ok(true);
                }
                right.occluded(
                    triangles,
                    ray,
                    minimum,
                    maximum,
                    source_key,
                    options,
                    diagnostics,
                    work,
                )
            }
        }
    }
}

fn shadow_intersects_triangle(
    triangle: &ShadowTriangle,
    ray: ShadowRay,
    minimum: f32,
    maximum: f32,
) -> bool {
    let edge1 = triangle.positions[1] - triangle.positions[0];
    let edge2 = triangle.positions[2] - triangle.positions[0];
    let front_facing = edge1.cross(edge2).dot(ray.direction) < 0.0;
    if matches!(triangle.cull_face, RasterCullFace::Back) && !front_facing
        || matches!(triangle.cull_face, RasterCullFace::Front) && front_facing
    {
        return false;
    }
    let cross = ray.direction.cross(edge2);
    let determinant = edge1.dot(cross);
    if determinant.abs() <= 1.0e-8 {
        return false;
    }
    let inverse = 1.0 / determinant;
    let offset = ray.origin - triangle.positions[0];
    let u = offset.dot(cross) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let cross_offset = offset.cross(edge1);
    let v = ray.direction.dot(cross_offset) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    let distance = edge2.dot(cross_offset) * inverse;
    distance >= minimum && distance <= maximum
}

/// Rasterizes with opaque z buffering and bounded per-pixel transparent
/// fragment sorting. No allocation or work queue depends on painter order.
pub fn rasterize(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
) -> Result<RasterImage, RasterError> {
    rasterize_with_shadow_scene(scene, scene, camera, options)
}

/// View-only geometry changes retain the original light-blocking scene.
pub fn rasterize_with_shadow_scene(
    scene: &RasterScene,
    shadow_scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
) -> Result<RasterImage, RasterError> {
    validate(scene, camera, options)?;
    let pixel_count = usize::try_from(options.width)
        .ok()
        .and_then(|width| {
            usize::try_from(options.height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .ok_or(RasterError::Limit("pixel count"))?;
    let clear = clamp_color(scene.clear_color_override.unwrap_or(options.clear_color));
    let texture_bindings = scene
        .texture_bindings
        .iter()
        .map(|binding| (binding.triangle_key, binding))
        .collect::<HashMap<_, _>>();
    let material_bindings = scene
        .material_bindings
        .iter()
        .map(|binding| (binding.triangle_key, binding))
        .collect::<HashMap<_, _>>();
    let normal_to_view = normal_matrix(camera.world_to_view);
    let light_to_view = camera
        .world_to_view
        .transform_vector3(options.lighting.direction_to_light_world)
        .normalize_or_zero();
    let view_lighting_rig = options.lighting_rig.as_ref().map(|rig| ViewLightingRig {
        view_to_world: camera.world_to_view.inverse(),
        ambient_rgb: rig.ambient_rgb,
        directional: rig
            .directional
            .iter()
            .map(|light| {
                (
                    light.color_rgb,
                    camera
                        .world_to_view
                        .transform_vector3(light.direction_to_light_world)
                        .normalize_or_zero(),
                )
            })
            .collect(),
        points: rig
            .points
            .iter()
            .map(|light| {
                (
                    light.color_rgb,
                    camera
                        .world_to_view
                        .transform_point3(light.position_world_cm),
                    light.attenuation,
                    light.influencing_scope,
                )
            })
            .collect(),
    });
    let shadow_bvh = options
        .java_preview_features
        .visibility_shadows
        .then(|| ShadowBvh::build(shadow_scene, camera.world_to_view));
    if shadow_bvh
        .as_ref()
        .is_some_and(|bvh| bvh.node_count > options.limits.max_shadow_bvh_nodes)
    {
        return Err(RasterError::Limit("shadow BVH node count"));
    }
    let mut diagnostics = RasterDiagnostics {
        input_triangles: scene.triangles.len()
            + scene.background_triangles.len()
            + scene.line_segments.len(),
        point_lights: view_lighting_rig.as_ref().map_or(0, |rig| rig.points.len()),
        shadow_bvh_nodes: shadow_bvh.as_ref().map_or(0, |bvh| bvh.node_count),
        ..RasterDiagnostics::default()
    };
    let background_chunks = prepare_background_chunks(scene, camera, options);
    let triangle_chunks = prepare_triangle_chunks(
        scene,
        camera,
        options,
        &texture_bindings,
        &material_bindings,
        normal_to_view,
    );
    let line_chunks = prepare_line_chunks(scene, camera, options);
    for chunk in background_chunks.iter().chain(&triangle_chunks) {
        diagnostics.near_clipped_triangles += chunk.near_clipped_triangles;
        diagnostics.emitted_triangles += chunk.emitted_triangles;
    }
    diagnostics.emitted_triangles += line_chunks
        .iter()
        .map(|chunk| chunk.emitted_triangles)
        .sum::<usize>();

    let mut bands = raster_bands(options, clear);
    let work = RasterWorkCounters::default();
    let render_band = |band: &mut RasterBand| {
        rasterize_band(
            band,
            &background_chunks,
            &triangle_chunks,
            &line_chunks,
            scene,
            light_to_view,
            view_lighting_rig.as_ref(),
            shadow_bvh.as_ref(),
            options,
            &work,
        )
    };
    match options.parallelism {
        RasterParallelism::Parallel if bands.len() > 1 => {
            bands.par_iter_mut().try_for_each(render_band)?
        }
        RasterParallelism::Serial | RasterParallelism::Parallel => {
            bands.iter_mut().try_for_each(render_band)?
        }
    }

    for band in &bands {
        add_diagnostics(&mut diagnostics, &band.diagnostics);
    }
    debug_assert_eq!(
        diagnostics.transparent_fragments,
        work.transparent_fragments.load(Ordering::Relaxed)
    );
    debug_assert_eq!(
        diagnostics.shadow_rays,
        work.shadow_rays.load(Ordering::Relaxed)
    );
    debug_assert_eq!(
        diagnostics.shadow_triangle_tests,
        work.shadow_triangle_tests.load(Ordering::Relaxed)
    );

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for band in bands {
        for color in band.opaque_colors {
            rgba.extend(color.to_array().map(component_to_byte));
        }
    }
    Ok(RasterImage {
        width: options.width,
        height: options.height,
        rgba,
        diagnostics,
    })
}

fn prepare_background_chunks(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
) -> Vec<PreparedTriangleChunk> {
    let prepare = |triangles: &[RasterBackgroundTriangle]| {
        let mut prepared = PreparedTriangleChunk {
            triangles: Vec::with_capacity(triangles.len()),
            ..PreparedTriangleChunk::default()
        };
        let radius = camera.far_clip_cm * 0.999;
        for triangle in triangles {
            let vertices = triangle.vertices.map(|vertex| ViewVertex {
                position: camera
                    .world_to_view
                    .transform_vector3(vertex.direction_world)
                    .normalize_or_zero()
                    * radius,
                normal: Vec3::ZERO,
                texture_coordinate: vertex.texture_coordinate,
                color: vertex.color,
            });
            let mut polygon = ClippedPolygon::triangle(vertices);
            polygon = clip_depth_polygon(&polygon, camera.near_clip_cm, true);
            if polygon.len < 3 {
                continue;
            }
            polygon = clip_depth_polygon(&polygon, camera.far_clip_cm, false);
            if polygon.len < 3 {
                continue;
            }
            for index in 1..polygon.len - 1 {
                let clipped = [
                    polygon.vertices[0],
                    polygon.vertices[index],
                    polygon.vertices[index + 1],
                ];
                let Some(screen) = project_triangle(clipped, options.width, options.height, camera)
                else {
                    continue;
                };
                prepared.emitted_triangles += 1;
                if let Some(triangle) = prepare_raster_triangle(
                    screen,
                    triangle.key,
                    clamp_color(triangle.color),
                    triangle.texture_index,
                    None,
                    false,
                    options,
                ) {
                    prepared.triangles.push(triangle);
                }
            }
        }
        prepared
    };
    prepare_chunks(&scene.background_triangles, options.parallelism, prepare)
}

fn prepare_triangle_chunks(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
    texture_bindings: &HashMap<u64, &RasterTextureBinding>,
    material_bindings: &HashMap<u64, &RasterMaterialBinding>,
    normal_to_view: Mat3,
) -> Vec<PreparedTriangleChunk> {
    let prepare = |triangles: &[RasterTriangle]| {
        let mut prepared = PreparedTriangleChunk {
            triangles: Vec::with_capacity(triangles.len()),
            ..PreparedTriangleChunk::default()
        };
        for triangle in triangles {
            let texture_binding = texture_bindings.get(&triangle.key).copied();
            let material_binding = material_bindings.get(&triangle.key).copied().copied();
            let vertices = std::array::from_fn::<_, 3, _>(|index| {
                let vertex = triangle.vertices[index];
                ViewVertex {
                    position: camera
                        .world_to_view
                        .transform_point3(vertex.position_world_cm),
                    normal: (normal_to_view * vertex.normal_world).normalize_or_zero(),
                    texture_coordinate: texture_binding
                        .map_or(Vec2::ZERO, |binding| binding.texture_coordinates[index]),
                    color: Vec4::ONE,
                }
            });
            let mut polygon = ClippedPolygon::triangle(vertices);
            polygon = clip_depth_polygon(&polygon, camera.near_clip_cm, true);
            if polygon.len != 3 {
                prepared.near_clipped_triangles += 1;
            }
            if polygon.len < 3 {
                continue;
            }
            polygon = clip_depth_polygon(&polygon, camera.far_clip_cm, false);
            if polygon.len < 3 {
                continue;
            }
            for index in 1..polygon.len - 1 {
                let clipped = [
                    polygon.vertices[0],
                    polygon.vertices[index],
                    polygon.vertices[index + 1],
                ];
                let Some(screen) = project_triangle(clipped, options.width, options.height, camera)
                else {
                    continue;
                };
                let front_facing = projected_front_facing(clipped, camera);
                if matches!(triangle.cull_face, RasterCullFace::Back) && !front_facing
                    || matches!(triangle.cull_face, RasterCullFace::Front) && front_facing
                {
                    continue;
                }
                prepared.emitted_triangles += 1;
                if let Some(triangle) = prepare_raster_triangle(
                    screen,
                    triangle.key,
                    clamp_color(triangle.color),
                    texture_binding.map(|binding| binding.texture_index),
                    material_binding,
                    true,
                    options,
                ) {
                    prepared.triangles.push(triangle);
                }
            }
        }
        prepared
    };
    prepare_chunks(&scene.triangles, options.parallelism, prepare)
}

fn prepare_line_chunks(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
) -> Vec<PreparedLineChunk> {
    let prepare = |lines: &[RasterLineSegment]| {
        let mut prepared = PreparedLineChunk {
            lines: Vec::with_capacity(lines.len()),
            ..PreparedLineChunk::default()
        };
        for line in lines {
            let mut vertices = line.vertices.map(|vertex| ViewVertex {
                position: camera
                    .world_to_view
                    .transform_point3(vertex.position_world_cm),
                normal: Vec3::ZERO,
                texture_coordinate: vertex.texture_coordinate,
                color: Vec4::ONE,
            });
            let Some(clipped) = clip_line_depth(vertices, camera.near_clip_cm, true) else {
                continue;
            };
            vertices = clipped;
            let Some(clipped) = clip_line_depth(vertices, camera.far_clip_cm, false) else {
                continue;
            };
            let Some(vertices) = project_line(clipped, options.width, options.height, camera)
            else {
                continue;
            };
            prepared.emitted_triangles += 1;
            prepared.lines.push(PreparedLine {
                vertices,
                key: line.key,
                base_color: clamp_color(line.color),
                texture_index: line.texture_index,
            });
        }
        prepared
    };
    match options.parallelism {
        RasterParallelism::Parallel if scene.line_segments.len() > PREPARE_CHUNK_TRIANGLES => scene
            .line_segments
            .par_chunks(PREPARE_CHUNK_TRIANGLES)
            .map(prepare)
            .collect(),
        RasterParallelism::Serial | RasterParallelism::Parallel => scene
            .line_segments
            .chunks(PREPARE_CHUNK_TRIANGLES)
            .map(prepare)
            .collect(),
    }
}

fn prepare_chunks<T: Sync>(
    source: &[T],
    parallelism: RasterParallelism,
    prepare: impl Fn(&[T]) -> PreparedTriangleChunk + Sync + Send,
) -> Vec<PreparedTriangleChunk> {
    match parallelism {
        RasterParallelism::Parallel if source.len() > PREPARE_CHUNK_TRIANGLES => source
            .par_chunks(PREPARE_CHUNK_TRIANGLES)
            .map(prepare)
            .collect(),
        RasterParallelism::Serial | RasterParallelism::Parallel => source
            .chunks(PREPARE_CHUNK_TRIANGLES)
            .map(prepare)
            .collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_raster_triangle(
    mut vertices: [ScreenVertex; 3],
    key: u64,
    base_color: Vec4,
    texture_index: Option<usize>,
    material: Option<RasterMaterialBinding>,
    lighting_enabled: bool,
    options: &RasterOptions,
) -> Option<PreparedTriangle> {
    let mut area = edge(vertices[0].point, vertices[1].point, vertices[2].point);
    if area == 0.0 || !area.is_finite() {
        return None;
    }
    if area < 0.0 {
        vertices.swap(1, 2);
        area = -area;
    }
    let width = options.width as f32;
    let height = options.height as f32;
    let minimum = vertices
        .iter()
        .fold(Vec2::splat(f32::INFINITY), |value, vertex| {
            value.min(vertex.point)
        });
    let maximum = vertices
        .iter()
        .fold(Vec2::splat(f32::NEG_INFINITY), |value, vertex| {
            value.max(vertex.point)
        });
    let min_x = minimum.x.floor().clamp(0.0, width - 1.0) as u32;
    let max_x = maximum.x.ceil().clamp(0.0, width - 1.0) as u32;
    let min_y = minimum.y.floor().clamp(0.0, height - 1.0) as u32;
    let max_y = maximum.y.ceil().clamp(0.0, height - 1.0) as u32;
    if maximum.x < 0.0 || maximum.y < 0.0 || minimum.x >= width || minimum.y >= height {
        return None;
    }
    Some(PreparedTriangle {
        vertices,
        key,
        base_color,
        texture_index,
        material,
        lighting_enabled,
        area,
        min_x,
        max_x,
        min_y,
        max_y,
    })
}

fn raster_bands(options: &RasterOptions, clear: Vec4) -> Vec<RasterBand> {
    let band_rows = match options.parallelism {
        RasterParallelism::Serial => options.height,
        RasterParallelism::Parallel => {
            let target_bands = rayon::current_num_threads().saturating_mul(2).max(1) as u32;
            options
                .height
                .div_ceil(target_bands)
                .max(MIN_RASTER_BAND_ROWS)
                .min(options.height)
        }
    };
    (0..options.height)
        .step_by(band_rows as usize)
        .map(|start_y| {
            RasterBand::new(
                start_y,
                start_y.saturating_add(band_rows).min(options.height),
                options.width,
                clear,
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn rasterize_band(
    band: &mut RasterBand,
    background_chunks: &[PreparedTriangleChunk],
    triangle_chunks: &[PreparedTriangleChunk],
    line_chunks: &[PreparedLineChunk],
    scene: &RasterScene,
    light_to_view: Vec3,
    lighting_rig: Option<&ViewLightingRig>,
    shadow_bvh: Option<&ShadowBvh>,
    options: &RasterOptions,
    work: &RasterWorkCounters,
) -> Result<(), RasterError> {
    for triangle in background_chunks
        .iter()
        .chain(triangle_chunks)
        .flat_map(|chunk| &chunk.triangles)
    {
        raster_triangle(
            triangle,
            scene,
            light_to_view,
            lighting_rig,
            shadow_bvh,
            options,
            band,
            work,
        )?;
    }
    for line in line_chunks.iter().flat_map(|chunk| &chunk.lines) {
        raster_line(line, scene, options, band, work)?;
    }
    for transparent in &mut band.transparent.buckets {
        let pixel = transparent.pixel;
        let fragments = &mut transparent.fragments;
        fragments.retain(|fragment| fragment.depth < band.opaque_depth[pixel]);
        fragments.sort_by(|left, right| {
            right
                .depth
                .total_cmp(&left.depth)
                .then(left.key.cmp(&right.key))
        });
        let mut destination = band.opaque_colors[pixel];
        for fragment in fragments {
            destination = source_over(fragment.color, destination);
        }
        band.opaque_colors[pixel] = destination;
    }
    Ok(())
}

fn add_diagnostics(total: &mut RasterDiagnostics, band: &RasterDiagnostics) {
    total.input_triangles += band.input_triangles;
    total.near_clipped_triangles += band.near_clipped_triangles;
    total.emitted_triangles += band.emitted_triangles;
    total.shaded_fragments += band.shaded_fragments;
    total.transparent_fragments += band.transparent_fragments;
    total.textured_fragments += band.textured_fragments;
    total.alpha_tested_fragments += band.alpha_tested_fragments;
    total.point_lights += band.point_lights;
    total.shadow_bvh_nodes += band.shadow_bvh_nodes;
    total.shadow_rays += band.shadow_rays;
    total.shadow_triangle_tests += band.shadow_triangle_tests;
}

fn clip_line_depth(
    vertices: [ViewVertex; 2],
    distance: f32,
    near: bool,
) -> Option<[ViewVertex; 2]> {
    let plane_z = -distance;
    let inside = |vertex: ViewVertex| {
        if near {
            vertex.position.z <= plane_z
        } else {
            vertex.position.z >= plane_z
        }
    };
    let inside0 = inside(vertices[0]);
    let inside1 = inside(vertices[1]);
    if inside0 && inside1 {
        return Some(vertices);
    }
    if !inside0 && !inside1 {
        return None;
    }
    let denominator = vertices[1].position.z - vertices[0].position.z;
    if denominator.abs() <= f32::EPSILON {
        return None;
    }
    let factor = ((plane_z - vertices[0].position.z) / denominator).clamp(0.0, 1.0);
    let intersection = ViewVertex {
        position: vertices[0].position.lerp(vertices[1].position, factor),
        normal: Vec3::ZERO,
        texture_coordinate: vertices[0]
            .texture_coordinate
            .lerp(vertices[1].texture_coordinate, factor),
        color: vertices[0].color.lerp(vertices[1].color, factor),
    };
    Some(if inside0 {
        [vertices[0], intersection]
    } else {
        [intersection, vertices[1]]
    })
}

fn project_line(
    vertices: [ViewVertex; 2],
    width: u32,
    height: u32,
    camera: &RasterCamera,
) -> Option<[ScreenVertex; 2]> {
    let aspect = width as f32 / height as f32;
    let tangent = (camera.horizontal_field_of_view_radians * 0.5).tan();
    let projected = vertices.map(|vertex| {
        let depth = -vertex.position.z;
        let ndc = Vec2::new(
            vertex.position.x / (depth * tangent),
            vertex.position.y * aspect / (depth * tangent),
        ) - Vec2::from_array(camera.projection_offset);
        ScreenVertex {
            point: Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ),
            depth,
            position: vertex.position,
            normal: Vec3::ZERO,
            texture_coordinate: vertex.texture_coordinate,
            color: vertex.color,
        }
    });
    projected
        .iter()
        .all(|vertex| vertex.point.is_finite() && vertex.depth.is_finite())
        .then_some(projected)
}

fn raster_line(
    line: &PreparedLine,
    scene: &RasterScene,
    options: &RasterOptions,
    band: &mut RasterBand,
    work: &RasterWorkCounters,
) -> Result<(), RasterError> {
    let vertices = line.vertices;
    let texture = line.texture_index.map(|index| &scene.textures[index]);
    let delta = vertices[1].point - vertices[0].point;
    let steps = delta.x.abs().max(delta.y.abs()).ceil().max(1.0) as u32;
    for step in 0..=steps {
        let factor = step as f32 / steps as f32;
        let point = vertices[0].point.lerp(vertices[1].point, factor);
        let x = point.x.floor() as i32;
        let y = point.y.floor() as i32;
        if x < 0 || y < 0 || x >= options.width as i32 || y >= options.height as i32 {
            continue;
        }
        let y = y as u32;
        if y < band.start_y || y >= band.end_y {
            continue;
        }
        let inverse_depth = (1.0 - factor) / vertices[0].depth + factor / vertices[1].depth;
        if inverse_depth <= 0.0 || !inverse_depth.is_finite() {
            continue;
        }
        let depth = 1.0 / inverse_depth;
        let mut color = line.base_color;
        if let Some(texture) = texture {
            let coordinate = (vertices[0].texture_coordinate
                * ((1.0 - factor) / vertices[0].depth)
                + vertices[1].texture_coordinate * (factor / vertices[1].depth))
                / inverse_depth;
            color *= sample_texture(texture, coordinate);
            band.diagnostics.textured_fragments += 1;
            if color.w <= options.alpha_test_threshold {
                band.diagnostics.alpha_tested_fragments += 1;
                continue;
            }
        }
        let pixel = band.pixel_index(x as u32, y, options.width);
        band.diagnostics.shaded_fragments += 1;
        if color.w >= 1.0 {
            if depth < band.opaque_depth[pixel]
                || depth == band.opaque_depth[pixel] && line.key < band.opaque_owner[pixel]
            {
                band.opaque_depth[pixel] = depth;
                band.opaque_owner[pixel] = line.key;
                band.opaque_colors[pixel] = color;
            }
        } else if color.w > 0.0 {
            if band.transparent.len(pixel) >= options.limits.max_transparent_fragments_per_pixel {
                return Err(RasterError::Limit("transparent fragments per pixel"));
            }
            reserve_limited_work(
                &work.transparent_fragments,
                options.limits.max_transparent_fragments,
                "transparent fragment count",
            )?;
            band.transparent.push(
                pixel,
                TransparentFragment {
                    depth,
                    key: line.key,
                    color,
                },
            );
            band.diagnostics.transparent_fragments += 1;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn raster_triangle(
    triangle: &PreparedTriangle,
    scene: &RasterScene,
    light_to_view: Vec3,
    lighting_rig: Option<&ViewLightingRig>,
    shadow_bvh: Option<&ShadowBvh>,
    options: &RasterOptions,
    band: &mut RasterBand,
    work: &RasterWorkCounters,
) -> Result<(), RasterError> {
    if triangle.max_y < band.start_y || triangle.min_y >= band.end_y {
        return Ok(());
    }
    let vertices = triangle.vertices;
    let texture = triangle.texture_index.map(|index| &scene.textures[index]);
    let min_y = triangle.min_y.max(band.start_y);
    let max_y = triangle.max_y.min(band.end_y - 1);
    let enhanced = options.java_preview_features.point_lights
        || options.java_preview_features.specular_highlights
        || options.java_preview_features.visibility_shadows;
    for y in min_y..=max_y {
        for x in triangle.min_x..=triangle.max_x {
            let point = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let weights = [
                edge(vertices[1].point, vertices[2].point, point),
                edge(vertices[2].point, vertices[0].point, point),
                edge(vertices[0].point, vertices[1].point, point),
            ];
            if weights.iter().any(|weight| *weight < 0.0) {
                continue;
            }
            let barycentric = weights.map(|weight| weight / triangle.area);
            let perspective = [
                barycentric[0] / vertices[0].depth,
                barycentric[1] / vertices[1].depth,
                barycentric[2] / vertices[2].depth,
            ];
            let inverse_depth = perspective[0] + perspective[1] + perspective[2];
            if inverse_depth <= 0.0 || !inverse_depth.is_finite() {
                continue;
            }
            let depth = 1.0 / inverse_depth;
            let vertex_color = (vertices[0].color * perspective[0]
                + vertices[1].color * perspective[1]
                + vertices[2].color * perspective[2])
                / inverse_depth;
            let base_color = triangle.base_color * vertex_color;
            let base_rgb = base_color.truncate();
            let normal = if triangle.lighting_enabled {
                ((vertices[0].normal * perspective[0]
                    + vertices[1].normal * perspective[1]
                    + vertices[2].normal * perspective[2])
                    / inverse_depth)
                    .normalize_or_zero()
            } else {
                Vec3::ZERO
            };
            let lit_rgb = if !triangle.lighting_enabled {
                base_rgb
            } else if enhanced && let Some(rig) = lighting_rig {
                let position = (vertices[0].position * perspective[0]
                    + vertices[1].position * perspective[1]
                    + vertices[2].position * perspective[2])
                    / inverse_depth;
                shade_java_preview(
                    base_rgb,
                    triangle.material.as_ref(),
                    normal,
                    position,
                    triangle.key,
                    rig,
                    shadow_bvh,
                    options,
                    &mut band.diagnostics,
                    work,
                )?
            } else {
                let lighting = if let Some(rig) = lighting_rig {
                    rig.directional
                        .iter()
                        .fold(rig.ambient_rgb, |sum, (color, direction)| {
                            sum + *color * normal.dot(*direction).max(0.0)
                        })
                } else {
                    Vec3::splat(
                        options.lighting.ambient
                            + options.lighting.diffuse * normal.dot(light_to_view).max(0.0),
                    )
                }
                .clamp(Vec3::ZERO, Vec3::ONE);
                base_rgb * lighting
            };
            let mut color = lit_rgb.clamp(Vec3::ZERO, Vec3::ONE).extend(base_color.w);
            if let Some(texture) = texture {
                let texture_coordinate = (vertices[0].texture_coordinate * perspective[0]
                    + vertices[1].texture_coordinate * perspective[1]
                    + vertices[2].texture_coordinate * perspective[2])
                    / inverse_depth;
                color *= sample_texture(texture, texture_coordinate);
                band.diagnostics.textured_fragments += 1;
            }
            if texture.is_some() && color.w <= options.alpha_test_threshold {
                band.diagnostics.alpha_tested_fragments += 1;
                continue;
            }
            let pixel = band.pixel_index(x, y, options.width);
            band.diagnostics.shaded_fragments += 1;
            if color.w >= 1.0 {
                if depth < band.opaque_depth[pixel]
                    || depth == band.opaque_depth[pixel] && triangle.key < band.opaque_owner[pixel]
                {
                    band.opaque_depth[pixel] = depth;
                    band.opaque_owner[pixel] = triangle.key;
                    band.opaque_colors[pixel] = color;
                }
            } else if color.w > 0.0 {
                if band.transparent.len(pixel) >= options.limits.max_transparent_fragments_per_pixel
                {
                    return Err(RasterError::Limit("transparent fragments per pixel"));
                }
                reserve_limited_work(
                    &work.transparent_fragments,
                    options.limits.max_transparent_fragments,
                    "transparent fragment count",
                )?;
                band.transparent.push(
                    pixel,
                    TransparentFragment {
                        depth,
                        key: triangle.key,
                        color,
                    },
                );
                band.diagnostics.transparent_fragments += 1;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn shade_java_preview(
    diffuse_rgb: Vec3,
    material: Option<&RasterMaterialBinding>,
    normal: Vec3,
    position_view: Vec3,
    triangle_key: u64,
    rig: &ViewLightingRig,
    shadow_bvh: Option<&ShadowBvh>,
    options: &RasterOptions,
    diagnostics: &mut RasterDiagnostics,
    work: &RasterWorkCounters,
) -> Result<Vec3, RasterError> {
    let ambient = material.map_or(diffuse_rgb, |material| material.ambient_rgb);
    let specular = material.map_or(Vec3::ZERO, |material| material.specular_rgb);
    let shininess = material.map_or(1.0, |material| material.shininess.max(1.0));
    let view_direction = (-position_view).normalize_or_zero();
    let mut sum = ambient * rig.ambient_rgb;
    for (color, direction) in &rig.directional {
        let n_dot_l = normal.dot(*direction).max(0.0);
        if n_dot_l <= 0.0 {
            continue;
        }
        if let Some(bvh) = shadow_bvh
            && bvh.occluded(
                ShadowRay {
                    origin: position_view + normal * SHADOW_EPSILON_CM,
                    direction: *direction,
                },
                f32::INFINITY,
                triangle_key,
                options,
                diagnostics,
                work,
            )?
        {
            continue;
        }
        sum += diffuse_rgb * *color * n_dot_l;
        if options.java_preview_features.specular_highlights {
            let halfway = (*direction + view_direction).normalize_or_zero();
            sum += specular * *color * normal.dot(halfway).max(0.0).powf(shininess);
        }
    }
    if options.java_preview_features.point_lights {
        let position_world = rig.view_to_world.transform_point3(position_view);
        for (color, light_position, attenuation, scope) in &rig.points {
            if !light_scope_contains(*scope, position_world) {
                continue;
            }
            let offset = *light_position - position_view;
            let distance = offset.length();
            if distance <= f32::EPSILON {
                continue;
            }

            fn light_scope_contains(scope: SceneLightScope, position_world: Vec3) -> bool {
                match scope {
                    SceneLightScope::Sphere {
                        center_world_cm,
                        radius_cm,
                    } => position_world.distance_squared(center_world_cm) <= radius_cm * radius_cm,
                    SceneLightScope::Box {
                        minimum_world_cm,
                        maximum_world_cm,
                    } => {
                        position_world.cmpge(minimum_world_cm).all()
                            && position_world.cmple(maximum_world_cm).all()
                    }
                }
            }
            let direction = offset / distance;
            let n_dot_l = normal.dot(direction).max(0.0);
            if n_dot_l <= 0.0 {
                continue;
            }
            if let Some(bvh) = shadow_bvh
                && bvh.occluded(
                    ShadowRay {
                        origin: position_view + normal * SHADOW_EPSILON_CM,
                        direction,
                    },
                    (distance - SHADOW_EPSILON_CM).max(SHADOW_EPSILON_CM),
                    triangle_key,
                    options,
                    diagnostics,
                    work,
                )?
            {
                continue;
            }
            let divisor =
                attenuation.x + attenuation.y * distance + attenuation.z * distance * distance;
            if divisor <= 0.0 || !divisor.is_finite() {
                continue;
            }
            let radiance = *color / divisor;
            sum += diffuse_rgb * radiance * n_dot_l;
            if options.java_preview_features.specular_highlights {
                let halfway = (direction + view_direction).normalize_or_zero();
                sum += specular * radiance * normal.dot(halfway).max(0.0).powf(shininess);
            }
        }
    }
    Ok(sum)
}

fn validate(
    scene: &RasterScene,
    camera: &RasterCamera,
    options: &RasterOptions,
) -> Result<(), RasterError> {
    if options.width == 0 || options.height == 0 {
        return Err(RasterError::EmptyViewport);
    }
    if options.width > options.limits.max_width {
        return Err(RasterError::Limit("viewport width"));
    }
    if options.height > options.limits.max_height {
        return Err(RasterError::Limit("viewport height"));
    }
    let pixels = usize::try_from(options.width)
        .ok()
        .and_then(|width| {
            usize::try_from(options.height)
                .ok()
                .and_then(|height| width.checked_mul(height))
        })
        .ok_or(RasterError::Limit("pixel count"))?;
    if pixels > options.limits.max_pixels {
        return Err(RasterError::Limit("pixel count"));
    }
    if scene
        .triangles
        .len()
        .checked_add(scene.background_triangles.len())
        .and_then(|count| count.checked_add(scene.line_segments.len()))
        .is_none_or(|count| count > options.limits.max_triangles)
    {
        return Err(RasterError::Limit("triangle count"));
    }
    if scene.textures.len() > options.limits.max_textures {
        return Err(RasterError::Limit("texture count"));
    }
    let mut texture_bytes = 0_usize;
    for (index, texture) in scene.textures.iter().enumerate() {
        let expected = usize::try_from(texture.width)
            .ok()
            .and_then(|width| {
                usize::try_from(texture.height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(4));
        if texture.width == 0 || texture.height == 0 || expected != Some(texture.rgba.len()) {
            return Err(RasterError::InvalidTexture { index });
        }
        texture_bytes = texture_bytes
            .checked_add(texture.rgba.len())
            .ok_or(RasterError::Limit("texture bytes"))?;
    }
    if texture_bytes > options.limits.max_texture_bytes {
        return Err(RasterError::Limit("texture bytes"));
    }
    if scene.texture_bindings.len() > scene.triangles.len() {
        return Err(RasterError::Limit("texture binding count"));
    }
    let mut next_grouped_triangle = 0_usize;
    for group in &scene.triangle_groups {
        let end = group
            .first_triangle
            .checked_add(group.triangle_count)
            .ok_or(RasterError::Limit("triangle group range"))?;
        if group.triangle_count == 0
            || group.first_triangle < next_grouped_triangle
            || end > scene.triangles.len()
        {
            return Err(RasterError::Limit("triangle group range"));
        }
        next_grouped_triangle = end;
    }
    let mut triangle_keys = HashSet::with_capacity(scene.triangles.len());
    for triangle in &scene.triangles {
        if !triangle_keys.insert(triangle.key) {
            return Err(RasterError::DuplicateTriangleKey { key: triangle.key });
        }
    }
    let mut binding_keys = HashSet::with_capacity(scene.texture_bindings.len());
    for binding in &scene.texture_bindings {
        if !triangle_keys.contains(&binding.triangle_key)
            || !binding_keys.insert(binding.triangle_key)
            || binding.texture_index >= scene.textures.len()
            || binding
                .texture_coordinates
                .iter()
                .any(|coordinate| !coordinate.is_finite())
        {
            return Err(RasterError::InvalidTextureBinding {
                key: binding.triangle_key,
            });
        }
    }
    if scene.material_bindings.len() > scene.triangles.len() {
        return Err(RasterError::Limit("material binding count"));
    }
    let mut material_keys = HashSet::with_capacity(scene.material_bindings.len());
    for binding in &scene.material_bindings {
        if !triangle_keys.contains(&binding.triangle_key)
            || !material_keys.insert(binding.triangle_key)
            || !binding.ambient_rgb.is_finite()
            || !binding.specular_rgb.is_finite()
            || !binding.shininess.is_finite()
            || binding.shininess < 0.0
            || binding.shininess > 128.0
        {
            return Err(RasterError::NonFiniteTriangle {
                key: binding.triangle_key,
            });
        }
    }
    let mut all_triangle_keys = triangle_keys;
    for line in &scene.line_segments {
        if !all_triangle_keys.insert(line.key)
            || line
                .texture_index
                .is_some_and(|index| index >= scene.textures.len())
            || !line.color.is_finite()
            || line.vertices.iter().any(|vertex| {
                !vertex.position_world_cm.is_finite() || !vertex.texture_coordinate.is_finite()
            })
        {
            return Err(RasterError::NonFiniteTriangle { key: line.key });
        }
    }
    for triangle in &scene.background_triangles {
        if !all_triangle_keys.insert(triangle.key)
            || triangle
                .texture_index
                .is_some_and(|index| index >= scene.textures.len())
            || !triangle.color.is_finite()
            || triangle.vertices.iter().any(|vertex| {
                !vertex.direction_world.is_finite()
                    || vertex.direction_world.length_squared() <= 0.0
                    || !vertex.texture_coordinate.is_finite()
                    || !vertex.color.is_finite()
            })
        {
            return Err(RasterError::NonFiniteTriangle { key: triangle.key });
        }
    }
    if !camera.world_to_view.is_finite()
        || !camera
            .projection_offset
            .iter()
            .all(|value| value.is_finite())
        || !camera.horizontal_field_of_view_radians.is_finite()
        || camera.horizontal_field_of_view_radians <= 0.0
        || camera.horizontal_field_of_view_radians >= std::f32::consts::PI
        || !camera.near_clip_cm.is_finite()
        || camera.near_clip_cm <= 0.0
        || !camera.far_clip_cm.is_finite()
        || camera.far_clip_cm <= camera.near_clip_cm
        || !options.alpha_test_threshold.is_finite()
        || !(0.0..=1.0).contains(&options.alpha_test_threshold)
        || options.lighting_rig.as_ref().is_some_and(|rig| {
            !rig.ambient_rgb.is_finite()
                || rig.directional.len() > 256
                || rig.points.len() > options.limits.max_point_lights
                || rig.directional.iter().any(|light| {
                    !light.color_rgb.is_finite()
                        || !light.direction_to_light_world.is_finite()
                        || light.direction_to_light_world.length_squared() <= 0.0
                })
                || rig.points.iter().any(|light| {
                    !light.color_rgb.is_finite()
                        || !light.position_world_cm.is_finite()
                        || !light.attenuation.is_finite()
                        || light.attenuation.min_element() < 0.0
                        || light.attenuation.length_squared() <= 0.0
                        || !valid_light_scope(light.influencing_scope)
                })
        })
    {
        return Err(RasterError::InvalidCamera);
    }

    fn valid_light_scope(scope: SceneLightScope) -> bool {
        match scope {
            SceneLightScope::Sphere {
                center_world_cm,
                radius_cm,
            } => center_world_cm.is_finite() && radius_cm.is_finite() && radius_cm > 0.0,
            SceneLightScope::Box {
                minimum_world_cm,
                maximum_world_cm,
            } => {
                minimum_world_cm.is_finite()
                    && maximum_world_cm.is_finite()
                    && minimum_world_cm.cmple(maximum_world_cm).all()
            }
        }
    }
    for triangle in &scene.triangles {
        if !triangle.color.is_finite()
            || triangle.vertices.iter().any(|vertex| {
                !vertex.position_world_cm.is_finite() || !vertex.normal_world.is_finite()
            })
        {
            return Err(RasterError::NonFiniteTriangle { key: triangle.key });
        }
    }
    Ok(())
}

fn clip_depth_polygon(vertices: &ClippedPolygon, distance: f32, near: bool) -> ClippedPolygon {
    if vertices.len == 0 {
        return ClippedPolygon {
            vertices: vertices.vertices,
            len: 0,
        };
    }
    let plane_z = -distance;
    let inside = |vertex: ViewVertex| {
        if near {
            vertex.position.z <= plane_z
        } else {
            vertex.position.z >= plane_z
        }
    };
    let mut output = ClippedPolygon {
        vertices: vertices.vertices,
        len: 0,
    };
    let mut push = |vertex| {
        output.vertices[output.len] = vertex;
        output.len += 1;
    };
    let mut previous = vertices.vertices[vertices.len - 1];
    let mut previous_inside = inside(previous);
    for current in vertices.as_slice().iter().copied() {
        let current_inside = inside(current);
        if current_inside != previous_inside {
            let denominator = current.position.z - previous.position.z;
            if denominator != 0.0 {
                let factor = ((plane_z - previous.position.z) / denominator).clamp(0.0, 1.0);
                push(ViewVertex {
                    position: previous.position.lerp(current.position, factor),
                    normal: previous
                        .normal
                        .lerp(current.normal, factor)
                        .normalize_or_zero(),
                    texture_coordinate: previous
                        .texture_coordinate
                        .lerp(current.texture_coordinate, factor),
                    color: previous.color.lerp(current.color, factor),
                });
            }
        }
        if current_inside {
            push(current);
        }
        previous = current;
        previous_inside = current_inside;
    }
    output
}

fn project_triangle(
    vertices: [ViewVertex; 3],
    width: u32,
    height: u32,
    camera: &RasterCamera,
) -> Option<[ScreenVertex; 3]> {
    let aspect = width as f32 / height as f32;
    let horizontal_tangent = (camera.horizontal_field_of_view_radians * 0.5).tan();
    let projected = vertices.map(|vertex| {
        let depth = -vertex.position.z;
        let ndc = Vec2::new(
            vertex.position.x / (depth * horizontal_tangent),
            vertex.position.y * aspect / (depth * horizontal_tangent),
        ) - Vec2::from_array(camera.projection_offset);
        ScreenVertex {
            point: Vec2::new(
                (ndc.x * 0.5 + 0.5) * width as f32,
                (0.5 - ndc.y * 0.5) * height as f32,
            ),
            depth,
            position: vertex.position,
            normal: vertex.normal,
            texture_coordinate: vertex.texture_coordinate,
            color: vertex.color,
        }
    });
    projected
        .iter()
        .all(|vertex| vertex.point.is_finite() && vertex.depth.is_finite())
        .then_some(projected)
}

fn projected_front_facing(vertices: [ViewVertex; 3], camera: &RasterCamera) -> bool {
    let tangent = (camera.horizontal_field_of_view_radians * 0.5).tan();
    let projected = vertices.map(|vertex| {
        let depth = -vertex.position.z;
        Vec2::new(
            vertex.position.x / (depth * tangent),
            vertex.position.y / (depth * tangent),
        )
    });
    edge(projected[0], projected[1], projected[2]) > 0.0
}

fn edge(start: Vec2, end: Vec2, point: Vec2) -> f32 {
    (end - start).perp_dot(point - start)
}

fn sample_texture(texture: &RasterTexture, coordinate: Vec2) -> Vec4 {
    // Java 3D textures wrap by default. The half-texel offset makes OBJ UVs
    // address texel centres and keeps the bilinear filter deterministic.
    let x = coordinate.x.rem_euclid(1.0) * texture.width as f32 - 0.5;
    let y = (1.0 - coordinate.y.rem_euclid(1.0)) * texture.height as f32 - 0.5;
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let x_fraction = x - x.floor();
    let y_fraction = y - y.floor();
    let top = texel(texture, x0, y0).lerp(texel(texture, x0 + 1, y0), x_fraction);
    let bottom = texel(texture, x0, y0 + 1).lerp(texel(texture, x0 + 1, y0 + 1), x_fraction);
    top.lerp(bottom, y_fraction)
}

fn texel(texture: &RasterTexture, x: i64, y: i64) -> Vec4 {
    let x = x.rem_euclid(i64::from(texture.width)) as usize;
    let y = y.rem_euclid(i64::from(texture.height)) as usize;
    let offset = (y * texture.width as usize + x) * 4;
    Vec4::new(
        f32::from(texture.rgba[offset]) / 255.0,
        f32::from(texture.rgba[offset + 1]) / 255.0,
        f32::from(texture.rgba[offset + 2]) / 255.0,
        f32::from(texture.rgba[offset + 3]) / 255.0,
    )
}

fn source_over(source: Vec4, destination: Vec4) -> Vec4 {
    let alpha = source.w + destination.w * (1.0 - source.w);
    if alpha <= 0.0 {
        return Vec4::ZERO;
    }
    let rgb = (source.truncate() * source.w
        + destination.truncate() * destination.w * (1.0 - source.w))
        / alpha;
    rgb.extend(alpha)
}

fn clamp_color(color: Vec4) -> Vec4 {
    color.clamp(Vec4::ZERO, Vec4::ONE)
}

fn component_to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn packed_rgb(color: u32) -> Vec3 {
    Vec3::new(
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
    )
}

fn normal_matrix(transform: Mat4) -> Mat3 {
    let linear = Mat3::from_mat4(transform);
    let determinant = linear.determinant();
    if determinant.is_finite() && determinant.abs() > 1.0e-12 {
        linear.inverse().transpose()
    } else {
        linear
    }
}

fn indexed_vertices<T>(
    triangle: &[u32],
    vertices: &[T],
    position: impl Fn(&T) -> Vec3,
    normal: impl Fn(&T) -> Vec3,
) -> Option<[RasterVertex; 3]> {
    let mut output = [RasterVertex {
        position_world_cm: Vec3::ZERO,
        normal_world: Vec3::Y,
    }; 3];
    for (destination, index) in output.iter_mut().zip(triangle) {
        let vertex = usize::try_from(*index)
            .ok()
            .and_then(|index| vertices.get(index))?;
        destination.position_world_cm = position(vertex);
        destination.normal_world = normal(vertex);
    }
    Some(output)
}

fn indexed_texture_coordinates<T>(
    triangle: &[u32],
    vertices: &[T],
    coordinate: impl Fn(&T) -> Vec2,
) -> Option<[Vec2; 3]> {
    let mut output = [Vec2::ZERO; 3];
    for (destination, index) in output.iter_mut().zip(triangle) {
        let vertex = usize::try_from(*index)
            .ok()
            .and_then(|index| vertices.get(index))?;
        *destination = coordinate(vertex);
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::{RasterColorEncoding, SparseTransparentFragments, TransparentFragment};
    use glam::Vec4;

    #[test]
    fn authored_paint_decodes_srgb_without_decoding_opacity() {
        let paint = Vec4::new(39.0 / 255.0, 104.0 / 255.0, 105.0 / 255.0, 0.24);
        let linear = RasterColorEncoding::Srgb.to_linear(paint);
        for (actual, expected) in linear.to_array()[..3]
            .iter()
            .zip([0.020288563, 0.13843162, 0.14126329])
        {
            assert!((actual - expected).abs() < 1e-7);
        }
        assert_eq!(linear.w.to_bits(), paint.w.to_bits());
        let boundary = RasterColorEncoding::Srgb.to_linear(Vec4::new(0.0, 0.04045, 1.0, 0.7));
        assert_eq!(boundary.x, 0.0);
        assert!((boundary.y - 0.04045 / 12.92).abs() < 1e-8);
        assert_eq!(boundary.z, 1.0);
        assert_eq!(boundary.w, 0.7);
    }

    #[test]
    fn imported_linear_material_and_emissive_values_are_byte_exact() {
        let authored = Vec4::new(0.020288563, 0.5, 4.0, 0.24);
        assert_eq!(RasterColorEncoding::Linear.to_linear(authored), authored);
        assert_eq!(RasterColorEncoding::default(), RasterColorEncoding::Linear);
    }

    #[test]
    fn transparent_fragment_storage_only_materializes_touched_pixels() {
        let mut fragments = SparseTransparentFragments::new(1920 * 1080);
        assert!(fragments.buckets.is_empty());

        let fragment = TransparentFragment {
            depth: 1.0,
            key: 7,
            color: Vec4::splat(0.5),
        };
        fragments.push(42, fragment);
        fragments.push(42, fragment);
        fragments.push(1_000_000, fragment);

        assert_eq!(fragments.buckets.len(), 2);
        assert_eq!(fragments.len(42), 2);
        assert_eq!(fragments.len(1_000_000), 1);
        assert_eq!(fragments.len(100), 0);
    }
}
