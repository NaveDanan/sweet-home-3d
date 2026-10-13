//! UI-neutral state and the egui surface for Java's `HomeFurniturePanel`.
//!
//! A mixed value remains an explicit no-op until the user edits its control.
//! This is the important nullable-property contract of `HomeFurnitureController`:
//! pressing OK on a mixed selection must not accidentally replace unlike values.

use eframe::egui::{self, Align, Color32, Layout, Rect, Vec2};
use sh3d_command::{EditValue, FurnitureHorizontalRotation, FurnitureModification, FurniturePaint};
use sh3d_core::finishes::{self, Finish, FinishMaps, Surface};
use sh3d_core::{
    FurnitureKind, Home, HomeMaterial, HomePieceOfFurniture, HomeTexture, ObjectId, Sash,
};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::color_chooser::{self, ColorChooserAction, ColorChooserState};
use crate::dialog_theme as theme;
use crate::door_window_deformation::{DeformationAction, DeformationDialogState};
use crate::plan_dialog_localization::{
    HOME_FURNITURE_CONTROLLER, HOME_FURNITURE_PANEL, MODEL_MATERIALS_COMPONENT,
    PlanDialogLocalization, TEXTURE_CHOICE,
};
use crate::texture_images::TextureImageCache;

/// Java's `resources/furnitureOrientation.png`, the drawing that explains the
/// three rotation axes at the bottom of the orientation panel.
const FURNITURE_ORIENTATION_PNG: &[u8] = include_bytes!(
    "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/resources/furnitureOrientation.png"
);
const FURNITURE_ORIENTATION_ASPECT: f32 = 139.0 / 155.0;

const COLUMN_GAP: f32 = 4.0;
const LOCATION_COLUMN_WIDTH: f32 = 214.0;
const ORIENTATION_COLUMN_WIDTH: f32 = 184.0;
const SIZE_COLUMN_WIDTH: f32 = 196.0;
const PANEL_WIDTH: f32 =
    LOCATION_COLUMN_WIDTH + ORIENTATION_COLUMN_WIDTH + SIZE_COLUMN_WIDTH + COLUMN_GAP * 2.0;
const ACTION_BUTTON_WIDTH: f32 = 74.0;
const ORIENTATION_SPINNER_WIDTH: f32 = 90.0;
const ORIENTATION_IMAGE_WIDTH: f32 = 155.0;
const LOCATION_SPINNER_WIDTH: f32 = 106.0;
const SIZE_SPINNER_WIDTH: f32 = 101.0;
/// Width of the radio column of the color and texture panel, which Java lays
/// out as a two-column grid so the swatch buttons line up.
const PAINT_LABEL_WIDTH: f32 = 90.0;
/// Swatch shown for a texture whose image is not loaded in this dialog.
pub(crate) const TEXTURE_SWATCH_FALLBACK: Color32 = Color32::WHITE;
/// Java's texture chooser is a two-column dialog: a tall list on the left and
/// the chosen texture with its transform on the right.
const TEXTURE_LIST_WIDTH: f32 = 248.0;
const TEXTURE_LIST_HEIGHT: f32 = 340.0;
const TEXTURE_ROW_HEIGHT: f32 = 28.0;
const TEXTURE_SIDE_WIDTH: f32 = 170.0;
const TEXTURE_PREVIEW_SIZE: f32 = 130.0;
/// Edge of one texture tile at 100 % scale inside the chosen-texture preview.
const TEXTURE_PICKER_WIDTH: f32 = 436.0;

/// Size of Java's `ModelPreviewComponent` inside the materials dialog.
const MATERIALS_PREVIEW_SIZE: f32 = 250.0;
const MATERIALS_LIST_WIDTH: f32 = 86.0;
const MATERIALS_EDITOR_WIDTH: f32 = 180.0;
const MATERIAL_SWATCH_SIZE: f32 = 11.0;
const MATERIAL_EDITOR_SWATCH_WIDTH: f32 = 32.0;

/// One triangle of the model shown by the materials editor preview.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialPreviewTriangle {
    /// Model-space corners, already transformed to Java's world orientation.
    pub positions: [[f32; 3]; 3],
    pub normals: Option<[[f32; 3]; 3]>,
    /// Model texture coordinates for each corner.
    pub texture_coordinates: Option<[[f32; 2]; 3]>,
    /// Index into [`MaterialsPreviewModel::default_colors`] and the dialog's
    /// material list, which share the model's material slot order.
    pub material_slot: usize,
}

/// Lightweight copy of the selected piece's mesh, drawn by the materials editor
/// the way Java's `ModelPreviewComponent` does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MaterialsPreviewModel {
    pub triangles: Vec<MaterialPreviewTriangle>,
    /// Diffuse color of every material slot, in `0x00RRGGBB` form.
    pub default_colors: Vec<u32>,
    pub default_ambient: Vec<[f32; 3]>,
    pub default_specular: Vec<[f32; 3]>,
    /// Java material shininess, normalized from 0..128 to 0..1.
    pub default_shininess: Vec<f32>,
    pub default_textures: Vec<Option<HomeTexture>>,
}

impl MaterialsPreviewModel {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }
}

/// A stable colour derived from a texture name, so the swatch of the paint
/// panel differs per texture until the real thumbnail is available.
pub(crate) fn texture_swatch_color(texture: &HomeTexture) -> Color32 {
    if texture.name.is_empty() {
        return TEXTURE_SWATCH_FALLBACK;
    }
    let mut hash: u32 = 2_166_136_261;
    for byte in texture.name.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    let shade = |shift: u32| 110 + u8::try_from((hash >> shift) & 0x7f).unwrap_or(0);
    Color32::from_rgb(shade(0), shade(8), shade(16))
}

/// Vertical space [`theme::fieldset`] adds around its content: the leading gap,
/// the legend row and the frame padding.
const FIELDSET_CHROME: f32 = 29.0;

/// Colour a material slot is drawn with, or `None` when it is invisible.
///
/// The override being edited wins, then the model's own diffuse colour, which
/// is what Java's list renderer and preview component both fall back to.
fn material_display_color(
    dialog: &FurnitureMaterialsDialogState,
    slot: usize,
    images: &mut TextureImageCache,
    context: &egui::Context,
) -> Option<Color32> {
    let material = dialog.materials.get(slot);
    if let Some(material) = material {
        match material.color {
            Some(0) => return None,
            Some(color) => return Some(color32_from_java(color)),
            None => {}
        }
        if let Some(texture) = &material.texture {
            return Some(
                images
                    .average_color(context, &texture.image)
                    .unwrap_or_else(|| texture_swatch_color(texture)),
            );
        }
    }
    if let Some(texture) = dialog
        .preview
        .default_textures
        .get(slot)
        .and_then(Option::as_ref)
    {
        return Some(
            images
                .average_color(context, &texture.image)
                .unwrap_or_else(|| texture_swatch_color(texture)),
        );
    }
    dialog
        .preview
        .default_colors
        .get(slot)
        .map(|color| color32_from_java(color | 0xff_00_00_00))
}

/// Darkens or lightens a face colour by a flat-shading factor.
fn shade_color(color: Color32, factor: f32) -> Color32 {
    let channel = |value: u8| (f32::from(value) * factor).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(channel(color.r()), channel(color.g()), channel(color.b()))
}

fn shade_material_fragment(
    diffuse: Color32,
    ambient: [f32; 3],
    light: f32,
    specular_color: [f32; 3],
    specular: f32,
    texel: Option<Color32>,
) -> Color32 {
    let texture = texel.unwrap_or(Color32::WHITE).to_srgba_unmultiplied();
    let color = diffuse.to_srgba_unmultiplied();
    let channel = |index: usize| {
        let lit = (f32::from(color[index]) / 255.0 * light
            + ambient[index] * 0.2
            + specular_color[index] * specular)
            .clamp(0.0, 1.0);
        (lit * f32::from(texture[index])).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        channel(0),
        channel(1),
        channel(2),
        (u16::from(color[3]) * u16::from(texture[3]) / 255) as u8,
    )
}

/// Java shows the edited material for 100 ms, then a contrasting material for
/// 1000 ms. Its highlight is derived from the material, except for textures.
fn material_blink_color(base: Color32, textured: bool) -> Color32 {
    if !textured {
        if base.r().max(base.g()).max(base.b()) > 0x77 {
            return shade_color(shade_color(base, 0.7), 0.7);
        }
        if (u16::from(base.r()) + u16::from(base.g()) + u16::from(base.b())) / 3 > 0x0f {
            let brighter = |color: Color32| {
                let channel = |value: u8| {
                    if value == 0 {
                        0
                    } else {
                        (f32::from(value.max(3)) / 0.7).min(255.0) as u8
                    }
                };
                Color32::from_rgb(channel(color.r()), channel(color.g()), channel(color.b()))
            };
            return brighter(brighter(base));
        }
    }
    shade_color(Color32::from_rgb(0, 120, 215), 0.7)
}

/// Cache identity of the rasterized model preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MaterialsPreviewRasterKey {
    yaw: i32,
    pitch: i32,
    size: usize,
    /// Bit per material slot that the user set to `Invisible`.
    hidden: u64,
    triangles: usize,
}

/// A z-buffered rendering of the model, kept between frames so the pulsing
/// highlight only has to recolour it.
///
/// A depth buffer is what keeps coplanar and interpenetrating faces stable; a
/// painter's-algorithm sort produces stripes wherever two faces share a plane.
#[derive(Debug, Clone, Default)]
struct MaterialsPreviewRaster {
    key: MaterialsPreviewRasterKey,
    size: usize,
    /// Material slot covering each pixel, `u16::MAX` where the model is absent.
    slots: Vec<u16>,
    /// Interpolated diffuse illumination from Java's fixed preview lights.
    shade: Vec<f32>,
    specular_cosines: Vec<[f32; 4]>,
    /// Interpolated model texture coordinate of the winning fragment.
    texture_coordinates: Vec<[f32; 2]>,
    texture_derivatives: Vec<[[f32; 2]; 2]>,
    generated_texture_coordinates: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterialsPreviewTextureKey {
    raster: MaterialsPreviewRasterKey,
    palette: Vec<(Color32, bool)>,
    textures: Vec<Option<MaterialTextureKey>>,
    shininess: Vec<u32>,
    blinking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterialTextureKey {
    locator: String,
    x_offset: u32,
    y_offset: u32,
    angle: u32,
    scale: u32,
    loaded: bool,
}

/// Resolution multiplier of the offscreen render, which supersamples the
/// silhouette so the preview is as smooth as Java's antialiased canvas.
const MATERIALS_PREVIEW_SUPERSAMPLE: usize = 2;
const MATERIAL_PULSE_REPAINT_INTERVAL: Duration = Duration::from_millis(50);

struct MaterialsRasterJob {
    key: MaterialsPreviewRasterKey,
    receiver: mpsc::Receiver<MaterialsPreviewRaster>,
}

fn ensure_materials_raster(
    dialog: &mut FurnitureMaterialsDialogState,
    requested: MaterialsPreviewRasterKey,
    context: &egui::Context,
) {
    if let Some(job) = dialog.raster_job.as_ref() {
        let job_key = job.key.clone();
        match job.receiver.try_recv() {
            Ok(raster) => {
                debug_assert_eq!(raster.key, job_key);
                dialog.raster_job = None;
                if raster.key == requested {
                    dialog.raster = raster;
                }
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => dialog.raster_job = None,
        }
    }
    if dialog.raster.key == requested || dialog.raster_job.is_some() {
        return;
    }

    let preview = Arc::clone(&dialog.preview);
    let worker_key = requested.clone();
    let repaint = context.clone();
    let (sender, receiver) = mpsc::sync_channel(1);
    match thread::Builder::new()
        .name("sh3d-materials-preview".to_owned())
        .spawn(move || {
            let raster = rasterize_materials_preview(&preview, worker_key);
            let _ = sender.send(raster);
            repaint.request_repaint();
        }) {
        Ok(_) => {
            dialog.raster_job = Some(MaterialsRasterJob {
                key: requested,
                receiver,
            });
        }
        Err(_) => {
            dialog.raster = rasterize_materials_preview(&dialog.preview, requested);
        }
    }
}

fn rasterize_materials_preview(
    preview: &MaterialsPreviewModel,
    key: MaterialsPreviewRasterKey,
) -> MaterialsPreviewRaster {
    let size = key.size.max(1);
    let mut slots = vec![u16::MAX; size * size];
    let mut shade = vec![0.0; size * size];
    let mut specular_cosines = vec![[0.0; 4]; size * size];
    let mut texture_coordinates = vec![[0.0; 2]; size * size];
    let mut texture_derivatives = vec![[[0.0; 2]; 2]; size * size];
    let mut generated_texture_coordinates = vec![false; size * size];
    let mut depth = vec![f32::NEG_INFINITY; size * size];

    let yaw = key.yaw as f32 / 1024.0;
    let pitch = key.pitch as f32 / 1024.0;
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    // Java's world is Y up with Z pointing south, so the camera orbits around
    // Y and then tilts around the resulting X axis.
    let view = |point: [f32; 3]| {
        let forward = -point[0] * sin_yaw + point[2] * cos_yaw;
        [
            point[0] * cos_yaw + point[2] * sin_yaw,
            point[1] * cos_pitch + forward * sin_pitch,
            -point[1] * sin_pitch + forward * cos_pitch,
        ]
    };
    let hidden = |slot: usize| slot < 64 && key.hidden & (1 << slot) != 0;

    let mut minimum = [f32::INFINITY; 3];
    let mut maximum = [f32::NEG_INFINITY; 3];
    for triangle in &preview.triangles {
        for position in triangle.positions {
            for axis in 0..3 {
                minimum[axis] = minimum[axis].min(position[axis]);
                maximum[axis] = maximum[axis].max(position[axis]);
            }
        }
    }
    if !minimum[0].is_finite() {
        return MaterialsPreviewRaster {
            key,
            size,
            slots,
            shade,
            specular_cosines,
            texture_coordinates,
            texture_derivatives,
            generated_texture_coordinates,
        };
    }
    let extent = (maximum[0] - minimum[0])
        .max(maximum[1] - minimum[1])
        .max(maximum[2] - minimum[2])
        .max(f32::EPSILON);
    // ModelPreviewComponent normalizes the largest dimension to 1.8 units
    // and views it at distance 1.4 / tan(PI/8), with a 45 degree field of view.
    let scale = size as f32 * (1.8 / 2.8) / extent;
    let perspective_distance = (1.4 / (std::f32::consts::PI / 8.0).tan()) * extent / 1.8;
    let centre = size as f32 * 0.5;
    let offset = [
        (minimum[0] + maximum[0]) * 0.5,
        (minimum[1] + maximum[1]) * 0.5,
        (minimum[2] + maximum[2]) * 0.5,
    ];

    for triangle in &preview.triangles {
        if hidden(triangle.material_slot) {
            continue;
        }
        let viewed = triangle.positions.map(|point| {
            view([
                point[0] - offset[0],
                point[1] - offset[1],
                point[2] - offset[2],
            ])
        });
        let positions = triangle.positions.map(glam::Vec3::from_array);
        let face_normal = (positions[1] - positions[0])
            .cross(positions[2] - positions[0])
            .normalize_or_zero();
        let normals = triangle
            .normals
            .map(|normals| normals.map(|normal| glam::Vec3::from_array(normal).normalize_or_zero()))
            .unwrap_or([face_normal; 3]);
        // Java's lights stay in model space when the camera orbits.
        let illumination = normals.map(crate::door_window_deformation::preview_diffuse_light);
        let eye = glam::Vec3::new(-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch);
        let specular = normals.map(|normal| {
            [
                glam::vec3(-1.732, 0.8, 1.0),
                glam::vec3(1.732, 0.8, 1.0),
                glam::vec3(0.0, 0.8, -1.0),
                -glam::Vec3::Y,
            ]
            .map(|direction| {
                let direction = direction.normalize();
                if normal.dot(direction) > 0.0 {
                    normal.dot((direction + eye).normalize()).max(0.0)
                } else {
                    0.0
                }
            })
        });

        let screen = viewed.map(|point| {
            let perspective = perspective_distance
                / (perspective_distance - point[2]).max(perspective_distance * 0.01);
            [
                centre + point[0] * scale * perspective,
                centre - point[1] * scale * perspective,
                point[2],
            ]
        });
        let area = (screen[1][0] - screen[0][0]) * (screen[2][1] - screen[0][1])
            - (screen[2][0] - screen[0][0]) * (screen[1][1] - screen[0][1]);
        if area.abs() < 1e-6 {
            continue;
        }
        let min_x = screen
            .iter()
            .map(|point| point[0])
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0) as usize;
        let max_x = screen
            .iter()
            .map(|point| point[0])
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(size as f32 - 1.0);
        let min_y = screen
            .iter()
            .map(|point| point[1])
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0) as usize;
        let max_y = screen
            .iter()
            .map(|point| point[1])
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(size as f32 - 1.0);
        if max_x < 0.0 || max_y < 0.0 {
            continue;
        }
        let (max_x, max_y) = (max_x as usize, max_y as usize);
        let coordinates = triangle.texture_coordinates.unwrap_or_else(|| {
            triangle
                .positions
                .map(|point| [point[0], point[1] - point[2]])
        });
        let weight_derivatives = [
            [
                (screen[1][1] - screen[2][1]) / area,
                (screen[2][1] - screen[0][1]) / area,
            ],
            [
                (screen[2][0] - screen[1][0]) / area,
                (screen[0][0] - screen[2][0]) / area,
            ],
        ];

        for y in min_y..=max_y {
            let sample_y = y as f32 + 0.5;
            for x in min_x..=max_x {
                let sample_x = x as f32 + 0.5;
                // Barycentric coordinates normalized by the signed area, so
                // both windings land inside the 0..=1 range.
                let weight_0 = ((screen[1][0] - sample_x) * (screen[2][1] - sample_y)
                    - (screen[2][0] - sample_x) * (screen[1][1] - sample_y))
                    / area;
                let weight_1 = ((screen[2][0] - sample_x) * (screen[0][1] - sample_y)
                    - (screen[0][0] - sample_x) * (screen[2][1] - sample_y))
                    / area;
                let weight_2 = 1.0 - weight_0 - weight_1;
                if weight_0 < 0.0 || weight_1 < 0.0 || weight_2 < 0.0 {
                    continue;
                }
                let weights = [weight_0, weight_1, weight_2];
                let perspective_weights = std::array::from_fn::<_, 3, _>(|corner| {
                    weights[corner] / (perspective_distance - viewed[corner][2])
                });
                let weight_sum: f32 = perspective_weights.iter().sum();
                let [weight_0, weight_1, weight_2] =
                    perspective_weights.map(|weight| weight / weight_sum);
                let fragment_depth = perspective_distance - weight_sum.recip();
                let index = y * size + x;
                if fragment_depth > depth[index] {
                    depth[index] = fragment_depth;
                    slots[index] = u16::try_from(triangle.material_slot).unwrap_or(u16::MAX - 1);
                    shade[index] = weight_0 * illumination[0]
                        + weight_1 * illumination[1]
                        + weight_2 * illumination[2];
                    specular_cosines[index] = std::array::from_fn(|light| {
                        weight_0 * specular[0][light]
                            + weight_1 * specular[1][light]
                            + weight_2 * specular[2][light]
                    });
                    generated_texture_coordinates[index] = triangle.texture_coordinates.is_none();
                    texture_coordinates[index] = [
                        weight_0 * coordinates[0][0]
                            + weight_1 * coordinates[1][0]
                            + weight_2 * coordinates[2][0],
                        weight_0 * coordinates[0][1]
                            + weight_1 * coordinates[1][1]
                            + weight_2 * coordinates[2][1],
                    ];
                    texture_derivatives[index] = weight_derivatives.map(|[a, b]| {
                        let delta = [a, b, -a - b];
                        let adjacent = std::array::from_fn::<_, 3, _>(|corner| {
                            (weights[corner] + delta[corner])
                                / (perspective_distance - viewed[corner][2])
                        });
                        let sum: f32 = adjacent.iter().sum();
                        std::array::from_fn(|axis| {
                            (0..3)
                                .map(|corner| adjacent[corner] * coordinates[corner][axis])
                                .sum::<f32>()
                                / sum
                                - texture_coordinates[index][axis]
                        })
                    });
                }
            }
        }
    }

    MaterialsPreviewRaster {
        key,
        size,
        slots,
        shade,
        specular_cosines,
        texture_coordinates,
        texture_derivatives,
        generated_texture_coordinates,
    }
}

#[cfg(test)]
fn sample_material_texture(
    image: &egui::ColorImage,
    texture: &HomeTexture,
    coordinate: [f32; 2],
) -> Color32 {
    sample_material_texture_scaled(image, texture, coordinate, false)
}

fn sample_material_texture_scaled(
    image: &egui::ColorImage,
    texture: &HomeTexture,
    coordinate: [f32; 2],
    generated: bool,
) -> Color32 {
    let scale = texture.scale.abs().max(f32::EPSILON);
    let width = if generated {
        if texture.width > 0.0 {
            texture.width
        } else {
            100.0
        }
    } else {
        1.0
    };
    let height = if generated {
        if texture.height > 0.0 {
            texture.height
        } else {
            100.0
        }
    } else {
        1.0
    };
    let translated = [
        coordinate[0] - texture.x_offset * scale * width,
        coordinate[1] - texture.y_offset * scale * height,
    ];
    let (sin, cos) = texture.angle.sin_cos();
    let u = (translated[0] * cos - translated[1] * sin) / (scale * width);
    let v = (translated[0] * sin + translated[1] * cos) / (scale * height);
    // Java's texture filter interpolates around texel centres and repeats at
    // both edges. Nearest sampling makes the fabric shimmer when orbiting.
    let x = u.rem_euclid(1.0) * image.size[0] as f32 - 0.5;
    let y = (1.0 - v).rem_euclid(1.0) * image.size[1] as f32 - 0.5;
    let sample = |dx: i32, dy: i32| {
        let column = (x.floor() as i32 + dx).rem_euclid(image.size[0] as i32) as usize;
        let row = (y.floor() as i32 + dy).rem_euclid(image.size[1] as i32) as usize;
        image.pixels[row * image.size[0] + column].to_srgba_unmultiplied()
    };
    let [a, b, c, d] = [sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)];
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let channel = |i: usize| {
        ((f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx) * (1.0 - fy)
            + (f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx) * fy)
            .round() as u8
    };
    Color32::from_rgba_unmultiplied(channel(0), channel(1), channel(2), channel(3))
}

fn sample_material_texture_filtered(
    levels: &[Arc<egui::ColorImage>],
    texture: &HomeTexture,
    coordinate: [f32; 2],
    derivatives: [[f32; 2]; 2],
    generated: bool,
) -> Color32 {
    let dimensions = if generated {
        [texture.width, texture.height].map(|edge| if edge > 0.0 { edge } else { 100.0 })
    } else {
        [1.0; 2]
    };
    let scale = texture.scale.abs().max(f32::EPSILON);
    let (sin, cos) = texture.angle.sin_cos();
    let footprint = derivatives.map(|[u, v]| {
        let x = (u * cos - v * sin) / (scale * dimensions[0]) * levels[0].size[0] as f32;
        let y = (u * sin + v * cos) / (scale * dimensions[1]) * levels[0].size[1] as f32;
        x.hypot(y)
    });
    let lod = footprint[0]
        .max(footprint[1])
        .max(1.0)
        .log2()
        .clamp(0.0, (levels.len() - 1) as f32);
    let low = lod.floor() as usize;
    let high = (low + 1).min(levels.len() - 1);
    let a = sample_material_texture_scaled(&levels[low], texture, coordinate, generated);
    let b = sample_material_texture_scaled(&levels[high], texture, coordinate, generated);
    let blend = lod.fract();
    let channels = std::array::from_fn::<_, 4, _>(|i| {
        (f32::from(a.to_array()[i]) * (1.0 - blend) + f32::from(b.to_array()[i]) * blend).round()
            as u8
    });
    Color32::from_rgba_premultiplied(channels[0], channels[1], channels[2], channels[3])
}

/// Draws Java's `ModelPreviewComponent`: the model shaded with the materials
/// being edited, orbited by dragging and clicked to pick a material.
fn show_materials_preview(
    ui: &mut egui::Ui,
    dialog: &mut FurnitureMaterialsDialogState,
    images: &mut TextureImageCache,
) {
    let (rect, response) = theme::viewport_frame(
        ui,
        Vec2::splat(MATERIALS_PREVIEW_SIZE),
        egui::Sense::click_and_drag(),
    );
    for event in ui.input(|input| input.events.clone()) {
        match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } if rect.contains(pos) => dialog.previous_pointer = Some(pos),
            egui::Event::PointerMoved(pos) => {
                if let Some(previous) = dialog.previous_pointer {
                    let delta = pos - previous;
                    dialog.preview_yaw += delta.x * 0.02;
                    dialog.preview_pitch = (dialog.preview_pitch - delta.y * 0.02)
                        .clamp(-std::f32::consts::FRAC_PI_4, 0.0);
                    dialog.previous_pointer = Some(pos);
                }
            }
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => dialog.previous_pointer = None,
            _ => {}
        }
    }
    if dialog.preview.triangles.is_empty() {
        return;
    }

    let mut hidden = 0u64;
    for (slot, material) in dialog.materials.iter().enumerate().take(64) {
        if material.color == Some(0) {
            hidden |= 1 << slot;
        }
    }
    let inner = rect.shrink(2.0);
    let key = MaterialsPreviewRasterKey {
        yaw: (dialog.preview_yaw * 1024.0) as i32,
        pitch: (dialog.preview_pitch * 1024.0) as i32,
        size: (inner.width().max(1.0) as usize) * MATERIALS_PREVIEW_SUPERSAMPLE,
        hidden,
        triangles: dialog.preview.triangles.len(),
    };
    ensure_materials_raster(dialog, key, ui.ctx());
    if dialog.raster.size == 0 {
        return;
    }

    let time = ui.input(|input| input.time);
    if dialog.blink_selection != dialog.selected || dialog.blink_started.is_none() {
        dialog.blink_selection = dialog.selected;
        dialog.blink_started = Some(time);
    }
    let blinking = dialog.materials.len() > 1
        && (time - dialog.blink_started.unwrap_or(time)).rem_euclid(1.1) >= 0.1;
    ui.ctx()
        .request_repaint_after(MATERIAL_PULSE_REPAINT_INTERVAL);

    let slot_count = dialog
        .raster
        .slots
        .iter()
        .filter(|slot| **slot != u16::MAX)
        .fold(0usize, |highest, slot| highest.max(*slot as usize + 1));
    let palette = (0..slot_count)
        .map(|slot| {
            let base =
                material_display_color(dialog, slot, images, ui.ctx()).unwrap_or(Color32::GRAY);
            (base, dialog.selected_slots.contains(&slot))
        })
        .collect::<Vec<_>>();
    let material_textures = (0..slot_count)
        .map(|slot| {
            let texture = dialog.materials.get(slot).and_then(|material| {
                material.texture.as_ref().or_else(|| {
                    material
                        .color
                        .is_none()
                        .then(|| {
                            dialog
                                .preview
                                .default_textures
                                .get(slot)
                                .and_then(Option::as_ref)
                        })
                        .flatten()
                })
            });
            texture.map(|texture| (texture, images.mipmaps(ui.ctx(), &texture.image)))
        })
        .collect::<Vec<_>>();
    let texture_keys = material_textures
        .iter()
        .map(|entry| {
            entry.as_ref().map(|(texture, image)| MaterialTextureKey {
                locator: texture.image.0.clone(),
                x_offset: texture.x_offset.to_bits(),
                y_offset: texture.y_offset.to_bits(),
                angle: texture.angle.to_bits(),
                scale: texture.scale.to_bits(),
                loaded: image.is_some(),
            })
        })
        .collect::<Vec<_>>();

    let size = dialog.raster.size;
    let shininess = (0..slot_count)
        .map(|slot| {
            dialog
                .materials
                .get(slot)
                .and_then(|material| material.shininess)
                .or_else(|| dialog.preview.default_shininess.get(slot).copied())
                .unwrap_or(0.0)
        })
        .collect::<Vec<_>>();
    let texture_key = MaterialsPreviewTextureKey {
        raster: dialog.raster.key.clone(),
        palette: palette.clone(),
        textures: texture_keys,
        shininess: shininess.iter().map(|value| value.to_bits()).collect(),
        blinking,
    };
    if dialog.texture_key.as_ref() != Some(&texture_key) {
        let mut image = egui::ColorImage::filled([size, size], Color32::TRANSPARENT);
        for (index, slot) in dialog.raster.slots.iter().enumerate() {
            let Some((base, selected)) = palette.get(*slot as usize) else {
                continue;
            };
            let texel = material_textures
                .get(*slot as usize)
                .and_then(Option::as_ref)
                .and_then(|(texture, image)| {
                    image.as_ref().map(|image| {
                        sample_material_texture_filtered(
                            image,
                            texture,
                            dialog.raster.texture_coordinates[index],
                            dialog.raster.texture_derivatives[index],
                            dialog.raster.generated_texture_coordinates[index],
                        )
                    })
                });
            let slot = *slot as usize;
            let material = dialog.materials.get(slot);
            let gloss = shininess[slot].clamp(0.0, 1.0);
            let color_override = if *selected && blinking {
                Some(material_blink_color(
                    *base,
                    material_textures.get(slot).is_some_and(Option::is_some),
                ))
            } else {
                material
                    .and_then(|material| material.color)
                    .map(color32_from_java)
            };
            let texture_override = material.is_some_and(|material| material.texture.is_some());
            let diffuse = color_override.unwrap_or_else(|| {
                if texture_override {
                    Color32::WHITE
                } else {
                    dialog
                        .preview
                        .default_colors
                        .get(slot)
                        .map_or(*base, |color| color32_from_java(color | 0xff000000))
                }
            });
            let ambient = color_override
                .map(|color| {
                    [color.r(), color.g(), color.b()].map(|value| f32::from(value) / 255.0)
                })
                .unwrap_or_else(|| {
                    if texture_override {
                        [0.2; 3]
                    } else {
                        dialog
                            .preview
                            .default_ambient
                            .get(slot)
                            .copied()
                            .unwrap_or([0.2; 3])
                    }
                });
            let specular_color = if color_override.is_some()
                || texture_override
                || material.is_some_and(|material| material.shininess.is_some())
            {
                [gloss; 3]
            } else {
                dialog
                    .preview
                    .default_specular
                    .get(slot)
                    .copied()
                    .unwrap_or([0.0; 3])
            };
            let specular: f32 = dialog.raster.specular_cosines[index]
                .iter()
                .zip([0.9, 0.9, 0.9, 0.66])
                .map(|(cosine, intensity)| intensity * cosine.powf((gloss * 128.0).max(1.0)))
                .sum();
            image.pixels[index] = shade_material_fragment(
                diffuse,
                ambient,
                dialog.raster.shade[index],
                specular_color,
                specular,
                if color_override.is_some() {
                    None
                } else {
                    texel
                },
            );
        }
        if let Some(texture) = dialog.texture.as_mut() {
            texture.set(image, TEXTURE_OPTIONS);
        } else {
            dialog.texture = Some(ui.ctx().load_texture(
                "sh3d_materials_preview",
                image,
                TEXTURE_OPTIONS,
            ));
        }
        dialog.texture_key = Some(texture_key);
    }
    if let Some(texture) = dialog.texture.as_ref() {
        ui.painter_at(rect).image(
            texture.id(),
            inner,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let column = (pointer.x - inner.left()) / inner.width() * size as f32;
        let row = (pointer.y - inner.top()) / inner.height() * size as f32;
        if column >= 0.0 && row >= 0.0 && (column as usize) < size && (row as usize) < size {
            let slot = dialog.raster.slots[row as usize * size + column as usize];
            if (slot as usize) < dialog.materials.len() {
                dialog.select_material(slot as usize, ui.input(|input| input.modifiers));
            }
        }
    }
}

const TEXTURE_OPTIONS: egui::TextureOptions = egui::TextureOptions::LINEAR;

/// Java's `JList` of model materials: a bordered, scrollable list whose rows
/// carry the colour or texture icon of each material.
fn show_materials_list(
    ui: &mut egui::Ui,
    dialog: &mut FurnitureMaterialsDialogState,
    images: &mut TextureImageCache,
) {
    let list_id = ui.id().with("materials_selection");
    if ui.memory(|memory| memory.has_focus(list_id)) && !dialog.materials.is_empty() {
        // A complete key chord can arrive between frames. Its modifier keys
        // may already be released in InputState, so use the key event itself.
        let (modifiers, up, down, home, end, all) = ui.input(|input| {
            input
                .events
                .iter()
                .find_map(|event| {
                    let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    else {
                        return None;
                    };
                    let all = *key == egui::Key::A && (modifiers.command || modifiers.ctrl);
                    if all
                        || matches!(
                            key,
                            egui::Key::ArrowUp
                                | egui::Key::ArrowDown
                                | egui::Key::Home
                                | egui::Key::End
                        )
                    {
                        Some((
                            *modifiers,
                            *key == egui::Key::ArrowUp,
                            *key == egui::Key::ArrowDown,
                            *key == egui::Key::Home,
                            *key == egui::Key::End,
                            all,
                        ))
                    } else {
                        None
                    }
                })
                .unwrap_or_default()
        });
        if all {
            dialog.selected_slots = (0..dialog.materials.len()).collect();
            dialog.selected = 0;
            dialog.refresh_material_editor();
            dialog.blink_started = None;
        } else if up || down || home || end {
            let current = dialog.selection_lead.min(dialog.materials.len() - 1);
            let index = if home {
                0
            } else if end {
                dialog.materials.len() - 1
            } else if up {
                current.saturating_sub(1)
            } else {
                (current + 1).min(dialog.materials.len() - 1)
            };
            dialog.select_material(index, modifiers);
        }
    }
    let frame = egui::Frame::new()
        .fill(theme::palette().field_background)
        .stroke(egui::Stroke::new(1.0, theme::palette().field_border))
        .inner_margin(egui::Margin::same(1));
    let mut clicked_row = false;
    let frame_response = frame.show(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(MATERIALS_PREVIEW_SIZE - 2.0)
            .min_scrolled_height(MATERIALS_PREVIEW_SIZE - 2.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_height(MATERIALS_PREVIEW_SIZE - 2.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for index in 0..dialog.materials.len() {
                    let color = material_display_color(dialog, index, images, ui.ctx());
                    let selected = dialog.selected_slots.contains(&index);
                    let name = dialog.materials[index].name.clone();
                    let material = &dialog.materials[index];
                    let texture = material.texture.as_ref().or_else(|| {
                        material
                            .color
                            .is_none()
                            .then(|| {
                                dialog
                                    .preview
                                    .default_textures
                                    .get(index)
                                    .and_then(Option::as_ref)
                            })
                            .flatten()
                    });
                    let texture_id = texture
                        .and_then(|texture| images.material_thumbnail(ui.ctx(), &texture.image))
                        .map(egui::TextureHandle::id);
                    let focused = ui.memory(|memory| memory.has_focus(list_id));
                    if material_list_row(
                        ui,
                        &name,
                        color,
                        texture_id,
                        selected && focused && index == dialog.selection_lead,
                    )
                    .clicked()
                    {
                        dialog.select_material(index, ui.input(|input| input.modifiers));
                        clicked_row = true;
                    }
                }
            });
    });
    ui.interact(
        frame_response.response.rect,
        list_id,
        egui::Sense::focusable_noninteractive(),
    );
    ui.memory_mut(|memory| {
        if clicked_row {
            memory.request_focus(list_id);
        }
        memory.set_focus_lock_filter(
            list_id,
            egui::EventFilter {
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    if ui.memory(|memory| memory.has_focus(list_id)) {
        ui.painter().rect_stroke(
            frame_response.response.rect,
            0.0,
            egui::Stroke::new(2.0, theme::palette().field_focus_border),
            egui::StrokeKind::Inside,
        );
    }
}

fn material_list_row(
    ui: &mut egui::Ui,
    name: &str,
    color: Option<Color32>,
    texture: Option<egui::TextureId>,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 19.0), egui::Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_stroke(
            rect,
            3.0,
            egui::Stroke::new(2.0, theme::palette().field_focus_border),
            egui::StrokeKind::Inside,
        );
    }
    let foreground = theme::palette().text;
    let swatch = egui::Rect::from_min_size(
        egui::Pos2::new(
            rect.left() + 4.0,
            rect.center().y - MATERIAL_SWATCH_SIZE * 0.5,
        ),
        Vec2::splat(MATERIAL_SWATCH_SIZE),
    );
    if let Some(texture) = texture {
        painter.image(
            texture,
            swatch,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if let Some(color) = color {
        painter.rect_filled(swatch.shrink(1.0), 0.0, color);
    }
    if texture.is_none() {
        painter.rect_stroke(
            swatch,
            0.0,
            egui::Stroke::new(1.0, foreground),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        egui::Pos2::new(swatch.right() + 5.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(theme::FONT_SIZE),
        foreground,
    );
    response
}

/// What the user pressed on a `radio button + swatch` row of the material
/// editor. Java selects the mode from the radio and opens the chooser from the
/// button, so the two are reported separately.
#[derive(Debug, Clone, Copy, Default)]
struct MaterialRowClicks {
    radio: bool,
    editor: bool,
}

fn material_row(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    editor: impl FnOnce(&mut egui::Ui) -> bool,
) -> MaterialRowClicks {
    let mut clicks = MaterialRowClicks::default();
    ui.horizontal(|ui| {
        let radio = theme::radio(ui, selected, label);
        clicks.radio = radio.clicked();
        ui.add_space((110.0 - radio.rect.width() - ui.spacing().item_spacing.x).max(0.0));
        clicks.editor = editor(ui);
    });
    clicks
}

/// Lays `add_contents` out in a fixed-width column and reports its height, so
/// the caller can stretch the neighbouring row-spanning panel to match.
fn column<R>(ui: &mut egui::Ui, width: f32, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        add_contents(ui)
    })
    .inner
}

/// A [`theme::fieldset`] that fills at least `min_content_height` and reports
/// the height its content actually needed.
///
/// Java's grid gives every cell of a row the same height; egui only knows those
/// heights once the row is laid out, so the measurement is fed back on the next
/// frame.
fn grid_fieldset(
    ui: &mut egui::Ui,
    legend: &str,
    min_content_height: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> f32 {
    grid_fieldset_width(ui, legend, min_content_height, 182.0, 0.0, add_contents)
}

fn grid_fieldset_width(
    ui: &mut egui::Ui,
    legend: &str,
    min_content_height: f32,
    content_width: f32,
    trailing_space: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> f32 {
    let mut used = 0.0;
    furniture_fieldset_insets(ui, legend, 10, 3, |ui| {
        if min_content_height > 0.0 {
            ui.set_min_height(min_content_height);
        }
        let available = ui.available_width();
        if available > content_width + trailing_space {
            ui.horizontal_top(|ui| {
                ui.add_space((available - content_width - trailing_space) * 0.5);
                ui.allocate_ui_with_layout(
                    Vec2::new(content_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(content_width);
                        add_contents(ui);
                    },
                );
            });
        } else {
            add_contents(ui);
        }
        used = ui.min_rect().height();
    });
    used
}

fn furniture_fieldset_insets<R>(
    ui: &mut egui::Ui,
    legend: &str,
    top: i8,
    bottom: i8,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.add_space(2.0);
    let inner = egui::Frame::NONE
        .stroke(egui::Stroke::new(1.0, theme::palette().fieldset_border))
        .inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top,
            bottom,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    let rect = inner.response.rect;
    let text = ui.painter().layout_no_wrap(
        legend.into(),
        egui::FontId::proportional(theme::FONT_SIZE),
        theme::palette().title_text,
    );
    let origin = rect.min + Vec2::new(6.0, -5.0);
    ui.painter().rect_filled(
        Rect::from_min_size(
            origin - Vec2::new(2.0, 0.0),
            text.size() + Vec2::new(4.0, 0.0),
        ),
        0.0,
        ui.visuals().panel_fill,
    );
    ui.painter()
        .galley(origin, text, theme::palette().title_text);
    inner.inner
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixedValue<T> {
    value: T,
    mixed: bool,
    edited: bool,
}

impl<T> MixedValue<T> {
    pub const fn value(&self) -> &T {
        &self.value
    }

    pub const fn is_mixed(&self) -> bool {
        self.mixed
    }

    pub const fn is_edited(&self) -> bool {
        self.edited
    }

    pub fn set(&mut self, value: T) {
        self.value = value;
        self.mixed = false;
        self.edited = true;
    }

    fn edit_value(&self) -> EditValue<T>
    where
        T: Clone,
    {
        if self.edited {
            EditValue::Set(self.value.clone())
        } else {
            EditValue::Keep
        }
    }
}

impl<T> MixedValue<T>
where
    T: Clone + Default + PartialEq,
{
    fn from_values<'a>(mut values: impl Iterator<Item = &'a T>) -> Option<Self>
    where
        T: 'a,
    {
        let first = values.next()?.clone();
        let mixed = values.any(|value| value != &first);
        Some(Self {
            value: if mixed { T::default() } else { first },
            mixed,
            edited: false,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HorizontalAxis {
    #[default]
    Roll,
    Pitch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FurniturePaintChoice {
    #[default]
    Default,
    Color,
    Texture,
    ModelMaterials,
    /// A PBR finish picked from the Materials & Finishes window.
    Finish,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FurnitureShininessChoice {
    #[default]
    Default,
    Matt,
    Shiny,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HomeFurnitureDialogAction {
    #[default]
    None,
    Apply,
    Ok,
    Cancel,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum PaintSnapshot {
    #[default]
    Default,
    Color(u32),
    Texture(HomeTexture),
    ModelMaterials(Vec<HomeMaterial>),
    Finish(Finish, FinishMaps),
}

#[derive(Debug, Clone)]
pub(crate) struct FurnitureColorDialogState {
    chooser: ColorChooserState,
}

impl FurnitureColorDialogState {
    pub(crate) fn new(color: u32) -> Self {
        Self {
            chooser: ColorChooserState::new(color),
        }
    }

    pub(crate) fn color(&self) -> u32 {
        self.chooser.color
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FurnitureTextureDialogState {
    pub(crate) selected: Option<HomeTexture>,
    empty_transform: [f32; 4],
    pub(crate) scroll_to_selection: bool,
    pub(crate) search: String,
    pub(crate) catalog_request: Option<TextureCatalogRequest>,
    confirm_delete: bool,
}

#[derive(Debug, Clone)]
pub enum TextureCatalogRequest {
    Import,
    Modify(HomeTexture),
    Delete(HomeTexture),
}

/// Label of the radio button that opens the Materials & Finishes picker.
pub const FINISH_RADIO_LABEL: &str = "3D Texture:";

/// Asks the host to open the Materials & Finishes window as a picker for one
/// surface of a property dialog. The result comes back through the dialog's
/// `set_finish` / `cancel_finish_pick`.
#[derive(Debug, Clone)]
pub struct FinishPickRequest {
    /// Human readable surface, shown in the picker footer.
    pub label: String,
    /// The finish currently assigned to the surface, if any.
    pub current: Option<(Finish, FinishMaps)>,
}

/// Swatch shown next to the "3D Texture" radio: the finish base map when
/// present, otherwise the empty texture fallback.
pub(crate) fn finish_swatch_texture(finish: Option<&(Finish, FinishMaps)>) -> Option<HomeTexture> {
    finish.and_then(|(finish, maps)| maps.get("base").map(|base| finish.texture(base.clone())))
}

impl FurnitureTextureDialogState {
    pub(crate) fn new(texture: Option<HomeTexture>) -> Self {
        Self {
            selected: texture,
            empty_transform: [0.0, 0.0, 0.0, 1.0],
            scroll_to_selection: true,
            search: String::new(),
            catalog_request: None,
            confirm_delete: false,
        }
    }

    fn select(&mut self, texture: &HomeTexture) {
        // Java swaps the image without changing the transform controls, whether
        // the new image comes from the catalog or the recent-texture row.
        let transform = self
            .selected
            .as_ref()
            .map_or(self.empty_transform, |current| {
                [
                    current.x_offset,
                    current.y_offset,
                    current.angle,
                    current.scale,
                ]
            });
        let mut picked = texture.clone();
        [picked.x_offset, picked.y_offset, picked.angle, picked.scale] = transform;
        self.selected = Some(picked);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaterialPaintChoice {
    Unchanged,
    Invisible,
    Color,
    Texture,
}

struct FurnitureMaterialsDialogState {
    materials: Vec<HomeMaterial>,
    selected: usize,
    selected_slots: std::collections::BTreeSet<usize>,
    selection_anchor: usize,
    selection_lead: usize,
    editor_paint: MaterialPaintChoice,
    editor_color: Option<u32>,
    editor_texture: Option<HomeTexture>,
    color_dialog: Option<FurnitureColorDialogState>,
    texture_dialog: Option<FurnitureTextureDialogState>,
    preview: Arc<MaterialsPreviewModel>,
    /// Camera of the preview, orbited by dragging like Java's preview component.
    preview_yaw: f32,
    preview_pitch: f32,
    previous_pointer: Option<egui::Pos2>,
    blink_selection: usize,
    blink_started: Option<f64>,
    raster: MaterialsPreviewRaster,
    raster_job: Option<MaterialsRasterJob>,
    /// GPU copy of [`Self::raster`], refreshed while the highlight pulses.
    /// `TextureHandle` is not `Debug`, hence the hand-written implementation.
    texture: Option<egui::TextureHandle>,
    texture_key: Option<MaterialsPreviewTextureKey>,
}

impl Clone for FurnitureMaterialsDialogState {
    fn clone(&self) -> Self {
        Self {
            materials: self.materials.clone(),
            selected: self.selected,
            selected_slots: self.selected_slots.clone(),
            selection_anchor: self.selection_anchor,
            selection_lead: self.selection_lead,
            editor_paint: self.editor_paint,
            editor_color: self.editor_color,
            editor_texture: self.editor_texture.clone(),
            color_dialog: self.color_dialog.clone(),
            texture_dialog: self.texture_dialog.clone(),
            preview: Arc::clone(&self.preview),
            preview_yaw: self.preview_yaw,
            preview_pitch: self.preview_pitch,
            previous_pointer: None,
            blink_selection: self.blink_selection,
            blink_started: self.blink_started,
            raster: self.raster.clone(),
            raster_job: None,
            texture: self.texture.clone(),
            texture_key: self.texture_key.clone(),
        }
    }
}

impl std::fmt::Debug for FurnitureMaterialsDialogState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FurnitureMaterialsDialogState")
            .field("materials", &self.materials)
            .field("selected", &self.selected)
            .field("color_dialog", &self.color_dialog)
            .field("texture_dialog", &self.texture_dialog)
            .field("preview_yaw", &self.preview_yaw)
            .field("preview_pitch", &self.preview_pitch)
            .finish_non_exhaustive()
    }
}

impl FurnitureMaterialsDialogState {
    fn new(materials: Vec<HomeMaterial>, preview: MaterialsPreviewModel) -> Self {
        let mut dialog = Self {
            selected_slots: (0..materials.len().min(1)).collect(),
            selection_anchor: 0,
            selection_lead: 0,
            editor_paint: MaterialPaintChoice::Unchanged,
            editor_color: None,
            editor_texture: None,
            materials,
            selected: 0,
            color_dialog: None,
            texture_dialog: None,
            preview: Arc::new(preview),
            // Java opens the preview on the piece's front-left corner.
            preview_yaw: -std::f32::consts::PI / 8.0,
            preview_pitch: -std::f32::consts::PI / 16.0,
            previous_pointer: None,
            blink_selection: 0,
            blink_started: None,
            raster: MaterialsPreviewRaster::default(),
            raster_job: None,
            texture: None,
            texture_key: None,
        };
        dialog.refresh_material_editor();
        dialog
    }

    fn select_material(&mut self, index: usize, modifiers: egui::Modifiers) {
        self.selection_lead = index;
        if modifiers.shift {
            if !modifiers.command && !modifiers.ctrl {
                self.selected_slots.clear();
            }
            self.selected_slots
                .extend(self.selection_anchor.min(index)..=self.selection_anchor.max(index));
        } else if modifiers.command || modifiers.ctrl {
            if !self.selected_slots.remove(&index) {
                self.selected_slots.insert(index);
            }
            self.selection_anchor = index;
        } else {
            self.selected_slots.clear();
            self.selected_slots.insert(index);
            self.selection_anchor = index;
        }
        self.selected = self.selected_slots.first().copied().unwrap_or(usize::MAX);
        self.blink_started = None;
        self.refresh_material_editor();
    }

    fn refresh_material_editor(&mut self) {
        let Some(material) = self.materials.get(self.selected) else {
            return;
        };
        self.editor_paint = if material.texture.is_some() {
            MaterialPaintChoice::Texture
        } else if material.color == Some(0) {
            MaterialPaintChoice::Invisible
        } else if material.color.is_some() {
            MaterialPaintChoice::Color
        } else {
            MaterialPaintChoice::Unchanged
        };
        self.editor_texture = material.texture.clone().or_else(|| {
            (material.color.is_none() || material.color == Some(0))
                .then(|| {
                    self.preview
                        .default_textures
                        .get(self.selected)
                        .cloned()
                        .flatten()
                })
                .flatten()
        });
        self.editor_color = if self.editor_texture.is_some() {
            None
        } else {
            material.color.filter(|color| *color != 0).or_else(|| {
                self.preview
                    .default_colors
                    .get(self.selected)
                    .map(|color| color | 0xff_000000)
            })
        };
    }

    fn apply_material_paint(&mut self) {
        for &index in &self.selected_slots {
            let Some(material) = self.materials.get_mut(index) else {
                continue;
            };
            (material.color, material.texture) = match self.editor_paint {
                MaterialPaintChoice::Unchanged => (None, None),
                MaterialPaintChoice::Invisible => (Some(0), None),
                MaterialPaintChoice::Color => (self.editor_color, None),
                MaterialPaintChoice::Texture => (
                    None,
                    self.editor_texture.clone().filter(|texture| {
                        self.preview
                            .default_textures
                            .get(index)
                            .and_then(Option::as_ref)
                            != Some(texture)
                    }),
                ),
            };
        }
    }
}

#[derive(Debug, Clone)]
pub struct HomeFurnitureDialogState {
    selected_ids: Vec<ObjectId>,
    selection_count: usize,
    focus_name: bool,
    pub name: MixedValue<String>,
    pub name_visible: MixedValue<bool>,
    pub description: MixedValue<String>,
    pub price: MixedValue<String>,
    price_currency: Option<String>,
    pub value_added_tax_percentage: MixedValue<String>,
    pub x: MixedValue<f32>,
    pub y: MixedValue<f32>,
    pub elevation: MixedValue<f32>,
    pub angle_degrees: MixedValue<f32>,
    pub horizontal_axis: MixedValue<HorizontalAxis>,
    pub horizontal_angle_degrees: MixedValue<f32>,
    horizontal_angles: [f32; 2],
    horizontal_angles_mixed: [bool; 2],
    pub base_plan_item: MixedValue<bool>,
    pub width: MixedValue<f32>,
    pub depth: MixedValue<f32>,
    pub height: MixedValue<f32>,
    pub model_mirrored: MixedValue<bool>,
    pub visible: MixedValue<bool>,
    pub paint: MixedValue<FurniturePaintChoice>,
    pub color: u32,
    pub texture: Option<HomeTexture>,
    pub model_materials: Vec<HomeMaterial>,
    /// Finish shown by the "3D Texture" row, applied when that radio is chosen.
    pub finish: Option<(Finish, FinishMaps)>,
    finish_pick_request: Option<FinishPickRequest>,
    /// The Materials & Finishes picker is open for this dialog.
    finish_pick_pending: bool,
    pub shininess: MixedValue<FurnitureShininessChoice>,
    pub light_power_percent: Option<MixedValue<f32>>,
    pub level_id: MixedValue<Option<ObjectId>>,
    pub proportional: bool,
    pub resizable: bool,
    pub deformable: bool,
    pub width_depth_deformable: bool,
    pub horizontal_rotation_editable: bool,
    pub base_plan_item_editable: bool,
    pub visible_editable: bool,
    /// Java `HomeFurnitureController#isPriceEditable()`: the `Price` and `VAT`
    /// fields exist only when a currency is known and no group is selected.
    pub price_editable: bool,
    /// Java `HomeFurnitureController#isValueAddedTaxPercentageEditable()`.
    pub value_added_tax_percentage_editable: bool,
    pub texturable: bool,
    /// Every selected piece is a door or a window, which unlocks the
    /// `Modify openings...` deformation dialog.
    pub door_or_window: bool,
    /// Sashes shared by the selection, edited by the deformation dialog.
    pub sashes: Vec<Sash>,
    sashes_edited: bool,
    color_dialog: Option<FurnitureColorDialogState>,
    texture_dialog: Option<FurnitureTextureDialogState>,
    materials_dialog: Option<FurnitureMaterialsDialogState>,
    deformation: Option<DeformationDialogState>,
    pub deformation_model: Option<DeformationDialogState>,
    transformations: EditValue<Vec<sh3d_core::Transformation>>,
    deformation_rotation: [f32; 9],
    pub available_textures: Vec<HomeTexture>,
    pub texture_catalog_labels: std::collections::BTreeMap<String, String>,
    pub editable_texture_images: Vec<sh3d_core::ContentProperty>,
    /// Decoded texture images shared by the texture chooser and the paint
    /// panel swatches.
    pub texture_images: TextureImageCache,
    /// Mesh of the selected model, shown by the materials editor preview.
    pub materials_preview: MaterialsPreviewModel,
    pub error: Option<String>,
    /// Height each grid row needed on the previous frame: the location/size row
    /// and the paint/shininess row. Java's `GridBagLayout` gives every cell of
    /// a row the same height and stretches the orientation panel across both;
    /// egui only knows those heights after the fact, so they are carried over.
    grid_row_heights: [f32; 2],
}

impl HomeFurnitureDialogState {
    pub fn remember_text_completion(&self, ctx: &egui::Context) {
        for (property, value) in [
            (crate::text_completion::NAME, &self.name),
            (crate::text_completion::DESCRIPTION, &self.description),
        ] {
            if !value.mixed {
                crate::text_completion::remember(ctx, property, &value.value);
            }
        }
    }

    pub fn from_home(home: &Home) -> Option<Self> {
        Self::from_home_with_pricing(home, None, false)
    }

    /// Pricing controls follow user preferences, including for already-priced pieces.
    pub fn from_home_with_pricing(
        home: &Home,
        currency: Option<&str>,
        value_added_tax_enabled: bool,
    ) -> Option<Self> {
        let selected_ids = home.selected_item_ids().to_vec();
        let selected = selected_furniture(home);
        if selected.is_empty() {
            return None;
        }
        let selection_count = selected.len();
        let top_level_ids = home
            .furniture
            .iter()
            .map(|piece| &piece.id)
            .collect::<Vec<_>>();

        let name = mixed(&selected, |piece| &piece.name);
        let name_visible = mixed(&selected, |piece| &piece.name_visible);
        let description = optional_text_mixed(&selected, |piece| piece.description.as_deref());
        let price = optional_text_mixed(&selected, |piece| piece.price.as_deref());
        let value_added_tax_percentage = optional_text_mixed(&selected, |piece| {
            piece.value_added_tax_percentage.as_deref()
        })
        .map_value(|value| scale_decimal(&value, 2));
        let x = mixed(&selected, |piece| &piece.x);
        let y = mixed(&selected, |piece| &piece.y);
        let elevation = mixed(&selected, |piece| &piece.elevation);
        let angle_values = selected
            .iter()
            .map(|piece| piece.angle.to_degrees())
            .collect::<Vec<_>>();
        let angle_degrees = MixedValue::from_values(angle_values.iter()).expect("nonempty");
        let base_plan_item = mixed(&selected, |piece| &piece.movable).map_value(|movable| !movable);
        let width = mixed(&selected, |piece| &piece.width);
        let depth = mixed(&selected, |piece| &piece.depth);
        let height = mixed(&selected, |piece| &piece.height);
        let model_mirrored = mixed(&selected, |piece| &piece.model_mirrored);
        let visible = mixed(&selected, |piece| &piece.visible);
        let level_values = selected
            .iter()
            .map(|piece| piece.level_id.clone())
            .collect::<Vec<_>>();
        let level_id = MixedValue::from_values(level_values.iter()).expect("nonempty");

        let roll_values = selected
            .iter()
            .map(|piece| piece.roll.to_degrees())
            .collect::<Vec<_>>();
        let pitch_values = selected
            .iter()
            .map(|piece| piece.pitch.to_degrees())
            .collect::<Vec<_>>();
        let common_roll = MixedValue::from_values(roll_values.iter()).expect("nonempty");
        let common_pitch = MixedValue::from_values(pitch_values.iter()).expect("nonempty");
        let horizontal_angles = [common_pitch.value, common_roll.value];
        let horizontal_angles_mixed = [common_pitch.mixed, common_roll.mixed];
        let (horizontal_axis, horizontal_angle_degrees) =
            horizontal_rotation_state(common_roll, common_pitch);

        let mut paint_pieces = Vec::new();
        for piece in &selected {
            collect_non_group_pieces(piece, &mut paint_pieces);
        }
        if paint_pieces.is_empty() {
            paint_pieces.extend(selected.iter().copied());
        }
        let paint_snapshots = paint_pieces
            .iter()
            .map(|piece| paint_snapshot(piece))
            .collect::<Vec<_>>();
        let paint_snapshot = MixedValue::from_values(paint_snapshots.iter()).expect("nonempty");
        let PaintState {
            paint,
            color,
            texture,
            model_materials,
            finish,
        } = paint_state(paint_snapshot);
        let shininess_values = paint_pieces
            .iter()
            .map(|piece| match piece.shininess {
                None => FurnitureShininessChoice::Default,
                Some(0.0) => FurnitureShininessChoice::Matt,
                Some(_) => FurnitureShininessChoice::Shiny,
            })
            .collect::<Vec<_>>();
        let shininess = MixedValue::from_values(shininess_values.iter()).expect("nonempty");
        let light_power_percent = selected
            .iter()
            .all(|piece| matches!(piece.kind, FurnitureKind::Light(_)))
            .then(|| {
                let values = selected
                    .iter()
                    .filter_map(|piece| match &piece.kind {
                        FurnitureKind::Light(light) => Some(light.power * 100.0),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                MixedValue::from_values(values.iter()).expect("light selection is nonempty")
            });

        let resizable = selected.iter().all(|piece| piece.resizable);
        let deformable = selected.iter().all(|piece| source_deformable(piece));
        let width_depth_deformable = selected.iter().all(|piece| match &piece.kind {
            FurnitureKind::DoorOrWindow(data) => data.width_depth_deformable,
            _ => true,
        });
        let horizontal_rotation_editable = selected.iter().all(|piece| {
            piece.horizontally_rotatable
                && !piece.door_or_window
                && piece.staircase_cut_out_shape.is_none()
        });
        let base_plan_item_editable = selected
            .iter()
            .any(|piece| !matches!(piece.kind, FurnitureKind::DoorOrWindow(_)));
        let visible_editable = selected
            .iter()
            .all(|piece| top_level_ids.contains(&&piece.id));
        let price_editable = currency.is_some_and(|currency| !currency.is_empty())
            && selected
                .iter()
                .all(|piece| !matches!(piece.kind, FurnitureKind::Group));
        let value_added_tax_percentage_editable = price_editable && value_added_tax_enabled;
        let all_not_texturable = paint_pieces.iter().all(|piece| !piece.texturable);
        let door_or_window = selected
            .iter()
            .all(|piece| matches!(piece.kind, FurnitureKind::DoorOrWindow(_)));
        let sashes = selected
            .iter()
            .find_map(|piece| match &piece.kind {
                FurnitureKind::DoorOrWindow(data) => Some(data.sashes.clone()),
                _ => None,
            })
            .unwrap_or_default();

        let mut available_textures = Vec::new();
        collect_home_textures(home, &mut available_textures);
        if let Some(texture) = texture.as_ref() {
            push_texture(&mut available_textures, texture);
        }

        Some(Self {
            selected_ids,
            selection_count,
            focus_name: true,
            name,
            name_visible,
            description,
            price,
            price_currency: currency
                .filter(|currency| !currency.is_empty())
                .map(str::to_owned),
            value_added_tax_percentage,
            x,
            y,
            elevation,
            angle_degrees,
            horizontal_axis,
            horizontal_angle_degrees,
            horizontal_angles,
            horizontal_angles_mixed,
            base_plan_item,
            width,
            depth,
            height,
            model_mirrored,
            visible,
            paint,
            color,
            texture,
            model_materials,
            finish,
            finish_pick_request: None,
            finish_pick_pending: false,
            shininess,
            light_power_percent,
            level_id,
            proportional: !deformable,
            resizable,
            deformable,
            width_depth_deformable,
            horizontal_rotation_editable,
            base_plan_item_editable,
            visible_editable,
            price_editable,
            value_added_tax_percentage_editable,
            texturable: !all_not_texturable,
            door_or_window,
            sashes,
            sashes_edited: false,
            color_dialog: None,
            texture_dialog: None,
            materials_dialog: None,
            deformation: None,
            deformation_model: None,
            transformations: EditValue::Keep,
            deformation_rotation: selected[0].model_rotation,
            available_textures,
            texture_catalog_labels: Default::default(),
            editable_texture_images: Vec::new(),
            texture_images: TextureImageCache::default(),
            error: None,
            grid_row_heights: [0.0; 2],
            materials_preview: MaterialsPreviewModel::default(),
        })
    }

    pub fn selection_count(&self) -> usize {
        self.selection_count
    }

    pub fn take_texture_catalog_request(&mut self) -> Option<TextureCatalogRequest> {
        let dialog = self
            .materials_dialog
            .as_mut()
            .and_then(|materials| materials.texture_dialog.as_mut())
            .or(self.texture_dialog.as_mut());
        dialog.and_then(|dialog| dialog.catalog_request.take())
    }

    /// Request to open the Materials & Finishes picker for the selected pieces.
    pub fn take_finish_pick_request(&mut self) -> Option<FinishPickRequest> {
        self.finish_pick_request.take()
    }

    /// Whether the dialog waits for a finish from the Materials & Finishes
    /// picker, which keeps its own controls disabled meanwhile.
    pub fn finish_pick_pending(&self) -> bool {
        self.finish_pick_pending
    }

    fn open_finish_picker(&mut self) {
        self.finish_pick_request = Some(FinishPickRequest {
            label: if self.selection_count == 1 {
                "Furniture".to_owned()
            } else {
                format!("{} pieces of furniture", self.selection_count)
            },
            current: self.finish.clone(),
        });
        self.finish_pick_pending = true;
    }

    /// Result of the Materials & Finishes picker.
    pub fn set_finish(&mut self, finish: Finish, maps: FinishMaps) {
        self.finish = Some((finish, maps));
        self.paint.set(FurniturePaintChoice::Finish);
        self.finish_pick_pending = false;
    }

    pub fn cancel_finish_pick(&mut self) {
        self.finish_pick_pending = false;
    }

    pub fn add_imported_texture(&mut self, texture: HomeTexture) {
        if !self.editable_texture_images.contains(&texture.image) {
            self.editable_texture_images.push(texture.image.clone());
        }
        push_texture(&mut self.available_textures, &texture);
        let dialog = self
            .materials_dialog
            .as_mut()
            .and_then(|materials| materials.texture_dialog.as_mut())
            .or(self.texture_dialog.as_mut());
        if let Some(dialog) = dialog {
            dialog.selected = Some(texture);
            dialog.scroll_to_selection = true;
            dialog.search.clear();
        }
    }

    pub fn remove_catalog_texture(&mut self, image: &sh3d_core::ContentProperty) {
        self.available_textures
            .retain(|texture| &texture.image != image);
        self.editable_texture_images
            .retain(|candidate| candidate != image);
        let dialog = self
            .materials_dialog
            .as_mut()
            .and_then(|materials| materials.texture_dialog.as_mut())
            .or(self.texture_dialog.as_mut());
        if let Some(dialog) = dialog {
            if dialog
                .selected
                .as_ref()
                .is_some_and(|texture| &texture.image == image)
            {
                dialog.selected = None;
            }
        }
    }

    /// Opens the `Modify deformation` dialog of the selected door or window.
    pub fn open_deformation_dialog(&mut self) {
        self.deformation = self.deformation_model.clone();
        if let Some(dialog) = self.deformation.as_mut() {
            dialog.configure_preview(
                glam::Vec3::new(self.width.value, self.height.value, self.depth.value),
                self.deformation_rotation,
            );
            let defaults = self
                .model_materials
                .iter()
                .enumerate()
                .map(|(index, material)| {
                    (
                        material.name.clone(),
                        self.materials_preview
                            .default_textures
                            .get(index)
                            .cloned()
                            .flatten(),
                    )
                })
                .collect::<Vec<_>>();
            // Java's ModelTransformationsPanel uses the materials controller
            // directly, regardless of the main dialog's current paint radio.
            dialog.configure_appearance(None, None, &self.model_materials, &defaults);
        }
    }

    /// Seeds the material editor with the material slots declared by the loaded
    /// 3D model, keeping any override already applied to a slot of that name.
    /// Java reads the same list from the model's `Appearance` nodes.
    pub fn set_model_material_names(&mut self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let existing = std::mem::take(&mut self.model_materials);
        let materials = names
            .iter()
            .map(|name| {
                existing
                    .iter()
                    .find(|material| &material.name == name)
                    .cloned()
                    .unwrap_or_else(|| HomeMaterial {
                        name: name.clone(),
                        key: None,
                        color: None,
                        texture: None,
                        shininess: None,
                    })
            })
            .collect::<Vec<_>>();
        self.model_materials = materials;
    }

    /// Opens the furniture color chooser with the current color selected.
    pub fn open_color_dialog(&mut self) {
        self.color_dialog = Some(FurnitureColorDialogState::new(self.color));
    }

    /// Opens the furniture texture chooser with the current texture selected.
    pub fn open_texture_dialog(&mut self) {
        self.texture_dialog = Some(FurnitureTextureDialogState::new(self.texture.clone()));
    }

    /// Opens the per-material editor when the selected model exposes material
    /// overrides. Returns false when no material list is available.
    pub fn open_materials_dialog(&mut self) -> bool {
        if self.model_materials.is_empty() {
            return false;
        }
        self.materials_dialog = Some(FurnitureMaterialsDialogState::new(
            self.model_materials.clone(),
            self.materials_preview.clone(),
        ));
        true
    }

    /// Whether the `Modify deformation` dialog is on screen.
    #[must_use]
    pub const fn deformation_dialog_open(&self) -> bool {
        self.deformation.is_some()
    }

    /// The deformation dialog currently shown, for tests and callers that need
    /// to inspect the edited opening angle.
    #[must_use]
    pub const fn deformation_dialog(&self) -> Option<&DeformationDialogState> {
        self.deformation.as_ref()
    }

    /// Mutable access to the shown deformation dialog.
    pub const fn deformation_dialog_mut(&mut self) -> Option<&mut DeformationDialogState> {
        self.deformation.as_mut()
    }

    pub fn selected_ids(&self) -> &[ObjectId] {
        &self.selected_ids
    }

    pub fn has_changes(&self) -> bool {
        self.name.edited
            || self.name_visible.edited
            || self.description.edited
            || self.price.edited
            || self.value_added_tax_percentage.edited
            || self.sashes_edited
            || matches!(self.transformations, EditValue::Set(_))
            || self.x.edited
            || self.y.edited
            || self.elevation.edited
            || self.angle_degrees.edited
            || self.horizontal_axis.edited
            || self.horizontal_angle_degrees.edited
            || self.base_plan_item.edited
            || self.width.edited
            || self.depth.edited
            || self.height.edited
            || self.model_mirrored.edited
            || self.visible.edited
            || self.paint.edited
            || self.shininess.edited
            || self
                .light_power_percent
                .as_ref()
                .is_some_and(|power| power.edited)
            || self.level_id.edited
    }

    pub fn set_dimension(&mut self, dimension: Dimension, value: f32) {
        if self.proportional {
            let previous = match dimension {
                Dimension::Width => self.width.value,
                Dimension::Depth => self.depth.value,
                Dimension::Height => self.height.value,
            };
            if previous > 0.0 && value.is_finite() {
                let ratio = value / previous;
                self.width.value *= ratio;
                self.depth.value *= ratio;
                self.height.value *= ratio;
            }
            self.width.edited = false;
            self.depth.edited = false;
            self.height.edited = false;
        }
        match dimension {
            Dimension::Width => self.width.set(value),
            Dimension::Depth => self.depth.set(value),
            Dimension::Height => self.height.set(value),
        }
    }

    pub fn build_modification(&self) -> Result<FurnitureModification, String> {
        for (label, value) in [
            ("price", &self.price),
            ("sales tax percentage", &self.value_added_tax_percentage),
        ] {
            let text = value.value.trim();
            if value.edited && !text.is_empty() {
                let maximum = if label == "price" {
                    1_000_000_000.0
                } else {
                    100.0
                };
                if !text
                    .parse::<f64>()
                    .is_ok_and(|number| number.is_finite() && (0.0..=maximum).contains(&number))
                {
                    return Err(format!("{label} must be between 0 and {maximum}"));
                }
            }
        }
        for (label, value) in [
            ("X", &self.x),
            ("Y", &self.y),
            ("elevation", &self.elevation),
            ("angle", &self.angle_degrees),
            ("horizontal rotation", &self.horizontal_angle_degrees),
        ] {
            if value.edited && !value.value.is_finite() {
                return Err(format!("{label} must be a finite number"));
            }
        }
        for (label, value) in [
            ("width", &self.width),
            ("depth", &self.depth),
            ("height", &self.height),
        ] {
            if value.edited && (!value.value.is_finite() || value.value <= 0.0) {
                return Err(format!("{label} must be greater than zero"));
            }
        }

        let horizontal_rotation = if self.horizontal_rotation_editable
            && (self.horizontal_axis.edited || self.horizontal_angle_degrees.edited)
        {
            let angle = self.horizontal_angle_degrees.value.to_radians();
            EditValue::Set(match self.horizontal_axis.value {
                HorizontalAxis::Roll => FurnitureHorizontalRotation::Roll(angle),
                HorizontalAxis::Pitch => FurnitureHorizontalRotation::Pitch(angle),
            })
        } else {
            EditValue::Keep
        };
        let paint = if self.paint.edited {
            EditValue::Set(match self.paint.value {
                FurniturePaintChoice::Default => FurniturePaint::Default,
                FurniturePaintChoice::Color => FurniturePaint::Colored(Some(self.color)),
                FurniturePaintChoice::Texture => FurniturePaint::Textured(
                    self.texture
                        .clone()
                        .ok_or_else(|| "choose a texture before applying".to_owned())?,
                ),
                FurniturePaintChoice::ModelMaterials => {
                    if self.model_materials.is_empty() {
                        return Err(
                            "the selected furniture has no model materials to restore".into()
                        );
                    }
                    FurniturePaint::ModelMaterials(self.model_materials.clone())
                }
                FurniturePaintChoice::Finish => {
                    let (finish, maps) = self
                        .finish
                        .clone()
                        .ok_or_else(|| "choose a 3D texture before applying".to_owned())?;
                    FurniturePaint::Finished(finish, maps)
                }
            })
        } else {
            EditValue::Keep
        };
        let shininess = if self.shininess.edited {
            EditValue::Set(match self.shininess.value {
                FurnitureShininessChoice::Default => None,
                FurnitureShininessChoice::Matt => Some(0.0),
                FurnitureShininessChoice::Shiny => Some(0.5),
            })
        } else {
            EditValue::Keep
        };

        Ok(FurnitureModification {
            name: if self.name.value.trim().is_empty() {
                EditValue::Keep
            } else {
                self.name.edit_value()
            },
            name_visible: self.name_visible.edit_value(),
            description: if self.selection_count > 1 && self.description.value.trim().is_empty() {
                EditValue::Keep
            } else {
                optional_text_edit(&self.description)
            },
            price: optional_text_edit(&self.price),
            price_currency: self.price_currency.clone(),
            value_added_tax_percentage: optional_text_edit(
                &self
                    .value_added_tax_percentage
                    .clone()
                    .map_value(|value| scale_decimal(&value, -2)),
            ),
            sashes: if self.sashes_edited && self.door_or_window {
                EditValue::Set(self.sashes.clone())
            } else {
                EditValue::Keep
            },
            transformations: self.transformations.clone(),
            visible: if self.visible_editable {
                self.visible.edit_value()
            } else {
                EditValue::Keep
            },
            x: self.x.edit_value(),
            y: self.y.edit_value(),
            elevation: self.elevation.edit_value(),
            angle: map_edit(&self.angle_degrees, f32::to_radians),
            horizontal_rotation,
            base_plan_item: if self.base_plan_item_editable {
                self.base_plan_item.edit_value()
            } else {
                EditValue::Keep
            },
            width: if self.resizable {
                self.width.edit_value()
            } else {
                EditValue::Keep
            },
            depth: if self.resizable {
                self.depth.edit_value()
            } else {
                EditValue::Keep
            },
            height: if self.resizable {
                self.height.edit_value()
            } else {
                EditValue::Keep
            },
            proportional: !matches!(self.transformations, EditValue::Set(_))
                && (self.proportional || !self.deformable),
            model_mirrored: if self.resizable {
                self.model_mirrored.edit_value()
            } else {
                EditValue::Keep
            },
            paint: if self.texturable {
                paint
            } else {
                EditValue::Keep
            },
            shininess: if self.texturable {
                shininess
            } else {
                EditValue::Keep
            },
            light_power: self
                .light_power_percent
                .as_ref()
                .map_or(EditValue::Keep, |power| {
                    if power.edited {
                        EditValue::Set((power.value / 100.0).clamp(0.0, 1.0))
                    } else {
                        EditValue::Keep
                    }
                }),
            level_id: self.level_id.edit_value(),
        })
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        home: &Home,
        strings: &PlanDialogLocalization,
    ) -> HomeFurnitureDialogAction {
        let mut action = HomeFurnitureDialogAction::None;
        let orientation = self.horizontal_rotation_editable;
        let (panel_width, location_width, orientation_width, size_width) = if self.price_editable {
            let location = if orientation {
                LOCATION_COLUMN_WIDTH
            } else {
                (PANEL_WIDTH - COLUMN_GAP) * 0.515
            };
            (
                PANEL_WIDTH,
                location,
                ORIENTATION_COLUMN_WIDTH,
                if orientation {
                    SIZE_COLUMN_WIDTH
                } else {
                    PANEL_WIDTH - COLUMN_GAP - location
                },
            )
        } else if orientation {
            (559.0, 198.0, 170.0, 180.0)
        } else {
            (408.0, 211.0, 0.0, 191.0)
        };
        theme::modal(egui::Id::new("home_furniture_dialog"))
            .java_style()
            .fit_content_width()
            .show(ctx, |ui| {
                theme::apply(ui);
                ui.set_width(panel_width);
                let title = strings.text(HOME_FURNITURE_PANEL, "homeFurniture.title");
                if theme::title_bar_with_icon(
                    ui,
                    title,
                    include_bytes!("../../../assets/ui/furniture-dialog-icon.png"),
                ) {
                    action = HomeFurnitureDialogAction::Cancel;
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(
                        if self.price_editable { 0 } else { 1 },
                        0,
                    ))
                    .show(ui, |ui| {
                        ui.set_width(panel_width - if self.price_editable { 0.0 } else { 2.0 });
                        // DialogWindow fits the native viewport to the content and
                        // caps it to the monitor. A nested height-capped ScrollArea
                        // prevents that auto-fit and used to hide this dialog's second
                        // row on first open.
                        ui.add_space(18.0);
                        self.show_name_and_price(ui, strings);
                        ui.add_space(9.0);
                        // Java lays the groups out on a grid where the orientation
                        // panel spans both rows (HomeFurniturePanel.layoutComponents),
                        // so the columns are vertical stacks rather than a 3x2 grid.
                        let [top_row, bottom_row] = self.grid_row_heights;
                        let orientation_height = if top_row > 0.0 {
                            top_row + bottom_row + FIELDSET_CHROME
                        } else {
                            0.0
                        };
                        let mut measured = [0.0_f32; 2];
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                            column(ui, location_width, |ui| {
                                measured[0] =
                                    measured[0].max(self.show_location(ui, strings, top_row));
                                ui.add_space(9.0);
                                measured[1] =
                                    measured[1].max(self.show_paint(ui, strings, bottom_row));
                            });
                            if orientation {
                                if !self.price_editable {
                                    ui.add_space(1.0);
                                }
                                column(ui, orientation_width, |ui| {
                                    self.show_orientation(ui, strings, orientation_height);
                                });
                            }
                            column(ui, size_width, |ui| {
                                measured[0] = measured[0].max(self.show_size(ui, strings, top_row));
                                ui.add_space(9.0);
                                measured[1] =
                                    measured[1].max(self.show_shininess(ui, strings, bottom_row));
                            });
                        });
                        self.grid_row_heights = measured;
                        if let Some(error) = self.error.as_deref() {
                            theme::error_label(ui, error);
                        }
                        ui.add_space(2.0);
                        // Java's last grid row: the visible check box on the left and
                        // the light power of a light on the right.
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.add_enabled_ui(self.visible_editable, |ui| {
                                mixed_checkbox(
                                    ui,
                                    &mut self.visible,
                                    strings.text(HOME_FURNITURE_PANEL, "visibleCheckBox.text"),
                                );
                            });
                            if let Some(power) = self.light_power_percent.as_mut() {
                                let label = strings.format_text(
                                    HOME_FURNITURE_PANEL,
                                    "lightPowerLabel.text",
                                    &[],
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let mut value = power.value;
                                    if theme::spinner_decimals_nullable(
                                        ui,
                                        72.0,
                                        &mut value,
                                        0.0..=100.0,
                                        5.0,
                                        Some(1),
                                        power.mixed,
                                    )
                                    .changed()
                                    {
                                        power.set(value);
                                    }
                                    ui.add_space(6.0);
                                    theme::label(ui, mixed_label(&label, power.mixed));
                                });
                            }
                        });
                        ui.add_space(if self.horizontal_rotation_editable {
                            12.0
                        } else {
                            12.0
                        });
                        // Match the Windows Java dialog's right-aligned actions.
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let button_width = 72.0;
                            let span = button_width * 2.0 + ui.spacing().item_spacing.x;
                            ui.add_space((ui.available_width() - span).max(0.0));
                            if theme::primary_button_sized(ui, button_width, &strings.ok).clicked()
                            {
                                action = HomeFurnitureDialogAction::Ok;
                            }
                            if theme::button_sized(ui, button_width, &strings.cancel).clicked() {
                                action = HomeFurnitureDialogAction::Cancel;
                            }
                        });
                        if self.deformation.is_none()
                            && self.color_dialog.is_none()
                            && self.texture_dialog.is_none()
                            && self.materials_dialog.is_none()
                            && !self.finish_pick_pending
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            action = HomeFurnitureDialogAction::Ok;
                        }
                        ui.expand_to_include_y(ui.min_rect().bottom() + 4.0);
                    });
                let _ = home;
            });
        if let Some(mut deformation) = self.deformation.take() {
            match deformation.show(ctx, &mut self.texture_images) {
                DeformationAction::None => self.deformation = Some(deformation),
                DeformationAction::Ok => {
                    let (offset_ratio, size_ratio) =
                        deformation.bounds_adjustment(self.deformation_rotation);
                    let mut offset = offset_ratio
                        * glam::Vec3::new(self.width.value, self.height.value, self.depth.value);
                    if self.model_mirrored.value {
                        offset.x = -offset.x;
                    }
                    let (sin, cos) = self.angle_degrees.value.to_radians().sin_cos();
                    self.x.set(self.x.value + offset.x * cos - offset.z * sin);
                    self.y.set(self.y.value + offset.x * sin + offset.z * cos);
                    self.elevation.set(
                        (self.elevation.value + offset.y
                            - self.height.value * (size_ratio.y - 1.0) * 0.5)
                            .max(0.0),
                    );
                    self.width.set(self.width.value * size_ratio.x);
                    self.height.set(self.height.value * size_ratio.y);
                    self.depth.set(self.depth.value * size_ratio.z);
                    let transforms = deformation.transformations();
                    if self
                        .deformation_model
                        .as_ref()
                        .is_none_or(|model| model.transformations() != transforms)
                    {
                        self.deformable = transforms.is_empty();
                        self.proportional = !transforms.is_empty();
                    }
                    self.transformations = EditValue::Set(transforms);
                    deformation.accept_baseline();
                    self.deformation_model = Some(deformation);
                }
                DeformationAction::Cancel => {}
            }
            return HomeFurnitureDialogAction::None;
        }
        if self.show_color_dialog(ctx, strings)
            || self.show_texture_dialog(ctx, strings)
            || self.show_materials_dialog(ctx, strings)
            || self.finish_pick_pending
        {
            return HomeFurnitureDialogAction::None;
        }
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            HomeFurnitureDialogAction::Cancel
        } else {
            action
        }
    }

    fn show_name_and_price(&mut self, ui: &mut egui::Ui, strings: &PlanDialogLocalization) {
        let title = if self.price_editable {
            strings.text(HOME_FURNITURE_PANEL, "nameAndPricePanel.title")
        } else {
            strings.text(HOME_FURNITURE_PANEL, "namePanel.title")
        };
        furniture_fieldset_insets(ui, title, 11, 7, |ui| {
            ui.spacing_mut().item_spacing.y = 9.0;
            ui.horizontal(|ui| {
                theme::label_sized(
                    ui,
                    62.0,
                    mixed_label(
                        strings.text(HOME_FURNITURE_PANEL, "nameLabel.text"),
                        self.name.mixed,
                    ),
                );
                let width = (ui.available_width() - 145.0).max(120.0);
                let hint = "";
                let response = theme::text_field_hinted(ui, width, &mut self.name.value, hint);
                crate::text_completion::complete(
                    ui,
                    &response,
                    &mut self.name.value,
                    crate::text_completion::NAME,
                );
                if self.focus_name {
                    response.request_focus();
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(self.name.value.chars().count()),
                            )));
                        state.store(ui.ctx(), response.id);
                    }
                    self.focus_name = false;
                }
                if response.changed() {
                    self.name.mixed = false;
                    self.name.edited = true;
                }
                ui.add_space(9.0);
                mixed_checkbox(
                    ui,
                    &mut self.name_visible,
                    strings.text(HOME_FURNITURE_PANEL, "nameVisibleCheckBox.text"),
                );
            });
            ui.horizontal(|ui| {
                theme::label_sized(
                    ui,
                    62.0,
                    mixed_label(
                        strings.text(HOME_FURNITURE_PANEL, "descriptionLabel.text"),
                        self.description.mixed,
                    ),
                );
                // Java gives the description the same grid span as the name, so
                // both fields end where the "Display name in plan" box starts.
                let width = if self.price_editable {
                    179.0
                } else {
                    (ui.available_width() - 144.0).max(110.0)
                };
                let response = theme::text_field(ui, width, &mut self.description.value);
                crate::text_completion::complete(
                    ui,
                    &response,
                    &mut self.description.value,
                    crate::text_completion::DESCRIPTION,
                );
                if response.changed() {
                    self.description.mixed = false;
                    self.description.edited = true;
                }
                if !self.price_editable {
                    return;
                }
                ui.add_space(6.0);
                theme::label_sized(
                    ui,
                    30.0,
                    mixed_label(
                        strings.text(HOME_FURNITURE_PANEL, "priceLabel.text"),
                        self.price.mixed,
                    ),
                );
                if theme::spinner_text(ui, 148.0, &mut self.price.value, 1.0, 1_000_000_000.0)
                    .changed()
                {
                    self.price.mixed = false;
                    self.price.edited = true;
                }
                if !self.value_added_tax_percentage_editable {
                    return;
                }
                ui.add_space(5.0);
                theme::label_sized(
                    ui,
                    61.0,
                    mixed_label(
                        strings.text(HOME_FURNITURE_PANEL, "valueAddedTaxPercentageLabel.text"),
                        self.value_added_tax_percentage.mixed,
                    ),
                );
                if theme::spinner_text(
                    ui,
                    68.0,
                    &mut self.value_added_tax_percentage.value,
                    0.5,
                    100.0,
                )
                .changed()
                {
                    self.value_added_tax_percentage.mixed = false;
                    self.value_added_tax_percentage.edited = true;
                }
            });
        });
    }

    fn show_location(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        min_height: f32,
    ) -> f32 {
        grid_fieldset_width(
            ui,
            strings.text(HOME_FURNITURE_PANEL, "locationPanel.title"),
            min_height,
            187.0,
            6.0,
            |ui| {
                ui.spacing_mut().item_spacing.y = 9.0;
                let maximum = strings.maximum_length_cm();
                length_row(
                    ui,
                    strings,
                    strings.text(HOME_FURNITURE_PANEL, "xLabel.text"),
                    &mut self.x,
                    -maximum..=maximum,
                    LOCATION_SPINNER_WIDTH,
                );
                length_row(
                    ui,
                    strings,
                    strings.text(HOME_FURNITURE_PANEL, "yLabel.text"),
                    &mut self.y,
                    -maximum..=maximum,
                    LOCATION_SPINNER_WIDTH,
                );
                let maximum_elevation = strings.maximum_elevation_cm();
                length_row(
                    ui,
                    strings,
                    strings.text(HOME_FURNITURE_PANEL, "elevationLabel.text"),
                    &mut self.elevation,
                    -maximum_elevation..=maximum_elevation,
                    LOCATION_SPINNER_WIDTH,
                );
                if !self.horizontal_rotation_editable {
                    right_row(
                        ui,
                        strings
                            .text(HOME_FURNITURE_PANEL, "angleLabel.text")
                            .to_owned(),
                        |ui| {
                            let mut angle = self.angle_degrees.value;
                            if angle_spinner_nullable(
                                ui,
                                LOCATION_SPINNER_WIDTH,
                                &mut angle,
                                self.angle_degrees.mixed,
                            )
                            .changed()
                            {
                                self.angle_degrees.set(angle);
                            }
                        },
                    );
                }
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.spacing_mut().interact_size.y = 20.0;
                ui.add_space(-2.0);
                let resizable = self.resizable;
                ui.add_enabled_ui(resizable, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        mixed_checkbox(
                            ui,
                            &mut self.model_mirrored,
                            strings.text(HOME_FURNITURE_PANEL, "mirroredModelCheckBox.text"),
                        );
                    });
                });
                let base_plan_editable = self.base_plan_item_editable;
                ui.add_enabled_ui(base_plan_editable, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        mixed_checkbox(
                            ui,
                            &mut self.base_plan_item,
                            strings.text(HOME_FURNITURE_PANEL, "basePlanItemCheckBox.text"),
                        );
                    });
                });
                if self.horizontal_rotation_editable {
                    ui.add_space(12.0);
                }
            },
        )
    }

    fn show_orientation(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        min_height: f32,
    ) {
        let spinner_width = if self.price_editable {
            ORIENTATION_SPINNER_WIDTH
        } else {
            78.0
        };
        grid_fieldset(
            ui,
            strings.text(HOME_FURNITURE_PANEL, "orientationPanel.title"),
            min_height,
            |ui| {
                ui.add_space(2.0);
                theme::single_line_label(
                    ui,
                    strings.text(HOME_FURNITURE_PANEL, "verticalRotationLabel.text"),
                );
                ui.add_space(9.0);
                // Java indents the angle label by a radio button's width so it
                // lines up with the horizontal rotation rows underneath.
                ui.horizontal(|ui| {
                    ui.add_space(theme::RADIO_WIDTH);
                    theme::label(
                        ui,
                        mixed_label(
                            strings.text(HOME_FURNITURE_PANEL, "angleLabel.text"),
                            self.angle_degrees.mixed,
                        ),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut angle = self.angle_degrees.value;
                        if angle_spinner_nullable(
                            ui,
                            spinner_width,
                            &mut angle,
                            self.angle_degrees.mixed,
                        )
                        .changed()
                        {
                            self.angle_degrees.set(angle);
                        }
                    });
                });
                ui.add_space(6.0);
                theme::single_line_label(
                    ui,
                    strings.text(HOME_FURNITURE_PANEL, "horizontalRotationLabel.text"),
                );
                ui.add_space(7.0);
                let rotation_editable = self.horizontal_rotation_editable;
                ui.add_enabled_ui(rotation_editable, |ui| {
                    ui.spacing_mut().item_spacing.y += 2.0;
                    // Java binds `X axis` to pitch and `Y axis` to roll, which
                    // this port had swapped.
                    for (axis, label) in [
                        (
                            HorizontalAxis::Pitch,
                            strings.text(HOME_FURNITURE_PANEL, "pitchRadioButton.text"),
                        ),
                        (
                            HorizontalAxis::Roll,
                            strings.text(HOME_FURNITURE_PANEL, "rollRadioButton.text"),
                        ),
                    ] {
                        ui.horizontal(|ui| {
                            let selected =
                                !self.horizontal_axis.mixed && self.horizontal_axis.value == axis;
                            let axis_index = if axis == HorizontalAxis::Pitch { 0 } else { 1 };
                            if selected {
                                self.horizontal_angles[axis_index] =
                                    self.horizontal_angle_degrees.value;
                            }
                            if theme::radio(ui, selected, label).clicked() {
                                self.horizontal_axis.set(axis);
                                if !selected {
                                    self.horizontal_angle_degrees
                                        .set(self.horizontal_angles[axis_index]);
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut angle = self.horizontal_angles[axis_index];
                                if angle_spinner_nullable(
                                    ui,
                                    spinner_width,
                                    &mut angle,
                                    self.horizontal_angles_mixed[axis_index],
                                )
                                .changed()
                                {
                                    self.horizontal_axis.set(axis);
                                    self.horizontal_angle_degrees.set(angle);
                                    self.horizontal_angles[axis_index] = angle;
                                    self.horizontal_angles_mixed[axis_index] = false;
                                }
                            });
                        });
                    }
                });
                // Java draws `furnitureOrientation.png` centred at the bottom of
                // this panel, and stretches the panel over both grid rows.
                if self.texturable {
                    self.show_orientation_image(ui);
                }
            },
        );
    }

    /// Paints Java's rotation-axis drawing, centred in the space the panel has
    /// left over, exactly like the image label of `layoutComponents`.
    fn show_orientation_image(&self, ui: &mut egui::Ui) {
        let width = ui.available_width().min(ORIENTATION_IMAGE_WIDTH);
        let height = width * FURNITURE_ORIENTATION_ASPECT;
        let leftover = ui.available_height() - height;
        ui.add_space(if leftover > 0.0 {
            leftover * 0.5 + 1.0
        } else {
            18.0
        });
        ui.vertical_centered(|ui| {
            ui.add(
                egui::Image::from_bytes(
                    "bytes://sh3d/resources/furnitureOrientation.png",
                    FURNITURE_ORIENTATION_PNG,
                )
                .fit_to_exact_size(Vec2::new(width, height)),
            );
        });
    }

    fn show_size(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        min_height: f32,
    ) -> f32 {
        grid_fieldset_width(
            ui,
            strings.text(HOME_FURNITURE_PANEL, "sizePanel.title"),
            min_height,
            168.0,
            4.0,
            |ui| {
                let resizable = self.resizable;
                let minimum = strings.minimum_length_cm();
                let maximum = strings.maximum_length_cm();
                ui.add_enabled_ui(resizable, |ui| {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    for (label, dimension) in [
                        (
                            strings.text(HOME_FURNITURE_PANEL, "widthLabel.text"),
                            Dimension::Width,
                        ),
                        (
                            strings.text(HOME_FURNITURE_PANEL, "depthLabel.text"),
                            Dimension::Depth,
                        ),
                        (
                            strings.text(HOME_FURNITURE_PANEL, "heightLabel.text"),
                            Dimension::Height,
                        ),
                    ] {
                        let (centimeters, mixed) = match dimension {
                            Dimension::Width => (self.width.value, self.width.mixed),
                            Dimension::Depth => (self.depth.value, self.depth.mixed),
                            Dimension::Height => (self.height.value, self.height.mixed),
                        };
                        let mut edited = strings.centimeter_to_unit(centimeters);
                        let changed = right_row(ui, mixed_label(label, mixed), |ui| {
                            theme::spinner_decimals_with_precision(
                                ui,
                                SIZE_SPINNER_WIDTH,
                                &mut edited,
                                strings.centimeter_to_unit(minimum)
                                    ..=strings.centimeter_to_unit(maximum),
                                strings.length_step(),
                                strings.length_min_decimals(),
                                Some(strings.length_max_decimals()),
                                mixed,
                            )
                            .changed()
                        });
                        if changed {
                            self.set_dimension(dimension, strings.unit_to_centimeter(edited));
                        }
                    }
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.add_space(-4.0);
                    let deformable = self.deformable;
                    ui.add_enabled_ui(deformable, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(3.0);
                            theme::checkbox(
                                ui,
                                &mut self.proportional,
                                strings.text(HOME_FURNITURE_PANEL, "keepProportionsCheckBox.text"),
                            );
                        });
                    });
                });
                // Java exposes openings or posture according to the model joint names.
                if self.deformation_model.is_some() {
                    ui.add_space(2.0);
                    let mut open_deformation = false;
                    ui.vertical_centered(|ui| {
                        open_deformation = theme::button_sized(
                            ui,
                            128.0,
                            strings.text(
                                HOME_FURNITURE_PANEL,
                                if self
                                    .deformation_model
                                    .as_ref()
                                    .is_some_and(|model| model.is_mannequin())
                                {
                                    "mannequinTransformationsButton.text"
                                } else {
                                    "modelTransformationsButton.text"
                                },
                            ),
                        )
                        .clicked();
                    });
                    if open_deformation {
                        self.open_deformation_dialog();
                    }
                }
            },
        )
    }

    fn show_paint(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        min_height: f32,
    ) -> f32 {
        grid_fieldset_width(
            ui,
            strings.text(HOME_FURNITURE_PANEL, "colorAndTexturePanel.title"),
            min_height,
            164.0,
            4.0,
            |ui| {
                let texturable = self.texturable;
                ui.add_enabled_ui(texturable, |ui| {
                    let choice = (!self.paint.mixed).then_some(self.paint.value);
                    if theme::radio(
                        ui,
                        choice == Some(FurniturePaintChoice::Default),
                        strings.text(
                            HOME_FURNITURE_PANEL,
                            "defaultColorAndTextureRadioButton.text",
                        ),
                    )
                    .clicked()
                    {
                        self.paint.set(FurniturePaintChoice::Default);
                    }
                    ui.add_space(3.0);
                    // Java puts the radio buttons and their editors in two grid
                    // columns, so every swatch starts at the same offset and
                    // fills the rest of the cell.
                    let button_width = 78.0;
                    let color = color32_from_java(self.color);
                    if self.paint_row(
                        ui,
                        strings.text(HOME_FURNITURE_PANEL, "colorRadioButton.text"),
                        choice == Some(FurniturePaintChoice::Color),
                        FurniturePaintChoice::Color,
                        |ui| {
                            theme::color_preview_sized(
                                ui,
                                button_width,
                                color,
                                Vec2::new(24.0, 9.0),
                            )
                            .clicked()
                        },
                    ) {
                        // Java only switches the paint mode once the chooser is
                        // accepted, so cancelling is a no-op.
                        self.open_color_dialog();
                    }
                    ui.add_space(5.0);
                    let texture_swatch = self
                        .texture
                        .as_ref()
                        .map_or(TEXTURE_SWATCH_FALLBACK, texture_swatch_color);
                    let texture_image = self.texture.clone().and_then(|texture| {
                        self.texture_images
                            .texture(ui.ctx(), &texture.image)
                            .map(egui::TextureHandle::id)
                    });
                    if self.paint_row(
                        ui,
                        strings.text(HOME_FURNITURE_PANEL, "textureRadioButton.text"),
                        choice == Some(FurniturePaintChoice::Texture),
                        FurniturePaintChoice::Texture,
                        |ui| {
                            theme::texture_preview_sized(
                                ui,
                                button_width,
                                texture_swatch,
                                texture_image,
                                Vec2::new(12.0, 12.0),
                            )
                            .clicked()
                        },
                    ) {
                        self.open_texture_dialog();
                    }
                    ui.add_space(5.0);
                    let finish_texture = finish_swatch_texture(self.finish.as_ref());
                    let finish_swatch = finish_texture
                        .as_ref()
                        .map_or(TEXTURE_SWATCH_FALLBACK, texture_swatch_color);
                    let finish_image = finish_texture.as_ref().and_then(|texture| {
                        self.texture_images
                            .texture(ui.ctx(), &texture.image)
                            .map(egui::TextureHandle::id)
                    });
                    let finish_pending = self.finish_pick_pending;
                    let open_finish = ui
                        .add_enabled_ui(!finish_pending, |ui| {
                            self.paint_row(
                                ui,
                                FINISH_RADIO_LABEL,
                                choice == Some(FurniturePaintChoice::Finish),
                                FurniturePaintChoice::Finish,
                                |ui| {
                                    theme::texture_preview_sized(
                                        ui,
                                        button_width,
                                        finish_swatch,
                                        finish_image,
                                        Vec2::new(12.0, 12.0),
                                    )
                                    .clicked()
                                },
                            )
                        })
                        .inner;
                    if open_finish {
                        self.open_finish_picker();
                    }
                    ui.add_space(5.0);
                    let materials_available = !self.model_materials.is_empty();
                    let open_materials = ui
                        .add_enabled_ui(materials_available, |ui| {
                            self.paint_row(
                                ui,
                                strings
                                    .text(HOME_FURNITURE_PANEL, "modelMaterialsRadioButton.text"),
                                choice == Some(FurniturePaintChoice::ModelMaterials),
                                FurniturePaintChoice::ModelMaterials,
                                |ui| {
                                    theme::button_sized(
                                        ui,
                                        button_width,
                                        strings
                                            .text(MODEL_MATERIALS_COMPONENT, "modifyButton.text"),
                                    )
                                    .clicked()
                                },
                            )
                        })
                        .inner;
                    if open_materials {
                        self.open_materials_dialog();
                    }
                });
                ui.expand_to_include_y(ui.min_rect().bottom() + 2.0);
            },
        )
    }

    /// One `radio button + editor` row of Java's color and texture panel.
    /// Returns whether the editor was activated.
    fn paint_row(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        selected: bool,
        choice: FurniturePaintChoice,
        editor: impl FnOnce(&mut egui::Ui) -> bool,
    ) -> bool {
        let mut activated = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let radio = theme::radio(ui, selected, label);
            if radio.clicked() {
                self.paint.set(choice);
            }
            // Java's grid keeps every editor in the same column, so pad the
            // radio out to a fixed width instead of hugging its label.
            ui.add_space((PAINT_LABEL_WIDTH - radio.rect.width()).max(6.0));
            activated = editor(ui);
        });
        activated
    }

    fn show_shininess(
        &mut self,
        ui: &mut egui::Ui,
        strings: &PlanDialogLocalization,
        min_height: f32,
    ) -> f32 {
        grid_fieldset_width(
            ui,
            strings.text(HOME_FURNITURE_PANEL, "shininessPanel.title"),
            min_height,
            80.0,
            0.0,
            |ui| {
                let enabled = self.texturable
                    && (self.paint.mixed
                        || self.paint.value != FurniturePaintChoice::ModelMaterials);
                ui.add_enabled_ui(enabled, |ui| {
                    ui.add_space(4.0);
                    for (choice, label) in [
                        (
                            FurnitureShininessChoice::Default,
                            strings.text(HOME_FURNITURE_PANEL, "defaultShininessRadioButton.text"),
                        ),
                        (
                            FurnitureShininessChoice::Matt,
                            strings.text(HOME_FURNITURE_PANEL, "mattRadioButton.text"),
                        ),
                        (
                            FurnitureShininessChoice::Shiny,
                            strings.text(HOME_FURNITURE_PANEL, "shinyRadioButton.text"),
                        ),
                    ] {
                        let selected =
                            enabled && !self.shininess.mixed && self.shininess.value == choice;
                        if theme::radio(ui, selected, label).clicked() {
                            self.shininess.set(choice);
                        }
                        ui.add_space(10.0);
                    }
                });
            },
        )
    }

    /// Shows the dedicated color chooser used by the color swatch. Returning
    /// `true` tells the parent dialog to consume Escape and other modal input.
    fn show_color_dialog(&mut self, ctx: &egui::Context, strings: &PlanDialogLocalization) -> bool {
        let Some(mut dialog) = self.color_dialog.take() else {
            return false;
        };
        match show_color_picker(
            ctx,
            "furniture_color_dialog",
            strings.text(HOME_FURNITURE_PANEL, "colorDialog.title"),
            &mut dialog,
            strings,
        ) {
            PickerAction::Ok => {
                self.color = dialog.color();
                self.paint.set(FurniturePaintChoice::Color);
            }
            PickerAction::Cancel => {}
            PickerAction::None => self.color_dialog = Some(dialog),
        }
        true
    }

    fn show_texture_dialog(
        &mut self,
        ctx: &egui::Context,
        strings: &PlanDialogLocalization,
    ) -> bool {
        let Some(mut dialog) = self.texture_dialog.take() else {
            return false;
        };
        // The image cache is moved out so the available-texture list can stay
        // borrowed immutably beside it.
        let mut images = std::mem::take(&mut self.texture_images);
        let action = show_texture_picker(
            ctx,
            "furniture_texture_dialog",
            strings.text(HOME_FURNITURE_CONTROLLER, "textureTitle"),
            &mut dialog,
            &self.available_textures,
            &self.texture_catalog_labels,
            &self.editable_texture_images,
            &mut images,
            strings,
        );
        self.texture_images = images;
        match action {
            PickerAction::Ok => {
                self.texture = dialog.selected;
                self.paint.set(FurniturePaintChoice::Texture);
            }
            PickerAction::Cancel => {}
            PickerAction::None => self.texture_dialog = Some(dialog),
        }
        true
    }

    fn show_materials_dialog(
        &mut self,
        ctx: &egui::Context,
        strings: &PlanDialogLocalization,
    ) -> bool {
        let Some(mut dialog) = self.materials_dialog.take() else {
            return false;
        };
        let mut action = PickerAction::None;
        let mut open_color = false;
        let mut open_texture = false;
        let mut paint_changed = false;
        let mut changed_shininess = None;
        // Moved out so the swatch painter can borrow it inside the modal closure.
        let mut material_images = std::mem::take(&mut self.texture_images);
        theme::modal(egui::Id::new("furniture_materials_dialog"))
            .java_style()
            .show(ctx, |ui| {
                theme::apply(ui);
                if theme::title_bar(
                    ui,
                    strings.text(HOME_FURNITURE_CONTROLLER, "modelMaterialsTitle"),
                ) {
                    action = PickerAction::Cancel;
                }
                theme::body(ui, |ui| {
                    // Java lays the panel out as three columns: the model preview,
                    // the material list and the color and texture editor.
                    ui.add_space(15.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 15.0;
                        ui.vertical(|ui| {
                            ui.set_width(MATERIALS_PREVIEW_SIZE);
                            theme::label(
                                ui,
                                strings.text(MODEL_MATERIALS_COMPONENT, "previewLabel.text"),
                            );
                            ui.add_space(2.0);
                            show_materials_preview(ui, &mut dialog, &mut material_images);
                        });
                        ui.vertical(|ui| {
                            // Swing sizes the list from its renderer, capped at 200 px.
                            // Include the icon, icon gap and cell / scroll-pane insets.
                            let list_width = dialog.materials.iter().fold(
                                MATERIALS_LIST_WIDTH,
                                |width, material| {
                                    let text = ui.painter().layout_no_wrap(
                                        material.name.clone(),
                                        egui::FontId::proportional(theme::FONT_SIZE),
                                        theme::palette().text,
                                    );
                                    width.max(text.size().x + MATERIAL_SWATCH_SIZE + 18.0)
                                },
                            );
                            ui.set_width(list_width.min(200.0).ceil());
                            ui.add(
                                egui::Label::new(
                                    strings.text(MODEL_MATERIALS_COMPONENT, "materialsLabel.text"),
                                )
                                .extend(),
                            );
                            ui.add_space(2.0);
                            show_materials_list(ui, &mut dialog, &mut material_images);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(MATERIALS_EDITOR_WIDTH);
                            theme::label(
                                ui,
                                strings
                                    .text(MODEL_MATERIALS_COMPONENT, "colorAndTextureLabel.text"),
                            );
                            ui.add_space(1.0);
                            let selected = dialog.selected;
                            let enabled = dialog.materials.get(selected).is_some();
                            let default_color = dialog
                                .preview
                                .default_colors
                                .get(selected)
                                .copied()
                                .map_or(Color32::WHITE, |color| {
                                    color32_from_java(color | 0xff_000000)
                                });
                            ui.add_enabled_ui(enabled, |ui| {
                                let material = dialog.materials.get(selected);
                                let unchanged =
                                    dialog.editor_paint == MaterialPaintChoice::Unchanged;
                                if theme::radio(
                                    ui,
                                    unchanged,
                                    strings.text(
                                        MODEL_MATERIALS_COMPONENT,
                                        "defaultColorAndTextureRadioButton.text",
                                    ),
                                )
                                .clicked()
                                {
                                    dialog.editor_paint = MaterialPaintChoice::Unchanged;
                                    paint_changed = true;
                                }
                                ui.add_space(2.0);
                                if theme::radio(
                                    ui,
                                    dialog.editor_paint == MaterialPaintChoice::Invisible,
                                    strings.text(
                                        MODEL_MATERIALS_COMPONENT,
                                        "invisibleRadioButton.text",
                                    ),
                                )
                                .clicked()
                                {
                                    dialog.editor_paint = MaterialPaintChoice::Invisible;
                                    paint_changed = true;
                                }
                                ui.add_space(2.0);
                                let colored = dialog.editor_paint == MaterialPaintChoice::Color;
                                let color =
                                    dialog.editor_color.map_or(default_color, color32_from_java);
                                let clicks = material_row(
                                    ui,
                                    strings
                                        .text(MODEL_MATERIALS_COMPONENT, "colorRadioButton.text"),
                                    colored,
                                    |ui| {
                                        theme::color_preview_sized(
                                            ui,
                                            MATERIAL_EDITOR_SWATCH_WIDTH,
                                            color,
                                            Vec2::new(24.0, 12.0),
                                        )
                                        .clicked()
                                    },
                                );
                                if clicks.radio {
                                    dialog.editor_paint = MaterialPaintChoice::Color;
                                    paint_changed = true;
                                }
                                if clicks.editor {
                                    open_color = true;
                                }
                                ui.add_space(2.0);
                                let textured = dialog.editor_paint == MaterialPaintChoice::Texture;
                                let texture_color = dialog
                                    .editor_texture
                                    .as_ref()
                                    .map_or(Color32::WHITE, texture_swatch_color);
                                let texture_image =
                                    dialog.editor_texture.clone().and_then(|texture| {
                                        material_images
                                            .material_thumbnail(ui.ctx(), &texture.image)
                                            .map(egui::TextureHandle::id)
                                    });
                                let texture_clicks = material_row(
                                    ui,
                                    strings
                                        .text(MODEL_MATERIALS_COMPONENT, "textureRadioButton.text"),
                                    textured,
                                    |ui| {
                                        theme::texture_preview_sized(
                                            ui,
                                            MATERIAL_EDITOR_SWATCH_WIDTH,
                                            texture_color,
                                            texture_image,
                                            Vec2::splat(12.0),
                                        )
                                        .clicked()
                                    },
                                );
                                if texture_clicks.radio {
                                    dialog.editor_paint = MaterialPaintChoice::Texture;
                                    paint_changed = true;
                                }
                                if texture_clicks.editor {
                                    open_texture = true;
                                }
                                ui.add_space(16.0);
                                theme::label(
                                    ui,
                                    strings.text(MODEL_MATERIALS_COMPONENT, "shininessLabel.text"),
                                );
                                ui.add_space(2.0);
                                let mut shininess = material
                                    .and_then(|material| material.shininess)
                                    .or_else(|| {
                                        dialog.preview.default_shininess.get(selected).copied()
                                    })
                                    .unwrap_or(0.0)
                                    * 128.0;
                                let slider = material_shininess_slider(ui, &mut shininess);
                                if slider.changed() {
                                    changed_shininess = Some(shininess / 128.0);
                                }
                                ui.horizontal(|ui| {
                                    theme::label(
                                        ui,
                                        strings.text(MODEL_MATERIALS_COMPONENT, "mattLabel.text"),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        theme::label(
                                            ui,
                                            strings
                                                .text(MODEL_MATERIALS_COMPONENT, "shinyLabel.text"),
                                        );
                                    });
                                });
                            });
                        });
                    });
                    ui.add_space(12.0);
                    // Match the Windows Java dialog's right-aligned actions.
                    ui.horizontal(|ui| {
                        let span = ACTION_BUTTON_WIDTH * 2.0 + ui.spacing().item_spacing.x;
                        ui.add_space((ui.available_width() - span).max(0.0));
                        if theme::primary_button_sized(ui, ACTION_BUTTON_WIDTH, &strings.ok)
                            .clicked()
                            || (dialog.color_dialog.is_none()
                                && dialog.texture_dialog.is_none()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            action = PickerAction::Ok;
                        }
                        if theme::button_sized(ui, ACTION_BUTTON_WIDTH, &strings.cancel).clicked() {
                            action = PickerAction::Cancel;
                        }
                    });
                    ui.expand_to_include_y(ui.min_rect().bottom() + 3.0);
                });
            });
        self.texture_images = material_images;
        if paint_changed {
            dialog.apply_material_paint();
        }
        if let Some(shininess) = changed_shininess {
            for &index in &dialog.selected_slots {
                dialog.materials[index].shininess = Some(shininess);
            }
        }
        if open_color {
            dialog.color_dialog = Some(FurnitureColorDialogState::new(
                dialog.editor_color.unwrap_or(0xff_ffffff),
            ));
        }
        if open_texture {
            dialog.texture_dialog = Some(FurnitureTextureDialogState::new(
                dialog.editor_texture.clone(),
            ));
        }
        if let Some(mut color_dialog) = dialog.color_dialog.take() {
            match show_color_picker(
                ctx,
                "material_color_dialog",
                strings.text(MODEL_MATERIALS_COMPONENT, "colorDialog.title"),
                &mut color_dialog,
                strings,
            ) {
                PickerAction::Ok => {
                    dialog.editor_color = Some(color_dialog.color());
                    dialog.editor_paint = MaterialPaintChoice::Color;
                    dialog.apply_material_paint();
                }
                PickerAction::Cancel => {}
                PickerAction::None => dialog.color_dialog = Some(color_dialog),
            }
            action = PickerAction::None;
        }
        if let Some(mut texture_dialog) = dialog.texture_dialog.take() {
            let mut images = std::mem::take(&mut self.texture_images);
            let picked = show_texture_picker(
                ctx,
                "material_texture_dialog",
                strings.text(HOME_FURNITURE_CONTROLLER, "textureTitle"),
                &mut texture_dialog,
                &self.available_textures,
                &self.texture_catalog_labels,
                &self.editable_texture_images,
                &mut images,
                strings,
            );
            self.texture_images = images;
            match picked {
                PickerAction::Ok => {
                    dialog.editor_texture = texture_dialog.selected;
                    dialog.editor_paint = MaterialPaintChoice::Texture;
                    dialog.apply_material_paint();
                }
                PickerAction::Cancel => {}
                PickerAction::None => dialog.texture_dialog = Some(texture_dialog),
            }
            action = PickerAction::None;
        }

        match action {
            PickerAction::Ok => {
                self.model_materials = dialog.materials;
                self.paint.set(FurniturePaintChoice::ModelMaterials);
            }
            PickerAction::Cancel => {}
            PickerAction::None => self.materials_dialog = Some(dialog),
        }
        true
    }
}

fn material_shininess_slider(ui: &mut egui::Ui, value: &mut f32) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 21.0),
        egui::Sense::click_and_drag(),
    );
    let left = rect.left() + 15.0;
    let right = rect.right() - 15.0;
    if (response.clicked() || response.dragged())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        *value = ((pointer.x - left) / (right - left) * 128.0)
            .round()
            .clamp(0.0, 128.0);
        response.request_focus();
        response.mark_changed();
    }
    if response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
        let delta = ui.input(|input| {
            i32::from(input.key_pressed(egui::Key::ArrowRight))
                - i32::from(input.key_pressed(egui::Key::ArrowLeft))
        });
        if delta != 0 {
            *value = (*value + delta as f32).clamp(0.0, 128.0);
            response.mark_changed();
        }
    }
    let y = rect.top() + 8.0;
    ui.painter().line_segment(
        [egui::pos2(left, y), egui::pos2(right, y)],
        egui::Stroke::new(6.0, theme::palette().control_background),
    );
    for tick in 0..=8 {
        let x = egui::lerp(left..=right, tick as f32 / 8.0);
        ui.painter().line_segment(
            [egui::pos2(x, y + 12.0), egui::pos2(x, y + 19.0)],
            egui::Stroke::new(0.6, theme::palette().control_border),
        );
    }
    let center = egui::pos2(egui::lerp(left..=right, *value / 128.0), y);
    ui.painter().line_segment(
        [egui::pos2(left, y), center],
        egui::Stroke::new(6.0, theme::palette().accent),
    );
    ui.painter()
        .circle_filled(center, 6.5, theme::palette().button_background);
    ui.painter().circle_stroke(
        center,
        6.5,
        egui::Stroke::new(1.2, theme::palette().accent_hovered),
    );
    response
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickerAction {
    None,
    Ok,
    Cancel,
}

pub(crate) fn show_color_picker(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    dialog: &mut FurnitureColorDialogState,
    strings: &PlanDialogLocalization,
) -> PickerAction {
    let mut action = PickerAction::None;
    theme::modal(egui::Id::new(id))
        .java_style()
        .show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(606.0);
            if theme::title_bar(ui, title) {
                action = PickerAction::Cancel;
            }
            theme::body(ui, |ui| {
                match color_chooser::show(ui, &mut dialog.chooser, &strings.ok, &strings.cancel) {
                    ColorChooserAction::Ok => action = PickerAction::Ok,
                    ColorChooserAction::Cancel => action = PickerAction::Cancel,
                    ColorChooserAction::None => {}
                }
            });
        });
    action
}

pub(crate) fn show_texture_picker(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    dialog: &mut FurnitureTextureDialogState,
    available: &[HomeTexture],
    labels: &std::collections::BTreeMap<String, String>,
    editable_images: &[sh3d_core::ContentProperty],
    images: &mut TextureImageCache,
    strings: &PlanDialogLocalization,
) -> PickerAction {
    let mut action = PickerAction::None;
    theme::modal(egui::Id::new(id))
        .java_style()
        .show(ctx, |ui| {
            theme::apply(ui);
            ui.set_width(TEXTURE_PICKER_WIDTH);
            if theme::title_bar(ui, title) {
                action = PickerAction::Cancel;
            }
            theme::body(ui, |ui| {
                ui.add_space(14.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(TEXTURE_LIST_WIDTH);
                        theme::label(
                            ui,
                            strings.text(TEXTURE_CHOICE, "availableTexturesLabel.text"),
                        );
                        ui.add_space(2.0);
                        if texture_list(ui, dialog, available, labels, images) {
                            action = PickerAction::Ok;
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 1.0;
                            theme::label(ui, strings.text(TEXTURE_CHOICE, "searchLabel.text"));
                            theme::text_field(ui, TEXTURE_LIST_WIDTH - 40.0, &mut dialog.search);
                        });
                    });
                    ui.add_space(9.0);
                    ui.vertical(|ui| {
                        ui.set_width(TEXTURE_SIDE_WIDTH);
                        theme::label(ui, strings.text(TEXTURE_CHOICE, "chosenTextureLabel.text"));
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.add_space((TEXTURE_SIDE_WIDTH - TEXTURE_PREVIEW_SIZE) / 2.0);
                            chosen_texture_preview(ui, dialog.selected.as_ref(), images);
                        });
                        ui.add_space(4.0);
                        texture_transform_rows(ui, dialog, strings);
                        let separator_y = ui.cursor().top() - 1.0;
                        ui.painter().hline(
                            ui.max_rect().x_range(),
                            separator_y,
                            egui::Stroke::new(1.0, theme::palette().fieldset_border),
                        );
                        ui.add_space(8.0);
                        // Java enables Modify/Delete only for user-imported textures.
                        ui.vertical_centered(|ui| {
                            if theme::button_sized(
                                ui,
                                90.0,
                                strings.text(TEXTURE_CHOICE, "importTextureButton.text"),
                            )
                            .clicked()
                            {
                                dialog.catalog_request = Some(TextureCatalogRequest::Import);
                            }
                        });
                        ui.add_space(2.0);
                        for (modify, label) in [
                            (
                                true,
                                strings.text(TEXTURE_CHOICE, "modifyTextureButton.text"),
                            ),
                            (
                                false,
                                strings.text(TEXTURE_CHOICE, "deleteTextureButton.text"),
                            ),
                        ] {
                            ui.vertical_centered(|ui| {
                                let editable = dialog.selected.as_ref().is_some_and(|texture| {
                                    editable_images.contains(&texture.image)
                                });
                                if ui
                                    .add_enabled_ui(editable, |ui| {
                                        theme::button_sized(ui, 90.0, label)
                                    })
                                    .inner
                                    .clicked()
                                {
                                    if modify {
                                        dialog.catalog_request = dialog
                                            .selected
                                            .clone()
                                            .map(TextureCatalogRequest::Modify);
                                    } else {
                                        dialog.confirm_delete = true;
                                    }
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
                });
                let recent_key = egui::Id::new("furniture_recent_textures");
                let mut recent = ui
                    .ctx()
                    .data(|data| data.get_temp::<Vec<HomeTexture>>(recent_key))
                    .unwrap_or_default();
                if !recent.is_empty() {
                    ui.add_space(7.0);
                    furniture_fieldset_insets(ui, "Recent textures", 9, 2, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().interact_size.y = 18.0;
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let width = recent.len().min(15) as f32 * 20.0;
                            ui.add_space(((ui.available_width() - width) * 0.5).max(0.0));
                            for texture in &recent {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::click());
                                paint_texture_swatch(ui, rect, texture, images);
                                let response = response.on_hover_text(&texture.name);
                                if response.clicked() {
                                    dialog.select(texture);
                                }
                                if response.double_clicked() {
                                    action = PickerAction::Ok;
                                }
                            }
                        });
                    });
                }
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if theme::button_sized(ui, 72.0, &strings.cancel).clicked() {
                            action = PickerAction::Cancel;
                        }
                        if theme::primary_button_sized(ui, 72.0, &strings.ok).clicked()
                            || matches!(action, PickerAction::Ok)
                            || (!dialog.confirm_delete
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            if let Some(texture) = &dialog.selected {
                                let mut texture = texture.clone();
                                texture.image = images.persistent_locator(&texture.image);
                                recent.retain(|candidate| {
                                    images.persistent_locator(&candidate.image) != texture.image
                                });
                                recent.insert(0, texture);
                                recent.truncate(15);
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(recent_key, recent));
                                crate::picker_history::changed(ui.ctx());
                            }
                            action = PickerAction::Ok;
                        }
                    });
                });
                ui.expand_to_include_y(ui.min_rect().bottom() + 3.0);
            });
        });
    if dialog.confirm_delete {
        theme::modal(egui::Id::new("delete_catalog_texture"))
            .java_style()
            .show(ctx, |ui| {
                theme::apply(ui);
                ui.set_width(320.0);
                if theme::title_bar(ui, "Delete texture") {
                    dialog.confirm_delete = false;
                }
                ui.label("Delete the selected texture from the catalog?");
                theme::footer(
                    ui,
                    |_| {},
                    |ui| {
                        if theme::button(ui, &strings.cancel).clicked() {
                            dialog.confirm_delete = false;
                        }
                        if theme::primary_button_sized(ui, 74.0, "Delete").clicked() {
                            dialog.catalog_request =
                                dialog.selected.clone().map(TextureCatalogRequest::Delete);
                            dialog.confirm_delete = false;
                        }
                    },
                );
            });
        action = PickerAction::None;
    }
    action
}

/// Java's available-textures list: one row per texture, each showing the real
/// texture image beside its name inside a focus-bordered white list box.
fn texture_list(
    ui: &mut egui::Ui,
    dialog: &mut FurnitureTextureDialogState,
    available: &[HomeTexture],
    labels: &std::collections::BTreeMap<String, String>,
    images: &mut TextureImageCache,
) -> bool {
    let mut accepted = false;
    let (outer, _) = ui.allocate_exact_size(
        Vec2::new(TEXTURE_LIST_WIDTH, TEXTURE_LIST_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(outer, 0.0, theme::palette().field_background);
    ui.painter().rect_stroke(
        outer,
        0.0,
        egui::Stroke::new(1.0, theme::palette().field_focus_border),
        egui::StrokeKind::Inside,
    );

    let needle = dialog.search.trim().to_lowercase();
    let display_name = |texture: &HomeTexture| {
        labels
            .get(&texture.image.0)
            .cloned()
            .unwrap_or_else(|| texture.name.clone())
    };
    let mut matches = available
        .iter()
        .filter(|texture| {
            needle.is_empty() || display_name(texture).to_lowercase().contains(&needle)
        })
        .cloned()
        .collect::<Vec<_>>();
    matches.sort_by_cached_key(|texture| display_name(texture).to_lowercase());

    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(outer.shrink(2.0))
            .layout(Layout::top_down(Align::Min)),
    );
    child.spacing_mut().item_spacing = Vec2::ZERO;
    egui::ScrollArea::vertical()
        .id_salt("texture-list")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            for texture in &matches {
                let selected = dialog
                    .selected
                    .as_ref()
                    .is_some_and(|current| same_catalog_texture(current, texture));
                let response = texture_row(ui, texture, &display_name(texture), selected, images);
                if selected && dialog.scroll_to_selection {
                    response.scroll_to_me(Some(Align::Center));
                    dialog.scroll_to_selection = false;
                }
                if response.clicked() {
                    dialog.select(texture);
                }
                accepted |= response.double_clicked();
            }
        });
    accepted
}

fn texture_row(
    ui: &mut egui::Ui,
    texture: &HomeTexture,
    label: &str,
    selected: bool,
    images: &mut TextureImageCache,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, TEXTURE_ROW_HEIGHT), egui::Sense::click());
    let swatch = Rect::from_min_size(
        egui::pos2(rect.left() + 14.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(theme::FONT_SIZE),
        theme::palette().text,
    );
    if selected {
        let highlight = Rect::from_min_max(
            swatch.left_top() - Vec2::new(4.0, 0.0),
            egui::pos2(
                (swatch.right() + 5.0 + text.size().x).min(rect.right()),
                swatch.bottom(),
            ),
        );
        ui.painter()
            .rect_filled(highlight, 2.0, theme::palette().control_background);
        ui.painter().rect_stroke(
            highlight,
            2.0,
            egui::Stroke::new(2.0, theme::palette().field_focus_border),
            egui::StrokeKind::Inside,
        );
    }
    paint_texture_swatch(ui, swatch, texture, images);
    ui.painter().galley(
        egui::pos2(swatch.right() + 4.0, rect.center().y - text.size().y / 2.0),
        text,
        theme::palette().text,
    );
    response
}

/// Paints a texture image into `rect`, falling back to the hashed swatch while
/// the image is missing or still decoding.
fn paint_texture_swatch(
    ui: &mut egui::Ui,
    rect: Rect,
    texture: &HomeTexture,
    images: &mut TextureImageCache,
) {
    let handle = images.texture(ui.ctx(), &texture.image).cloned();
    let painter = ui.painter();
    match handle {
        Some(handle) => {
            painter.image(
                handle.id(),
                rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            painter.rect_filled(rect, 0.0, texture_swatch_color(texture));
        }
    }
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, Color32::from_gray(0x88)),
        egui::StrokeKind::Inside,
    );
}

/// Java fits one image in this box. Offsets wrap within that image and rotation
/// rotates its rectangle; scale changes the applied texture, not this preview.
fn chosen_texture_preview(
    ui: &mut egui::Ui,
    texture: Option<&HomeTexture>,
    images: &mut TextureImageCache,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(TEXTURE_PREVIEW_SIZE), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme::palette().faint_background);

    if let Some(texture) = texture {
        let handle = images.texture(ui.ctx(), &texture.image).cloned();
        if let Some(handle) = handle {
            paint_chosen_texture(ui, rect, texture, &handle);
        } else {
            ui.painter()
                .rect_filled(rect.shrink(1.0), 0.0, texture_swatch_color(texture));
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &texture.name,
                egui::FontId::proportional(theme::FONT_SIZE),
                Color32::from_gray(0x30),
            );
        }
    }

    let edge = rect.shrink(0.5);
    ui.painter().line_segment(
        [edge.left_bottom(), edge.left_top()],
        egui::Stroke::new(1.0, Color32::from_gray(128)),
    );
    ui.painter().line_segment(
        [edge.left_top(), edge.right_top()],
        egui::Stroke::new(1.0, Color32::from_gray(128)),
    );
    ui.painter().line_segment(
        [edge.right_top(), edge.right_bottom()],
        egui::Stroke::new(1.0, Color32::WHITE),
    );
    ui.painter().line_segment(
        [edge.right_bottom(), edge.left_bottom()],
        egui::Stroke::new(1.0, Color32::WHITE),
    );
}

/// Match TextureChoiceComponent's ScaledImageComponent, including the image
/// aspect ratio and the second clip applied before rotating the image.
fn paint_chosen_texture(
    ui: &mut egui::Ui,
    rect: Rect,
    texture: &HomeTexture,
    handle: &egui::TextureHandle,
) {
    let inner = rect.shrink(2.0);
    let pixels = handle.size_vec2();
    let size = pixels * (inner.width() / pixels.x).min(inner.height() / pixels.y);
    let bounds = Rect::from_center_size(egui::Pos2::ZERO, size);
    let angle = if texture.fitting_area {
        0.0
    } else {
        texture.angle
    };
    let (sin, cos) = angle.sin_cos();
    let center = rect.center();
    let offset = if texture.fitting_area {
        Vec2::ZERO
    } else {
        Vec2::new(texture.x_offset * size.x, -texture.y_offset * size.y)
    };
    let painter = ui.painter().with_clip_rect(inner);
    let rotate =
        |point: Vec2| Vec2::new(point.x * cos - point.y * sin, point.x * sin + point.y * cos);

    for row in -1..=1 {
        for column in -1..=1 {
            let origin =
                bounds.min + Vec2::new(column as f32 * size.x, row as f32 * size.y) + offset;
            let clipped = Rect::from_min_size(origin, size).intersect(bounds);
            if !clipped.is_positive() {
                continue;
            }
            let mut mesh = egui::Mesh::with_texture(handle.id());
            let corners = [
                clipped.left_top(),
                clipped.right_top(),
                clipped.right_bottom(),
                clipped.left_bottom(),
            ];
            for corner in corners {
                let uv = (corner - origin) / size;
                mesh.colored_vertex(center + rotate(corner.to_vec2()), Color32::WHITE);
                let index = mesh.vertices.len() - 1;
                mesh.vertices[index].uv = egui::pos2(uv.x, uv.y);
            }
            let base = (mesh.vertices.len() - 4) as u32;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

fn texture_transform_rows(
    ui: &mut egui::Ui,
    dialog: &mut FurnitureTextureDialogState,
    strings: &PlanDialogLocalization,
) {
    let previous_spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 9.0;
    let [x_offset, y_offset, angle, scale] = dialog.empty_transform;
    let mut empty = HomeTexture {
        catalog_id: None,
        name: String::new(),
        creator: None,
        image: sh3d_core::ContentProperty(String::new()),
        width: 1.0,
        height: 1.0,
        x_offset,
        y_offset,
        angle,
        scale,
        fitting_area: false,
        left_to_right_oriented: true,
    };
    let texture = dialog.selected.as_mut().unwrap_or(&mut empty);
    for (key, offset) in [
        ("xOffsetLabel.text", &mut texture.x_offset),
        ("yOffsetLabel.text", &mut texture.y_offset),
    ] {
        let mut percent = *offset * 100.0;
        if right_row(ui, strings.text(TEXTURE_CHOICE, key).to_owned(), |ui| {
            theme::spinner(ui, 100.0, &mut percent, 0.0..=100.0, 5.0).changed()
        }) {
            *offset = percent / 100.0;
        }
    }
    let mut angle = texture.angle.to_degrees();
    if right_row(
        ui,
        strings.text(TEXTURE_CHOICE, "angleLabel.text").to_owned(),
        |ui| {
            theme::spinner_decimals(ui, 100.0, &mut angle, -360.0..=720.0, 15.0, Some(0)).changed()
        },
    ) {
        texture.angle = angle.rem_euclid(360.0).to_radians();
    }
    let mut scale = texture.scale * 100.0;
    if right_row(
        ui,
        strings.text(TEXTURE_CHOICE, "scaleLabel.text").to_owned(),
        |ui| theme::spinner(ui, 100.0, &mut scale, 1.0..=10_000.0, 5.0).changed(),
    ) {
        texture.scale = scale / 100.0;
    }
    dialog.empty_transform = [
        texture.x_offset,
        texture.y_offset,
        texture.angle,
        texture.scale,
    ];
    ui.spacing_mut().item_spacing.y = previous_spacing;
}

/// Two textures are the same catalog entry when they share an id, or — for
/// textures a home carries without one — the same name and image.
fn same_catalog_texture(left: &HomeTexture, right: &HomeTexture) -> bool {
    match (left.catalog_id.as_deref(), right.catalog_id.as_deref()) {
        (Some(left_id), Some(right_id)) => left_id == right_id,
        _ => left.name == right.name && left.image == right.image,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    Width,
    Depth,
    Height,
}

trait MapMixed<T> {
    fn map_value<U>(self, map: impl FnOnce(T) -> U) -> MixedValue<U>;
}

impl<T> MapMixed<T> for MixedValue<T> {
    fn map_value<U>(self, map: impl FnOnce(T) -> U) -> MixedValue<U> {
        MixedValue {
            value: map(self.value),
            mixed: self.mixed,
            edited: self.edited,
        }
    }
}

fn mixed<'a, T: Clone + Default + PartialEq + 'a>(
    pieces: &[&'a HomePieceOfFurniture],
    value: impl Fn(&'a HomePieceOfFurniture) -> &'a T,
) -> MixedValue<T> {
    MixedValue::from_values(pieces.iter().map(|piece| value(piece))).expect("nonempty selection")
}

fn map_edit(value: &MixedValue<f32>, map: impl FnOnce(f32) -> f32) -> EditValue<f32> {
    if value.edited {
        EditValue::Set(map(value.value))
    } else {
        EditValue::Keep
    }
}

fn selected_furniture(home: &Home) -> Vec<&HomePieceOfFurniture> {
    home.selected_item_ids()
        .iter()
        .filter_map(|id| find_piece(&home.furniture, id))
        .collect()
}

pub fn selected_home_furniture_count(home: &Home) -> usize {
    selected_furniture(home).len()
}

fn find_piece<'a>(
    pieces: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in pieces {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = find_piece(&piece.children, id) {
            return Some(found);
        }
    }
    None
}

fn collect_non_group_pieces<'a>(
    piece: &'a HomePieceOfFurniture,
    output: &mut Vec<&'a HomePieceOfFurniture>,
) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &piece.children {
            collect_non_group_pieces(child, output);
        }
    } else {
        output.push(piece);
    }
}

fn source_deformable(piece: &HomePieceOfFurniture) -> bool {
    if matches!(piece.kind, FurnitureKind::Group) {
        piece.children.iter().all(source_deformable)
            && piece.roll == 0.0
            && piece.pitch == 0.0
            && piece.transformations.is_empty()
    } else {
        piece.deformable && piece.transformations.is_empty()
    }
}

fn horizontal_rotation_state(
    roll: MixedValue<f32>,
    pitch: MixedValue<f32>,
) -> (MixedValue<HorizontalAxis>, MixedValue<f32>) {
    let ambiguous = (roll.mixed && pitch.mixed)
        || (!roll.mixed && !pitch.mixed && roll.value != 0.0 && pitch.value != 0.0)
        || (!roll.mixed && !pitch.mixed && roll.value == 0.0 && pitch.value == 0.0);
    if ambiguous {
        return (
            MixedValue {
                value: HorizontalAxis::Roll,
                mixed: true,
                edited: false,
            },
            MixedValue {
                value: 0.0,
                mixed: true,
                edited: false,
            },
        );
    }
    if (roll.mixed && !pitch.mixed && pitch.value == 0.0) || (!roll.mixed && roll.value != 0.0) {
        (
            MixedValue {
                value: HorizontalAxis::Roll,
                mixed: false,
                edited: false,
            },
            roll,
        )
    } else {
        (
            MixedValue {
                value: HorizontalAxis::Pitch,
                mixed: false,
                edited: false,
            },
            pitch,
        )
    }
}

fn paint_snapshot(piece: &HomePieceOfFurniture) -> PaintSnapshot {
    if let Some(color) = piece.color {
        PaintSnapshot::Color(color)
    } else if let Some((finish, maps)) = piece
        .texture
        .as_ref()
        .and_then(|_| finishes::read(piece, Surface::Furniture))
    {
        PaintSnapshot::Finish(finish, maps)
    } else if let Some(texture) = piece.texture.as_ref() {
        PaintSnapshot::Texture(texture.clone())
    } else if !piece.materials.is_empty() {
        PaintSnapshot::ModelMaterials(piece.materials.clone())
    } else {
        PaintSnapshot::Default
    }
}

struct PaintState {
    paint: MixedValue<FurniturePaintChoice>,
    color: u32,
    texture: Option<HomeTexture>,
    model_materials: Vec<HomeMaterial>,
    finish: Option<(Finish, FinishMaps)>,
}

fn paint_state(snapshot: MixedValue<PaintSnapshot>) -> PaintState {
    let choice = |value, mixed| MixedValue {
        value,
        mixed,
        edited: false,
    };
    let mut state = PaintState {
        paint: choice(FurniturePaintChoice::Default, snapshot.mixed),
        color: 0xff_ffffff,
        texture: None,
        model_materials: Vec::new(),
        finish: None,
    };
    if snapshot.mixed {
        return state;
    }
    match snapshot.value {
        PaintSnapshot::Default => {}
        PaintSnapshot::Color(color) => {
            state.paint = choice(FurniturePaintChoice::Color, false);
            state.color = color;
        }
        PaintSnapshot::Texture(texture) => {
            state.paint = choice(FurniturePaintChoice::Texture, false);
            state.texture = Some(texture);
        }
        PaintSnapshot::ModelMaterials(materials) => {
            state.paint = choice(FurniturePaintChoice::ModelMaterials, false);
            state.model_materials = materials;
        }
        PaintSnapshot::Finish(finish, maps) => {
            state.paint = choice(FurniturePaintChoice::Finish, false);
            state.finish = Some((finish, maps));
        }
    }
    state
}

fn collect_home_textures(home: &Home, output: &mut Vec<HomeTexture>) {
    fn collect_piece(piece: &HomePieceOfFurniture, output: &mut Vec<HomeTexture>) {
        if let Some(texture) = piece.texture.as_ref() {
            push_texture(output, texture);
        }
        for material in &piece.materials {
            if let Some(texture) = material.texture.as_ref() {
                push_texture(output, texture);
            }
        }
        for child in &piece.children {
            collect_piece(child, output);
        }
    }
    for piece in &home.furniture {
        collect_piece(piece, output);
    }
    for wall in &home.walls {
        if let Some(texture) = wall.left_side_texture.as_ref() {
            push_texture(output, texture);
        }
        if let Some(texture) = wall.right_side_texture.as_ref() {
            push_texture(output, texture);
        }
        if let Some(texture) = wall
            .left_side_baseboard
            .as_ref()
            .and_then(|baseboard| baseboard.texture.as_ref())
        {
            push_texture(output, texture);
        }
        if let Some(texture) = wall
            .right_side_baseboard
            .as_ref()
            .and_then(|baseboard| baseboard.texture.as_ref())
        {
            push_texture(output, texture);
        }
    }
    for room in &home.rooms {
        if let Some(texture) = room.floor_texture.as_ref() {
            push_texture(output, texture);
        }
        if let Some(texture) = room.ceiling_texture.as_ref() {
            push_texture(output, texture);
        }
    }
    if let Some(texture) = home.environment.ground_texture.as_ref() {
        push_texture(output, texture);
    }
    if let Some(texture) = home.environment.sky_texture.as_ref() {
        push_texture(output, texture);
    }
}

pub(crate) fn push_texture(output: &mut Vec<HomeTexture>, texture: &HomeTexture) {
    if !output.iter().any(|candidate| candidate == texture) {
        output.push(texture.clone());
    }
}

fn mixed_label(label: &str, _mixed: bool) -> String {
    label.to_owned()
}

fn mixed_checkbox(ui: &mut egui::Ui, value: &mut MixedValue<bool>, label: &str) {
    let response = theme::checkbox_nullable_at(ui, (!value.mixed).then_some(value.value), label);
    if response.clicked() {
        value.value = if value.mixed { true } else { !value.value };
        value.mixed = false;
        value.edited = true;
    }
}

/// A form row whose control is flush with the right border and whose label sits
/// on its left, like the `Location` and `Size` rows of the mock-up.
fn angle_spinner_nullable(
    ui: &mut egui::Ui,
    width: f32,
    value: &mut f32,
    empty: bool,
) -> egui::Response {
    let response =
        theme::spinner_decimals_nullable(ui, width, value, -360.0..=720.0, 1.0, Some(0), empty);
    if response.changed() {
        *value = value.rem_euclid(360.0);
    }
    response
}

fn right_row<R>(ui: &mut egui::Ui, label: String, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        theme::label(ui, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| add(ui))
            .inner
    })
    .inner
}

/// A length row that shows and edits the value in the preference unit while the
/// model keeps storing centimeters, like Java's `NullableSpinnerLengthModel`.
/// The centimeter value is only written back on an actual edit, so simply
/// re-rendering the dialog never rounds the stored length.
fn length_row(
    ui: &mut egui::Ui,
    strings: &PlanDialogLocalization,
    label: &str,
    value: &mut MixedValue<f32>,
    centimeter_range: std::ops::RangeInclusive<f32>,
    width: f32,
) {
    let label = mixed_label(label, value.mixed);
    let mut displayed = strings.centimeter_to_unit(value.value);
    let range = strings.centimeter_to_unit(*centimeter_range.start())
        ..=strings.centimeter_to_unit(*centimeter_range.end());
    let changed = right_row(ui, label, |ui| {
        theme::spinner_decimals_with_precision(
            ui,
            width,
            &mut displayed,
            range,
            strings.length_step(),
            strings.length_min_decimals(),
            Some(strings.length_max_decimals()),
            value.mixed,
        )
        .changed()
    });
    if changed {
        value.value = strings.unit_to_centimeter(displayed);
        value.mixed = false;
        value.edited = true;
    }
}

fn optional_text_mixed(
    pieces: &[&HomePieceOfFurniture],
    value: impl Fn(&HomePieceOfFurniture) -> Option<&str>,
) -> MixedValue<String> {
    let values = pieces
        .iter()
        .map(|piece| value(piece).unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    MixedValue::from_values(values.iter()).expect("nonempty selection")
}

fn optional_text_edit(value: &MixedValue<String>) -> EditValue<Option<String>> {
    if value.edited {
        let text = value.value.trim();
        EditValue::Set((!text.is_empty()).then(|| text.to_owned()))
    } else {
        EditValue::Keep
    }
}

/// Shift decimal text without losing the precision of Java's BigDecimal values.
fn scale_decimal(value: &str, places: i32) -> String {
    let value = value.trim();
    if value.is_empty() {
        return String::new();
    }
    let unsigned = value.trim_start_matches('+');
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if !whole
        .chars()
        .chain(fraction.chars())
        .all(|c| c.is_ascii_digit())
    {
        return value
            .parse::<f64>()
            .map(|number| (number * 10_f64.powi(places)).to_string())
            .unwrap_or_else(|_| value.to_owned());
    }
    let mut digits = format!("{whole}{fraction}");
    let point = whole.len() as i32 + places;
    if point <= 0 {
        digits = format!("0.{}{digits}", "0".repeat((-point) as usize));
    } else if point as usize >= digits.len() {
        digits.push_str(&"0".repeat(point as usize - digits.len()));
    } else {
        digits.insert(point as usize, '.');
    }
    if digits.contains('.') {
        digits = digits
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned();
    }
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        "0".into()
    } else if digits.starts_with('.') {
        format!("0{digits}")
    } else {
        digits.into()
    }
}

pub(crate) fn color32_from_java(color: u32) -> Color32 {
    let alpha = (color >> 24) as u8;
    Color32::from_rgba_unmultiplied(
        (color >> 16) as u8,
        (color >> 8) as u8,
        color as u8,
        if alpha == 0 { 255 } else { alpha },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_dialog_localization::PlanDialogLocalization;
    use sh3d_catalog::PreferenceLengthUnit;
    use sh3d_command::{HOME_FURNITURE_UNDO_MODIFY_KEY, HomeFurnitureEditController};
    use sh3d_core::{ContentProperty, Level};
    use sh3d_io::{read_home, read_home_xml};
    use sh3d_undo::ContextUndoHistory;
    use std::{fs::File, io::Cursor, path::Path};

    fn piece(id: &str, name: &str) -> HomePieceOfFurniture {
        let mut piece = HomePieceOfFurniture::new(id, name, 100.0, 50.0, 75.0);
        piece.horizontally_rotatable = true;
        piece
    }

    fn level(id: &str, name: &str) -> Level {
        Level {
            id: id.into(),
            properties: Default::default(),
            name: name.into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        }
    }

    fn texture(name: &str) -> HomeTexture {
        HomeTexture {
            catalog_id: Some(format!("texture-{name}")),
            name: name.into(),
            creator: None,
            image: ContentProperty(format!("content/{name}.png")),
            width: 10.0,
            height: 10.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        }
    }

    fn door(id: &str, name: &str) -> HomePieceOfFurniture {
        let mut door = piece(id, name);
        door.door_or_window = true;
        door.kind = FurnitureKind::DoorOrWindow(sh3d_core::DoorOrWindowData::default());
        door
    }

    fn dialog_context() -> (egui::Context, egui::RawInput) {
        let context = egui::Context::default();
        context.set_theme(egui::Theme::Light);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1000.0, 900.0),
            )),
            ..egui::RawInput::default()
        };
        (context, input)
    }

    #[test]
    fn texture_selection_retains_transforms_and_double_click_accepts() {
        let (ctx, input) = dialog_context();
        let mut dialog = FurnitureTextureDialogState::new(None);
        dialog.empty_transform = [0.15, 0.25, 0.5, 1.75];
        let available = vec![texture("Grass")];
        let mut images = TextureImageCache::default();
        let labels = Default::default();
        let mut accepted = false;
        let mut pointer = egui::Pos2::ZERO;
        let mut draw = |ui: &mut egui::Ui| {
            pointer = ui.cursor().min + Vec2::new(60.0, 16.0);
            accepted = texture_list(ui, &mut dialog, &available, &labels, &mut images);
        };
        let _ = ctx.run_ui(input.clone(), &mut draw);
        drop(draw);
        for click_index in 0..2 {
            let mut click = input.clone();
            click.time = Some(1.0 + click_index as f64 * 0.1);
            click.events = vec![egui::Event::PointerMoved(pointer)];
            for pressed in [true, false] {
                click.events.push(egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let _ = ctx.run_ui(click, |ui| {
                accepted = texture_list(ui, &mut dialog, &available, &labels, &mut images);
            });
            assert_eq!(accepted, click_index == 1);
        }
        assert_eq!(dialog.selected.as_ref().unwrap().name, "Grass");
        // A recent item carries default transforms; selecting it must retain
        // the controls already edited in the chooser.
        dialog.select(&texture("Recent"));
        let selected = dialog.selected.unwrap();
        assert_eq!(selected.name, "Recent");
        assert_eq!(
            [
                selected.x_offset,
                selected.y_offset,
                selected.angle,
                selected.scale
            ],
            [0.15, 0.25, 0.5, 1.75]
        );
    }

    #[test]
    fn material_list_keeps_keyboard_focus_after_a_row_click() {
        let materials = (0..3)
            .map(|index| HomeMaterial {
                name: format!("material{index}"),
                key: None,
                color: None,
                texture: None,
                shininess: None,
            })
            .collect();
        let mut dialog = FurnitureMaterialsDialogState::new(materials, Default::default());
        let (ctx, input) = dialog_context();
        let mut images = TextureImageCache::default();
        let mut pointer = egui::Pos2::ZERO;
        let mut draw = |ui: &mut egui::Ui| {
            ui.set_width(MATERIALS_LIST_WIDTH);
            pointer = ui.cursor().min + egui::vec2(12.0, 10.0);
            show_materials_list(ui, &mut dialog, &mut images);
        };
        let _ = ctx.run_ui(input.clone(), &mut draw);
        drop(draw);
        let mut click = input.clone();
        click.events = vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ];
        let mut draw = |ui: &mut egui::Ui| {
            ui.set_width(MATERIALS_LIST_WIDTH);
            show_materials_list(ui, &mut dialog, &mut images);
        };
        let _ = ctx.run_ui(click, &mut draw);
        let _ = ctx.run_ui(input.clone(), &mut draw);
        let mut key = input.clone();
        key.events
            .push(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
        key.events.push(egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        });
        key.events.push(egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        });
        key.events
            .push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        let _ = ctx.run_ui(key, &mut draw);
        drop(draw);
        assert_eq!(
            dialog.selected_slots.iter().copied().collect::<Vec<_>>(),
            vec![0, 1]
        );
    }

    #[test]
    fn material_multi_selection_changes_only_selected_slots_and_retains_paint_choices() {
        let materials = (0..3)
            .map(|index| HomeMaterial {
                name: format!("material{index}"),
                key: None,
                color: None,
                texture: None,
                shininess: Some(index as f32 / 4.0),
            })
            .collect();
        let mut dialog = FurnitureMaterialsDialogState::new(
            materials,
            MaterialsPreviewModel {
                default_colors: vec![0xffffff; 3],
                ..Default::default()
            },
        );
        dialog.select_material(2, egui::Modifiers::CTRL);
        dialog.editor_color = Some(0xff_123456);
        dialog.editor_paint = MaterialPaintChoice::Color;
        dialog.apply_material_paint();
        assert_eq!(dialog.materials[0].color, Some(0xff_123456));
        assert_eq!(dialog.materials[1].color, None);
        assert_eq!(dialog.materials[2].color, Some(0xff_123456));
        dialog.editor_paint = MaterialPaintChoice::Invisible;
        dialog.apply_material_paint();
        dialog.editor_paint = MaterialPaintChoice::Color;
        dialog.apply_material_paint();
        assert_eq!(dialog.materials[0].color, Some(0xff_123456));
        assert_eq!(dialog.materials[2].shininess, Some(0.5));
        dialog.select_material(0, egui::Modifiers::SHIFT);
        assert_eq!(
            dialog.selected_slots.iter().copied().collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        dialog.editor_texture = Some(texture("Oak"));
        dialog.editor_paint = MaterialPaintChoice::Texture;
        dialog.apply_material_paint();
        assert!(
            dialog
                .materials
                .iter()
                .all(|material| material.texture.as_ref().unwrap().name == "Oak")
        );
        dialog.select_material(1, egui::Modifiers::CTRL);
        assert_eq!(
            dialog.selected_slots.iter().copied().collect::<Vec<_>>(),
            vec![0, 2]
        );
    }

    #[test]
    fn model_transformations_apply_undo_and_redo_without_changing_sash_arcs() {
        let mut home = Home::default();
        home.furniture = vec![door("window", "Window")];
        home.set_selected_items(vec!["window".into()]);
        let before = home.clone();
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        let transform = sh3d_core::Transformation {
            name: "sweethome3d_hinge_1".into(),
            matrix: [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0],
        };
        state.transformations = EditValue::Set(vec![transform.clone()]);
        let mut history = ContextUndoHistory::new();
        HomeFurnitureEditController::modify_selected(
            &mut home,
            &mut history,
            &state.build_modification().unwrap(),
        )
        .unwrap();
        assert_eq!(home.furniture[0].transformations, vec![transform]);
        assert_eq!(home.furniture[0].kind, before.furniture[0].kind);
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture, before.furniture);
        history.redo(&mut home).unwrap();
        assert_eq!(home.furniture[0].transformations.len(), 1);
        let xml = sh3d_io::write_home_xml(&home).unwrap();
        let reopened = sh3d_io::read_home_xml(std::io::Cursor::new(xml)).unwrap();
        assert_eq!(
            reopened.home.furniture[0].transformations,
            home.furniture[0].transformations
        );
    }

    #[test]
    fn proportional_resize_updates_all_displayed_dimensions() {
        let mut home = Home::default();
        home.furniture = vec![piece("piece", "Sofa")];
        home.set_selected_items(vec!["piece".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.proportional = true;
        let original = [state.width.value, state.depth.value, state.height.value];
        state.set_dimension(Dimension::Width, original[0] * 2.0);
        assert_eq!(
            [state.width.value, state.depth.value, state.height.value],
            original.map(|value| value * 2.0)
        );
        assert!(state.width.edited);
        assert!(!state.depth.edited && !state.height.edited);
    }

    #[test]
    fn sales_tax_is_displayed_as_percent_and_committed_as_a_fraction() {
        let mut home = Home::default();
        let mut furniture = piece("taxed", "Taxed chair");
        furniture.currency = Some("EUR".into());
        furniture.value_added_tax_percentage = Some("0.20".into());
        home.furniture.push(furniture);
        home.set_selected_items(vec!["taxed".into()]);
        let mut dialog = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(
            dialog
                .value_added_tax_percentage
                .value()
                .parse::<f64>()
                .unwrap(),
            20.0
        );
        dialog.value_added_tax_percentage.set("17.5".into());
        assert_eq!(
            dialog
                .build_modification()
                .unwrap()
                .value_added_tax_percentage,
            EditValue::Set(Some("0.175".into()))
        );
    }

    #[test]
    fn material_lighting_modulates_the_texture_and_retains_alpha() {
        let shaded = shade_material_fragment(
            Color32::from_rgb(128, 128, 128),
            [0.25; 3],
            1.0,
            [0.0; 3],
            0.0,
            Some(Color32::from_rgba_unmultiplied(200, 100, 50, 128)),
        )
        .to_srgba_unmultiplied();
        // Color32's premultiplied 8-bit storage can round a channel by one.
        for (actual, expected) in shaded[..3].iter().zip([110_u8, 55, 28]) {
            assert!(actual.abs_diff(expected) <= 1);
        }
        assert_eq!(shaded[3], 128);
    }

    #[test]
    fn orbiting_the_material_preview_does_not_rotate_its_lights() {
        let model = MaterialsPreviewModel {
            triangles: vec![MaterialPreviewTriangle {
                positions: [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: Some([[0.0, 0.0, 1.0]; 3]),
                texture_coordinates: None,
                material_slot: 0,
            }],
            ..Default::default()
        };
        let expected = crate::door_window_deformation::preview_diffuse_light(glam::Vec3::Z);
        for yaw in [0, 512, 1024] {
            let raster = rasterize_materials_preview(
                &model,
                MaterialsPreviewRasterKey {
                    yaw,
                    size: 32,
                    triangles: 1,
                    ..Default::default()
                },
            );
            let visible = raster
                .slots
                .iter()
                .zip(&raster.shade)
                .filter(|(slot, _)| **slot == 0)
                .map(|(_, shade)| shade)
                .collect::<Vec<_>>();
            assert!(!visible.is_empty());
            assert!(
                visible
                    .iter()
                    .all(|shade| (**shade - expected).abs() < 1e-5)
            );
        }
    }

    #[test]
    fn materials_raster_is_scheduled_without_blocking_the_ui_state() {
        let preview = MaterialsPreviewModel {
            triangles: vec![MaterialPreviewTriangle {
                positions: [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: None,
                texture_coordinates: None,
                material_slot: 0,
            }],
            default_colors: vec![0x00ff_ffff],
            default_shininess: vec![0.0],
            default_textures: vec![None],
            ..Default::default()
        };
        let mut dialog = FurnitureMaterialsDialogState::new(Vec::new(), preview);
        let key = MaterialsPreviewRasterKey {
            size: 256,
            triangles: 1,
            ..MaterialsPreviewRasterKey::default()
        };

        ensure_materials_raster(&mut dialog, key.clone(), &egui::Context::default());

        assert_eq!(dialog.raster.size, 0);
        assert_eq!(dialog.raster_job.as_ref().map(|job| &job.key), Some(&key));
    }

    #[test]
    fn selected_material_uses_java_contrasting_color() {
        assert_eq!(
            material_blink_color(Color32::WHITE, false),
            Color32::from_gray(124)
        );
        assert_eq!(
            material_blink_color(Color32::from_gray(50), false),
            Color32::from_gray(101)
        );
        assert_eq!(
            material_blink_color(Color32::WHITE, true),
            Color32::from_rgb(0, 84, 150)
        );
    }

    #[test]
    fn minified_material_texture_averages_detail_and_respects_texture_scale() {
        let levels = vec![
            Arc::new(egui::ColorImage::new(
                [2, 2],
                vec![
                    Color32::BLACK,
                    Color32::WHITE,
                    Color32::WHITE,
                    Color32::BLACK,
                ],
            )),
            Arc::new(egui::ColorImage::filled([1, 1], Color32::from_gray(128))),
        ];
        let mut selected = texture("Checker");
        let derivatives = [[1.0, 0.0], [0.0, 1.0]];
        assert_eq!(
            sample_material_texture_filtered(&levels, &selected, [0.25, 0.75], derivatives, false),
            Color32::from_gray(128)
        );
        assert_eq!(
            sample_material_texture_filtered(
                &levels,
                &selected,
                [0.25, 0.75],
                [[0.0; 2]; 2],
                false
            ),
            Color32::BLACK
        );
        selected.scale = 2.0;
        assert_eq!(
            sample_material_texture_filtered(&levels, &selected, [0.5, 1.5], derivatives, false),
            Color32::BLACK
        );
    }

    #[test]
    fn material_preview_samples_the_selected_texture_pixels() {
        let image = egui::ColorImage {
            size: [2, 2],
            pixels: vec![Color32::RED, Color32::GREEN, Color32::BLUE, Color32::YELLOW],
            source_size: Vec2::splat(2.0),
        };
        let selected = texture("Checker");

        assert_eq!(
            sample_material_texture(&image, &selected, [0.25, 0.75]),
            Color32::RED
        );
        assert_eq!(
            sample_material_texture(&image, &selected, [0.75, 0.25]),
            Color32::YELLOW
        );
    }

    fn painted_text(output: &egui::FullOutput) -> String {
        fn collect(shape: &egui::Shape, text: &mut String) {
            match shape {
                egui::Shape::Text(painted) => {
                    text.push_str(painted.galley.text());
                    text.push('\n');
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect(shape, text);
                    }
                }
                _ => {}
            }
        }
        let mut text = String::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut text);
        }
        text
    }

    fn localization(unit: PreferenceLengthUnit) -> PlanDialogLocalization {
        let source_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../sweethome3d-code-r9047-trunk/SweetHome3D/src");
        PlanDialogLocalization::load(
            &source_root,
            "en",
            unit,
            "Windows 11",
            sh3d_i18n::LabelPlatform::Other,
        )
        .expect("english plan dialog resources")
    }

    fn render(state: &mut HomeFurnitureDialogState, home: &Home) -> String {
        render_with_unit(state, home, PreferenceLengthUnit::Centimeter)
    }

    fn render_with_unit(
        state: &mut HomeFurnitureDialogState,
        home: &Home,
        unit: PreferenceLengthUnit,
    ) -> String {
        let strings = localization(unit);
        let (context, input) = dialog_context();
        let mut first = context.run_ui(input.clone(), |ui| {
            state.show(ui.ctx(), home, &strings);
        });
        first.textures_delta.clear();
        let mut output = context.run_ui(input, |ui| {
            state.show(ui.ctx(), home, &strings);
        });
        let text = painted_text(&output);
        output.textures_delta.clear();
        text
    }

    #[test]
    fn the_door_and_window_dialog_follows_the_reference_layout() {
        let mut home = Home::default();
        home.furniture = vec![door("door", "Exterior door")];
        home.set_selected_items(vec!["door".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        let text = render(&mut state, &home);
        for expected in [
            "Modify furniture",
            "Name",
            "Name:",
            "Display name in plan",
            "Description:",
            "Location",
            "Size",
            "Mirrored shape",
            "Part of base plan",
            "Keep proportions",
            "Color and texture",
            "Unchanged",
            "Materials:",
            "Shininess",
            "Matt",
            "Shiny",
            "Visible",
            "OK",
            "Cancel",
        ] {
            assert!(text.contains(expected), "{expected} missing from: {text}");
        }
        // Java only builds the price fields when a currency is known.
        for unexpected in ["Name and price", "Price:", "Sales tax %:"] {
            assert!(
                !text.contains(unexpected),
                "{unexpected} unexpectedly present in: {text}"
            );
        }
    }

    #[test]
    fn priced_furniture_shows_the_java_price_and_vat_fields() {
        let mut home = Home::default();
        let mut priced = piece("piece", "Sofa");
        priced.currency = Some("EUR".into());
        priced.price = Some("499.90".into());
        priced.value_added_tax_percentage = Some("20".into());
        home.furniture = vec![priced];
        home.set_selected_items(vec!["piece".into()]);
        let mut state =
            HomeFurnitureDialogState::from_home_with_pricing(&home, Some("EUR"), true).unwrap();
        assert!(state.price_editable);
        assert!(state.value_added_tax_percentage_editable);
        let text = render(&mut state, &home);
        for expected in ["Name and price", "Price:"] {
            assert!(text.contains(expected), "{expected} missing from: {text}");
        }
        // en_US overrides the VAT label with `Sales tax %:`.
        let strings = localization(PreferenceLengthUnit::Centimeter);
        assert!(
            text.contains(strings.text(HOME_FURNITURE_PANEL, "valueAddedTaxPercentageLabel.text"))
        );
    }

    #[test]
    fn edited_price_uses_preference_currency_and_decimal_rounding() {
        let mut home = Home::default();
        home.furniture = vec![piece("piece", "Sofa")];
        home.set_selected_items(vec!["piece".into()]);
        let mut state =
            HomeFurnitureDialogState::from_home_with_pricing(&home, Some("USD"), false).unwrap();
        state.price.set("1.005".into());
        let mut history = sh3d_undo::ContextUndoHistory::new();
        HomeFurnitureEditController::modify_selected(
            &mut home,
            &mut history,
            &state.build_modification().unwrap(),
        )
        .unwrap();
        assert_eq!(home.furniture[0].price.as_deref(), Some("1.01"));
        assert_eq!(home.furniture[0].currency.as_deref(), Some("USD"));
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture[0].price, None);
        assert_eq!(home.furniture[0].currency, None);
        history.redo(&mut home).unwrap();
        let reopened =
            HomeFurnitureDialogState::from_home_with_pricing(&home, Some("USD"), false).unwrap();
        assert_eq!(reopened.price.value(), "1.01");
    }

    #[test]
    fn pricing_visibility_uses_preferences_instead_of_saved_piece_values() {
        let mut home = Home::default();
        let mut priced = piece("piece", "Sofa");
        priced.currency = Some("EUR".into());
        priced.price = Some("499.90".into());
        priced.value_added_tax_percentage = Some("0.20".into());
        home.furniture = vec![priced];
        home.set_selected_items(vec!["piece".into()]);

        for currency in [None, Some("")] {
            let mut state =
                HomeFurnitureDialogState::from_home_with_pricing(&home, currency, true).unwrap();
            let text = render(&mut state, &home);
            assert!(!text.contains("Price:"));
            assert!(!text.contains("Sales tax %:"));
            // Hiding controls must not erase stored pricing when another field changes.
            state.name.set("Renamed sofa".into());
            let edit = state.build_modification().unwrap();
            assert_eq!(edit.price, EditValue::Keep);
            assert_eq!(edit.value_added_tax_percentage, EditValue::Keep);
        }

        home.furniture[0].price = None;
        home.furniture[0].currency = None;
        home.furniture[0].value_added_tax_percentage = None;
        for tax_enabled in [false, true] {
            let mut state =
                HomeFurnitureDialogState::from_home_with_pricing(&home, Some("USD"), tax_enabled)
                    .unwrap();
            let text = render(&mut state, &home);
            assert!(text.contains("Price:"));
            assert_eq!(text.contains("Sales tax %:"), tax_enabled);
        }

        home.furniture[0].kind = FurnitureKind::Group;
        let mut state =
            HomeFurnitureDialogState::from_home_with_pricing(&home, Some("USD"), true).unwrap();
        let text = render(&mut state, &home);
        assert!(!text.contains("Price:"));
        assert!(!text.contains("Sales tax %:"));
    }

    #[test]
    fn lengths_are_shown_and_edited_in_the_preference_unit() {
        let mut home = Home::default();
        let mut sofa = piece("piece", "Sofa");
        sofa.x = 330.0;
        sofa.width = 88.0;
        home.furniture = vec![sofa];
        home.set_selected_items(vec!["piece".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        let text = render_with_unit(&mut state, &home, PreferenceLengthUnit::Meter);
        for expected in ["X (m):", "Width (m):", "3.3", "0.88"] {
            assert!(text.contains(expected), "{expected} missing from: {text}");
        }
        // Rendering alone must never touch the stored centimeters.
        assert!(!state.has_changes());
        assert_eq!(*state.x.value(), 330.0);
        assert_eq!(*state.width.value(), 88.0);
    }

    #[test]
    fn the_horizontal_axes_follow_the_java_pitch_and_roll_bindings() {
        let mut home = Home::default();
        let mut rotated = piece("piece", "Sofa");
        rotated.pitch = 30.0_f32.to_radians();
        home.furniture = vec![rotated];
        home.set_selected_items(vec!["piece".into()]);
        let state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(*state.horizontal_axis.value(), HorizontalAxis::Pitch);
        let strings = localization(PreferenceLengthUnit::Centimeter);
        // Java: pitchRadioButton is the `X axis` control, rollRadioButton the `Y axis` one.
        assert_eq!(
            strings.text(HOME_FURNITURE_PANEL, "pitchRadioButton.text"),
            "X axis (°):"
        );
        assert_eq!(
            strings.text(HOME_FURNITURE_PANEL, "rollRadioButton.text"),
            "Y axis (°):"
        );
    }

    #[test]
    fn model_material_names_seed_the_editor_and_keep_overrides() {
        let mut home = Home::default();
        home.furniture = vec![piece("piece", "Sofa")];
        home.set_selected_items(vec!["piece".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(state.model_materials.is_empty());
        assert!(!state.open_materials_dialog());

        state.model_materials = vec![HomeMaterial {
            name: "Fabric".into(),
            key: None,
            color: Some(0xff_00ff00),
            texture: None,
            shininess: None,
        }];
        state.set_model_material_names(&["Wood".into(), "Fabric".into()]);
        assert_eq!(
            state
                .model_materials
                .iter()
                .map(|material| material.name.as_str())
                .collect::<Vec<_>>(),
            ["Wood", "Fabric"]
        );
        assert_eq!(state.model_materials[0].color, None);
        assert_eq!(state.model_materials[1].color, Some(0xff_00ff00));
        assert!(state.open_materials_dialog());
    }

    #[test]
    fn opening_a_paint_chooser_does_not_commit_the_paint_mode() {
        let mut home = Home::default();
        home.furniture = vec![piece("piece", "Sofa")];
        home.set_selected_items(vec!["piece".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.set_model_material_names(&["Wood".into()]);
        assert!(!state.paint.edited);

        for open in [
            HomeFurnitureDialogState::open_color_dialog,
            HomeFurnitureDialogState::open_texture_dialog,
            |state: &mut HomeFurnitureDialogState| {
                state.open_materials_dialog();
            },
        ] {
            open(&mut state);
            // Java commits the paint radio only when the chooser is accepted,
            // so merely opening it must leave the dialog pristine.
            assert!(!state.paint.edited);
            assert!(!state.has_changes());
            let _ = render(&mut state, &home);
            assert!(!state.paint.edited);
            assert!(!state.has_changes());
            state.color_dialog = None;
            state.texture_dialog = None;
            state.materials_dialog = None;
        }
    }

    #[test]
    fn opening_preview_keeps_model_materials_when_the_main_paint_radio_changes() {
        let mut home = Home::default();
        home.furniture = vec![door("door", "Exterior door")];
        home.set_selected_items(vec!["door".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.deformation_model = Some(crate::door_window_deformation::window_fixture());
        state.model_materials = vec![HomeMaterial {
            name: "white".into(),
            key: None,
            color: Some(0xff808080),
            texture: None,
            shininess: Some(0.5),
        }];
        state.open_deformation_dialog();
        let baseline = state.deformation.clone();
        state.color = 0xff336699;
        state.texture = Some(texture("Grass"));
        for paint in [
            FurniturePaintChoice::Color,
            FurniturePaintChoice::Texture,
            FurniturePaintChoice::Default,
        ] {
            state.paint.set(paint);
            state.open_deformation_dialog();
            assert_eq!(state.deformation, baseline);
        }
    }

    #[test]
    fn the_deformation_dialog_shows_real_model_controls_without_editing_sashes() {
        let mut home = Home::default();
        home.furniture = vec![door("door", "Exterior door")];
        home.set_selected_items(vec!["door".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(state.door_or_window);
        state.deformation_model = Some(crate::door_window_deformation::window_fixture());
        state.open_deformation_dialog();
        assert!(state.deformation_dialog_open());

        let text = render(&mut state, &home);
        for expected in [
            "Modify deformation",
            "Reset shape",
            "Front view",
            "Side view",
            "Top view",
        ] {
            assert!(text.contains(expected), "{expected} missing from: {text}");
        }

        assert!(
            state
                .deformation_dialog()
                .unwrap()
                .transformations()
                .is_empty()
        );
        assert!(matches!(
            state.build_modification().unwrap().sashes,
            EditValue::Keep
        ));
        assert!(matches!(
            state.build_modification().unwrap().transformations,
            EditValue::Keep
        ));
    }
    #[test]
    fn description_price_and_tax_reach_the_modification() {
        let mut home = Home::default();
        home.furniture = vec![piece("piece", "Sofa")];
        home.set_selected_items(vec!["piece".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(!state.has_changes());
        state.description.set("Three seats".into());
        state.price.set("499.90".into());
        state.value_added_tax_percentage.set("20".into());
        assert!(state.has_changes());
        let modification = state.build_modification().unwrap();
        assert_eq!(
            modification.description,
            EditValue::Set(Some("Three seats".into()))
        );
        assert_eq!(modification.price, EditValue::Set(Some("499.90".into())));
        assert_eq!(
            modification.value_added_tax_percentage,
            EditValue::Set(Some("0.2".into()))
        );

        state.price.set("not a number".into());
        assert!(state.build_modification().is_err());

        state.price.set(String::new());
        assert_eq!(
            state.build_modification().unwrap().price,
            EditValue::Set(None)
        );
    }

    #[test]
    fn blank_name_keeps_existing_names_and_blank_description_clears_only_single_selection() {
        let mut home = Home::default();
        home.furniture = vec![piece("first", "First"), piece("second", "Second")];
        home.set_selected_items(vec!["first".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.name.set("  ".into());
        state.description.set(String::new());
        let modification = state.build_modification().unwrap();
        assert_eq!(modification.name, EditValue::Keep);
        assert_eq!(modification.description, EditValue::Set(None));

        home.set_selected_items(vec!["first".into(), "second".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.name.set(String::new());
        state.description.set("  ".into());
        let modification = state.build_modification().unwrap();
        assert_eq!(modification.name, EditValue::Keep);
        assert_eq!(modification.description, EditValue::Keep);
    }

    #[test]
    fn mixed_values_are_explicit_no_ops_until_edited() {
        let mut home = Home::default();
        let mut first = piece("first", "First");
        first.x = 10.0;
        first.visible = true;
        let mut second = piece("second", "Second");
        second.x = 20.0;
        second.visible = false;
        home.furniture = vec![first, second];
        home.set_selected_items(vec!["first".into(), "second".into()]);

        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(state.name.is_mixed());
        assert!(state.x.is_mixed());
        assert!(state.visible.is_mixed());
        assert!(!state.has_changes());
        let untouched = state.build_modification().unwrap();
        assert_eq!(untouched.name, EditValue::Keep);
        assert_eq!(untouched.x, EditValue::Keep);
        assert_eq!(untouched.visible, EditValue::Keep);

        state.name.set("Shared".into());
        state.visible.set(true);
        let modification = state.build_modification().unwrap();
        assert_eq!(modification.name, EditValue::Set("Shared".into()));
        assert_eq!(modification.visible, EditValue::Set(true));
        assert_eq!(modification.x, EditValue::Keep);
    }

    #[test]
    fn represented_fields_apply_as_one_undoable_source_named_edit() {
        let mut home = Home::default();
        home.levels = vec![level("ground", "Ground"), level("upper", "Upper")];
        let mut selected = piece("chair", "Chair");
        selected.level_id = Some("ground".into());
        selected.texture = Some(texture("Fabric"));
        home.furniture = vec![selected];
        home.set_selected_items(vec!["chair".into()]);
        let selection = home.selected_item_ids().to_vec();

        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        state.name.set("Reading chair".into());
        state.name_visible.set(true);
        state.x.set(123.0);
        state.y.set(456.0);
        state.elevation.set(12.0);
        state.angle_degrees.set(90.0);
        state.horizontal_axis.set(HorizontalAxis::Roll);
        state.horizontal_angle_degrees.set(15.0);
        state.set_dimension(Dimension::Width, 125.0);
        state.model_mirrored.set(true);
        state.paint.set(FurniturePaintChoice::Color);
        state.color = 0xff_123456;
        state.shininess.set(FurnitureShininessChoice::Shiny);
        state.level_id.set(Some("upper".into()));

        let before = home.clone();
        let mut history = ContextUndoHistory::new();
        let modification = state.build_modification().unwrap();
        assert_eq!(
            HomeFurnitureEditController::modify_selected(&mut home, &mut history, &modification)
                .unwrap(),
            1
        );
        let edited = &home.furniture[0];
        assert_eq!(edited.name, "Reading chair");
        assert_eq!(edited.x, 123.0);
        assert!((edited.angle.to_degrees() - 90.0).abs() < 0.001);
        assert!((edited.roll.to_degrees() - 15.0).abs() < 0.001);
        assert_eq!(edited.width, 125.0);
        assert_eq!(edited.color, Some(0xff_123456));
        assert_eq!(edited.texture, None);
        assert_eq!(edited.shininess, Some(0.5));
        assert_eq!(
            edited.level_id.as_ref().map(ObjectId::as_str),
            Some("upper")
        );
        assert_eq!(home.selected_item_ids(), selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(HOME_FURNITURE_UNDO_MODIFY_KEY)
        );

        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture, before.furniture);
        assert_eq!(home.selected_item_ids(), selection);
        history.redo(&mut home).unwrap();
        assert_eq!(home.furniture[0].name, "Reading chair");
        assert_eq!(home.selected_item_ids(), selection);
    }

    #[test]
    fn nondeformable_and_door_rules_match_the_controller_contract() {
        let mut home = Home::default();
        let mut transformed = piece("fixed", "Fixed");
        transformed.transformations.push(sh3d_core::Transformation {
            name: "bend".into(),
            matrix: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        });
        home.furniture = vec![transformed];
        home.set_selected_items(vec!["fixed".into()]);
        let state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(!state.deformable);
        assert!(state.proportional);

        let mut door = piece("door", "Door");
        let door_data = sh3d_core::DoorOrWindowData {
            width_depth_deformable: false,
            ..Default::default()
        };
        door.kind = FurnitureKind::DoorOrWindow(door_data);
        door.door_or_window = true;
        door.movable = false;
        home.furniture = vec![door];
        home.set_selected_items(vec!["door".into()]);
        let state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert!(!state.base_plan_item_editable);
        assert!(!state.width_depth_deformable);
    }

    #[test]
    fn texture_and_material_modes_reuse_assets_already_represented_by_the_home() {
        let mut home = Home::default();
        let mut first = piece("first", "First");
        first.texture = Some(texture("Oak"));
        let mut second = piece("second", "Second");
        second.texture = Some(texture("Stone"));
        home.furniture = vec![first, second];
        home.set_selected_items(vec!["first".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(state.available_textures.len(), 2);
        state.paint.set(FurniturePaintChoice::Texture);
        state.texture = state
            .available_textures
            .iter()
            .find(|texture| texture.name == "Stone")
            .cloned();
        assert!(matches!(
            state.build_modification().unwrap().paint,
            EditValue::Set(FurniturePaint::Textured(HomeTexture { name, .. })) if name == "Stone"
        ));
    }

    #[test]
    fn color_texture_and_material_picker_state_commits_real_model_values() {
        let oak = texture("Oak");
        let mut texture_dialog = FurnitureTextureDialogState::new(Some(oak.clone()));
        texture_dialog.selected.as_mut().unwrap().x_offset = 12.5;
        texture_dialog.selected.as_mut().unwrap().angle = 45_f32.to_radians();
        assert_eq!(texture_dialog.selected.as_ref().unwrap().name, "Oak");
        assert_eq!(texture_dialog.selected.as_ref().unwrap().x_offset, 12.5);

        let material = HomeMaterial {
            name: "Frame".into(),
            key: Some("frame".into()),
            color: Some(0xff_123456),
            texture: None,
            shininess: Some(0.75),
        };
        let mut home = Home::default();
        let mut chair = piece("chair", "Chair");
        chair.materials = vec![material.clone()];
        home.furniture = vec![chair];
        home.set_selected_items(vec!["chair".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(state.model_materials, vec![material]);
        state.model_materials[0].texture = Some(oak);
        state.model_materials[0].color = None;
        state.paint.set(FurniturePaintChoice::ModelMaterials);
        assert!(matches!(
            state.build_modification().unwrap().paint,
            EditValue::Set(FurniturePaint::ModelMaterials(materials))
                if materials[0].texture.as_ref().is_some_and(|texture| texture.name == "Oak")
        ));
    }

    #[test]
    fn light_power_is_mixed_safe_and_undoable() {
        let mut home = Home::default();
        let mut lamp = piece("lamp", "Lamp");
        lamp.kind = FurnitureKind::Light(sh3d_core::LightData {
            power: 0.4,
            ..Default::default()
        });
        home.furniture = vec![lamp];
        home.set_selected_items(vec!["lamp".into()]);
        let mut state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(state.light_power_percent.as_ref().unwrap().value, 40.0);
        state.light_power_percent.as_mut().unwrap().set(85.0);

        let before = home.clone();
        let mut history = ContextUndoHistory::new();
        HomeFurnitureEditController::modify_selected(
            &mut home,
            &mut history,
            &state.build_modification().unwrap(),
        )
        .unwrap();
        assert!(matches!(
            &home.furniture[0].kind,
            FurnitureKind::Light(light) if (light.power - 0.85).abs() < 0.0001
        ));
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture, before.furniture);
    }

    #[test]
    fn source_snapshot_pins_nullable_rules_and_dialog_sections() {
        let controller = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeFurnitureController.java"
        ));
        let panel = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomeFurniturePanel.java"
        ));
        assert!(controller.contains("undoModifyFurnitureName"));
        assert!(controller.contains("setName(null)"));
        assert!(controller.contains("setWidth(null, true, false, false)"));
        assert!(controller.contains("setPaint(null)"));
        assert!(panel.contains("namePanel"));
        assert!(panel.contains("locationPanel"));
        assert!(panel.contains("sizePanel"));
        assert!(panel.contains("colorAndTexturePanel"));
        assert!(panel.contains("shininessPanel"));
    }

    #[test]
    fn official_fixture_builds_mixed_state_and_valid_patch() {
        let mut home = read_home_xml(Cursor::new(include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml"
        )))
        .unwrap()
        .home;
        let ids = home
            .furniture
            .iter()
            .take(2)
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        home.set_selected_items(ids);
        let state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(state.selection_count(), 2);
        assert!(!state.has_changes());
        assert_eq!(
            state.build_modification().unwrap(),
            FurnitureModification::default()
        );
    }

    #[test]
    fn immutable_real_fixture_is_only_read_and_can_build_a_selected_dialog() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.is_file() {
            return;
        }
        let before = std::fs::metadata(source).unwrap();
        let mut home = read_home(File::open(source).unwrap()).unwrap().home;
        let Some(id) = home.furniture.first().map(|piece| piece.id.clone()) else {
            return;
        };
        home.set_selected_items(vec![id]);
        let state = HomeFurnitureDialogState::from_home(&home).unwrap();
        assert_eq!(state.selection_count(), 1);
        assert!(!state.has_changes());
        let after = std::fs::metadata(source).unwrap();
        assert_eq!(after.len(), before.len());
        assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    }
}
