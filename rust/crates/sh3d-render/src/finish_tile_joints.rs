//! Physical tile joints on the existing room-floor owner. Cuts use its final
//! HomeTexture UVs, so tile size, rotation and phase agree with all PBR maps.
//! Clipping source triangles retains concave outlines and staircase holes.
use crate::raster3d::*;
use glam::{DVec2, Vec3};
use sh3d_core::finishes::TileJoints;
use sh3d_scene::{SceneMaterialSlot, SceneSurfaceTextures};
use std::collections::BTreeMap;

// Never enlarge a physical joint to fit a mesh budget. Excessively dense
// layouts retain their original floor instead; ordinary metre-size tiles are
// orders of magnitude below this limit.
const MAX_CELL_VISITS: f64 = 10_000.0;
const MAX_SCENE_CELL_VISITS: f64 = 40_000.0;

#[derive(Clone, Copy)]
struct Profile {
    size: DVec2,
    layout_uv_scale: DVec2,
    joints: TileJoints,
    grout_texture_index: Option<usize>,
}

impl Profile {
    fn cuts(self, axis: usize) -> Vec<f64> {
        let gap = f64::from(self.joints.width_cm) / self.size[axis] * 0.5;
        let bevel = f64::from(self.joints.bevel_cm) / self.size[axis];
        let mut cuts = vec![0., gap, gap + bevel, 1. - gap - bevel, 1. - gap, 1.];
        cuts.dedup();
        cuts
    }

    fn height(self, p: DVec2, cell: DVec2) -> f64 {
        let q = (p - cell).clamp(DVec2::ZERO, DVec2::ONE);
        let distance = q.min(DVec2::ONE - q) * self.size;
        let gap = f64::from(self.joints.width_cm) * 0.5;
        let bevel = f64::from(self.joints.bevel_cm);
        let amount = if bevel > 0. {
            ((gap + bevel - distance.min_element()) / bevel).clamp(0., 1.)
        } else if distance.min_element() < gap - 1e-9 {
            1.
        } else {
            0.
        };
        -f64::from(self.joints.depth_cm) * amount
    }
}

pub(crate) fn apply(scene: &mut RasterScene, surfaces: &SceneSurfaceTextures) {
    if !surfaces.finishes.iter().any(|f| {
        f.slot == Some(SceneMaterialSlot::RoomFloor)
            && f.finish.tile_joints.is_some_and(TileJoints::enabled)
    }) {
        return;
    }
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
    let mut assignments = BTreeMap::new();
    let mut total_visits = 0.;
    for f in &surfaces.finishes {
        let Some(joints) = f.finish.tile_joints.filter(|j| j.enabled()) else {
            continue;
        };
        if f.slot != Some(SceneMaterialSlot::RoomFloor) || f.finish.validate().is_err() {
            continue;
        }
        let owner = raster_group_id(&f.source_id);
        let mut targets = Vec::new();
        let mut visits = 0.;
        let mut physical_size = None;
        for group in scene.triangle_groups.iter().filter(|g| g.group == owner) {
            for t in
                &scene.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
            {
                // Borders share RoomFloor's paint slot; only the upward face
                // receives joints. Undersides use RoomCeiling and stay intact.
                if slots.get(&t.key) != Some(&(SceneMaterialSlot::RoomFloor as u64))
                    || t.vertices.iter().any(|v| v.normal_world.y < 0.999)
                {
                    continue;
                }
                let Some(uv) = textures.get(&t.key) else {
                    continue;
                };
                let p = uv.texture_coordinates.map(|p| p.as_dvec2());
                if p.iter()
                    .any(|p| !p.is_finite() || p.abs().max_element() > 1_000_000.)
                    || (p[1] - p[0]).perp_dot(p[2] - p[0]).abs() < 1e-14
                {
                    continue;
                }
                let texture_size = *physical_size.get_or_insert_with(|| {
                    let a = p[1] - p[0];
                    let b = p[2] - p[0];
                    let det = a.perp_dot(b);
                    let wa = (t.vertices[1].position_world_cm - t.vertices[0].position_world_cm)
                        .as_dvec3();
                    let wb = (t.vertices[2].position_world_cm - t.vertices[0].position_world_cm)
                        .as_dvec3();
                    // The final HomeTexture transform is authoritative, even
                    // when another paint editor retained old Finish metadata.
                    DVec2::new(
                        ((wa * b.y - wb * a.y) / det).length(),
                        ((wb * a.x - wa * b.x) / det).length(),
                    )
                });
                let size = joints.pitch_cm.map(|pitch| DVec2::from(pitch.map(f64::from)))
                    .unwrap_or(texture_size);
                let layout = p.map(|point| point * texture_size / size);
                if layout.iter().any(|point| !point.is_finite() || point.abs().max_element() > 1_000_000.) {
                    continue;
                }
                let (lo, hi) = bounds(layout);
                visits += ((hi.ceil() - lo.floor()).max(DVec2::ONE)).element_product();
                targets.push(t.key);
            }
        }
        if visits > MAX_CELL_VISITS || total_visits + visits > MAX_SCENE_CELL_VISITS {
            continue;
        }
        let Some(texture_size) = physical_size else { continue };
        let size = joints.pitch_cm.map(|pitch| DVec2::from(pitch.map(f64::from)))
            .unwrap_or(texture_size);
        if !size.is_finite()
            || size.min_element() <= f64::from(joints.width_cm + 2. * joints.bevel_cm)
        {
            continue;
        }
        total_visits += visits;
        let grout_texture_index = (joints.grout.is_some() && !targets.is_empty()).then(|| {
            scene
                .textures
                .iter()
                .position(|image| image.width == 1 && image.height == 1 && image.rgba == [255; 4])
                .unwrap_or_else(|| {
                    let index = scene.textures.len();
                    scene.textures.push(RasterTexture {
                        key: "finish-solid-grout-white".into(),
                        width: 1,
                        height: 1,
                        rgba: vec![255; 4],
                    });
                    index
                })
        });
        let profile = Profile {
            size,
            layout_uv_scale: texture_size / size,
            joints,
            grout_texture_index,
        };
        for key in targets {
            assignments.insert(key, profile);
        }
    }
    if assignments.is_empty() {
        return;
    }
    let triangles = std::mem::take(&mut scene.triangles);
    let groups = std::mem::take(&mut scene.triangle_groups);
    scene.texture_bindings.clear();
    scene.material_bindings.clear();
    scene.appearance_slot_bindings.clear();
    let mut groups = groups.into_iter().peekable();
    let mut owner = 0;
    let mut end = 0;
    for (index, t) in triangles.iter().enumerate() {
        if groups.peek().is_some_and(|g| g.first_triangle == index) {
            let g = groups.next().unwrap();
            owner = g.group;
            end = index + g.triangle_count;
        } else if index >= end {
            owner = 0;
        }
        let first = scene.triangles.len();
        let uv = textures.get(&t.key).copied();
        let material = materials.get(&t.key).copied();
        let slot = slots.get(&t.key).copied();
        if let Some(&profile) = assignments.get(&t.key) {
            cut_triangle(scene, t, uv.unwrap(), material, slot, profile);
        } else {
            emit(scene, t, t.vertices, uv, material, slot);
        }
        scene.close_triangle_group(owner, first);
    }
}

fn bounds(p: [DVec2; 3]) -> (DVec2, DVec2) {
    (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]))
}

fn clip(polygon: &[DVec2], distance: impl Fn(DVec2) -> f64) -> Vec<DVec2> {
    let mut out = Vec::new();
    let Some(&last) = polygon.last() else {
        return out;
    };
    let mut prev = last;
    let mut dp = distance(prev);
    for &curr in polygon {
        let dc = distance(curr);
        if (dp >= 0.) != (dc >= 0.) {
            out.push(prev.lerp(curr, dp / (dp - dc)));
        }
        if dc >= 0. {
            out.push(curr);
        }
        prev = curr;
        dp = dc;
    }
    out
}

fn rectangle(p: &[DVec2], lo: DVec2, hi: DVec2) -> Vec<DVec2> {
    let mut out = p.to_vec();
    for axis in 0..2 {
        out = clip(&out, |p| p[axis] - lo[axis]);
        out = clip(&out, |p| hi[axis] - p[axis]);
    }
    out
}

fn interpolate(t: &RasterTriangle, uv: [DVec2; 3], p: DVec2, height: f64) -> RasterVertex {
    let a = uv[1] - uv[0];
    let b = uv[2] - uv[0];
    let d = p - uv[0];
    let v = d.perp_dot(b) / a.perp_dot(b);
    let w = a.perp_dot(d) / a.perp_dot(b);
    let position = t.vertices[0].position_world_cm.as_dvec3() * (1. - v - w)
        + t.vertices[1].position_world_cm.as_dvec3() * v
        + t.vertices[2].position_world_cm.as_dvec3() * w;
    RasterVertex {
        position_world_cm: (position + glam::DVec3::Y * height).as_vec3(),
        normal_world: Vec3::Y,
    }
}

fn cut_triangle(
    scene: &mut RasterScene,
    t: &RasterTriangle,
    uv: RasterTextureBinding,
    material: Option<RasterMaterialBinding>,
    slot: Option<u64>,
    profile: Profile,
) {
    let p = uv.texture_coordinates.map(|p| p.as_dvec2() * profile.layout_uv_scale);
    let (lo, hi) = bounds(p);
    let cx = profile.cuts(0);
    let cy = profile.cuts(1);
    for y in lo.y.floor() as i32..hi.y.ceil() as i32 {
        for x in lo.x.floor() as i32..hi.x.ceil() as i32 {
            let cell = DVec2::new(f64::from(x), f64::from(y));
            for ys in cy.windows(2) {
                for xs in cx.windows(2) {
                    let polygon = rectangle(
                        &p,
                        cell + DVec2::new(xs[0], ys[0]),
                        cell + DVec2::new(xs[1], ys[1]),
                    );
                    if polygon.len() < 3 {
                        continue;
                    }
                    // Physical nearest-edge distance changes at a diagonal in
                    // each bevel corner. Split there instead of interpolating
                    // across it, retaining the exact linear bevel profile.
                    let mid = DVec2::new((xs[0] + xs[1]) * 0.5, (ys[0] + ys[1]) * 0.5);
                    let gap = f64::from(profile.joints.width_cm) * 0.5;
                    let bevel = f64::from(profile.joints.bevel_cm);
                    let distance = mid.min(DVec2::ONE - mid) * profile.size;
                    let corner =
                        distance.min_element() > gap && distance.max_element() < gap + bevel;
                    if corner {
                        let delta = |p: DVec2| {
                            let q = p - cell;
                            let du = if mid.x < 0.5 { q.x } else { 1. - q.x };
                            let dv = if mid.y < 0.5 { q.y } else { 1. - q.y };
                            du * profile.size.x - dv * profile.size.y
                        };
                        for sign in [-1., 1.] {
                            emit_polygon(
                                scene,
                                t,
                                uv,
                                material,
                                slot,
                                &clip(&polygon, |p| sign * delta(p)),
                                p,
                                profile,
                                cell,
                                None,
                            );
                        }
                    } else {
                        let flat = (bevel == 0.).then(|| {
                            if distance.min_element() < gap {
                                -f64::from(profile.joints.depth_cm)
                            } else {
                                0.
                            }
                        });
                        emit_polygon(
                            scene, t, uv, material, slot, &polygon, p, profile, cell, flat,
                        );
                    }
                }
            }
            if profile.joints.bevel_cm == 0. {
                emit_square_edges(scene, t, uv, material, slot, p, profile, cell);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_polygon(
    scene: &mut RasterScene,
    t: &RasterTriangle,
    uv: RasterTextureBinding,
    material: Option<RasterMaterialBinding>,
    slot: Option<u64>,
    polygon: &[DVec2],
    source_uv: [DVec2; 3],
    profile: Profile,
    cell: DVec2,
    flat: Option<f64>,
) {
    for j in 1..polygon.len().saturating_sub(1) {
        let coords = [polygon[0], polygon[j], polygon[j + 1]];
        if (coords[1] - coords[0])
            .perp_dot(coords[2] - coords[0])
            .abs()
            < 1e-16
        {
            continue;
        }
        let mut vertices = coords.map(|p| {
            interpolate(
                t,
                source_uv,
                p,
                flat.unwrap_or_else(|| profile.height(p, cell)),
            )
        });
        let n = (vertices[1].position_world_cm - vertices[0].position_world_cm)
            .cross(vertices[2].position_world_cm - vertices[0].position_world_cm)
            .normalize_or_zero();
        if n.length_squared() < 0.5 {
            continue;
        }
        for vertex in &mut vertices {
            vertex.normal_world = n;
        }
        let mut source = t.clone();
        let mut texture = Some(RasterTextureBinding {
            texture_coordinates: coords.map(|p| (p / profile.layout_uv_scale).as_vec2()),
            ..uv
        });
        let mut material = material;
        if let Some(grout) = profile.joints.grout
            && coords.iter().all(|p| {
                (flat.unwrap_or_else(|| profile.height(*p, cell))
                    + f64::from(profile.joints.depth_cm))
                .abs()
                    < 1e-9
            })
        {
            source.color = Vec3::from(grout.color_linear).extend(1.0);
            // A neutral map preserves the floor's exact UVs and tangent frame,
            // while the authored color replaces the stone albedo here only.
            texture.as_mut().unwrap().texture_index = profile.grout_texture_index.unwrap();
            material = Some(RasterMaterialBinding {
                base_color_encoding: Default::default(),
                optical_surface: None,
                triangle_key: t.key,
                thin_translucent: false,
                ambient_rgb: Vec3::ONE,
                specular_rgb: Vec3::splat(0.5),
                shininess: 0.0,
                roughness: grout.roughness,
                metallic: 0.0,
                normal_texture_index: None,
                roughness_texture_index: None,
                metallic_texture_index: None,
                occlusion_texture_index: None,
                emissive_texture_index: None,
                emissive_color_linear: None,
                opacity_texture_index: None,
                height_texture_index: None,
            });
        }
        emit(scene, &source, vertices, texture, material, slot);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_square_edges(
    scene: &mut RasterScene,
    t: &RasterTriangle,
    uv: RasterTextureBinding,
    material: Option<RasterMaterialBinding>,
    slot: Option<u64>,
    source: [DVec2; 3],
    profile: Profile,
    cell: DVec2,
) {
    let gap = DVec2::splat(f64::from(profile.joints.width_cm) * 0.5) / profile.size;
    let points = [
        cell + gap,
        cell + DVec2::new(1. - gap.x, gap.y),
        cell + DVec2::ONE - gap,
        cell + DVec2::new(gap.x, 1. - gap.y),
    ];
    let orientation = (source[1] - source[0])
        .perp_dot(source[2] - source[0])
        .signum();
    for edge in 0..4 {
        let a = points[edge];
        let b = points[(edge + 1) % 4];
        let mut low: f64 = 0.;
        let mut high: f64 = 1.;
        for k in 0..3 {
            let q = source[k];
            let d = source[(k + 1) % 3] - q;
            let da = orientation * d.perp_dot(a - q);
            let db = orientation * d.perp_dot(b - q);
            if da < 0. && db < 0. {
                high = -1.;
                break;
            }
            if (da >= 0.) != (db >= 0.) {
                let f = da / (da - db);
                if da < 0. {
                    low = low.max(f)
                } else {
                    high = high.min(f)
                }
            }
        }
        if high - low < 1e-10 {
            continue;
        }
        let coords = [a.lerp(b, low), a.lerp(b, high)];
        let top = coords.map(|p| interpolate(t, source, p, 0.));
        let bottom = coords.map(|p| interpolate(t, source, p, -f64::from(profile.joints.depth_cm)));
        let vertices = [top[0], top[1], bottom[1], bottom[0]];
        let middle = (a + b) * 0.5;
        let outward = interpolate(
            t,
            source,
            middle + (middle - (cell + DVec2::splat(0.5))).normalize() * 1e-4,
            0.,
        )
        .position_world_cm
            - interpolate(t, source, middle, 0.).position_world_cm;
        for mut indices in [[0, 1, 2], [0, 2, 3]] {
            let mut n = (vertices[indices[1]].position_world_cm
                - vertices[indices[0]].position_world_cm)
                .cross(
                    vertices[indices[2]].position_world_cm - vertices[indices[0]].position_world_cm,
                )
                .normalize_or_zero();
            if n.dot(outward) < 0. {
                indices.swap(1, 2);
                n = -n
            }
            if n.length_squared() < 0.5 {
                continue;
            }
            emit(
                scene,
                t,
                indices.map(|i| RasterVertex {
                    normal_world: n,
                    ..vertices[i]
                }),
                Some(RasterTextureBinding {
                    texture_coordinates: indices.map(|i| (coords[[0, 1, 1, 0][i]] / profile.layout_uv_scale).as_vec2()),
                    ..uv
                }),
                material,
                slot,
            );
        }
    }
}

fn emit(
    scene: &mut RasterScene,
    source: &RasterTriangle,
    vertices: [RasterVertex; 3],
    texture: Option<RasterTextureBinding>,
    material: Option<RasterMaterialBinding>,
    slot: Option<u64>,
) {
    let key = scene.triangles.len() as u64;
    scene.triangles.push(RasterTriangle {
        key,
        vertices,
        ..source.clone()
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
    if let Some(appearance_slot) = slot {
        scene
            .appearance_slot_bindings
            .push(RasterAppearanceSlotBinding {
                triangle_key: key,
                appearance_slot,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec4};
    use sh3d_core::finishes::Finish;
    use sh3d_scene::SceneFinishBinding;

    fn uv(point: Vec2, finish: &Finish) -> Vec2 {
        let p = point - Vec2::from(finish.offset_cm);
        let (s, c) = finish.rotation_degrees.to_radians().sin_cos();
        Vec2::new(c * p.x - s * p.y, s * p.x + c * p.y) / Vec2::from(finish.size_cm)
    }

    fn fixture(rectangles: &[[f32; 4]], finish: Finish) -> (RasterScene, SceneSurfaceTextures) {
        let mut scene = RasterScene::default();
        for &[x, z, width, depth] in rectangles {
            let points = [
                Vec2::new(x, z),
                Vec2::new(x + width, z),
                Vec2::new(x + width, z + depth),
                Vec2::new(x, z + depth),
            ];
            for corners in [[0, 2, 1], [0, 3, 2]] {
                let key = scene.triangles.len() as u64;
                scene.triangles.push(RasterTriangle {
                    key,
                    color: Vec4::ONE,
                    cull_face: RasterCullFace::Back,
                    vertices: corners.map(|i| RasterVertex {
                        position_world_cm: Vec3::new(points[i].x, 50., points[i].y),
                        normal_world: Vec3::Y,
                    }),
                });
                scene.texture_bindings.push(RasterTextureBinding {
                    triangle_key: key,
                    texture_index: 0,
                    texture_coordinates: corners.map(|i| uv(points[i], &finish)),
                });
                scene
                    .appearance_slot_bindings
                    .push(RasterAppearanceSlotBinding {
                        triangle_key: key,
                        appearance_slot: SceneMaterialSlot::RoomFloor as u64,
                    });
                scene.material_bindings.push(RasterMaterialBinding {
                    base_color_encoding: Default::default(),
                    optical_surface: None,
                    triangle_key: key,
                    thin_translucent: false,
                    ambient_rgb: Vec3::ONE,
                    specular_rgb: Vec3::ONE,
                    shininess: 64.,
                    roughness: 0.08,
                    metallic: 0.,
                    normal_texture_index: Some(1),
                    roughness_texture_index: Some(2),
                    metallic_texture_index: None,
                    occlusion_texture_index: None,
                    emissive_texture_index: None,
                    emissive_color_linear: None,
                    opacity_texture_index: None,
                    height_texture_index: None,
                });
            }
        }
        scene.close_triangle_group(raster_group_id(&"room".into()), 0);
        let surfaces = SceneSurfaceTextures {
            finishes: vec![SceneFinishBinding {
                source_id: "room".into(),
                slot: Some(SceneMaterialSlot::RoomFloor),
                finish,
                normal: Some(1),
                roughness: Some(2),
                metallic: None,
                ao: None,
                height: None,
            }],
            ..Default::default()
        };
        (scene, surfaces)
    }

    fn finish() -> Finish {
        Finish {
            size_cm: [100., 200.],
            offset_cm: [30., -70.],
            tile_joints: Some(TileJoints {
                width_cm: 0.25,
                depth_cm: 0.02,
                bevel_cm: 0.05,
                pitch_cm: None,
                grout: None,
            }),
            ..Default::default()
        }
    }

    fn sample_height(scene: &RasterScene, point: Vec2) -> f32 {
        scene
            .triangles
            .iter()
            .find_map(|t| {
                let p = t
                    .vertices
                    .map(|v| Vec2::new(v.position_world_cm.x, v.position_world_cm.z));
                let a = p[1] - p[0];
                let b = p[2] - p[0];
                let d = point - p[0];
                let det = a.perp_dot(b);
                if det.abs() < 1e-9 {
                    return None;
                }
                let v = d.perp_dot(b) / det;
                let w = a.perp_dot(d) / det;
                (v >= -1e-5 && w >= -1e-5 && v + w <= 1. + 1e-5).then(|| {
                    t.vertices[0].position_world_cm.y * (1. - v - w)
                        + t.vertices[1].position_world_cm.y * v
                        + t.vertices[2].position_world_cm.y * w
                })
            })
            .expect("sample remains on the original floor")
    }

    #[test]
    fn independent_slab_pitch_preserves_the_physical_texture_uvs() {
        let finish: Finish = serde_json::from_str(
            r#"{"size_cm":[250,250],"offset_cm":[30,-70],"tile_joints":{"width_cm":0.25,"depth_cm":0.02,"bevel_cm":0.05,"pitch_cm":[100,50]}}"#,
        )
        .unwrap();
        let (mut scene, surfaces) = fixture(&[[0., 0., 230., 450.]], finish);
        apply(&mut scene, &surfaces);
        // The photograph's rectangular slabs do not stretch a square scan.
        assert!((sample_height(&scene, Vec2::new(130., 80.)) - 49.98).abs() < 0.0001);
        assert!((sample_height(&scene, Vec2::new(130.15, 80.15)) - 49.99).abs() < 0.0001);
        assert!((sample_height(&scene, Vec2::new(150., 105.)) - 50.).abs() < 0.0001);
        for (triangle, texture) in scene.triangles.iter().zip(&scene.texture_bindings) {
            for (vertex, coordinate) in triangle.vertices.iter().zip(texture.texture_coordinates) {
                let expected = uv(
                    Vec2::new(vertex.position_world_cm.x, vertex.position_world_cm.z),
                    &surfaces.finishes[0].finish,
                );
                assert!((expected - coordinate).length() < 1e-6);
            }
        }
    }

    #[test]
    fn exact_physical_caps_bevels_and_grout_follow_texture_phase() {
        let (mut scene, surfaces) = fixture(&[[0., 0., 230., 450.]], finish());
        apply(&mut scene, &surfaces);
        assert!(scene.triangles.len() > 20 && scene.triangles.len() < 2000);
        // Offset places the vertical seam at x=130 and horizontal seam at z=130.
        for (distance, height) in [(0., 49.98), (0.124, 49.98), (0.15, 49.99), (0.18, 50.)] {
            assert!(
                (sample_height(&scene, Vec2::new(130. + distance, 170.)) - height).abs() < 0.0001
            );
            assert!(
                (sample_height(&scene, Vec2::new(70., 130. + distance)) - height).abs() < 0.0001
            );
        }
        // The corner diagonal uses physical centimetres despite 1:2 tiles.
        assert!((sample_height(&scene, Vec2::new(130.15, 130.15)) - 49.99).abs() < 0.0001);
        assert!((sample_height(&scene, Vec2::new(130.15, 130.14)) - 49.986).abs() < 0.0001);
        for (index, t) in scene.triangles.iter().enumerate() {
            assert_eq!(t.key, index as u64);
            let [a, b, c] = t.vertices.map(|v| v.position_world_cm);
            assert!((b - a).cross(c - a).dot(Vec3::Y) > 0.);
            for (v, p) in t
                .vertices
                .iter()
                .zip(scene.texture_bindings[index].texture_coordinates)
            {
                assert!(v.position_world_cm.is_finite() && v.normal_world.is_finite());
                assert!(v.normal_world.y > 0. && (v.normal_world.length() - 1.).abs() < 1e-5);
                assert!(
                    (uv(
                        Vec2::new(v.position_world_cm.x, v.position_world_cm.z),
                        &surfaces.finishes[0].finish
                    ) - p)
                        .length()
                        < 1e-5
                );
            }
            assert_eq!(scene.material_bindings[index].normal_texture_index, Some(1));
            assert_eq!(
                scene.material_bindings[index].roughness_texture_index,
                Some(2)
            );
            assert_eq!(
                scene.appearance_slot_bindings[index].appearance_slot,
                SceneMaterialSlot::RoomFloor as u64
            );
        }
        assert_eq!(scene.triangle_groups.len(), 1);
        assert_eq!(
            scene.triangle_groups[0].group,
            raster_group_id(&"room".into())
        );
        assert_eq!(
            scene.triangle_groups[0].triangle_count,
            scene.triangles.len()
        );
    }

    #[test]
    fn home_texture_resize_preserves_physical_joint_width_with_retained_metadata() {
        let (mut scene, surfaces) = fixture(&[[0., 0., 230., 450.]], finish());
        // A legacy texture dialog halves width while retaining custom Finish
        // JSON. Texture phase is still x=30; the next seam now lies at x=80.
        for binding in &mut scene.texture_bindings {
            for coordinate in &mut binding.texture_coordinates {
                coordinate.x *= 2.;
            }
        }
        apply(&mut scene, &surfaces);
        for (distance, height) in [(0., 49.98), (0.124, 49.98), (0.15, 49.99), (0.18, 50.)] {
            assert!(
                (sample_height(&scene, Vec2::new(80. + distance, 170.)) - height).abs() < 0.0001
            );
        }
    }

    #[test]
    fn rotated_concave_floor_and_hole_keep_exact_projected_coverage() {
        // Five rectangles form an L-shaped floor with a square opening.
        let rectangles = [
            [0., 0., 300., 100.],
            [0., 200., 300., 100.],
            [0., 100., 100., 100.],
            [200., 100., 100., 100.],
            [300., 0., 100., 100.],
        ];
        let mut f = finish();
        f.rotation_degrees = 37.;
        let (mut scene, surfaces) = fixture(&rectangles, f);
        let mut repeat = scene.clone();
        apply(&mut scene, &surfaces);
        apply(&mut repeat, &surfaces);
        assert_eq!(scene, repeat);
        let mut area = 0.;
        for t in &scene.triangles {
            let [a, b, c] = t.vertices.map(|v| v.position_world_cm);
            let centre = (a + b + c) / 3.;
            assert!(rectangles.iter().any(|r| centre.x >= r[0] - 0.001
                && centre.x <= r[0] + r[2] + 0.001
                && centre.z >= r[1] - 0.001
                && centre.z <= r[1] + r[3] + 0.001));
            assert!(
                !(centre.x > 100.001
                    && centre.x < 199.999
                    && centre.z > 100.001
                    && centre.z < 199.999)
            );
            area += (b - a).cross(c - a).y.abs() * 0.5;
        }
        assert!((area - 90_000.).abs() < 0.1, "area {area}");
    }

    #[test]
    fn disabled_legacy_and_unselected_surfaces_preserve_every_geometry_byte() {
        let (scene, surfaces) = fixture(&[[0., 0., 230., 450.]], finish());
        for mode in 0..5 {
            let mut output = scene.clone();
            let mut input = surfaces.clone();
            match mode {
                0 => input.finishes[0].finish.tile_joints = None,
                1 => {
                    input.finishes[0]
                        .finish
                        .tile_joints
                        .as_mut()
                        .unwrap()
                        .width_cm = 0.
                }
                2 => input.finishes[0].slot = Some(SceneMaterialSlot::RoomCeiling),
                3 => input.finishes[0].slot = None,
                _ => {
                    for t in &mut output.triangles {
                        for v in &mut t.vertices {
                            v.normal_world = Vec3::NEG_Y;
                        }
                    }
                }
            }
            let original = output.clone();
            apply(&mut output, &input);
            assert_eq!(output, original);
        }
        let mut output = scene.clone();
        let mut other = scene.triangles[0].clone();
        other.key = 100;
        for v in &mut other.vertices {
            v.position_world_cm.y = -5.;
            v.normal_world = Vec3::NEG_Y;
        }
        output.triangles.push(other.clone());
        output
            .appearance_slot_bindings
            .push(RasterAppearanceSlotBinding {
                triangle_key: 100,
                appearance_slot: SceneMaterialSlot::RoomCeiling as u64,
            });
        output.close_triangle_group(raster_group_id(&"foundation".into()), scene.triangles.len());
        apply(&mut output, &surfaces);
        assert_eq!(output.triangles.last().unwrap().vertices, other.vertices);
        assert_eq!(
            output.triangle_groups.last().unwrap().group,
            raster_group_id(&"foundation".into())
        );
    }

    #[test]
    fn square_edges_have_vertical_walls_and_zero_height_disables_all_cuts() {
        let mut f = finish();
        f.tile_joints.as_mut().unwrap().bevel_cm = 0.;
        let (mut scene, surfaces) = fixture(&[[0., 0., 230., 450.]], f);
        apply(&mut scene, &surfaces);
        assert!((sample_height(&scene, Vec2::new(130., 170.)) - 49.98).abs() < 0.0001);
        assert!((sample_height(&scene, Vec2::new(130.13, 170.)) - 50.).abs() < 0.0001);
        assert!(
            scene
                .triangles
                .iter()
                .any(|t| t.vertices[0].normal_world.y.abs() < 0.001)
        );
        for t in &scene.triangles {
            for v in t.vertices {
                assert!(v.normal_world.is_finite() && (v.normal_world.length() - 1.).abs() < 1e-5);
            }
        }
        let mut input = surfaces;
        input.finishes[0]
            .finish
            .tile_joints
            .as_mut()
            .unwrap()
            .depth_cm = 0.;
        let original = scene.clone();
        apply(&mut scene, &input);
        assert_eq!(scene, original);
    }

    #[test]
    fn extremely_dense_layout_is_bounded_without_changing_its_physical_scale() {
        let mut f = finish();
        f.size_cm = [1., 1.];
        f.tile_joints.as_mut().unwrap().width_cm = 0.1;
        let (mut scene, surfaces) = fixture(&[[0., 0., 1000., 1000.]], f);
        let original = scene.clone();
        apply(&mut scene, &surfaces);
        assert_eq!(scene, original);
    }

    #[test]
    fn grout_changes_only_recessed_bottom_material_preserving_floor_geometry_and_uvs() {
        let mut f = finish();
        f.rotation_degrees = 37.0;
        let (mut stone, surfaces) = fixture(&[[0., 0., 230., 450.]], f);
        apply(&mut stone, &surfaces);
        let mut changed = surfaces.clone();
        let grout = sh3d_core::finishes::TileJointGrout {
            color_linear: [0.25, 0.23, 0.20],
            roughness: 0.65,
        };
        changed.finishes[0]
            .finish
            .tile_joints
            .as_mut()
            .unwrap()
            .grout = Some(grout);
        let (mut actual, _) = fixture(&[[0., 0., 230., 450.]], changed.finishes[0].finish.clone());
        apply(&mut actual, &changed);
        assert_eq!(actual.triangle_groups, stone.triangle_groups);
        assert_eq!(
            actual.appearance_slot_bindings,
            stone.appearance_slot_bindings
        );
        assert_eq!(actual.triangles.len(), stone.triangles.len());
        let mut bottoms = 0;
        let mut sloped = 0;
        for (before, after) in stone.triangles.iter().zip(&actual.triangles) {
            assert_eq!(before.key, after.key);
            assert_eq!(before.vertices, after.vertices);
            assert_eq!(before.cull_face, after.cull_face);
            let old_uv = stone
                .texture_bindings
                .iter()
                .find(|b| b.triangle_key == before.key)
                .unwrap();
            let new_uv = actual
                .texture_bindings
                .iter()
                .find(|b| b.triangle_key == after.key)
                .unwrap();
            assert_eq!(old_uv.texture_coordinates, new_uv.texture_coordinates);
            let old_material = stone
                .material_bindings
                .iter()
                .find(|b| b.triangle_key == before.key)
                .unwrap();
            let new_material = actual
                .material_bindings
                .iter()
                .find(|b| b.triangle_key == after.key)
                .unwrap();
            if after
                .vertices
                .iter()
                .all(|v| (v.position_world_cm.y - 49.98).abs() < 0.00001)
            {
                bottoms += 1;
                assert_eq!(after.color, Vec3::from(grout.color_linear).extend(1.0));
                assert_eq!(new_material.roughness, 0.65);
                assert_eq!(new_material.specular_rgb, Vec3::splat(0.5));
                assert_eq!(new_material.metallic, 0.0);
                assert!(new_material.normal_texture_index.is_none());
                assert!(new_material.roughness_texture_index.is_none());
                assert_eq!(actual.textures[new_uv.texture_index].rgba, [255; 4]);
            } else {
                sloped += usize::from(after.vertices[0].normal_world.y < 0.999);
                assert_eq!(after.color, before.color);
                assert_eq!(new_material, old_material);
                assert_eq!(new_uv, old_uv);
            }
        }
        assert!(bottoms > 20 && sloped > 20);
        assert_ne!(surfaces.semantic_hash64(), changed.semantic_hash64());
        changed.finishes[0]
            .finish
            .tile_joints
            .as_mut()
            .unwrap()
            .grout
            .as_mut()
            .unwrap()
            .roughness = 0.7;
        assert_ne!(surfaces.semantic_hash64(), changed.semantic_hash64());
    }

    #[test]
    fn joint_and_layout_edits_invalidate_semantic_identity_but_disabled_joints_do_not() {
        let (_, mut surfaces) = fixture(&[[0., 0., 230., 450.]], finish());
        let active = surfaces.semantic_hash64();
        for mode in 0..5 {
            let mut changed = surfaces.clone();
            let f = &mut changed.finishes[0].finish;
            match mode {
                0 => f.tile_joints.as_mut().unwrap().width_cm = 0.3,
                1 => f.tile_joints.as_mut().unwrap().depth_cm = 0.03,
                2 => f.tile_joints.as_mut().unwrap().bevel_cm = 0.07,
                3 => f.rotation_degrees = 12.,
                _ => f.offset_cm[0] += 1.,
            }
            assert_ne!(changed.semantic_hash64(), active);
        }
        surfaces.finishes[0].finish.tile_joints = None;
        let legacy = surfaces.semantic_hash64();
        surfaces.finishes[0].finish.tile_joints = Some(TileJoints {
            pitch_cm: None,
            width_cm: 0.,
            depth_cm: 0.02,
            bevel_cm: 0.05,
            grout: None,
        });
        assert_eq!(surfaces.semantic_hash64(), legacy);
    }

    #[test]
    fn production_floor_projection_preserves_maps_owner_and_plain_paint_removes_joints() {
        use sh3d_core::finishes::{self, Surface, SurfaceTarget};
        use sh3d_scene::{SceneGraph, Sh3dArchiveModelResolver, project_surface_textures};
        let directory = tempfile::tempdir().unwrap();
        let mut maps = finishes::FinishMaps::new();
        for (name, rgba) in [
            ("base", [220, 216, 204, 255]),
            ("normal", [128, 128, 255, 255]),
            ("roughness", [128, 128, 128, 255]),
        ] {
            let path = directory.path().join(format!("{name}.png"));
            image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba))
                .save(&path)
                .unwrap();
            maps.insert(
                name.into(),
                sh3d_core::ContentProperty(path.to_string_lossy().into_owned()),
            );
        }
        let mut home=sh3d_io::read_home_xml(std::io::Cursor::new(br#"<home version='7400'><room id='room' floorVisible='true' ceilingVisible='true'><point x='0' y='0'/><point x='230' y='0'/><point x='230' y='450'/><point x='0' y='450'/></room></home>"#)).unwrap().home;
        let mut f = finish();
        f.rotation_degrees = 37.;
        finishes::apply(
            &mut home,
            &[SurfaceTarget {
                id: "room".into(),
                surface: Surface::Floor,
            }],
            &f,
            &maps,
        )
        .unwrap();
        let graph = SceneGraph::from_home(&home);
        let surfaces = project_surface_textures(
            &home,
            &graph,
            &Sh3dArchiveModelResolver::external(),
            &Default::default(),
        );
        assert!(surfaces.issues.is_empty(), "{:?}", surfaces.issues);
        let raster =
            RasterScene::from_scene_with_surface_textures(&graph, &Default::default(), &surfaces);
        assert!(raster.triangles.len() > 20);
        let owner = raster_group_id(&home.rooms[0].id);
        let mut floors = 0;
        for group in raster.triangle_groups.iter().filter(|g| g.group == owner) {
            for t in
                &raster.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
            {
                let Some(slot) = raster
                    .appearance_slot_bindings
                    .iter()
                    .find(|b| b.triangle_key == t.key)
                else {
                    continue;
                };
                if slot.appearance_slot != SceneMaterialSlot::RoomFloor as u64 {
                    continue;
                }
                let binding = raster
                    .material_bindings
                    .iter()
                    .find(|b| b.triangle_key == t.key)
                    .unwrap();
                let n = &raster.textures[binding.normal_texture_index.unwrap()];
                assert_eq!(&n.rgba[0..4], &[128, 128, 255, 255]);
                assert!(binding.roughness_texture_index.is_some());
                floors += 1;
            }
        }
        assert!(floors > 20);
        // A conventional floor paint edit clears Finish custom properties. No
        // stale joint geometry can remain after the same scene is reprojected.
        finishes::clear(&mut home.rooms[0], Surface::Floor);
        home.rooms[0].floor_texture = None;
        home.rooms[0].floor_color = Some(0xffccaa88);
        let plain_graph = SceneGraph::from_home(&home);
        let plain_surfaces = project_surface_textures(
            &home,
            &plain_graph,
            &Sh3dArchiveModelResolver::external(),
            &Default::default(),
        );
        assert!(plain_surfaces.finishes.is_empty());
        assert_eq!(
            RasterScene::from_scene_with_surface_textures(
                &plain_graph,
                &Default::default(),
                &plain_surfaces
            ),
            RasterScene::from_scene(&plain_graph, &Default::default())
        );
    }
}
