//! Blender-authored, shipped scenery. Geometry stays at its authored scale.
use crate::{SceneEnvironmentMesh, SceneEnvironmentMeshKind, SceneEnvironmentVertex, SceneGraph};
use glam::{Vec2, Vec3};
use sh3d_core::Home;
use std::sync::{Arc, Mutex, OnceLock};

const SUBRON: &[u8] = include_bytes!("../../../assets/surroundings/subron/subron.mesh");
static MESHES: OnceLock<Vec<SceneEnvironmentMesh>> = OnceLock::new();
type PlacedScene = ([u32; 5], Arc<Vec<SceneEnvironmentMesh>>);
static PLACED: Mutex<Vec<PlacedScene>> = Mutex::new(Vec::new());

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
    let [x,y,w,d] = home.environment.surroundings_clear_area();
    let area = home.site.as_ref().map(|s| [s.x,s.y,s.width,s.depth,s.angle]).unwrap_or([x,y,w,d,0.0]);
    let key = area.map(f32::to_bits);
    let mut cache = PLACED.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(index) = cache.iter().position(|entry| entry.0 == key) {
        let entry = cache.remove(index);
        let meshes = Arc::clone(&entry.1);
        cache.push(entry);
        return meshes;
    }
    let meshes = Arc::new(place(area));
    if cache.len() == 2 {
        cache.remove(0);
    }
    cache.push((key, Arc::clone(&meshes)));
    meshes
}

fn place([x, y, width, depth, angle]: [f32; 5]) -> Vec<SceneEnvironmentMesh> {
    let half = Vec2::new(width, depth) * 0.5;
    let offset = Vec3::new(x, 0.0, y);
    // Blender's street is centered at plan Y=-25 m. Its 1.5 m sidewalk
    // ends at -20 m. Anchor that edge to the Site's local negative-Y edge.
    // Translate and rotate the neighborhood without changing its scale.
    let street_offset = Vec3::new(0.0, 0.0, 2000.0 - half.y);
    let mut meshes: Vec<_> = MESHES
        .get_or_init(decode)
        .iter()
        .map(|source| {
            let mut mesh = SceneEnvironmentMesh {
                vertices: Vec::new(),
                indices: Vec::new(),
                ..source.clone()
            };
            for source_triangle in source.vertices.chunks_exact(3) {
                let triangle = source_triangle.iter().map(|v| SceneEnvironmentVertex {
                    position_or_direction: v.position_or_direction + street_offset,
                    ..*v
                }).collect::<Vec<_>>();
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
            v.position_or_direction = rotation * (v.position_or_direction-offset) + offset;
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
    let mut output = SceneEnvironmentMesh { vertices: Vec::new(), indices: Vec::new(), ..mesh.clone() };
    for indices in mesh.indices.chunks_exact(3) {
        let polygon: Vec<_> = indices.iter().map(|&index| {
            let mut v = mesh.vertices[index as usize];
            let p = site.local_point(Vec2::new(v.position_or_direction.x,v.position_or_direction.z));
            v.position_or_direction.x=p.x; v.position_or_direction.z=p.y; v
        }).collect();
        let polygon = clip(&clip(&clip(&clip(&polygon,0,-site.width*0.5,true),0,site.width*0.5,false),2,-site.depth*0.5,true),2,site.depth*0.5,false);
        let polygon: Vec<_> = polygon.into_iter().map(|mut v| {
            let p = site.world_point(Vec2::new(v.position_or_direction.x,v.position_or_direction.z));
            v.position_or_direction.x=p.x; v.position_or_direction.z=p.y; v
        }).collect();
        append(&mut output,&polygon,Vec3::ZERO);
    }
    *mesh=output;
}

fn decode() -> Vec<SceneEnvironmentMesh> {
    assert_eq!(
        &SUBRON[..8],
        b"SH3DSUR1",
        "invalid shipped Surroundings asset"
    );
    let mut cursor = 8;
    let word = |cursor: &mut usize| {
        let value = u32::from_le_bytes(SUBRON[*cursor..*cursor + 4].try_into().unwrap());
        *cursor += 4;
        value
    };
    let count = word(&mut cursor);
    let mut result = Vec::new();
    for group in 0..count {
        let color_rgb =
            Vec3::from_array(std::array::from_fn(|_| f32::from_bits(word(&mut cursor))));
        let triangles = word(&mut cursor);
        let vertices = (0..triangles * 3)
            .map(|_| SceneEnvironmentVertex {
                position_or_direction: Vec3::from_array(std::array::from_fn(|_| {
                    f32::from_bits(word(&mut cursor))
                })),
                normal: Vec3::from_array(std::array::from_fn(|_| {
                    f32::from_bits(word(&mut cursor))
                })),
                texture_coordinate: Vec2::ZERO,
                color_rgb: None,
            })
            .collect::<Vec<_>>();
        result.push(SceneEnvironmentMesh {
            key: format!("surroundings:subron:{group}"),
            kind: SceneEnvironmentMeshKind::Surroundings,
            indices: (0..vertices.len() as u32).collect(),
            vertices,
            color_rgb,
            texture_index: None,
            camera_centered: false,
            lighting_enabled: true,
        });
    }
    assert_eq!(cursor, SUBRON.len());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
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
