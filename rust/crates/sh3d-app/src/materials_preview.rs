//! Interactive analytic 3D material preview, rendered off the UI thread.
use eframe::egui::{self, TextureHandle};
use glam::{Mat3, Vec2, Vec3};
use sh3d_core::finishes::{Finish, FinishMaps};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
};
type Images = BTreeMap<String, image::RgbaImage>;
#[derive(Default)]
pub struct Preview {
    sphere: bool,
    yaw: f32,
    pitch: f32,
    key: String,
    texture: Option<TextureHandle>,
    worker: Option<Receiver<(String, egui::ColorImage, String, Arc<Images>)>>,
    assets: Option<(String, Arc<Images>)>,
}
impl Preview {
    pub fn invalidate(&mut self) {
        self.key.clear();
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        finish: &Finish,
        maps: &FinishMaps,
        archive: Option<&std::path::Path>,
    ) {
        ui.horizontal(|ui| {
            if ui
                .selectable_value(&mut self.sphere, false, "Flat surface")
                .changed()
            {
                self.invalidate();
            }
            if ui
                .selectable_value(&mut self.sphere, true, "Sphere")
                .changed()
            {
                self.invalidate();
            }
            ui.small("Drag to rotate");
        });
        if self.sphere && finish.mesh_depth_cm > 0.0 {
            ui.small("Sphere shows shading. Use Flat surface to inspect mesh depth.");
        }
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 260.0), egui::Sense::drag());
        ui.painter()
            .rect_filled(rect, 8.0, ui.visuals().extreme_bg_color);
        if response.dragged() {
            let delta = ui.input(|i| i.pointer.delta());
            self.yaw += delta.x * 0.007;
            self.pitch = (self.pitch + delta.y * 0.007).clamp(-1.2, 1.2);
            self.invalidate();
        }
        if let Some(rx) = &self.worker {
            if let Ok((key, image, assets_key, assets)) = rx.try_recv() {
                self.assets = Some((assets_key, assets));
                self.texture = Some(ctx.load_texture(
                    "material_3d_preview",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
                self.key = key;
                self.worker = None;
            }
        }
        let key = format!(
            "{:?}:{:?}:{}:{}:{}",
            finish, maps, self.sphere, self.yaw, self.pitch
        );
        if !maps.is_empty() && self.worker.is_none() && self.key != key {
            let assets_key = format!("{maps:?}:{archive:?}");
            let assets = self
                .assets
                .as_ref()
                .filter(|(key, _)| key == &assets_key)
                .map(|(_, images)| Arc::clone(images));
            let (tx, rx) = mpsc::channel();
            let f = finish.clone();
            let m = maps.clone();
            let sphere = self.sphere;
            let yaw = self.yaw;
            let pitch = self.pitch;
            let repaint = ctx.clone();
            let archive = archive.map(std::path::Path::to_path_buf);
            self.worker = Some(rx);
            std::thread::spawn(move || {
                let images =
                    assets.unwrap_or_else(|| Arc::new(load_images(&m, archive.as_deref())));
                let image = render(&f, &images, sphere, yaw, pitch);
                let _ = tx.send((key, image, assets_key, images));
                repaint.request_repaint();
            });
        }
        if let Some(texture) = &self.texture {
            ui.painter().image(
                texture.id(),
                egui::Rect::from_center_size(
                    rect.center(),
                    egui::vec2((rect.height() * 4.0 / 3.0).min(rect.width()), rect.height()),
                ),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
    }
}
fn sample(
    images: &BTreeMap<String, image::RgbaImage>,
    name: &str,
    uv: Vec2,
    default: Vec3,
) -> Vec3 {
    let Some(image) = images.get(name) else {
        return default;
    };
    let x = uv.x.rem_euclid(1.0) * image.width() as f32 - 0.5;
    let y = uv.y.rem_euclid(1.0) * image.height() as f32 - 0.5;
    let read = |x: i64, y: i64| {
        let p = image.get_pixel(
            x.rem_euclid(image.width() as i64) as u32,
            y.rem_euclid(image.height() as i64) as u32,
        );
        Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 255.0
    };
    let ix = x.floor() as i64;
    let iy = y.floor() as i64;
    read(ix, iy).lerp(read(ix + 1, iy), x - x.floor()).lerp(
        read(ix, iy + 1).lerp(read(ix + 1, iy + 1), x - x.floor()),
        y - y.floor(),
    )
}
fn load_images(maps: &FinishMaps, archive: Option<&std::path::Path>) -> Images {
    use sh3d_scene::ModelContentResolver;
    let resolver = archive.map_or_else(
        sh3d_scene::Sh3dArchiveModelResolver::external,
        sh3d_scene::Sh3dArchiveModelResolver::new,
    );
    maps.iter()
        .filter_map(|(k, p)| {
            resolver
                .resolve_texture(&p.0)
                .ok()
                .and_then(|b| super::materials::material_image(&b).ok())
                .map(|i| {
                    (
                        k.clone(),
                        i.resize(512, 512, image::imageops::FilterType::Triangle)
                            .into_rgba8(),
                    )
                })
        })
        .collect::<BTreeMap<_, _>>()
}

fn pattern_uv(f: &Finish, point_cm: Vec2) -> Vec2 {
    let (s, c) = f.rotation_degrees.to_radians().sin_cos();
    (Vec2::new(
        point_cm.x * c - point_cm.y * s,
        point_cm.x * s + point_cm.y * c,
    ) - Vec2::from_array(f.offset_cm))
        / Vec2::from_array(f.size_cm)
}

// Intersect the physical height field, including its outer edges. The sphere
// remains a reflectance preview; architectural depth is inspected on this patch.
fn flat_hit(f: &Finish, images: &Images, camera: Vec3, ray: Vec3) -> Option<(Vec3, Vec3)> {
    let depth = if images.contains_key("height") {
        f.mesh_depth_cm / 100.0
    } else {
        0.0
    };
    if depth <= 0.0 {
        if ray.z.abs() < 0.001 {
            return None;
        }
        let t = -camera.z / ray.z;
        let p = camera + ray * t;
        return (t > 0.0 && p.x.abs() < 1.2 && p.y.abs() < 0.9).then_some((p, Vec3::Z));
    }
    let lo = Vec3::new(-1.2, -0.9, 0.0);
    let hi = Vec3::new(1.2, 0.9, depth);
    let mut near: f32 = 0.0;
    let mut far = f32::MAX;
    let mut edge_normal = Vec3::Z;
    for axis in 0..3 {
        if ray[axis].abs() < 1e-8 {
            if camera[axis] < lo[axis] || camera[axis] > hi[axis] {
                return None;
            }
        } else {
            let a = (lo[axis] - camera[axis]) / ray[axis];
            let b = (hi[axis] - camera[axis]) / ray[axis];
            if a.min(b) > near {
                near = a.min(b);
                edge_normal = Vec3::ZERO;
                edge_normal[axis] = -ray[axis].signum();
            }
            far = far.min(a.max(b));
        }
    }
    if far < near {
        return None;
    }
    let height = |p: Vec3| {
        sample(
            images,
            "height",
            pattern_uv(f, Vec2::new(p.x, -p.y) * 100.0),
            Vec3::ZERO,
        )
        .x * depth
    };
    let start = camera + ray * near;
    if start.z <= height(start) {
        return Some((start, edge_normal));
    }
    let mut previous = near;
    for i in 1..=64 {
        let t = near + (far - near) * i as f32 / 64.0;
        let p = camera + ray * t;
        if p.z <= height(p) {
            let mut end = t;
            for _ in 0..8 {
                let mid = (previous + end) * 0.5;
                let point = camera + ray * mid;
                if point.z > height(point) {
                    previous = mid;
                } else {
                    end = mid;
                }
            }
            let p = camera + ray * end;
            let step = 0.005;
            let dx = height(p + Vec3::X * step) - height(p - Vec3::X * step);
            let dy = height(p + Vec3::Y * step) - height(p - Vec3::Y * step);
            return Some((p, Vec3::new(-dx, -dy, 2.0 * step).normalize()));
        }
        previous = t;
    }
    None
}
pub fn render(f: &Finish, images: &Images, sphere: bool, yaw: f32, pitch: f32) -> egui::ColorImage {
    let mut output = egui::ColorImage::filled([320, 240], egui::Color32::from_rgb(30, 33, 36));
    let rotation = Mat3::from_rotation_y(yaw) * Mat3::from_rotation_x(pitch);
    let camera = rotation * Vec3::new(0.0, 0.0, 3.2);
    let light = Vec3::new(-0.4, 0.6, 0.8).normalize();
    for y in 0..240 {
        for x in 0..320 {
            let ray = (rotation
                * Vec3::new(
                    (x as f32 / 320.0 - 0.5) * 2.8,
                    (0.5 - y as f32 / 240.0) * 2.1,
                    -3.2,
                ))
            .normalize();
            let hit = if sphere {
                let b = camera.dot(ray);
                let d = b * b - camera.length_squared() + 1.0;
                if d < 0.0 {
                    None
                } else {
                    let p = camera + ray * (-b - d.sqrt());
                    Some((p, p.normalize()))
                }
            } else {
                flat_hit(f, images, camera, ray)
            };
            let Some((p, n)) = hit else { continue };
            let uv = if sphere {
                Vec2::new(
                    p.z.atan2(p.x) / std::f32::consts::TAU + 0.5,
                    p.y.asin() / std::f32::consts::PI + 0.5,
                ) * 200.0
            } else {
                Vec2::new(p.x, -p.y) * 100.0
            };
            let uv = pattern_uv(f, uv);
            let base = sample(&images, "base", uv, Vec3::splat(0.7)).powf(2.2)
                * Vec3::from_array(f.tint).powf(2.2);
            let normal = sample(&images, "normal", uv, Vec3::new(0.5, 0.5, 1.0)) * 2.0 - Vec3::ONE;
            let tangent = if sphere {
                Vec3::Y.cross(n).normalize_or_zero()
            } else {
                (Vec3::X - n * n.x).normalize_or_zero()
            };
            let bitangent = n.cross(tangent);
            let n = (tangent * normal.x * f.relief
                + bitangent * normal.y * f.relief * if f.normal_opengl { 1.0 } else { -1.0 }
                + n * normal.z.max(0.01))
            .normalize();
            let rough = (sample(&images, "roughness", uv, Vec3::splat(0.5)).x + 0.5 - f.glossiness)
                .clamp(0.04, 1.0);
            let metal = sample(&images, "metallic", uv, Vec3::splat(f.metallic)).x;
            let ao = sample(&images, "ao", uv, Vec3::ONE).x;
            let v = (camera - p).normalize();
            let h = (light + v).normalize();
            let nl = n.dot(light).max(0.0);
            let nv = n.dot(v).max(0.01);
            let nh = n.dot(h).max(0.0);
            let vh = v.dot(h).max(0.0);
            let a2 = rough.powi(4);
            let d = a2 / (std::f32::consts::PI * (nh * nh * (a2 - 1.0) + 1.0).powi(2)).max(0.0001);
            let k = (rough + 1.0).powi(2) / 8.0;
            let g = nl / (nl * (1.0 - k) + k) * nv / (nv * (1.0 - k) + k);
            let f0 = Vec3::splat(0.04).lerp(base, metal);
            let fresnel = f0 + (Vec3::ONE - f0) * (1.0 - vh).powi(5);
            let reflection = n * (2.0 * n.dot(v)) - v;
            let studio = 0.2 + 0.6 * reflection.y.max(0.0) + 0.8 * reflection.x.abs().powi(16);
            let color = base * (1.0 - metal) * (0.2 * ao + nl * 0.8)
                + fresnel * (d * g / (4.0 * nl * nv).max(0.01) * nl + studio * (1.0 - rough * 0.7));
            let color = (color / (Vec3::ONE + color)).powf(1.0 / 2.2) * 255.0;
            output.pixels[y * 320 + x] =
                egui::Color32::from_rgb(color.x as u8, color.y as u8, color.z as u8);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_depth_changes_flat_preview_intersection_and_silhouette() {
        let mut images = Images::new();
        images.insert(
            "height".into(),
            image::RgbaImage::from_pixel(4, 4, image::Rgba([255; 4])),
        );
        let mut f = Finish::default();
        let camera = Vec3::new(0.0, 0.0, 3.2);
        assert_eq!(flat_hit(&f, &images, camera, -Vec3::Z).unwrap().0.z, 0.0);
        let flat = render(&f, &images, false, 0.9, 0.2);
        f.mesh_depth_cm = 5.0;
        assert!((flat_hit(&f, &images, camera, -Vec3::Z).unwrap().0.z - 0.05).abs() < 1e-5);
        let raised = render(&f, &images, false, 0.9, 0.2);
        let background = egui::Color32::from_rgb(30, 33, 36);
        assert!(
            flat.pixels
                .iter()
                .zip(&raised.pixels)
                .any(|(a, b)| (*a == background) != (*b == background))
        );
    }
    #[test]
    fn preview_orbit_and_pbr_adjustments_change_shading_without_geometry_displacement() {
        let mut images = Images::new();
        images.insert(
            "base".into(),
            image::RgbaImage::from_fn(8, 8, |x, _| {
                image::Rgba(if x < 4 {
                    [170, 90, 50, 255]
                } else {
                    [80, 50, 30, 255]
                })
            }),
        );
        images.insert(
            "normal".into(),
            image::RgbaImage::from_pixel(8, 8, image::Rgba([160, 210, 240, 255])),
        );
        let mut f = Finish::default();
        let flat = render(&f, &images, false, 0.0, 0.0);
        let sphere = render(&f, &images, true, 0.0, 0.0);
        let orbit = render(&f, &images, true, 0.6, 0.3);
        assert_ne!(flat.pixels, sphere.pixels);
        assert_ne!(sphere.pixels, orbit.pixels);
        f.glossiness = 0.95;
        assert_ne!(sphere.pixels, render(&f, &images, true, 0.0, 0.0).pixels);
        f.relief = 0.0;
        let smooth = render(&f, &images, true, 0.0, 0.0);
        f.relief = 3.0;
        let rough = render(&f, &images, true, 0.0, 0.0);
        assert_ne!(smooth.pixels, rough.pixels);
        let background = egui::Color32::from_rgb(30, 33, 36);
        assert_eq!(
            smooth.pixels.iter().filter(|p| **p == background).count(),
            rough.pixels.iter().filter(|p| **p == background).count()
        );
        let unscaled = render(&f, &images, false, 0.0, 0.0);
        f.size_cm = [30.0, 50.0];
        assert_ne!(unscaled.pixels, render(&f, &images, false, 0.0, 0.0).pixels);
        f.tint = [0.5, 1.0, 0.5];
        assert_ne!(unscaled.pixels, render(&f, &images, false, 0.0, 0.0).pixels);
    }
}
