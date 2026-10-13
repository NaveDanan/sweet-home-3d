//! Deterministic Java-coordinate meshes derived from `Room3D` and `Wall3D`.
//!
//! The mesh projection deliberately retains raw centimetre texture coordinates.
//! Image dimensions and `HomeTexture` transforms belong to a later material
//! stage.  Positions are in home coordinates (`x`, elevation, plan `y`).
//!
//! Supported here: singular room polygons, upper-floor undersides and borders,
//! flat and nearest-wall/flat-policy ceilings, joined walls, symmetric legacy
//! arc sampling, trapezoidal tops, and SVG/model-front door/window openings.
//! Room overlap subtraction, flattened SVG staircase holes, wall openings, and
//! joined baseboard solids use deterministic polygon booleans.

use std::cmp::Ordering;

use geo::{BooleanOps, BoundingRect, Contains, Coord, LineString, MultiPolygon, Point, Polygon};
use glam::{Vec2, Vec3};
use sh3d_core::{
    Baseboard, FurnitureKind, Home, HomePieceOfFurniture, Level, ObjectId, Room, Wall,
};
use svgtypes::{PathParser, PathSegment};

use crate::furniture_model::{
    ModelPrimitive, SceneFurnitureModelInstance, SceneFurnitureModels, SceneModelAsset,
};

const GEOMETRY_EPSILON: f32 = 1.0e-5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneMeshPart {
    RoomFloor,
    RoomFloorBottom,
    RoomFloorBorder,
    RoomCeiling,
    WallLeftSide,
    WallRightSide,
    WallStartCap,
    WallEndCap,
    WallTop,
    WallBottom,
    WallOpeningReveal,
    WallLeftBaseboard,
    WallRightBaseboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SceneMaterialSlot {
    RoomFloor,
    RoomCeiling,
    WallLeft,
    WallRight,
    WallTop,
    WallBottom,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneMaterial {
    pub slot: SceneMaterialSlot,
    pub color: Option<u32>,
    pub texture_locator: Option<String>,
    pub shininess: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneVertex {
    pub position_cm: Vec3,
    pub normal: Vec3,
    /// Unscaled Java texture coordinates, in centimetres.
    pub texture_uv_cm: Vec2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneMesh {
    pub key: String,
    pub source_id: ObjectId,
    pub level_id: Option<ObjectId>,
    pub part: SceneMeshPart,
    pub material: SceneMaterial,
    pub vertices: Vec<SceneVertex>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneWallOpening {
    pub key: String,
    pub wall_id: ObjectId,
    pub furniture_id: ObjectId,
    pub level_id: Option<ObjectId>,
    /// Distance along the straight wall centre line.  Arc openings retain a
    /// chord projection and set `cut_applied_to_mesh` to false.
    pub start_distance_cm: f32,
    pub end_distance_cm: f32,
    pub bottom_elevation_cm: f32,
    pub top_elevation_cm: f32,
    pub wall_cut_out_on_both_sides: bool,
    pub wall_thickness_ratio: f32,
    pub wall_distance_ratio: f32,
    pub wall_width_ratio: f32,
    pub wall_left_ratio: f32,
    pub wall_height_ratio: f32,
    pub wall_top_ratio: f32,
    pub cut_out_shape: Option<String>,
    /// Rotated plan footprint retained for a later exact boolean/reveal pass.
    pub footprint_cm: Vec<Vec2>,
    pub piece_center_cm: Vec2,
    pub piece_width_cm: f32,
    pub piece_bottom_elevation_cm: f32,
    pub piece_height_cm: f32,
    pub piece_angle_radians: f32,
    pub piece_mirrored: bool,
    pub left_side_path_cm: Vec<Vec2>,
    pub right_side_path_cm: Vec<Vec2>,
    pub center_path_cm: Vec<Vec2>,
    pub left_material: SceneMaterial,
    pub right_material: SceneMaterial,
    pub cut_applied_to_mesh: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneLevelGeometry {
    pub level_id: Option<ObjectId>,
    pub elevation_cm: f32,
    pub meshes: Vec<SceneMesh>,
    pub wall_openings: Vec<SceneWallOpening>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneGeometry {
    pub levels: Vec<SceneLevelGeometry>,
}

impl SceneGeometry {
    pub fn from_home(home: &Home) -> Self {
        let off_site = home.off_site_ids();
        let mut levels = home
            .levels
            .iter()
            .map(|level| SceneLevelGeometry {
                level_id: Some(level.id.clone()),
                elevation_cm: level.elevation,
                meshes: Vec::new(),
                wall_openings: Vec::new(),
            })
            .collect::<Vec<_>>();

        for (index, room) in home
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| !off_site.contains(&room.id))
        {
            let target = level_geometry(home, &mut levels, room.level_id.as_ref());
            target.meshes.extend(room_meshes(home, index, room));
        }
        for wall in home
            .walls
            .iter()
            .filter(|wall| !off_site.contains(&wall.id))
        {
            let (meshes, openings) = wall_meshes(home, wall);
            let target = level_geometry(home, &mut levels, wall.level_id.as_ref());
            target.meshes.extend(meshes);
            target.wall_openings.extend(openings);
        }

        let mut geometry = Self { levels };
        crate::terrain_placement::apply(home, &mut geometry);
        geometry
    }

    pub fn meshes(&self) -> impl Iterator<Item = &SceneMesh> {
        self.levels.iter().flat_map(|level| level.meshes.iter())
    }

    pub fn wall_openings(&self) -> impl Iterator<Item = &SceneWallOpening> {
        self.levels
            .iter()
            .flat_map(|level| level.wall_openings.iter())
    }
}

#[must_use]
pub fn project_model_opening_meshes(
    graph: &crate::SceneGraph,
    furniture: &SceneFurnitureModels,
) -> Vec<SceneMesh> {
    let projected_openings = graph
        .geometry
        .wall_openings()
        .filter(|opening| opening.cut_applied_to_mesh && opening.cut_out_shape.is_none())
        .filter_map(|opening| {
            let instance = furniture
                .instances
                .iter()
                .find(|instance| instance.source_id == opening.furniture_id)?;
            let asset = furniture.assets.get(instance.asset_index)?;
            let projected = project_model_front(instance, asset);
            (!projected.0.is_empty()).then_some((opening, projected))
        })
        .collect::<Vec<_>>();
    let mut meshes = Vec::new();
    for (opening, projected) in &projected_openings {
        let full_face = MultiPolygon(vec![rectangle_polygon_2d(
            Vec2::splat(-0.5),
            Vec2::splat(0.5),
        )]);
        for left in [true, false] {
            let mut all_fronts = projected.clone();
            for other in graph.geometry.wall_openings() {
                if other.furniture_id == opening.furniture_id
                    || other.wall_id != opening.wall_id
                    || other.level_id != opening.level_id
                {
                    continue;
                }
                let other_front = other.cut_out_shape.as_deref().map_or_else(
                    || {
                        projected_openings
                            .iter()
                            .find(|(candidate, _)| {
                                candidate.furniture_id == other.furniture_id
                                    && candidate.wall_id == other.wall_id
                            })
                            .map_or_else(|| full_face.clone(), |(_, front)| front.clone())
                    },
                    explicit_opening_front,
                );
                all_fronts = all_fronts.union(&map_model_front(&other_front, other, opening, left));
            }
            let surrounding = full_face.difference(&all_fronts);
            if let Some(mesh) = model_opening_side_mesh(opening, projected, &surrounding, left) {
                meshes.push(mesh);
            }
        }
    }
    meshes
}

fn project_model_front(
    instance: &SceneFurnitureModelInstance,
    asset: &SceneModelAsset,
) -> MultiPolygon<f64> {
    let mut projected = MultiPolygon(Vec::new());
    for part in &asset.parts {
        if part.primitive != ModelPrimitive::Triangles {
            continue;
        }
        for triangle in part.indices.chunks_exact(3) {
            let points = triangle
                .iter()
                .filter_map(|index| part.vertices.get(*index as usize))
                .map(|vertex| instance.normalization.transform_point3(vertex.position))
                .map(|point| Vec2::new(point.x, point.y))
                .collect::<Vec<_>>();
            if let Some(polygon) = geo_polygon(&points)
                && signed_area(&points).abs() > GEOMETRY_EPSILON
            {
                projected = projected.union(&MultiPolygon(vec![polygon]));
            }
        }
    }
    projected
}

fn explicit_opening_front(shape: &str) -> MultiPolygon<f64> {
    let piece = HomePieceOfFurniture::new("opening-shape", "Opening shape", 1.0, 1.0, 1.0);
    opening_svg_front_area(&piece, shape).unwrap_or_else(|| {
        MultiPolygon(vec![rectangle_polygon_2d(
            Vec2::splat(-0.5),
            Vec2::splat(0.5),
        )])
    })
}

fn map_model_front(
    front: &MultiPolygon<f64>,
    from: &SceneWallOpening,
    to: &SceneWallOpening,
    left: bool,
) -> MultiPolygon<f64> {
    let from_path = if left {
        &from.left_side_path_cm
    } else {
        &from.right_side_path_cm
    };
    if from_path.len() < 2
        || from.piece_height_cm <= GEOMETRY_EPSILON
        || to.piece_height_cm <= GEOMETRY_EPSILON
    {
        return MultiPolygon(Vec::new());
    }
    let transform = |ring: &LineString<f64>| {
        LineString::new(
            ring.0
                .iter()
                .map(|coordinate| {
                    let point = Vec2::new(coordinate.x as f32, coordinate.y as f32);
                    let (position, _) = opening_path_point(from, from_path, point.x + 0.5);
                    let elevation =
                        from.piece_bottom_elevation_cm + (point.y + 0.5) * from.piece_height_cm;
                    let (sin, cos) = to.piece_angle_radians.sin_cos();
                    let axis = Vec2::new(cos, sin);
                    let mut normalized_x = 0.5
                        + (position - to.piece_center_cm).dot(axis)
                            / to.piece_width_cm.max(GEOMETRY_EPSILON);
                    if to.piece_mirrored {
                        normalized_x = 1.0 - normalized_x;
                    }
                    Coord {
                        x: f64::from(normalized_x - 0.5),
                        y: f64::from(
                            (elevation - to.piece_bottom_elevation_cm) / to.piece_height_cm - 0.5,
                        ),
                    }
                })
                .collect(),
        )
    };
    MultiPolygon(
        front
            .0
            .iter()
            .map(|polygon| {
                Polygon::new(
                    transform(polygon.exterior()),
                    polygon.interiors().iter().map(transform).collect(),
                )
            })
            .collect(),
    )
}

fn model_opening_side_mesh(
    opening: &SceneWallOpening,
    front: &MultiPolygon<f64>,
    surrounding: &MultiPolygon<f64>,
    left: bool,
) -> Option<SceneMesh> {
    let outer_path = if left {
        &opening.left_side_path_cm
    } else {
        &opening.right_side_path_cm
    };
    if outer_path.len() < 2 || outer_path.len() != opening.center_path_cm.len() {
        return None;
    }
    let mut builder = MeshBuilder::default();
    for polygon in &surrounding.0 {
        let rings = polygon_rings(polygon);
        let mut points = Vec::new();
        let mut holes = Vec::new();
        for (index, ring) in rings.iter().enumerate() {
            if index > 0 {
                holes.push(points.len());
            }
            points.extend(ring.iter().copied());
        }
        let coordinates = points
            .iter()
            .flat_map(|point| [f64::from(point.x), f64::from(point.y)])
            .collect::<Vec<_>>();
        let Ok(indices) = earcutr::earcut(&coordinates, &holes, 2) else {
            continue;
        };
        let mapped = points
            .iter()
            .map(|point| {
                let (position, u) = opening_path_point(opening, outer_path, point.x + 0.5);
                (
                    Vec3::new(
                        position.x,
                        opening.piece_bottom_elevation_cm
                            + (point.y + 0.5) * opening.piece_height_cm,
                        position.y,
                    ),
                    Vec2::new(
                        u,
                        opening.piece_bottom_elevation_cm
                            + (point.y + 0.5) * opening.piece_height_cm,
                    ),
                )
            })
            .collect::<Vec<_>>();
        let offset = builder.vertices.len() as u32;
        let mut normals = vec![Vec3::ZERO; mapped.len()];
        for triangle in indices.chunks_exact(3) {
            let normal = (mapped[triangle[1]].0 - mapped[triangle[0]].0)
                .cross(mapped[triangle[2]].0 - mapped[triangle[0]].0)
                .normalize_or_zero();
            for index in triangle {
                normals[*index] += normal;
            }
        }
        builder.vertices.extend(mapped.into_iter().zip(normals).map(
            |((position_cm, texture_uv_cm), normal)| SceneVertex {
                position_cm,
                normal: normal.normalize_or_zero(),
                texture_uv_cm,
            },
        ));
        builder
            .indices
            .extend(indices.into_iter().map(|index| offset + index as u32));
    }
    for polygon in &front.0 {
        for ring in polygon_rings(polygon) {
            for (start, end) in edges(&ring) {
                let (outer_start, start_u) = opening_path_point(opening, outer_path, start.x + 0.5);
                let (outer_end, end_u) = opening_path_point(opening, outer_path, end.x + 0.5);
                let (inner_start, _) =
                    opening_path_point(opening, &opening.center_path_cm, start.x + 0.5);
                let (inner_end, _) =
                    opening_path_point(opening, &opening.center_path_cm, end.x + 0.5);
                let start_y =
                    opening.piece_bottom_elevation_cm + (start.y + 0.5) * opening.piece_height_cm;
                let end_y =
                    opening.piece_bottom_elevation_cm + (end.y + 0.5) * opening.piece_height_cm;
                builder.quad_facing(
                    [
                        Vec3::new(outer_start.x, start_y, outer_start.y),
                        Vec3::new(inner_start.x, start_y, inner_start.y),
                        Vec3::new(inner_end.x, end_y, inner_end.y),
                        Vec3::new(outer_end.x, end_y, outer_end.y),
                    ],
                    [
                        Vec2::new(start_u, start_y),
                        Vec2::new(start_u, start_y),
                        Vec2::new(end_u, end_y),
                        Vec2::new(end_u, end_y),
                    ],
                    Vec3::new(
                        outer_start.x - inner_start.x,
                        0.0,
                        outer_start.y - inner_start.y,
                    ),
                );
            }
        }
    }
    if builder.indices.is_empty() {
        return None;
    }
    Some(SceneMesh {
        key: format!(
            "wall-model-opening:{}:{}:{}",
            opening.wall_id,
            opening.furniture_id,
            if left { "left" } else { "right" }
        ),
        source_id: opening.wall_id.clone(),
        level_id: opening.level_id.clone(),
        part: if left {
            SceneMeshPart::WallLeftSide
        } else {
            SceneMeshPart::WallRightSide
        },
        material: if left {
            opening.left_material.clone()
        } else {
            opening.right_material.clone()
        },
        vertices: builder.vertices,
        indices: builder.indices,
    })
}

fn opening_path_point(opening: &SceneWallOpening, path: &[Vec2], normalized_x: f32) -> (Vec2, f32) {
    let normalized_x = if opening.piece_mirrored {
        1.0 - normalized_x
    } else {
        normalized_x
    };
    let (sin, cos) = opening.piece_angle_radians.sin_cos();
    let axis = Vec2::new(cos, sin);
    let width = opening.piece_width_cm.max(GEOMETRY_EPSILON);
    let coordinate = |point: Vec2| 0.5 + (point - opening.piece_center_cm).dot(axis) / width;
    let mut distance = 0.0;
    let mut nearest = (path[0], 0.0, f32::INFINITY);
    for pair in path.windows(2) {
        let start = coordinate(pair[0]);
        let end = coordinate(pair[1]);
        let segment_length = pair[0].distance(pair[1]);
        let denominator = end - start;
        if denominator.abs() > GEOMETRY_EPSILON {
            let t = (normalized_x - start) / denominator;
            if (-GEOMETRY_EPSILON..=1.0 + GEOMETRY_EPSILON).contains(&t) {
                let t = t.clamp(0.0, 1.0);
                return (pair[0].lerp(pair[1], t), distance + segment_length * t);
            }
        }
        for (point, value, u) in [
            (pair[0], start, distance),
            (pair[1], end, distance + segment_length),
        ] {
            let delta = (value - normalized_x).abs();
            if delta < nearest.2 {
                nearest = (point, u, delta);
            }
        }
        distance += segment_length;
    }
    (nearest.0, nearest.1)
}

fn level_geometry<'a>(
    home: &Home,
    levels: &'a mut Vec<SceneLevelGeometry>,
    level_id: Option<&ObjectId>,
) -> &'a mut SceneLevelGeometry {
    if let Some(index) = levels
        .iter()
        .position(|geometry| geometry.level_id.as_ref() == level_id)
    {
        return &mut levels[index];
    }
    let elevation = level_id
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or(0.0, |level| level.elevation);
    levels.push(SceneLevelGeometry {
        level_id: level_id.cloned(),
        elevation_cm: elevation,
        meshes: Vec::new(),
        wall_openings: Vec::new(),
    });
    levels.last_mut().expect("a geometry level was just pushed")
}

fn room_meshes(home: &Home, room_index: usize, room: &Room) -> Vec<SceneMesh> {
    let points = clean_polygon(&room.points);
    if points.len() < 3 {
        return Vec::new();
    }
    let level = resolve_level(home, room.level_id.as_ref());
    let elevation = level.map_or(0.0, |level| level.elevation);
    let mut meshes = Vec::new();

    if room.floor_visible {
        let floor_polygons = room_surface_polygons(home, room_index, true);
        if let Some(mesh) = room_polygon_mesh(
            room,
            &floor_polygons,
            |_| elevation,
            true,
            SceneMeshPart::RoomFloor,
        ) {
            meshes.push(mesh);
        }
        if let Some(level) = level
            && home
                .levels
                .first()
                .is_some_and(|first| first.elevation != level.elevation)
        {
            let bottom = elevation - level.floor_thickness;
            if let Some(mesh) = room_polygon_mesh(
                room,
                &floor_polygons,
                |_| bottom,
                false,
                SceneMeshPart::RoomFloorBottom,
            ) {
                meshes.push(mesh);
            }
            if let Some(border) = room_border_mesh(room, &floor_polygons, elevation, bottom) {
                meshes.push(border);
            }
        }
    }

    if room.ceiling_visible {
        let ceiling_polygons = room_surface_polygons(home, room_index, false);
        if let Some(mesh) = room_polygon_mesh(
            room,
            &ceiling_polygons,
            |point| room_height_at(home, room, point),
            false,
            SceneMeshPart::RoomCeiling,
        ) {
            meshes.push(mesh);
        }
    }
    meshes
}

fn room_polygon_mesh(
    room: &Room,
    polygons: &[Polygon<f64>],
    elevation: impl Fn(Vec2) -> f32,
    upward: bool,
    part: SceneMeshPart,
) -> Option<SceneMesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for polygon in polygons {
        let rings = polygon_rings(polygon);
        let Some((polygon_vertices, polygon_indices)) =
            triangulate_room_polygon(&rings, &elevation, upward)
        else {
            continue;
        };
        let offset = vertices.len() as u32;
        vertices.extend(polygon_vertices);
        indices.extend(polygon_indices.into_iter().map(|index| index + offset));
    }
    if indices.is_empty() {
        return None;
    }
    // A slab's lower face is a ceiling surface. Reusing its upper floor
    // material projects upstairs parquet/stone onto the room underneath.
    let material = if matches!(
        part,
        SceneMeshPart::RoomCeiling | SceneMeshPart::RoomFloorBottom
    ) {
        SceneMaterial {
            slot: SceneMaterialSlot::RoomCeiling,
            color: room.ceiling_color,
            texture_locator: room
                .ceiling_texture
                .as_ref()
                .map(|texture| texture.image.0.clone()),
            shininess: room.ceiling_shininess,
        }
    } else {
        SceneMaterial {
            slot: SceneMaterialSlot::RoomFloor,
            color: room.floor_color,
            texture_locator: room
                .floor_texture
                .as_ref()
                .map(|texture| texture.image.0.clone()),
            shininess: room.floor_shininess,
        }
    };
    Some(SceneMesh {
        key: format!("room-mesh:{}:{}", room.id, part as u8),
        source_id: room.id.clone(),
        level_id: room.level_id.clone(),
        part,
        material,
        vertices,
        indices,
    })
}

fn room_border_mesh(
    room: &Room,
    polygons: &[Polygon<f64>],
    top: f32,
    bottom: f32,
) -> Option<SceneMesh> {
    let mut builder = MeshBuilder::default();
    for polygon in polygons {
        for points in polygon_rings(polygon) {
            let counter_clockwise = signed_area(&points) > 0.0;
            for (point, next) in edges(&points) {
                let length = point.distance(next);
                let edge = next - point;
                let outward = if counter_clockwise {
                    Vec3::new(edge.y, 0.0, -edge.x)
                } else {
                    Vec3::new(-edge.y, 0.0, edge.x)
                };
                builder.quad_facing(
                    [
                        Vec3::new(point.x, top, point.y),
                        Vec3::new(point.x, bottom, point.y),
                        Vec3::new(next.x, bottom, next.y),
                        Vec3::new(next.x, top, next.y),
                    ],
                    [
                        Vec2::new(0.0, top),
                        Vec2::new(0.0, bottom),
                        Vec2::new(length, bottom),
                        Vec2::new(length, top),
                    ],
                    outward,
                );
            }
        }
    }
    if builder.indices.is_empty() {
        return None;
    }
    Some(SceneMesh {
        key: format!(
            "room-mesh:{}:{}",
            room.id,
            SceneMeshPart::RoomFloorBorder as u8
        ),
        source_id: room.id.clone(),
        level_id: room.level_id.clone(),
        part: SceneMeshPart::RoomFloorBorder,
        material: SceneMaterial {
            slot: SceneMaterialSlot::RoomFloor,
            color: room.floor_color,
            texture_locator: room
                .floor_texture
                .as_ref()
                .map(|texture| texture.image.0.clone()),
            shininess: room.floor_shininess,
        },
        vertices: builder.vertices,
        indices: builder.indices,
    })
}

fn room_surface_polygons(home: &Home, room_index: usize, floor: bool) -> Vec<Polygon<f64>> {
    let room = &home.rooms[room_index];
    let Some(polygon) = geo_polygon(&clean_polygon(&room.points)) else {
        return Vec::new();
    };
    let mut visible = MultiPolygon(vec![polygon]);
    let elevation = room_surface_elevation(home, room, floor);
    for other in home.rooms.iter().skip(room_index + 1) {
        let same_surface = (room_surface_elevation(home, other, floor) - elevation).abs() < 1.0e-4;
        let visible_part = if floor {
            other.floor_visible
        } else {
            other.ceiling_visible
        };
        if same_surface
            && visible_part
            && room_level_is_visible(home, other)
            && let Some(other_polygon) = geo_polygon(&clean_polygon(&other.points))
        {
            visible = visible.difference(&MultiPolygon(vec![other_polygon]));
        }
    }
    if let Some(level) = resolve_level(home, room.level_id.as_ref()) {
        let first_level = home
            .levels
            .iter()
            .map(|level| level.elevation)
            .reduce(f32::min)
            .is_some_and(|first| first == level.elevation);
        let cut_elevation = if floor {
            level.elevation
                - if first_level {
                    0.0
                } else {
                    level.floor_thickness
                }
        } else {
            level.elevation + level.height
        };
        for staircase in staircase_leaves(&home.furniture) {
            let Some(shape) = staircase.staircase_cut_out_shape.as_deref() else {
                continue;
            };
            if shape.eq_ignore_ascii_case("false")
                || !staircase.visible
                || !furniture_level_is_visible(home, staircase)
            {
                continue;
            }
            let base = resolve_level(home, staircase.level_id.as_ref())
                .map_or(0.0, |level| level.elevation)
                + staircase.elevation;
            if base >= cut_elevation || base + staircase.height < cut_elevation {
                continue;
            }
            if let Some(cutout) = staircase_cutout_polygons(staircase, shape) {
                visible = visible.difference(&cutout);
            }
        }
    }
    visible.0
}

fn room_surface_elevation(home: &Home, room: &Room, floor: bool) -> f32 {
    if !floor && let Some(height) = room.ceiling_height_override_cm() {
        return resolve_level(home, room.level_id.as_ref()).map_or(0.0, |level| level.elevation) + height;
    }
    let Some(level) = resolve_level(home, room.level_id.as_ref()) else {
        return if floor { 0.0 } else { home.wall_height };
    };
    if floor {
        level.elevation
    } else {
        level.elevation + level.height
    }
}

fn room_level_is_visible(home: &Home, room: &Room) -> bool {
    resolve_level(home, room.level_id.as_ref()).is_none_or(|level| level.visible && level.viewable)
}

fn furniture_level_is_visible(home: &Home, piece: &HomePieceOfFurniture) -> bool {
    resolve_level(home, piece.level_id.as_ref()).is_none_or(|level| level.visible && level.viewable)
}

fn staircase_leaves(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn collect<'a>(
        furniture: &'a [HomePieceOfFurniture],
        ancestors_visible: bool,
        output: &mut Vec<&'a HomePieceOfFurniture>,
    ) {
        for piece in furniture {
            let visible = ancestors_visible && piece.visible;
            if matches!(piece.kind, FurnitureKind::Group) {
                collect(&piece.children, visible, output);
            } else if visible {
                output.push(piece);
            }
        }
    }
    let mut leaves = Vec::new();
    collect(furniture, true, &mut leaves);
    leaves
}

fn geo_polygon(points: &[Vec2]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coordinates = points
        .iter()
        .map(|point| Coord {
            x: f64::from(point.x),
            y: f64::from(point.y),
        })
        .collect::<Vec<_>>();
    if coordinates.first() != coordinates.last() {
        coordinates.push(coordinates[0]);
    }
    Some(Polygon::new(LineString::new(coordinates), Vec::new()))
}

pub(crate) fn staircase_cutout_polygons(
    staircase: &HomePieceOfFurniture,
    shape: &str,
) -> Option<MultiPolygon<f64>> {
    let segments = match PathParser::from(shape).collect::<Result<Vec<_>, _>>() {
        Ok(segments) => segments,
        Err(_) => {
            let square = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y]
                .map(|point| staircase_cutout_point(staircase, point));
            return geo_polygon(&square).map(|polygon| MultiPolygon(vec![polygon]));
        }
    };
    let mut rings = Vec::<Vec<Vec2>>::new();
    let mut ring = Vec::<Vec2>::new();
    let mut current = Vec2::ZERO;
    let mut start = Vec2::ZERO;
    let mut last_cubic_control = None;
    let mut last_quadratic_control = None;
    let world_scale = staircase_plan_size(staircase).abs().max(Vec2::ONE);
    for segment in segments {
        match segment {
            PathSegment::MoveTo { abs, x, y } => {
                if ring.len() >= 3 {
                    rings.push(std::mem::take(&mut ring));
                }
                current = path_point(abs, x, y, current);
                start = current;
                ring.push(current);
                last_cubic_control = None;
                last_quadratic_control = None;
            }
            PathSegment::LineTo { abs, x, y } => {
                current = path_point(abs, x, y, current);
                ring.push(current);
                last_cubic_control = None;
                last_quadratic_control = None;
            }
            PathSegment::HorizontalLineTo { abs, x } => {
                current.x = if abs { x as f32 } else { current.x + x as f32 };
                ring.push(current);
                last_cubic_control = None;
                last_quadratic_control = None;
            }
            PathSegment::VerticalLineTo { abs, y } => {
                current.y = if abs { y as f32 } else { current.y + y as f32 };
                ring.push(current);
                last_cubic_control = None;
                last_quadratic_control = None;
            }
            PathSegment::CurveTo {
                abs,
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                let control1 = path_point(abs, x1, y1, current);
                let control2 = path_point(abs, x2, y2, current);
                let end = path_point(abs, x, y, current);
                append_cubic(&mut ring, current, control1, control2, end, world_scale);
                current = end;
                last_cubic_control = Some(control2);
                last_quadratic_control = None;
            }
            PathSegment::SmoothCurveTo { abs, x2, y2, x, y } => {
                let control1 =
                    last_cubic_control.map_or(current, |control| current * 2.0 - control);
                let control2 = path_point(abs, x2, y2, current);
                let end = path_point(abs, x, y, current);
                append_cubic(&mut ring, current, control1, control2, end, world_scale);
                current = end;
                last_cubic_control = Some(control2);
                last_quadratic_control = None;
            }
            PathSegment::Quadratic { abs, x1, y1, x, y } => {
                let control = path_point(abs, x1, y1, current);
                let end = path_point(abs, x, y, current);
                append_quadratic(&mut ring, current, control, end, world_scale);
                current = end;
                last_quadratic_control = Some(control);
                last_cubic_control = None;
            }
            PathSegment::SmoothQuadratic { abs, x, y } => {
                let control =
                    last_quadratic_control.map_or(current, |control| current * 2.0 - control);
                let end = path_point(abs, x, y, current);
                append_quadratic(&mut ring, current, control, end, world_scale);
                current = end;
                last_quadratic_control = Some(control);
                last_cubic_control = None;
            }
            PathSegment::EllipticalArc {
                abs,
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
            } => {
                let end = path_point(abs, x, y, current);
                let plan_size = staircase_plan_size(staircase);
                append_arc(
                    &mut ring,
                    current,
                    end,
                    Vec2::new(rx.abs() as f32, ry.abs() as f32),
                    (x_axis_rotation as f32).to_radians(),
                    large_arc,
                    sweep,
                    plan_size.x,
                    plan_size.y,
                );
                current = end;
                last_cubic_control = None;
                last_quadratic_control = None;
            }
            PathSegment::ClosePath { .. } => {
                if current.distance_squared(start) > 1.0e-10 {
                    ring.push(start);
                }
                if ring.len() >= 4 {
                    ring.pop();
                    rings.push(std::mem::take(&mut ring));
                }
                current = start;
                last_cubic_control = None;
                last_quadratic_control = None;
            }
        }
    }
    if ring.len() >= 3 {
        rings.push(ring);
    }
    let mut polygons = rings
        .into_iter()
        .filter_map(|ring| {
            let winding = signed_area(&ring).signum() as i8;
            if winding == 0 {
                return None;
            }
            let world = ring
                .into_iter()
                .map(|point| staircase_cutout_point(staircase, point))
                .collect::<Vec<_>>();
            geo_polygon(&world).map(|polygon| (world, polygon, winding))
        })
        .collect::<Vec<_>>();
    polygons.sort_by(|left, right| {
        signed_area(&right.0)
            .abs()
            .total_cmp(&signed_area(&left.0).abs())
    });
    let mut result = MultiPolygon(Vec::new());
    let mut processed = Vec::<(Polygon<f64>, i8)>::new();
    for (ring, polygon, winding) in polygons {
        let point = Point::new(f64::from(ring[0].x), f64::from(ring[0].y));
        let parent_winding = processed
            .iter()
            .rev()
            .find_map(|(parent, winding)| parent.contains(&point).then_some(*winding))
            .unwrap_or(0);
        let current_winding = parent_winding.saturating_add(winding);
        let parent_filled = parent_winding != 0;
        let current_filled = current_winding != 0;
        if !parent_filled && current_filled {
            result = result.union(&MultiPolygon(vec![polygon.clone()]));
        } else if parent_filled && !current_filled {
            result = result.difference(&MultiPolygon(vec![polygon.clone()]));
        }
        processed.push((polygon, current_winding));
    }
    (!result.0.is_empty()).then_some(result)
}

fn path_point(abs: bool, x: f64, y: f64, current: Vec2) -> Vec2 {
    let point = Vec2::new(x as f32, y as f32);
    if abs { point } else { current + point }
}

fn point_line_distance_squared(point: Vec2, start: Vec2, end: Vec2, scale: Vec2) -> f32 {
    let point = point * scale;
    let start = start * scale;
    let end = end * scale;
    let line = end - start;
    let length_squared = line.length_squared();
    if length_squared <= f32::EPSILON {
        point.distance_squared(start)
    } else {
        let t = ((point - start).dot(line) / length_squared).clamp(0.0, 1.0);
        point.distance_squared(start + line * t)
    }
}

fn append_cubic(
    output: &mut Vec<Vec2>,
    start: Vec2,
    control1: Vec2,
    control2: Vec2,
    end: Vec2,
    world_scale: Vec2,
) {
    let mut roots = cubic_derivative_roots(start.y, control1.y, control2.y, end.y);
    roots.sort_by(f32::total_cmp);
    let mut curve = [start, control1, control2, end];
    let mut previous = 0.0;
    for root in roots {
        let (left, right) = split_cubic(curve, (root - previous) / (1.0 - previous));
        append_cubic_flat(output, left[0], left[1], left[2], left[3], world_scale, 0);
        curve = right;
        previous = root;
    }
    append_cubic_flat(
        output,
        curve[0],
        curve[1],
        curve[2],
        curve[3],
        world_scale,
        0,
    );
}

fn cubic_derivative_roots(start: f32, control1: f32, control2: f32, end: f32) -> Vec<f32> {
    let a = -start + 3.0 * control1 - 3.0 * control2 + end;
    let b = 3.0 * start - 6.0 * control1 + 3.0 * control2;
    let c = -3.0 * start + 3.0 * control1;
    let mut roots = Vec::with_capacity(2);
    if a.abs() <= f32::EPSILON {
        if b.abs() > f32::EPSILON {
            let root = -c / (2.0 * b);
            if root > 0.0 && root < 1.0 {
                roots.push(root);
            }
        }
        return roots;
    }
    let discriminant = 4.0 * b * b - 12.0 * a * c;
    if discriminant >= 0.0 {
        let root = discriminant.sqrt();
        for value in [(-2.0 * b - root) / (6.0 * a), (-2.0 * b + root) / (6.0 * a)] {
            if value > 0.0 && value < 1.0 {
                roots.push(value);
            }
        }
    }
    roots
}

fn split_cubic(curve: [Vec2; 4], t: f32) -> ([Vec2; 4], [Vec2; 4]) {
    let p01 = curve[0].lerp(curve[1], t);
    let p12 = curve[1].lerp(curve[2], t);
    let p23 = curve[2].lerp(curve[3], t);
    let p012 = p01.lerp(p12, t);
    let p123 = p12.lerp(p23, t);
    let midpoint = p012.lerp(p123, t);
    (
        [curve[0], p01, p012, midpoint],
        [midpoint, p123, p23, curve[3]],
    )
}

#[allow(clippy::too_many_arguments)]
fn append_cubic_flat(
    output: &mut Vec<Vec2>,
    start: Vec2,
    control1: Vec2,
    control2: Vec2,
    end: Vec2,
    world_scale: Vec2,
    depth: u8,
) {
    let flatness_squared = point_line_distance_squared(control1, start, end, world_scale).max(
        point_line_distance_squared(control2, start, end, world_scale),
    );
    if flatness_squared <= 1.0 || depth == 10 {
        output.push(end);
        return;
    }
    let start_control = (start + control1) * 0.5;
    let controls = (control1 + control2) * 0.5;
    let control_end = (control2 + end) * 0.5;
    let left_control = (start_control + controls) * 0.5;
    let right_control = (controls + control_end) * 0.5;
    let midpoint = (left_control + right_control) * 0.5;
    append_cubic_flat(
        output,
        start,
        start_control,
        left_control,
        midpoint,
        world_scale,
        depth + 1,
    );
    append_cubic_flat(
        output,
        midpoint,
        right_control,
        control_end,
        end,
        world_scale,
        depth + 1,
    );
}

fn append_quadratic(
    output: &mut Vec<Vec2>,
    start: Vec2,
    control: Vec2,
    end: Vec2,
    world_scale: Vec2,
) {
    let denominator = start.y - 2.0 * control.y + end.y;
    if denominator.abs() > f32::EPSILON {
        let root = (start.y - control.y) / denominator;
        if root > 0.0 && root < 1.0 {
            let start_control = start.lerp(control, root);
            let control_end = control.lerp(end, root);
            let midpoint = start_control.lerp(control_end, root);
            append_quadratic_flat(output, start, start_control, midpoint, world_scale, 0);
            append_quadratic_flat(output, midpoint, control_end, end, world_scale, 0);
            return;
        }
    }
    append_quadratic_flat(output, start, control, end, world_scale, 0);
}

fn append_quadratic_flat(
    output: &mut Vec<Vec2>,
    start: Vec2,
    control: Vec2,
    end: Vec2,
    world_scale: Vec2,
    depth: u8,
) {
    if point_line_distance_squared(control, start, end, world_scale) <= 1.0 || depth == 10 {
        output.push(end);
        return;
    }
    let start_control = (start + control) * 0.5;
    let control_end = (control + end) * 0.5;
    let midpoint = (start_control + control_end) * 0.5;
    append_quadratic_flat(
        output,
        start,
        start_control,
        midpoint,
        world_scale,
        depth + 1,
    );
    append_quadratic_flat(output, midpoint, control_end, end, world_scale, depth + 1);
}

#[allow(clippy::too_many_arguments)]
fn append_arc(
    output: &mut Vec<Vec2>,
    start: Vec2,
    end: Vec2,
    mut radius: Vec2,
    rotation: f32,
    large_arc: bool,
    sweep: bool,
    width: f32,
    depth: f32,
) {
    if radius.min_element() <= f32::EPSILON || start.distance_squared(end) <= 1.0e-12 {
        output.push(end);
        return;
    }
    let (sin_phi, cos_phi) = rotation.sin_cos();
    let midpoint = (start - end) * 0.5;
    let prime = Vec2::new(
        cos_phi * midpoint.x + sin_phi * midpoint.y,
        -sin_phi * midpoint.x + cos_phi * midpoint.y,
    );
    let lambda =
        prime.x * prime.x / (radius.x * radius.x) + prime.y * prime.y / (radius.y * radius.y);
    if lambda > 1.0 {
        radius *= lambda.sqrt();
    }
    let rx2 = radius.x * radius.x;
    let ry2 = radius.y * radius.y;
    let x2 = prime.x * prime.x;
    let y2 = prime.y * prime.y;
    let denominator = rx2 * y2 + ry2 * x2;
    if denominator <= f32::EPSILON {
        output.push(end);
        return;
    }
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let factor = sign * ((rx2 * ry2 - rx2 * y2 - ry2 * x2).max(0.0) / denominator).sqrt();
    let center_prime = Vec2::new(
        factor * radius.x * prime.y / radius.y,
        factor * -radius.y * prime.x / radius.x,
    );
    let center = Vec2::new(
        cos_phi * center_prime.x - sin_phi * center_prime.y,
        sin_phi * center_prime.x + cos_phi * center_prime.y,
    ) + (start + end) * 0.5;
    let unit_start = Vec2::new(
        (prime.x - center_prime.x) / radius.x,
        (prime.y - center_prime.y) / radius.y,
    );
    let unit_end = Vec2::new(
        (-prime.x - center_prime.x) / radius.x,
        (-prime.y - center_prime.y) / radius.y,
    );
    let mut delta = unit_start
        .perp_dot(unit_end)
        .atan2(unit_start.dot(unit_end));
    if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    } else if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    }
    let start_angle = unit_start.y.atan2(unit_start.x);
    let segments = (delta.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize;
    let increment = delta / segments as f32;
    let control_scale = 4.0 / 3.0 * (increment * 0.25).tan();
    let ellipse_point = |angle: f32| {
        let local = Vec2::new(radius.x * angle.cos(), radius.y * angle.sin());
        center
            + Vec2::new(
                cos_phi * local.x - sin_phi * local.y,
                sin_phi * local.x + cos_phi * local.y,
            )
    };
    let ellipse_derivative = |angle: f32| {
        let local = Vec2::new(-radius.x * angle.sin(), radius.y * angle.cos());
        Vec2::new(
            cos_phi * local.x - sin_phi * local.y,
            sin_phi * local.x + cos_phi * local.y,
        )
    };
    let world_scale = Vec2::new(width, depth).abs().max(Vec2::ONE);
    let mut segment_start = start;
    for segment in 0..segments {
        let angle = start_angle + increment * segment as f32;
        let end_angle = angle + increment;
        let segment_end = if segment + 1 == segments {
            end
        } else {
            ellipse_point(end_angle)
        };
        append_cubic(
            output,
            segment_start,
            segment_start + ellipse_derivative(angle) * control_scale,
            segment_end - ellipse_derivative(end_angle) * control_scale,
            segment_end,
            world_scale,
        );
        segment_start = segment_end;
    }
}

fn staircase_plan_size(staircase: &HomePieceOfFurniture) -> Vec2 {
    Vec2::new(staircase.width, staircase.depth)
}

fn staircase_cutout_point(staircase: &HomePieceOfFurniture, mut point: Vec2) -> Vec2 {
    if staircase.model_mirrored {
        point.x = 1.0 - point.x;
    }
    let size = staircase_plan_size(staircase);
    point *= size;
    point -= size * 0.5;
    let (sin, cos) = staircase.angle.sin_cos();
    Vec2::new(
        staircase.x + point.x * cos - point.y * sin,
        staircase.y + point.x * sin + point.y * cos,
    )
}

fn polygon_rings(polygon: &Polygon<f64>) -> Vec<Vec<Vec2>> {
    std::iter::once(polygon.exterior())
        .chain(polygon.interiors())
        .filter_map(|ring| {
            let mut points = ring
                .coords()
                .map(|coordinate| Vec2::new(coordinate.x as f32, coordinate.y as f32))
                .collect::<Vec<_>>();
            if points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            (points.len() >= 3).then_some(points)
        })
        .collect()
}

fn triangulate_room_polygon(
    rings: &[Vec<Vec2>],
    elevation: &impl Fn(Vec2) -> f32,
    upward: bool,
) -> Option<(Vec<SceneVertex>, Vec<u32>)> {
    let mut points = Vec::new();
    let mut holes = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        if index > 0 {
            holes.push(points.len());
        }
        points.extend(ring.iter().copied());
    }
    let coordinates = points
        .iter()
        .flat_map(|point| [f64::from(point.x), f64::from(point.y)])
        .collect::<Vec<_>>();
    let raw_indices = earcutr::earcut(&coordinates, &holes, 2).ok()?;
    if raw_indices.is_empty() {
        return None;
    }
    let positions = points
        .iter()
        .map(|point| Vec3::new(point.x, elevation(*point), point.y))
        .collect::<Vec<_>>();
    let desired = if upward { Vec3::Y } else { Vec3::NEG_Y };
    let mut normals = vec![Vec3::ZERO; positions.len()];
    let mut indices = Vec::with_capacity(raw_indices.len());
    for triangle in raw_indices.chunks_exact(3) {
        let mut triangle = [triangle[0], triangle[1], triangle[2]];
        let mut normal = (positions[triangle[1]] - positions[triangle[0]])
            .cross(positions[triangle[2]] - positions[triangle[0]]);
        if normal.dot(desired) < 0.0 {
            triangle.swap(1, 2);
            normal = -normal;
        }
        let normal = normal.normalize_or_zero();
        for index in triangle {
            normals[index] += normal;
            indices.push(index as u32);
        }
    }
    let vertices = points
        .into_iter()
        .zip(positions)
        .zip(normals)
        .map(|((point, position_cm), normal)| SceneVertex {
            position_cm,
            normal: normal.normalize_or_zero(),
            texture_uv_cm: Vec2::new(point.x, if upward { -point.y } else { point.y }),
        })
        .collect();
    Some((vertices, indices))
}

fn wall_meshes(home: &Home, wall: &Wall) -> (Vec<SceneMesh>, Vec<SceneWallOpening>) {
    let outline = wall_polygon(home, wall);
    if outline.len() < 4 {
        return (Vec::new(), Vec::new());
    }
    let (bottom, start_top, end_top) = wall_elevations(home, wall);
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let length = direction.length();
    let mut openings = collect_wall_openings(home, wall, &outline, bottom, start_top, end_top);
    let round_wall = wall
        .arc_extent
        .is_some_and(|extent| extent.abs() > f32::EPSILON);
    if round_wall && !openings.is_empty() {
        for opening in &mut openings {
            opening.cut_applied_to_mesh = true;
        }
        return (
            curved_wall_meshes(home, wall, &outline, bottom, start_top, end_top, &openings),
            openings,
        );
    }
    let applies_opening_cuts = true;
    for opening in &mut openings {
        opening.cut_applied_to_mesh = applies_opening_cuts;
    }
    let cut_openings = if applies_opening_cuts {
        openings.as_slice()
    } else {
        &[]
    };

    let half = outline.len() / 2;
    let left = &outline[..half];
    let mut right = outline[half..].to_vec();
    right.reverse();
    let mut meshes = Vec::new();
    if let Some(mesh) = wall_side_mesh(
        wall,
        left,
        bottom,
        start_top,
        end_top,
        length,
        cut_openings,
        true,
    ) {
        meshes.push(mesh);
    }
    if let Some(mesh) = wall_side_mesh(
        wall,
        &right,
        bottom,
        start_top,
        end_top,
        length,
        cut_openings,
        false,
    ) {
        meshes.push(mesh);
    }
    if applies_opening_cuts {
        for opening in &openings {
            meshes.extend(wall_opening_reveal_meshes(
                wall, opening, bottom, start_top, end_top, length,
            ));
        }
    }
    let baseboard_bottom =
        resolve_level(home, wall.level_id.as_ref()).map_or(0.0, |level| level.elevation);
    if let Some(baseboard) = &wall.left_side_baseboard
        && let Some(mesh) =
            wall_baseboard_mesh(home, wall, baseboard, true, baseboard_bottom, cut_openings)
    {
        meshes.push(mesh);
    }
    if let Some(baseboard) = &wall.right_side_baseboard
        && let Some(mesh) =
            wall_baseboard_mesh(home, wall, baseboard, false, baseboard_bottom, cut_openings)
    {
        meshes.push(mesh);
    }
    for opening in &openings {
        let Some(shape) = opening.cut_out_shape.as_deref() else {
            continue;
        };
        let Some(piece) = find_furniture(&home.furniture, &opening.furniture_id) else {
            continue;
        };
        let Some(front) = opening_svg_front_area(piece, shape) else {
            continue;
        };
        let full_face = MultiPolygon(vec![rectangle_polygon_2d(
            Vec2::splat(-0.5),
            Vec2::splat(0.5),
        )]);
        let surrounding = full_face.difference(&front);
        if surrounding.0.is_empty() {
            continue;
        }
        for left in [true, false] {
            if let Some(mesh) = model_opening_side_mesh(opening, &front, &surrounding, left) {
                meshes.push(mesh);
            }
        }
    }

    let start_left = outline[0];
    let start_right = *outline.last().expect("wall outline isn't empty");
    let start_middle = (start_left + start_right) / 2.0;
    meshes.push(wall_cap_mesh(
        wall,
        start_left,
        start_middle,
        bottom,
        start_top,
        SceneMeshPart::WallStartCap,
        true,
    ));
    meshes.push(wall_cap_mesh(
        wall,
        start_middle,
        start_right,
        bottom,
        start_top,
        SceneMeshPart::WallStartCap,
        false,
    ));
    let end_left = outline[half - 1];
    let end_right = outline[half];
    let end_middle = (end_left + end_right) / 2.0;
    meshes.push(wall_cap_mesh(
        wall,
        end_middle,
        end_left,
        bottom,
        end_top,
        SceneMeshPart::WallEndCap,
        true,
    ));
    meshes.push(wall_cap_mesh(
        wall,
        end_right,
        end_middle,
        bottom,
        end_top,
        SceneMeshPart::WallEndCap,
        false,
    ));
    if let Some(mesh) = wall_horizontal_mesh(wall, &outline, bottom, start_top, end_top, false) {
        meshes.push(mesh);
    }
    if let Some(mesh) = wall_horizontal_mesh(wall, &outline, bottom, start_top, end_top, true) {
        meshes.push(mesh);
    }
    (meshes, openings)
}

fn curved_wall_meshes(
    home: &Home,
    wall: &Wall,
    outline: &[Vec2],
    bottom: f32,
    start_top: f32,
    end_top: f32,
    openings: &[SceneWallOpening],
) -> Vec<SceneMesh> {
    let mut meshes = Vec::new();
    for left in [true, false] {
        let polygon = wall_side_polygon(outline, left);
        if let Some(mesh) = curved_wall_volume_mesh(
            home, wall, &polygon, bottom, start_top, end_top, openings, left, None,
        ) {
            meshes.push(mesh);
        }
    }
    let baseboard_bottom =
        resolve_level(home, wall.level_id.as_ref()).map_or(0.0, |level| level.elevation);
    for (left, baseboard) in [
        (true, wall.left_side_baseboard.as_ref()),
        (false, wall.right_side_baseboard.as_ref()),
    ] {
        if let Some(baseboard) = baseboard
            && baseboard.thickness.is_finite()
            && baseboard.thickness > 0.0
            && baseboard.height.is_finite()
            && baseboard.height > 0.0
        {
            let polygon = wall_baseboard_polygon(home, wall, left);
            if let Some(mesh) = curved_wall_volume_mesh(
                home,
                wall,
                &polygon,
                baseboard_bottom,
                baseboard_bottom + baseboard.height,
                baseboard_bottom + baseboard.height,
                openings,
                left,
                Some(baseboard),
            ) {
                meshes.push(mesh);
            }
        }
    }
    meshes
}

fn wall_side_polygon(outline: &[Vec2], left: bool) -> Vec<Vec2> {
    let mut points = outline.to_vec();
    let half = points.len() / 2;
    if left {
        for index in half..points.len() {
            points[index] = (points[index] + points[points.len() - index - 1]) * 0.5;
        }
    } else {
        for index in 0..half {
            points[index] = (points[index] + points[points.len() - index - 1]) * 0.5;
        }
    }
    points
}

#[allow(clippy::too_many_arguments)]
fn curved_wall_volume_mesh(
    home: &Home,
    wall: &Wall,
    polygon: &[Vec2],
    bottom: f32,
    start_top: f32,
    end_top: f32,
    openings: &[SceneWallOpening],
    left: bool,
    baseboard: Option<&Baseboard>,
) -> Option<SceneMesh> {
    let side_polygon = geo_polygon(polygon)?;
    let side_area = MultiPolygon(vec![side_polygon]);
    let maximum_top = start_top.max(end_top);
    let mut breaks = vec![bottom, maximum_top];
    for opening in openings {
        let start = opening.bottom_elevation_cm.max(bottom);
        let end = opening.top_elevation_cm.min(maximum_top);
        if end <= start + GEOMETRY_EPSILON {
            continue;
        }
        breaks.extend([start, end]);
        let mut elevation = start + 0.5;
        while elevation < end - GEOMETRY_EPSILON {
            breaks.push(elevation);
            elevation += 0.5;
        }
    }
    breaks.sort_by(f32::total_cmp);
    breaks.dedup_by(|left, right| (*left - *right).abs() <= GEOMETRY_EPSILON);
    let mut solids = Vec::<(f32, f32, MultiPolygon<f64>)>::new();
    for band in breaks.windows(2) {
        let band_bottom = band[0];
        let band_top = band[1];
        if band_top <= band_bottom + GEOMETRY_EPSILON {
            continue;
        }
        let middle = (band_bottom + band_top) * 0.5;
        let mut cut = MultiPolygon(Vec::new());
        for opening in openings {
            if middle <= opening.bottom_elevation_cm
                || middle >= opening.top_elevation_cm
                || middle >= maximum_top
            {
                continue;
            }
            if let Some(piece) = find_furniture(&home.furniture, &opening.furniture_id) {
                let extra_depth = baseboard.map_or(0.0, |baseboard| baseboard.thickness * 2.0);
                for polygon in opening_plan_cuts(piece, wall, opening, middle, extra_depth) {
                    cut = cut.union(&MultiPolygon(vec![polygon]));
                }
            }
        }
        solids.push((band_bottom, band_top, side_area.difference(&cut)));
    }
    let mut builder = MeshBuilder::default();
    let reference = if left { polygon[0] } else { *polygon.last()? };
    for (band_bottom, band_top, solid) in &solids {
        append_curved_volume_sides(
            &mut builder,
            wall,
            solid,
            *band_bottom,
            *band_top,
            start_top,
            end_top,
            reference,
            left,
            baseboard.is_none(),
        );
    }
    if let Some((first_bottom, _, first)) = solids.first() {
        append_horizontal_area(&mut builder, first, *first_bottom, false);
    }
    for pairs in solids.windows(2) {
        let (_, boundary, below) = &pairs[0];
        let (_, _, above) = &pairs[1];
        append_horizontal_area(&mut builder, &below.difference(above), *boundary, true);
        append_horizontal_area(&mut builder, &above.difference(below), *boundary, false);
    }
    if (start_top - end_top).abs() <= GEOMETRY_EPSILON
        && let Some((_, top, solid)) = solids.last()
    {
        append_horizontal_area(&mut builder, solid, *top, true);
    }
    if builder.indices.is_empty() {
        return None;
    }
    let (part, material, suffix) = if let Some(baseboard) = baseboard {
        (
            if left {
                SceneMeshPart::WallLeftBaseboard
            } else {
                SceneMeshPart::WallRightBaseboard
            },
            baseboard_material(wall, baseboard, left),
            "baseboard",
        )
    } else {
        (
            if left {
                SceneMeshPart::WallLeftSide
            } else {
                SceneMeshPart::WallRightSide
            },
            wall_material(wall, left),
            "side",
        )
    };
    Some(SceneMesh {
        key: format!(
            "wall-curved-csg:{}:{}:{}",
            wall.id,
            suffix,
            if left { "left" } else { "right" }
        ),
        source_id: wall.id.clone(),
        level_id: wall.level_id.clone(),
        part,
        material,
        vertices: builder.vertices,
        indices: builder.indices,
    })
}

fn find_furniture<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in furniture {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = find_furniture(&piece.children, id) {
            return Some(found);
        }
    }
    None
}

fn opening_plan_cuts(
    piece: &HomePieceOfFurniture,
    wall: &Wall,
    opening: &SceneWallOpening,
    elevation: f32,
    extra_depth: f32,
) -> Vec<Polygon<f64>> {
    let piece_height = opening.piece_height_cm;
    if piece_height <= GEOMETRY_EPSILON {
        return Vec::new();
    }
    let normalized_y = 1.0 - (elevation - opening.piece_bottom_elevation_cm) / piece_height;
    if !(0.0..=1.0).contains(&normalized_y) {
        return Vec::new();
    }
    let cutout = match &piece.kind {
        FurnitureKind::DoorOrWindow(data) => data.cut_out_shape.as_deref(),
        _ => None,
    };
    let intervals = cutout.map_or_else(
        || vec![(0.0, 1.0)],
        |shape| opening_scanline_intervals(piece, shape, normalized_y),
    );
    let width = piece.width.max(GEOMETRY_EPSILON);
    let both_sides_extra = match &piece.kind {
        FurnitureKind::DoorOrWindow(data) if data.wall_cut_out_on_both_sides => {
            wall.thickness * 4.0
        }
        _ => 0.0,
    };
    let depth = piece.depth_in_plan.unwrap_or(piece.depth) + extra_depth + both_sides_extra;
    let (sin, cos) = piece.angle.sin_cos();
    let width_axis = Vec2::new(cos, sin);
    let depth_axis = Vec2::new(-sin, cos);
    intervals
        .into_iter()
        .filter_map(|(start, end)| {
            let map_x = |value: f32| {
                let value = if piece.model_mirrored {
                    1.0 - value
                } else {
                    value
                };
                Vec2::new(piece.x, piece.y) + width_axis * ((value - 0.5) * width)
            };
            let start = map_x(start);
            let end = map_x(end);
            let half_depth = depth * 0.5;
            geo_polygon(&[
                start - depth_axis * half_depth,
                end - depth_axis * half_depth,
                end + depth_axis * half_depth,
                start + depth_axis * half_depth,
            ])
        })
        .collect()
}

fn opening_scanline_intervals(
    piece: &HomePieceOfFurniture,
    shape: &str,
    normalized_y: f32,
) -> Vec<(f32, f32)> {
    let mut normalized = piece.clone();
    normalized.x = 0.5;
    normalized.y = 0.5;
    normalized.width = 1.0;
    normalized.depth = 1.0;
    normalized.width_in_plan = None;
    normalized.depth_in_plan = None;
    normalized.angle = 0.0;
    normalized.model_mirrored = false;
    let Some(area) = staircase_cutout_polygons(&normalized, shape) else {
        return Vec::new();
    };
    let epsilon = 1.0e-4;
    let strip = MultiPolygon(vec![rectangle_polygon_2d(
        Vec2::new(-1.0, normalized_y - epsilon),
        Vec2::new(2.0, normalized_y + epsilon),
    )]);
    let intersection = area.intersection(&strip);
    let mut intervals = intersection
        .0
        .iter()
        .filter_map(|polygon| {
            let bounds = polygon.bounding_rect()?;
            Some((
                bounds.min().x.clamp(0.0, 1.0) as f32,
                bounds.max().x.clamp(0.0, 1.0) as f32,
            ))
        })
        .filter(|(start, end)| *end > *start + GEOMETRY_EPSILON)
        .collect::<Vec<_>>();
    intervals.sort_by(|left, right| left.0.total_cmp(&right.0));
    intervals
}

fn opening_svg_front_area(piece: &HomePieceOfFurniture, shape: &str) -> Option<MultiPolygon<f64>> {
    let mut normalized = piece.clone();
    normalized.x = 0.5;
    normalized.y = 0.5;
    normalized.width = 1.0;
    normalized.depth = 1.0;
    normalized.width_in_plan = None;
    normalized.depth_in_plan = None;
    normalized.angle = 0.0;
    normalized.model_mirrored = false;
    let area = staircase_cutout_polygons(&normalized, shape)?;
    Some(MultiPolygon(
        area.0
            .iter()
            .map(|polygon| {
                let transform = |ring: &LineString<f64>| {
                    LineString::new(
                        ring.0
                            .iter()
                            .map(|coordinate| Coord {
                                x: coordinate.x - 0.5,
                                y: 0.5 - coordinate.y,
                            })
                            .collect(),
                    )
                };
                Polygon::new(
                    transform(polygon.exterior()),
                    polygon.interiors().iter().map(transform).collect(),
                )
            })
            .collect(),
    ))
}

fn rectangle_polygon_2d(minimum: Vec2, maximum: Vec2) -> Polygon<f64> {
    geo_polygon(&[
        minimum,
        Vec2::new(minimum.x, maximum.y),
        maximum,
        Vec2::new(maximum.x, minimum.y),
    ])
    .expect("rectangle is valid")
}

#[allow(clippy::too_many_arguments)]
fn append_curved_volume_sides(
    builder: &mut MeshBuilder,
    wall: &Wall,
    area: &MultiPolygon<f64>,
    bottom: f32,
    top: f32,
    start_top: f32,
    end_top: f32,
    reference: Vec2,
    left: bool,
    skip_centerline: bool,
) {
    for polygon in &area.0 {
        for ring in polygon_rings(polygon) {
            let counter_clockwise = signed_area(&ring) > 0.0;
            for (start, end) in edges(&ring) {
                if skip_centerline
                    && point_on_wall_centerline(wall, start)
                    && point_on_wall_centerline(wall, end)
                {
                    continue;
                }
                let start_ceiling = wall_top_at_plan_point(wall, start, start_top, end_top);
                let end_ceiling = wall_top_at_plan_point(wall, end, start_top, end_top);
                let start_top = top.min(start_ceiling);
                let end_top = top.min(end_ceiling);
                if start_top <= bottom + GEOMETRY_EPSILON && end_top <= bottom + GEOMETRY_EPSILON {
                    continue;
                }
                let edge = end - start;
                let outward = if counter_clockwise {
                    Vec3::new(edge.y, 0.0, -edge.x)
                } else {
                    Vec3::new(-edge.y, 0.0, edge.x)
                };
                builder.quad_facing(
                    [
                        Vec3::new(start.x, bottom, start.y),
                        Vec3::new(end.x, bottom, end.y),
                        Vec3::new(end.x, end_top, end.y),
                        Vec3::new(start.x, start_top, start.y),
                    ],
                    [
                        Vec2::new(wall_texture_u(wall, start, reference, left), bottom),
                        Vec2::new(wall_texture_u(wall, end, reference, left), bottom),
                        Vec2::new(wall_texture_u(wall, end, reference, left), end_top),
                        Vec2::new(wall_texture_u(wall, start, reference, left), start_top),
                    ],
                    outward,
                );
            }
        }
    }
}

fn append_horizontal_area(
    builder: &mut MeshBuilder,
    area: &MultiPolygon<f64>,
    elevation: f32,
    upward: bool,
) {
    for polygon in &area.0 {
        let rings = polygon_rings(polygon);
        let Some((vertices, indices)) = triangulate_room_polygon(&rings, &|_| elevation, upward)
        else {
            continue;
        };
        let offset = builder.vertices.len() as u32;
        builder.vertices.extend(vertices);
        builder
            .indices
            .extend(indices.into_iter().map(|index| index + offset));
    }
}

fn point_on_wall_centerline(wall: &Wall, point: Vec2) -> bool {
    if let Some(extent) = wall.arc_extent.filter(|extent| extent.abs() > f32::EPSILON) {
        let center = arc_circle_center(wall, extent);
        let radius = center.distance(Vec2::new(wall.x_start, wall.y_start));
        (center.distance(point) - radius).abs() <= 0.05
    } else {
        let start = Vec2::new(wall.x_start, wall.y_start);
        let end = Vec2::new(wall.x_end, wall.y_end);
        point_line_distance_squared(point, start, end, Vec2::ONE) <= 0.0025
    }
}

fn wall_top_at_plan_point(wall: &Wall, point: Vec2, start_top: f32, end_top: f32) -> f32 {
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let length = direction.length();
    let distance = if length > GEOMETRY_EPSILON {
        (point - Vec2::new(wall.x_start, wall.y_start)).dot(direction / length)
    } else {
        0.0
    };
    wall_top_at(distance, length, start_top, end_top)
}

fn wall_baseboard_mesh(
    home: &Home,
    wall: &Wall,
    baseboard: &Baseboard,
    left: bool,
    bottom: f32,
    openings: &[SceneWallOpening],
) -> Option<SceneMesh> {
    if !baseboard.thickness.is_finite()
        || baseboard.thickness <= 0.0
        || !baseboard.height.is_finite()
        || baseboard.height <= 0.0
    {
        return None;
    }
    let polygon = wall_baseboard_polygon(home, wall, left);
    if polygon.len() < 4 {
        return None;
    }
    let top = bottom + baseboard.height;
    let mut builder = MeshBuilder::default();
    if polygon.len() == 4
        && wall
            .arc_extent
            .is_none_or(|extent| extent.abs() <= f32::EPSILON)
    {
        let (outer_start, outer_end, inner_end, inner_start) = if left {
            (polygon[0], polygon[1], polygon[2], polygon[3])
        } else {
            (polygon[3], polygon[2], polygon[1], polygon[0])
        };
        let length = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start).length();
        if length <= GEOMETRY_EPSILON {
            return None;
        }
        let mut breaks = vec![0.0, length];
        for opening in openings {
            if opening.top_elevation_cm > bottom + GEOMETRY_EPSILON
                && opening.bottom_elevation_cm < top - GEOMETRY_EPSILON
            {
                breaks.extend([
                    opening.start_distance_cm.clamp(0.0, length),
                    opening.end_distance_cm.clamp(0.0, length),
                ]);
            }
        }
        breaks.sort_by(f32::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() <= GEOMETRY_EPSILON);
        for distances in breaks.windows(2) {
            let start_distance = distances[0];
            let end_distance = distances[1];
            if end_distance <= start_distance + GEOMETRY_EPSILON {
                continue;
            }
            let middle = (start_distance + end_distance) * 0.5;
            let mut cuts = openings
                .iter()
                .filter(|opening| {
                    opening.start_distance_cm < middle && opening.end_distance_cm > middle
                })
                .map(|opening| {
                    (
                        opening.bottom_elevation_cm.max(bottom),
                        opening.top_elevation_cm.min(top),
                    )
                })
                .filter(|(start, end)| end > start)
                .collect::<Vec<_>>();
            cuts.sort_by(|left, right| left.0.total_cmp(&right.0));
            let cuts = merge_intervals(&cuts);
            for (cell_bottom, cell_top) in complement_intervals(bottom, top, &cuts) {
                let start_fraction = start_distance / length;
                let end_fraction = end_distance / length;
                append_baseboard_cell(
                    &mut builder,
                    outer_start.lerp(outer_end, start_fraction),
                    outer_start.lerp(outer_end, end_fraction),
                    inner_start.lerp(inner_end, start_fraction),
                    inner_start.lerp(inner_end, end_fraction),
                    start_distance,
                    end_distance,
                    cell_bottom,
                    cell_top,
                );
            }
        }
    } else {
        append_polygon_prism(&mut builder, &polygon, bottom, top);
    }
    if builder.indices.is_empty() {
        return None;
    }
    Some(SceneMesh {
        key: format!(
            "wall-baseboard-mesh:{}:{}",
            wall.id,
            if left { "left" } else { "right" }
        ),
        source_id: wall.id.clone(),
        level_id: wall.level_id.clone(),
        part: if left {
            SceneMeshPart::WallLeftBaseboard
        } else {
            SceneMeshPart::WallRightBaseboard
        },
        material: baseboard_material(wall, baseboard, left),
        vertices: builder.vertices,
        indices: builder.indices,
    })
}

fn wall_baseboard_polygon(home: &Home, wall: &Wall, left: bool) -> Vec<Vec2> {
    let mut including = wall_polygon_with_baseboards(home, wall, true);
    let ordinary = wall_polygon(home, wall);
    if including.len() != ordinary.len() || including.len() < 4 {
        return Vec::new();
    }
    let half = including.len() / 2;
    if left {
        for index in half..including.len() {
            including[index] = ordinary[ordinary.len() - index - 1];
        }
    } else {
        for index in 0..half {
            including[index] = ordinary[ordinary.len() - index - 1];
        }
    }
    including
}

fn complement_intervals(minimum: f32, maximum: f32, cuts: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut output = Vec::new();
    let mut cursor = minimum;
    for &(start, end) in cuts {
        if start > cursor + GEOMETRY_EPSILON {
            output.push((cursor, start.min(maximum)));
        }
        cursor = cursor.max(end);
    }
    if cursor < maximum - GEOMETRY_EPSILON {
        output.push((cursor, maximum));
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn append_baseboard_cell(
    builder: &mut MeshBuilder,
    outer_start: Vec2,
    outer_end: Vec2,
    inner_start: Vec2,
    inner_end: Vec2,
    start_u: f32,
    end_u: f32,
    bottom: f32,
    top: f32,
) {
    let outer_edge = outer_end - outer_start;
    let outward = Vec3::new(outer_edge.y, 0.0, -outer_edge.x);
    builder.quad_facing(
        [
            Vec3::new(outer_start.x, bottom, outer_start.y),
            Vec3::new(outer_end.x, bottom, outer_end.y),
            Vec3::new(outer_end.x, top, outer_end.y),
            Vec3::new(outer_start.x, top, outer_start.y),
        ],
        [
            Vec2::new(start_u, bottom),
            Vec2::new(end_u, bottom),
            Vec2::new(end_u, top),
            Vec2::new(start_u, top),
        ],
        outward,
    );
    builder.quad_facing(
        [
            Vec3::new(inner_end.x, bottom, inner_end.y),
            Vec3::new(inner_start.x, bottom, inner_start.y),
            Vec3::new(inner_start.x, top, inner_start.y),
            Vec3::new(inner_end.x, top, inner_end.y),
        ],
        [
            Vec2::new(end_u, bottom),
            Vec2::new(start_u, bottom),
            Vec2::new(start_u, top),
            Vec2::new(end_u, top),
        ],
        -outward,
    );
    let thickness = outer_start.distance(inner_start);
    builder.quad_facing(
        [
            Vec3::new(inner_start.x, bottom, inner_start.y),
            Vec3::new(outer_start.x, bottom, outer_start.y),
            Vec3::new(outer_start.x, top, outer_start.y),
            Vec3::new(inner_start.x, top, inner_start.y),
        ],
        [
            Vec2::new(0.0, bottom),
            Vec2::new(thickness, bottom),
            Vec2::new(thickness, top),
            Vec2::new(0.0, top),
        ],
        Vec3::new(-outer_edge.x, 0.0, -outer_edge.y),
    );
    builder.quad_facing(
        [
            Vec3::new(outer_end.x, bottom, outer_end.y),
            Vec3::new(inner_end.x, bottom, inner_end.y),
            Vec3::new(inner_end.x, top, inner_end.y),
            Vec3::new(outer_end.x, top, outer_end.y),
        ],
        [
            Vec2::new(0.0, bottom),
            Vec2::new(thickness, bottom),
            Vec2::new(thickness, top),
            Vec2::new(0.0, top),
        ],
        Vec3::new(outer_edge.x, 0.0, outer_edge.y),
    );
    builder.quad_facing(
        [
            Vec3::new(inner_start.x, top, inner_start.y),
            Vec3::new(outer_start.x, top, outer_start.y),
            Vec3::new(outer_end.x, top, outer_end.y),
            Vec3::new(inner_end.x, top, inner_end.y),
        ],
        [
            Vec2::new(start_u, 0.0),
            Vec2::new(start_u, thickness),
            Vec2::new(end_u, thickness),
            Vec2::new(end_u, 0.0),
        ],
        Vec3::Y,
    );
    builder.quad_facing(
        [
            Vec3::new(outer_start.x, bottom, outer_start.y),
            Vec3::new(inner_start.x, bottom, inner_start.y),
            Vec3::new(inner_end.x, bottom, inner_end.y),
            Vec3::new(outer_end.x, bottom, outer_end.y),
        ],
        [
            Vec2::new(start_u, 0.0),
            Vec2::new(start_u, thickness),
            Vec2::new(end_u, thickness),
            Vec2::new(end_u, 0.0),
        ],
        Vec3::NEG_Y,
    );
}

fn append_polygon_prism(builder: &mut MeshBuilder, polygon: &[Vec2], bottom: f32, top: f32) {
    let counter_clockwise = signed_area(polygon) > 0.0;
    for (start, end) in edges(polygon) {
        let edge = end - start;
        let outward = if counter_clockwise {
            Vec3::new(edge.y, 0.0, -edge.x)
        } else {
            Vec3::new(-edge.y, 0.0, edge.x)
        };
        builder.quad_facing(
            [
                Vec3::new(start.x, bottom, start.y),
                Vec3::new(end.x, bottom, end.y),
                Vec3::new(end.x, top, end.y),
                Vec3::new(start.x, top, start.y),
            ],
            [
                Vec2::new(0.0, bottom),
                Vec2::new(start.distance(end), bottom),
                Vec2::new(start.distance(end), top),
                Vec2::new(0.0, top),
            ],
            outward,
        );
    }
    for (elevation, upward) in [(bottom, false), (top, true)] {
        let positions = polygon
            .iter()
            .map(|point| Vec3::new(point.x, elevation, point.y))
            .collect::<Vec<_>>();
        if let Some((vertices, indices)) = triangulate_indexed(&positions, polygon, upward) {
            let offset = builder.vertices.len() as u32;
            builder.vertices.extend(vertices);
            builder
                .indices
                .extend(indices.into_iter().map(|index| index + offset));
        }
    }
}

fn wall_opening_reveal_meshes(
    wall: &Wall,
    opening: &SceneWallOpening,
    wall_bottom: f32,
    start_top: f32,
    end_top: f32,
    wall_length: f32,
) -> [SceneMesh; 2] {
    let start = Vec2::new(wall.x_start, wall.y_start);
    let tangent = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start) / wall_length;
    let left_normal = Vec2::new(tangent.y, -tangent.x);
    let start_center = start + tangent * opening.start_distance_cm;
    let end_center = start + tangent * opening.end_distance_cm;
    let start_wall_top = wall_top_at(opening.start_distance_cm, wall_length, start_top, end_top);
    let end_wall_top = wall_top_at(opening.end_distance_cm, wall_length, start_top, end_top);

    [true, false].map(|left| {
        let side_offset = left_normal * wall.thickness / 2.0 * if left { 1.0 } else { -1.0 };
        let start_outer = start_center + side_offset;
        let end_outer = end_center + side_offset;
        let bottom = opening.bottom_elevation_cm.max(wall_bottom);
        let start_opening_top = opening.top_elevation_cm.min(start_wall_top);
        let end_opening_top = opening.top_elevation_cm.min(end_wall_top);
        let mut builder = MeshBuilder::default();

        builder.quad_facing(
            [
                Vec3::new(start_outer.x, bottom, start_outer.y),
                Vec3::new(start_center.x, bottom, start_center.y),
                Vec3::new(start_center.x, start_opening_top, start_center.y),
                Vec3::new(start_outer.x, start_opening_top, start_outer.y),
            ],
            [
                Vec2::new(0.0, bottom),
                Vec2::new(wall.thickness / 2.0, bottom),
                Vec2::new(wall.thickness / 2.0, start_opening_top),
                Vec2::new(0.0, start_opening_top),
            ],
            Vec3::new(tangent.x, 0.0, tangent.y),
        );
        builder.quad_facing(
            [
                Vec3::new(end_center.x, bottom, end_center.y),
                Vec3::new(end_outer.x, bottom, end_outer.y),
                Vec3::new(end_outer.x, end_opening_top, end_outer.y),
                Vec3::new(end_center.x, end_opening_top, end_center.y),
            ],
            [
                Vec2::new(0.0, bottom),
                Vec2::new(wall.thickness / 2.0, bottom),
                Vec2::new(wall.thickness / 2.0, end_opening_top),
                Vec2::new(0.0, end_opening_top),
            ],
            Vec3::new(-tangent.x, 0.0, -tangent.y),
        );
        builder.quad_facing(
            [
                Vec3::new(start_outer.x, start_opening_top, start_outer.y),
                Vec3::new(end_outer.x, end_opening_top, end_outer.y),
                Vec3::new(end_center.x, end_opening_top, end_center.y),
                Vec3::new(start_center.x, start_opening_top, start_center.y),
            ],
            [
                Vec2::new(opening.start_distance_cm, 0.0),
                Vec2::new(opening.end_distance_cm, 0.0),
                Vec2::new(opening.end_distance_cm, wall.thickness / 2.0),
                Vec2::new(opening.start_distance_cm, wall.thickness / 2.0),
            ],
            Vec3::NEG_Y,
        );
        if bottom > wall_bottom + GEOMETRY_EPSILON {
            builder.quad_facing(
                [
                    Vec3::new(start_outer.x, bottom, start_outer.y),
                    Vec3::new(start_center.x, bottom, start_center.y),
                    Vec3::new(end_center.x, bottom, end_center.y),
                    Vec3::new(end_outer.x, bottom, end_outer.y),
                ],
                [
                    Vec2::new(opening.start_distance_cm, 0.0),
                    Vec2::new(opening.start_distance_cm, wall.thickness / 2.0),
                    Vec2::new(opening.end_distance_cm, wall.thickness / 2.0),
                    Vec2::new(opening.end_distance_cm, 0.0),
                ],
                Vec3::Y,
            );
        }
        SceneMesh {
            key: format!(
                "wall-opening-mesh:{}:{}:{}",
                wall.id,
                opening.furniture_id,
                if left { "left" } else { "right" }
            ),
            source_id: wall.id.clone(),
            level_id: wall.level_id.clone(),
            part: SceneMeshPart::WallOpeningReveal,
            material: wall_material(wall, left),
            vertices: builder.vertices,
            indices: builder.indices,
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn wall_side_mesh(
    wall: &Wall,
    side: &[Vec2],
    bottom: f32,
    start_top: f32,
    end_top: f32,
    wall_length: f32,
    openings: &[SceneWallOpening],
    left: bool,
) -> Option<SceneMesh> {
    if side.len() < 2 || wall_length <= GEOMETRY_EPSILON {
        return None;
    }
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let tangent = direction / wall_length;
    let mut builder = MeshBuilder::default();

    let side = split_side_at_openings(wall, side, tangent, openings);
    let texture_reference = side[0];
    for pair in side.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let start_distance = (a - Vec2::new(wall.x_start, wall.y_start)).dot(tangent);
        let end_distance = (b - Vec2::new(wall.x_start, wall.y_start)).dot(tangent);
        // The side has already been split at every opening boundary, so a
        // segment is either entirely inside an opening or entirely outside it.
        // Deciding that with the segment's own endpoints is not safe: the two
        // wall sides start at opposite mitre offsets, so projecting the split
        // points back onto the wall reproduces an opening boundary with a tiny
        // floating point drift. A boundary that lands a fraction of a
        // micrometre past the opening start makes the segment *before* the
        // opening look like it overlaps, and the opening's elevation band is
        // then cut across that whole segment - carving a slit through the wall
        // from the opening all the way to the previous one. Testing the
        // midpoint is exact for both sides.
        let middle_distance = (start_distance + end_distance) * 0.5;
        let mut cuts = openings
            .iter()
            .filter(|opening| {
                opening.start_distance_cm < middle_distance
                    && middle_distance < opening.end_distance_cm
            })
            .map(|opening| {
                (
                    opening.bottom_elevation_cm.max(bottom),
                    opening.top_elevation_cm,
                )
            })
            .collect::<Vec<_>>();
        cuts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
        let cuts = merge_intervals(&cuts);
        let a_top = wall_top_at(start_distance, wall_length, start_top, end_top);
        let b_top = wall_top_at(end_distance, wall_length, start_top, end_top);
        let mut cursor = bottom;
        for (cut_bottom, cut_top) in cuts {
            if cut_bottom > cursor + GEOMETRY_EPSILON {
                append_wall_side_quad(
                    &mut builder,
                    a,
                    b,
                    wall_texture_u(wall, a, texture_reference, left),
                    wall_texture_u(wall, b, texture_reference, left),
                    cursor,
                    cut_bottom.min(a_top),
                    cursor,
                    cut_bottom.min(b_top),
                    left,
                );
            }
            cursor = cursor.max(cut_top);
        }
        if cursor < a_top.max(b_top) - GEOMETRY_EPSILON {
            append_wall_side_quad(
                &mut builder,
                a,
                b,
                wall_texture_u(wall, a, texture_reference, left),
                wall_texture_u(wall, b, texture_reference, left),
                cursor.min(a_top),
                a_top,
                cursor.min(b_top),
                b_top,
                left,
            );
        }
    }
    if builder.indices.is_empty() {
        return None;
    }
    Some(SceneMesh {
        key: format!(
            "wall-mesh:{}:{}",
            wall.id,
            if left { "left" } else { "right" }
        ),
        source_id: wall.id.clone(),
        level_id: wall.level_id.clone(),
        part: if left {
            SceneMeshPart::WallLeftSide
        } else {
            SceneMeshPart::WallRightSide
        },
        material: wall_material(wall, left),
        vertices: builder.vertices,
        indices: builder.indices,
    })
}

fn wall_texture_u(wall: &Wall, point: Vec2, reference: Vec2, left: bool) -> f32 {
    let mut coordinate = if let Some(extent) = wall.arc_extent.filter(|extent| extent.abs() > 0.0) {
        let center = arc_circle_center(wall, extent);
        let radius = center.distance(Vec2::new(wall.x_start, wall.y_start));
        let reference_angle = (reference.y - center.y).atan2(reference.x - center.x);
        let point_angle = (point.y - center.y).atan2(point.x - center.x);
        (adjust_angle(point_angle, reference_angle, extent) - reference_angle) * radius
    } else {
        point.distance(reference)
    };
    if left
        && wall
            .left_side_texture
            .as_ref()
            .is_some_and(|texture| texture.left_to_right_oriented)
    {
        coordinate = -coordinate;
    }
    coordinate
}

fn adjust_angle(mut point_angle: f32, reference_angle: f32, extent: f32) -> f32 {
    if extent > 0.0 {
        if (reference_angle > 0.0 && (point_angle < 0.0 || point_angle < reference_angle))
            || (reference_angle < 0.0 && point_angle < reference_angle)
        {
            point_angle += 2.0 * std::f32::consts::PI;
        }
    } else if (reference_angle < 0.0 && (point_angle > 0.0 || reference_angle < point_angle))
        || (reference_angle > 0.0 && reference_angle < point_angle)
    {
        point_angle -= 2.0 * std::f32::consts::PI;
    }
    point_angle
}

fn split_side_at_openings(
    wall: &Wall,
    side: &[Vec2],
    tangent: Vec2,
    openings: &[SceneWallOpening],
) -> Vec<Vec2> {
    if openings.is_empty() {
        return side.to_vec();
    }
    let wall_start = Vec2::new(wall.x_start, wall.y_start);
    let mut split = Vec::with_capacity(side.len() + openings.len() * 2);
    for pair in side.windows(2) {
        let a = pair[0];
        let b = pair[1];
        split.push(a);
        let a_distance = (a - wall_start).dot(tangent);
        let b_distance = (b - wall_start).dot(tangent);
        let denominator = b_distance - a_distance;
        if denominator.abs() <= GEOMETRY_EPSILON {
            continue;
        }
        let mut distances = openings
            .iter()
            .flat_map(|opening| [opening.start_distance_cm, opening.end_distance_cm])
            .filter(|distance| {
                *distance > a_distance.min(b_distance) + GEOMETRY_EPSILON
                    && *distance < a_distance.max(b_distance) - GEOMETRY_EPSILON
            })
            .collect::<Vec<_>>();
        distances.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        distances.dedup_by(|a, b| (*a - *b).abs() <= GEOMETRY_EPSILON);
        if denominator < 0.0 {
            distances.reverse();
        }
        split.extend(
            distances
                .into_iter()
                .map(|distance| a.lerp(b, (distance - a_distance) / denominator)),
        );
    }
    if let Some(last) = side.last() {
        split.push(*last);
    }
    split
}

#[allow(clippy::too_many_arguments)]
fn append_wall_side_quad(
    builder: &mut MeshBuilder,
    a: Vec2,
    b: Vec2,
    a_u: f32,
    b_u: f32,
    a_bottom: f32,
    a_top: f32,
    b_bottom: f32,
    b_top: f32,
    left: bool,
) {
    if a_top <= a_bottom + GEOMETRY_EPSILON && b_top <= b_bottom + GEOMETRY_EPSILON {
        return;
    }
    let edge = b - a;
    let outward = if left {
        Vec3::new(edge.y, 0.0, -edge.x)
    } else {
        Vec3::new(-edge.y, 0.0, edge.x)
    };
    builder.quad_facing(
        [
            Vec3::new(a.x, a_bottom, a.y),
            Vec3::new(b.x, b_bottom, b.y),
            Vec3::new(b.x, b_top, b.y),
            Vec3::new(a.x, a_top, a.y),
        ],
        [
            Vec2::new(a_u, a_bottom),
            Vec2::new(b_u, b_bottom),
            Vec2::new(b_u, b_top),
            Vec2::new(a_u, a_top),
        ],
        outward,
    );
}

fn wall_cap_mesh(
    wall: &Wall,
    first: Vec2,
    second: Vec2,
    bottom: f32,
    top: f32,
    part: SceneMeshPart,
    left_material: bool,
) -> SceneMesh {
    let mut builder = MeshBuilder::default();
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let desired = if part == SceneMeshPart::WallStartCap {
        Vec3::new(-direction.x, 0.0, -direction.y)
    } else {
        Vec3::new(direction.x, 0.0, direction.y)
    };
    builder.quad_facing(
        [
            Vec3::new(first.x, bottom, first.y),
            Vec3::new(second.x, bottom, second.y),
            Vec3::new(second.x, top, second.y),
            Vec3::new(first.x, top, first.y),
        ],
        [
            Vec2::new(0.0, bottom),
            Vec2::new(wall.thickness / 2.0, bottom),
            Vec2::new(wall.thickness / 2.0, top),
            Vec2::new(0.0, top),
        ],
        desired,
    );
    SceneMesh {
        key: format!(
            "wall-mesh:{}:{}:{}",
            wall.id,
            part as u8,
            if left_material { "left" } else { "right" }
        ),
        source_id: wall.id.clone(),
        level_id: wall.level_id.clone(),
        part,
        material: wall_material(wall, left_material),
        vertices: builder.vertices,
        indices: builder.indices,
    }
}

fn wall_horizontal_mesh(
    wall: &Wall,
    outline: &[Vec2],
    bottom: f32,
    start_top: f32,
    end_top: f32,
    top: bool,
) -> Option<SceneMesh> {
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let length = direction.length();
    let elevations = outline
        .iter()
        .map(|point| {
            if top {
                let distance = if length > GEOMETRY_EPSILON {
                    (*point - Vec2::new(wall.x_start, wall.y_start)).dot(direction / length)
                } else {
                    0.0
                };
                wall_top_at(distance, length, start_top, end_top)
            } else {
                bottom
            }
        })
        .collect::<Vec<_>>();
    let positions = outline
        .iter()
        .zip(elevations)
        .map(|(point, elevation)| Vec3::new(point.x, elevation, point.y))
        .collect::<Vec<_>>();
    let uvs = outline.to_vec();
    let (vertices, indices) = triangulate_indexed(&positions, &uvs, top)?;
    let part = if top {
        SceneMeshPart::WallTop
    } else {
        SceneMeshPart::WallBottom
    };
    Some(SceneMesh {
        key: format!("wall-mesh:{}:{}", wall.id, part as u8),
        source_id: wall.id.clone(),
        level_id: wall.level_id.clone(),
        part,
        material: SceneMaterial {
            slot: if top {
                SceneMaterialSlot::WallTop
            } else {
                SceneMaterialSlot::WallBottom
            },
            color: wall.top_color,
            texture_locator: None,
            shininess: 0.0,
        },
        vertices,
        indices,
    })
}

fn wall_material(wall: &Wall, left: bool) -> SceneMaterial {
    if left {
        SceneMaterial {
            slot: SceneMaterialSlot::WallLeft,
            color: wall.left_side_color,
            texture_locator: wall
                .left_side_texture
                .as_ref()
                .map(|texture| texture.image.0.clone()),
            shininess: wall.left_side_shininess,
        }
    } else {
        SceneMaterial {
            slot: SceneMaterialSlot::WallRight,
            color: wall.right_side_color,
            texture_locator: wall
                .right_side_texture
                .as_ref()
                .map(|texture| texture.image.0.clone()),
            shininess: wall.right_side_shininess,
        }
    }
}

fn baseboard_material(wall: &Wall, baseboard: &Baseboard, left: bool) -> SceneMaterial {
    let inherited_texture = if left {
        wall.left_side_texture.as_ref()
    } else {
        wall.right_side_texture.as_ref()
    };
    let inherited_color = if left {
        wall.left_side_color
    } else {
        wall.right_side_color
    };
    let texture = baseboard.texture.as_ref().or_else(|| {
        (baseboard.color.is_none() && baseboard.texture.is_none())
            .then_some(inherited_texture)
            .flatten()
    });
    SceneMaterial {
        slot: if left {
            SceneMaterialSlot::WallLeft
        } else {
            SceneMaterialSlot::WallRight
        },
        color: baseboard.color.or_else(|| {
            (baseboard.color.is_none() && baseboard.texture.is_none())
                .then_some(inherited_color)
                .flatten()
        }),
        texture_locator: texture.map(|texture| texture.image.0.clone()),
        shininess: if left {
            wall.left_side_shininess
        } else {
            wall.right_side_shininess
        },
    }
}

fn collect_wall_openings(
    home: &Home,
    wall: &Wall,
    outline: &[Vec2],
    wall_bottom: f32,
    start_top: f32,
    end_top: f32,
) -> Vec<SceneWallOpening> {
    let start = Vec2::new(wall.x_start, wall.y_start);
    let direction = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    let length = direction.length();
    if length <= GEOMETRY_EPSILON {
        return Vec::new();
    }
    let tangent = direction / length;
    let max_top = start_top.max(end_top);
    let half = outline.len() / 2;
    let left_path = outline[..half].to_vec();
    let mut right_path = outline[half..].to_vec();
    right_path.reverse();
    let center_path = left_path
        .iter()
        .zip(&right_path)
        .map(|(left, right)| (*left + *right) * 0.5)
        .collect::<Vec<_>>();
    let mut pieces = Vec::new();
    collect_visible_doors(&home.furniture, true, &mut pieces);
    let mut openings = Vec::new();
    for piece in pieces {
        let FurnitureKind::DoorOrWindow(data) = &piece.kind else {
            continue;
        };
        let piece_points = furniture_plan_points(piece);
        if !convex_polygons_intersect(outline, &piece_points) {
            continue;
        }
        let piece_level_elevation =
            resolve_level(home, piece.level_id.as_ref()).map_or(0.0, |level| level.elevation);
        let piece_bottom = piece_level_elevation + piece.elevation;
        let piece_top = piece_bottom + piece.height;
        if piece_top <= wall_bottom || piece_bottom >= max_top {
            continue;
        }
        let mut start_distance = f32::INFINITY;
        let mut end_distance = f32::NEG_INFINITY;
        // Java intersects the piece with the wall's own shape and subtracts
        // that intersection, so a piece only cuts the part of the wall it
        // actually overlaps. Projecting the piece's whole footprint instead
        // makes a door that merely reaches a corner carve a full height slot
        // out of the neighbouring wall it is not mounted in, and widens the
        // cut of any piece that sits at an angle to its wall.
        let overlap = geo_polygon(outline)
            .zip(geo_polygon(&piece_points))
            .map(|(wall_area, piece_area)| {
                MultiPolygon(vec![wall_area]).intersection(&MultiPolygon(vec![piece_area]))
            })
            .unwrap_or_else(|| MultiPolygon(Vec::new()));
        for polygon in &overlap {
            for coordinate in polygon.exterior().coords() {
                let point = Vec2::new(coordinate.x as f32, coordinate.y as f32);
                let projection = (point - start).dot(tangent);
                start_distance = start_distance.min(projection);
                end_distance = end_distance.max(projection);
            }
        }
        start_distance = start_distance.clamp(0.0, length);
        end_distance = end_distance.clamp(0.0, length);
        if end_distance <= start_distance + GEOMETRY_EPSILON {
            continue;
        }
        openings.push(SceneWallOpening {
            key: format!("wall-opening:{}:{}", wall.id, piece.id),
            wall_id: wall.id.clone(),
            furniture_id: piece.id.clone(),
            level_id: wall.level_id.clone(),
            start_distance_cm: start_distance,
            end_distance_cm: end_distance,
            bottom_elevation_cm: piece_bottom.max(wall_bottom),
            top_elevation_cm: piece_top.min(max_top),
            wall_cut_out_on_both_sides: data.wall_cut_out_on_both_sides,
            wall_thickness_ratio: data.wall_thickness,
            wall_distance_ratio: data.wall_distance,
            wall_width_ratio: data.wall_width,
            wall_left_ratio: data.wall_left,
            wall_height_ratio: data.wall_height,
            wall_top_ratio: data.wall_top,
            cut_out_shape: data.cut_out_shape.clone(),
            footprint_cm: piece_points.to_vec(),
            piece_center_cm: Vec2::new(piece.x, piece.y),
            piece_width_cm: piece.width,
            piece_bottom_elevation_cm: piece_bottom,
            piece_height_cm: piece.height,
            piece_angle_radians: piece.angle,
            piece_mirrored: piece.model_mirrored,
            left_side_path_cm: left_path.clone(),
            right_side_path_cm: right_path.clone(),
            center_path_cm: center_path.clone(),
            left_material: wall_material(wall, true),
            right_material: wall_material(wall, false),
            cut_applied_to_mesh: false,
        });
    }
    openings.sort_by(|a, b| {
        a.start_distance_cm
            .partial_cmp(&b.start_distance_cm)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.furniture_id.as_str().cmp(b.furniture_id.as_str()))
    });
    openings
}

fn collect_visible_doors<'a>(
    furniture: &'a [HomePieceOfFurniture],
    ancestors_visible: bool,
    output: &mut Vec<&'a HomePieceOfFurniture>,
) {
    for piece in furniture {
        let visible = ancestors_visible && piece.visible;
        if matches!(piece.kind, FurnitureKind::Group) {
            collect_visible_doors(&piece.children, visible, output);
        } else if visible && matches!(piece.kind, FurnitureKind::DoorOrWindow(_)) {
            output.push(piece);
        }
    }
}

pub(crate) fn furniture_plan_points(piece: &HomePieceOfFurniture) -> [Vec2; 4] {
    let half_width = piece.width_in_plan.unwrap_or(piece.width) / 2.0;
    let half_depth = piece.depth_in_plan.unwrap_or(piece.depth) / 2.0;
    let (sin, cos) = piece.angle.sin_cos();
    let transform =
        |x: f32, y: f32| Vec2::new(piece.x + x * cos - y * sin, piece.y + x * sin + y * cos);
    [
        transform(-half_width, -half_depth),
        transform(half_width, -half_depth),
        transform(half_width, half_depth),
        transform(-half_width, half_depth),
    ]
}

fn convex_polygons_intersect(a: &[Vec2], b: &[Vec2]) -> bool {
    fn separated(a: &[Vec2], b: &[Vec2]) -> bool {
        edges(a).any(|(start, end)| {
            let edge = end - start;
            let axis = Vec2::new(-edge.y, edge.x);
            let (a_min, a_max) = projection_bounds(a, axis);
            let (b_min, b_max) = projection_bounds(b, axis);
            a_max < b_min || b_max < a_min
        })
    }
    !separated(a, b) && !separated(b, a)
}

fn projection_bounds(points: &[Vec2], axis: Vec2) -> (f32, f32) {
    points
        .iter()
        .map(|point| point.dot(axis))
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), value| {
            (min.min(value), max.max(value))
        })
}

fn merge_intervals(intervals: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for &(start, end) in intervals {
        if let Some(last) = merged.last_mut()
            && start <= last.1 + GEOMETRY_EPSILON
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

fn room_height_at(home: &Home, room: &Room, point: Vec2) -> f32 {
    let level = resolve_level(home, room.level_id.as_ref());
    let elevation = level.map_or(0.0, |level| level.elevation);
    if let Some(height) = room.ceiling_height_override_cm() {
        return elevation + height;
    }
    let nominal = elevation + level.map_or(home.wall_height, |level| level.height);
    let last_level = match level {
        Some(level) => home.levels.last().is_some_and(|last| last.id == level.id),
        None => true,
    };
    if !last_level {
        return nominal;
    }
    let walls = home
        .walls
        .iter()
        .filter(|wall| wall_is_at_level(home, wall, level))
        .collect::<Vec<_>>();
    if walls.is_empty() {
        return nominal;
    }
    if room.ceiling_flat {
        return walls.iter().fold(f32::NEG_INFINITY, |height, wall| {
            let wall_level = resolve_level(home, wall.level_id.as_ref());
            let base = wall_level.map_or(0.0, |level| level.elevation);
            height
                .max(base + wall.height.unwrap_or(home.wall_height))
                .max(
                    base + wall
                        .height_at_end
                        .unwrap_or(wall.height.unwrap_or(home.wall_height)),
                )
        });
    }

    let mut closest: Option<(&Wall, usize, Vec<Vec2>, f32)> = None;
    for wall in walls {
        let outline = wall_polygon(home, wall);
        for (index, wall_point) in outline.iter().enumerate() {
            let distance = wall_point.distance_squared(point);
            if closest
                .as_ref()
                .is_none_or(|(_, _, _, smallest)| distance < *smallest)
            {
                closest = Some((wall, index, outline.clone(), distance));
            }
        }
    }
    let Some((wall, index, outline, _)) = closest else {
        return nominal;
    };
    let base = resolve_level(home, wall.level_id.as_ref()).map_or(0.0, |level| level.elevation);
    let start_height = wall.height.unwrap_or(home.wall_height);
    let end_height = wall.height_at_end.unwrap_or(start_height);
    if (start_height - end_height).abs() <= f32::EPSILON {
        return base + start_height;
    }
    let half = outline.len() / 2;
    if index == 0 || index + 1 == outline.len() {
        base + start_height
    } else if index == half || index + 1 == half {
        base + end_height
    } else {
        let center = arc_circle_center(wall, wall.arc_extent.unwrap_or_default());
        let start = Vec2::new(wall.x_start, wall.y_start) - center;
        let current = outline[index] - center;
        let denominator = start.length() * current.length();
        let cosine = if denominator > GEOMETRY_EPSILON {
            (start.dot(current) / denominator).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        let fraction = cosine.acos() / wall.arc_extent.unwrap_or(1.0).abs();
        base + start_height + (end_height - start_height) * fraction
    }
}

fn wall_is_at_level(home: &Home, wall: &Wall, room_level: Option<&Level>) -> bool {
    let wall_level = resolve_level(home, wall.level_id.as_ref());
    match (wall_level, room_level) {
        (None, None) => true,
        (Some(wall), Some(room)) => {
            wall.id == room.id
                || (wall.elevation == room.elevation && wall.elevation_index < room.elevation_index)
        }
        _ => false,
    }
}

pub(crate) fn wall_elevations(home: &Home, wall: &Wall) -> (f32, f32, f32) {
    let start_height = wall.height.unwrap_or(home.wall_height);
    let end_height = wall.height_at_end.unwrap_or(start_height);
    let Some(level) = resolve_level(home, wall.level_id.as_ref()) else {
        return (0.0, start_height, end_height);
    };
    let floor_thickness = if home
        .levels
        .first()
        .is_some_and(|first| first.elevation == level.elevation)
    {
        0.0
    } else {
        level.floor_thickness
    };
    let bottom = level.elevation
        - if floor_thickness > 0.0 {
            floor_thickness - 0.1
        } else {
            floor_thickness
        };
    let top_shift = if home.levels.last().is_some_and(|last| last.id != level.id) {
        0.1
    } else {
        0.0
    };
    (
        bottom,
        level.elevation + start_height + top_shift,
        level.elevation + end_height + top_shift,
    )
}

fn wall_top_at(distance: f32, length: f32, start: f32, end: f32) -> f32 {
    if length <= GEOMETRY_EPSILON {
        start
    } else {
        start + (end - start) * distance / length
    }
}

fn wall_polygon(home: &Home, wall: &Wall) -> Vec<Vec2> {
    wall_polygon_with_baseboards(home, wall, false)
}

pub(crate) fn wall_plan_polygon(home: &Home, wall: &Wall) -> Vec<Vec2> {
    wall_polygon(home, wall)
}

fn wall_polygon_with_baseboards(home: &Home, wall: &Wall, include_baseboards: bool) -> Vec<Vec2> {
    let mut points = unjoined_wall_polygon(wall, include_baseboards);
    if points.len() < 4 {
        return points;
    }
    let left_start = 0;
    let right_start = points.len() - 1;
    let left_end = points.len() / 2 - 1;
    let right_end = points.len() / 2;

    if let Some(joined) = wall
        .wall_at_start_id
        .as_ref()
        .and_then(|id| home.walls.iter().find(|candidate| &candidate.id == id))
    {
        let joined_points = unjoined_wall_polygon(joined, include_baseboards);
        if joined_points.len() >= 4 {
            let joined_left_start = 0;
            let joined_right_start = joined_points.len() - 1;
            let joined_left_end = joined_points.len() / 2 - 1;
            let joined_right_end = joined_points.len() / 2;
            let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                    || (joined.x_end == wall.x_start && joined.y_end == wall.y_start));
            let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                    || (joined.x_start == wall.x_start && joined.y_start == wall.y_start));
            let limit = 2.0 * wall.thickness.max(joined.thickness);
            if joined_at_end {
                points[left_start] = limited_line_intersection(
                    points[left_start],
                    points[left_start + 1],
                    joined_points[joined_left_end],
                    joined_points[joined_left_end - 1],
                    limit,
                );
                points[right_start] = limited_line_intersection(
                    points[right_start],
                    points[right_start - 1],
                    joined_points[joined_right_end],
                    joined_points[joined_right_end + 1],
                    limit,
                );
            } else if joined_at_start {
                points[left_start] = limited_line_intersection(
                    points[left_start],
                    points[left_start + 1],
                    joined_points[joined_right_start],
                    joined_points[joined_right_start - 1],
                    limit,
                );
                points[right_start] = limited_line_intersection(
                    points[right_start],
                    points[right_start - 1],
                    joined_points[joined_left_start],
                    joined_points[joined_left_start + 1],
                    limit,
                );
            }
        }
    }
    if let Some(joined) = wall
        .wall_at_end_id
        .as_ref()
        .and_then(|id| home.walls.iter().find(|candidate| &candidate.id == id))
    {
        let joined_points = unjoined_wall_polygon(joined, include_baseboards);
        if joined_points.len() >= 4 {
            let joined_left_start = 0;
            let joined_right_start = joined_points.len() - 1;
            let joined_left_end = joined_points.len() / 2 - 1;
            let joined_right_end = joined_points.len() / 2;
            let joined_at_start = joined.wall_at_start_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_end_id.as_ref() != Some(&wall.id)
                    || (joined.x_start == wall.x_end && joined.y_start == wall.y_end));
            let joined_at_end = joined.wall_at_end_id.as_ref() == Some(&wall.id)
                && (joined.wall_at_start_id.as_ref() != Some(&wall.id)
                    || (joined.x_end == wall.x_end && joined.y_end == wall.y_end));
            let limit = 2.0 * wall.thickness.max(joined.thickness);
            if joined_at_start {
                points[left_end] = limited_line_intersection(
                    points[left_end],
                    points[left_end - 1],
                    joined_points[joined_left_start],
                    joined_points[joined_left_start + 1],
                    limit,
                );
                points[right_end] = limited_line_intersection(
                    points[right_end],
                    points[right_end + 1],
                    joined_points[joined_right_start],
                    joined_points[joined_right_start - 1],
                    limit,
                );
            } else if joined_at_end {
                points[left_end] = limited_line_intersection(
                    points[left_end],
                    points[left_end - 1],
                    joined_points[joined_right_end],
                    joined_points[joined_right_end + 1],
                    limit,
                );
                points[right_end] = limited_line_intersection(
                    points[right_end],
                    points[right_end + 1],
                    joined_points[joined_left_end],
                    joined_points[joined_left_end - 1],
                    limit,
                );
            }
        }
    }
    points
}

fn limited_line_intersection(
    point1: Vec2,
    point2: Vec2,
    point3: Vec2,
    point4: Vec2,
    limit: f32,
) -> Vec2 {
    let alpha1 = (point2.y - point1.y) / (point2.x - point1.x);
    let alpha2 = (point4.y - point3.y) / (point4.x - point3.x);
    if alpha1 == alpha2 {
        return point1;
    }
    let (mut x, mut y) = (point1.x, point1.y);
    if alpha1.abs() > 4_000.0 {
        if alpha2.abs() < 4_000.0 {
            x = point1.x;
            let beta2 = point4.y - alpha2 * point4.x;
            y = alpha2 * x + beta2;
        }
    } else if alpha2.abs() > 4_000.0 {
        if alpha1.abs() < 4_000.0 {
            x = point3.x;
            let beta1 = point2.y - alpha1 * point2.x;
            y = alpha1 * x + beta1;
        }
    } else {
        let same_signum = alpha1.signum() == alpha2.signum();
        let slope_ratio = if alpha1.abs() > alpha2.abs() {
            alpha1 / alpha2
        } else {
            alpha2 / alpha1
        };
        if (alpha1 - alpha2).abs() > 1.0e-5 && (!same_signum || slope_ratio > 1.004) {
            let beta1 = point2.y - alpha1 * point2.x;
            let beta2 = point4.y - alpha2 * point4.x;
            x = (beta2 - beta1) / (alpha1 - alpha2);
            y = alpha1 * x + beta1;
        }
    }
    let intersection = Vec2::new(x, y);
    if intersection.distance_squared(point1) < limit * limit {
        intersection
    } else {
        point1
    }
}

fn unjoined_wall_polygon(wall: &Wall, include_baseboards: bool) -> Vec<Vec2> {
    let delta = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
    if let Some(extent) = wall.arc_extent.filter(|extent| extent.abs() > f32::EPSILON)
        && delta.length_squared() > 1.0e-10
    {
        return round_wall_polygon(wall, extent, include_baseboards);
    }
    let angle = delta.y.atan2(delta.x);
    let (sin, cos) = angle.sin_cos();
    let left_thickness = wall.thickness / 2.0
        + if include_baseboards {
            wall.left_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness)
        } else {
            0.0
        };
    let right_thickness = wall.thickness / 2.0
        + if include_baseboards {
            wall.right_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness)
        } else {
            0.0
        };
    let left_dx = sin * left_thickness;
    let left_dy = cos * left_thickness;
    let right_dx = sin * right_thickness;
    let right_dy = cos * right_thickness;
    vec![
        Vec2::new(wall.x_start + left_dx, wall.y_start - left_dy),
        Vec2::new(wall.x_end + left_dx, wall.y_end - left_dy),
        Vec2::new(wall.x_end - right_dx, wall.y_end + right_dy),
        Vec2::new(wall.x_start - right_dx, wall.y_start + right_dy),
    ]
}

fn round_wall_polygon(wall: &Wall, extent: f32, include_baseboards: bool) -> Vec<Vec2> {
    let center = arc_circle_center(wall, extent);
    let start_angle = (center.y - wall.y_start).atan2(center.x - wall.x_start)
        + 2.0 * (wall.y_start - wall.y_end).atan2(wall.x_end - wall.x_start);
    let radius = center.distance(Vec2::new(wall.x_start, wall.y_start));
    let mut outer_radius = radius + wall.thickness / 2.0;
    let mut inner_radius = (radius - wall.thickness / 2.0).max(0.0);
    let outer_length = outer_radius * extent.abs();
    if outer_length <= f32::EPSILON {
        return Vec::new();
    }
    let mut delta = extent / outer_length.sqrt();
    let mut steps = (extent / delta) as usize;
    if include_baseboards {
        if delta > 0.0 {
            outer_radius += wall
                .left_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness);
            inner_radius -= wall
                .right_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness);
        } else {
            inner_radius -= wall
                .left_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness);
            outer_radius += wall
                .right_side_baseboard
                .as_ref()
                .map_or(0.0, |baseboard| baseboard.thickness);
        }
        inner_radius = inner_radius.max(0.0);
    }
    if (extent - steps as f32 * delta).abs() > 1.0e-6 {
        steps += 1;
        delta = extent / steps as f32;
    }
    let mut first = Vec::with_capacity(steps + 1);
    let mut second = Vec::with_capacity(steps + 1);
    for index in 0..=steps {
        let angle = start_angle + extent - index as f32 * delta;
        let radial = Vec2::new(angle.cos(), -angle.sin());
        let inner = center + radial * inner_radius;
        let outer = center + radial * outer_radius;
        if delta > 0.0 {
            first.push(outer);
            second.push(inner);
        } else {
            first.push(inner);
            second.push(outer);
        }
    }
    second.reverse();
    first.extend(second);
    first
}

fn arc_circle_center(wall: &Wall, extent: f32) -> Vec2 {
    let distance = Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start).length();
    let center_angle = if extent.abs() > std::f32::consts::PI {
        -(std::f32::consts::PI + extent) / 2.0
    } else {
        (std::f32::consts::PI - extent) / 2.0
    };
    let center_distance = -(center_angle.tan() * distance / 2.0);
    let midpoint = Vec2::new(
        (wall.x_start + wall.x_end) / 2.0,
        (wall.y_start + wall.y_end) / 2.0,
    );
    let angle = (wall.x_start - wall.x_end).atan2(wall.y_end - wall.y_start);
    midpoint + Vec2::new(angle.cos(), angle.sin()) * center_distance
}

fn triangulate_indexed(
    positions: &[Vec3],
    uvs: &[Vec2],
    upward: bool,
) -> Option<(Vec<SceneVertex>, Vec<u32>)> {
    if positions.len() < 3 || positions.len() != uvs.len() {
        return None;
    }
    let coordinates = positions
        .iter()
        .flat_map(|position| [f64::from(position.x), f64::from(position.z)])
        .collect::<Vec<_>>();
    let raw_indices = earcutr::earcut(&coordinates, &[], 2).ok()?;
    if raw_indices.is_empty() {
        return None;
    }
    let desired = if upward { Vec3::Y } else { Vec3::NEG_Y };
    let mut indices = Vec::with_capacity(raw_indices.len());
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for triangle in raw_indices.chunks_exact(3) {
        let mut triangle = [triangle[0], triangle[1], triangle[2]];
        let mut normal = (positions[triangle[1]] - positions[triangle[0]])
            .cross(positions[triangle[2]] - positions[triangle[0]]);
        if normal.dot(desired) < 0.0 {
            triangle.swap(1, 2);
            normal = -normal;
        }
        let normal = normal.normalize_or_zero();
        for index in triangle {
            normals[index] += normal;
            indices.push(index as u32);
        }
    }
    let vertices = positions
        .iter()
        .zip(uvs)
        .zip(normals)
        .map(|((position, uv), normal)| SceneVertex {
            position_cm: *position,
            normal: normal.normalize_or_zero(),
            texture_uv_cm: *uv,
        })
        .collect();
    Some((vertices, indices))
}

fn clean_polygon(points: &[Vec2]) -> Vec<Vec2> {
    let mut clean = Vec::with_capacity(points.len());
    for &point in points {
        if point.is_finite()
            && clean
                .last()
                .is_none_or(|previous: &Vec2| previous.distance_squared(point) > 1.0e-10)
        {
            clean.push(point);
        }
    }
    if clean.len() > 1
        && clean
            .first()
            .zip(clean.last())
            .is_some_and(|(first, last)| first.distance_squared(*last) <= 1.0e-10)
    {
        clean.pop();
    }
    clean
}

fn signed_area(points: &[Vec2]) -> f32 {
    edges(points)
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f32>()
        / 2.0
}

fn resolve_level<'a>(home: &'a Home, id: Option<&ObjectId>) -> Option<&'a Level> {
    id.and_then(|id| home.levels.iter().find(|level| &level.id == id))
}

fn edges(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(points.len())
}

#[derive(Default)]
struct MeshBuilder {
    vertices: Vec<SceneVertex>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn quad(&mut self, positions: [Vec3; 4], uvs: [Vec2; 4]) {
        let normal = (positions[1] - positions[0])
            .cross(positions[2] - positions[0])
            .normalize_or_zero();
        let first = self.vertices.len() as u32;
        self.vertices.extend(
            positions
                .into_iter()
                .zip(uvs)
                .map(|(position_cm, texture_uv_cm)| SceneVertex {
                    position_cm,
                    normal,
                    texture_uv_cm,
                }),
        );
        self.indices
            .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }

    fn quad_facing(&mut self, positions: [Vec3; 4], uvs: [Vec2; 4], desired: Vec3) {
        let normal = (positions[1] - positions[0]).cross(positions[2] - positions[0]);
        if normal.dot(desired) < 0.0 {
            self.quad(
                [positions[0], positions[3], positions[2], positions[1]],
                [uvs[0], uvs[3], uvs[2], uvs[1]],
            );
        } else {
            self.quad(positions, uvs);
        }
    }
}
