//! Java Label3D's transparent text plane, shared by every 3D backend.
use crate::{
    RasterCullFace, RasterScene, RasterTexture, RasterTextureBinding, RasterTriangle, RasterVertex,
    raster_group_id,
};
use glam::{Vec2, Vec3, Vec4};
use sh3d_core::{Label, TextAlignment, TextStyle};
use sh3d_scene::{SceneGraph, SceneNodeKind};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, PartialEq)]
struct TextKey {
    text: String,
    style: TextStyle,
    color: Option<u32>,
    outline: Option<u32>,
}
struct TextImage {
    texture: RasterTexture,
    width: f32,
    height: f32,
    baseline: f32,
}

fn text_image(label: &Label) -> Option<Arc<TextImage>> {
    let style = label.style.as_ref()?;
    if !style.font_size.is_finite() || style.font_size <= 0.0 || label.text.trim().is_empty() {
        return None;
    }
    let key = TextKey {
        text: label.text.clone(),
        style: style.clone(),
        color: label.color,
        outline: label.outline_color,
    };
    static CACHE: OnceLock<Mutex<VecDeque<(TextKey, Arc<TextImage>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    {
        let mut entries = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = entries.iter().position(|(saved, _)| *saved == key) {
            let entry = entries.remove(index)?;
            let image = Arc::clone(&entry.1);
            entries.push_back(entry);
            return Some(image);
        }
    }
    let image = Arc::new(draw_text(&key)?);
    let mut entries = cache.lock().unwrap_or_else(|e| e.into_inner());
    // Bound retained texture memory. Position, angle, pitch and elevation edits
    // reuse the image; repainting and camera movement never rasterize glyphs.
    let mut bytes = entries
        .iter()
        .map(|(_, i)| i.texture.rgba.len())
        .sum::<usize>();
    while !entries.is_empty()
        && (entries.len() >= 128 || bytes + image.texture.rgba.len() > 32 * 1024 * 1024)
    {
        bytes -= entries.pop_front()?.1.texture.rgba.len();
    }
    entries.push_back((key, Arc::clone(&image)));
    Some(image)
}

fn draw_text(key: &TextKey) -> Option<TextImage> {
    use fontdb::{Family, Query, Style, Weight};
    let db = crate::text_fonts::installed_font_database();
    let name = match key.style.font_name.as_deref().unwrap_or("Tahoma") {
        "Dialog" | "SansSerif" => "Arial",
        "DialogInput" | "Monospaced" => "Courier New",
        "Serif" => "Times New Roman",
        name => name,
    };
    let id = db
        .query(&Query {
            families: &[
                Family::Name(name),
                Family::Name("Tahoma"),
                Family::Name("Arial"),
                Family::SansSerif,
            ],
            weight: if key.style.bold {
                Weight::BOLD
            } else {
                Weight::NORMAL
            },
            style: if key.style.italic {
                Style::Italic
            } else {
                Style::Normal
            },
            ..Query::default()
        })
        .or_else(|| db.faces().next().map(|face| face.id))?;
    db.with_face_data(id, |data, index| draw_face(key, data, index))
        .flatten()
}

struct Outline(PathBuilder);
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn paint(color: u32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8((color >> 16) as u8, (color >> 8) as u8, color as u8, 255);
    paint.anti_alias = true;
    paint
}

fn draw_face(key: &TextKey, data: &[u8], index: u32) -> Option<TextImage> {
    let face = rustybuzz::Face::from_slice(data, index)?;
    let stroke = if key.outline.is_some() {
        key.style.font_size * 0.05
    } else {
        0.0
    };
    let font_scale = (key.style.font_size - stroke) / face.units_per_em() as f32;
    let ascent = face.ascender() as f32 * font_scale;
    let line_height = ascent.ceil()
        + (-face.descender() as f32 * font_scale).ceil()
        + (face.line_gap() as f32 * font_scale).max(0.0).ceil();
    let mut lines = Vec::new();
    let mut width = 0.0_f32;
    for line in key.text.trim_end_matches('\n').split('\n') {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(line);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let line_width = shaped
            .glyph_positions()
            .iter()
            .map(|p| p.x_advance as f32)
            .sum::<f32>()
            * font_scale
            + 2.0 * stroke
            + if key.style.italic { ascent * 0.2 } else { 0.0 };
        width = width.max(line_width);
        lines.push((shaped, line_width));
    }
    let height = line_height * lines.len() as f32 + 2.0 * stroke;
    let baseline = ascent + line_height * (lines.len() - 1) as f32;
    if width <= 0.0 || height <= 0.0 || !width.is_finite() || !height.is_finite() {
        return None;
    }
    let ratio = (width / height).sqrt();
    let scale = if ratio > 1.0 {
        (255.0 * ratio).max(width.min(511.0 * ratio)).ceil() / width
    } else {
        (255.0 * ratio).max(height.min(511.0 / ratio)).ceil() / height
    };
    let scale = scale.min(4096.0 / width).min(4096.0 / height);
    let mut pixmap = Pixmap::new(
        (width * scale).ceil().max(1.0) as u32,
        (height * scale).ceil().max(1.0) as u32,
    )?;
    let fill = paint(key.color.unwrap_or(0));
    for (line_index, (shaped, line_width)) in lines.iter().enumerate() {
        let mut x = match key.style.alignment {
            TextAlignment::Left => 0.0,
            TextAlignment::Center => (width - line_width) / 2.0,
            TextAlignment::Right => width - line_width,
        } + stroke / 2.0;
        let y = ascent + line_height * line_index as f32;
        for (glyph, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let mut outline = Outline(PathBuilder::new());
            face.outline_glyph(ttf_parser::GlyphId(glyph.glyph_id as u16), &mut outline);
            if let Some(path) = outline.0.finish() {
                let skew = if key.style.italic && !face.is_italic() {
                    0.2
                } else {
                    0.0
                };
                let transform = Transform::from_row(
                    font_scale,
                    0.0,
                    skew * font_scale,
                    -font_scale,
                    x + position.x_offset as f32 * font_scale,
                    y - position.y_offset as f32 * font_scale,
                );
                let path = path.transform(transform)?;
                let transform = Transform::from_scale(scale, scale);
                if let Some(color) = key.outline {
                    pixmap.stroke_path(
                        &path,
                        &paint(color),
                        &Stroke {
                            width: stroke,
                            ..Stroke::default()
                        },
                        transform,
                        None,
                    );
                }
                pixmap.fill_path(&path, &fill, FillRule::Winding, transform, None);
                if key.style.bold && !face.is_bold() {
                    pixmap.stroke_path(
                        &path,
                        &fill,
                        &Stroke {
                            width: key.style.font_size / 30.0,
                            ..Stroke::default()
                        },
                        transform,
                        None,
                    );
                }
            }
            x += position.x_advance as f32 * font_scale;
        }
    }
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let p = p.demultiply();
            [p.red(), p.green(), p.blue(), p.alpha()]
        })
        .collect();
    Some(TextImage {
        texture: RasterTexture {
            key: String::new(),
            width: pixmap.width(),
            height: pixmap.height(),
            rgba,
        },
        width,
        height,
        baseline,
    })
}

pub(crate) fn append_labels(scene: &mut RasterScene, graph: &SceneGraph, key: &mut u64) {
    for node in graph.nodes_depth_first() {
        let SceneNodeKind::Label(label) = &node.kind else {
            continue;
        };
        if !node.visibility.effective {
            continue;
        }
        let Some(image) = text_image(label) else {
            continue;
        };
        let style = label.style.as_ref().unwrap();
        let left = match style.alignment {
            TextAlignment::Left => 0.0,
            TextAlignment::Center => -image.width / 2.0,
            TextAlignment::Right => -image.width,
        };
        let top = -image.baseline;
        let matrix = node.transform.matrix();
        let normal = matrix.transform_vector3(Vec3::Y).normalize_or_zero();
        let positions = [
            Vec3::new(left, 0.0, top),
            Vec3::new(left + image.width, 0.0, top),
            Vec3::new(left + image.width, 0.0, top + image.height),
            Vec3::new(left, 0.0, top + image.height),
        ];
        let uvs = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        let texture_index = scene.textures.len();
        let mut texture = image.texture.clone();
        texture.key = format!("label3d:{}", label.id);
        scene.textures.push(texture);
        let first = scene.triangles.len();
        for indices in [[0, 2, 1], [0, 3, 2]] {
            scene.triangles.push(RasterTriangle {
                key: *key,
                vertices: indices.map(|i| RasterVertex {
                    position_world_cm: matrix.transform_point3(positions[i]),
                    normal_world: normal,
                }),
                color: Vec4::ONE,
                cull_face: RasterCullFace::None,
            });
            scene.texture_bindings.push(RasterTextureBinding {
                triangle_key: *key,
                texture_index,
                texture_coordinates: indices.map(|i| uvs[i]),
            });
            *key += 1;
        }
        scene.close_triangle_group(raster_group_id(&label.id), first);
    }
}
