//! Editing named hinge, rail, and ball groups of the selected furniture model.
//! Model transformations are independent of the plan's sash arcs.

use crate::dialog_theme as theme;
use crate::texture_images::TextureImageCache;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use glam::{Mat4, Vec3, Vec4};
use sh3d_core::{HomeMaterial, HomeTexture, Transformation};
use sh3d_scene::{
    ModelJointHierarchy, ModelPrimitive, SceneModelAsset, model_joint_chain, model_joint_transform,
};

pub const INITIAL_PITCH_DEGREES: f32 = -11.25;
pub const INITIAL_YAW_DEGREES: f32 = -22.5;
// Java's 400 px preview includes a two-pixel etched border on each side.
const PERSPECTIVE: f32 = 478.014_3;
const MODEL_SCREEN_SIZE: f32 = 396.0 * 1.8 / 2.8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeformationAction {
    #[default]
    None,
    Ok,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeformationDialogState {
    pub pitch_degrees: f32,
    pub yaw_degrees: f32,
    model: DeformableModel,
    pub presets: Vec<(String, Vec<Transformation>)>,
}

impl DeformationDialogState {
    pub fn from_model(asset: &SceneModelAsset, initial: &[Transformation]) -> Option<Self> {
        Some(Self {
            model: DeformableModel::from_asset(asset, initial)?,
            pitch_degrees: INITIAL_PITCH_DEGREES,
            yaw_degrees: INITIAL_YAW_DEGREES,
            presets: Vec::new(),
        })
    }
    pub fn is_mannequin(&self) -> bool {
        self.model
            .joints
            .iter()
            .any(|joint| joint.name.starts_with("sweethome3d_mannequin_"))
    }

    pub fn transformations(&self) -> Vec<Transformation> {
        self.model.current.clone()
    }
    pub fn set_back_face_shown(&mut self, shown: bool) {
        self.model.back_face_shown = shown;
    }
    pub fn has_changes(&self) -> bool {
        !self.model.current.is_empty()
    }
    pub fn reset(&mut self) {
        self.model.current.clear();
    }

    pub fn configure_preview(&mut self, dimensions: Vec3, rotation: [f32; 9]) {
        self.model.rotation = Mat4::from_cols(
            Vec4::new(rotation[0], rotation[3], rotation[6], 0.0),
            Vec4::new(rotation[1], rotation[4], rotation[7], 0.0),
            Vec4::new(rotation[2], rotation[5], rotation[8], 0.0),
            Vec4::W,
        );
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for face in &self.model.faces {
            let transform = model_joint_transform(&face.chain, &self.model.current);
            for vertex in face.vertices {
                let point = (self.model.rotation * transform).transform_point3(vertex);
                min = min.min(point);
                max = max.max(point);
            }
        }
        self.model.center = (min + max) * 0.5;
        self.model.shape_scale = dimensions / (max - min).max(Vec3::splat(0.00001));
        self.model.scale = MODEL_SCREEN_SIZE / dimensions.max_element().max(0.00001);
    }

    pub fn configure_appearance(
        &mut self,
        color: Option<u32>,
        texture: Option<&HomeTexture>,
        materials: &[HomeMaterial],
        defaults: &[(String, Option<HomeTexture>)],
    ) {
        for face in &mut self.model.faces {
            face.color = face.default_color;
            face.ambient = face.default_ambient;
            face.specular = face.default_specular;
            face.shininess = face.default_shininess;
            face.texture_coordinates = face.default_texture_coordinates;
            face.texture = defaults
                .iter()
                .find(|(name, _)| name == &face.material_name)
                .and_then(|(_, texture)| texture.clone());
            let material = materials.iter().find(|material| {
                material.key.as_ref().unwrap_or(&material.name) == &face.material_name
            });
            if let Some(material) = material {
                if material.color.is_some_and(|color| color >> 24 == 0) {
                    face.color = Color32::TRANSPARENT;
                    face.texture = None;
                    continue;
                }
                if let Some(color) = material.color {
                    face.color = packed_color(color, face.color.a());
                    face.ambient = color_channels(face.color);
                    face.texture = None;
                } else if let Some(texture) = &material.texture {
                    face.texture = Some(texture.clone());
                }
                if material.color.is_some()
                    || material.texture.is_some()
                    || material.shininess.is_some()
                {
                    let gloss = material.shininess.unwrap_or(face.default_shininess / 128.0);
                    face.specular = [gloss; 3];
                    face.shininess = (gloss * 128.0).max(1.0);
                }
            }
            if !face.window_pane {
                if let Some(color) = color {
                    face.color = packed_color(color, face.color.a());
                    face.ambient = color_channels(face.color);
                    face.texture = None;
                } else if let Some(texture) = texture {
                    face.texture = Some(texture.clone());
                    face.texture_coordinates = None;
                }
            }
            if face.texture.is_some() {
                face.color = Color32::from_rgba_unmultiplied(255, 255, 255, face.color.a());
                face.ambient = [0.2; 3];
            }
        }
    }

    /// Change in the rotated model bounds, expressed relative to the bounds
    /// at dialog entry. The furniture controller uses it to retain physical scale.
    pub fn bounds_adjustment(&self, rotation: [f32; 9]) -> (Vec3, Vec3) {
        let rotation = Mat4::from_cols(
            Vec4::new(rotation[0], rotation[3], rotation[6], 0.0),
            Vec4::new(rotation[1], rotation[4], rotation[7], 0.0),
            Vec4::new(rotation[2], rotation[5], rotation[8], 0.0),
            Vec4::W,
        );
        let bounds = |transforms: &[Transformation]| {
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for face in &self.model.faces {
                let transform = model_joint_transform(&face.chain, transforms);
                for vertex in face.vertices {
                    let point = (rotation * transform).transform_point3(vertex);
                    min = min.min(point);
                    max = max.max(point);
                }
            }
            (min, max)
        };
        let (old_min, old_max) = bounds(&self.model.initial);
        let (new_min, new_max) = bounds(&self.model.current);
        let old_size = (old_max - old_min).max(Vec3::splat(0.00001));
        (
            ((new_min + new_max) - (old_min + old_max)) * 0.5 / old_size,
            (new_max - new_min) / old_size,
        )
    }

    pub fn accept_baseline(&mut self) {
        self.model.initial = self.model.current.clone();
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        images: &mut TextureImageCache,
    ) -> DeformationAction {
        let mut action = DeformationAction::None;
        theme::modal(egui::Id::new("modify_deformation_dialog")).java_style().show(ctx, |ui| {
            theme::apply(ui);
            let side_width = if self.presets.is_empty() { 92.0 } else { 210.0 };
            ui.set_width(421.0 + side_width);
            if theme::title_bar(ui, "Modify deformation") { action = DeformationAction::Cancel; }
            ui.add_space(13.0);
            ui.label(egui::RichText::new("Drag and drop parts of the 3D model below to move them,\nor click in the background to change of point of view.").color(theme::palette().label_text));
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                self.model.viewport(ui, &mut self.yaw_degrees, &mut self.pitch_degrees, images);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_width(side_width);
                    ui.spacing_mut().item_spacing.y = 9.0;
                    ui.add_space(2.0);
                    if ui.add_enabled_ui(self.has_changes(), |ui| theme::button_sized(ui, side_width, "Reset shape")).inner.clicked() { self.reset(); }
            if !self.presets.is_empty() {
                ui.add_space(8.0);
                    ui.label("Preset shapes:");
                    egui::ComboBox::from_id_salt("model_postures")
                        .selected_text("Select...").width(side_width).height(400.0)
                        .show_ui(ui, |ui| {
                            for (name, transforms) in &self.presets {
                                if ui.selectable_label(false, name).clicked() {
                                    self.model.current.clone_from(transforms);
                                }
                            }
                        });
            }
                    if theme::button_sized(ui, side_width, "Front view").clicked() { self.pitch_degrees = 0.0; self.yaw_degrees = 0.0; }
                    if theme::button_sized(ui, side_width, "Side view").clicked() { self.pitch_degrees = 0.0; self.yaw_degrees = -90.0; }
                    if theme::button_sized(ui, side_width, "Top view").clicked() { self.pitch_degrees = -90.0; self.yaw_degrees = 0.0; }
                });
            });
            ui.add_space(8.0);
            theme::footer(ui, |_| {}, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if theme::button_sized(ui, 72.0, "Cancel").clicked() { action = DeformationAction::Cancel; }
                if theme::primary_button_sized(ui, 74.0, "OK").clicked() || ui.input(|input| input.key_pressed(egui::Key::Enter)) { action = DeformationAction::Ok; }
            });
            ui.expand_to_include_y(ui.min_rect().bottom() + 3.0);
        });
        action
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Joint {
    name: String,
    center: Vec3,
    axis: Vec3,
    reference_size: Vec3,
    sliding: bool,
    parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct ModelFace {
    vertices: [Vec3; 3],
    normals: Option<[Vec3; 3]>,
    color: Color32,
    default_color: Color32,
    ambient: [f32; 3],
    default_ambient: [f32; 3],
    specular: [f32; 3],
    default_specular: [f32; 3],
    shininess: f32,
    default_shininess: f32,
    joint: Option<usize>,
    chain: Vec<String>,
    material_name: String,
    texture: Option<HomeTexture>,
    texture_coordinates: Option<[[f32; 2]; 3]>,
    default_texture_coordinates: Option<[[f32; 2]; 3]>,
    window_pane: bool,
}

fn packed_color(color: u32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((color >> 16) as u8, (color >> 8) as u8, color as u8, alpha)
}

fn color_channels(color: Color32) -> [f32; 3] {
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    [r, g, b].map(|v| f32::from(v) / 255.0)
}

pub(crate) fn preview_diffuse_light(normal: Vec3) -> f32 {
    // ModelPreviewComponent's four directional lights and ambient light.
    // Keep opacity independent of lighting. Scaling alpha makes overlapping
    // faces show through and turns a smooth model into a flat silhouette.
    let mut light = 0.0;
    for (direction, intensity) in [
        (Vec3::new(1.732, -0.8, -1.0), 0.9),
        (Vec3::new(-1.732, -0.8, -1.0), 0.9),
        (Vec3::new(0.0, -0.8, 1.0), 0.9),
        (Vec3::Y, 0.66),
    ] {
        light += normal.dot(-direction.normalize()).max(0.0) * intensity;
    }
    light
}

#[cfg(test)]
fn lit_color(color: Color32, ambient: [f32; 3], normal: Vec3) -> Color32 {
    let light = preview_diffuse_light(normal);
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let channel = |value: u8, ambient: f32| {
        (f32::from(value) * light + ambient * 0.2 * 255.0).clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        channel(r, ambient[0]),
        channel(g, ambient[1]),
        channel(b, ambient[2]),
        a,
    )
}

fn lit_material_color(face: &ModelFace, normal: Vec3, eye: Vec3) -> Color32 {
    let diffuse = preview_diffuse_light(normal);
    let specular: f32 = [
        (Vec3::new(-1.732, 0.8, 1.0), 0.9),
        (Vec3::new(1.732, 0.8, 1.0), 0.9),
        (Vec3::new(0.0, 0.8, -1.0), 0.9),
        (-Vec3::Y, 0.66),
    ]
    .into_iter()
    .map(|(direction, intensity)| {
        let direction = direction.normalize();
        if normal.dot(direction) > 0.0 {
            intensity
                * normal
                    .dot((direction + eye).normalize_or_zero())
                    .max(0.0)
                    .powf(face.shininess.max(1.0))
        } else {
            0.0
        }
    })
    .sum();
    let color = face.color.to_srgba_unmultiplied();
    let channel = |i: usize| {
        (f32::from(color[i]) * diffuse
            + 255.0 * (face.ambient[i] * 0.2 + face.specular[i] * specular))
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(channel(0), channel(1), channel(2), color[3])
}

#[derive(Debug, Clone, PartialEq)]
struct DeformableModel {
    faces: Vec<ModelFace>,
    joints: Vec<Joint>,
    current: Vec<Transformation>,
    initial: Vec<Transformation>,
    center: Vec3,
    scale: f32,
    rotation: Mat4,
    shape_scale: Vec3,
    dragged_joint: Option<usize>,
    previous_pointer: Option<Pos2>,
    view_scale: f32,
    back_face_shown: bool,
}

fn transform_matrix(value: &Transformation) -> Mat4 {
    let m = value.matrix;
    Mat4::from_cols(
        Vec4::new(m[0], m[4], m[8], 0.0),
        Vec4::new(m[1], m[5], m[9], 0.0),
        Vec4::new(m[2], m[6], m[10], 0.0),
        Vec4::new(m[3], m[7], m[11], 1.0),
    )
}

fn stored_transform(name: String, matrix: Mat4) -> Transformation {
    let m = matrix.transpose().to_cols_array();
    Transformation {
        name,
        matrix: m[..12].try_into().expect("affine 3 by 4"),
    }
}

impl DeformableModel {
    fn from_asset(asset: &SceneModelAsset, initial: &[Transformation]) -> Option<Self> {
        let hierarchy = ModelJointHierarchy::new(asset.parts.iter().map(|p| p.group_name.as_str()));
        let mut joints = Vec::<Joint>::new();
        for part in &asset.parts {
            let Some(name) = model_joint_chain(&part.group_name).last().cloned() else {
                continue;
            };
            if joints.iter().any(|joint| joint.name == name) {
                continue;
            }
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for reference in asset.parts.iter().filter(|part| {
                part.group_name
                    .starts_with(if name.starts_with("sweethome3d_mannequin_abdomen_") {
                        "sweethome3d_mannequin_abdomen"
                    } else {
                        &name
                    })
                    || name.starts_with("sweethome3d_rail_")
                        && part.group_name.starts_with("sweethome3d_unique_rail")
            }) {
                for vertex in &reference.vertices {
                    let inverse =
                        model_joint_transform(&hierarchy.chain(&reference.group_name), initial)
                            .inverse();
                    let point = inverse.transform_point3(vertex.position);
                    min = min.min(point);
                    max = max.max(point);
                }
            }
            if !min.is_finite() {
                continue;
            }
            let size = max - min;
            let axis = if size.y > size.x && size.y > size.z {
                Vec3::Y
            } else if size.z > size.x {
                Vec3::Z
            } else {
                Vec3::X
            };
            joints.push(Joint {
                sliding: name.starts_with("sweethome3d_rail_"),
                parents: hierarchy.chain(&name),
                name,
                center: (min + max) * 0.5,
                axis,
                reference_size: size,
            });
        }
        if joints.is_empty() {
            return None;
        }
        let mut faces = Vec::new();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for part in &asset.parts {
            if part.primitive != ModelPrimitive::Triangles {
                continue;
            }
            let chain = hierarchy.chain(&part.group_name);
            let joint = chain
                .last()
                .and_then(|name| joints.iter().position(|joint| &joint.name == name));
            let inverse = model_joint_transform(&chain, initial).inverse();
            let diffuse = asset
                .materials
                .get(part.material_slot)
                .map(|m| m.diffuse)
                .unwrap_or([0.8; 3]);
            let opacity = asset
                .materials
                .get(part.material_slot)
                .map(|m| m.opacity)
                .unwrap_or(1.0);
            let opacity = if part.group_name.starts_with("sweethome3d_window_pane") {
                if opacity >= 0.999 { 0.5 } else { opacity }
            } else {
                opacity
            };
            let color = Color32::from_rgba_unmultiplied(
                (diffuse[0] * 255.0) as u8,
                (diffuse[1] * 255.0) as u8,
                (diffuse[2] * 255.0) as u8,
                (opacity * 255.0) as u8,
            );
            for triangle in part.indices.chunks_exact(3) {
                let Some(vertices) = triangle
                    .iter()
                    .map(|&index| {
                        part.vertices
                            .get(index as usize)
                            .map(|v| inverse.transform_point3(v.position))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                for vertex in &vertices {
                    min = min.min(*vertex);
                    max = max.max(*vertex);
                }
                let texture_coordinates = if part.generated_texture_coordinates {
                    None
                } else {
                    triangle
                        .iter()
                        .map(|index| {
                            part.vertices[*index as usize]
                                .texture_coordinate
                                .map(|uv| uv.to_array())
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(|uv| [uv[0], uv[1], uv[2]])
                };
                faces.push(ModelFace {
                    vertices: [vertices[0], vertices[1], vertices[2]],
                    normals: triangle
                        .iter()
                        .map(|index| {
                            part.vertices[*index as usize].normal.map(|normal| {
                                inverse
                                    .inverse()
                                    .transpose()
                                    .transform_vector3(normal)
                                    .normalize_or_zero()
                            })
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(|normals| [normals[0], normals[1], normals[2]]),
                    color,
                    default_color: color,
                    ambient: asset
                        .materials
                        .get(part.material_slot)
                        .map(|m| m.ambient)
                        .unwrap_or([0.2; 3]),
                    default_ambient: asset
                        .materials
                        .get(part.material_slot)
                        .map(|m| m.ambient)
                        .unwrap_or([0.2; 3]),
                    specular: asset
                        .materials
                        .get(part.material_slot)
                        .map_or([0.0; 3], |m| m.specular),
                    default_specular: asset
                        .materials
                        .get(part.material_slot)
                        .map_or([0.0; 3], |m| m.specular),
                    shininess: asset
                        .materials
                        .get(part.material_slot)
                        .map_or(1.0, |m| m.shininess),
                    default_shininess: asset
                        .materials
                        .get(part.material_slot)
                        .map_or(1.0, |m| m.shininess),
                    joint,
                    chain: chain.clone(),
                    material_name: asset
                        .materials
                        .get(part.material_slot)
                        .map(|material| material.name.clone())
                        .unwrap_or_default(),
                    texture: None,
                    texture_coordinates,
                    default_texture_coordinates: texture_coordinates,
                    window_pane: part.group_name.starts_with("sweethome3d_window_pane"),
                });
            }
        }
        Some(Self {
            faces,
            joints,
            current: initial.to_vec(),
            initial: initial.to_vec(),
            center: (min + max) * 0.5,
            scale: MODEL_SCREEN_SIZE / (max - min).max_element().max(0.001),
            rotation: Mat4::IDENTITY,
            shape_scale: Vec3::ONE,
            dragged_joint: None,
            previous_pointer: None,
            view_scale: 1.0,
            back_face_shown: false,
        })
    }

    #[cfg(test)]
    fn move_joint(&mut self, index: usize, amount: f32) {
        let joint = &self.joints[index];
        let delta = if joint.sliding {
            Mat4::from_translation(joint.axis * amount / self.scale)
        } else {
            Mat4::from_translation(joint.center)
                * Mat4::from_axis_angle(joint.axis, amount.to_radians())
                * Mat4::from_translation(-joint.center)
        };
        let previous = self
            .current
            .iter()
            .find(|t| t.name == joint.name)
            .map(transform_matrix)
            .unwrap_or(Mat4::IDENTITY);
        let value = stored_transform(joint.name.clone(), delta * previous);
        self.current.retain(|t| t.name != joint.name);
        self.current.push(value);
    }

    fn model_point_at_screen(&self, camera: &Camera, point: Vec3) -> Pos2 {
        let point =
            (self.rotation.transform_point3(point) - self.center) * self.shape_scale * self.scale;
        camera.project([point.x, -point.y, point.z])
    }

    fn drag_joint(&mut self, index: usize, camera: &Camera, previous: Pos2, pointer: Pos2) {
        let joint = &self.joints[index];
        let parent = model_joint_transform(&joint.parents, &self.current);
        let pivot = self.model_point_at_screen(camera, parent.transform_point3(joint.center));
        let delta = if joint.sliding {
            // ModelPreviewComponent moves rails by the full pointer distance in
            // furniture units, independent of preview zoom and perspective.
            // Only horizontal pointer motion determines its sign.
            let normalization = Mat4::from_scale(self.shape_scale) * self.rotation;
            let size = normalization.transform_vector3(joint.reference_size).abs();
            let view = (Mat4::from_rotation_y(-camera.yaw) * Mat4::from_rotation_x(camera.pitch))
                .inverse();
            let axis = if size.y > size.x && size.y > size.z {
                Vec3::Y
                    * if view.transform_vector3(Vec3::Y).y > 0.0 {
                        -1.0
                    } else {
                        1.0
                    }
            } else if size.z > size.x && size.z > size.y {
                Vec3::Z
                    * if view.transform_vector3(Vec3::Z).x > 0.0 {
                        -1.0
                    } else {
                        1.0
                    }
            } else {
                Vec3::X
                    * if view.transform_vector3(Vec3::X).x > 0.0 {
                        -1.0
                    } else {
                        1.0
                    }
            };
            let horizontal = previous.x - pointer.x;
            let distance = previous.distance(pointer)
                * if horizontal == 0.0 {
                    0.0
                } else {
                    horizontal.signum()
                };
            Mat4::from_translation(normalization.inverse().transform_vector3(axis * distance))
        } else {
            let angle = (pivot.y - pointer.y).atan2(pointer.x - pivot.x)
                - (pivot.y - previous.y).atan2(previous.x - pivot.x);
            let axis = if joint.name.starts_with("sweethome3d_ball_")
                || joint.name.starts_with("sweethome3d_mannequin_")
            {
                let view = Mat4::from_rotation_x(camera.pitch) * Mat4::from_rotation_y(camera.yaw);
                let screen_axis = view.inverse().transform_vector3(Vec3::Z);
                (self.rotation * parent)
                    .inverse()
                    .transform_vector3(Vec3::new(screen_axis.x, -screen_axis.y, screen_axis.z))
                    .normalize_or_zero()
            } else {
                let axis = (self.rotation * parent).transform_vector3(joint.axis);
                let depth = camera.rotate([axis.x, -axis.y, axis.z])[2];
                joint.axis * if depth < 0.0 { -1.0 } else { 1.0 }
            };
            Mat4::from_translation(joint.center)
                * Mat4::from_axis_angle(axis, angle)
                * Mat4::from_translation(-joint.center)
        };
        let previous = self
            .current
            .iter()
            .find(|transform| transform.name == joint.name)
            .map(transform_matrix)
            .unwrap_or(Mat4::IDENTITY);
        let value = stored_transform(joint.name.clone(), delta * previous);
        self.current
            .retain(|transform| transform.name != joint.name);
        self.current.push(value);
    }

    fn viewport(
        &mut self,
        ui: &mut egui::Ui,
        yaw: &mut f32,
        pitch: &mut f32,
        images: &mut TextureImageCache,
    ) {
        let (rect, _) = theme::viewport_frame(ui, vec2(400.0, 400.0), Sense::click_and_drag());
        let camera = Camera {
            center: rect.center(),
            pitch: pitch.to_radians(),
            yaw: yaw.to_radians(),
            view_scale: self.view_scale,
        };
        let mut textures = std::collections::HashMap::new();
        for texture in self.faces.iter().filter_map(|face| face.texture.as_ref()) {
            textures.entry(texture.image.0.clone()).or_insert_with(|| {
                images.color_image(ui.ctx(), &texture.image).map(|image| {
                    let transparent = image.pixels.iter().any(|pixel| pixel.a() < 255);
                    (image, transparent)
                })
            });
        }
        let mut projected = Vec::with_capacity(self.faces.len());
        for (face_index, face) in self.faces.iter().enumerate() {
            if face.color.a() == 0 {
                continue;
            }
            let matrix = model_joint_transform(&face.chain, &self.current);
            let vertices = face.vertices.map(|v| matrix.transform_point3(v));
            let normal = (vertices[1] - vertices[0])
                .cross(vertices[2] - vertices[0])
                .normalize_or_zero();
            let normal_matrix = (Mat4::from_scale(self.shape_scale) * self.rotation * matrix)
                .inverse()
                .transpose();
            let eye = Vec3::new(
                -camera.yaw.sin() * camera.pitch.cos(),
                -camera.pitch.sin(),
                camera.yaw.cos() * camera.pitch.cos(),
            );
            let colors = face
                .normals
                .map(|normals| {
                    normals.map(|normal| {
                        lit_material_color(
                            face,
                            normal_matrix.transform_vector3(normal).normalize_or_zero(),
                            eye,
                        )
                    })
                })
                .unwrap_or(
                    [lit_material_color(
                        face,
                        (Mat4::from_scale(self.shape_scale) * self.rotation)
                            .inverse()
                            .transpose()
                            .transform_vector3(normal)
                            .normalize_or_zero(),
                        eye,
                    ); 3],
                );
            let vertices = vertices.map(|v| {
                let v = (self.rotation.transform_point3(v) - self.center)
                    * self.shape_scale
                    * self.scale;
                [v.x, -v.y, v.z]
            });
            let points = vertices.map(|v| camera.project(v));
            let ab = points[1] - points[0];
            let ac = points[2] - points[0];
            let area = ab.x * ac.y - ab.y * ac.x;
            let alpha_texture = face
                .texture
                .as_ref()
                .and_then(|texture| textures.get(&texture.image.0))
                .and_then(|image| image.as_ref())
                .is_some_and(|(_, transparent)| *transparent);
            // Java culls back faces except for textures with an alpha channel.
            // Drawing both sides of a glass pane darkens its texture twice.
            if !alpha_texture && ((area >= 0.0) != self.back_face_shown) {
                continue;
            }
            let depth =
                vertices.map(|v| 1.0 / (PERSPECTIVE * self.view_scale - camera.depth(v)).max(40.0));
            projected.push((depth, points, colors, face.joint, face_index));
        }
        for event in ui.input(|input| input.events.clone()) {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } if rect.contains(pos) => {
                    self.dragged_joint = projected
                        .iter()
                        .filter_map(|(depth, points, _, joint, _)| {
                            let positions =
                                std::array::from_fn(|i| [points[i].x, points[i].y, depth[i]]);
                            crate::preview_mesh::weights(pos, &positions)
                                .map(|(_, depth)| (depth, *joint))
                        })
                        .max_by(|a, b| a.0.total_cmp(&b.0))
                        .and_then(|(_, joint)| joint);
                    self.previous_pointer = Some(pos);
                }
                egui::Event::PointerMoved(pos) => {
                    if let Some(previous) = self.previous_pointer.replace(pos) {
                        let delta = pos - previous;
                        if let Some(joint) = self.dragged_joint {
                            self.drag_joint(joint, &camera, previous, pos);
                        } else {
                            if ui.input(|input| input.modifiers.alt) {
                                self.view_scale =
                                    (self.view_scale * (delta.y * 0.02).exp()).clamp(0.5, 1.3);
                            } else {
                                *yaw += delta.x * 0.02_f32.to_degrees();
                                *pitch -= delta.y * 0.02_f32.to_degrees();
                            }
                        }
                    } else {
                        self.previous_pointer = None;
                    }
                }
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => {
                    self.previous_pointer = None;
                    self.dragged_joint = None;
                }
                egui::Event::MouseWheel { unit, delta, .. }
                    if ui.input(|input| {
                        input
                            .pointer
                            .hover_pos()
                            .is_some_and(|position| rect.contains(position))
                    }) =>
                {
                    let lines = match unit {
                        egui::MouseWheelUnit::Point => delta.y / 40.0,
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Page => delta.y * 10.0,
                    };
                    self.view_scale = (self.view_scale * (-lines * 0.02).exp()).clamp(0.5, 1.3);
                }
                _ => {}
            }
        }
        let painter = ui.painter_at(rect);
        let inner = rect.shrink(2.0);
        let mut triangles = Vec::with_capacity(projected.len());
        for (depth, points, colors, _, face_index) in projected {
            let face = &self.faces[face_index];
            let image = face
                .texture
                .as_ref()
                .and_then(|texture| textures.get(&texture.image.0))
                .and_then(|image| image.as_ref())
                .map(|(image, _)| std::sync::Arc::clone(image));
            let uv = std::array::from_fn(|corner| {
                if let Some(texture) = face.texture.as_ref() {
                    let generated = face.texture_coordinates.is_none();
                    let uv = face
                        .texture_coordinates
                        .map(|uv| uv[corner])
                        .unwrap_or_else(|| {
                            let point = self.rotation.transform_point3(face.vertices[corner])
                                * self.shape_scale;
                            [point.x, point.y - point.z]
                        });
                    let width = if generated {
                        texture.width.max(0.001)
                    } else {
                        1.0
                    };
                    let height = if generated {
                        texture.height.max(0.001)
                    } else {
                        1.0
                    };
                    let scale = texture.scale.abs().max(0.001);
                    let u = uv[0] - texture.x_offset * scale * width;
                    let v = uv[1] - texture.y_offset * scale * height;
                    let (sin, cos) = texture.angle.sin_cos();
                    pos2(
                        (u * cos - v * sin) / (scale * width),
                        1.0 - (u * sin + v * cos) / (scale * height),
                    )
                } else {
                    Pos2::ZERO
                }
            });
            triangles.push(crate::preview_mesh::Triangle {
                positions: std::array::from_fn(|i| {
                    [
                        points[i].x - inner.left(),
                        points[i].y - inner.top(),
                        depth[i],
                    ]
                }),
                colors,
                uv,
                texture: image,
            });
        }
        crate::preview_mesh::paint(ui, inner, triangles);
        paint_axes(&painter, rect, &camera);
    }
}

#[derive(Debug, Clone, Copy)]
struct Camera {
    center: Pos2,
    pitch: f32,
    yaw: f32,
    view_scale: f32,
}

impl Camera {
    fn rotate(&self, point: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = point;
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        // CSS applies rotateX() then rotateY() to the world.
        let x1 = x * cos_yaw + z * sin_yaw;
        let z1 = -x * sin_yaw + z * cos_yaw;
        let y2 = y * cos_pitch - z1 * sin_pitch;
        let z2 = y * sin_pitch + z1 * cos_pitch;
        [x1, y2, z2]
    }

    fn project(&self, point: [f32; 3]) -> Pos2 {
        let [x, y, z] = self.rotate(point);
        let scale = PERSPECTIVE / (PERSPECTIVE * self.view_scale - z).max(40.0);
        pos2(self.center.x + x * scale, self.center.y + y * scale)
    }

    fn depth(&self, point: [f32; 3]) -> f32 {
        self.rotate(point)[2]
    }
}

fn paint_axes(painter: &egui::Painter, rect: Rect, camera: &Camera) {
    // Java places the axes at (-.82, -.82, .82) in camera space. Their
    // perspective offset keeps the depth arrow visible even in Front view.
    let project_axis = |point: [f32; 3]| {
        let [x, y, z] = camera.rotate(point);
        let distance = 1.4 / (std::f32::consts::PI / 8.0).tan();
        let factor = PERSPECTIVE / (distance - 0.82 - z);
        pos2(
            rect.center().x + (x - 0.82) * factor,
            rect.center().y + (y + 0.82) * factor,
        )
    };
    let origin_screen = project_axis([0.0; 3]);
    let length = 0.22;
    for (direction, color) in [
        ([length, 0.0, 0.0], Color32::RED),
        ([0.0, 0.0, length], Color32::GREEN),
        ([0.0, -length, 0.0], Color32::BLUE),
    ] {
        let end = project_axis(direction);
        painter.line_segment([origin_screen, end], Stroke::new(1.0, color));
        let direction = (end - origin_screen).normalized();
        let side = vec2(-direction.y, direction.x) * 1.8;
        painter.add(Shape::convex_polygon(
            vec![
                end,
                end - direction * 5.0 + side,
                end - direction * 5.0 - side,
            ],
            color,
            Stroke::NONE,
        ));
    }
}

#[cfg(test)]
pub(crate) fn window_fixture() -> DeformationDialogState {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/doubleWindow126x123.obj");
    let mut piece =
        sh3d_core::HomePieceOfFurniture::new("window", "Double window", 126.0, 20.0, 123.0);
    piece.model = Some(sh3d_core::ContentProperty(
        path.to_string_lossy().into_owned(),
    ));
    let mut home = sh3d_core::Home::default();
    home.furniture.push(piece);
    let models = sh3d_scene::project_furniture_models(
        &home,
        &sh3d_scene::Sh3dArchiveModelResolver::external(),
        &Default::default(),
    );
    DeformationDialogState::from_model(models.assets.first().expect("built-in window loaded"), &[])
        .expect("window has hinge groups")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lighting_shades_rgb_without_changing_material_opacity() {
        let color = Color32::from_rgba_unmultiplied(190, 154, 103, 255);
        assert_eq!(lit_color(color, [0.8; 3], Vec3::X).a(), 255);
        assert_eq!(lit_color(color, [0.8; 3], Vec3::Y).a(), 255);
        assert_ne!(
            lit_color(color, [0.8; 3], Vec3::X),
            lit_color(color, [0.8; 3], Vec3::Y)
        );
        let pane = Color32::from_rgba_unmultiplied(180, 180, 180, 128);
        assert_eq!(lit_color(pane, [0.8; 3], Vec3::X).a(), 128);
        assert_eq!(lit_color(Color32::WHITE, [0.4; 3], Vec3::Z).r(), 233);
    }

    #[test]
    fn mannequin_presets_move_nested_parts_and_reopen_without_geometry_drift() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
        let catalog =
            sh3d_catalog::load_builtin_catalog(&source, &sh3d_catalog::CatalogLocale::en_us())
                .unwrap();
        let item = catalog.item_by_source_index(87).unwrap();
        let mut home = sh3d_core::Home::default();
        let mut piece =
            sh3d_core::HomePieceOfFurniture::new("mannequin", "Mannequin", 44.0, 52.7, 175.0);
        piece.model = Some(sh3d_core::ContentProperty(
            source
                .join("com/eteks/sweethome3d/io/resources/mannequin/mannequin.obj")
                .to_string_lossy()
                .into_owned(),
        ));
        home.furniture.push(piece);
        let project = |home: &sh3d_core::Home| {
            sh3d_scene::project_furniture_models(
                home,
                &sh3d_scene::Sh3dArchiveModelResolver::external(),
                &Default::default(),
            )
        };
        let original = project(&home);
        let base =
            DeformationDialogState::from_model(&original.assets[0], &[]).expect("mannequin joints");
        assert!(base.is_mannequin());
        assert_eq!(base.model.joints.len(), 15);
        for preset in &item.model_transformation_presets {
            let transforms: Vec<_> = preset
                .transformations
                .iter()
                .map(|t| Transformation {
                    name: t.name.clone(),
                    matrix: t
                        .matrix
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap(),
                })
                .collect();
            home.furniture[0].transformations.clone_from(&transforms);
            let transformed = project(&home);
            let asset = &transformed.assets[transformed.instances[0].asset_index];
            let reopened = DeformationDialogState::from_model(asset, &transforms).unwrap();
            assert_eq!(base.model.faces.len(), reopened.model.faces.len());
            for (before, after) in base.model.faces.iter().zip(&reopened.model.faces) {
                for (a, b) in before.vertices.iter().zip(after.vertices) {
                    assert!(
                        a.distance(b) < 0.00001,
                        "{}: inverse joint hierarchy drift",
                        preset.name
                    );
                }
            }
            assert!(
                asset.bounds != original.assets[0].bounds,
                "{} must alter geometry",
                preset.name
            );
        }
    }

    #[test]
    fn opening_preview_obeys_material_visibility_and_restores_default_paint() {
        let mut dialog = window_fixture();
        let name = dialog
            .model
            .faces
            .iter()
            .find(|face| face.window_pane)
            .unwrap()
            .material_name
            .clone();
        dialog.configure_appearance(
            None,
            None,
            &[HomeMaterial {
                name,
                key: None,
                color: Some(0),
                texture: None,
                shininess: None,
            }],
            &[],
        );
        assert!(
            dialog
                .model
                .faces
                .iter()
                .filter(|face| face.window_pane)
                .all(|face| face.color.a() == 0)
        );
        dialog.configure_appearance(Some(0xffff0000), None, &[], &[]);
        assert!(
            dialog
                .model
                .faces
                .iter()
                .filter(|face| face.window_pane)
                .all(|face| face.color == face.default_color)
        );
        assert!(
            dialog
                .model
                .faces
                .iter()
                .filter(|face| !face.window_pane)
                .all(|face| face.color.r() == 255 && face.color.g() == 0)
        );
        dialog.configure_appearance(None, None, &[], &[]);
        assert!(
            dialog
                .model
                .faces
                .iter()
                .all(|face| face.color == face.default_color)
        );
    }

    #[test]
    fn material_gloss_changes_preview_highlights_and_restores_defaults() {
        let mut dialog = window_fixture();
        let original = dialog
            .model
            .faces
            .iter()
            .find(|face| !face.window_pane)
            .unwrap()
            .clone();
        let material = |gloss| HomeMaterial {
            name: original.material_name.clone(),
            key: None,
            color: Some(0xff202020),
            texture: None,
            shininess: Some(gloss),
        };
        let normal = (Vec3::new(-1.732, 0.8, 1.0).normalize() + Vec3::Z).normalize();
        dialog.configure_appearance(None, None, &[material(0.0)], &[]);
        let matte = lit_material_color(
            dialog
                .model
                .faces
                .iter()
                .find(|face| !face.window_pane)
                .unwrap(),
            normal,
            Vec3::Z,
        );
        dialog.configure_appearance(None, None, &[material(1.0)], &[]);
        let shiny = lit_material_color(
            dialog
                .model
                .faces
                .iter()
                .find(|face| !face.window_pane)
                .unwrap(),
            normal,
            Vec3::Z,
        );
        assert!(shiny.r() > matte.r() + 100);
        assert_eq!(shiny.a(), matte.a());
        dialog.configure_appearance(None, None, &[], &[]);
        let restored = dialog
            .model
            .faces
            .iter()
            .find(|face| !face.window_pane)
            .unwrap();
        assert_eq!(restored.specular, original.default_specular);
        assert_eq!(restored.shininess, original.default_shininess);
    }

    #[test]
    fn a_complete_leaf_drag_in_one_frame_updates_its_transform() {
        let mut dialog = window_fixture();
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0)));
        let _ = ctx.run_ui(input.clone(), |ui| {
            dialog
                .model
                .viewport(ui, &mut 0.0, &mut 0.0, &mut TextureImageCache::default());
        });
        let start = pos2(150.0, 320.0);
        let end = pos2(230.0, 260.0);
        input.events = vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            egui::Event::PointerMoved(end),
            egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx.run_ui(input, |ui| {
            dialog
                .model
                .viewport(ui, &mut 0.0, &mut 0.0, &mut TextureImageCache::default());
        });
        assert_eq!(dialog.transformations().len(), 1);
    }

    #[test]
    fn alt_background_drag_zooms_with_java_limits_without_rotating_or_deforming() {
        let mut dialog = window_fixture();
        let ctx = egui::Context::default();
        let mut yaw = 0.0;
        let mut pitch = 0.0;
        let mut textures = TextureImageCache::default();
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0)));
        let _ = ctx.run_ui(input.clone(), |ui| {
            dialog
                .model
                .viewport(ui, &mut yaw, &mut pitch, &mut textures);
        });
        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        // The left margin is outside the model, so the gesture must affect
        // the camera even while deformable joints are available.
        for (start, end, expected_scale) in [
            (
                pos2(30.0, 100.0),
                pos2(30.0, 110.0),
                1.0_f32 * 0.2_f32.exp(),
            ),
            (pos2(30.0, 100.0), pos2(30.0, 300.0), 1.3),
            (pos2(30.0, 300.0), pos2(30.0, 30.0), 0.5),
        ] {
            input.events = vec![
                egui::Event::ModifiersChanged(alt),
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: alt,
                },
                egui::Event::PointerMoved(end),
                egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: alt,
                },
            ];
            let _ = ctx.run_ui(input.clone(), |ui| {
                dialog
                    .model
                    .viewport(ui, &mut yaw, &mut pitch, &mut textures);
            });
            assert!((dialog.model.view_scale - expected_scale).abs() < 0.00001);
            assert_eq!((yaw, pitch), (0.0, 0.0));
            assert!(dialog.transformations().is_empty());
        }
    }

    #[test]
    fn rail_drag_uses_full_distance_and_horizontal_sign_without_camera_scaling() {
        let mut dialog = window_fixture();
        let model = &mut dialog.model;
        model.joints[0].sliding = true;
        model.joints[0].reference_size = Vec3::new(100.0, 1.0, 1.0);
        model.shape_scale = Vec3::splat(2.0);
        let camera = Camera {
            center: Pos2::ZERO,
            pitch: 0.0,
            yaw: 0.0,
            view_scale: 1.3,
        };
        model.drag_joint(0, &camera, pos2(100.0, 100.0), pos2(103.0, 104.0));
        let translation = transform_matrix(&model.current[0]).transform_point3(Vec3::ZERO);
        assert!(translation.distance(Vec3::new(2.5, 0.0, 0.0)) < 0.00001);

        model.current.clear();
        model.drag_joint(
            0,
            &Camera {
                view_scale: 0.5,
                ..camera
            },
            pos2(100.0, 100.0),
            pos2(97.0, 104.0),
        );
        let translation = transform_matrix(&model.current[0]).transform_point3(Vec3::ZERO);
        assert!(translation.distance(Vec3::new(-2.5, 0.0, 0.0)) < 0.00001);

        model.current.clear();
        model.drag_joint(0, &camera, pos2(100.0, 100.0), pos2(100.0, 104.0));
        assert_eq!(transform_matrix(&model.current[0]), Mat4::IDENTITY);
    }

    #[test]
    fn rail_drag_converts_furniture_distance_back_to_rotated_model_coordinates() {
        let mut dialog = window_fixture();
        let model = &mut dialog.model;
        model.joints[0].sliding = true;
        model.joints[0].reference_size = Vec3::new(100.0, 1.0, 1.0);
        model.rotation = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        model.shape_scale = Vec3::new(2.0, 4.0, 1.0);
        let camera = Camera {
            center: Pos2::ZERO,
            pitch: 0.0,
            yaw: 0.0,
            view_scale: 1.0,
        };
        model.drag_joint(0, &camera, pos2(100.0, 100.0), pos2(103.0, 104.0));
        let translation = transform_matrix(&model.current[0]).transform_point3(Vec3::ZERO);
        assert!(translation.distance(Vec3::new(1.25, 0.0, 0.0)) < 0.00001);

        model.current.clear();
        model.rotation = Mat4::IDENTITY;
        model.shape_scale = Vec3::ONE;
        model.drag_joint(
            0,
            &Camera {
                yaw: std::f32::consts::PI,
                ..camera
            },
            pos2(100.0, 100.0),
            pos2(103.0, 104.0),
        );
        let translation = transform_matrix(&model.current[0]).transform_point3(Vec3::ZERO);
        assert!(translation.distance(Vec3::new(-5.0, 0.0, 0.0)) < 0.00001);
    }

    #[test]
    fn real_window_has_two_independent_hinges_and_reset_clears_transformations() {
        let mut dialog = window_fixture();
        let model = &mut dialog.model;
        assert_eq!(model.joints.len(), 2);
        let center = model.joints[0].center;
        model.move_joint(0, 90.0);
        let transform = transform_matrix(&model.current[0]);
        assert!(transform.transform_point3(center).distance(center) < 0.0001);
        assert!(
            transform
                .transform_point3(center + Vec3::X)
                .distance(center + Vec3::X)
                > 1.0
        );
        assert_eq!(model.current[0].name, "sweethome3d_hinge_1");
        assert_eq!(model.current.len(), 1);
        let (_, size) = dialog.bounds_adjustment([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        assert!(size.z > 1.0, "opening the leaf increases model depth");
        assert!(dialog.has_changes());
        dialog.reset();
        assert!(dialog.transformations().is_empty());
        assert!(!dialog.has_changes());
    }
}
