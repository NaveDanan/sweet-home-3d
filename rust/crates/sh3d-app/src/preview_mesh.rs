//! Depth-tested offscreen mesh painting for interactive furniture previews.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, mpsc};

use eframe::egui::{self, Color32, Pos2, Rect};

#[derive(Clone)]
pub(crate) struct Triangle {
    /// Screen x/y relative to the preview and reciprocal camera distance.
    pub positions: [[f32; 3]; 3],
    pub colors: [Color32; 3],
    pub uv: [Pos2; 3],
    pub texture: Option<Arc<egui::ColorImage>>,
}

pub(crate) fn weights(point: Pos2, positions: &[[f32; 3]; 3]) -> Option<([f32; 3], f32)> {
    let [a, b, c] = *positions;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
    if area.abs() < 1e-8 {
        return None;
    }
    let wa = ((b[0] - point.x) * (c[1] - point.y) - (c[0] - point.x) * (b[1] - point.y)) / area;
    let wb = ((c[0] - point.x) * (a[1] - point.y) - (a[0] - point.x) * (c[1] - point.y)) / area;
    let wc = 1.0 - wa - wb;
    if wa < -1e-6 || wb < -1e-6 || wc < -1e-6 {
        return None;
    }
    let w = [wa * a[2], wb * b[2], wc * c[2]];
    let depth = w.iter().sum::<f32>();
    (depth > 0.0).then(|| (w.map(|w| w / depth), depth))
}

fn texel(image: &egui::ColorImage, uv: Pos2) -> [f32; 4] {
    let x = uv.x.rem_euclid(1.0) * image.size[0] as f32 - 0.5;
    let y = uv.y.rem_euclid(1.0) * image.size[1] as f32 - 0.5;
    let sample = |dx: i32, dy: i32| {
        let column = (x.floor() as i32 + dx).rem_euclid(image.size[0] as i32) as usize;
        let row = (y.floor() as i32 + dy).rem_euclid(image.size[1] as i32) as usize;
        image.pixels[row * image.size[0] + column]
            .to_srgba_unmultiplied()
            .map(f32::from)
    };
    let [a, b, c, d] = [sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)];
    let (fx, fy) = (x - x.floor(), y - y.floor());
    std::array::from_fn(|i| {
        ((a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
            / 255.0
    })
}

// Adjacent triangles must own their common edge exactly once. Inclusive
// barycentrics are useful for picking, but would blend a glass seam twice.
fn owns_boundary(point: Pos2, positions: &[[f32; 3]; 3]) -> bool {
    let [a, b, c] = *positions;
    let orientation = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).signum();
    [(a, b), (b, c), (c, a)].into_iter().all(|(a, b)| {
        let dx = (b[0] - a[0]) * orientation;
        let dy = (b[1] - a[1]) * orientation;
        let edge = dx * (point.y - a[1]) - dy * (point.x - a[0]);
        edge.abs() > 1e-5 || dy < 0.0 || (dy == 0.0 && dx > 0.0)
    })
}

fn rasterize(triangles: &[Triangle], size: [usize; 2]) -> egui::ColorImage {
    let mut image = egui::ColorImage::filled(size, Color32::from_gray(229));
    let mut depth = vec![0.0_f32; size[0] * size[1]];
    // Opaque fragments populate depth first. Glass and alpha textures blend
    // afterward, from back to front, while still respecting opaque occluders.
    let mut order = (0..triangles.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| {
        let distance = |i: usize| triangles[i].positions.iter().map(|p| p[2]).sum::<f32>();
        distance(a).total_cmp(&distance(b))
    });
    for transparent in [false, true] {
        for &index in &order {
            let triangle = &triangles[index];
            if transparent
                && triangle.texture.is_none()
                && triangle.colors.iter().all(|c| c.a() == 255)
            {
                continue;
            }
            let positions = triangle.positions.map(|[x, y, z]| [x * 2.0, y * 2.0, z]);
            let min_x = positions
                .iter()
                .map(|p| p[0])
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as usize;
            let min_y = positions
                .iter()
                .map(|p| p[1])
                .fold(f32::INFINITY, f32::min)
                .floor()
                .max(0.0) as usize;
            let max_x = positions
                .iter()
                .map(|p| p[0])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .max(0.0) as usize;
            let max_y = positions
                .iter()
                .map(|p| p[1])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil()
                .max(0.0) as usize;
            let colors = triangle
                .colors
                .map(|color| color.to_srgba_unmultiplied().map(f32::from));
            for y in min_y..max_y.min(size[1]) {
                for x in min_x..max_x.min(size[0]) {
                    let point = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                    let Some((w, z)) = weights(point, &positions) else {
                        continue;
                    };
                    if !owns_boundary(point, &positions) {
                        continue;
                    }
                    let pixel = y * size[0] + x;
                    if z <= depth[pixel] + 1e-8 {
                        continue;
                    }
                    let mut color: [f32; 4] = std::array::from_fn(|channel| {
                        (0..3).map(|i| w[i] * colors[i][channel]).sum()
                    });
                    if let Some(texture) = &triangle.texture {
                        let uv = egui::pos2(
                            (0..3).map(|i| w[i] * triangle.uv[i].x).sum(),
                            (0..3).map(|i| w[i] * triangle.uv[i].y).sum(),
                        );
                        let sample = texel(texture, uv);
                        for channel in 0..4 {
                            color[channel] *= sample[channel];
                        }
                    }
                    let alpha = color[3].clamp(0.0, 255.0) / 255.0;
                    if alpha < 0.001 || (alpha < 0.999) != transparent {
                        continue;
                    }
                    let previous = image.pixels[pixel].to_array();
                    let channel = |i: usize| {
                        (color[i] * alpha + f32::from(previous[i]) * (1.0 - alpha))
                            .round()
                            .clamp(0.0, 255.0) as u8
                    };
                    image.pixels[pixel] = Color32::from_rgb(channel(0), channel(1), channel(2));
                    if !transparent {
                        depth[pixel] = z;
                    }
                }
            }
        }
    }
    image
}

#[derive(Default)]
struct Cache {
    key: Option<u64>,
    texture: Option<egui::TextureHandle>,
    job: Option<mpsc::Receiver<(u64, egui::ColorImage)>>,
}

pub(crate) fn paint(ui: &egui::Ui, rect: Rect, triangles: Vec<Triangle>) {
    let size = [
        (rect.width() * 2.0).round() as usize,
        (rect.height() * 2.0).round() as usize,
    ];
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    size.hash(&mut hash);
    for triangle in &triangles {
        for point in triangle.positions {
            point.map(f32::to_bits).hash(&mut hash);
        }
        for uv in triangle.uv {
            [uv.x.to_bits(), uv.y.to_bits()].hash(&mut hash);
        }
        for color in triangle.colors {
            color.to_array().hash(&mut hash);
        }
        triangle
            .texture
            .as_ref()
            .map(|image| Arc::as_ptr(image) as usize)
            .hash(&mut hash);
    }
    let key = hash.finish();
    let cache = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Cache>>>(ui.id().with("preview_mesh"))
            .clone()
    });
    let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(job) = &cache.job {
        match job.try_recv() {
            Ok((key, image)) => {
                if let Some(texture) = &mut cache.texture {
                    texture.set(image, egui::TextureOptions::LINEAR);
                } else {
                    cache.texture = Some(ui.ctx().load_texture(
                        "furniture-opening-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                cache.key = Some(key);
                cache.job = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => cache.job = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
    if cache.key != Some(key) && cache.job.is_none() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let ctx = ui.ctx().clone();
        if std::thread::Builder::new()
            .name("sh3d-opening-preview".into())
            .spawn(move || {
                let image = rasterize(&triangles, size);
                let _ = sender.send((key, image));
                ctx.request_repaint();
            })
            .is_ok()
        {
            cache.job = Some(receiver);
        }
    }
    if let Some(texture) = &cache.texture {
        ui.painter().image(
            texture.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_quad_has_no_doubly_blended_diagonal_seam() {
        let face = |positions| Triangle {
            positions,
            colors: [Color32::from_rgba_unmultiplied(255, 0, 0, 128); 3],
            uv: [Pos2::ZERO; 3],
            texture: None,
        };
        let a = face([[0.0, 0.0, 0.02], [10.0, 0.0, 0.02], [10.0, 10.0, 0.02]]);
        let b = face([[0.0, 0.0, 0.02], [10.0, 10.0, 0.02], [0.0, 10.0, 0.02]]);
        let image = rasterize(&[a, b], [20, 20]);
        assert!(image.pixels.iter().all(|pixel| *pixel == image.pixels[1]));
    }

    #[test]
    fn crossing_faces_use_depth_at_the_pixel_instead_of_triangle_order() {
        let face = |depths: [f32; 3], color| Triangle {
            positions: [
                [0.0, 0.0, depths[0]],
                [10.0, 0.0, depths[1]],
                [0.0, 10.0, depths[2]],
            ],
            colors: [color; 3],
            uv: [Pos2::ZERO; 3],
            texture: None,
        };
        let a = face([0.01, 0.03, 0.01], Color32::RED);
        let b = face([0.02; 3], Color32::BLUE);
        let image = rasterize(&[a.clone(), b.clone()], [20, 20]);
        assert_eq!(image.pixels[2 * 20 + 2], Color32::BLUE);
        assert_eq!(image.pixels[2 * 20 + 14], Color32::RED);
        assert_eq!(image.pixels, rasterize(&[b, a], [20, 20]).pixels);
    }

    #[test]
    fn transparent_foreground_blends_but_hidden_glass_does_not_show_through() {
        let face = |depth, color| Triangle {
            positions: [[0.0, 0.0, depth], [10.0, 0.0, depth], [0.0, 10.0, depth]],
            colors: [color; 3],
            uv: [Pos2::ZERO; 3],
            texture: None,
        };
        let solid = face(0.02, Color32::BLUE);
        let glass = face(0.03, Color32::from_rgba_unmultiplied(255, 0, 0, 128));
        let image = rasterize(&[solid.clone(), glass], [20, 20]);
        let pixel = image.pixels[2 * 20 + 2];
        assert!((i32::from(pixel.r()) - 128).abs() <= 1);
        assert!((i32::from(pixel.b()) - 127).abs() <= 1);
        let behind = face(0.01, Color32::from_rgba_unmultiplied(255, 0, 0, 128));
        assert_eq!(
            rasterize(&[solid, behind], [20, 20]).pixels[2 * 20 + 2],
            Color32::BLUE
        );
    }
}
