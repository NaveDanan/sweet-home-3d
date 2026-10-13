//! Height-map coatings for architectural faces. The UV lattice is shared by
//! adjacent triangles, including triangles around doors and windows. Clipping
//! each original triangle preserves those openings instead of filling a quad.
use crate::raster3d::*;
use glam::{Vec2, Vec3};
use sh3d_scene::{SceneMaterialSlot, SceneSurfaceTextures};
use std::collections::BTreeMap;

const MAX_FACE_CELLS: f32 = 60_000.0;
const MAX_SCENE_CELLS: f32 = 180_000.0;

struct Coating {
    texture: usize,
    depth: f32,
    density: f32,
    edges: BTreeMap<([i64; 3], [i64; 3]), Edge>,
}

struct Edge {
    count: usize,
    owner: u64,
    triangle: RasterTriangle,
    uv: RasterTextureBinding,
    corner: usize,
}

fn architectural(slot: Option<SceneMaterialSlot>) -> bool {
    matches!(
        slot,
        Some(
            SceneMaterialSlot::WallLeft
                | SceneMaterialSlot::WallRight
                | SceneMaterialSlot::RoomFloor
                | SceneMaterialSlot::RoomCeiling
        )
    )
}

fn point_key(p: Vec3) -> [i64; 3] {
    p.to_array().map(|v| (f64::from(v) * 1000.0).round() as i64)
}

fn bounds(uv: [Vec2; 3]) -> (Vec2, Vec2) {
    (uv[0].min(uv[1]).min(uv[2]), uv[0].max(uv[1]).max(uv[2]))
}

fn valid_uv(uv: [Vec2; 3]) -> bool {
    uv.iter().all(|p| p.is_finite()) && (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]).abs() > 1e-10
}

pub(crate) fn apply(scene: &mut RasterScene, surfaces: &SceneSurfaceTextures, offset: usize) {
    let slots: BTreeMap<_, _> = scene
        .appearance_slot_bindings
        .iter()
        .map(|b| (b.triangle_key, b.appearance_slot))
        .collect();
    let textures: BTreeMap<_, _> = scene
        .texture_bindings
        .iter()
        .map(|b| (b.triangle_key, *b))
        .collect();
    let materials: BTreeMap<_, _> = scene
        .material_bindings
        .iter()
        .map(|b| (b.triangle_key, *b))
        .collect();
    let mut coatings = Vec::new();
    let mut assignments = BTreeMap::new();
    let eligible = surfaces
        .finishes
        .iter()
        .filter(|f| architectural(f.slot) && f.finish.mesh_depth_cm > 0.0 && f.height.is_some())
        .count();
    if eligible == 0 {
        return;
    }
    let cell_budget = MAX_FACE_CELLS.min(MAX_SCENE_CELLS / eligible as f32);
    for f in &surfaces.finishes {
        if !architectural(f.slot) || f.finish.mesh_depth_cm <= 0.0 {
            continue;
        }
        let Some(index) = f.height.map(|i| i + offset) else {
            continue;
        };
        let Some(height) = scene.textures.get(index) else {
            continue;
        };
        if height.width == 0
            || height.height == 0
            || height.rgba.len() != height.width as usize * height.height as usize * 4
        {
            continue;
        }
        let group = raster_group_id(&f.source_id);
        let slot = f.slot.unwrap() as u64;
        let targets: Vec<_> = scene
            .triangle_groups
            .iter()
            .filter(|r| r.group == group)
            .flat_map(|r| &scene.triangles[r.first_triangle..r.first_triangle + r.triangle_count])
            .filter(|t| slots.get(&t.key) == Some(&slot))
            .filter_map(|t| {
                textures
                    .get(&t.key)
                    .filter(|uv| valid_uv(uv.texture_coordinates))
                    .map(|uv| (t, uv))
            })
            .collect();
        if targets.is_empty() {
            continue;
        }
        let limit = match f.finish.quality.as_str() {
            "4k" => 384.0,
            "2k" => 256.0,
            _ => 128.0,
        };
        // Start near 1 cm spacing, then reduce density for large finished faces.
        // The budget is independent of display pixels and is deterministic on reopen.
        let mut density = f.finish.size_cm[0]
            .min(f.finish.size_cm[1])
            .clamp(1.0, limit);
        let estimate = |d: f32| {
            targets
                .iter()
                .map(|(_, uv)| {
                    let (min, max) = bounds(uv.texture_coordinates);
                    let span = (max * d).ceil() - (min * d).floor();
                    (span.x.max(1.0) + 1.0) * (span.y.max(1.0) + 1.0)
                })
                .sum::<f32>()
        };
        while estimate(density) > cell_budget && density > 1e-6 {
            density *= 0.8;
        }
        if !density.is_finite()
            || estimate(density) > cell_budget
            || targets.iter().any(|(_, uv)| {
                uv.texture_coordinates
                    .iter()
                    .any(|p| (*p * density).abs().max_element() > 1_000_000.0)
            })
        {
            continue;
        }
        let mut coating = Coating {
            texture: index,
            depth: f.finish.mesh_depth_cm,
            density,
            edges: BTreeMap::new(),
        };
        for (t, uv) in targets {
            assignments.insert(t.key, coatings.len());
            for corner in 0..3 {
                let a = point_key(t.vertices[corner].position_world_cm);
                let b = point_key(t.vertices[(corner + 1) % 3].position_world_cm);
                let edge = if a < b { (a, b) } else { (b, a) };
                coating
                    .edges
                    .entry(edge)
                    .and_modify(|e| e.count += 1)
                    .or_insert_with(|| Edge {
                        count: 1,
                        owner: group,
                        triangle: t.clone(),
                        uv: *uv,
                        corner,
                    });
            }
        }
        coatings.push(coating);
    }
    if assignments.is_empty() {
        return;
    }
    let old_triangles = std::mem::take(&mut scene.triangles);
    let old_groups = std::mem::take(&mut scene.triangle_groups);
    scene.texture_bindings.clear();
    scene.material_bindings.clear();
    scene.appearance_slot_bindings.clear();
    let mut runs: BTreeMap<usize, (u64, usize)> = old_groups
        .iter()
        .map(|r| (r.first_triangle, (r.group, r.triangle_count)))
        .collect();
    let mut group = 0;
    let mut remaining = 0;
    for (i, t) in old_triangles.iter().enumerate() {
        if let Some((next, count)) = runs.remove(&i) {
            group = next;
            remaining = count;
        }
        if remaining == 0 {
            group = 0;
        }
        remaining = remaining.saturating_sub(1);
        let first = scene.triangles.len();
        let material = materials.get(&t.key).copied();
        let slot = slots.get(&t.key).copied();
        let texture = textures.get(&t.key).copied();
        if let Some(&index) = assignments.get(&t.key) {
            let c = &coatings[index];
            let uv = texture.unwrap();
            let (min, max) = bounds(uv.texture_coordinates);
            let min = (min * c.density).floor().as_ivec2();
            let max = (max * c.density).ceil().as_ivec2();
            for y in min.y..max.y {
                for x in min.x..max.x {
                    let lo = Vec2::new(x as f32, y as f32) / c.density;
                    let hi = Vec2::new((x + 1) as f32, (y + 1) as f32) / c.density;
                    let polygon = clip_cell(&uv.texture_coordinates, lo, hi);
                    for j in 1..polygon.len().saturating_sub(1) {
                        let coords = [polygon[0], polygon[j], polygon[j + 1]];
                        // Clipping on an existing diagonal can leave round-off
                        // slivers. They must not become zero-area mesh faces.
                        if (coords[1] - coords[0])
                            .perp_dot(coords[2] - coords[0])
                            .abs()
                            < 1e-5 / (c.density * c.density)
                        {
                            continue;
                        }
                        let vertices = coords.map(|p| {
                            displaced(t, uv.texture_coordinates, p, &scene.textures[c.texture], c)
                        });
                        let mut material = material;
                        // Geometry supplies depth; don't shift the texture again with parallax.
                        if let Some(m) = &mut material {
                            m.height_texture_index = None;
                        }
                        emit(
                            scene,
                            t,
                            vertices,
                            Some(RasterTextureBinding {
                                texture_coordinates: coords,
                                ..uv
                            }),
                            material,
                            slot,
                        );
                    }
                }
            }
        } else {
            emit(scene, t, t.vertices, texture, material, slot);
        }
        scene.close_triangle_group(group, first);
    }
    // Seal the coating at wall tops, corners and opening reveals. Interior
    // triangulation edges have two owners and do not get skirts.
    for c in &coatings {
        for e in c.edges.values().filter(|e| e.count == 1) {
            let t = &e.triangle;
            let uv = e.uv;
            let a = uv.texture_coordinates[e.corner];
            let b = uv.texture_coordinates[(e.corner + 1) % 3];
            let mut cuts = vec![0.0, 1.0];
            for axis in 0..2 {
                let delta = b[axis] - a[axis];
                if delta.abs() < 1e-8 {
                    continue;
                }
                let lo = (a[axis].min(b[axis]) * c.density).floor() as i32;
                let hi = (a[axis].max(b[axis]) * c.density).ceil() as i32;
                for cell in lo..=hi {
                    let f = (cell as f32 / c.density - a[axis]) / delta;
                    if f > 1e-6 && f < 1.0 - 1e-6 {
                        cuts.push(f);
                    }
                }
            }
            cuts.sort_by(f32::total_cmp);
            cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            let first = scene.triangles.len();
            for pair in cuts.windows(2) {
                let u = [a.lerp(b, pair[0]), a.lerp(b, pair[1])];
                let base = u.map(|p| interpolate(t, uv.texture_coordinates, p));
                let raised = u.map(|p| {
                    displaced(t, uv.texture_coordinates, p, &scene.textures[c.texture], c)
                });
                let rise = (raised[0].position_world_cm - base[0].position_world_cm)
                    + (raised[1].position_world_cm - base[1].position_world_cm);
                let normal = (base[1].position_world_cm - base[0].position_world_cm)
                    .cross(rise)
                    .normalize_or_zero();
                if normal.length_squared() < 0.5 {
                    continue;
                }
                let verts = [base[0], base[1], raised[1], raised[0]].map(|v| RasterVertex {
                    normal_world: normal,
                    ..v
                });
                let mut material = materials.get(&t.key).copied();
                if let Some(m) = &mut material {
                    m.height_texture_index = None;
                    m.normal_texture_index = None;
                }
                let mut skirt = t.clone();
                skirt.cull_face = RasterCullFace::None;
                for indices in [[0, 1, 2], [0, 2, 3]] {
                    emit(
                        scene,
                        &skirt,
                        indices.map(|i| verts[i]),
                        Some(RasterTextureBinding {
                            texture_coordinates: indices
                                .map(|i| if i == 0 || i == 3 { u[0] } else { u[1] }),
                            ..uv
                        }),
                        material,
                        slots.get(&t.key).map(|slot| slot | (1 << 63)),
                    );
                }
            }
            scene.close_triangle_group(e.owner, first);
        }
    }
}

fn emit(
    scene: &mut RasterScene,
    original: &RasterTriangle,
    vertices: [RasterVertex; 3],
    texture: Option<RasterTextureBinding>,
    material: Option<RasterMaterialBinding>,
    slot: Option<u64>,
) {
    let key = scene.triangles.len() as u64;
    scene.triangles.push(RasterTriangle {
        key,
        vertices,
        ..original.clone()
    });
    if let Some(b) = texture {
        scene.texture_bindings.push(RasterTextureBinding {
            triangle_key: key,
            ..b
        });
    }
    if let Some(b) = material {
        scene.material_bindings.push(RasterMaterialBinding {
            triangle_key: key,
            ..b
        });
    }
    if let Some(slot) = slot {
        scene
            .appearance_slot_bindings
            .push(RasterAppearanceSlotBinding {
                triangle_key: key,
                appearance_slot: slot,
            });
    }
}

fn clip_cell(triangle: &[Vec2; 3], min: Vec2, max: Vec2) -> Vec<Vec2> {
    let mut polygon = triangle.to_vec();
    for (axis, boundary, greater) in [
        (0, min.x, true),
        (0, max.x, false),
        (1, min.y, true),
        (1, max.y, false),
    ] {
        let input = std::mem::take(&mut polygon);
        if input.is_empty() {
            break;
        }
        let inside = |p: Vec2| {
            if greater {
                p[axis] >= boundary
            } else {
                p[axis] <= boundary
            }
        };
        let mut prev = *input.last().unwrap();
        for curr in input {
            if inside(prev) != inside(curr) {
                let f = (boundary - prev[axis]) / (curr[axis] - prev[axis]);
                let mut p = prev.lerp(curr, f);
                p[axis] = boundary;
                polygon.push(p);
            }
            if inside(curr) {
                polygon.push(curr);
            }
            prev = curr;
        }
    }
    polygon
}

fn interpolate(t: &RasterTriangle, uv: [Vec2; 3], p: Vec2) -> RasterVertex {
    let a = uv[1] - uv[0];
    let b = uv[2] - uv[0];
    let det = a.perp_dot(b);
    let d = p - uv[0];
    let v = d.perp_dot(b) / det;
    let w = a.perp_dot(d) / det;
    let u = 1.0 - v - w;
    RasterVertex {
        position_world_cm: t.vertices[0].position_world_cm * u
            + t.vertices[1].position_world_cm * v
            + t.vertices[2].position_world_cm * w,
        normal_world: (t.vertices[0].normal_world * u
            + t.vertices[1].normal_world * v
            + t.vertices[2].normal_world * w)
            .normalize_or_zero(),
    }
}

fn height(texture: &RasterTexture, uv: Vec2) -> f32 {
    let x = uv.x.rem_euclid(1.0) * texture.width as f32 - 0.5;
    let y = (1.0 - uv.y.rem_euclid(1.0)) * texture.height as f32 - 0.5;
    let read = |x: i64, y: i64| {
        let x = x.rem_euclid(texture.width as i64) as usize;
        let y = y.rem_euclid(texture.height as i64) as usize;
        texture.rgba[(y * texture.width as usize + x) * 4] as f32 / 255.0
    };
    let ix = x.floor() as i64;
    let iy = y.floor() as i64;
    let fx = x - x.floor();
    let fy = y - y.floor();
    (read(ix, iy) * (1.0 - fx) + read(ix + 1, iy) * fx) * (1.0 - fy)
        + (read(ix, iy + 1) * (1.0 - fx) + read(ix + 1, iy + 1) * fx) * fy
}

fn displaced(
    t: &RasterTriangle,
    uv: [Vec2; 3],
    p: Vec2,
    texture: &RasterTexture,
    c: &Coating,
) -> RasterVertex {
    let mut vertex = interpolate(t, uv, p);
    let n = vertex.normal_world;
    vertex.position_world_cm += n * (height(texture, p) * c.depth);
    let step = 0.5 / c.density;
    let du = (interpolate(t, uv, p + Vec2::X * step).position_world_cm
        - interpolate(t, uv, p - Vec2::X * step).position_world_cm)
        + n * ((height(texture, p + Vec2::X * step) - height(texture, p - Vec2::X * step))
            * c.depth);
    let dv = (interpolate(t, uv, p + Vec2::Y * step).position_world_cm
        - interpolate(t, uv, p - Vec2::Y * step).position_world_cm)
        + n * ((height(texture, p + Vec2::Y * step) - height(texture, p - Vec2::Y * step))
            * c.depth);
    let mut normal = du.cross(dv).normalize_or_zero();
    if normal.dot(n) < 0.0 {
        normal = -normal;
    }
    if normal.length_squared() > 0.5 {
        vertex.normal_world = normal;
    }
    vertex
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;
    use sh3d_core::finishes::Finish;
    use sh3d_scene::SceneFinishBinding;

    fn fixture(rects: &[[f32; 4]]) -> (RasterScene, SceneSurfaceTextures) {
        let mut scene = RasterScene::default();
        scene.textures.push(RasterTexture {
            key: "height".into(),
            width: 8,
            height: 8,
            rgba: (0..64)
                .flat_map(|i| {
                    let value = if i % 8 < 4 { 32 } else { 224 };
                    [value, value, value, 255]
                })
                .collect(),
        });
        for &[x, y, width, height] in rects {
            let points = [
                Vec2::new(x, y),
                Vec2::new(x + width, y),
                Vec2::new(x + width, y + height),
                Vec2::new(x, y + height),
            ];
            for corners in [[0, 1, 2], [0, 2, 3]] {
                let key = scene.triangles.len() as u64;
                scene.triangles.push(RasterTriangle {
                    key,
                    color: Vec4::ONE,
                    cull_face: RasterCullFace::Back,
                    vertices: corners.map(|i| RasterVertex {
                        position_world_cm: points[i].extend(0.0),
                        normal_world: Vec3::Z,
                    }),
                });
                scene.texture_bindings.push(RasterTextureBinding {
                    triangle_key: key,
                    texture_index: 0,
                    texture_coordinates: corners.map(|i| points[i] / 10.0),
                });
                scene
                    .appearance_slot_bindings
                    .push(RasterAppearanceSlotBinding {
                        triangle_key: key,
                        appearance_slot: SceneMaterialSlot::WallLeft as u64,
                    });
                scene.material_bindings.push(RasterMaterialBinding {
                    base_color_encoding: Default::default(),
                    optical_surface: None,
                    triangle_key: key,
                    ambient_rgb: Vec3::ONE,
                    specular_rgb: Vec3::ONE,
                    shininess: 0.0,
                    roughness: 0.8,
                    metallic: 0.0,
                    normal_texture_index: Some(0),
                    roughness_texture_index: None,
                    metallic_texture_index: None,
                    occlusion_texture_index: None,
                    emissive_texture_index: None,
                    emissive_color_linear: None,
                    opacity_texture_index: None,
                    height_texture_index: Some(0),
                    thin_translucent: false,
                });
            }
        }
        scene.close_triangle_group(raster_group_id(&"wall".into()), 0);
        let surfaces = SceneSurfaceTextures {
            finishes: vec![SceneFinishBinding {
                source_id: "wall".into(),
                slot: Some(SceneMaterialSlot::WallLeft),
                finish: Finish {
                    mesh_depth_cm: 2.0,
                    size_cm: [10.0; 2],
                    ..Default::default()
                },
                normal: Some(0),
                roughness: None,
                metallic: None,
                ao: None,
                height: Some(0),
            }],
            ..Default::default()
        };
        (scene, surfaces)
    }

    #[test]
    fn height_changes_mesh_and_seals_edges_with_valid_bindings() {
        let (mut scene, surfaces) = fixture(&[[0.0, 0.0, 20.0, 20.0]]);
        apply(&mut scene, &surfaces, 0);
        assert!(scene.triangles.len() > 100);
        let mut raised = Vec::new();
        let mut edges = BTreeMap::new();
        for (i, t) in scene.triangles.iter().enumerate() {
            assert_eq!(t.key, i as u64);
            assert_eq!(scene.texture_bindings[i].triangle_key, t.key);
            assert_eq!(scene.material_bindings[i].height_texture_index, None);
            assert_eq!(scene.appearance_slot_bindings[i].triangle_key, t.key);
            for v in t.vertices {
                assert!(v.normal_world.is_finite());
                assert!((v.normal_world.length() - 1.0).abs() < 1e-4);
                assert!((0.0..=2.0).contains(&v.position_world_cm.z));
            }
            if t.cull_face == RasterCullFace::Back {
                raised.extend(t.vertices.map(|v| v.position_world_cm.z));
            }
            for j in 0..3 {
                let a = point_key(t.vertices[j].position_world_cm);
                let b = point_key(t.vertices[(j + 1) % 3].position_world_cm);
                if a != b {
                    *edges
                        .entry(if a < b { (a, b) } else { (b, a) })
                        .or_insert(0) += 1;
                }
            }
        }
        assert!(
            raised.iter().copied().fold(f32::MIN, f32::max)
                - raised.iter().copied().fold(f32::MAX, f32::min)
                > 1.0
        );
        // Every upper edge is shared by two triangles: no cracks along the
        // source diagonal, the height lattice, or the coating skirts.
        for ((a, b), count) in edges {
            if a[2] != 0 || b[2] != 0 {
                assert_eq!(count, 2, "open edge {a:?} -> {b:?}");
            }
        }
        assert_eq!(
            scene
                .triangle_groups
                .iter()
                .map(|r| r.triangle_count)
                .sum::<usize>(),
            scene.triangles.len()
        );
    }

    #[test]
    fn opening_stays_empty_and_unselected_surface_is_unchanged() {
        let (mut scene, surfaces) = fixture(&[
            [0.0, 0.0, 20.0, 5.0],
            [0.0, 15.0, 20.0, 5.0],
            [0.0, 5.0, 5.0, 10.0],
            [15.0, 5.0, 5.0, 10.0],
            [30.0, 0.0, 20.0, 20.0],
        ]);
        let original = scene.triangles[8..].to_vec();
        for b in &mut scene.appearance_slot_bindings[8..] {
            b.appearance_slot = SceneMaterialSlot::WallRight as u64;
        }
        apply(&mut scene, &surfaces, 0);
        let mut area = 0.0;
        for t in scene
            .triangles
            .iter()
            .filter(|t| t.cull_face == RasterCullFace::Back)
        {
            let [a, b, c] = t.vertices.map(|v| v.position_world_cm);
            if a.x >= 30.0 {
                continue;
            }
            let centre = (a + b + c) / 3.0;
            assert!(!(centre.x > 5.0 && centre.x < 15.0 && centre.y > 5.0 && centre.y < 15.0));
            area += (b - a).cross(c - a).z.abs() * 0.5;
        }
        assert!((area - 300.0).abs() < 0.01);
        for t in original {
            assert!(scene.triangles.iter().any(|new| new.vertices == t.vertices));
        }
    }

    #[test]
    fn missing_height_zero_depth_and_furniture_preserve_geometry() {
        let (scene, surfaces) = fixture(&[[0.0, 0.0, 20.0, 20.0]]);
        for mode in 0..3 {
            let mut result = scene.clone();
            let mut surfaces = surfaces.clone();
            match mode {
                0 => surfaces.finishes[0].height = None,
                1 => surfaces.finishes[0].finish.mesh_depth_cm = 0.0,
                _ => surfaces.finishes[0].slot = None,
            }
            apply(&mut result, &surfaces, 0);
            assert_eq!(result, scene);
        }
    }

    #[test]
    fn large_face_has_bounded_deterministic_subdivision() {
        let (mut a, surfaces) = fixture(&[[0.0, 0.0, 10_000.0, 10_000.0]]);
        let mut b = a.clone();
        apply(&mut a, &surfaces, 0);
        apply(&mut b, &surfaces, 0);
        assert!(a.triangles.len() > 100);
        assert!(a.triangles.len() < (MAX_FACE_CELLS * 4.0) as usize);
        assert_eq!(a, b);
    }
}
