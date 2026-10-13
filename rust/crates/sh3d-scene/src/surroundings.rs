//! Blender-authored, shipped scenery. Geometry stays at its authored scale.
use crate::{SceneEnvironmentMesh, SceneEnvironmentMeshKind, SceneEnvironmentVertex, SceneGraph};
use glam::{Vec2, Vec3};
use sh3d_core::Home;
use std::io::Read;
use std::sync::{Arc, Mutex, OnceLock, Weak};

const SUBRON: &[u8] = include_bytes!("../../../assets/surroundings/subron/subron.mesh");
struct ShippedScene {
    meshes: Vec<SceneEnvironmentMesh>,
    textures: Arc<Vec<crate::SceneModelTexture>>,
}
static ASSET: OnceLock<ShippedScene> = OnceLock::new();

pub fn surroundings_textures() -> Arc<Vec<crate::SceneModelTexture>> {
    Arc::clone(&ASSET.get_or_init(decode).textures)
}
type PlacedScene = ([u32; 5], Arc<Vec<SceneEnvironmentMesh>>);
struct PlacementCache {
    recent: Vec<PlacedScene>,
    active: Vec<([u32; 5], Weak<Vec<SceneEnvironmentMesh>>)>,
}
static PLACED: Mutex<PlacementCache> = Mutex::new(PlacementCache {
    recent: Vec::new(),
    active: Vec::new(),
});

/// Proposes a reserved area around all home geometry, with a five-metre margin.
/// Placement is saved on selection; ordinary edits never move the neighborhood.
pub fn fit_surroundings_around_home(home: &Home) -> [f32; 4] {
    let graph = SceneGraph::from_home(home);
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    let mut include = |p: Vec2| {
        if p.is_finite() {
            min = min.min(p);
            max = max.max(p);
        }
    };
    for level in &graph.geometry.levels {
        for mesh in &level.meshes {
            for vertex in &mesh.vertices {
                include(Vec2::new(vertex.position_cm.x, vertex.position_cm.z));
            }
        }
    }
    fn furniture(pieces: &[sh3d_core::HomePieceOfFurniture], include: &mut impl FnMut(Vec2)) {
        for piece in pieces {
            for p in crate::mesh::furniture_plan_points(piece) {
                include(p);
            }
            furniture(&piece.children, include);
        }
    }
    furniture(&home.furniture, &mut include);
    if !min.is_finite() {
        return [0.0, 0.0, 4000.0, 4000.0];
    }
    let center = (min + max) * 0.5;
    let size = (max - min + Vec2::splat(1000.0)).max(Vec2::splat(4000.0));
    [center.x, center.y, size.x, size.y]
}

/// Retains the authored and clipped geometry across home edits and camera changes.
/// Only a different reserved area requires another placement. Keep two placements
/// so undoing a fit does not immediately rebuild the previous neighborhood.
pub fn project_surroundings(home: &Home) -> Arc<Vec<SceneEnvironmentMesh>> {
    if home.environment.surroundings_preset() != "subron" {
        return Arc::default();
    }
    let [x, y, w, d] = home.environment.surroundings_clear_area();
    let area = home
        .site
        .as_ref()
        .map(|s| [s.x, s.y, s.width, s.depth, s.angle])
        .unwrap_or([x, y, w, d, 0.0]);
    let key = area.map(f32::to_bits);
    let mut cache = PLACED.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(index) = cache.recent.iter().position(|entry| entry.0 == key) {
        let entry = cache.recent.remove(index);
        let meshes = Arc::clone(&entry.1);
        cache.recent.push(entry);
        return meshes;
    }
    // Another live view may still own an evicted placement. Reuse it without
    // making the cache keep an unbounded number of large meshes alive.
    cache.active.retain(|(_, weak)| weak.strong_count() > 0);
    if let Some(meshes) = cache
        .active
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, weak)| weak.upgrade())
    {
        if cache.recent.len() == 2 {
            cache.recent.remove(0);
        }
        cache.recent.push((key, Arc::clone(&meshes)));
        return meshes;
    }
    let meshes = Arc::new(place(area));
    if cache.recent.len() == 2 {
        cache.recent.remove(0);
    }
    cache.active.push((key, Arc::downgrade(&meshes)));
    cache.recent.push((key, Arc::clone(&meshes)));
    meshes
}

fn place([x, y, width, depth, angle]: [f32; 5]) -> Vec<SceneEnvironmentMesh> {
    let half = Vec2::new(width, depth) * 0.5;
    let offset = Vec3::new(x, 0.0, y);
    // Blender's street is centered at plan Y=-25 m. Its 1.5 m sidewalk
    // ends at -20 m. Anchor that edge to the Site's local negative-Y edge.
    // Translate and rotate the neighborhood without changing its scale.
    let street_offset = Vec3::new(0.0, 0.0, 2000.0 - half.y);
    let mut meshes: Vec<_> =
        ASSET
            .get_or_init(decode)
            .meshes
            .iter()
            .map(|source| {
                let mut mesh = SceneEnvironmentMesh {
                    key: source.key.clone(),
                    kind: source.kind,
                    vertices: Vec::with_capacity(source.vertices.len()),
                    indices: Vec::with_capacity(source.indices.len()),
                    color_rgb: source.color_rgb,
                    texture_index: source.texture_index,
                    material: source.material.clone(),
                    camera_centered: source.camera_centered,
                    lighting_enabled: source.lighting_enabled,
                };
                for source_triangle in source.vertices.chunks_exact(3) {
                    let triangle = [source_triangle[0], source_triangle[1], source_triangle[2]]
                        .map(|v| SceneEnvironmentVertex {
                            position_or_direction: v.position_or_direction + street_offset,
                            ..v
                        });
                    let triangle = triangle.as_slice();
                    // Four disjoint half-plane regions partition the outside rectangle.
                    // Clipping triangles preserves roads and ground right up to its edge.
                    let min = triangle.iter().fold(Vec2::splat(f32::INFINITY), |a, v| {
                        a.min(Vec2::new(
                            v.position_or_direction.x,
                            v.position_or_direction.z,
                        ))
                    });
                    let max = triangle
                        .iter()
                        .fold(Vec2::splat(f32::NEG_INFINITY), |a, v| {
                            a.max(Vec2::new(
                                v.position_or_direction.x,
                                v.position_or_direction.z,
                            ))
                        });
                    if max.x <= -half.x || min.x >= half.x || max.y <= -half.y || min.y >= half.y {
                        append(&mut mesh, triangle, offset);
                    } else if !(min.x >= -half.x
                        && max.x <= half.x
                        && min.y >= -half.y
                        && max.y <= half.y)
                    {
                        let left = clip(triangle, 0, -half.x, false);
                        append(&mut mesh, &left, offset);
                        let right = clip(triangle, 0, half.x, true);
                        append(&mut mesh, &right, offset);
                        let middle = clip(&clip(triangle, 0, -half.x, true), 0, half.x, false);
                        append(&mut mesh, &clip(&middle, 2, -half.y, false), offset);
                        append(&mut mesh, &clip(&middle, 2, half.y, true), offset);
                    }
                }
                mesh
            })
            .collect();
    // Rigid placement preserves every authored dimension.
    let rotation = glam::Quat::from_rotation_y(-angle);
    for mesh in &mut meshes {
        for v in &mut mesh.vertices {
            v.position_or_direction = rotation * (v.position_or_direction - offset) + offset;
            v.normal = rotation * v.normal;
        }
    }
    meshes
}

fn append(mesh: &mut SceneEnvironmentMesh, polygon: &[SceneEnvironmentVertex], offset: Vec3) {
    for i in 1..polygon.len().saturating_sub(1) {
        for mut v in [polygon[0], polygon[i], polygon[i + 1]] {
            v.position_or_direction += offset;
            mesh.indices.push(mesh.vertices.len() as u32);
            mesh.vertices.push(v);
        }
    }
}

fn clip(
    input: &[SceneEnvironmentVertex],
    axis: usize,
    bound: f32,
    greater: bool,
) -> Vec<SceneEnvironmentVertex> {
    let mut output = Vec::new();
    let Some(mut prev) = input.last().copied() else {
        return output;
    };
    let inside = |v: SceneEnvironmentVertex| {
        if greater {
            v.position_or_direction[axis] >= bound
        } else {
            v.position_or_direction[axis] <= bound
        }
    };
    for &next in input {
        if inside(prev) != inside(next) {
            let t = (bound - prev.position_or_direction[axis])
                / (next.position_or_direction[axis] - prev.position_or_direction[axis]);
            output.push(SceneEnvironmentVertex {
                position_or_direction: prev
                    .position_or_direction
                    .lerp(next.position_or_direction, t),
                normal: prev.normal.lerp(next.normal, t).normalize_or_zero(),
                texture_coordinate: prev.texture_coordinate.lerp(next.texture_coordinate, t),
                ..prev
            });
        }
        if inside(next) {
            output.push(next);
        }
        prev = next;
    }
    output
}

pub(crate) fn clip_to_site(mesh: &mut SceneEnvironmentMesh, site: &sh3d_core::Site) {
    let mut output = SceneEnvironmentMesh {
        vertices: Vec::new(),
        indices: Vec::new(),
        ..mesh.clone()
    };
    for indices in mesh.indices.chunks_exact(3) {
        let polygon: Vec<_> = indices
            .iter()
            .map(|&index| {
                let mut v = mesh.vertices[index as usize];
                let p = site.local_point(Vec2::new(
                    v.position_or_direction.x,
                    v.position_or_direction.z,
                ));
                v.position_or_direction.x = p.x;
                v.position_or_direction.z = p.y;
                v
            })
            .collect();
        let polygon = clip(
            &clip(
                &clip(
                    &clip(&polygon, 0, -site.width * 0.5, true),
                    0,
                    site.width * 0.5,
                    false,
                ),
                2,
                -site.depth * 0.5,
                true,
            ),
            2,
            site.depth * 0.5,
            false,
        );
        let polygon: Vec<_> = polygon
            .into_iter()
            .map(|mut v| {
                let p = site.world_point(Vec2::new(
                    v.position_or_direction.x,
                    v.position_or_direction.z,
                ));
                v.position_or_direction.x = p.x;
                v.position_or_direction.z = p.y;
                v
            })
            .collect();
        append(&mut output, &polygon, Vec3::ZERO);
    }
    *mesh = output;
}

fn decode() -> ShippedScene {
    assert_eq!(
        &SUBRON[..8],
        b"SH3DZ002",
        "invalid compressed Surroundings asset"
    );
    let mut subron = Vec::new();
    flate2::read::ZlibDecoder::new(&SUBRON[8..])
        .take(128 * 1024 * 1024)
        .read_to_end(&mut subron)
        .expect("invalid compressed Surroundings geometry");
    assert_eq!(
        &subron[..8],
        b"SH3DSUR2",
        "invalid shipped Surroundings asset"
    );
    let mut cursor = 8;
    let word = |cursor: &mut usize| {
        let value = u32::from_le_bytes(subron[*cursor..*cursor + 4].try_into().unwrap());
        *cursor += 4;
        value
    };
    let texture_count = word(&mut cursor);
    let mut textures = Vec::new();
    for index in 0..texture_count {
        let length = word(&mut cursor) as usize;
        let bytes = &subron[cursor..cursor + length];
        cursor += length;
        textures.push(
            crate::texture::decode_texture(
                &format!("shipped:subron:{index}"),
                bytes,
                crate::texture::content_hash64(bytes),
                &crate::TextureDecodeOptions::default(),
            )
            .expect("invalid shipped texture"),
        );
    }
    let count = word(&mut cursor);
    let mut result = Vec::new();
    for _ in 0..count {
        let name_length = word(&mut cursor) as usize;
        let name = std::str::from_utf8(&subron[cursor..cursor + name_length])
            .expect("invalid material name");
        cursor += name_length;
        let color_rgb =
            Vec3::from_array(std::array::from_fn(|_| f32::from_bits(word(&mut cursor))));
        let roughness = f32::from_bits(word(&mut cursor));
        let metallic = f32::from_bits(word(&mut cursor));
        let index = |value: u32| (value != u32::MAX).then_some(value as usize);
        let texture_index = index(word(&mut cursor));
        let normal_texture_index = index(word(&mut cursor));
        assert!(texture_index.is_none_or(|i| i < textures.len()));
        assert!(normal_texture_index.is_none_or(|i| i < textures.len()));
        let two_sided = word(&mut cursor) != 0;
        let triangles = word(&mut cursor);
        let vertices = (0..triangles * 3)
            .map(|_| SceneEnvironmentVertex {
                position_or_direction: Vec3::from_array(std::array::from_fn(|_| {
                    f32::from_bits(word(&mut cursor))
                })),
                normal: Vec3::from_array(std::array::from_fn(|_| {
                    f32::from_bits(word(&mut cursor))
                })),
                texture_coordinate: Vec2::from_array(std::array::from_fn(|_| {
                    f32::from_bits(word(&mut cursor))
                })),
                color_rgb: None,
            })
            .collect::<Vec<_>>();
        result.push(SceneEnvironmentMesh {
            key: format!("surroundings:subron:{name}"),
            kind: SceneEnvironmentMeshKind::Surroundings,
            indices: (0..vertices.len() as u32).collect(),
            vertices,
            color_rgb,
            texture_index,
            material: Some(crate::SceneEnvironmentMaterial {
                roughness,
                metallic,
                normal_texture_index,
                two_sided,
            }),
            camera_centered: false,
            lighting_enabled: true,
        });
    }
    assert_eq!(cursor, subron.len());
    ShippedScene {
        meshes: result,
        textures: Arc::new(textures),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shipped_materials_have_bounded_textures_and_masked_foliage() {
        let asset = ASSET.get_or_init(decode);
        assert!(
            SUBRON.len() < 32 * 1024 * 1024,
            "shipped asset download budget"
        );
        assert!(
            asset
                .meshes
                .iter()
                .map(|m| m.indices.len() / 3)
                .sum::<usize>()
                < 800_000
        );
        let foliage = asset
            .meshes
            .iter()
            .find(|m| m.key.ends_with("Olive foliage 0"))
            .unwrap();
        assert!(foliage.material.as_ref().unwrap().two_sided);
        let texture = &asset.textures[foliage.texture_index.unwrap()];
        assert!(texture.has_alpha);
        assert!(
            texture
                .rgba
                .chunks_exact(4)
                .all(|p| p[3] == 0 || p[3] == 255),
            "foliage must stay masked, never translucent"
        );
        for texture in asset.textures.iter() {
            assert!(texture.width <= 1024 && texture.height <= 1024);
        }
        for mesh in &asset.meshes {
            let material = mesh.material.as_ref().unwrap();
            assert!((0.0..=1.0).contains(&material.roughness));
            assert!((0.0..=1.0).contains(&material.metallic));
            assert!(
                mesh.vertices
                    .iter()
                    .all(|v| v.texture_coordinate.is_finite())
            );
            if mesh.texture_index.is_some() {
                assert!(
                    mesh.vertices
                        .iter()
                        .any(|v| v.texture_coordinate != Vec2::ZERO)
                );
            }
        }
        assert!(Arc::ptr_eq(
            &surroundings_textures(),
            &surroundings_textures()
        ));
    }
    #[test]
    fn authored_scenery_keeps_its_identity_without_loading_the_shipped_neighborhood() {
        let mut home = Home::default();
        let default_hash = SceneGraph::from_home(&home).semantic_hash64();
        home.environment.properties.insert(
            sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(), "authored".into(),
        );
        assert!(project_surroundings(&home).is_empty());
        let authored = SceneGraph::from_home(&home);
        assert_eq!(authored.environment.surroundings_preset, "authored");
        assert_ne!(authored.semantic_hash64(), default_hash);
    }

    #[test]
    fn shipped_scene_is_finite_and_leaves_the_reserved_area_clear() {
        let mut home = Home::default();
        assert!(project_surroundings(&home).is_empty());
        home.environment.properties.insert(
            sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
            "subron".into(),
        );
        home.environment.properties.insert(
            sh3d_core::SURROUNDINGS_AREA_PROPERTY.into(),
            "700,900,6500,5500".into(),
        );
        let meshes = project_surroundings(&home);
        home.modified = true;
        home.top_camera.x += 100.0;
        assert!(Arc::ptr_eq(&meshes, &project_surroundings(&home)));
        assert!(meshes.iter().map(|m| m.indices.len()).sum::<usize>() > 100_000);
        for mesh in meshes.iter() {
            for tri in mesh.vertices.chunks_exact(3) {
                let center = (tri[0].position_or_direction
                    + tri[1].position_or_direction
                    + tri[2].position_or_direction)
                    / 3.0;
                assert!((center.x - 700.0).abs() >= 3249.9 || (center.z - 900.0).abs() >= 2749.9);
                for v in tri {
                    assert!(v.position_or_direction.is_finite() && v.normal.is_finite());
                }
            }
        }
    }
}
