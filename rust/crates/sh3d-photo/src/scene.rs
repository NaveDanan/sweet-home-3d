use std::collections::{BTreeMap, BTreeSet};

use glam::{Mat3, Mat4, Vec2, Vec3};
use sh3d_scene::{
    ModelCullFace, ModelPrimitive, SceneEnvironment3d, SceneEnvironmentMeshKind,
    SceneFurnitureModelInstance, SceneFurnitureModels, SceneGraph, SceneLightKind, SceneModelAsset,
    SceneModelMeshPart, SceneModelTexture, SceneNode, SceneNodeKind, SceneSurfaceTextures,
    project_model_opening_meshes,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoCullFace {
    Back,
    Front,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoVertex {
    pub position_world_cm: Vec3,
    pub normal_world: Vec3,
    pub texture_coordinate: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoTriangle {
    pub key: u64,
    pub vertices: [PhotoVertex; 3],
    pub material_index: usize,
    pub cull_face: PhotoCullFace,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhotoMaterial {
    pub key: String,
    pub diffuse_rgb: Vec3,
    pub ambient_rgb: Vec3,
    pub specular_rgb: Vec3,
    /// Java 3D exponent, normally `max(1, HomeShininess * 128)`.
    pub shininess: f32,
    pub opacity: f32,
    /// Sunflow shiny/mirror blend. Ordinary shiny materials use exponent/512.
    pub reflection: f32,
    /// Sunflow glass ETA. Present for untextured transparent materials.
    pub refraction_index: Option<f32>,
    /// Sunflow glass absorption color.
    pub absorption_rgb: Vec3,
    pub texture_index: Option<usize>,
    pub lighting_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoTexture {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PhotoLight {
    Directional {
        color_rgb: Vec3,
        direction_to_light_world: Vec3,
    },
    Sphere {
        radiance_rgb: Vec3,
        center_world_cm: Vec3,
        radius_cm: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoLens {
    Pinhole,
    ThinLens,
    Fisheye,
    Spherical,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoCamera {
    pub camera_to_world: Mat4,
    pub horizontal_field_of_view_radians: f32,
    pub projection_offset: [f32; 2],
    pub lens: PhotoLens,
    pub focus_distance_cm: f32,
    pub lens_radius_cm: f32,
}

impl PhotoCamera {
    #[must_use]
    pub fn from_scene(graph: &SceneGraph) -> Self {
        Self {
            camera_to_world: graph.camera.transform.matrix(),
            horizontal_field_of_view_radians: graph.camera.field_of_view_radians,
            projection_offset: graph.camera.projection_offset,
            lens: match graph.camera.lens {
                sh3d_scene::SceneCameraLens::Pinhole => PhotoLens::Pinhole,
                sh3d_scene::SceneCameraLens::Normal => PhotoLens::ThinLens,
                sh3d_scene::SceneCameraLens::Fisheye => PhotoLens::Fisheye,
                sh3d_scene::SceneCameraLens::Spherical => PhotoLens::Spherical,
            },
            // PhotoRenderer.properties defaults for the NORMAL lens.
            focus_distance_cm: 250.0,
            lens_radius_cm: 1.0,
        }
    }

    /// PhotoPanel and PhotosPanel force Java lens-specific output ratios.
    #[must_use]
    pub fn java_image_dimensions(self, requested_width: u32, requested_height: u32) -> (u32, u32) {
        let height = match self.lens {
            PhotoLens::Fisheye => requested_width,
            PhotoLens::Spherical => requested_width / 2,
            PhotoLens::Pinhole | PhotoLens::ThinLens => requested_height,
        };
        (requested_width, height.max(1))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhotoScene {
    pub triangles: Vec<PhotoTriangle>,
    pub materials: Vec<PhotoMaterial>,
    pub textures: Vec<PhotoTexture>,
    pub lights: Vec<PhotoLight>,
    pub ambient_rgb: Vec3,
    pub sky_color_rgb: Vec3,
    pub sky_texture_index: Option<usize>,
    pub sky_texture_x_offset: f32,
    pub omitted_line_parts: usize,
}

impl PhotoScene {
    /// Builds the immutable offline scene from the same semantic projections
    /// used by the real-time renderer.
    #[must_use]
    pub fn from_projections(
        graph: &SceneGraph,
        furniture: &SceneFurnitureModels,
        surfaces: &SceneSurfaceTextures,
        environment: &SceneEnvironment3d,
    ) -> Self {
        let mut scene = Self {
            textures: furniture.textures.iter().map(photo_texture).collect(),
            sky_color_rgb: packed_rgb(graph.environment.sky_color),
            ..Self::default()
        };
        let surface_offset = scene.textures.len();
        scene
            .textures
            .extend(surfaces.textures.iter().map(photo_texture));
        let environment_offset = scene.textures.len();
        scene
            .textures
            .extend(environment.textures.iter().map(photo_texture));

        let surface_bindings = surfaces
            .bindings
            .iter()
            .map(|binding| (binding.mesh_key.as_str(), binding))
            .collect::<BTreeMap<_, _>>();
        let mut visible = BTreeSet::new();
        collect_visible_source_ids(&graph.root, &mut visible);
        let mut key = 0_u64;
        for mesh in graph.geometry.meshes() {
            if !visible.contains(&mesh.source_id) {
                continue;
            }
            let binding = surface_bindings.get(mesh.key.as_str()).copied();
            let home_shininess = mesh.material.shininess.clamp(0.0, 1.0);
            let diffuse_rgb = binding.map_or_else(
                || packed_rgb(mesh.material.color.unwrap_or(0xb0_b0_b0)),
                |_| Vec3::ONE,
            );
            let material_index = scene.materials.len();
            scene.materials.push(PhotoMaterial {
                key: format!("material:{}", mesh.key),
                diffuse_rgb,
                ambient_rgb: binding.map_or(diffuse_rgb, |_| Vec3::splat(0.2)),
                specular_rgb: Vec3::splat(home_shininess),
                shininess: (home_shininess * 128.0).max(1.0),
                opacity: 1.0,
                reflection: home_shininess * 0.25,
                refraction_index: None,
                absorption_rgb: Vec3::ZERO,
                texture_index: binding.map(|binding| surface_offset + binding.texture_index),
                lighting_enabled: true,
            });
            for indices in mesh.indices.chunks_exact(3) {
                let Some(vertices) = indexed_scene_vertices(indices, &mesh.vertices, binding)
                else {
                    continue;
                };
                scene.triangles.push(PhotoTriangle {
                    key,
                    vertices,
                    material_index,
                    cull_face: PhotoCullFace::Back,
                });
                key += 1;
            }
        }
        for mesh in project_model_opening_meshes(graph, furniture) {
            if !visible.contains(&mesh.source_id) {
                continue;
            }
            let binding = graph.geometry.meshes().find_map(|source| {
                (source.source_id == mesh.source_id && source.material.slot == mesh.material.slot)
                    .then(|| surface_bindings.get(source.key.as_str()).copied())
                    .flatten()
            });
            let home_shininess = mesh.material.shininess.clamp(0.0, 1.0);
            let diffuse_rgb = binding.map_or_else(
                || packed_rgb(mesh.material.color.unwrap_or(0xb0_b0_b0)),
                |_| Vec3::ONE,
            );
            let material_index = scene.materials.len();
            scene.materials.push(PhotoMaterial {
                key: format!("material:{}", mesh.key),
                diffuse_rgb,
                ambient_rgb: binding.map_or(diffuse_rgb, |_| Vec3::splat(0.2)),
                specular_rgb: Vec3::splat(home_shininess),
                shininess: (home_shininess * 128.0).max(1.0),
                opacity: 1.0,
                reflection: home_shininess * 0.25,
                refraction_index: None,
                absorption_rgb: Vec3::ZERO,
                texture_index: binding.map(|binding| surface_offset + binding.texture_index),
                lighting_enabled: true,
            });
            for indices in mesh.indices.chunks_exact(3) {
                let Some(vertices) = indexed_scene_vertices(indices, &mesh.vertices, binding)
                else {
                    continue;
                };
                scene.triangles.push(PhotoTriangle {
                    key,
                    vertices,
                    material_index,
                    cull_face: PhotoCullFace::Back,
                });
                key += 1;
            }
        }

        append_furniture(&mut scene, furniture, &visible, &mut key);
        append_environment(&mut scene, environment, environment_offset, &mut key);
        let furniture_widths = graph
            .nodes_depth_first()
            .into_iter()
            .filter_map(|node| match (&node.source_id, &node.kind) {
                (Some(id), SceneNodeKind::Furniture(furniture)) => {
                    Some((id.clone(), furniture.size_cm.x))
                }
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();
        collect_lights(&graph.root, true, &furniture_widths, &mut scene);
        append_ceiling_lights(graph, &mut scene);
        scene
    }

    #[must_use]
    pub fn semantic_hash64(&self) -> u64 {
        let mut hash = Hash64::default();
        hash.text("SH3D-PHOTO-SCENE-v1");
        hash.usize(self.triangles.len());
        for triangle in &self.triangles {
            hash.u64(triangle.key);
            for vertex in triangle.vertices {
                for value in vertex
                    .position_world_cm
                    .to_array()
                    .into_iter()
                    .chain(vertex.normal_world.to_array())
                    .chain(vertex.texture_coordinate.to_array())
                {
                    hash.u32(value.to_bits());
                }
            }
            hash.usize(triangle.material_index);
            hash.byte(match triangle.cull_face {
                PhotoCullFace::Back => 0,
                PhotoCullFace::Front => 1,
                PhotoCullFace::None => 2,
            });
        }
        hash.usize(self.materials.len());
        for material in &self.materials {
            hash.text(&material.key);
            for value in material
                .diffuse_rgb
                .to_array()
                .into_iter()
                .chain(material.ambient_rgb.to_array())
                .chain(material.specular_rgb.to_array())
            {
                hash.u32(value.to_bits());
            }
            hash.u32(material.shininess.to_bits());
            hash.u32(material.opacity.to_bits());
            hash.u32(material.reflection.to_bits());
            hash.option_u32(material.refraction_index.map(f32::to_bits));
            for value in material.absorption_rgb.to_array() {
                hash.u32(value.to_bits());
            }
            hash.option_usize(material.texture_index);
            hash.byte(u8::from(material.lighting_enabled));
        }
        hash.usize(self.textures.len());
        for texture in &self.textures {
            hash.text(&texture.key);
            hash.u32(texture.width);
            hash.u32(texture.height);
            hash.bytes(&texture.rgba);
        }
        hash.usize(self.lights.len());
        for light in &self.lights {
            match light {
                PhotoLight::Directional {
                    color_rgb,
                    direction_to_light_world,
                } => {
                    hash.byte(0);
                    for value in color_rgb
                        .to_array()
                        .into_iter()
                        .chain(direction_to_light_world.to_array())
                    {
                        hash.u32(value.to_bits());
                    }
                }
                PhotoLight::Sphere {
                    radiance_rgb,
                    center_world_cm,
                    radius_cm,
                } => {
                    hash.byte(1);
                    for value in radiance_rgb
                        .to_array()
                        .into_iter()
                        .chain(center_world_cm.to_array())
                    {
                        hash.u32(value.to_bits());
                    }
                    hash.u32(radius_cm.to_bits());
                }
            }
        }
        for value in self
            .ambient_rgb
            .to_array()
            .into_iter()
            .chain(self.sky_color_rgb.to_array())
        {
            hash.u32(value.to_bits());
        }
        hash.option_usize(self.sky_texture_index);
        hash.u32(self.sky_texture_x_offset.to_bits());
        hash.usize(self.omitted_line_parts);
        hash.0
    }
}

fn append_furniture(
    scene: &mut PhotoScene,
    furniture: &SceneFurnitureModels,
    visible: &BTreeSet<sh3d_core::ObjectId>,
    key: &mut u64,
) {
    for instance in &furniture.instances {
        if !visible.contains(&instance.source_id) {
            continue;
        }
        let Some(asset) = furniture.assets.get(instance.asset_index) else {
            continue;
        };
        let normal_transform = normal_matrix(instance.model_to_world);
        for part in &asset.parts {
            if part.primitive == ModelPrimitive::LineStrips {
                scene.omitted_line_parts += 1;
                continue;
            }
            let appearance = furniture_appearance(instance, asset, part);
            let material_index = scene.materials.len();
            scene.materials.push(appearance.material);
            for indices in part.indices.chunks_exact(3) {
                let mut vertices = [PhotoVertex {
                    position_world_cm: Vec3::ZERO,
                    normal_world: Vec3::Y,
                    texture_coordinate: Vec2::ZERO,
                }; 3];
                let mut valid = true;
                for (destination, index) in vertices.iter_mut().zip(indices) {
                    let Some(source) = usize::try_from(*index)
                        .ok()
                        .and_then(|index| part.vertices.get(index))
                    else {
                        valid = false;
                        break;
                    };
                    destination.position_world_cm =
                        instance.model_to_world.transform_point3(source.position);
                    destination.normal_world = source.normal.map_or(Vec3::Y, |normal| {
                        (normal_transform * normal).normalize_or_zero()
                    });
                    destination.texture_coordinate = source
                        .texture_coordinate
                        .unwrap_or(Vec2::new(source.position.x, source.position.y));
                }
                if valid {
                    scene.triangles.push(PhotoTriangle {
                        key: *key,
                        vertices,
                        material_index,
                        cull_face: match instance.cull_face {
                            ModelCullFace::Back => PhotoCullFace::Back,
                            ModelCullFace::Front => PhotoCullFace::Front,
                            ModelCullFace::None => PhotoCullFace::None,
                        },
                    });
                    *key += 1;
                }
            }
        }
    }
}

struct FurnitureAppearance {
    material: PhotoMaterial,
}

fn furniture_appearance(
    instance: &SceneFurnitureModelInstance,
    asset: &SceneModelAsset,
    part: &SceneModelMeshPart,
) -> FurnitureAppearance {
    let source = asset.materials.get(part.material_slot);
    let mut diffuse = source
        .map(|material| Vec3::from_array(material.diffuse))
        .unwrap_or(Vec3::splat(0.7));
    let ambient = source
        .map(|material| Vec3::from_array(material.ambient))
        .unwrap_or(Vec3::splat(0.2));
    let mut specular = source
        .map(|material| Vec3::from_array(material.specular))
        .unwrap_or(Vec3::splat(0.3));
    let mut shininess = source.map_or(1.0, |material| material.shininess.max(1.0));
    let opacity = source
        .map_or(1.0, |material| material.opacity)
        .clamp(0.0, 1.0);
    let mut texture_index = source.and_then(|material| material.diffuse_texture_index);
    let mut lighting_enabled = source.is_none_or(|material| material.illumination_model != Some(0));
    let window_pane = part.shape_name.starts_with("sweethome3d_window_pane");

    if !window_pane {
        if let Some(color) = instance.color_override {
            diffuse = packed_rgb(color);
            texture_index = None;
        } else if let Some(index) = instance.texture_override_index {
            diffuse = Vec3::ONE;
            texture_index = Some(index);
        } else if let Some(source_name) = source.map(|material| material.name.as_str())
            && let Some(material_override) = instance.material_overrides.iter().find(|candidate| {
                candidate
                    .key
                    .as_deref()
                    .map_or_else(|| candidate.name == source_name, |key| key == source_name)
            })
        {
            if let Some(color) = material_override
                .color
                .filter(|color| color & 0xff00_0000 != 0)
            {
                diffuse = packed_rgb(color);
                texture_index = None;
            } else if material_override.color.is_none()
                && let Some(index) = material_override.texture_index
            {
                diffuse = Vec3::ONE;
                texture_index = Some(index);
            }
            if let Some(value) = material_override.shininess {
                shininess = (value.clamp(0.0, 1.0) * 128.0).max(1.0);
                specular = Vec3::splat(value.clamp(0.0, 1.0));
            }
        }
        if let Some(value) = instance.shininess_override {
            shininess = (value.clamp(0.0, 1.0) * 128.0).max(1.0);
            specular = Vec3::splat(value.clamp(0.0, 1.0));
        }
    }
    let mirror = part.shape_name.starts_with("sweethome3d_window_mirror");
    if mirror {
        lighting_enabled = true;
    }
    FurnitureAppearance {
        material: PhotoMaterial {
            key: format!("material:{}:{}", asset.key, part.shape_name),
            ambient_rgb: ambient,
            specular_rgb: specular,
            shininess,
            opacity: if texture_index.is_none() && opacity < 1.0 {
                1.0
            } else {
                opacity
            },
            reflection: if mirror {
                1.0
            } else if shininess > 1.0 {
                (shininess / 512.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            refraction_index: (texture_index.is_none() && opacity < 1.0).then_some(1.55),
            absorption_rgb: if texture_index.is_none() && opacity < 1.0 {
                opacity * (Vec3::ONE - diffuse)
            } else {
                Vec3::ZERO
            },
            diffuse_rgb: if texture_index.is_none() && opacity < 1.0 {
                (Vec3::ONE * (1.0 - opacity)) + opacity * diffuse
            } else {
                diffuse
            },
            texture_index,
            lighting_enabled,
        },
    }
}

fn append_environment(
    scene: &mut PhotoScene,
    environment: &SceneEnvironment3d,
    texture_offset: usize,
    key: &mut u64,
) {
    for mesh in &environment.meshes {
        if mesh.kind == SceneEnvironmentMeshKind::Sky {
            scene.sky_color_rgb = mesh.color_rgb;
            scene.sky_texture_index = mesh.texture_index.map(|index| texture_offset + index);
            scene.sky_texture_x_offset = mesh
                .vertices
                .first()
                .map_or(0.0, |vertex| -vertex.texture_coordinate.x);
            continue;
        }
        if mesh.camera_centered {
            continue;
        }
        let material_index = scene.materials.len();
        scene.materials.push(PhotoMaterial {
            key: format!("material:{}", mesh.key),
            diffuse_rgb: mesh.color_rgb,
            ambient_rgb: mesh.color_rgb * 0.2,
            specular_rgb: Vec3::ZERO,
            shininess: 1.0,
            opacity: 1.0,
            reflection: 0.0,
            refraction_index: None,
            absorption_rgb: Vec3::ZERO,
            texture_index: mesh.texture_index.map(|index| texture_offset + index),
            lighting_enabled: mesh.lighting_enabled,
        });
        for indices in mesh.indices.chunks_exact(3) {
            let mut vertices = [PhotoVertex {
                position_world_cm: Vec3::ZERO,
                normal_world: Vec3::Y,
                texture_coordinate: Vec2::ZERO,
            }; 3];
            let mut valid = true;
            for (destination, index) in vertices.iter_mut().zip(indices) {
                let Some(source) = usize::try_from(*index)
                    .ok()
                    .and_then(|index| mesh.vertices.get(index))
                else {
                    valid = false;
                    break;
                };
                *destination = PhotoVertex {
                    position_world_cm: source.position_or_direction,
                    normal_world: source.normal,
                    texture_coordinate: source.texture_coordinate,
                };
            }
            if valid {
                scene.triangles.push(PhotoTriangle {
                    key: *key,
                    vertices,
                    material_index,
                    cull_face: PhotoCullFace::Back,
                });
                *key += 1;
            }
        }
    }
}

fn collect_lights(
    node: &SceneNode,
    ancestors_visible: bool,
    furniture_widths: &BTreeMap<sh3d_core::ObjectId, f32>,
    scene: &mut PhotoScene,
) {
    let hierarchy_visible = ancestors_visible
        && node.visibility.ancestors_visible
        && node.visibility.level_visible
        && node.visibility.level_viewable;
    if hierarchy_visible && let SceneNodeKind::Light(light) = &node.kind {
        match light.kind {
            SceneLightKind::Ambient if node.visibility.effective => {
                scene.ambient_rgb += light.color_rgb;
            }
            SceneLightKind::Directional if node.visibility.effective => {
                if let Some(direction) = light.direction {
                    scene.lights.push(PhotoLight::Directional {
                        color_rgb: light.color_rgb,
                        direction_to_light_world: -direction.normalize_or_zero(),
                    });
                }
            }
            SceneLightKind::Point if light.color_rgb.max_element() > 0.0 => {
                let radius_cm = light.diameter_cm.map_or(3.25, |diameter| {
                    light
                        .owner_id
                        .as_ref()
                        .and_then(|id| furniture_widths.get(id))
                        .map_or(diameter * 0.5, |width| diameter * *width * 0.5)
                });
                scene.lights.push(PhotoLight::Sphere {
                    radiance_rgb: light.color_rgb,
                    center_world_cm: node.transform.translation_cm,
                    radius_cm,
                });
            }
            SceneLightKind::Ambient | SceneLightKind::Directional | SceneLightKind::Point => {}
        }
    }
    for child in &node.children {
        collect_lights(child, hierarchy_visible, furniture_widths, scene);
    }
}

fn append_ceiling_lights(graph: &SceneGraph, scene: &mut PhotoScene) {
    if graph.environment.ceiling_light_color == 0 {
        return;
    }
    let ceiling_rgb = packed_rgb(graph.environment.ceiling_light_color);
    let environment_rgb = packed_rgb(graph.environment.light_color);
    for node in graph.nodes_depth_first() {
        let SceneNodeKind::Room(room) = &node.kind else {
            continue;
        };
        if !node.visibility.effective || !room.ceiling_visible || room.points_cm.len() < 3 {
            continue;
        }
        let mut minimum = Vec2::splat(f32::INFINITY);
        let mut maximum = Vec2::splat(f32::NEG_INFINITY);
        let mut twice_area = 0.0;
        for (index, point) in room.points_cm.iter().enumerate() {
            minimum = minimum.min(*point);
            maximum = maximum.max(*point);
            twice_area += point.perp_dot(room.points_cm[(index + 1) % room.points_cm.len()]);
        }
        let power = (twice_area.abs() * 0.5).sqrt() / 3.0;
        scene.lights.push(PhotoLight::Sphere {
            radiance_rgb: ceiling_rgb * environment_rgb * power / (208.0 / 255.0),
            center_world_cm: Vec3::new(
                (minimum.x + maximum.x) * 0.5,
                node.transform.translation_cm.y + room.ceiling_height_cm - 25.0,
                (minimum.y + maximum.y) * 0.5,
            ),
            radius_cm: 20.0,
        });
    }
}

fn indexed_scene_vertices(
    indices: &[u32],
    vertices: &[sh3d_scene::SceneVertex],
    binding: Option<&sh3d_scene::SceneSurfaceTextureBinding>,
) -> Option<[PhotoVertex; 3]> {
    let mut output = [PhotoVertex {
        position_world_cm: Vec3::ZERO,
        normal_world: Vec3::Y,
        texture_coordinate: Vec2::ZERO,
    }; 3];
    for (destination, index) in output.iter_mut().zip(indices) {
        let source = usize::try_from(*index)
            .ok()
            .and_then(|index| vertices.get(index))?;
        *destination = PhotoVertex {
            position_world_cm: source.position_cm,
            normal_world: source.normal,
            texture_coordinate: binding.map_or(Vec2::ZERO, |binding| {
                binding.transform.transform(source.texture_uv_cm)
            }),
        };
    }
    Some(output)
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

fn photo_texture(texture: &SceneModelTexture) -> PhotoTexture {
    PhotoTexture {
        key: texture.key.clone(),
        width: texture.width,
        height: texture.height,
        rgba: texture.rgba.clone(),
    }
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

struct Hash64(u64);

impl Default for Hash64 {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hash64 {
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

    fn option_usize(&mut self, value: Option<usize>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.usize(value);
        }
    }

    fn option_u32(&mut self, value: Option<u32>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.u32(value);
        }
    }

    fn text(&mut self, value: &str) {
        self.usize(value.len());
        self.bytes(value.as_bytes());
    }
}
