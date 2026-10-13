//! Source-compatible plan magnetism and snapping primitives.
//!
//! Java keeps these calculations in private `PlanController` state classes.
//! This module makes the same policy explicit and renderer/backend neutral so
//! pointer controllers can share it without storing preferences in the model.

use glam::Vec2;
use sh3d_core::{DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, ObjectId, Wall};

/// `PlanController.PIXEL_MARGIN` in the r9047 source snapshot.
pub const JAVA_PLAN_SNAP_MARGIN_PX: f32 = 4.0;
/// Furniture elevation handles search shelf/top surfaces within three margins.
pub const JAVA_ELEVATION_SNAP_MARGIN_PX: f32 = 3.0 * JAVA_PLAN_SNAP_MARGIN_PX;
/// Furniture and plan-object rotations use 24 steps around a full circle.
pub const JAVA_ANGLE_STEP_RADIANS: f32 = std::f32::consts::TAU / 24.0;

const INCH_IN_CENTIMETERS: f32 = 2.54;
const DOOR_WINDOW_THICKNESS_EPSILON_CM: f32 = 0.00075;

/// Returns the signed distance from a straight wall center line to a door or
/// window center, matching `PlanController.adjustPieceOfFurnitureOnWallAt`.
pub fn door_window_center_distance_cm(
    depth_cm: f32,
    wall_thickness_cm: f32,
    door: &DoorOrWindowData,
    depth_adjusted_to_wall: bool,
) -> f32 {
    let distance_from_wall_side = DOOR_WINDOW_THICKNESS_EPSILON_CM / 2.0
        + if depth_adjusted_to_wall {
            depth_cm * door.wall_distance
        } else {
            depth_cm * (door.wall_distance + door.wall_thickness) - wall_thickness_cm
        };
    depth_cm / 2.0 - wall_thickness_cm / 2.0 - distance_from_wall_side
}

/// Java `LengthUnit` variants relevant to magnetized-length calculations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PlanLengthUnit {
    Millimeter,
    #[default]
    Centimeter,
    Meter,
    Inch,
    InchFraction,
    InchDecimals,
    FootDecimals,
}

impl PlanLengthUnit {
    pub const fn is_metric(self) -> bool {
        matches!(self, Self::Millimeter | Self::Centimeter | Self::Meter)
    }

    /// Ports `LengthUnit#getMagnetizedLength` exactly for finite lengths.
    /// Both Java metric and imperial units deliberately double `max_delta`
    /// before selecting their display-friendly precision.
    pub fn magnetized_length_cm(self, length_cm: f32, max_delta_cm: f32) -> f32 {
        if !length_cm.is_finite() || !max_delta_cm.is_finite() {
            return length_cm;
        }
        let magnetized = if self.is_metric() {
            let max_delta = max_delta_cm * 2.0;
            let precision = if max_delta > 100.0 {
                100.0
            } else if max_delta > 10.0 {
                10.0
            } else if max_delta > 5.0 {
                5.0
            } else if max_delta > 1.0 {
                1.0
            } else if max_delta > 0.5 {
                0.5
            } else {
                0.1
            };
            java_round(length_cm / precision) * precision
        } else {
            let max_delta_inches = max_delta_cm / INCH_IN_CENTIMETERS * 2.0;
            let precision_inches = if max_delta_inches > 6.0 {
                6.0
            } else if max_delta_inches > 3.0 {
                3.0
            } else if max_delta_inches > 1.0 {
                1.0
            } else if max_delta_inches > 0.5 {
                0.5
            } else if max_delta_inches > 0.25 {
                0.25
            } else {
                0.125
            };
            java_round(length_cm / INCH_IN_CENTIMETERS / precision_inches)
                * precision_inches
                * INCH_IN_CENTIMETERS
        };
        if magnetized == 0.0 && length_cm > 0.0 {
            length_cm
        } else {
            magnetized
        }
    }
}

fn java_round(value: f32) -> f32 {
    // `Math.round(float)` is `(int)Math.floor(a + 0.5f)`, which differs from
    // Rust's half-away-from-zero rule for negative half values.
    (value + 0.5).floor()
}

/// Transient preference and keyboard state used by one pointer gesture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanSnappingOptions {
    pub unit: PlanLengthUnit,
    /// Persistent `UserPreferences.isMagnetismEnabled()` value.
    pub preference_enabled: bool,
    /// Platform magnetism modifier state (Alt on Windows in `PlanComponent`).
    pub modifier_toggled: bool,
    /// Shift alignment state. This may constrain angles even with magnetism off.
    pub alignment_activated: bool,
    /// Layout pixels per model centimeter, excluding no additional tolerance.
    pub pixels_per_centimeter: f32,
}

impl Default for PlanSnappingOptions {
    fn default() -> Self {
        Self {
            unit: PlanLengthUnit::Centimeter,
            preference_enabled: true,
            modifier_toggled: false,
            alignment_activated: false,
            pixels_per_centimeter: 1.0,
        }
    }
}

impl PlanSnappingOptions {
    /// Java state classes compute active magnetism with XOR, not by replacing
    /// the preference with the modifier value.
    pub const fn magnetism_enabled(self) -> bool {
        self.preference_enabled ^ self.modifier_toggled
    }

    pub fn pixel_length_cm(self) -> f32 {
        if self.pixels_per_centimeter.is_finite() && self.pixels_per_centimeter > 0.0 {
            self.pixels_per_centimeter.recip()
        } else {
            1.0
        }
    }

    pub fn model_tolerance_cm(self, pixels: f32) -> f32 {
        pixels.max(0.0) * self.pixel_length_cm()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanSnapEndpoint {
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PlanSnapTarget {
    AngleAndLength,
    WallEndpoint {
        wall_id: ObjectId,
        endpoint: PlanSnapEndpoint,
    },
    WallCorner {
        wall_id: ObjectId,
        corner_index: usize,
    },
    RoomPoint {
        room_id: ObjectId,
        point_index: usize,
    },
    WallSide {
        wall_id: ObjectId,
    },
    FurnitureTop {
        furniture_id: ObjectId,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanSnap {
    pub original_point_cm: Vec2,
    pub point_cm: Vec2,
    pub target: PlanSnapTarget,
    pub tolerance_cm: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FurnitureMoveSnap {
    pub center_cm: Vec2,
    pub angle_radians: f32,
    pub depth_cm: f32,
    pub elevation_cm: f32,
    pub bound_to_wall: bool,
    pub target: PlanSnapTarget,
}

/// Stateless Java-derived snapping service.
pub struct PlanSnapService;

impl PlanSnapService {
    /// Applies Java's nearest 15-degree radius and unit-aware length rounding.
    pub fn angle_and_length(start_cm: Vec2, point_cm: Vec2, options: PlanSnappingOptions) -> Vec2 {
        angle_and_length(
            start_cm,
            point_cm,
            options.unit,
            options.pixel_length_cm(),
            24,
        )
    }

    /// Shift movement is aligned to the four cardinal directions in Java's
    /// `SelectionMoveState` rather than the 24-step creation/resize grid.
    pub fn aligned_move_delta(delta_cm: Vec2, options: PlanSnappingOptions) -> Vec2 {
        if !options.alignment_activated || delta_cm.length_squared() <= f32::EPSILON {
            return delta_cm;
        }
        angle_and_length(
            Vec2::ZERO,
            delta_cm,
            options.unit,
            options.pixel_length_cm(),
            4,
        )
    }

    /// Resolves a wall end drag using the other end as the angle/length origin,
    /// then aligns it to nearby wall endpoint ordinates/abscissas.
    pub fn wall_endpoint(
        home: &Home,
        edited_wall_id: Option<&ObjectId>,
        opposite_cm: Vec2,
        point_cm: Vec2,
        options: PlanSnappingOptions,
    ) -> Option<PlanSnap> {
        Self::wall_endpoint_with_alignment_points(
            home,
            edited_wall_id,
            opposite_cm,
            point_cm,
            &[],
            options,
        )
    }

    /// Resolves a wall point while also considering points from walls that
    /// haven't been committed to `home` yet.
    pub fn wall_endpoint_with_alignment_points(
        home: &Home,
        edited_wall_id: Option<&ObjectId>,
        opposite_cm: Vec2,
        point_cm: Vec2,
        alignment_points_cm: &[Vec2],
        options: PlanSnappingOptions,
    ) -> Option<PlanSnap> {
        if !options.magnetism_enabled() && !options.alignment_activated {
            return None;
        }
        let tolerance = options.model_tolerance_cm(JAVA_PLAN_SNAP_MARGIN_PX);
        let angled = Self::angle_and_length(opposite_cm, point_cm, options);
        // Java gives Shift alignment precedence over ordinary wall magnetism,
        // even when the persistent magnetism preference remains enabled.
        if options.alignment_activated {
            return changed_snap(point_cm, angled, PlanSnapTarget::AngleAndLength, tolerance);
        }

        let mut candidates = wall_endpoint_candidates(home, edited_wall_id);
        candidates.extend(wall_alignment_candidates(home, edited_wall_id));
        if opposite_cm != point_cm {
            candidates.retain(|(candidate, _)| *candidate != opposite_cm);
        }
        candidates.extend(
            alignment_points_cm
                .iter()
                .copied()
                .map(|point| (point, PlanSnapTarget::AngleAndLength)),
        );
        if let Some((snapped, target)) = nearest_point(angled, &candidates, tolerance) {
            return Some(concrete_snap(point_cm, snapped, target, tolerance));
        }
        if opposite_cm == point_cm
            && let Some((snapped, target)) = align_axes(angled, &candidates, tolerance)
        {
            return Some(concrete_snap(point_cm, snapped, target, tolerance));
        }
        if let Some((snapped, target)) =
            align_on_angle_ray(opposite_cm, angled, &candidates, tolerance)
        {
            return Some(concrete_snap(point_cm, snapped, target, tolerance));
        }
        changed_snap(point_cm, angled, PlanSnapTarget::AngleAndLength, tolerance)
    }

    /// Resolves a room point exactly in Java order: nearest wall/room corner in
    /// the selection margin, otherwise angle/length magnetism plus axis guides.
    pub fn room_point(
        home: &Home,
        edited_room_id: Option<&ObjectId>,
        edited_point_index: Option<usize>,
        previous_cm: Vec2,
        point_cm: Vec2,
        options: PlanSnappingOptions,
    ) -> Option<PlanSnap> {
        if !options.magnetism_enabled() && !options.alignment_activated {
            return None;
        }
        let tolerance = options.model_tolerance_cm(JAVA_PLAN_SNAP_MARGIN_PX);
        if options.alignment_activated {
            let angled = Self::angle_and_length(previous_cm, point_cm, options);
            return changed_snap(point_cm, angled, PlanSnapTarget::AngleAndLength, tolerance);
        }
        let candidates = room_corner_candidates(home, edited_room_id, edited_point_index);
        if options.magnetism_enabled()
            && let Some((snapped, target)) = nearest_point(point_cm, &candidates, tolerance)
        {
            return Some(concrete_snap(point_cm, snapped, target, tolerance));
        }

        let angled = Self::angle_and_length(previous_cm, point_cm, options);
        if let Some((snapped, target)) =
            align_on_angle_ray(previous_cm, angled, &candidates, tolerance)
        {
            return Some(concrete_snap(point_cm, snapped, target, tolerance));
        }
        changed_snap(point_cm, angled, PlanSnapTarget::AngleAndLength, tolerance)
    }

    /// Magnetizes scalar dimensions/elevations with the current model length of
    /// one layout pixel, as Java handle states do.
    pub fn length_cm(length_cm: f32, options: PlanSnappingOptions) -> f32 {
        if options.magnetism_enabled() {
            options
                .unit
                .magnetized_length_cm(length_cm, options.pixel_length_cm())
        } else {
            length_cm
        }
    }

    /// Finds a containing furniture top and then unit-magnetizes the result.
    /// Shelf boxes/elevations are intentionally not synthesized here; callers
    /// still receive Java's ordinary `dropOnTopElevation` surface behavior.
    pub fn furniture_elevation_cm(
        home: &Home,
        piece_id: &ObjectId,
        requested_cm: f32,
        options: PlanSnappingOptions,
    ) -> (f32, Option<PlanSnapTarget>) {
        if !options.magnetism_enabled() {
            return (requested_cm, None);
        }
        let magnetized = Self::length_cm(requested_cm, options);
        let Some(piece) = find_piece(&home.furniture, piece_id) else {
            return (magnetized, None);
        };
        let tolerance = options.model_tolerance_cm(JAVA_ELEVATION_SNAP_MARGIN_PX);
        let mut closest: Option<(f32, &HomePieceOfFurniture)> = None;
        for candidate in flatten_furniture(&home.furniture) {
            if candidate.id == piece.id
                || !candidate.visible
                || !candidate.plan_visible()
                || !same_level(home, candidate.level_id.as_ref())
                || !footprint_contains(candidate, piece)
            {
                continue;
            }
            let top = candidate.elevation + candidate.height * candidate.drop_on_top_elevation;
            let distance = (magnetized - top).abs();
            if distance < tolerance
                && closest.is_none_or(|(best_distance, _)| distance < best_distance)
            {
                closest = Some((distance, candidate));
            }
        }
        if let Some((_, candidate)) = closest {
            (
                candidate.elevation + candidate.height * candidate.drop_on_top_elevation,
                Some(PlanSnapTarget::FurnitureTop {
                    furniture_id: candidate.id.clone(),
                }),
            )
        } else {
            (magnetized, None)
        }
    }

    /// Straight-wall subset of Java furniture magnetism. It aligns ordinary
    /// furniture against the nearest wall face and embeds deformable doors /
    /// windows using their wall-depth metadata.
    pub fn furniture_to_wall(
        home: &Home,
        piece_id: &ObjectId,
        desired_center_cm: Vec2,
        cursor_cm: Vec2,
        options: PlanSnappingOptions,
    ) -> Option<FurnitureMoveSnap> {
        if !options.magnetism_enabled() || options.alignment_activated {
            return None;
        }
        let piece = find_piece(&home.furniture, piece_id)?;
        let tolerance = options.model_tolerance_cm(JAVA_PLAN_SNAP_MARGIN_PX);
        let mut best: Option<(f32, &Wall, Vec2, Vec2, f32)> = None;
        for wall in &home.walls {
            if !same_level(home, wall.level_id.as_ref()) || wall.arc_extent.unwrap_or(0.0) != 0.0 {
                continue;
            }
            let start = Vec2::new(wall.x_start, wall.y_start);
            let end = Vec2::new(wall.x_end, wall.y_end);
            let direction = end - start;
            let length = direction.length();
            if length <= f32::EPSILON {
                continue;
            }
            let unit = direction / length;
            let projection = project_to_segment(cursor_cm, start, end);
            let center_distance = cursor_cm.distance(projection);
            let capture = wall.thickness / 2.0 + piece.depth / 2.0 + tolerance;
            if center_distance <= capture
                && best.is_none_or(|(best_distance, ..)| center_distance < best_distance)
            {
                best = Some((center_distance, wall, projection, unit, length));
            }
        }
        let (_, wall, projection, direction, _) = best?;
        let normal = Vec2::new(-direction.y, direction.x);
        let side = if direction.perp_dot(cursor_cm - projection) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let mut depth = piece.depth;
        let mut bound_to_wall = false;
        let center;
        if let FurnitureKind::DoorOrWindow(window) = &piece.kind {
            let depth_adjusted_to_wall = piece.resizable
                && piece.deformable
                && window.width_depth_deformable
                && piece.transformations.is_empty()
                && window.wall_thickness.abs() > f32::EPSILON;
            if depth_adjusted_to_wall {
                depth = DOOR_WINDOW_THICKNESS_EPSILON_CM + wall.thickness / window.wall_thickness;
            }
            let center_distance = door_window_center_distance_cm(
                depth,
                wall.thickness,
                window,
                depth_adjusted_to_wall,
            );
            center = projection + normal * side * center_distance;
            bound_to_wall = true;
        } else {
            center = projection + normal * side * (wall.thickness + depth) / 2.0;
        }
        let angle = if side >= 0.0 {
            direction.to_angle()
        } else {
            direction.to_angle() + std::f32::consts::PI
        };
        let (elevation, _) = Self::furniture_elevation_cm(home, piece_id, piece.elevation, options);
        Some(FurnitureMoveSnap {
            center_cm: center + (desired_center_cm - cursor_cm).dot(direction) * direction,
            angle_radians: angle.rem_euclid(std::f32::consts::TAU),
            depth_cm: depth,
            elevation_cm: elevation,
            bound_to_wall,
            target: PlanSnapTarget::WallSide {
                wall_id: wall.id.clone(),
            },
        })
    }
}

fn angle_and_length(
    start: Vec2,
    point: Vec2,
    unit: PlanLengthUnit,
    max_delta: f32,
    circle_steps: u32,
) -> Vec2 {
    if start.x == point.x {
        let length = unit.magnetized_length_cm((start.y - point.y).abs(), max_delta);
        return Vec2::new(start.x, start.y + length * (point.y - start.y).signum());
    }
    if start.y == point.y {
        let length = unit.magnetized_length_cm((start.x - point.x).abs(), max_delta);
        return Vec2::new(start.x + length * (point.x - start.x).signum(), start.y);
    }

    // Pixel/model coordinates have a downward-positive y axis in Java.
    let angle = (start.y - point.y).atan2(point.x - start.x);
    let angle_step = std::f32::consts::TAU / circle_steps as f32;
    let previous = (angle / angle_step).floor() * angle_step;
    let (angle1, angle2) = if angle.tan() > 0.0 {
        (previous, previous + angle_step)
    } else {
        (previous + angle_step, previous)
    };
    let tan1 = angle1.tan();
    let tan2 = angle2.tan();
    let x_end1 = (start.x - point.x).abs();
    let y_end2 = (start.y - point.y).abs();
    let x_end2 = if tan2.abs() > 1e-10 {
        y_end2 / tan2.abs()
    } else {
        0.0
    };
    let y_end1 = if tan1.abs() < 1e10 {
        x_end1 * tan1.abs()
    } else {
        0.0
    };
    let (magnetism_angle, preliminary) = if (x_end2 - x_end1).abs() < (y_end1 - y_end2).abs() {
        (
            angle2,
            Vec2::new(start.x + (start.y - point.y) / tan2, point.y),
        )
    } else {
        (
            angle1,
            Vec2::new(point.x, start.y - (point.x - start.x) * tan1),
        )
    };
    let length = unit.magnetized_length_cm(start.distance(preliminary), max_delta);
    Vec2::new(
        start.x + length * magnetism_angle.cos(),
        start.y - length * magnetism_angle.sin(),
    )
}

fn changed_snap(
    original: Vec2,
    point: Vec2,
    target: PlanSnapTarget,
    tolerance: f32,
) -> Option<PlanSnap> {
    (original != point).then_some(PlanSnap {
        original_point_cm: original,
        point_cm: point,
        target,
        tolerance_cm: tolerance,
    })
}

fn concrete_snap(original: Vec2, point: Vec2, target: PlanSnapTarget, tolerance: f32) -> PlanSnap {
    PlanSnap {
        original_point_cm: original,
        point_cm: point,
        target,
        tolerance_cm: tolerance,
    }
}

fn wall_endpoint_candidates(
    home: &Home,
    edited_wall_id: Option<&ObjectId>,
) -> Vec<(Vec2, PlanSnapTarget)> {
    let mut points = Vec::new();
    for wall in &home.walls {
        if edited_wall_id == Some(&wall.id) || !same_level(home, wall.level_id.as_ref()) {
            continue;
        }
        if wall.wall_at_start_id.is_none() {
            points.push((
                Vec2::new(wall.x_start, wall.y_start),
                PlanSnapTarget::WallEndpoint {
                    wall_id: wall.id.clone(),
                    endpoint: PlanSnapEndpoint::Start,
                },
            ));
        }
        if wall.wall_at_end_id.is_none() {
            points.push((
                Vec2::new(wall.x_end, wall.y_end),
                PlanSnapTarget::WallEndpoint {
                    wall_id: wall.id.clone(),
                    endpoint: PlanSnapEndpoint::End,
                },
            ));
        }
    }
    points
}

fn wall_alignment_candidates(
    home: &Home,
    edited_wall_id: Option<&ObjectId>,
) -> Vec<(Vec2, PlanSnapTarget)> {
    let mut points = Vec::new();
    for wall in &home.walls {
        if edited_wall_id == Some(&wall.id) || !same_level(home, wall.level_id.as_ref()) {
            continue;
        }
        let target = PlanSnapTarget::WallSide {
            wall_id: wall.id.clone(),
        };
        points.extend([
            (Vec2::new(wall.x_start, wall.y_start), target.clone()),
            (Vec2::new(wall.x_end, wall.y_end), target.clone()),
        ]);
        let polygon = home.wall_plan_points(wall);
        if polygon.len() >= 4 {
            points.extend(
                [
                    polygon[0],
                    polygon[polygon.len() / 2 - 1],
                    polygon[polygon.len() / 2],
                    polygon[polygon.len() - 1],
                ]
                .map(|point| (point, target.clone())),
            );
        }
    }
    points
}

fn room_corner_candidates(
    home: &Home,
    edited_room_id: Option<&ObjectId>,
    edited_point_index: Option<usize>,
) -> Vec<(Vec2, PlanSnapTarget)> {
    let mut points = Vec::new();
    for wall in &home.walls {
        if !same_level(home, wall.level_id.as_ref()) {
            continue;
        }
        for (corner_index, point) in straight_wall_corners(wall).into_iter().enumerate() {
            points.push((
                point,
                PlanSnapTarget::WallCorner {
                    wall_id: wall.id.clone(),
                    corner_index,
                },
            ));
        }
    }
    for room in &home.rooms {
        if !same_level(home, room.level_id.as_ref()) {
            continue;
        }
        for (point_index, point) in room.points.iter().copied().enumerate() {
            if edited_room_id == Some(&room.id) && edited_point_index == Some(point_index) {
                continue;
            }
            points.push((
                point,
                PlanSnapTarget::RoomPoint {
                    room_id: room.id.clone(),
                    point_index,
                },
            ));
        }
    }
    points
}

fn straight_wall_corners(wall: &Wall) -> [Vec2; 4] {
    let start = Vec2::new(wall.x_start, wall.y_start);
    let end = Vec2::new(wall.x_end, wall.y_end);
    let direction = (end - start).normalize_or_zero();
    let normal = Vec2::new(-direction.y, direction.x) * wall.thickness / 2.0;
    [start + normal, end + normal, end - normal, start - normal]
}

fn nearest_point(
    point: Vec2,
    candidates: &[(Vec2, PlanSnapTarget)],
    tolerance: f32,
) -> Option<(Vec2, PlanSnapTarget)> {
    let mut best: Option<(f32, Vec2, PlanSnapTarget)> = None;
    for (candidate, target) in candidates {
        let distance = point.distance_squared(*candidate);
        if distance <= tolerance * tolerance
            && best
                .as_ref()
                .is_none_or(|(best_distance, ..)| distance < *best_distance)
        {
            best = Some((distance, *candidate, target.clone()));
        }
    }
    best.map(|(_, point, target)| (point, target))
}

fn align_axes(
    point: Vec2,
    candidates: &[(Vec2, PlanSnapTarget)],
    tolerance: f32,
) -> Option<(Vec2, PlanSnapTarget)> {
    let closest_x = candidates
        .iter()
        .filter(|(candidate, _)| (point.x - candidate.x).abs() < tolerance)
        .min_by(|(a, _), (b, _)| (point.y - a.y).abs().total_cmp(&(point.y - b.y).abs()));
    let closest_y = candidates
        .iter()
        .filter(|(candidate, _)| (point.y - candidate.y).abs() < tolerance)
        .min_by(|(a, _), (b, _)| (point.x - a.x).abs().total_cmp(&(point.x - b.x).abs()));
    let mut snapped = point;
    let mut target = None;
    if let Some((candidate, candidate_target)) = closest_x {
        snapped.x = candidate.x;
        target = Some(candidate_target.clone());
    }
    if let Some((candidate, candidate_target)) = closest_y {
        snapped.y = candidate.y;
        target = Some(candidate_target.clone());
    }
    (snapped != point).then(|| (snapped, target.expect("changed axis has a target")))
}

fn align_on_angle_ray(
    origin: Vec2,
    point: Vec2,
    candidates: &[(Vec2, PlanSnapTarget)],
    tolerance: f32,
) -> Option<(Vec2, PlanSnapTarget)> {
    let direction = (point - origin).normalize_or_zero();
    if direction == Vec2::ZERO {
        return nearest_point(point, candidates, tolerance);
    }
    let mut best: Option<(f32, Vec2, PlanSnapTarget)> = None;
    for (candidate, target) in candidates {
        for horizontal in [true, false] {
            let parameter = if horizontal {
                if direction.y.abs() <= 1e-10 {
                    continue;
                }
                (candidate.y - origin.y) / direction.y
            } else {
                if direction.x.abs() <= 1e-10 {
                    continue;
                }
                (candidate.x - origin.x) / direction.x
            };
            let intersection = origin + direction * parameter;
            let distance = intersection.distance_squared(point);
            if distance <= tolerance * tolerance
                && best
                    .as_ref()
                    .is_none_or(|(best_distance, ..)| distance < *best_distance)
            {
                best = Some((distance, intersection, target.clone()));
            }
        }
    }
    best.map(|(_, point, target)| (point, target))
}

fn same_level(home: &Home, level_id: Option<&ObjectId>) -> bool {
    match (&home.selected_level_id, level_id) {
        (Some(selected), Some(level)) => selected == level,
        (_, None) | (None, Some(_)) => true,
    }
}

fn project_to_segment(point: Vec2, start: Vec2, end: Vec2) -> Vec2 {
    let segment = end - start;
    let length_squared = segment.length_squared();
    if length_squared <= f32::EPSILON {
        return start;
    }
    start + segment * ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0)
}

fn find_piece<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in furniture {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = find_piece(&piece.children, id) {
            return Some(found);
        }
    }
    None
}

fn flatten_furniture(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn push<'a>(piece: &'a HomePieceOfFurniture, flattened: &mut Vec<&'a HomePieceOfFurniture>) {
        if !piece.plan_visible() {
            return;
        }
        flattened.push(piece);
        for child in &piece.children {
            push(child, flattened);
        }
    }
    let mut flattened = Vec::new();
    for piece in furniture {
        push(piece, &mut flattened);
    }
    flattened
}

fn footprint_contains(container: &HomePieceOfFurniture, piece: &HomePieceOfFurniture) -> bool {
    let axes = [
        Vec2::from_angle(container.angle),
        Vec2::from_angle(container.angle + std::f32::consts::FRAC_PI_2),
    ];
    let center = Vec2::new(container.x, container.y);
    let half = Vec2::new(container.width / 2.0, container.depth / 2.0);
    piece.points().into_iter().all(|point| {
        let local = point - center;
        local.dot(axes[0]).abs() <= half.x + 1e-4 && local.dot(axes[1]).abs() <= half.y + 1e-4
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{DoorOrWindowData, Room, Wall};
    use sh3d_io::read_home;
    use std::fs::File;
    use std::path::{Path, PathBuf};

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn wall(id: &str, start: Vec2, end: Vec2, thickness: f32) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: start.x,
            y_start: start.y,
            x_end: end.x,
            y_end: end.y,
            thickness,
            height: None,
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: None,
            left_side_color: None,
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            symmetric: false,
            pattern: None,
            top_color: None,
        }
    }

    #[test]
    fn length_unit_precision_matches_java_thresholds() {
        let metric = PlanLengthUnit::Centimeter;
        assert_eq!(metric.magnetized_length_cm(12.34, 0.1), 12.3);
        assert_eq!(metric.magnetized_length_cm(12.34, 0.3), 12.5);
        assert_eq!(metric.magnetized_length_cm(12.34, 0.6), 12.0);
        assert_eq!(metric.magnetized_length_cm(2.0, 100.0), 2.0);

        let imperial = PlanLengthUnit::InchFraction;
        assert!((imperial.magnetized_length_cm(3.1, 0.1) - 3.175).abs() < 1e-5);
        assert!((imperial.magnetized_length_cm(16.0, 8.0) - 15.24).abs() < 1e-5);
    }

    #[test]
    fn preference_modifier_is_xor_and_shift_uses_cardinal_move_alignment() {
        let options = PlanSnappingOptions {
            preference_enabled: true,
            modifier_toggled: true,
            alignment_activated: true,
            ..Default::default()
        };
        assert!(!options.magnetism_enabled());
        let aligned = PlanSnapService::aligned_move_delta(Vec2::new(20.0, 8.0), options);
        assert!(aligned.y.abs() < 1e-4);
        assert!((aligned.length() - 20.0).abs() < 1e-4);
    }

    #[test]
    fn room_point_prefers_exact_corner_then_angle_length() {
        let mut home = Home::default();
        home.walls
            .push(wall("wall", Vec2::ZERO, Vec2::new(100.0, 0.0), 10.0));
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![Vec2::new(40.0, 40.0), Vec2::new(80.0, 40.0)],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: false,
            area_x_offset: 0.0,
            area_y_offset: 0.0,
            area_style: None,
            area_angle: 0.0,
            floor_visible: true,
            floor_color: None,
            floor_texture: None,
            floor_shininess: 0.0,
            ceiling_visible: true,
            ceiling_color: None,
            ceiling_texture: None,
            ceiling_shininess: 0.0,
            ceiling_flat: true,
            level_id: None,
        });
        let exact = PlanSnapService::room_point(
            &home,
            None,
            None,
            Vec2::new(20.0, 20.0),
            Vec2::new(41.0, 39.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert_eq!(exact.point_cm, Vec2::new(40.0, 40.0));
        assert!(matches!(exact.target, PlanSnapTarget::RoomPoint { .. }));

        let angled = PlanSnapService::room_point(
            &Home::default(),
            None,
            None,
            Vec2::ZERO,
            Vec2::new(19.0, 6.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert!((angled.point_cm.to_angle().to_degrees() - 15.0).abs() < 1e-3);
    }

    #[test]
    fn shift_alignment_precedes_nearby_corner_magnetism() {
        let mut home = Home::default();
        home.walls
            .push(wall("wall", Vec2::ZERO, Vec2::new(40.0, 40.0), 10.0));
        let aligned = PlanSnapService::room_point(
            &home,
            None,
            None,
            Vec2::ZERO,
            Vec2::new(39.0, 40.0),
            PlanSnappingOptions {
                alignment_activated: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(matches!(aligned.target, PlanSnapTarget::AngleAndLength));
        assert_ne!(aligned.point_cm, Vec2::new(40.0, 40.0));
    }

    #[test]
    fn wall_endpoint_snap_ignores_other_levels_and_occupied_joins() {
        let mut home = Home::default();
        home.selected_level_id = Some("level-a".into());
        let mut free = wall("free", Vec2::new(100.0, 0.0), Vec2::new(100.0, 100.0), 10.0);
        free.level_id = Some("level-a".into());
        let mut occupied = wall(
            "occupied",
            Vec2::new(200.0, 0.0),
            Vec2::new(200.0, 100.0),
            10.0,
        );
        occupied.level_id = Some("level-a".into());
        occupied.wall_at_start_id = Some("joined".into());
        let mut other_level = wall(
            "other",
            Vec2::new(300.0, 0.0),
            Vec2::new(300.0, 100.0),
            10.0,
        );
        other_level.level_id = Some("level-b".into());
        home.walls.extend([free, occupied, other_level]);

        let snap = PlanSnapService::wall_endpoint(
            &home,
            None,
            Vec2::ZERO,
            Vec2::new(100.5, 0.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert!(matches!(
            snap.target,
            PlanSnapTarget::WallEndpoint { ref wall_id, .. } if wall_id == &ObjectId::from("free")
        ));

        let occupied_snap = PlanSnapService::wall_endpoint(
            &home,
            None,
            Vec2::ZERO,
            Vec2::new(200.5, 0.0),
            PlanSnappingOptions::default(),
        );
        assert!(!matches!(
            occupied_snap.map(|snap| snap.target),
            Some(PlanSnapTarget::WallEndpoint {
                wall_id,
                endpoint: PlanSnapEndpoint::Start,
            }) if wall_id.as_str() == "occupied"
        ));

        let other_level_snap = PlanSnapService::wall_endpoint(
            &home,
            None,
            Vec2::ZERO,
            Vec2::new(300.5, 0.0),
            PlanSnappingOptions::default(),
        );
        assert!(!matches!(
            other_level_snap.map(|snap| snap.target),
            Some(PlanSnapTarget::WallEndpoint { wall_id, .. })
                if wall_id.as_str() == "other"
        ));
    }

    #[test]
    fn wall_creation_axis_snaps_to_wall_sides_and_prior_sequence_points() {
        let mut home = Home::default();
        home.walls.push(wall(
            "wall",
            Vec2::new(50.0, 0.0),
            Vec2::new(50.0, 20.0),
            10.0,
        ));
        let side = PlanSnapService::wall_endpoint_with_alignment_points(
            &home,
            None,
            Vec2::new(54.0, 100.0),
            Vec2::new(54.0, 100.0),
            &[],
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert_eq!(side.point_cm, Vec2::new(55.0, 100.0));

        let sequence = PlanSnapService::wall_endpoint_with_alignment_points(
            &Home::default(),
            None,
            Vec2::new(100.0, 100.0),
            Vec2::new(1.0, 100.0),
            &[Vec2::ZERO],
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert_eq!(sequence.point_cm, Vec2::new(0.0, 100.0));
    }

    #[test]
    fn furniture_and_door_window_snap_to_straight_wall() {
        let mut home = Home::default();
        home.walls.push(wall(
            "wall",
            Vec2::new(0.0, 0.0),
            Vec2::new(200.0, 0.0),
            10.0,
        ));
        let mut chair = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 80.0);
        chair.x = 80.0;
        chair.y = 20.0;
        home.furniture.push(chair);
        let chair_snap = PlanSnapService::furniture_to_wall(
            &home,
            &"chair".into(),
            Vec2::new(80.0, 18.0),
            Vec2::new(80.0, 2.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert!((chair_snap.center_cm.y - 15.0).abs() < 1e-4);
        assert!(!chair_snap.bound_to_wall);

        let mut door = HomePieceOfFurniture::new("door", "Door", 80.0, 10.0, 210.0);
        door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            wall_thickness: 1.0,
            ..Default::default()
        });
        door.door_or_window = true;
        home.furniture.push(door);
        let door_snap = PlanSnapService::furniture_to_wall(
            &home,
            &"door".into(),
            Vec2::new(100.0, 2.0),
            Vec2::new(100.0, 2.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert!(door_snap.bound_to_wall);
        assert!((door_snap.depth_cm - 10.00075).abs() < 1e-5);

        let mut open_door = HomePieceOfFurniture::new("open-door", "Open door", 91.5, 68.0, 208.5);
        open_door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            wall_thickness: 7.5 / 68.0,
            wall_distance: 1.0 / 68.0,
            width_depth_deformable: false,
            ..Default::default()
        });
        open_door.door_or_window = true;
        home.furniture.push(open_door);
        let open_door_snap = PlanSnapService::furniture_to_wall(
            &home,
            &"open-door".into(),
            Vec2::new(100.0, 2.0),
            Vec2::new(100.0, 2.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert!((open_door_snap.center_cm.y - 30.499_626).abs() < 1e-5);
        assert!((open_door_snap.depth_cm - 68.0).abs() < 1e-5);
    }

    #[test]
    fn distant_scene_resources_do_not_supply_plan_elevation_snap_targets() {
        let mut home = Home::default();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 20., 20., 30.);
        let mut bank = HomePieceOfFurniture::new("bank", "Bank", 80000., 46500., 80.);
        bank.set_plan_visible(false);
        home.furniture.extend([piece, bank]);
        let options = PlanSnappingOptions::default();
        let requested = 80.5;
        assert_eq!(
            PlanSnapService::furniture_elevation_cm(&home, &"chair".into(), requested, options),
            (PlanSnapService::length_cm(requested, options), None),
        );
        home.furniture[1].set_plan_visible(true);
        let (elevation, target) = PlanSnapService::furniture_elevation_cm(
            &home, &"chair".into(), requested, options,
        );
        assert_eq!(elevation, 80.);
        assert!(matches!(target, Some(PlanSnapTarget::FurnitureTop { furniture_id }) if furniture_id == "bank"));
    }

    #[test]
    fn furniture_elevation_snap_respects_selected_level() {
        let mut home = Home::default();
        home.selected_level_id = Some("level-a".into());
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 20.0, 20.0, 20.0);
        piece.level_id = Some("level-a".into());
        let mut same_level =
            HomePieceOfFurniture::new("same", "Same level platform", 100.0, 100.0, 80.0);
        same_level.level_id = Some("level-a".into());
        let mut other_level =
            HomePieceOfFurniture::new("other", "Other level platform", 100.0, 100.0, 99.0);
        other_level.level_id = Some("level-b".into());
        home.furniture.extend([piece, same_level, other_level]);

        let (elevation, target) = PlanSnapService::furniture_elevation_cm(
            &home,
            &"piece".into(),
            80.5,
            PlanSnappingOptions::default(),
        );
        assert_eq!(elevation, 80.0);
        assert!(matches!(
            target,
            Some(PlanSnapTarget::FurnitureTop { furniture_id })
                if furniture_id.as_str() == "same"
        ));
    }

    #[test]
    fn source_formulas_and_constants_are_pinned() {
        let model_bytes = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/model/LengthUnit.java",
        ))
        .unwrap();
        let model = String::from_utf8_lossy(&model_bytes);
        for fragment in [
            "maxDelta *= 2;",
            "float precision = 1 / 10f;",
            "float precision = 1 / 8f;",
            "Math.round(length / precision) * precision",
        ] {
            assert!(model.contains(fragment), "missing {fragment}");
        }
        let controller_bytes = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java",
        ))
        .unwrap();
        let controller = String::from_utf8_lossy(&controller_bytes);
        for fragment in [
            "private static final int PIXEL_MARGIN           = 4;",
            "preferences.isMagnetismEnabled()\n                              ^ magnetismToggled",
            "private static final int CIRCLE_STEPS_15_DEG = 24;",
            "3 * PIXEL_MARGIN / getScale()",
            "getMagnetizedLength(newElevation, planView.getPixelLength())",
            "createWallsAroundRoom((Room)selectableItem);",
            "getMeasuringDimensionLineAt(x, y, this.magnetismEnabled)",
            "computeRoomPointsAt(x, y)",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn real_fixture_queries_are_read_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let bytes_before = std::fs::read(path).unwrap();
        let home = read_home(File::open(path).unwrap()).unwrap().home;
        let piece = home
            .furniture
            .iter()
            .find(|piece| piece.visible)
            .expect("fixture contains furniture");
        let _ = PlanSnapService::furniture_elevation_cm(
            &home,
            &piece.id,
            piece.elevation + 0.27,
            PlanSnappingOptions::default(),
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes_before);
    }
}
