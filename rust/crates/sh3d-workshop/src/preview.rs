//! A small software renderer used for the workshop's live preview.
//!
//! The workshop needs to show the effect of a dimension or material edit
//! immediately, without routing the asset through the catalog import pipeline
//! first. This is a deliberately plain depth-buffered triangle rasterizer: it
//! shades with the same diffuse/specular channels that the MTL export writes,
//! so what the user sees here is what the catalog will store.

use crate::asset::WorkshopAsset;
use glam::{Mat3, Vec2, Vec3, Vec4Swizzles};
use image::{Rgba, RgbaImage};
use std::collections::BTreeMap;

/// Camera and shading settings for a preview frame.
#[derive(Clone, Copy, Debug)]
pub struct PreviewOptions {
    pub width: u32,
    pub height: u32,
    pub yaw: f32,
    pub pitch: f32,
    /// Zoom multiplier applied to the fitted camera distance.
    pub zoom: f32,
    pub background: [u8; 4],
    /// Samples textures when the asset carries them.
    pub textured: bool,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            width: 384,
            height: 384,
            yaw: std::f32::consts::FRAC_PI_4,
            pitch: -0.35,
            zoom: 1.0,
            background: [0, 0, 0, 0],
            textured: true,
        }
    }
}

/// Renders the asset to an RGBA image with a transparent background.
#[must_use]
pub fn render_preview(asset: &WorkshopAsset, options: &PreviewOptions) -> RgbaImage {
    let width = options.width.clamp(16, 2048);
    let height = options.height.clamp(16, 2048);
    let mut image = RgbaImage::from_pixel(width, height, Rgba(options.background));
    let Some(bounds) = asset.bounds() else {
        return image;
    };

    let center = bounds.center();
    let radius = (bounds.size().length() * 0.5).max(f32::EPSILON);
    let aspect = width as f32 / height as f32;
    let half_fov = std::f32::consts::PI / 12.0;
    let limiting_fov = half_fov.min((half_fov.tan() * aspect).atan());
    let distance = radius / limiting_fov.sin() * 1.06 / options.zoom.clamp(0.2, 5.0);
    let rotation = Mat3::from_rotation_y(options.yaw) * Mat3::from_rotation_x(options.pitch);
    let eye = center + rotation * Vec3::new(0.0, 0.0, distance);
    let view = glam::camera::rh::view::look_at_mat4(eye, center, Vec3::Y);
    // The rasterizer maps NDC z straight into the depth buffer, so the
    // zero-to-one projection matches its comparison order.
    let projection = glam::camera::rh::proj::directx::perspective(
        std::f32::consts::FRAC_PI_6,
        aspect,
        (distance - radius * 2.0).max(radius * 0.01),
        distance + radius * 4.0,
    );
    let transform = projection * view;
    // A headlight keeps every orientation readable, matching the icon look.
    let light = (eye - center).normalize_or_zero();

    let textures = options.textured.then(|| decode_textures(asset));
    let mut depth = vec![f32::INFINITY; (width * height) as usize];

    // Draw back to front so texture alpha reveals shelves behind glass.
    let mut triangles = Vec::with_capacity(asset.triangle_count());
    for (mesh_index, mesh) in asset.meshes.iter().enumerate() {
        for (face, indices) in mesh.indices.chunks_exact(3).enumerate() {
            if let (Some(a), Some(b), Some(c)) = (
                mesh.positions.get(indices[0] as usize),
                mesh.positions.get(indices[1] as usize),
                mesh.positions.get(indices[2] as usize),
            ) {
                let distance = -(view * ((*a + *b + *c) / 3.0).extend(1.0)).z;
                triangles.push((mesh_index, face, distance));
            }
        }
    }
    triangles.sort_by(|a, b| b.2.total_cmp(&a.2));
    for (mesh_index, face, _) in triangles {
        let mesh = &asset.meshes[mesh_index];
        let material = mesh.material.and_then(|index| asset.materials.get(index));
        let base = material.map_or([0.8, 0.8, 0.8], |material| material.diffuse);
        let specular = material.map_or([0.0; 3], |material| material.specular);
        let shininess = material.map_or(1.0, |material| material.shininess);
        let opacity = material
            .map_or(1.0, |material| material.opacity)
            .clamp(0.0, 1.0);
        let texture = textures.as_ref().and_then(|textures| {
            material
                .and_then(|material| material.diffuse_texture)
                .and_then(|index| textures.get(&index))
        });
        let has_uv = mesh.has_texture_coordinates();
        let has_normals = mesh.has_normals();

        {
            let triangle = &mesh.indices[face * 3..face * 3 + 3];
            let indices = [
                triangle[0] as usize,
                triangle[1] as usize,
                triangle[2] as usize,
            ];
            let Some(positions) = indices
                .iter()
                .map(|index| mesh.positions.get(*index).copied())
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };

            let clip = positions
                .iter()
                .map(|position| transform * position.extend(1.0))
                .collect::<Vec<_>>();
            // Anything crossing the near plane is dropped rather than clipped.
            if clip.iter().any(|point| point.w <= f32::EPSILON) {
                continue;
            }
            let screen = clip
                .iter()
                .map(|point| {
                    let ndc = point.xyz() / point.w;
                    Vec3::new(
                        (ndc.x * 0.5 + 0.5) * width as f32,
                        (1.0 - (ndc.y * 0.5 + 0.5)) * height as f32,
                        ndc.z,
                    )
                })
                .collect::<Vec<_>>();

            let area = edge(screen[0], screen[1], screen[2]);
            if area.abs() < 1.0e-6 {
                continue;
            }
            let face_normal = (positions[1] - positions[0])
                .cross(positions[2] - positions[0])
                .try_normalize()
                .unwrap_or(Vec3::Y);

            let min_x = screen
                .iter()
                .map(|p| p.x)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as u32;
            let max_x = screen
                .iter()
                .map(|p| p.x)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(width as f32 - 1.0)
                .max(0.0) as u32;
            let min_y = screen
                .iter()
                .map(|p| p.y)
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as u32;
            let max_y = screen
                .iter()
                .map(|p| p.y)
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .min(height as f32 - 1.0)
                .max(0.0) as u32;

            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let point = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, 0.0);
                    let mut weights = Vec3::new(
                        edge(screen[1], screen[2], point),
                        edge(screen[2], screen[0], point),
                        edge(screen[0], screen[1], point),
                    ) / area;
                    // Back faces are shaded too, so accept either winding.
                    if weights.min_element() < 0.0 {
                        weights = -weights;
                        if weights.min_element() < 0.0 {
                            continue;
                        }
                    }
                    let z =
                        weights.x * screen[0].z + weights.y * screen[1].z + weights.z * screen[2].z;
                    let offset = (y * width + x) as usize;
                    if z >= depth[offset] {
                        continue;
                    }

                    // Match perspective-correct texture interpolation in the
                    // home renderers; screen-space weights stretch UV charts.
                    weights /= Vec3::new(clip[0].w, clip[1].w, clip[2].w);
                    weights /= weights.element_sum();

                    let normal = if has_normals {
                        let interpolated = weights.x * mesh.normals[indices[0]]
                            + weights.y * mesh.normals[indices[1]]
                            + weights.z * mesh.normals[indices[2]];
                        interpolated.try_normalize().unwrap_or(face_normal)
                    } else {
                        face_normal
                    };
                    let facing = normal.dot(light).abs();
                    let mut color = base;
                    let mut alpha = opacity;
                    if let (Some(texture), true) = (texture, has_uv) {
                        let uv = weights.x * mesh.texture_coordinates[indices[0]]
                            + weights.y * mesh.texture_coordinates[indices[1]]
                            + weights.z * mesh.texture_coordinates[indices[2]];
                        let sampled = sample(texture, uv);
                        if material.is_some_and(|m| m.texture_alpha) {
                            alpha *= sampled[3];
                        }
                        color = [
                            color[0] * sampled[0],
                            color[1] * sampled[1],
                            color[2] * sampled[2],
                        ];
                    }
                    // Lambert plus a Blinn-style highlight from the headlight.
                    let highlight = facing.powf(shininess.clamp(1.0, 200.0));
                    let shade = 0.25 + 0.75 * facing;
                    let lit = [
                        color[0].mul_add(shade, specular[0] * highlight),
                        color[1].mul_add(shade, specular[1] * highlight),
                        color[2].mul_add(shade, specular[2] * highlight),
                    ];

                    if let Some(cutoff) = material.and_then(|m| m.alpha_cutoff) {
                        if alpha < cutoff {
                            continue;
                        }
                        alpha = 1.0;
                    }
                    if alpha <= 0.001 {
                        continue;
                    }
                    depth[offset] = z;
                    let behind = image.get_pixel(x, y).0;
                    let behind_alpha = f32::from(behind[3]) / 255.0;
                    let combined_alpha = alpha + behind_alpha * (1.0 - alpha);
                    let rgb = [0, 1, 2].map(|i| {
                        channel(
                            (lit[i] * alpha
                                + f32::from(behind[i]) / 255.0 * behind_alpha * (1.0 - alpha))
                                / combined_alpha,
                        )
                    });
                    image.put_pixel(
                        x,
                        y,
                        Rgba([rgb[0], rgb[1], rgb[2], channel(combined_alpha)]),
                    );
                }
            }
        }
    }
    image
}

fn edge(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

fn channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn decode_textures(asset: &WorkshopAsset) -> BTreeMap<usize, RgbaImage> {
    asset
        .referenced_textures()
        .into_iter()
        .filter_map(|index| {
            let texture = asset.textures.get(index)?;
            let decoded = image::load_from_memory(&texture.bytes).ok()?;
            // Atlas charts may be only a few texels wide. Downsampling the
            // entire atlas blends unrelated surfaces across chart boundaries.
            Some((index, decoded.to_rgba8()))
        })
        .collect()
}

fn sample(texture: &RgbaImage, uv: Vec2) -> [f32; 4] {
    let width = texture.width().max(1);
    let height = texture.height().max(1);
    let x = ((uv.x.rem_euclid(1.0)) * width as f32) as u32 % width;
    let y = ((uv.y.rem_euclid(1.0)) * height as f32) as u32 % height;
    let pixel = texture.get_pixel(x, y);
    [
        f32::from(pixel[0]) / 255.0,
        f32::from(pixel[1]) / 255.0,
        f32::from(pixel[2]) / 255.0,
        f32::from(pixel[3]) / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_camera_fits_tall_furniture_without_clipping() {
        let mut asset = red_asset();
        for point in &mut asset.meshes[0].positions {
            point.y *= 5.0;
        }
        let preview = render_preview(
            &asset,
            &PreviewOptions {
                width: 120,
                height: 100,
                yaw: 0.0,
                pitch: 0.0,
                ..PreviewOptions::default()
            },
        );
        assert!(preview.pixels().any(|p| p[3] > 0));
        assert!(
            (0..preview.width())
                .all(|x| preview.get_pixel(x, 0)[3] == 0 && preview.get_pixel(x, 99)[3] == 0)
        );
    }
    use crate::asset::{WorkshopMaterial, WorkshopMesh, WorkshopTexture};
    use crate::testing::solid_png;

    /// A unit quad facing the camera, so it always covers the frame center.
    fn quad(material: Option<usize>) -> WorkshopMesh {
        WorkshopMesh {
            name: "quad".to_owned(),
            material,
            positions: vec![
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(1.0, -1.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(-1.0, 1.0, 0.0),
            ],
            normals: vec![Vec3::Z; 4],
            texture_coordinates: vec![
                Vec2::new(0.0, 1.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 0.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
        }
    }

    fn red_asset() -> WorkshopAsset {
        WorkshopAsset {
            meshes: vec![quad(Some(0))],
            materials: vec![WorkshopMaterial {
                name: "red".to_owned(),
                diffuse: [1.0, 0.0, 0.0],
                ..WorkshopMaterial::default()
            }],
            textures: Vec::new(),
        }
    }

    fn center_pixel(image: &RgbaImage) -> Rgba<u8> {
        *image.get_pixel(image.width() / 2, image.height() / 2)
    }

    #[test]
    fn an_empty_asset_renders_the_background_only() {
        let image = render_preview(&WorkshopAsset::default(), &PreviewOptions::default());
        assert_eq!(center_pixel(&image), Rgba([0, 0, 0, 0]));
    }

    #[test]
    fn geometry_is_drawn_with_its_material_color() {
        let options = PreviewOptions {
            yaw: 0.0,
            pitch: 0.0,
            ..PreviewOptions::default()
        };
        let image = render_preview(&red_asset(), &options);
        let pixel = center_pixel(&image);

        assert_eq!(pixel[3], 255, "the surface is opaque");
        assert!(pixel[0] > 150, "the red channel dominates");
        assert_eq!(pixel[1], 0);
        assert_eq!(pixel[2], 0);
    }

    #[test]
    fn editing_the_material_color_changes_the_rendered_pixels() {
        let options = PreviewOptions {
            yaw: 0.0,
            pitch: 0.0,
            ..PreviewOptions::default()
        };
        let before = center_pixel(&render_preview(&red_asset(), &options));

        let mut asset = red_asset();
        asset.materials[0].diffuse = [0.0, 0.0, 1.0];
        let after = center_pixel(&render_preview(&asset, &options));

        assert_ne!(before, after);
        assert!(after[2] > 150, "the edit is visible in the preview");
    }

    #[test]
    fn a_texture_modulates_the_rendered_color() {
        let options = PreviewOptions {
            yaw: 0.0,
            pitch: 0.0,
            ..PreviewOptions::default()
        };
        let mut asset = red_asset();
        asset.materials[0].diffuse = [1.0, 1.0, 1.0];
        asset.textures = vec![WorkshopTexture::new("t.png", solid_png(8, 8, [0, 255, 0]))];
        asset.materials[0].diffuse_texture = Some(0);

        let textured = center_pixel(&render_preview(&asset, &options));
        assert!(textured[1] > 150, "the green texture shows through");
        assert!(textured[0] < 60);

        // Turning textures off must fall back to the flat material color.
        let flat = center_pixel(&render_preview(
            &asset,
            &PreviewOptions {
                textured: false,
                ..options
            },
        ));
        assert!(flat[0] > 150 && flat[1] > 150);
    }

    #[test]
    fn transparency_reaches_the_rendered_alpha_channel() {
        let mut asset = red_asset();
        asset.materials[0].opacity = 0.5;
        let image = render_preview(
            &asset,
            &PreviewOptions {
                yaw: 0.0,
                pitch: 0.0,
                ..PreviewOptions::default()
            },
        );
        assert_eq!(center_pixel(&image)[3], 128);
    }

    #[test]
    fn texture_alpha_reveals_geometry_behind_it_in_either_mesh_order() {
        let mut asset = red_asset();
        let mut glass = quad(Some(1));
        for position in &mut glass.positions {
            position.z += 0.5;
        }
        asset.meshes.insert(0, glass);
        asset.materials.push(WorkshopMaterial {
            diffuse: [1.0; 3],
            diffuse_texture: Some(0),
            ..WorkshopMaterial::default()
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(2, 2, Rgba([0, 0, 255, 64]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        asset
            .textures
            .push(WorkshopTexture::new("glass.png", bytes.into_inner()));
        let options = PreviewOptions {
            yaw: 0.0,
            pitch: 0.0,
            ..PreviewOptions::default()
        };
        let first = center_pixel(&render_preview(&asset, &options));
        assert!(
            first[0] > 150 && (45..85).contains(&first[2]),
            "glass must blend with the red surface: {first:?}"
        );
        assert_eq!(first[3], 255);
        asset.meshes.reverse();
        assert_eq!(first, center_pixel(&render_preview(&asset, &options)));
    }

    #[test]
    fn the_nearer_surface_wins_the_depth_test() {
        let mut asset = red_asset();
        // A blue quad in front of the red one must be the visible surface.
        let mut front = quad(Some(1));
        for position in &mut front.positions {
            position.z += 0.5;
        }
        asset.meshes.push(front);
        asset.materials.push(WorkshopMaterial {
            name: "blue".to_owned(),
            diffuse: [0.0, 0.0, 1.0],
            ..WorkshopMaterial::default()
        });

        let image = render_preview(
            &asset,
            &PreviewOptions {
                yaw: 0.0,
                pitch: 0.0,
                ..PreviewOptions::default()
            },
        );
        let pixel = center_pixel(&image);
        assert!(pixel[2] > 150 && pixel[0] < 60);
    }

    #[test]
    fn rendering_is_deterministic_and_respects_the_requested_size() {
        let options = PreviewOptions {
            width: 64,
            height: 48,
            ..PreviewOptions::default()
        };
        let first = render_preview(&red_asset(), &options);
        let second = render_preview(&red_asset(), &options);

        assert_eq!(first.dimensions(), (64, 48));
        assert_eq!(first.into_raw(), second.into_raw());
    }

    #[test]
    fn rotating_the_camera_changes_the_framing() {
        let front = render_preview(
            &red_asset(),
            &PreviewOptions {
                yaw: 0.0,
                pitch: 0.0,
                ..PreviewOptions::default()
            },
        );
        // Edge-on, the flat quad nearly disappears.
        let edge = render_preview(
            &red_asset(),
            &PreviewOptions {
                yaw: std::f32::consts::FRAC_PI_2,
                pitch: 0.0,
                ..PreviewOptions::default()
            },
        );
        let covered = |image: &RgbaImage| image.pixels().filter(|pixel| pixel[3] > 0).count();
        assert!(covered(&front) > covered(&edge) * 4);
    }
}
