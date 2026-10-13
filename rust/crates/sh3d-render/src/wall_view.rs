//! Camera-only wall presentation. The Home Model and lighting geometry stay intact.
use crate::{
    RasterCullFace, RasterScene, RasterTriangle, RasterTriangleGroup, RasterVertex, raster_group_id,
};
use glam::{Vec2, Vec3, Vec4};
use sh3d_core::ObjectId;
use sh3d_scene::{SceneFurnitureClass, SceneGraph, SceneNodeKind};
use std::collections::{BTreeMap, BTreeSet};

pub const WALL_TRACE_HEIGHT_CM: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WallViewMode {
    Down,
    Cutaway,
    #[default]
    Full,
}

impl WallViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Full => Self::Down,
            Self::Down => Self::Cutaway,
            Self::Cutaway => Self::Full,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Down => "Down",
            Self::Cutaway => "Cutaway",
            Self::Full => "Full",
        }
    }
}

/// Sorted source identities, independent of renderer objects and geometry revisions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct WallViewState {
    pub cut_walls: Vec<String>,
    pub hidden_objects: Vec<String>,
}

impl WallViewState {
    pub fn hides(&self, id: &str) -> bool {
        if self.hidden_objects.iter().any(|hidden| hidden == id) {
            return true;
        }
        if let Some(source) = id.strip_prefix("architecture:wall-trace:") {
            return !self.cut_walls.iter().any(|cut| cut == source)
                || self
                    .hidden_objects
                    .iter()
                    .any(|hidden| hidden == &format!("architecture:wall:{source}"));
        }
        id.strip_prefix("architecture:wall:")
            .is_some_and(|source| self.cut_walls.iter().any(|cut| cut == source))
    }
    pub fn hash64(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, Debug)]
struct Wall {
    id: String,
    level: Option<ObjectId>,
    elevation: f32,
    points: Vec<Vec2>,
    thickness: f32,
    // Outward normals of envelope segments. Empty means an interior partition.
    outside: Vec<(Vec2, Vec2)>,
    enclosed: bool,
    low: bool,
}

#[derive(Clone, Debug)]
struct Opening {
    id: String,
    wall: usize,
    door: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WallViewTopology {
    walls: Vec<Wall>,
    openings: Vec<Opening>,
    objects: Vec<(String, f32)>,
    ceilings: Vec<(String, f32)>,
    levels: BTreeMap<Option<ObjectId>, f32>,
}

impl WallViewTopology {
    pub fn new(graph: &SceneGraph) -> Self {
        let mut result = Self::default();
        result.levels.insert(None, 0.0);
        for node in &graph.levels {
            if let SceneNodeKind::Level(level) = &node.kind {
                result
                    .levels
                    .insert(node.source_id.clone(), level.elevation_cm);
            }
        }
        for node in graph.nodes_depth_first() {
            let Some(id) = &node.source_id else {
                continue;
            };
            let (level, prefix) = match &node.kind {
                SceneNodeKind::Wall(wall) => (wall.level_id.clone(), "architecture:wall:"),
                SceneNodeKind::Room(room) => (room.level_id.clone(), "architecture:room:"),
                SceneNodeKind::Furniture(piece) => (piece.level_id.clone(), ""),
                _ => continue,
            };
            let elevation = result.levels.get(&level).copied().unwrap_or(0.0);
            result.objects.push((format!("{prefix}{id}"), elevation));
            if matches!(node.kind, SceneNodeKind::Room(_)) {
                result
                    .ceilings
                    .push((format!("architecture:ceiling:{id}"), elevation));
            }
            if let SceneNodeKind::Wall(wall) = &node.kind {
                let points = wall_centerline(wall.start_cm, wall.end_cm, wall.arc_extent_radians);
                result.walls.push(Wall {
                    id: id.as_str().into(),
                    level,
                    elevation,
                    points,
                    thickness: wall.thickness_cm,
                    outside: Vec::new(),
                    enclosed: false,
                    low: wall.height_at_start_cm.max(wall.height_at_end_cm) <= 120.0,
                });
            }
        }
        let mut floors = BTreeMap::<Option<ObjectId>, Vec<(Vec2, Vec2)>>::new();
        for wall in &result.walls {
            if !wall.low {
                floors
                    .entry(wall.level.clone())
                    .or_default()
                    .extend(wall.points.windows(2).map(|s| (s[0], s[1])));
            }
        }
        // SH3D walls may meet at their physical side instead of sharing centerline
        // endpoints. Connect only gaps closed by the two actual wall thicknesses.
        // This closes butt joints without bridging real door openings or courtyards.
        for (index, wall) in result
            .walls
            .iter()
            .enumerate()
            .filter(|(_, wall)| !wall.low)
        {
            for (point, next) in [
                (wall.points[0], wall.points[1]),
                (
                    *wall.points.last().unwrap(),
                    wall.points[wall.points.len() - 2],
                ),
            ] {
                let direction = (next - point).normalize_or_zero();
                let mut nearest: Option<(f32, Vec2)> = None;
                for (other_index, other) in result.walls.iter().enumerate() {
                    if index == other_index || other.low || wall.level != other.level {
                        continue;
                    }
                    for segment in other.points.windows(2) {
                        let delta = segment[1] - segment[0];
                        let t = ((point - segment[0]).dot(delta)
                            / delta.length_squared().max(0.001))
                        .clamp(0., 1.);
                        let target = segment[0] + delta * t;
                        let distance = point.distance(target);
                        let parallel = direction.dot(delta.normalize_or_zero()).abs() > 0.98;
                        if parallel && t > 0.001 && t < 0.999 {
                            continue;
                        }
                        if distance > 0.001
                            && distance <= (wall.thickness + other.thickness) * 0.5 + 0.5
                            && nearest.is_none_or(|(best, _)| distance < best)
                        {
                            nearest = Some((distance, target));
                        }
                    }
                }
                if let Some((_, target)) = nearest {
                    floors
                        .entry(wall.level.clone())
                        .or_default()
                        .push((point, target));
                }
            }
        }
        let faces = floors
            .into_iter()
            .map(|(level, segments)| (level, bounded_faces(&segments)))
            .collect::<BTreeMap<_, _>>();
        for wall in &mut result.walls {
            let polygons = faces
                .get(&wall.level)
                .map(Vec::as_slice)
                .unwrap_or_default();
            for segment in wall.points.windows(2) {
                let middle = (segment[0] + segment[1]) * 0.5;
                let direction = (segment[1] - segment[0]).normalize_or_zero();
                let normal = Vec2::new(-direction.y, direction.x);
                // Faces are centerline polygons, so sample just beyond numerical junction noise.
                let left = polygons.iter().any(|p| inside(middle + normal * 1.5, p));
                let right = polygons.iter().any(|p| inside(middle - normal * 1.5, p));
                wall.enclosed |= left || right;
                if left != right {
                    wall.outside
                        .push((middle, if left { -normal } else { normal }));
                }
            }
        }
        for node in graph.nodes_depth_first() {
            let SceneNodeKind::Furniture(piece) = &node.kind else {
                continue;
            };
            if piece.class != SceneFurnitureClass::DoorOrWindow {
                continue;
            }
            let Some(id) = &node.source_id else {
                continue;
            };
            let position = node.transform.translation_cm;
            let plan = Vec2::new(position.x, position.z);
            let host = result
                .walls
                .iter()
                .enumerate()
                .filter(|(_, wall)| wall.level == piece.level_id)
                .map(|(i, wall)| {
                    (
                        i,
                        wall.points
                            .windows(2)
                            .map(|s| segment_distance(plan, s[0], s[1]))
                            .fold(f32::INFINITY, f32::min),
                    )
                })
                .filter(|(i, distance)| {
                    *distance <= result.walls[*i].thickness * 0.5 + piece.size_cm.z * 0.5 + 2.0
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((wall, _)) = host {
                // Sweet Home 3D combines doors and windows in one type. A floor-level
                // opening is the architectural door criterion, independent of its name.
                let bottom = position.y - piece.size_cm.y * 0.5;
                result.openings.push(Opening {
                    id: id.as_str().into(),
                    wall,
                    door: bottom <= result.walls[wall].elevation + WALL_TRACE_HEIGHT_CM,
                });
            }
        }
        result
    }

    pub fn state(
        &self,
        mode: WallViewMode,
        level: Option<&ObjectId>,
        camera: Vec3,
        previous: &WallViewState,
    ) -> WallViewState {
        if mode == WallViewMode::Full {
            return WallViewState::default();
        }
        let current = self.levels.get(&level.cloned()).copied().unwrap_or(0.0);
        let mut result = WallViewState::default();
        result.hidden_objects.extend(
            self.objects
                .iter()
                .filter(|(_, elevation)| *elevation > current + 0.1)
                .map(|(id, _)| id.clone()),
        );
        result.hidden_objects.extend(
            self.ceilings
                .iter()
                .filter(|(_, elevation)| *elevation >= current - 0.1)
                .map(|(id, _)| id.clone()),
        );
        let camera = Vec2::new(camera.x, camera.z);
        for wall in &self.walls {
            if (wall.elevation - current).abs() > 0.1 || wall.low {
                continue;
            }
            let was_cut = previous.cut_walls.binary_search(&wall.id).is_ok();
            let cut = match mode {
                WallViewMode::Down => true,
                WallViewMode::Cutaway if wall.enclosed => {
                    wall.outside.is_empty()
                        || wall.outside.iter().any(|(point, normal)| {
                            let facing = (camera - *point).normalize_or_zero().dot(*normal);
                            // Two degrees of hysteresis prevents grazing-angle flicker.
                            facing > if was_cut { -0.035 } else { 0.035 }
                        })
                }
                _ => false,
            };
            if cut {
                result.cut_walls.push(wall.id.clone());
            }
        }
        result.cut_walls.sort();
        for opening in &self.openings {
            if result
                .cut_walls
                .binary_search(&self.walls[opening.wall].id)
                .is_ok()
                && (mode == WallViewMode::Down || !opening.door)
            {
                result.hidden_objects.push(opening.id.clone());
            }
        }
        result.hidden_objects.sort();
        result.hidden_objects.dedup();
        result
    }
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let d = b - a;
    p.distance(a + d * ((p - a).dot(d) / d.length_squared().max(0.001)).clamp(0.0, 1.0))
}

fn wall_centerline(a: Vec2, b: Vec2, arc: Option<f32>) -> Vec<Vec2> {
    let Some(arc) = arc.filter(|angle| angle.abs() > 0.001) else {
        return vec![a, b];
    };
    let chord = b - a;
    let center = (a + b) * 0.5 + Vec2::new(-chord.y, chord.x) / (2.0 * (arc * 0.5).tan());
    let initial = a - center;
    let count = (arc.abs() / 0.08).ceil().max(2.0) as usize;
    (0..=count)
        .map(|i| {
            let angle = arc * i as f32 / count as f32;
            let (s, c) = angle.sin_cos();
            center + Vec2::new(c * initial.x - s * initial.y, s * initial.x + c * initial.y)
        })
        .collect()
}

fn inside(p: Vec2, polygon: &[Vec2]) -> bool {
    let mut result = false;
    for (a, b) in polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
    {
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            result = !result;
        }
    }
    result
}

/// Walk the bounded faces of a planar wall graph, including T junctions and
/// disconnected buildings. Interior walls don't change the outside boundary.
fn bounded_faces(segments: &[(Vec2, Vec2)]) -> Vec<Vec<Vec2>> {
    let mut vertices: Vec<Vec2> = Vec::new();
    let mut edges = BTreeSet::new();
    for &(a, b) in segments {
        if a.distance_squared(b) < 0.01 {
            continue;
        }
        let d = b - a;
        let mut cuts = vec![0.0, 1.0];
        for &(c, e) in segments {
            for point in [c, e] {
                let t = (point - a).dot(d) / d.length_squared();
                if t > 0.001 && t < 0.999 && segment_distance(point, a, b) < 1.0 {
                    cuts.push(t);
                }
            }
            let v = e - c;
            let cross = d.perp_dot(v);
            if cross.abs() > 0.0001 {
                let t = (c - a).perp_dot(v) / cross;
                let u = (c - a).perp_dot(d) / cross;
                if t > 0.001 && t < 0.999 && (0.0..=1.0).contains(&u) {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 0.0001);
        let indices = cuts
            .into_iter()
            .map(|t| {
                let p = a + d * t;
                if let Some(i) = vertices.iter().position(|v| v.distance_squared(p) < 1.0) {
                    i
                } else {
                    vertices.push(p);
                    vertices.len() - 1
                }
            })
            .collect::<Vec<_>>();
        for pair in indices.windows(2) {
            if pair[0] != pair[1] {
                edges.insert((pair[0].min(pair[1]), pair[0].max(pair[1])));
            }
        }
    }
    let mut neighbors = vec![Vec::new(); vertices.len()];
    for &(a, b) in &edges {
        neighbors[a].push(b);
        neighbors[b].push(a);
    }
    for (i, adjacent) in neighbors.iter_mut().enumerate() {
        adjacent.sort_by(|a, b| {
            let a = vertices[*a] - vertices[i];
            let b = vertices[*b] - vertices[i];
            a.y.atan2(a.x).total_cmp(&b.y.atan2(b.x))
        });
    }
    let mut visited = BTreeSet::new();
    let mut faces = Vec::new();
    for (a, b) in edges.iter().flat_map(|&(a, b)| [(a, b), (b, a)]) {
        if visited.contains(&(a, b)) {
            continue;
        }
        let mut edge = (a, b);
        let mut polygon = Vec::new();
        for _ in 0..edges.len() * 2 + 1 {
            if !visited.insert(edge) {
                break;
            }
            polygon.push(vertices[edge.0]);
            let adjacent = &neighbors[edge.1];
            let reverse = adjacent.iter().position(|i| *i == edge.0).unwrap();
            edge = (
                edge.1,
                adjacent[(reverse + adjacent.len() - 1) % adjacent.len()],
            );
            if edge == (a, b) {
                break;
            }
        }
        let area = polygon
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .take(polygon.len())
            .map(|(a, b)| a.perp_dot(*b))
            .sum::<f32>();
        if area > 1.0 {
            faces.push(polygon);
        }
    }
    faces
}

/// Build closed, solid low wall traces once per geometry publication. Intersect
/// actual wall meshes, so curved walls, joined ends and doorway gaps survive.
pub fn wall_trace_scene(graph: &SceneGraph, scene: &RasterScene) -> RasterScene {
    let mut output = RasterScene::default();
    for node in graph.nodes_depth_first() {
        let SceneNodeKind::Wall(wall) = &node.kind else {
            continue;
        };
        let Some(id) = &node.source_id else {
            continue;
        };
        let elevation = graph
            .levels
            .iter()
            .find(|level| level.source_id == wall.level_id)
            .map_or(0.0, |level| level.transform.translation_cm.y);
        let height = elevation + WALL_TRACE_HEIGHT_CM;
        let bottoms = graph
            .geometry
            .meshes()
            .filter(|mesh| {
                mesh.source_id == *id && mesh.part == sh3d_scene::SceneMeshPart::WallBottom
            })
            .collect::<Vec<_>>();
        let follows_base = bottoms
            .iter()
            .flat_map(|mesh| &mesh.vertices)
            .any(|v| (v.position_cm.y - node.transform.translation_cm.y).abs() > 0.001);
        let base_offset = |point: Vec2| -> f32 {
            if !follows_base {
                return 0.0;
            }
            for mesh in &bottoms {
                for indices in mesh.indices.chunks_exact(3) {
                    let [a, b, c] = [indices[0], indices[1], indices[2]]
                        .map(|i| mesh.vertices[i as usize].position_cm);
                    let pa = Vec2::new(a.x, a.z);
                    let pb = Vec2::new(b.x, b.z);
                    let pc = Vec2::new(c.x, c.z);
                    let det = (pb - pa).perp_dot(pc - pa);
                    if det.abs() < 1e-7 {
                        continue;
                    }
                    let u = (point - pa).perp_dot(pc - pa) / det;
                    let v = (pb - pa).perp_dot(point - pa) / det;
                    if u >= -1e-4 && v >= -1e-4 && u + v <= 1.0001 {
                        return a.y * (1.0 - u - v) + b.y * u + c.y * v
                            - node.transform.translation_cm.y;
                    }
                }
            }
            bottoms
                .iter()
                .flat_map(|mesh| &mesh.vertices)
                .min_by(|a, b| {
                    Vec2::new(a.position_cm.x, a.position_cm.z)
                        .distance_squared(point)
                        .total_cmp(
                            &Vec2::new(b.position_cm.x, b.position_cm.z).distance_squared(point),
                        )
                })
                .map_or(0.0, |v| v.position_cm.y - node.transform.translation_cm.y)
        };
        let first_triangle = output.triangles.len();
        let mut intersections = Vec::new();
        for group in scene
            .triangle_groups
            .iter()
            .filter(|group| group.group == raster_group_id(id))
        {
            for triangle in
                &scene.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
            {
                let mut polygon = Vec::new();
                let mut cut = Vec::new();
                for i in 0..3 {
                    let mut a = triangle.vertices[i];
                    let mut b = triangle.vertices[(i + 1) % 3];
                    // Cut in height above this wall's base, then restore its
                    // slope. A horizontal plane at building zero leaves a
                    // floating ribbon when the wall follows negative terrain.
                    a.position_world_cm.y -=
                        base_offset(Vec2::new(a.position_world_cm.x, a.position_world_cm.z));
                    b.position_world_cm.y -=
                        base_offset(Vec2::new(b.position_world_cm.x, b.position_world_cm.z));
                    let below_a = a.position_world_cm.y <= height;
                    let below_b = b.position_world_cm.y <= height;
                    if below_a {
                        polygon.push(a);
                    }
                    if below_a != below_b {
                        let t = (height - a.position_world_cm.y)
                            / (b.position_world_cm.y - a.position_world_cm.y);
                        let p = a.position_world_cm.lerp(b.position_world_cm, t);
                        polygon.push(RasterVertex {
                            position_world_cm: p,
                            normal_world: a
                                .normal_world
                                .lerp(b.normal_world, t)
                                .normalize_or_zero(),
                        });
                        cut.push(Vec2::new(p.x, p.z));
                    }
                }
                if cut.len() == 2 && cut[0].distance_squared(cut[1]) > 0.000001 {
                    intersections.push((cut[0], cut[1]));
                }
                for i in 1..polygon.len().saturating_sub(1) {
                    let mut vertices = [polygon[0], polygon[i], polygon[i + 1]];
                    for vertex in &mut vertices {
                        vertex.position_world_cm.y += base_offset(Vec2::new(
                            vertex.position_world_cm.x,
                            vertex.position_world_cm.z,
                        ));
                    }
                    push_trace(&mut output, vertices);
                }
            }
        }
        // At this height the section consists of filled wall-footprint polygons,
        // split at floor-level openings. Triangulating faces also closes cut ends.
        for polygon in bounded_faces(&intersections) {
            let coordinates = polygon
                .iter()
                .flat_map(|p| [f64::from(p.x), f64::from(p.y)])
                .collect::<Vec<_>>();
            if let Ok(indices) = earcutr::earcut(&coordinates, &[], 2) {
                for face in indices.chunks_exact(3) {
                    let vertices = [face[0], face[2], face[1]].map(|i| RasterVertex {
                        position_world_cm: Vec3::new(
                            polygon[i].x,
                            height + base_offset(polygon[i]),
                            polygon[i].y,
                        ),
                        normal_world: Vec3::Y,
                    });
                    push_trace(&mut output, vertices);
                }
            }
        }
        let triangle_count = output.triangles.len() - first_triangle;
        if triangle_count > 0 {
            output.triangle_groups.push(RasterTriangleGroup {
                group: raster_group_id(&wall_trace_id(id)),
                first_triangle,
                triangle_count,
            });
        }
    }
    output
}

pub fn wall_trace_id(id: &ObjectId) -> ObjectId {
    ObjectId::from(format!("wall-trace:{id}"))
}

/// CPU display projection and diagnostic rendering. Keep `source` separately as
/// the occluder scene; view cuts must never open a path for shadow rays.
pub fn wall_view_scene(
    graph: &SceneGraph,
    source: &RasterScene,
    state: &WallViewState,
) -> RasterScene {
    let mut owners = BTreeMap::new();
    for node in graph.nodes_depth_first() {
        let Some(id) = &node.source_id else {
            continue;
        };
        let (name, ceiling) = match &node.kind {
            SceneNodeKind::Wall(_) => (format!("architecture:wall:{id}"), None),
            SceneNodeKind::Room(room) => (
                format!("architecture:room:{id}"),
                Some((
                    format!("architecture:ceiling:{id}"),
                    node.transform.translation_cm.y + room.ceiling_height_cm * 0.5,
                )),
            ),
            SceneNodeKind::Furniture(_) => (id.as_str().into(), None),
            _ => continue,
        };
        owners.insert(raster_group_id(id), (name, ceiling));
    }
    let mut output = RasterScene {
        triangles: Vec::new(),
        triangle_groups: Vec::new(),
        line_segments: source.line_segments.clone(),
        background_triangles: source.background_triangles.clone(),
        clear_color_override: source.clear_color_override,
        omitted_line_parts: source.omitted_line_parts,
        textures: source.textures.clone(),
        texture_bindings: source.texture_bindings.clone(),
        material_bindings: source.material_bindings.clone(),
        appearance_slot_bindings: source.appearance_slot_bindings.clone(),
        surroundings_groups: source.surroundings_groups.clone(),
    };
    let mut groups = source.triangle_groups.clone();
    groups.sort_by_key(|group| group.first_triangle);
    let mut cursor = 0;
    for group in groups {
        if group.first_triangle > cursor {
            output
                .triangles
                .extend_from_slice(&source.triangles[cursor..group.first_triangle]);
        }
        let first_triangle = output.triangles.len();
        let owner = owners.get(&group.group);
        for triangle in
            &source.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
        {
            let hidden = owner.is_some_and(|(id, ceiling)| {
                state.hides(id)
                    || ceiling.as_ref().is_some_and(|(id, height)| {
                        state.hides(id)
                            && triangle
                                .vertices
                                .iter()
                                .all(|vertex| vertex.position_world_cm.y > *height)
                    })
            });
            if !hidden {
                output.triangles.push(triangle.clone());
            }
        }
        if output.triangles.len() > first_triangle {
            output.triangle_groups.push(RasterTriangleGroup {
                first_triangle,
                triangle_count: output.triangles.len() - first_triangle,
                ..group
            });
        }
        cursor = group.first_triangle + group.triangle_count;
    }
    output
        .triangles
        .extend_from_slice(&source.triangles[cursor..]);
    let traces = wall_trace_scene(graph, source);
    let mut next_key = source
        .triangles
        .iter()
        .map(|triangle| triangle.key)
        .chain(source.line_segments.iter().map(|line| line.key))
        .chain(
            source
                .background_triangles
                .iter()
                .map(|triangle| triangle.key),
        )
        .max()
        .unwrap_or(0)
        + 1;
    for node in graph.nodes_depth_first() {
        if !matches!(node.kind, SceneNodeKind::Wall(_)) {
            continue;
        }
        let Some(id) = &node.source_id else {
            continue;
        };
        if state.hides(&format!("architecture:wall-trace:{id}")) {
            continue;
        }
        let group_id = raster_group_id(&wall_trace_id(id));
        for group in traces
            .triangle_groups
            .iter()
            .filter(|group| group.group == group_id)
        {
            let first_triangle = output.triangles.len();
            for triangle in
                &traces.triangles[group.first_triangle..group.first_triangle + group.triangle_count]
            {
                let mut triangle = triangle.clone();
                triangle.key = next_key;
                next_key += 1;
                output.triangles.push(triangle);
            }
            output.triangle_groups.push(RasterTriangleGroup {
                first_triangle,
                ..*group
            });
        }
    }
    let keys = output
        .triangles
        .iter()
        .map(|triangle| triangle.key)
        .collect::<BTreeSet<_>>();
    output
        .texture_bindings
        .retain(|binding| keys.contains(&binding.triangle_key));
    output
        .material_bindings
        .retain(|binding| keys.contains(&binding.triangle_key));
    output
        .appearance_slot_bindings
        .retain(|binding| keys.contains(&binding.triangle_key));
    output
}

fn push_trace(output: &mut RasterScene, vertices: [RasterVertex; 3]) {
    output.triangles.push(RasterTriangle {
        key: output.triangles.len() as u64,
        vertices,
        color: Vec4::new(0.48, 0.48, 0.46, 1.0),
        cull_face: RasterCullFace::None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn home() -> sh3d_core::Home {
        sh3d_io::read_home_xml(
            &br#"<home wallHeight='260'>
          <wall id='front' xStart='0' yStart='0' xEnd='400' yEnd='0' thickness='20'/>
          <wall id='right' xStart='400' yStart='0' xEnd='400' yEnd='300' thickness='20'/>
          <wall id='back' xStart='400' yStart='300' xEnd='0' yEnd='300' thickness='20'/>
          <wall id='left' xStart='0' yStart='300' xEnd='0' yEnd='0' thickness='20'/>
          <wall id='partition' xStart='200' yStart='0' xEnd='200' yEnd='300' thickness='10'/>
        </home>"#[..],
        )
        .unwrap()
        .home
    }
    #[test]
    fn cutaway_lowers_partitions_and_camera_side_envelope_then_reverses() {
        let graph = SceneGraph::from_home(&home());
        let topology = WallViewTopology::new(&graph);
        let first = topology.state(
            WallViewMode::Cutaway,
            None,
            Vec3::new(-300., 500., -300.),
            &WallViewState::default(),
        );
        assert_eq!(first.cut_walls, ["front", "left", "partition"]);
        let reverse = topology.state(
            WallViewMode::Cutaway,
            None,
            Vec3::new(700., 500., 600.),
            &first,
        );
        assert_eq!(reverse.cut_walls, ["back", "partition", "right"]);
        assert_eq!(
            topology.state(WallViewMode::Full, None, Vec3::ZERO, &reverse),
            WallViewState::default()
        );
        assert_eq!(
            topology
                .state(WallViewMode::Down, None, Vec3::ZERO, &reverse)
                .cut_walls
                .len(),
            5
        );
    }
    #[test]
    fn doors_remain_in_cutaway_but_windows_follow_the_host_wall() {
        use sh3d_core::{DoorOrWindowData, FurnitureKind, HomePieceOfFurniture};
        let mut home = home();
        let mut door = HomePieceOfFurniture::new("door", "Door", 80., 30., 210.);
        door.x = 100.;
        door.y = 0.;
        door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData::default());
        let mut window = door.clone();
        window.id = "window".into();
        window.x = 300.;
        window.elevation = 90.;
        window.height = 110.;
        home.furniture.extend([door, window]);
        let graph = SceneGraph::from_home(&home);
        let topology = WallViewTopology::new(&graph);
        let cut = topology.state(
            WallViewMode::Cutaway,
            None,
            Vec3::new(200., 500., -300.),
            &WallViewState::default(),
        );
        assert_eq!(cut.hidden_objects, ["window"]);
        let down = topology.state(WallViewMode::Down, None, Vec3::ZERO, &cut);
        assert_eq!(down.hidden_objects, ["door", "window"]);
        let raster = RasterScene::from_scene(&graph, &Default::default());
        let traces = wall_trace_scene(&graph, &raster);
        assert!(traces.triangles.iter().all(|triangle| {
            triangle
                .vertices
                .iter()
                .all(|v| v.position_world_cm.y <= WALL_TRACE_HEIGHT_CM + 0.001)
        }));
        let group = traces
            .triangle_groups
            .iter()
            .find(|group| group.group == raster_group_id(&wall_trace_id(&"front".into())))
            .unwrap();
        let top = traces.triangles
            [group.first_triangle..group.first_triangle + group.triangle_count]
            .iter()
            .filter(|triangle| {
                triangle
                    .vertices
                    .iter()
                    .all(|v| (v.position_world_cm.y - WALL_TRACE_HEIGHT_CM).abs() < 0.001)
            });
        let mut area = 0.;
        for triangle in top {
            let p = triangle.vertices.map(|v| v.position_world_cm);
            area += (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            let centroid = (p[0] + p[1] + p[2]) / 3.;
            assert!(
                centroid.x <= 60.001 || centroid.x >= 139.999,
                "trace cap must not bridge doorway"
            );
        }
        assert!(
            (area - 320. * 20.).abs() < 0.1,
            "closed cap covers wall footprint minus door, got {area}"
        );
        let display = wall_view_scene(&graph, &raster, &down);
        crate::rasterize_with_shadow_scene(
            &display,
            &raster,
            &crate::RasterCamera::new(glam::Mat4::IDENTITY, 1.),
            &crate::RasterOptions {
                width: 16,
                height: 16,
                ..Default::default()
            },
        )
        .unwrap();
    }
    #[test]
    fn physical_butt_joints_close_the_enclosure_without_shared_centerline_endpoints() {
        let mut home = home();
        home.walls[0].x_start = 20.;
        home.walls[0].x_end = 380.;
        home.walls[2].x_start = 380.;
        home.walls[2].x_end = 20.;
        let topology = WallViewTopology::new(&SceneGraph::from_home(&home));
        let state = topology.state(
            WallViewMode::Cutaway,
            None,
            Vec3::new(-300., 500., -300.),
            &Default::default(),
        );
        assert_eq!(state.cut_walls, ["front", "left", "partition"]);
    }

    #[test]
    fn terrain_wall_traces_follow_the_wall_base_instead_of_floating_at_zero() {
        use sh3d_core::terrain::{PlanPoint, Terrain};
        use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
        let mut home = home();
        home.walls.truncate(1);
        home.furniture.clear();
        home.site = Some(sh3d_core::Site::default());
        let mut terrain = Terrain::default();
        terrain.existing.extent = Some(vec![
            PlanPoint::new(-100., -100.),
            PlanPoint::new(500., -100.),
            PlanPoint::new(500., 100.),
            PlanPoint::new(-100., 100.),
        ]);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(0., 0.), 0.);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(400., 0.), -100.);
        home.terrain = Some(terrain);
        TerrainPlacement {
            mode: TerrainPlacementMode::FollowTerrain,
            offset_cm: 0.,
        }
        .write(&mut home.walls[0].properties);
        let graph = SceneGraph::from_home(&home);
        let scene = RasterScene::from_scene(&graph, &Default::default());
        let trace = wall_trace_scene(&graph, &scene);
        assert!(!trace.triangles.is_empty());
        for vertex in trace.triangles.iter().flat_map(|t| t.vertices) {
            let ground = -vertex.position_world_cm.x.clamp(0., 400.) / 4.;
            assert!(
                vertex.position_world_cm.y >= ground - 0.01
                    && vertex.position_world_cm.y <= ground + WALL_TRACE_HEIGHT_CM + 0.01,
                "floating trace above terrain: {:?}, ground={ground}",
                vertex.position_world_cm
            );
        }
    }

    #[test]
    fn wall_trace_caps_follow_bent_terrain_between_their_corners() {
        use sh3d_core::terrain::{PlanPoint, SketchBend, Terrain};
        use sh3d_core::terrain_placement::{TerrainPlacement, TerrainPlacementMode};
        let mut home = home();
        home.walls.truncate(1);
        home.furniture.clear();
        home.site = Some(sh3d_core::Site::default());
        let mut terrain = Terrain::default();
        terrain.existing.extent = Some(vec![
            PlanPoint::new(-100., -100.),
            PlanPoint::new(500., -100.),
            PlanPoint::new(500., 100.),
            PlanPoint::new(-100., 100.),
        ]);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(0., 0.), 0.);
        terrain
            .existing
            .sketch
            .add_point(PlanPoint::new(400., 0.), -100.);
        terrain.existing.sketch.links[0].bend = Some(SketchBend {
            station: 0.5,
            elevation: -90.,
        });
        home.terrain = Some(terrain);
        TerrainPlacement {
            mode: TerrainPlacementMode::FollowTerrain,
            offset_cm: 0.,
        }
        .write(&mut home.walls[0].properties);
        let graph = SceneGraph::from_home(&home);
        let trace = wall_trace_scene(
            &graph,
            &RasterScene::from_scene(&graph, &Default::default()),
        );
        let evaluation = sh3d_terrain::evaluate_cached(home.terrain.as_ref().unwrap());
        let surface = evaluation.existing.as_ref().unwrap();
        for triangle in &trace.triangles {
            let center = triangle
                .vertices
                .iter()
                .map(|v| v.position_world_cm)
                .sum::<Vec3>()
                / 3.;
            let ground = surface
                .sample(PlanPoint::new(center.x as f64, center.z as f64))
                .unwrap() as f32;
            assert!(
                center.y >= ground - 0.02 && center.y <= ground + WALL_TRACE_HEIGHT_CM + 0.02,
                "trace bridges bent terrain: {center:?}, ground={ground}"
            );
        }
    }

    #[test]
    fn traces_follow_curved_footprints_instead_of_flattening_their_vertices() {
        let mut home = home();
        home.walls.truncate(1);
        home.walls[0].arc_extent = Some(std::f32::consts::FRAC_PI_2);
        let graph = SceneGraph::from_home(&home);
        let scene = RasterScene::from_scene(&graph, &Default::default());
        let trace = wall_trace_scene(&graph, &scene);
        let cap_area = trace
            .triangles
            .iter()
            .filter(|triangle| {
                triangle
                    .vertices
                    .iter()
                    .all(|vertex| (vertex.position_world_cm.y - WALL_TRACE_HEIGHT_CM).abs() < 0.001)
            })
            .map(|triangle| {
                let p = triangle.vertices.map(|v| v.position_world_cm);
                (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5
            })
            .sum::<f32>();
        let expected = 400. / 2_f32.sqrt() * std::f32::consts::FRAC_PI_2 * 20.;
        assert!(
            (cap_area - expected).abs() / expected < 0.01,
            "curved trace cap area {cap_area} vs {expected}"
        );
        assert!(
            trace
                .triangles
                .iter()
                .flat_map(|t| t.vertices)
                .any(|v| v.position_world_cm.z < -50.)
        );
    }

    #[test]
    fn grazing_camera_does_not_toggle_the_wall_repeatedly() {
        let topology = WallViewTopology::new(&SceneGraph::from_home(&home()));
        let start = topology.state(
            WallViewMode::Cutaway,
            None,
            Vec3::new(200., 500., -400.),
            &WallViewState::default(),
        );
        let mut state = start;
        for z in [-0.1, 0.1, -0.1, 0.1] {
            state = topology.state(
                WallViewMode::Cutaway,
                None,
                Vec3::new(1000., 500., z),
                &state,
            );
            assert!(state.cut_walls.iter().any(|id| id == "front"));
        }
    }
    #[test]
    fn planar_faces_handle_partition_t_junctions_and_detached_buildings() {
        let segments = [
            (0., 0., 400., 0.),
            (400., 0., 400., 300.),
            (400., 300., 0., 300.),
            (0., 300., 0., 0.),
            (200., 0., 200., 300.),
            (700., 0., 800., 0.),
            (800., 0., 800., 100.),
            (800., 100., 700., 100.),
            (700., 100., 700., 0.),
        ]
        .map(|(a, b, c, d)| (Vec2::new(a, b), Vec2::new(c, d)));
        let faces = bounded_faces(&segments);
        assert_eq!(faces.len(), 3);
        assert!(faces.iter().any(|p| inside(Vec2::new(100., 100.), p)));
        assert!(faces.iter().any(|p| inside(Vec2::new(300., 100.), p)));
        assert!(!faces.iter().any(|p| inside(Vec2::new(550., 50.), p)));
    }
}
