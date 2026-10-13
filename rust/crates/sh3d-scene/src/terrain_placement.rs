//! Clip opted-in architecture against terrain triangle prisms before draping.
//! Splitting at the actual terrain edges keeps floors on bent slopes and avoids
//! overlapping coplanar wall faces along shared triangle edges.
use glam::Vec2;
use sh3d_core::Home;
use sh3d_core::terrain::ElevatedPoint;
use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
use sh3d_terrain::Surface;

use crate::{SceneGeometry, SceneMesh, SceneMeshPart, SceneVertex};

pub(crate) fn apply(home: &Home, geometry: &mut SceneGeometry) {
    let surface = home.active_terrain().and_then(|terrain| {
        crate::terrain3d::resolve_terrain_surface(terrain)
            .selected
            .map(|choice| choice.surface)
    });
    for level in &mut geometry.levels {
        for mesh in &mut level.meshes {
            let placement_and_base =
                if let Some(wall) = home.walls.iter().find(|wall| wall.id == mesh.source_id) {
                    Some((
                        TerrainPlacement::read(&wall.properties),
                        crate::mesh::wall_elevations(home, wall).0,
                        false,
                    ))
                } else if matches!(
                    mesh.part,
                    SceneMeshPart::RoomFloor
                        | SceneMeshPart::RoomFloorBottom
                        | SceneMeshPart::RoomFloorBorder
                ) {
                    home.rooms
                        .iter()
                        .find(|room| room.id == mesh.source_id)
                        .map(|room| {
                            (
                                TerrainPlacement::read(&room.properties),
                                level.elevation_cm,
                                true,
                            )
                        })
                } else {
                    None
                };
            let Some((placement, base, floor)) = placement_and_base else {
                continue;
            };
            if placement.mode == TerrainPlacementMode::FollowTerrain {
                if let Some(surface) = &surface {
                    // Lift a ground finish by 2 mm so it cannot fight the grass.
                    drape(
                        mesh,
                        surface,
                        base,
                        placement.offset_cm + if floor { 0.2 } else { 0.0 },
                        home.site.as_ref(),
                    );
                }
            } else if placement.offset_cm != 0.0 {
                for vertex in &mut mesh.vertices {
                    vertex.position_cm.y += placement.offset_cm;
                }
            }
        }
    }
}

fn drape(
    mesh: &mut SceneMesh,
    surface: &Surface,
    base: f32,
    offset: f32,
    site: Option<&sh3d_core::Site>,
) {
    let boundary = surface.mesh().boundary_edges();
    let original = mesh.vertices.clone();
    let original_indices = std::mem::take(&mut mesh.indices);
    mesh.vertices.clear();
    for indices in original_indices.chunks_exact(3) {
        let triangle = indices
            .iter()
            .map(|&i| original[i as usize])
            .collect::<Vec<_>>();
        let lo = triangle
            .iter()
            .fold(Vec2::splat(f32::INFINITY), |p, v| p.min(plan(v)));
        let hi = triangle
            .iter()
            .fold(Vec2::splat(f32::NEG_INFINITY), |p, v| p.max(plan(v)));
        let mut candidates = surface.triangles_in(
            sh3d_core::terrain::PlanPoint::new(f64::from(lo.x), f64::from(lo.y)),
            sh3d_core::terrain::PlanPoint::new(f64::from(hi.x), f64::from(hi.y)),
        );
        candidates.sort_unstable();
        let mut remaining = vec![triangle];
        for candidate in candidates {
            let terrain = surface.mesh().triangle(candidate);
            let points = terrain.map(|p| Vec2::new(p.x as f32, p.y as f32));
            let orientation = (points[1] - points[0])
                .perp_dot(points[2] - points[0])
                .signum();
            let mut outside = Vec::new();
            for mut polygon in remaining {
                for edge in 0..3 {
                    let a = points[edge];
                    let b = points[(edge + 1) % 3];
                    let remainder = clip(&polygon, a, b, orientation, false);
                    if remainder.len() >= 3 {
                        outside.push(remainder);
                    }
                    polygon = clip(&polygon, a, b, orientation, true);
                    if polygon.len() < 3 {
                        break;
                    }
                }
                if polygon.len() >= 3 {
                    for vertex in &mut polygon {
                        vertex.position_cm.y +=
                            ground_height(terrain, plan(vertex)) - base + offset;
                    }
                    append_polygon(mesh, &polygon);
                }
            }
            remaining = outside;
            if remaining.is_empty() {
                break;
            }
        }
        // No terrain data means no invented ground elevation. Preserve the
        // uncovered part at its existing level, with the requested offset.
        for mut polygon in remaining {
            // Float mesh coordinates may leave a sub-millimetre remainder on
            // a shared terrain edge. It still belongs to the ground, rather
            // than jumping back to the building level.
            let center = polygon.iter().map(plan).sum::<Vec2>() / polygon.len() as f32;
            let terrain = surface
                .locate(sh3d_core::terrain::PlanPoint::new(
                    f64::from(center.x),
                    f64::from(center.y),
                ))
                .map(|index| surface.mesh().triangle(index));
            for vertex in &mut polygon {
                let point = plan(vertex);
                let height = surface
                    .sample(sh3d_core::terrain::PlanPoint::new(
                        f64::from(point.x),
                        f64::from(point.y),
                    ))
                    .map(|z| z as f32)
                    .or_else(|| {
                        // A wall crossing the Site Boundary is still a complete
                        // wall. Its outer face shares the boundary's height;
                        // it must not jump back up to the building level.
                        // Interior no-data holes retain their original meaning.
                        site.filter(|site| {
                            let local = site.local_point(point).abs();
                            // Site::contains deliberately accepts a small
                            // tolerance. A clipped float vertex can lie in
                            // that tolerance while outside the double TIN.
                            local.x >= site.width * 0.5 - 0.01 || local.y >= site.depth * 0.5 - 0.01
                        })
                        .and_then(|_| {
                            boundary
                                .iter()
                                .filter_map(|edge| {
                                    let [a, b] = edge.map(|i| surface.mesh().vertices[i as usize]);
                                    let start = Vec2::new(a.x as f32, a.y as f32);
                                    let run = Vec2::new((b.x - a.x) as f32, (b.y - a.y) as f32);
                                    let t = ((point - start).dot(run) / run.length_squared())
                                        .clamp(0.0, 1.0);
                                    let distance = point.distance_squared(start + run * t);
                                    distance.is_finite().then_some((
                                        distance,
                                        (a.z + (b.z - a.z) * f64::from(t)) as f32,
                                    ))
                                })
                                .min_by(|a, b| a.0.total_cmp(&b.0))
                                .map(|(_, height)| height)
                        })
                    })
                    .or_else(|| terrain.map(|triangle| ground_height(triangle, point)));
                vertex.position_cm.y += height.map_or(offset, |height| height - base + offset);
            }
            append_polygon(mesh, &polygon);
        }
    }
}

fn plan(vertex: &SceneVertex) -> Vec2 {
    Vec2::new(vertex.position_cm.x, vertex.position_cm.z)
}

fn ground_height(triangle: [ElevatedPoint; 3], point: Vec2) -> f32 {
    let [a, b, c] = triangle;
    let x = f64::from(point.x);
    let y = f64::from(point.y);
    let det = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
    let u = ((b.y - c.y) * (x - c.x) + (c.x - b.x) * (y - c.y)) / det;
    let v = ((c.y - a.y) * (x - c.x) + (a.x - c.x) * (y - c.y)) / det;
    (u * a.z + v * b.z + (1.0 - u - v) * c.z) as f32
}

fn clip(
    polygon: &[SceneVertex],
    a: Vec2,
    b: Vec2,
    orientation: f32,
    inside: bool,
) -> Vec<SceneVertex> {
    let Some(mut previous) = polygon.last().copied() else {
        return Vec::new();
    };
    let distance = |v: SceneVertex| {
        let point = plan(&v);
        ((f64::from(b.x) - f64::from(a.x)) * (f64::from(point.y) - f64::from(a.y))
            - (f64::from(b.y) - f64::from(a.y)) * (f64::from(point.x) - f64::from(a.x)))
            * f64::from(orientation)
    };
    let accepted = |d: f64| if inside { d >= -0.0001 } else { d < -0.0001 };
    let mut result = Vec::new();
    let mut previous_distance = distance(previous);
    for &current in polygon {
        let current_distance = distance(current);
        if accepted(current_distance) != accepted(previous_distance) {
            let t =
                (previous_distance / (previous_distance - current_distance)).clamp(0.0, 1.0) as f32;
            result.push(SceneVertex {
                position_cm: previous.position_cm.lerp(current.position_cm, t),
                normal: previous.normal.lerp(current.normal, t),
                texture_uv_cm: previous.texture_uv_cm.lerp(current.texture_uv_cm, t),
            });
        }
        if accepted(current_distance) {
            result.push(current);
        }
        previous = current;
        previous_distance = current_distance;
    }
    result.dedup_by(|a, b| a.position_cm.distance_squared(b.position_cm) < 1e-8);
    if result.len() > 1
        && result[0]
            .position_cm
            .distance_squared(result.last().unwrap().position_cm)
            < 1e-8
    {
        result.pop();
    }
    result
}

fn append_polygon(mesh: &mut SceneMesh, polygon: &[SceneVertex]) {
    for index in 1..polygon.len() - 1 {
        let mut vertices = [polygon[0], polygon[index], polygon[index + 1]];
        let normal = (vertices[1].position_cm - vertices[0].position_cm)
            .cross(vertices[2].position_cm - vertices[0].position_cm);
        let longest_edge = vertices[0]
            .position_cm
            .distance(vertices[1].position_cm)
            .max(vertices[1].position_cm.distance(vertices[2].position_cm))
            .max(vertices[2].position_cm.distance(vertices[0].position_cm));
        // Prism cuts can leave float-precision slivers. Reject triangles with
        // an altitude below 0.01 mm rather than drawing overlapping faces.
        if normal.length() < longest_edge * 0.001 {
            continue;
        }
        let normal = normal.normalize();
        let first = mesh.vertices.len() as u32;
        for vertex in &mut vertices {
            vertex.normal = normal;
        }
        mesh.vertices.extend(vertices);
        mesh.indices.extend([first, first + 1, first + 2]);
    }
}
