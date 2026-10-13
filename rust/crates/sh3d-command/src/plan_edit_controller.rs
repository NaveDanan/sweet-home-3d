//! UI-independent high-value plan edits derived from Java `PlanController`.

use geo::{
    Area, BooleanOps, Contains, Coord, Intersects, LineString, MultiPolygon, Point, Polygon,
};
use sh3d_core::{
    Camera, Compass, DimensionLine, FurnitureKind, Home, HomeObject, HomePieceOfFurniture, Label,
    ObjectId, Polyline, Room, TextAlignment, TextStyle, Wall,
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use crate::home_furniture_controller::PLAN_UNDO_MODIFY_TEXT_STYLE_KEY;
use crate::{
    FurnitureTextStyleOperation, PlanSnap, PlanSnapEndpoint, PlanSnapService, PlanSnapTarget,
    PlanSnappingOptions,
};

pub const PLAN_UNDO_MOVE_SELECTION_KEY: &str = "PlanController.undoMoveSelectionName";
pub const PLAN_UNDO_DUPLICATE_SELECTION_KEY: &str = "PlanController.undoDuplicateSelectionName";
pub const PLAN_UNDO_DELETE_SELECTION_KEY: &str = "PlanController.undoDeleteSelectionName";
pub const PLAN_UNDO_CREATE_WALLS_KEY: &str = "PlanController.undoCreateWallsName";
pub const PLAN_UNDO_CREATE_ROOMS_KEY: &str = "PlanController.undoCreateRoomsName";
pub const PLAN_UNDO_CREATE_POLYLINES_KEY: &str = "PlanController.undoCreatePolylinesName";
pub const PLAN_UNDO_CREATE_DIMENSION_LINE_KEY: &str =
    "DimensionLineController.undoCreateDimensionLineName";
pub const PLAN_UNDO_CREATE_LABEL_KEY: &str = "LabelController.undoCreateLabelName";
pub const PLAN_UNDO_ADD_ROOM_POINT_KEY: &str = "PlanController.undoAddRoomPointName";
pub const PLAN_UNDO_DELETE_ROOM_POINT_KEY: &str = "PlanController.undoDeleteRoomPointName";
pub const PLAN_UNDO_RECOMPUTE_ROOM_POINTS_KEY: &str = "PlanController.undoRecomputeRoomPointsName";
pub const PLAN_UNDO_LOCK_BASE_PLAN_KEY: &str = "PlanController.undoLockBasePlan";
pub const PLAN_UNDO_UNLOCK_BASE_PLAN_KEY: &str = "PlanController.undoUnlockBasePlan";
pub const PLAN_UNDO_JOIN_WALLS_KEY: &str = "PlanController.undoJoinWallsName";
pub const PLAN_UNDO_REVERSE_WALLS_KEY: &str = "PlanController.undoReverseWallsDirectionName";
pub const PLAN_UNDO_SPLIT_WALL_KEY: &str = "PlanController.undoSplitWallName";
pub const PLAN_UNDO_FLIP_KEY: &str = "PlanController.undoFlipName";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WallEndpoint {
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WallEndpointRef {
    pub wall_id: ObjectId,
    pub endpoint: WallEndpoint,
}

impl WallEndpointRef {
    pub fn new(wall_id: impl Into<ObjectId>, endpoint: WallEndpoint) -> Self {
        Self {
            wall_id: wall_id.into(),
            endpoint,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WallCreation {
    pub wall: Wall,
    pub join_start_to: Option<WallEndpointRef>,
    pub join_end_to: Option<WallEndpointRef>,
}

impl WallCreation {
    pub fn isolated(wall: Wall) -> Self {
        Self {
            wall,
            join_start_to: None,
            join_end_to: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanHandleTargetKind {
    Furniture,
    Wall,
    Room,
    Polyline,
    DimensionLine,
    Label,
    Compass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanHandleOperationKind {
    Rotate,
    Elevate,
    Resize,
    ResizeHeight,
    ArcExtent,
    MoveText,
    RotateText,
    ChangePower,
    RotatePitch,
    RotateRoll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanTextTarget {
    Name,
    Area,
}

/// Complete input captured by a backend at handle press and updated while the
/// pointer moves. `handle_position_cm` is the exact Java indicator anchor;
/// keeping it separate from `start_pointer_cm` preserves clicks within the
/// indicator margin without making the edited point jump.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanHandleDrag {
    pub target_kind: PlanHandleTargetKind,
    pub target_id: ObjectId,
    pub operation: PlanHandleOperationKind,
    pub point_index: Option<usize>,
    pub text_target: Option<PlanTextTarget>,
    pub handle_position_cm: glam::Vec2,
    pub start_pointer_cm: glam::Vec2,
    pub current_pointer_cm: glam::Vec2,
    pub pixels_per_centimeter: f32,
    pub magnetism_enabled: bool,
    pub alignment_activated: bool,
}

pub struct PlanHandleSession {
    before: PlanState,
    original_modified: bool,
    drag: PlanHandleDrag,
    snapping: Option<PlanSnappingOptions>,
    applied_pointer_cm: glam::Vec2,
    applied_snapping: Option<PlanSnappingOptions>,
    last_snap: Option<PlanSnap>,
}

pub struct PlanMoveSession {
    before: PlanState,
    original_modified: bool,
    drag_start_cm: glam::Vec2,
    options: PlanSnappingOptions,
    last_snap: Option<PlanSnap>,
    mouse_moved: bool,
    /// Live Ctrl (Windows/Linux) / Alt (macOS) modifier state, matching
    /// `SelectionMoveState.duplicationActivated`. Can flip at any time while
    /// the session is open; see [`Self::set_duplication_requested`].
    duplication_requested: bool,
    /// The duplicate items created the first time duplication turned on
    /// during this drag, matching `SelectionMoveState.duplicatedItems`. Kept
    /// across frames so duplicate identity (ids) survives repeated
    /// [`Self::update`] calls; only rebuilt after duplication is toggled off
    /// and back on, exactly like Java discards and recomputes it.
    duplication: Option<DuplicationTemplate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanEditControllerError {
    UnknownItem(ObjectId),
    AmbiguousItem(ObjectId),
    DuplicateItemId(ObjectId),
    JoinedWallNotFound(ObjectId),
    SelfJoin(ObjectId),
    EndpointOccupied {
        wall_id: ObjectId,
        endpoint: WallEndpoint,
    },
    MissingHandlePoint,
    UnsupportedHandle {
        target: PlanHandleTargetKind,
        operation: PlanHandleOperationKind,
    },
    NonFiniteHandleDrag,
}

impl fmt::Display for PlanEditControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem(id) => write!(formatter, "plan item {id} doesn't exist"),
            Self::AmbiguousItem(id) => write!(formatter, "plan item ID {id} isn't unique"),
            Self::DuplicateItemId(id) => write!(formatter, "plan item ID {id} already exists"),
            Self::JoinedWallNotFound(id) => write!(formatter, "joined wall {id} doesn't exist"),
            Self::SelfJoin(id) => write!(formatter, "wall {id} can't be joined to itself"),
            Self::EndpointOccupied { wall_id, endpoint } => {
                write!(
                    formatter,
                    "{endpoint:?} endpoint of wall {wall_id} is already joined"
                )
            }
            Self::MissingHandlePoint => formatter.write_str("plan handle requires a point index"),
            Self::UnsupportedHandle { target, operation } => {
                write!(formatter, "{operation:?} isn't supported for {target:?}")
            }
            Self::NonFiniteHandleDrag => {
                formatter.write_str("plan handle drag coordinates must be finite")
            }
        }
    }
}

impl Error for PlanEditControllerError {}

/// Stateless controller for plan mutations that are shared by pointer, keyboard,
/// menu, and toolbar interactions.
pub struct PlanEditController;

impl PlanEditController {
    /// Replaces selection without reordering it. Selection itself is not undoable,
    /// matching Java `PlanController.selectItems`.
    pub fn select_items(
        home: &mut Home,
        item_ids: Vec<ObjectId>,
        all_levels_selection: bool,
    ) -> Result<(), PlanEditControllerError> {
        validate_item_ids(home, &item_ids)?;
        home.set_selected_items(item_ids);
        home.all_levels_selection = all_levels_selection;
        Ok(())
    }

    pub fn select_item(home: &mut Home, item_id: ObjectId) -> Result<(), PlanEditControllerError> {
        Self::select_items(home, vec![item_id], false)
    }

    /// Locks the base plan and removes base-plan items from the current
    /// selection, matching `PlanController.lockBasePlan`.
    pub fn lock_base_plan(home: &mut Home, history: &mut ContextUndoHistory<Home>) -> bool {
        if home.base_plan_locked {
            return false;
        }
        let before = PlanState::capture(home);
        let selection = home
            .selected_item_ids()
            .iter()
            .filter(|id| !is_part_of_base_plan(home, id))
            .cloned()
            .collect::<Vec<_>>();
        home.base_plan_locked = true;
        home.set_selected_items(selection);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_LOCK_BASE_PLAN_KEY,
        ));
        true
    }

    /// Unlocks the base plan and clears the all-levels selection marker,
    /// matching `PlanController.unlockBasePlan`.
    pub fn unlock_base_plan(home: &mut Home, history: &mut ContextUndoHistory<Home>) -> bool {
        if !home.base_plan_locked {
            return false;
        }
        let before = PlanState::capture(home);
        home.base_plan_locked = false;
        home.all_levels_selection = false;
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_UNLOCK_BASE_PLAN_KEY,
        ));
        true
    }

    /// Mirrors HomeController's one-or-two-free-wall eligibility rule.
    pub fn can_join_selected_walls(home: &Home) -> bool {
        let selected: Vec<_> = home
            .selected_item_ids()
            .iter()
            .filter_map(|id| home.walls.iter().find(|wall| wall.id == *id))
            .collect();
        if selected.len() < 2 {
            return false;
        }
        let free: Vec<_> = selected
            .iter()
            .copied()
            .filter(|wall| {
                wall.arc_extent.unwrap_or(0.0) == 0.0
                    && (wall.wall_at_start_id.is_none() || wall.wall_at_end_id.is_none())
            })
            .collect();
        let linked = |wall: &Wall, id: &ObjectId| {
            wall.wall_at_start_id.as_ref() == Some(id) || wall.wall_at_end_id.as_ref() == Some(id)
        };
        match free.as_slice() {
            [first] => !selected.iter().any(|wall| linked(first, &wall.id)),
            [first, second] => !linked(first, &second.id),
            _ => false,
        }
    }

    /// Joins free ends, or extends one free wall to the closest selected wall
    /// with no free ends, matching Java PlanController.joinSelectedWalls.
    pub fn join_selected_walls(home: &mut Home, history: &mut ContextUndoHistory<Home>) -> usize {
        if !Self::can_join_selected_walls(home) {
            return 0;
        }
        let selected: Vec<_> = home
            .selected_item_ids()
            .iter()
            .filter_map(|id| home.walls.iter().position(|wall| wall.id == *id))
            .collect();
        let free: Vec<_> = selected
            .iter()
            .copied()
            .filter(|index| {
                let wall = &home.walls[*index];
                wall.arc_extent.unwrap_or(0.0) == 0.0
                    && (wall.wall_at_start_id.is_none() || wall.wall_at_end_id.is_none())
            })
            .collect();
        let first_index = free[0];
        let first = &home.walls[first_index];
        let first_start = glam::Vec2::new(first.x_start, first.y_start);
        let first_end = glam::Vec2::new(first.x_end, first.y_end);
        let second_index = free.get(1).copied().or_else(|| {
            selected
                .iter()
                .copied()
                .filter(|index| *index != first_index)
                .filter_map(|index| {
                    let wall = &home.walls[index];
                    let point = line_intersection(
                        first_start,
                        first_end,
                        glam::Vec2::new(wall.x_start, wall.y_start),
                        glam::Vec2::new(wall.x_end, wall.y_end),
                    )?;
                    Some((
                        index,
                        point
                            .distance_squared(first_start)
                            .min(point.distance_squared(first_end)),
                    ))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index)
        });
        let Some(second_index) = second_index else {
            return 0;
        };
        let second = &home.walls[second_index];
        let second_start = glam::Vec2::new(second.x_start, second.y_start);
        let second_end = glam::Vec2::new(second.x_end, second.y_end);
        let angle = ((first_end - first_start).to_angle() - (second_end - second_start).to_angle())
            .abs()
            % std::f32::consts::PI;
        let parallel = angle <= std::f32::consts::PI / 360.0
            || std::f32::consts::PI - angle <= std::f32::consts::PI / 360.0;
        let join = if parallel {
            collinear_join_point(first, second)
        } else {
            line_intersection(first_start, first_end, second_start, second_end)
        };
        let Some(join) = join else {
            return 0;
        };
        let Some(first_endpoint) = closest_free_endpoint(first, join) else {
            return 0;
        };
        let second_endpoint = closest_free_endpoint(second, join);
        let before = PlanState::capture(home);
        let selected_ids = {
            let (first, second) = two_mut(&mut home.walls, first_index, second_index);
            set_endpoint_position(first, first_endpoint, join.x, join.y);
            if let Some(second_endpoint) = second_endpoint {
                set_endpoint_position(second, second_endpoint, join.x, join.y);
                set_endpoint_link(first, first_endpoint, Some(second.id.clone()));
                set_endpoint_link(second, second_endpoint, Some(first.id.clone()));
                vec![first.id.clone(), second.id.clone()]
            } else {
                vec![first.id.clone()]
            }
        };
        let count = selected_ids.len();
        home.set_selected_items(selected_ids);
        home.all_levels_selection = false;
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(before, after, PLAN_UNDO_JOIN_WALLS_KEY));
        count
    }

    /// Reverses all selected walls, including joins, slope, arc direction and
    /// left/right side appearances.
    pub fn reverse_selected_walls(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> usize {
        let selected = home
            .selected_item_ids()
            .iter()
            .filter(|id| home.walls.iter().any(|wall| wall.id == **id))
            .cloned()
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return 0;
        }
        let before = PlanState::capture(home);
        for id in &selected {
            let wall = home
                .walls
                .iter_mut()
                .find(|wall| wall.id == *id)
                .expect("selected wall remains present");
            std::mem::swap(&mut wall.x_start, &mut wall.x_end);
            std::mem::swap(&mut wall.y_start, &mut wall.y_end);
            std::mem::swap(&mut wall.wall_at_start_id, &mut wall.wall_at_end_id);
            if let Some(extent) = wall.arc_extent.as_mut() {
                *extent = -*extent;
            }
            if wall.height_at_end.is_some() {
                std::mem::swap(&mut wall.height, &mut wall.height_at_end);
            }
            std::mem::swap(&mut wall.left_side_color, &mut wall.right_side_color);
            std::mem::swap(&mut wall.left_side_texture, &mut wall.right_side_texture);
            std::mem::swap(
                &mut wall.left_side_shininess,
                &mut wall.right_side_shininess,
            );
            std::mem::swap(
                &mut wall.left_side_baseboard,
                &mut wall.right_side_baseboard,
            );
        }
        home.set_selected_items(selected.clone());
        home.all_levels_selection = false;
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_REVERSE_WALLS_KEY,
        ));
        selected.len()
    }

    /// Replaces the single selected wall with two joined walls of equal arc
    /// length and interpolated slope.
    pub fn split_selected_wall(home: &mut Home, history: &mut ContextUndoHistory<Home>) -> usize {
        let selected = home
            .selected_item_ids()
            .iter()
            .filter_map(|id| home.walls.iter().position(|wall| wall.id == *id))
            .collect::<Vec<_>>();
        if selected.len() != 1 {
            return 0;
        }
        let index = selected[0];
        let original = home.walls[index].clone();
        let before = PlanState::capture(home);
        let start = glam::Vec2::new(original.x_start, original.y_start);
        let end = glam::Vec2::new(original.x_end, original.y_end);
        let middle = wall_middle_point(start, end, original.arc_extent);
        let mut first = original.clone();
        let mut second = original.clone();
        first.id = ObjectId::generated("wall");
        second.id = ObjectId::generated("wall");
        first.x_end = middle.x;
        first.y_end = middle.y;
        second.x_start = middle.x;
        second.y_start = middle.y;
        first.wall_at_end_id = Some(second.id.clone());
        second.wall_at_start_id = Some(first.id.clone());
        first.wall_at_start_id = original.wall_at_start_id.clone();
        second.wall_at_end_id = original.wall_at_end_id.clone();
        if let Some(extent) = original.arc_extent {
            first.arc_extent = Some(extent / 2.0);
            second.arc_extent = Some(extent / 2.0);
        }
        if let (Some(start_height), Some(end_height)) = (original.height, original.height_at_end) {
            let middle_height = (start_height + end_height) / 2.0;
            first.height_at_end = Some(middle_height);
            second.height = Some(middle_height);
            second.height_at_end = Some(end_height);
        }
        for wall in &mut home.walls {
            if wall.wall_at_start_id.as_ref() == Some(&original.id) {
                wall.wall_at_start_id = if original.wall_at_start_id.as_ref() == Some(&wall.id) {
                    Some(first.id.clone())
                } else {
                    Some(second.id.clone())
                };
            }
            if wall.wall_at_end_id.as_ref() == Some(&original.id) {
                wall.wall_at_end_id = if original.wall_at_start_id.as_ref() == Some(&wall.id) {
                    Some(first.id.clone())
                } else {
                    Some(second.id.clone())
                };
            }
        }
        home.walls
            .splice(index..=index, [first.clone(), second.clone()]);
        home.set_selected_items(vec![first.id, second.id]);
        home.all_levels_selection = false;
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(before, after, PLAN_UNDO_SPLIT_WALL_KEY));
        2
    }

    /// Mirrors all selected copiable plan items around the center of their
    /// combined bounds.
    pub fn flip_selected_items(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        horizontally: bool,
    ) -> usize {
        Self::flip_selected_items_with_text_metrics(
            home,
            history,
            horizontally,
            &|text, style, default_size| {
                let size = style.map_or(default_size, |style| style.font_size);
                let ascent = size.ceil();
                let descent = (size * 0.207).ceil();
                let lines = text.trim_end_matches('\n').split('\n').count().max(1) as f32;
                (descent - ascent - (lines - 1.0) * (ascent + descent)) / 2.0
            },
        )
    }

    /// The view supplies the same font bounds it uses to paint text. Offsets
    /// are captured in the undo edit, so undo never needs a live view.
    pub fn flip_selected_items_with_text_metrics(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        horizontally: bool,
        text_base_offset: &dyn Fn(&str, Option<&TextStyle>, f32) -> f32,
    ) -> usize {
        let selected = home.selected_item_ids().to_vec();
        let points = selected
            .iter()
            .flat_map(|id| selected_item_points(home, id))
            .collect::<Vec<_>>();
        let Some(first) = points.first().copied() else {
            return 0;
        };
        let (mut min, mut max) = (first, first);
        for point in points.iter().copied().skip(1) {
            min = min.min(point);
            max = max.max(point);
        }
        let axis = if horizontally {
            (min.x + max.x) / 2.0
        } else {
            (min.y + max.y) / 2.0
        };
        let before = PlanState::capture(home);
        let mut changed = 0;
        let linked_ends = home
            .walls
            .iter()
            .filter(|wall| !selected.contains(&wall.id))
            .map(|wall| {
                (
                    wall.id.clone(),
                    wall.wall_at_start_id
                        .as_ref()
                        .is_some_and(|id| selected.contains(id)),
                    wall.wall_at_end_id
                        .as_ref()
                        .is_some_and(|id| selected.contains(id)),
                )
            })
            .collect::<Vec<_>>();
        for id in &selected {
            if let Some(piece) = find_piece_mut(&mut home.furniture, id) {
                use crate::home_furniture_controller::{set_angle, set_mirrored, set_x, set_y};
                if horizontally {
                    set_x(piece, axis * 2.0 - piece.x);
                    set_angle(piece, (-piece.angle).rem_euclid(std::f32::consts::TAU));
                } else {
                    set_y(piece, axis * 2.0 - piece.y);
                    set_angle(
                        piece,
                        (std::f32::consts::PI - piece.angle).rem_euclid(std::f32::consts::TAU),
                    );
                }
                if piece.horizontally_rotatable {
                    piece.roll = (-piece.roll).rem_euclid(std::f32::consts::TAU);
                }
                if piece.resizable {
                    set_mirrored(piece, !piece.model_mirrored);
                }
                flip_furniture_names(piece, horizontally, text_base_offset);
                changed += 1;
                continue;
            }
            if let Some(wall) = home.walls.iter_mut().find(|wall| wall.id == *id) {
                if horizontally {
                    wall.x_start = axis * 2.0 - wall.x_start;
                    wall.x_end = axis * 2.0 - wall.x_end;
                } else {
                    wall.y_start = axis * 2.0 - wall.y_start;
                    wall.y_end = axis * 2.0 - wall.y_end;
                }
                if let Some(extent) = wall.arc_extent.as_mut() {
                    *extent = -*extent;
                }
                std::mem::swap(&mut wall.left_side_color, &mut wall.right_side_color);
                std::mem::swap(&mut wall.left_side_texture, &mut wall.right_side_texture);
                std::mem::swap(
                    &mut wall.left_side_shininess,
                    &mut wall.right_side_shininess,
                );
                std::mem::swap(
                    &mut wall.left_side_baseboard,
                    &mut wall.right_side_baseboard,
                );
                changed += 1;
                continue;
            }
            if let Some(room) = home.rooms.iter_mut().find(|room| room.id == *id) {
                mirror_points(&mut room.points, axis, horizontally);
                for (text, style, x, y, angle) in [
                    (
                        room.name.as_deref().unwrap_or("Ag"),
                        &mut room.name_style,
                        &mut room.name_x_offset,
                        &mut room.name_y_offset,
                        &mut room.name_angle,
                    ),
                    (
                        "Ag",
                        &mut room.area_style,
                        &mut room.area_x_offset,
                        &mut room.area_y_offset,
                        &mut room.area_angle,
                    ),
                ] {
                    if horizontally {
                        *x = -*x;
                        flip_text_alignment(style);
                    } else {
                        let base = text_base_offset(text, style.as_ref(), 24.0);
                        *y = -*y;
                        *x -= base * angle.sin();
                        *y -= base * angle.cos();
                    }
                    *angle = (-*angle).rem_euclid(std::f32::consts::TAU);
                }
                changed += 1;
                continue;
            }
            if let Some(polyline) = home.polylines.iter_mut().find(|item| item.id == *id) {
                mirror_points(&mut polyline.points, axis, horizontally);
                changed += 1;
                continue;
            }
            if let Some(line) = home.dimension_lines.iter_mut().find(|item| item.id == *id) {
                let elevation_line = line.x_start == line.x_end
                    && line.y_start == line.y_end
                    && line.elevation_start != line.elevation_end;
                if elevation_line {
                    if horizontally {
                        line.x_start = axis * 2.0 - line.x_start;
                        line.x_end = line.x_start;
                        line.pitch = std::f32::consts::PI - line.pitch;
                    } else {
                        line.y_start = axis * 2.0 - line.y_start;
                        line.y_end = line.y_start;
                        line.pitch = -line.pitch;
                    }
                    line.offset = -line.offset;
                } else if horizontally {
                    let start = (line.x_start, line.y_start);
                    line.x_start = axis * 2.0 - line.x_end;
                    line.y_start = line.y_end;
                    line.x_end = axis * 2.0 - start.0;
                    line.y_end = start.1;
                } else {
                    line.y_start = axis * 2.0 - line.y_start;
                    line.y_end = axis * 2.0 - line.y_end;
                    line.offset = -line.offset;
                }
                changed += 1;
                continue;
            }
            if let Some(label) = home.labels.iter_mut().find(|item| item.id == *id) {
                if horizontally {
                    label.x = axis * 2.0 - label.x;
                    label.angle = -label.angle;
                } else {
                    label.y = axis * 2.0 - label.y;
                    label.angle = if label.pitch.is_some() {
                        std::f32::consts::PI - label.angle
                    } else {
                        -label.angle
                    };
                }
                label.angle = label.angle.rem_euclid(std::f32::consts::TAU);
                flip_text_alignment(&mut label.style);
                changed += 1;
            }
        }
        if selected.contains(&home.compass.id) {
            if horizontally {
                home.compass.x = axis * 2.0 - home.compass.x;
                home.compass.north_direction = -home.compass.north_direction;
            } else {
                home.compass.y = axis * 2.0 - home.compass.y;
                home.compass.north_direction = std::f32::consts::PI - home.compass.north_direction;
            }
            home.compass.north_direction = home
                .compass
                .north_direction
                .rem_euclid(std::f32::consts::TAU);
            changed += 1;
        }
        for (id, start, end) in linked_ends {
            let wall = home.walls.iter_mut().find(|wall| wall.id == id).unwrap();
            if horizontally {
                if start {
                    wall.x_start = axis * 2.0 - wall.x_start;
                }
                if end {
                    wall.x_end = axis * 2.0 - wall.x_end;
                }
            } else {
                if start {
                    wall.y_start = axis * 2.0 - wall.y_start;
                }
                if end {
                    wall.y_end = axis * 2.0 - wall.y_end;
                }
            }
        }
        if changed == 0 {
            return 0;
        }
        home.set_selected_items(selected);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(before, after, PLAN_UNDO_FLIP_KEY));
        changed
    }

    /// Applies Java's plan text-style operation to selected furniture names,
    /// room name and area text, dimension text, and labels in one undo edit.
    pub fn modify_selected_text_style(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        operation: FurnitureTextStyleOperation,
    ) -> usize {
        let selected = home.selected_item_ids().to_vec();
        let style_values = selected_text_style_values(home, &selected, operation);
        if style_values.is_empty() {
            return 0;
        }
        let toggled = match operation {
            FurnitureTextStyleOperation::ToggleBold | FurnitureTextStyleOperation::ToggleItalic => {
                let first = style_values[0];
                Some(if style_values.iter().all(|value| *value == first) {
                    !first
                } else {
                    true
                })
            }
            FurnitureTextStyleOperation::Scale(_) => None,
        };
        let before = PlanState::capture(home);
        let mut changed_items = 0;
        for id in &selected {
            let mut changed = false;
            if let Some(piece) = find_piece_mut(&mut home.furniture, id)
                && piece.visible
            {
                apply_text_style_operation(&mut piece.name_style, operation, toggled);
                changed = true;
            }
            if let Some(room) = home.rooms.iter_mut().find(|room| room.id == *id) {
                apply_text_style_operation(&mut room.name_style, operation, toggled);
                apply_text_style_operation(&mut room.area_style, operation, toggled);
                changed = true;
            }
            if let Some(line) = home.dimension_lines.iter_mut().find(|line| line.id == *id) {
                apply_text_style_operation(&mut line.length_style, operation, toggled);
                changed = true;
            }
            if let Some(label) = home.labels.iter_mut().find(|label| label.id == *id) {
                apply_text_style_operation(&mut label.style, operation, toggled);
                changed = true;
            }
            changed_items += usize::from(changed);
        }
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_MODIFY_TEXT_STYLE_KEY,
        ));
        changed_items
    }

    /// Selects every selectable item whose level is viewable, in the exact
    /// `Home#getSelectableViewableItems` order, then marks the selection as
    /// spanning all levels. This is a transient, non-undoable operation.
    ///
    /// A locked base plan removes every non-furniture item and retains only
    /// movable furniture that isn't a door or window, matching
    /// `PlanController.selectAllAtAllLevels`.
    pub fn select_all_at_all_levels(home: &mut Home) -> usize {
        let selected = selectable_viewable_item_ids(home);
        let count = selected.len();
        home.set_selected_items(selected);
        home.all_levels_selection = true;
        count
    }

    /// Selects every selectable item on the selected level (or every item in a
    /// single-level home), matching `PlanController.selectAll`.
    pub fn select_all(home: &mut Home) -> usize {
        let selected_level = home.selected_level_id.as_ref();
        let selected = selectable_viewable_item_ids(home)
            .into_iter()
            .filter(|id| item_level_id(home, id) == selected_level)
            .collect::<Vec<_>>();
        let count = selected.len();
        home.set_selected_items(selected);
        home.all_levels_selection = false;
        count
    }

    /// Removes the first matching selected item or appends it at the end.
    pub fn toggle_item_selection(
        home: &mut Home,
        item_id: ObjectId,
    ) -> Result<(), PlanEditControllerError> {
        validate_item_ids(home, std::slice::from_ref(&item_id))?;
        let mut selection = home.selected_item_ids().to_vec();
        if let Some(index) = selection.iter().position(|selected| selected == &item_id) {
            selection.remove(index);
        } else {
            selection.push(item_id);
        }
        home.set_selected_items(selection);
        Ok(())
    }

    /// Moves every selected plan item in selection order and records one edit.
    pub fn move_selected_items(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        dx: f32,
        dy: f32,
    ) -> Result<usize, PlanEditControllerError> {
        if dx == 0.0 && dy == 0.0 {
            return Ok(0);
        }
        let old_selection = home.selected_item_ids().to_vec();
        validate_item_ids(home, &old_selection)?;
        let moved_ids = old_selection.clone();
        if moved_ids.is_empty() {
            return Ok(0);
        }
        let before = PlanState::capture(home);
        move_items(home, &moved_ids, dx, dy);
        home.set_selected_items(moved_ids.clone());
        home.modified = true;
        let after = PlanState::capture(home);

        let camera_only = moved_ids.len() == 1
            && matches!(
                item_kind(home, &moved_ids[0]),
                Some(ItemKind::TopCamera | ItemKind::ObserverCamera)
            );
        if !camera_only {
            history.post_edit(PlanStateEdit::new(
                before,
                after,
                PLAN_UNDO_MOVE_SELECTION_KEY,
            ));
        }
        Ok(moved_ids.len())
    }

    /// Moves selection using Java preference XOR modifier state. Shift aligns
    /// every selection to a cardinal direction; a single furniture item also
    /// receives wall / door-window / elevation magnetism.
    pub fn move_selected_items_with_snapping(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        drag_start_cm: glam::Vec2,
        drag_current_cm: glam::Vec2,
        options: PlanSnappingOptions,
    ) -> Result<(usize, Option<PlanSnap>), PlanEditControllerError> {
        let old_selection = home.selected_item_ids().to_vec();
        validate_item_ids(home, &old_selection)?;
        if old_selection.is_empty() {
            return Ok((0, None));
        }
        let original_modified = home.modified;
        let requested_delta = drag_current_cm - drag_start_cm;
        let delta = PlanSnapService::aligned_move_delta(requested_delta, options);
        if delta == glam::Vec2::ZERO {
            return Ok((0, None));
        }
        let before = PlanState::capture(home);
        let feedback = apply_move_delta(
            home,
            &old_selection,
            drag_start_cm,
            delta,
            requested_delta,
            drag_current_cm,
            options,
        );
        home.set_selected_items(old_selection.clone());
        home.modified = true;
        let after = PlanState::capture(home);
        if before == after {
            home.modified = original_modified;
            return Ok((0, feedback));
        }
        let camera_only = old_selection.len() == 1
            && matches!(
                item_kind(home, &old_selection[0]),
                Some(ItemKind::TopCamera | ItemKind::ObserverCamera)
            );
        if !camera_only {
            history.post_edit(PlanStateEdit::new(
                before,
                after,
                PLAN_UNDO_MOVE_SELECTION_KEY,
            ));
        }
        Ok((old_selection.len(), feedback))
    }

    pub fn begin_move_with_snapping(
        home: &Home,
        drag_start_cm: glam::Vec2,
        options: PlanSnappingOptions,
    ) -> Result<PlanMoveSession, PlanEditControllerError> {
        if !drag_start_cm.is_finite() {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        validate_item_ids(home, home.selected_item_ids())?;
        Ok(PlanMoveSession {
            before: PlanState::capture(home),
            original_modified: home.modified,
            drag_start_cm,
            options,
            last_snap: None,
            mouse_moved: false,
            duplication_requested: false,
            duplication: None,
        })
    }

    /// Same as [`Self::begin_move_with_snapping`], for callers that already
    /// know the duplication modifier state (Ctrl on Windows/Linux, Alt on
    /// macOS) at press time, matching
    /// `SelectionMoveState.duplicationActivated`'s initial value:
    /// `wasDuplicationActivatedLastMousePress() && !home.isAllLevelsSelection()`.
    /// The all-levels-selection guard is re-evaluated on every
    /// [`PlanMoveSession::update`] / [`PlanMoveSession::commit`], so passing
    /// `true` here while all levels are selected is harmless.
    pub fn begin_move_with_snapping_and_duplication(
        home: &Home,
        drag_start_cm: glam::Vec2,
        options: PlanSnappingOptions,
        duplication_requested: bool,
    ) -> Result<PlanMoveSession, PlanEditControllerError> {
        let mut session = Self::begin_move_with_snapping(home, drag_start_cm, options)?;
        session.set_duplication_requested(duplication_requested);
        Ok(session)
    }

    /// Applies one drag to a temporary home for live feedback. Callers should
    /// restore their drag-start home before each invocation, matching Java's
    /// state objects which retain all original geometry until release.
    pub fn preview_handle_drag(
        home: &mut Home,
        drag: &PlanHandleDrag,
    ) -> Result<bool, PlanEditControllerError> {
        validate_handle_drag(drag)?;
        apply_handle_drag(home, drag)
    }

    /// Starts a live handle gesture without cloning transient Home listeners.
    pub fn begin_handle_drag(
        home: &Home,
        drag: PlanHandleDrag,
    ) -> Result<PlanHandleSession, PlanEditControllerError> {
        validate_handle_drag(&drag)?;
        Ok(PlanHandleSession {
            before: PlanState::capture(home),
            original_modified: home.modified,
            applied_pointer_cm: drag.start_pointer_cm,
            applied_snapping: None,
            drag,
            snapping: None,
            last_snap: None,
        })
    }

    /// Starts a handle session whose modifier and unit state may be recomputed
    /// by replacing `options` between gestures without changing legacy drags.
    pub fn begin_handle_drag_with_snapping(
        home: &Home,
        drag: PlanHandleDrag,
        options: PlanSnappingOptions,
    ) -> Result<PlanHandleSession, PlanEditControllerError> {
        validate_handle_drag(&drag)?;
        Ok(PlanHandleSession {
            before: PlanState::capture(home),
            original_modified: home.modified,
            applied_pointer_cm: drag.start_pointer_cm,
            applied_snapping: Some(options),
            drag,
            snapping: Some(options),
            last_snap: None,
        })
    }

    /// Applies one source-magnetized handle preview and returns feedback that a
    /// renderer may map to `PlanFeedback.snap_point_cm` / alignment guides.
    pub fn preview_handle_drag_with_snapping(
        home: &mut Home,
        drag: &PlanHandleDrag,
        options: PlanSnappingOptions,
    ) -> Result<Option<PlanSnap>, PlanEditControllerError> {
        validate_handle_drag(drag)?;
        apply_handle_drag_with_snapping(home, drag, options).map(|(_, feedback)| feedback)
    }

    pub fn commit_handle_drag_with_snapping(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        drag: &PlanHandleDrag,
        options: PlanSnappingOptions,
    ) -> Result<Option<PlanSnap>, PlanEditControllerError> {
        validate_handle_drag(drag)?;
        let before = PlanState::capture(home);
        let (changed, feedback) = apply_handle_drag_with_snapping(home, drag, options)?;
        if !changed {
            return Ok(feedback);
        }
        home.modified = true;
        let after = PlanState::capture(home);
        if before != after {
            history.post_edit(PlanStateEdit::new(
                before,
                after,
                handle_presentation_key(drag),
            ));
        }
        Ok(feedback)
    }

    /// Applies and records one complete handle gesture as a single undo edit.
    pub fn commit_handle_drag(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        drag: &PlanHandleDrag,
    ) -> Result<bool, PlanEditControllerError> {
        validate_handle_drag(drag)?;
        let before = PlanState::capture(home);
        if !apply_handle_drag(home, drag)? {
            return Ok(false);
        }
        home.modified = true;
        let after = PlanState::capture(home);
        if before == after {
            return Ok(false);
        }
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            handle_presentation_key(drag),
        ));
        Ok(true)
    }

    /// Deletes every deletable selected item as one compound undo operation.
    pub fn delete_selection(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<usize, PlanEditControllerError> {
        let old_selection = home.selected_item_ids().to_vec();
        validate_item_ids(home, &old_selection)?;
        let deleted_ids = old_selection
            .iter()
            .filter(|id| is_deletable(home, id))
            .cloned()
            .collect::<Vec<_>>();
        if deleted_ids.is_empty() {
            return Ok(0);
        }
        let deleted_set = deleted_ids.iter().cloned().collect::<HashSet<_>>();
        let before = PlanState::capture(home);
        let deleted_base_plan_item = deleted_ids.iter().any(|id| is_part_of_base_plan(home, id));

        history.begin_compound_edit();
        for id in &deleted_ids {
            if home.furniture.iter().any(|piece| &piece.id == id) {
                home.delete_piece(id);
            }
        }
        home.walls.retain(|item| !deleted_set.contains(&item.id));
        for wall in &mut home.walls {
            if wall
                .wall_at_start_id
                .as_ref()
                .is_some_and(|id| deleted_set.contains(id))
            {
                wall.wall_at_start_id = None;
            }
            if wall
                .wall_at_end_id
                .as_ref()
                .is_some_and(|id| deleted_set.contains(id))
            {
                wall.wall_at_end_id = None;
            }
        }
        home.rooms.retain(|item| !deleted_set.contains(&item.id));
        home.polylines
            .retain(|item| !deleted_set.contains(&item.id));
        home.dimension_lines
            .retain(|item| !deleted_set.contains(&item.id));
        home.labels.retain(|item| !deleted_set.contains(&item.id));
        home.base_plan_locked &= !deleted_base_plan_item;
        home.all_levels_selection = false;
        home.set_selected_items(
            old_selection
                .iter()
                .filter(|id| !deleted_set.contains(*id))
                .cloned()
                .collect(),
        );
        home.modified = true;
        let after = PlanState::capture(home);

        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_DELETE_SELECTION_KEY,
        ));
        history
            .end_compound_edit()
            .expect("the deletion compound was opened immediately above");
        Ok(deleted_ids.len())
    }

    /// Creates a batch of walls and explicit endpoint joins. The first forward
    /// application retains the old selection, as Java `addWalls` does; redo
    /// selects the created walls.
    pub fn create_walls(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        creations: Vec<WallCreation>,
    ) -> Result<usize, PlanEditControllerError> {
        if creations.is_empty() {
            return Ok(0);
        }
        validate_wall_creations(home, &creations)?;
        let before = PlanState::capture(home);
        let mut staged = home.clone();
        let selected_level = staged.selected_level_id.clone();
        for creation in &creations {
            let mut wall = creation.wall.clone();
            wall.level_id = selected_level.clone();
            wall.wall_at_start_id = None;
            wall.wall_at_end_id = None;
            staged.walls.push(wall);
        }
        for creation in &creations {
            if let Some(target) = &creation.join_start_to {
                connect_wall_endpoint(
                    &mut staged.walls,
                    &creation.wall.id,
                    WallEndpoint::Start,
                    target,
                )?;
            }
            if let Some(target) = &creation.join_end_to {
                connect_wall_endpoint(
                    &mut staged.walls,
                    &creation.wall.id,
                    WallEndpoint::End,
                    target,
                )?;
            }
        }
        staged.base_plan_locked = false;
        staged.modified = true;
        let forward = PlanState::capture(&staged);
        home.walls = staged.walls;
        home.base_plan_locked = staged.base_plan_locked;
        home.modified = staged.modified;
        let mut redo = forward.clone();
        redo.selection = creations
            .iter()
            .map(|creation| creation.wall.id.clone())
            .collect();
        redo.all_levels_selection = false;
        history.post_edit(PlanStateEdit::new(before, redo, PLAN_UNDO_CREATE_WALLS_KEY));
        Ok(creations.len())
    }

    /// Magnetizes wall start/end points before using the unchanged creation and
    /// reciprocal-join transaction.
    pub fn create_walls_with_snapping(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        creations: Vec<WallCreation>,
        options: PlanSnappingOptions,
    ) -> Result<(usize, Vec<PlanSnap>), PlanEditControllerError> {
        let mut staged = home.clone();
        let mut resolved = Vec::with_capacity(creations.len());
        let mut feedback = Vec::new();
        for mut creation in creations {
            let start = glam::Vec2::new(creation.wall.x_start, creation.wall.y_start);
            if let Some(snapped) =
                PlanSnapService::wall_endpoint(&staged, None, start, start, options)
            {
                creation.wall.x_start = snapped.point_cm.x;
                creation.wall.y_start = snapped.point_cm.y;
                if creation.join_start_to.is_none() {
                    creation.join_start_to = wall_ref_from_snap(&snapped.target);
                }
                feedback.push(snapped);
            }
            let start = glam::Vec2::new(creation.wall.x_start, creation.wall.y_start);
            let end = glam::Vec2::new(creation.wall.x_end, creation.wall.y_end);
            if let Some(snapped) =
                PlanSnapService::wall_endpoint(&staged, None, start, end, options)
            {
                creation.wall.x_end = snapped.point_cm.x;
                creation.wall.y_end = snapped.point_cm.y;
                if creation.join_end_to.is_none() {
                    creation.join_end_to = wall_ref_from_snap(&snapped.target);
                }
                feedback.push(snapped);
            }
            staged.walls.push(creation.wall.clone());
            resolved.push(creation);
        }
        let count = Self::create_walls(home, history, resolved)?;
        Ok((count, feedback))
    }

    /// Implements Java's wall-creation double click on a singular room.
    pub fn create_walls_around_room(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        room_id: &ObjectId,
        thickness: f32,
    ) -> Result<usize, PlanEditControllerError> {
        let room = home
            .rooms
            .iter()
            .find(|room| &room.id == room_id)
            .ok_or_else(|| PlanEditControllerError::UnknownItem(room_id.clone()))?;
        let mut points = room.points.clone();
        points.dedup_by(|first, second| first.distance_squared(*second) <= f32::EPSILON);
        if points.len() >= 2 && points[0].distance_squared(*points.last().unwrap()) <= f32::EPSILON
        {
            points.pop();
        }
        if points.len() < 3 {
            return Ok(0);
        }
        if !room.is_clockwise() {
            points.reverse();
        }

        let half = thickness / 2.0;
        let mut outside = Vec::with_capacity(points.len());
        for index in 0..points.len() {
            let previous = points[(index + points.len() - 1) % points.len()];
            let point = points[index];
            let next = points[(index + 1) % points.len()];
            let previous_direction = point - previous;
            let next_direction = next - point;
            let previous_normal = glam::Vec2::new(-previous_direction.y, previous_direction.x)
                .normalize_or_zero()
                * half;
            let next_normal =
                glam::Vec2::new(-next_direction.y, next_direction.x).normalize_or_zero() * half;
            outside.push(
                line_intersection(
                    previous - previous_normal,
                    point - previous_normal,
                    point - next_normal,
                    next - next_normal,
                )
                .unwrap_or(point - (previous_normal + next_normal) / 2.0),
            );
        }

        let mut walls_area = MultiPolygon::<f64>(Vec::new());
        for wall in home
            .walls
            .iter()
            .filter(|wall| wall_at_selected_level(home, wall))
        {
            if let Some(polygon) = polygon_from_points(&home.wall_plan_points(wall)) {
                walls_area = walls_area.union(&MultiPolygon(vec![polygon]));
            }
        }
        let mut generated = Vec::new();
        for index in 0..outside.len() {
            let start = outside[index];
            let end = outside[(index + 1) % outside.len()];
            let segment = end - start;
            let length = segment.length();
            if length <= 0.1 {
                continue;
            }
            let axis = segment / length;
            let thin_normal = glam::Vec2::new(-axis.y, axis.x) * 0.025;
            let Some(line_area) = polygon_from_points(&[
                start + thin_normal,
                end + thin_normal,
                end - thin_normal,
                start - thin_normal,
            ]) else {
                continue;
            };
            let remaining = MultiPolygon(vec![line_area]).difference(&walls_area);
            let mut intervals = remaining
                .0
                .iter()
                .filter_map(|polygon| {
                    let (minimum, maximum) = polygon
                        .exterior()
                        .0
                        .iter()
                        .map(|coordinate| {
                            (glam::Vec2::new(coordinate.x as f32, coordinate.y as f32) - start)
                                .dot(axis)
                                .clamp(0.0, length)
                        })
                        .fold(
                            (f32::INFINITY, f32::NEG_INFINITY),
                            |(minimum, maximum), value| (minimum.min(value), maximum.max(value)),
                        );
                    (maximum - minimum > 0.1).then_some((minimum, maximum))
                })
                .collect::<Vec<_>>();
            intervals.sort_by(|left, right| left.0.total_cmp(&right.0));
            for (minimum, maximum) in intervals {
                let segment_start = start + axis * minimum;
                let segment_end = start + axis * maximum;
                generated.push((
                    index,
                    minimum,
                    maximum,
                    length,
                    Wall {
                        id: ObjectId::generated("wall"),
                        properties: Default::default(),
                        x_start: segment_start.x,
                        y_start: segment_start.y,
                        x_end: segment_end.x,
                        y_end: segment_end.y,
                        thickness,
                        height: Some(home.wall_height),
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
                    },
                ));
            }
        }
        let mut creations = Vec::with_capacity(generated.len());
        for (generated_index, (side_index, minimum, _, _, wall)) in generated.iter().enumerate() {
            let join_start_to = generated_index
                .checked_sub(1)
                .filter(|previous| {
                    let previous = &generated[*previous];
                    (previous.0 == *side_index && (previous.2 - *minimum).abs() < 0.01)
                        || (previous.0 + 1 == *side_index
                            && (previous.2 - previous.3).abs() < 0.01
                            && *minimum < 0.01)
                })
                .map(|previous| {
                    WallEndpointRef::new(generated[previous].4.id.clone(), WallEndpoint::End)
                });
            let join_end_to = (generated_index + 1 == generated.len()
                && generated
                    .first()
                    .is_some_and(|first| first.0 == 0 && first.1 < 0.01)
                && *side_index + 1 == outside.len()
                && (generated[generated_index].2 - generated[generated_index].3).abs() < 0.01)
                .then(|| WallEndpointRef::new(generated[0].4.id.clone(), WallEndpoint::Start));
            creations.push(WallCreation {
                wall: wall.clone(),
                join_start_to,
                join_end_to,
            });
        }
        Self::create_walls(home, history, creations)
    }

    /// Convenience for extending one endpoint with a new wall's start.
    pub fn extend_wall(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        wall: Wall,
        from: WallEndpointRef,
    ) -> Result<(), PlanEditControllerError> {
        Self::create_walls(
            home,
            history,
            vec![WallCreation {
                wall,
                join_start_to: Some(from),
                join_end_to: None,
            }],
        )?;
        Ok(())
    }

    /// Appends rooms at the selected level. Initial selection is retained and
    /// redo selects the created rooms, matching Java `addRooms`.
    pub fn create_rooms(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        rooms: Vec<Room>,
    ) -> Result<usize, PlanEditControllerError> {
        if rooms.is_empty() {
            return Ok(0);
        }
        let created_count = rooms.len();
        let ids = rooms.iter().map(|room| room.id.clone()).collect::<Vec<_>>();
        validate_new_ids(home, &ids)?;
        let before = PlanState::capture(home);
        let selected_level = home.selected_level_id.clone();
        for mut room in rooms {
            room.level_id = selected_level.clone();
            home.rooms.push(room);
        }
        home.base_plan_locked = false;
        home.modified = true;
        let forward = PlanState::capture(home);
        let mut redo = forward.clone();
        redo.selection = ids;
        redo.all_levels_selection = false;
        history.post_edit(PlanStateEdit::new(before, redo, PLAN_UNDO_CREATE_ROOMS_KEY));
        Ok(created_count)
    }

    /// Magnetizes each room polygon in point order, preserving room order,
    /// object IDs and the existing undo transaction.
    pub fn create_rooms_with_snapping(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        mut rooms: Vec<Room>,
        options: PlanSnappingOptions,
    ) -> Result<(usize, Vec<PlanSnap>), PlanEditControllerError> {
        let mut staged = home.clone();
        let mut feedback = Vec::new();
        for room in &mut rooms {
            for point_index in 0..room.points.len() {
                let point = room.points[point_index];
                let previous = if point_index == 0 {
                    point
                } else {
                    room.points[point_index - 1]
                };
                if let Some(snapped) =
                    PlanSnapService::room_point(&staged, None, None, previous, point, options)
                {
                    room.points[point_index] = snapped.point_cm;
                    feedback.push(snapped);
                }
            }
            staged.rooms.push(room.clone());
        }
        let count = Self::create_rooms(home, history, rooms)?;
        Ok((count, feedback))
    }

    pub fn create_polylines(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        mut polylines: Vec<Polyline>,
    ) -> Result<usize, PlanEditControllerError> {
        if polylines.is_empty() {
            return Ok(0);
        }
        let ids = polylines
            .iter()
            .map(|polyline| polyline.id.clone())
            .collect::<Vec<_>>();
        validate_new_ids(home, &ids)?;
        if polylines.iter().any(|polyline| {
            polyline.points.len() < 2
                || polyline
                    .points
                    .iter()
                    .any(|point| !point.x.is_finite() || !point.y.is_finite())
        }) {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        let before = PlanState::capture(home);
        let selected_level = home.selected_level_id.clone();
        for polyline in &mut polylines {
            polyline.level_id = selected_level.clone();
        }
        let created_count = polylines.len();
        home.polylines.extend(polylines);
        home.base_plan_locked = false;
        home.all_levels_selection = false;
        home.set_selected_items(ids);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_CREATE_POLYLINES_KEY,
        ));
        Ok(created_count)
    }

    pub fn create_dimension_line(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        mut dimension_line: DimensionLine,
    ) -> Result<bool, PlanEditControllerError> {
        validate_new_ids(home, std::slice::from_ref(&dimension_line.id))?;
        if [
            dimension_line.x_start,
            dimension_line.y_start,
            dimension_line.elevation_start,
            dimension_line.x_end,
            dimension_line.y_end,
            dimension_line.elevation_end,
            dimension_line.offset,
        ]
        .into_iter()
        .any(|value| !value.is_finite())
        {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        let before = PlanState::capture(home);
        dimension_line.level_id = home.selected_level_id.clone();
        let id = dimension_line.id.clone();
        home.dimension_lines.push(dimension_line);
        home.base_plan_locked = false;
        home.all_levels_selection = false;
        home.set_selected_items(vec![id]);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_CREATE_DIMENSION_LINE_KEY,
        ));
        Ok(true)
    }

    pub fn create_label(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        mut label: Label,
    ) -> Result<bool, PlanEditControllerError> {
        validate_new_ids(home, std::slice::from_ref(&label.id))?;
        if !label.x.is_finite() || !label.y.is_finite() || !label.elevation.is_finite() {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        let before = PlanState::capture(home);
        label.level_id = home.selected_level_id.clone();
        let id = label.id.clone();
        home.labels.push(label);
        home.base_plan_locked = false;
        home.all_levels_selection = false;
        home.set_selected_items(vec![id]);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_CREATE_LABEL_KEY,
        ));
        Ok(true)
    }

    pub fn is_room_point_deletable_at(home: &Home, point: glam::Vec2, margin_cm: f32) -> bool {
        selected_room(home).is_some_and(|room| {
            !home.base_plan_locked
                && room.points.len() >= 4
                && closest_room_point(&room.points, point, margin_cm).is_some()
        })
    }

    pub fn add_point_to_selected_room(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        point: glam::Vec2,
    ) -> bool {
        if home.base_plan_locked || !point.is_finite() {
            return false;
        }
        let Some(room_index) = selected_room_index(home) else {
            return false;
        };
        let points = &home.rooms[room_index].points;
        let Some(segment_index) = closest_room_segment(points, point) else {
            return false;
        };
        let before = PlanState::capture(home);
        let room_id = home.rooms[room_index].id.clone();
        home.rooms[room_index]
            .points
            .insert(segment_index + 1, point);
        home.set_selected_items(vec![room_id]);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_ADD_ROOM_POINT_KEY,
        ));
        true
    }

    pub fn delete_point_from_selected_room(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        point: glam::Vec2,
        margin_cm: f32,
    ) -> bool {
        if home.base_plan_locked {
            return false;
        }
        let Some(room_index) = selected_room_index(home) else {
            return false;
        };
        if home.rooms[room_index].points.len() < 4 {
            return false;
        }
        let Some(point_index) =
            closest_room_point(&home.rooms[room_index].points, point, margin_cm)
        else {
            return false;
        };
        let before = PlanState::capture(home);
        let room_id = home.rooms[room_index].id.clone();
        home.rooms[room_index].points.remove(point_index);
        home.set_selected_items(vec![room_id]);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_DELETE_ROOM_POINT_KEY,
        ));
        true
    }

    pub fn recomputed_room_points_at(home: &Home, point: glam::Vec2) -> Option<Vec<glam::Vec2>> {
        let room = selected_room(home)?;
        if home.base_plan_locked || !polygon_contains_point(&room.points, point) {
            return None;
        }
        let points = Self::room_points_at(home, point)?;
        (room.points != points).then_some(points)
    }

    /// Computes the Java `PlanController.computeRoomPointsAt` boundary without
    /// requiring a selected room.
    pub fn room_points_at(home: &Home, point: glam::Vec2) -> Option<Vec<glam::Vec2>> {
        room_points_from_walls(home, point)
    }

    /// Guesses the furniture, inferred-wall-room, or explicit-room side that
    /// Java measures when dimension creation starts with a double click.
    pub fn measuring_dimension_line_at(
        home: &Home,
        point: glam::Vec2,
        margin_cm: f32,
        options: PlanSnappingOptions,
    ) -> Option<DimensionLine> {
        fn visible_at_level(home: &Home, level: Option<&ObjectId>) -> bool {
            match (&home.selected_level_id, level) {
                (Some(selected), Some(level)) => selected == level,
                (_, None) | (None, Some(_)) => true,
            }
        }

        fn between_points(
            points: &[glam::Vec2],
            pointer: glam::Vec2,
            margin_cm: f32,
            options: PlanSnappingOptions,
        ) -> Option<DimensionLine> {
            for index in 0..points.len() {
                let first = points[index];
                let second = points[(index + 1) % points.len()];
                let segment = second - first;
                let length_squared = segment.length_squared();
                if length_squared <= 0.01 {
                    continue;
                }
                let projection = ((pointer - first).dot(segment) / length_squared).clamp(0.0, 1.0);
                if pointer.distance_squared(first + segment * projection) > margin_cm * margin_cm {
                    continue;
                }
                let mut start = first;
                let mut end = second;
                let angle = (first.y - second.y).atan2(second.x - first.x);
                if !(-std::f32::consts::FRAC_PI_2..=std::f32::consts::FRAC_PI_2).contains(&angle) {
                    std::mem::swap(&mut start, &mut end);
                }
                if options.magnetism_enabled() {
                    let length = options
                        .unit
                        .magnetized_length_cm(length_squared.sqrt(), options.pixel_length_cm());
                    let direction = (end - start).normalize_or_zero();
                    end = start + direction * length;
                }
                return Some(DimensionLine {
                    id: ObjectId::generated("dimensionLine"),
                    properties: Default::default(),
                    x_start: start.x,
                    y_start: start.y,
                    elevation_start: 0.0,
                    x_end: end.x,
                    y_end: end.y,
                    elevation_end: 0.0,
                    offset: 0.0,
                    end_mark_size: 10.0,
                    pitch: 0.0,
                    length_style: None,
                    color: None,
                    visible_in_3d: false,
                    level_id: None,
                });
            }
            None
        }

        fn in_furniture(
            home: &Home,
            furniture: &[HomePieceOfFurniture],
            point: glam::Vec2,
            margin_cm: f32,
            options: PlanSnappingOptions,
        ) -> Option<DimensionLine> {
            for piece in furniture {
                if piece.visible && piece.plan_visible() && visible_at_level(home, piece.level_id.as_ref()) {
                    if let Some(line) = between_points(&piece.points(), point, margin_cm, options) {
                        return Some(line);
                    }
                    if let Some(line) =
                        in_furniture(home, &piece.children, point, margin_cm, options)
                    {
                        return Some(line);
                    }
                }
            }
            None
        }

        if let Some(line) = in_furniture(home, &home.furniture, point, margin_cm, options) {
            return Some(line);
        }
        let probes = [
            point,
            point + glam::Vec2::X * margin_cm,
            point - glam::Vec2::X * margin_cm,
            point + glam::Vec2::Y * margin_cm,
            point - glam::Vec2::Y * margin_cm,
        ];
        for probe in probes {
            if let Some(points) = Self::room_points_at(home, probe)
                && let Some(line) = between_points(&points, point, margin_cm, options)
            {
                return Some(line);
            }
        }
        home.rooms
            .iter()
            .filter(|room| visible_at_level(home, room.level_id.as_ref()))
            .find_map(|room| between_points(&room.points, point, margin_cm, options))
    }

    pub fn recompute_selected_room_points(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        point: glam::Vec2,
    ) -> bool {
        let Some(points) = Self::recomputed_room_points_at(home, point) else {
            return false;
        };
        let Some(room_index) = selected_room_index(home) else {
            return false;
        };
        let before = PlanState::capture(home);
        let room_id = home.rooms[room_index].id.clone();
        home.rooms[room_index].points = points;
        home.set_selected_items(vec![room_id]);
        home.modified = true;
        let after = PlanState::capture(home);
        history.post_edit(PlanStateEdit::new(
            before,
            after,
            PLAN_UNDO_RECOMPUTE_ROOM_POINTS_KEY,
        ));
        true
    }
}

fn selected_room_index(home: &Home) -> Option<usize> {
    let [selected] = home.selected_item_ids() else {
        return None;
    };
    home.rooms.iter().position(|room| &room.id == selected)
}

fn selected_room(home: &Home) -> Option<&Room> {
    selected_room_index(home).map(|index| &home.rooms[index])
}

fn closest_room_point(points: &[glam::Vec2], point: glam::Vec2, margin_cm: f32) -> Option<usize> {
    let margin_squared = margin_cm.max(0.0).powi(2);
    points
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            let distance = candidate.distance_squared(point);
            (distance <= margin_squared).then_some((index, distance))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(index, _)| index)
}

fn closest_room_segment(points: &[glam::Vec2], point: glam::Vec2) -> Option<usize> {
    (points.len() >= 3).then_some(())?;
    (0..points.len())
        .map(|index| {
            (
                index,
                distance_squared_to_segment(
                    point,
                    points[index],
                    points[(index + 1) % points.len()],
                ),
            )
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(index, _)| index)
}

fn distance_squared_to_segment(point: glam::Vec2, start: glam::Vec2, end: glam::Vec2) -> f32 {
    let segment = end - start;
    let length_squared = segment.length_squared();
    if length_squared <= f32::EPSILON {
        return point.distance_squared(start);
    }
    let amount = ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0);
    point.distance_squared(start + segment * amount)
}

fn polygon_contains_point(points: &[glam::Vec2], point: glam::Vec2) -> bool {
    polygon_from_points(points).is_some_and(|polygon| {
        polygon.contains(&Point::new(f64::from(point.x), f64::from(point.y)))
    })
}

fn room_points_from_walls(home: &Home, point: glam::Vec2) -> Option<Vec<glam::Vec2>> {
    let mut walls_area = MultiPolygon::<f64>(Vec::new());
    for wall in home
        .walls
        .iter()
        .filter(|wall| wall_at_selected_level(home, wall))
    {
        let Some(polygon) = polygon_from_points(&home.wall_plan_points(wall)) else {
            continue;
        };
        walls_area = walls_area.union(&MultiPolygon(vec![polygon]));
    }
    let point_geo = Point::new(f64::from(point.x), f64::from(point.y));
    let mut candidates = walls_area
        .0
        .iter()
        .flat_map(|polygon| polygon.interiors())
        .filter_map(|interior| {
            let candidate = Polygon::new(interior.clone(), Vec::new());
            candidate
                .contains(&point_geo)
                .then_some((candidate.unsigned_area(), candidate))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| left.0.total_cmp(&right.0));
    let (_, room_polygon) = candidates.into_iter().next()?;
    let mut room_area = MultiPolygon(vec![room_polygon]);

    let mut doors = Vec::new();
    collect_visible_ground_doors(home, &home.furniture, true, &mut doors);
    for piece in doors {
        let door_points = piece.points();
        let Some(door_polygon) = polygon_from_points(&door_points) else {
            continue;
        };
        let Some(current_room) = polygon_containing_point(&room_area, point_geo) else {
            continue;
        };
        let intersection_count = door_points
            .iter()
            .filter(|door_point| {
                current_room.contains(&Point::new(
                    f64::from(door_point.x),
                    f64::from(door_point.y),
                ))
            })
            .count();

        let mut doorstep = match &piece.kind {
            FurnitureKind::DoorOrWindow(door) if door.wall_cut_out_on_both_sides => {
                both_sides_doorstep(home, &walls_area, current_room, piece, door)
            }
            _ => None,
        };
        if doorstep.is_none() && intersection_count == 2 {
            doorstep = regular_doorstep(&walls_area, current_room, &door_polygon);
        }
        if let Some(doorstep) = doorstep.and_then(enlarge_doorstep) {
            room_area = room_area.union(&MultiPolygon(vec![doorstep]));
        }
    }
    polygon_containing_point(&room_area, point_geo).map(polygon_points)
}

fn polygon_from_points(points: &[glam::Vec2]) -> Option<Polygon<f64>> {
    if points.len() < 3
        || points
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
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

fn polygon_containing_point(area: &MultiPolygon<f64>, point: Point<f64>) -> Option<&Polygon<f64>> {
    area.0.iter().find(|polygon| polygon.contains(&point))
}

fn polygon_points(polygon: &Polygon<f64>) -> Vec<glam::Vec2> {
    polygon
        .exterior()
        .0
        .iter()
        .take(polygon.exterior().0.len().saturating_sub(1))
        .map(|coordinate| glam::Vec2::new(coordinate.x as f32, coordinate.y as f32))
        .collect()
}

fn collect_visible_ground_doors<'a>(
    home: &Home,
    furniture: &'a [HomePieceOfFurniture],
    ancestors_visible: bool,
    output: &mut Vec<&'a HomePieceOfFurniture>,
) {
    for piece in furniture {
        let visible = ancestors_visible && piece_visible_at_selected_level(home, piece);
        if !visible || piece.elevation != 0.0 {
            continue;
        }
        if matches!(piece.kind, FurnitureKind::Group) {
            collect_visible_ground_doors(home, &piece.children, true, output);
        } else if piece.door_or_window || matches!(piece.kind, FurnitureKind::DoorOrWindow(_)) {
            output.push(piece);
        }
    }
}

fn wall_at_selected_level(home: &Home, wall: &Wall) -> bool {
    let wall_level = wall
        .level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id));
    let selected_level = home
        .selected_level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id));
    match (wall.level_id.as_ref(), home.selected_level_id.as_ref()) {
        (None, None) => true,
        (Some(wall_id), Some(selected_id)) if wall_id == selected_id => true,
        _ => match (wall_level, selected_level) {
            (Some(wall_level), Some(selected_level)) => {
                wall_level.elevation == selected_level.elevation
                    && wall_level.elevation_index < selected_level.elevation_index
                    || wall_level.elevation < selected_level.elevation
                        && wall_level.elevation + wall_maximum_height(wall)
                            > selected_level.elevation
            }
            _ => false,
        },
    }
}

fn wall_maximum_height(wall: &Wall) -> f32 {
    wall.height
        .into_iter()
        .chain(wall.height_at_end)
        .max_by(f32::total_cmp)
        .unwrap_or(0.0)
}

fn piece_visible_at_selected_level(home: &Home, piece: &HomePieceOfFurniture) -> bool {
    if !piece.visible || !piece.plan_visible() {
        return false;
    }
    let piece_level = piece
        .level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id));
    if piece_level.is_some_and(|level| !level.viewable) {
        return false;
    }
    let selected_level = home
        .selected_level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id));
    match (piece.level_id.as_ref(), home.selected_level_id.as_ref()) {
        (None, None) => true,
        (Some(piece_id), Some(selected_id)) if piece_id == selected_id => true,
        _ => match (piece_level, selected_level) {
            (Some(piece_level), Some(selected_level)) => {
                piece_level.elevation == selected_level.elevation
                    && piece_level.elevation_index < selected_level.elevation_index
                    || piece_level.elevation < selected_level.elevation && {
                        let top = piece_level.elevation
                            + piece.elevation
                            + piece.height_in_plan.unwrap_or(piece.height);
                        if piece.staircase_cut_out_shape.is_some() {
                            top >= selected_level.elevation
                        } else {
                            top > selected_level.elevation
                        }
                    }
            }
            _ => false,
        },
    }
}

fn regular_doorstep(
    walls_area: &MultiPolygon<f64>,
    room: &Polygon<f64>,
    door: &Polygon<f64>,
) -> Option<Polygon<f64>> {
    let intersection = walls_area.intersection(&MultiPolygon(vec![door.clone()]));
    let mut points = quadrilateral_points(&intersection, false)?;
    let epsilon = 0.05_f64;
    for index in 0..points.len() - 1 {
        if point_touches_room(room, points[index], epsilon) {
            let in_point1 = index;
            let (in_point2, out_point1, out_point2) =
                if point_touches_room(room, points[index + 1], epsilon) {
                    (index + 1, (index + 3) % 4, (index + 2) % 4)
                } else {
                    ((index + 3) % 4, index + 1, index + 2)
                };
            points[out_point1].x = (points[out_point1].x + points[in_point1].x) / 2.0;
            points[out_point1].y = (points[out_point1].y + points[in_point1].y) / 2.0;
            points[out_point2].x = (points[out_point2].x + points[in_point2].x) / 2.0;
            points[out_point2].y = (points[out_point2].y + points[in_point2].y) / 2.0;
            return polygon_from_coords(&points);
        }
    }
    None
}

fn both_sides_doorstep(
    home: &Home,
    _walls_area: &MultiPolygon<f64>,
    room: &Polygon<f64>,
    piece: &HomePieceOfFurniture,
    door: &sh3d_core::DoorOrWindowData,
) -> Option<Polygon<f64>> {
    let piece_polygon = polygon_from_points(&piece.points())?;
    let mut intersection = MultiPolygon(Vec::new());
    for wall in home
        .walls
        .iter()
        .filter(|wall| wall_at_selected_level(home, wall) && piece_parallel_to_wall(piece, wall))
    {
        let wall_polygon = polygon_from_points(&home.wall_plan_points(wall))?;
        if wall_polygon.intersection(&piece_polygon).0.is_empty() {
            continue;
        }
        let deeper_points =
            furniture_points_with_plan_depth(piece, piece.depth + 4.0 * wall.thickness);
        let deeper_polygon = polygon_from_points(&deeper_points)?;
        intersection = intersection.union(&wall_polygon.intersection(&deeper_polygon));
    }
    let mut points = quadrilateral_points(&intersection, true)?;
    let middle_y = piece.depth * (-0.5 + door.wall_distance + door.wall_thickness / 2.0);
    let half_width = piece.width / 2.0;
    let middle_points = [
        transform_furniture_point(piece, glam::Vec2::new(-half_width, middle_y)),
        transform_furniture_point(piece, glam::Vec2::new(half_width, middle_y)),
    ];
    let epsilon = 0.05_f64;
    for index in 0..points.len() - 1 {
        if !point_touches_room(room, points[index], epsilon) {
            continue;
        }
        let in_point = index;
        let (out_point1, out_point2) = if point_touches_room(room, points[index + 1], epsilon) {
            ((index + 3) % 4, (index + 2) % 4)
        } else if point_touches_room(room, points[(index + 3) % 4], epsilon) {
            (index + 1, (index + 2) % 4)
        } else {
            break;
        };
        let first = coord_to_vec2(points[in_point]);
        let (near, far) = if first.distance_squared(middle_points[0])
            < first.distance_squared(middle_points[1])
        {
            (middle_points[0], middle_points[1])
        } else {
            (middle_points[1], middle_points[0])
        };
        points[out_point1] = vec2_to_coord(near);
        points[out_point2] = vec2_to_coord(far);
        return polygon_from_coords(&points);
    }
    None
}

fn quadrilateral_points(area: &MultiPolygon<f64>, remove_aligned: bool) -> Option<Vec<Coord<f64>>> {
    let [polygon] = area.0.as_slice() else {
        return None;
    };
    if !polygon.interiors().is_empty() {
        return None;
    }
    let mut points = polygon
        .exterior()
        .0
        .iter()
        .take(polygon.exterior().0.len().saturating_sub(1))
        .copied()
        .collect::<Vec<_>>();
    points.dedup();
    if remove_aligned {
        points = remove_aligned_points(points);
    }
    (points.len() == 4).then_some(points)
}

fn remove_aligned_points(points: Vec<Coord<f64>>) -> Vec<Coord<f64>> {
    let mut result = Vec::with_capacity(points.len());
    for point in points {
        if result.last() == Some(&point) {
            continue;
        }
        if result.len() > 1 {
            let start = result[result.len() - 2];
            let end = result[result.len() - 1];
            if point_line_distance_squared(point, start, end) < 0.0001 {
                *result.last_mut().expect("result has at least two points") = point;
                continue;
            }
        }
        result.push(point);
    }
    result
}

fn point_line_distance_squared(point: Coord<f64>, start: Coord<f64>, end: Coord<f64>) -> f64 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return (point.x - start.x).powi(2) + (point.y - start.y).powi(2);
    }
    let cross = dx * (start.y - point.y) - (start.x - point.x) * dy;
    cross * cross / length_squared
}

fn point_touches_room(room: &Polygon<f64>, point: Coord<f64>, epsilon: f64) -> bool {
    let half = epsilon / 2.0;
    let rectangle = Polygon::new(
        LineString::new(vec![
            Coord {
                x: point.x - half,
                y: point.y - half,
            },
            Coord {
                x: point.x + half,
                y: point.y - half,
            },
            Coord {
                x: point.x + half,
                y: point.y + half,
            },
            Coord {
                x: point.x - half,
                y: point.y + half,
            },
            Coord {
                x: point.x - half,
                y: point.y - half,
            },
        ]),
        Vec::new(),
    );
    room.intersects(&rectangle)
}

fn enlarge_doorstep(doorstep: Polygon<f64>) -> Option<Polygon<f64>> {
    let points = doorstep
        .exterior()
        .0
        .iter()
        .take(doorstep.exterior().0.len().saturating_sub(1))
        .copied()
        .collect::<Vec<_>>();
    let min_x = points.iter().map(|point| point.x).reduce(f64::min)?;
    let max_x = points.iter().map(|point| point.x).reduce(f64::max)?;
    let min_y = points.iter().map(|point| point.y).reduce(f64::min)?;
    let max_y = points.iter().map(|point| point.y).reduce(f64::max)?;
    let minimum_dimension = (max_x - min_x).min(max_y - min_y);
    if minimum_dimension <= f64::EPSILON {
        return None;
    }
    let center = Coord {
        x: (min_x + max_x) / 2.0,
        y: (min_y + max_y) / 2.0,
    };
    let scale = (minimum_dimension + 0.05) / minimum_dimension;
    polygon_from_coords(
        &points
            .into_iter()
            .map(|point| Coord {
                x: center.x + (point.x - center.x) * scale,
                y: center.y + (point.y - center.y) * scale,
            })
            .collect::<Vec<_>>(),
    )
}

fn polygon_from_coords(points: &[Coord<f64>]) -> Option<Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let mut coordinates = points.to_vec();
    if coordinates.first() != coordinates.last() {
        coordinates.push(coordinates[0]);
    }
    Some(Polygon::new(LineString::new(coordinates), Vec::new()))
}

fn piece_parallel_to_wall(piece: &HomePieceOfFurniture, wall: &Wall) -> bool {
    let wall_angle = if wall.arc_extent.is_none() {
        let delta = glam::Vec2::new(wall.x_end - wall.x_start, wall.y_end - wall.y_start);
        if delta == glam::Vec2::ZERO {
            return false;
        }
        f64::from(delta.y).atan2(f64::from(delta.x))
    } else {
        let center = wall.arc_circle_center();
        std::f64::consts::FRAC_PI_2
            + f64::from(center.y - piece.y).atan2(f64::from(center.x - piece.x))
    };
    let difference = (wall_angle - f64::from(piece.angle)).abs() % std::f64::consts::PI;
    let margin = if wall.arc_extent.is_none() {
        std::f64::consts::PI / 180.0
    } else {
        std::f64::consts::PI / 18.0
    };
    difference <= margin || std::f64::consts::PI - difference <= margin
}

fn furniture_points_with_plan_depth(
    piece: &HomePieceOfFurniture,
    plan_depth: f32,
) -> [glam::Vec2; 4] {
    let half_width = piece.width_in_plan.unwrap_or(piece.width) / 2.0;
    let half_depth = plan_depth / 2.0;
    [
        glam::Vec2::new(-half_width, -half_depth),
        glam::Vec2::new(half_width, -half_depth),
        glam::Vec2::new(half_width, half_depth),
        glam::Vec2::new(-half_width, half_depth),
    ]
    .map(|point| transform_furniture_point(piece, point))
}

fn transform_furniture_point(piece: &HomePieceOfFurniture, point: glam::Vec2) -> glam::Vec2 {
    let (sin, cos) = piece.angle.sin_cos();
    glam::Vec2::new(
        piece.x + point.x * cos - point.y * sin,
        piece.y + point.x * sin + point.y * cos,
    )
}

fn coord_to_vec2(point: Coord<f64>) -> glam::Vec2 {
    glam::Vec2::new(point.x as f32, point.y as f32)
}

fn vec2_to_coord(point: glam::Vec2) -> Coord<f64> {
    Coord {
        x: f64::from(point.x),
        y: f64::from(point.y),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Furniture,
    Wall,
    Room,
    Polyline,
    DimensionLine,
    Label,
    Compass,
    TopCamera,
    ObserverCamera,
}

fn item_kind(home: &Home, id: &ObjectId) -> Option<ItemKind> {
    home.furniture
        .iter()
        .any(|item| &item.id == id)
        .then_some(ItemKind::Furniture)
        .or_else(|| {
            home.walls
                .iter()
                .any(|item| &item.id == id)
                .then_some(ItemKind::Wall)
        })
        .or_else(|| {
            home.rooms
                .iter()
                .any(|item| &item.id == id)
                .then_some(ItemKind::Room)
        })
        .or_else(|| {
            home.polylines
                .iter()
                .any(|item| &item.id == id)
                .then_some(ItemKind::Polyline)
        })
        .or_else(|| {
            home.dimension_lines
                .iter()
                .any(|item| &item.id == id)
                .then_some(ItemKind::DimensionLine)
        })
        .or_else(|| {
            home.labels
                .iter()
                .any(|item| &item.id == id)
                .then_some(ItemKind::Label)
        })
        .or_else(|| (&home.compass.id == id).then_some(ItemKind::Compass))
        .or_else(|| (&home.top_camera.id == id).then_some(ItemKind::TopCamera))
        .or_else(|| (&home.observer_camera.id == id).then_some(ItemKind::ObserverCamera))
}

fn item_match_count(home: &Home, id: &ObjectId) -> usize {
    home.furniture.iter().filter(|item| &item.id == id).count()
        + home.walls.iter().filter(|item| &item.id == id).count()
        + home.rooms.iter().filter(|item| &item.id == id).count()
        + home.polylines.iter().filter(|item| &item.id == id).count()
        + home
            .dimension_lines
            .iter()
            .filter(|item| &item.id == id)
            .count()
        + home.labels.iter().filter(|item| &item.id == id).count()
        + usize::from(&home.compass.id == id)
        + usize::from(&home.top_camera.id == id)
        + usize::from(&home.observer_camera.id == id)
}

fn validate_item_ids(home: &Home, ids: &[ObjectId]) -> Result<(), PlanEditControllerError> {
    for id in ids {
        match item_match_count(home, id) {
            0 => return Err(PlanEditControllerError::UnknownItem(id.clone())),
            1 => {}
            _ => return Err(PlanEditControllerError::AmbiguousItem(id.clone())),
        }
    }
    Ok(())
}

fn validate_new_ids(home: &Home, ids: &[ObjectId]) -> Result<(), PlanEditControllerError> {
    let mut unique = HashSet::new();
    for id in ids {
        if item_match_count(home, id) != 0 || !unique.insert(id.clone()) {
            return Err(PlanEditControllerError::DuplicateItemId(id.clone()));
        }
    }
    Ok(())
}

fn is_deletable(home: &Home, id: &ObjectId) -> bool {
    !matches!(
        item_kind(home, id),
        None | Some(ItemKind::Compass | ItemKind::TopCamera | ItemKind::ObserverCamera)
    )
}

fn is_part_of_base_plan(home: &Home, id: &ObjectId) -> bool {
    match item_kind(home, id) {
        Some(ItemKind::Furniture) => find_piece(&home.furniture, id)
            .is_some_and(|piece| !piece.movable || piece.door_or_window),
        Some(ItemKind::TopCamera | ItemKind::ObserverCamera) | None => false,
        Some(_) => true,
    }
}

fn item_level_id<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a ObjectId> {
    if let Some(piece) = find_piece(&home.furniture, id) {
        return piece.level_id.as_ref();
    }
    if let Some(item) = home.walls.iter().find(|item| item.id == *id) {
        return item.level_id.as_ref();
    }
    if let Some(item) = home.rooms.iter().find(|item| item.id == *id) {
        return item.level_id.as_ref();
    }
    if let Some(item) = home.polylines.iter().find(|item| item.id == *id) {
        return item.level_id.as_ref();
    }
    if let Some(item) = home.dimension_lines.iter().find(|item| item.id == *id) {
        return item.level_id.as_ref();
    }
    if let Some(item) = home.labels.iter().find(|item| item.id == *id) {
        return item.level_id.as_ref();
    }
    None
}

fn closest_free_endpoint(wall: &Wall, point: glam::Vec2) -> Option<WallEndpoint> {
    let start = wall.wall_at_start_id.is_none().then_some((
        WallEndpoint::Start,
        glam::Vec2::new(wall.x_start, wall.y_start).distance_squared(point),
    ));
    let end = wall.wall_at_end_id.is_none().then_some((
        WallEndpoint::End,
        glam::Vec2::new(wall.x_end, wall.y_end).distance_squared(point),
    ));
    match (start, end) {
        (Some(start), Some(end)) => Some(if start.1 < end.1 { start.0 } else { end.0 }),
        (Some(start), None) => Some(start.0),
        (None, Some(end)) => Some(end.0),
        (None, None) => None,
    }
}

fn line_intersection(
    first_start: glam::Vec2,
    first_end: glam::Vec2,
    second_start: glam::Vec2,
    second_end: glam::Vec2,
) -> Option<glam::Vec2> {
    let first = first_end - first_start;
    let second = second_end - second_start;
    let cross = first.perp_dot(second);
    if cross.abs() <= 1E-6 {
        return None;
    }
    let t = (second_start - first_start).perp_dot(second) / cross;
    let intersection = first_start + first * t;
    intersection.is_finite().then_some(intersection)
}

fn collinear_join_point(first: &Wall, second: &Wall) -> Option<glam::Vec2> {
    let start = glam::Vec2::new(first.x_start, first.y_start);
    let end = glam::Vec2::new(first.x_end, first.y_end);
    let other_start = glam::Vec2::new(second.x_start, second.y_start);
    let other_end = glam::Vec2::new(second.x_end, second.y_end);
    let direction = other_end - other_start;
    let length2 = direction.length_squared();
    if length2 <= f32::EPSILON
        || [start, end]
            .iter()
            .any(|point| direction.perp_dot(*point - other_start).powi(2) / length2 >= 1E-2)
    {
        return None;
    }
    match (
        second.wall_at_start_id.is_none(),
        second.wall_at_end_id.is_none(),
    ) {
        (true, false) => Some(other_start),
        (false, true) => Some(other_end),
        (true, true) => {
            let distance = |point: glam::Vec2| {
                let t = ((point - other_start).dot(direction) / length2).clamp(0.0, 1.0);
                point.distance_squared(other_start + direction * t)
            };
            let (start_distance, end_distance) = (distance(start), distance(end));
            if start_distance <= 1E-2 || end_distance <= 1E-2 {
                return None;
            }
            let point = if first.wall_at_end_id.is_some()
                || first.wall_at_start_id.is_none() && start_distance <= end_distance
            {
                start
            } else {
                end
            };
            Some(
                if point.distance_squared(other_start) < point.distance_squared(other_end) {
                    other_start
                } else {
                    other_end
                },
            )
        }
        _ => None,
    }
}

fn wall_middle_point(start: glam::Vec2, end: glam::Vec2, arc_extent: Option<f32>) -> glam::Vec2 {
    let Some(extent) = arc_extent.filter(|extent| extent.abs() > 1E-6) else {
        return (start + end) * 0.5;
    };
    let chord = end - start;
    let tangent = (extent / 2.0).tan();
    if chord.length_squared() <= f32::EPSILON || tangent.abs() <= 1E-6 {
        return (start + end) * 0.5;
    }
    let center = (start + end) * 0.5 + glam::Vec2::new(-chord.y, chord.x) * (0.5 / tangent);
    let radius = start - center;
    let angle = extent / 2.0;
    center
        + glam::Vec2::new(
            radius.x * angle.cos() - radius.y * angle.sin(),
            radius.x * angle.sin() + radius.y * angle.cos(),
        )
}

fn default_plan_text_style() -> TextStyle {
    TextStyle {
        font_name: None,
        font_size: 18.0,
        bold: false,
        italic: false,
        alignment: TextAlignment::Center,
    }
}

fn selected_text_style_values(
    home: &Home,
    selected: &[ObjectId],
    operation: FurnitureTextStyleOperation,
) -> Vec<bool> {
    let style_value = |style: Option<&TextStyle>| {
        let style = style.cloned().unwrap_or_else(default_plan_text_style);
        match operation {
            FurnitureTextStyleOperation::ToggleBold => style.bold,
            FurnitureTextStyleOperation::ToggleItalic => style.italic,
            FurnitureTextStyleOperation::Scale(_) => false,
        }
    };
    let mut values = Vec::new();
    for id in selected {
        if let Some(piece) = find_piece(&home.furniture, id)
            && piece.visible
        {
            values.push(style_value(piece.name_style.as_ref()));
        }
        if let Some(room) = home.rooms.iter().find(|room| room.id == *id) {
            values.push(style_value(room.name_style.as_ref()));
            values.push(style_value(room.area_style.as_ref()));
        }
        if let Some(line) = home.dimension_lines.iter().find(|line| line.id == *id) {
            values.push(style_value(line.length_style.as_ref()));
        }
        if let Some(label) = home.labels.iter().find(|label| label.id == *id) {
            values.push(style_value(label.style.as_ref()));
        }
    }
    values
}

fn apply_text_style_operation(
    target: &mut Option<TextStyle>,
    operation: FurnitureTextStyleOperation,
    toggled: Option<bool>,
) {
    let mut style = target.clone().unwrap_or_else(default_plan_text_style);
    match operation {
        FurnitureTextStyleOperation::ToggleBold => {
            style.bold = toggled.expect("toggle value computed")
        }
        FurnitureTextStyleOperation::ToggleItalic => {
            style.italic = toggled.expect("toggle value computed")
        }
        FurnitureTextStyleOperation::Scale(factor) => {
            style.font_size = (style.font_size * factor).round()
        }
    }
    *target = Some(style);
}

fn flip_text_alignment(style: &mut Option<TextStyle>) {
    if let Some(style) = style {
        style.alignment = match style.alignment {
            TextAlignment::Left => TextAlignment::Right,
            TextAlignment::Right => TextAlignment::Left,
            TextAlignment::Center => TextAlignment::Center,
        };
    }
}

fn flip_furniture_names(
    piece: &mut HomePieceOfFurniture,
    horizontal: bool,
    metrics: &dyn Fn(&str, Option<&TextStyle>, f32) -> f32,
) {
    if horizontal {
        piece.name_x_offset = -piece.name_x_offset;
        flip_text_alignment(&mut piece.name_style);
    } else {
        piece.name_y_offset = -piece.name_y_offset;
        if piece.name_x_offset != 0.0 || piece.name_y_offset != 0.0 {
            let base = metrics(&piece.name, piece.name_style.as_ref(), 18.0);
            piece.name_x_offset -= base * piece.name_angle.sin();
            piece.name_y_offset -= base * piece.name_angle.cos();
        }
        piece.name_angle = (-piece.name_angle).rem_euclid(std::f32::consts::TAU);
    }
    for child in &mut piece.children {
        flip_furniture_names(child, horizontal, metrics);
    }
}

fn selected_item_points(home: &Home, id: &ObjectId) -> Vec<glam::Vec2> {
    if home.compass.id == *id {
        let center = glam::Vec2::new(home.compass.x, home.compass.y);
        let radius = glam::Vec2::splat(home.compass.diameter / 2.0);
        return vec![center - radius, center + radius];
    }
    if let Some(piece) = find_piece(&home.furniture, id) {
        return piece.points().to_vec();
    }
    if let Some(wall) = home.walls.iter().find(|item| item.id == *id) {
        return home.wall_plan_points(wall);
    }
    if let Some(room) = home.rooms.iter().find(|item| item.id == *id) {
        return room.points.clone();
    }
    if let Some(polyline) = home.polylines.iter().find(|item| item.id == *id) {
        return polyline.points.clone();
    }
    if let Some(line) = home.dimension_lines.iter().find(|item| item.id == *id) {
        let start = glam::Vec2::new(line.x_start, line.y_start);
        let end = glam::Vec2::new(line.x_end, line.y_end);
        let angle = if start == end && line.elevation_start != line.elevation_end {
            line.pitch
        } else {
            (end.y - start.y).atan2(end.x - start.x)
        };
        let offset = glam::Vec2::new(-angle.sin(), angle.cos()) * line.offset;
        return vec![start, start + offset, end + offset, end];
    }
    if let Some(label) = home.labels.iter().find(|item| item.id == *id) {
        return vec![glam::Vec2::new(label.x, label.y)];
    }
    Vec::new()
}

fn mirror_points(points: &mut [glam::Vec2], axis: f32, horizontally: bool) {
    for point in points {
        if horizontally {
            point.x = axis * 2.0 - point.x;
        } else {
            point.y = axis * 2.0 - point.y;
        }
    }
}

fn selectable_viewable_item_ids(home: &Home) -> Vec<ObjectId> {
    let level_is_viewable = |level_id: Option<&ObjectId>| {
        level_id.is_none_or(|level_id| {
            home.levels
                .iter()
                .find(|level| &level.id == level_id)
                .is_some_and(|level| level.viewable)
        })
    };
    let mut items = Vec::new();

    if !home.base_plan_locked {
        items.extend(
            home.walls
                .iter()
                .filter(|item| level_is_viewable(item.level_id.as_ref()))
                .map(|item| item.id.clone()),
        );
        items.extend(
            home.rooms
                .iter()
                .filter(|item| level_is_viewable(item.level_id.as_ref()))
                .map(|item| item.id.clone()),
        );
        items.extend(
            home.dimension_lines
                .iter()
                .filter(|item| level_is_viewable(item.level_id.as_ref()))
                .map(|item| item.id.clone()),
        );
        items.extend(
            home.polylines
                .iter()
                .filter(|item| level_is_viewable(item.level_id.as_ref()))
                .map(|item| item.id.clone()),
        );
        items.extend(
            home.labels
                .iter()
                .filter(|item| level_is_viewable(item.level_id.as_ref()))
                .map(|item| item.id.clone()),
        );
    }

    items.extend(
        home.furniture
            .iter()
            .filter(|piece| {
                piece.visible
                    && piece.plan_visible()
                    && level_is_viewable(piece.level_id.as_ref())
                    && (!home.base_plan_locked || piece.movable && !piece.door_or_window)
            })
            .map(|piece| piece.id.clone()),
    );
    if !home.base_plan_locked && home.compass.visible {
        items.push(home.compass.id.clone());
    }
    items
}

/// Moves `ids` by the magnetized `delta` and, when the moving selection is a
/// single piece of furniture, applies Java's wall / door-window / elevation
/// magnetism on top (`PlanController.getFurnitureToWallMove` and its
/// callers). Shared by plain move drags and duplication drags: both retarget
/// one gesture at whichever items are currently "live" — the originals, or
/// their duplicates once duplication is active — exactly like
/// `SelectionMoveState` reassigns `movedPieceOfFurniture` to the duplicate
/// when duplication turns on.
fn apply_move_delta(
    home: &mut Home,
    ids: &[ObjectId],
    drag_start_cm: glam::Vec2,
    delta: glam::Vec2,
    requested_delta: glam::Vec2,
    drag_current_cm: glam::Vec2,
    options: PlanSnappingOptions,
) -> Option<PlanSnap> {
    move_items(home, ids, delta.x, delta.y);

    let mut feedback = (delta != requested_delta).then_some(PlanSnap {
        original_point_cm: drag_current_cm,
        point_cm: drag_start_cm + delta,
        target: PlanSnapTarget::AngleAndLength,
        tolerance_cm: options.pixel_length_cm(),
    });
    if ids.len() == 1
        && item_kind(home, &ids[0]) == Some(ItemKind::Furniture)
        && let Some(piece) = find_piece(&home.furniture, &ids[0])
        && let Some(snapped) = PlanSnapService::furniture_to_wall(
            home,
            &ids[0],
            glam::Vec2::new(piece.x, piece.y),
            drag_start_cm + delta,
            options,
        )
    {
        let piece = find_piece_mut(&mut home.furniture, &ids[0])
            .expect("the immutable lookup immediately above found this piece");
        piece.x = snapped.center_cm.x;
        piece.y = snapped.center_cm.y;
        piece.angle = snapped.angle_radians;
        piece.depth = snapped.depth_cm;
        piece.elevation = snapped.elevation_cm;
        if let FurnitureKind::DoorOrWindow(window) = &mut piece.kind {
            window.bound_to_wall = snapped.bound_to_wall;
        }
        feedback = Some(PlanSnap {
            original_point_cm: drag_current_cm,
            point_cm: snapped.center_cm,
            target: snapped.target,
            tolerance_cm: options.model_tolerance_cm(crate::JAVA_PLAN_SNAP_MARGIN_PX),
        });
    }
    feedback
}

fn move_items(home: &mut Home, ids: &[ObjectId], dx: f32, dy: f32) {
    let selected = ids.iter().cloned().collect::<HashSet<_>>();
    for id in ids {
        if let Some(piece) = home.furniture.iter_mut().find(|piece| &piece.id == id) {
            move_piece(piece, dx, dy);
        } else if home.walls.iter().any(|wall| &wall.id == id) {
            move_wall(home, id, dx, dy, &selected);
        } else if let Some(room) = home.rooms.iter_mut().find(|room| &room.id == id) {
            for point in &mut room.points {
                point.x += dx;
                point.y += dy;
            }
        } else if let Some(polyline) = home.polylines.iter_mut().find(|item| &item.id == id) {
            for point in &mut polyline.points {
                point.x += dx;
                point.y += dy;
            }
        } else if let Some(line) = home.dimension_lines.iter_mut().find(|item| &item.id == id) {
            line.x_start += dx;
            line.y_start += dy;
            line.x_end += dx;
            line.y_end += dy;
        } else if let Some(label) = home.labels.iter_mut().find(|item| &item.id == id) {
            label.x += dx;
            label.y += dy;
        } else if home.compass.id == *id {
            home.compass.x += dx;
            home.compass.y += dy;
        } else if home.top_camera.id == *id {
            home.top_camera.x += dx;
            home.top_camera.y += dy;
        } else if home.observer_camera.id == *id {
            home.observer_camera.x += dx;
            home.observer_camera.y += dy;
        }
    }
}

fn move_piece(piece: &mut HomePieceOfFurniture, dx: f32, dy: f32) {
    piece.x += dx;
    piece.y += dy;
    for child in &mut piece.children {
        move_piece(child, dx, dy);
    }
}

fn move_wall(home: &mut Home, id: &ObjectId, dx: f32, dy: f32, selected: &HashSet<ObjectId>) {
    let index = home
        .walls
        .iter()
        .position(|wall| &wall.id == id)
        .expect("validated selected wall must still exist");
    let (x_start, y_start, x_end, y_end, start_neighbor, end_neighbor) = {
        let wall = &home.walls[index];
        (
            wall.x_start,
            wall.y_start,
            wall.x_end,
            wall.y_end,
            wall.wall_at_start_id.clone(),
            wall.wall_at_end_id.clone(),
        )
    };
    home.walls[index].x_start += dx;
    home.walls[index].y_start += dy;
    if let Some(neighbor) = start_neighbor.filter(|neighbor| !selected.contains(neighbor)) {
        move_joined_endpoint(
            &mut home.walls,
            &neighbor,
            id,
            x_start,
            y_start,
            x_start + dx,
            y_start + dy,
        );
    }
    home.walls[index].x_end += dx;
    home.walls[index].y_end += dy;
    if let Some(neighbor) = end_neighbor.filter(|neighbor| !selected.contains(neighbor)) {
        move_joined_endpoint(
            &mut home.walls,
            &neighbor,
            id,
            x_end,
            y_end,
            x_end + dx,
            y_end + dy,
        );
    }
}

fn move_joined_endpoint(
    walls: &mut [Wall],
    neighbor_id: &ObjectId,
    moved_id: &ObjectId,
    old_x: f32,
    old_y: f32,
    new_x: f32,
    new_y: f32,
) {
    let Some(neighbor) = walls.iter_mut().find(|wall| &wall.id == neighbor_id) else {
        return;
    };
    let joined_at_start = neighbor.wall_at_start_id.as_ref() == Some(moved_id);
    let joined_at_end = neighbor.wall_at_end_id.as_ref() == Some(moved_id);
    if joined_at_start && (!joined_at_end || neighbor.x_start == old_x && neighbor.y_start == old_y)
    {
        neighbor.x_start = new_x;
        neighbor.y_start = new_y;
    } else if joined_at_end
        && (!joined_at_start || neighbor.x_end == old_x && neighbor.y_end == old_y)
    {
        neighbor.x_end = new_x;
        neighbor.y_end = new_y;
    }
}

fn validate_wall_creations(
    home: &Home,
    creations: &[WallCreation],
) -> Result<(), PlanEditControllerError> {
    let ids = creations
        .iter()
        .map(|creation| creation.wall.id.clone())
        .collect::<Vec<_>>();
    validate_new_ids(home, &ids)?;
    let available = home
        .walls
        .iter()
        .map(|wall| wall.id.clone())
        .chain(ids.iter().cloned())
        .collect::<HashSet<_>>();
    for creation in creations {
        for target in [
            creation.join_start_to.as_ref(),
            creation.join_end_to.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if target.wall_id == creation.wall.id {
                return Err(PlanEditControllerError::SelfJoin(creation.wall.id.clone()));
            }
            if !available.contains(&target.wall_id) {
                return Err(PlanEditControllerError::JoinedWallNotFound(
                    target.wall_id.clone(),
                ));
            }
        }
    }
    Ok(())
}

fn connect_wall_endpoint(
    walls: &mut [Wall],
    source_id: &ObjectId,
    source_endpoint: WallEndpoint,
    target: &WallEndpointRef,
) -> Result<(), PlanEditControllerError> {
    let source_index = walls
        .iter()
        .position(|wall| &wall.id == source_id)
        .ok_or_else(|| PlanEditControllerError::JoinedWallNotFound(source_id.clone()))?;
    let target_index = walls
        .iter()
        .position(|wall| wall.id == target.wall_id)
        .ok_or_else(|| PlanEditControllerError::JoinedWallNotFound(target.wall_id.clone()))?;
    if source_index == target_index {
        return Err(PlanEditControllerError::SelfJoin(source_id.clone()));
    }
    let (source, target_wall) = two_mut(walls, source_index, target_index);
    ensure_endpoint_available(source, source_endpoint, &target.wall_id)?;
    ensure_endpoint_available(target_wall, target.endpoint, source_id)?;
    let (x, y) = endpoint_position(target_wall, target.endpoint);
    set_endpoint_position(source, source_endpoint, x, y);
    set_endpoint_link(source, source_endpoint, Some(target.wall_id.clone()));
    set_endpoint_link(target_wall, target.endpoint, Some(source_id.clone()));
    Ok(())
}

fn two_mut<T>(items: &mut [T], first: usize, second: usize) -> (&mut T, &mut T) {
    if first < second {
        let (left, right) = items.split_at_mut(second);
        (&mut left[first], &mut right[0])
    } else {
        let (left, right) = items.split_at_mut(first);
        (&mut right[0], &mut left[second])
    }
}

fn ensure_endpoint_available(
    wall: &Wall,
    endpoint: WallEndpoint,
    expected: &ObjectId,
) -> Result<(), PlanEditControllerError> {
    if endpoint_link(wall, endpoint).is_none_or(|joined| joined == expected) {
        Ok(())
    } else {
        Err(PlanEditControllerError::EndpointOccupied {
            wall_id: wall.id.clone(),
            endpoint,
        })
    }
}

fn endpoint_link(wall: &Wall, endpoint: WallEndpoint) -> Option<&ObjectId> {
    match endpoint {
        WallEndpoint::Start => wall.wall_at_start_id.as_ref(),
        WallEndpoint::End => wall.wall_at_end_id.as_ref(),
    }
}

fn set_endpoint_link(wall: &mut Wall, endpoint: WallEndpoint, joined: Option<ObjectId>) {
    match endpoint {
        WallEndpoint::Start => wall.wall_at_start_id = joined,
        WallEndpoint::End => wall.wall_at_end_id = joined,
    }
}

fn endpoint_position(wall: &Wall, endpoint: WallEndpoint) -> (f32, f32) {
    match endpoint {
        WallEndpoint::Start => (wall.x_start, wall.y_start),
        WallEndpoint::End => (wall.x_end, wall.y_end),
    }
}

fn set_endpoint_position(wall: &mut Wall, endpoint: WallEndpoint, x: f32, y: f32) {
    match endpoint {
        WallEndpoint::Start => {
            wall.x_start = x;
            wall.y_start = y;
        }
        WallEndpoint::End => {
            wall.x_end = x;
            wall.y_end = y;
        }
    }
}

fn validate_handle_drag(drag: &PlanHandleDrag) -> Result<(), PlanEditControllerError> {
    if [
        drag.handle_position_cm.x,
        drag.handle_position_cm.y,
        drag.start_pointer_cm.x,
        drag.start_pointer_cm.y,
        drag.current_pointer_cm.x,
        drag.current_pointer_cm.y,
        drag.pixels_per_centimeter,
    ]
    .into_iter()
    .any(|value| !value.is_finite())
        || drag.pixels_per_centimeter <= 0.0
    {
        return Err(PlanEditControllerError::NonFiniteHandleDrag);
    }
    Ok(())
}

fn apply_handle_drag(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    match drag.target_kind {
        PlanHandleTargetKind::Furniture => apply_furniture_handle(home, drag),
        PlanHandleTargetKind::Wall => apply_wall_handle(home, drag),
        PlanHandleTargetKind::Room => apply_room_handle(home, drag),
        PlanHandleTargetKind::Polyline => apply_polyline_handle(home, drag),
        PlanHandleTargetKind::DimensionLine => apply_dimension_handle(home, drag),
        PlanHandleTargetKind::Label => apply_label_handle(home, drag),
        PlanHandleTargetKind::Compass => apply_compass_handle(home, drag),
    }
}

fn apply_handle_drag_with_snapping(
    home: &mut Home,
    drag: &PlanHandleDrag,
    options: PlanSnappingOptions,
) -> Result<(bool, Option<PlanSnap>), PlanEditControllerError> {
    let mut effective = drag.clone();
    effective.magnetism_enabled = options.magnetism_enabled();
    effective.alignment_activated = options.alignment_activated;
    effective.pixels_per_centimeter = options.pixels_per_centimeter.max(f32::EPSILON);
    let mut feedback = snap_handle_pointer(home, &mut effective, options)?;
    let original_home = home.clone();
    let changed = apply_handle_drag(home, &effective)?;
    if changed {
        let scalar_feedback = magnetize_handle_result(home, &original_home, &effective, options)?;
        if scalar_feedback.is_some() {
            feedback = scalar_feedback;
        }
    }
    Ok((changed, feedback))
}

fn snap_handle_pointer(
    home: &Home,
    drag: &mut PlanHandleDrag,
    options: PlanSnappingOptions,
) -> Result<Option<PlanSnap>, PlanEditControllerError> {
    if drag.operation != PlanHandleOperationKind::Resize {
        return Ok(None);
    }
    let requested = adjusted_pointer(drag);
    let snap = match drag.target_kind {
        PlanHandleTargetKind::Wall => {
            let wall = home
                .walls
                .iter()
                .find(|wall| wall.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let opposite = match drag.point_index {
                Some(0) => glam::Vec2::new(wall.x_end, wall.y_end),
                Some(1) => glam::Vec2::new(wall.x_start, wall.y_start),
                _ => return Err(PlanEditControllerError::MissingHandlePoint),
            };
            PlanSnapService::wall_endpoint(home, Some(&wall.id), opposite, requested, options)
        }
        PlanHandleTargetKind::Room => {
            let room = home
                .rooms
                .iter()
                .find(|room| room.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let index = drag
                .point_index
                .ok_or(PlanEditControllerError::MissingHandlePoint)?;
            if index >= room.points.len() || room.points.is_empty() {
                return Err(PlanEditControllerError::MissingHandlePoint);
            }
            let previous = room.points[(index + room.points.len() - 1) % room.points.len()];
            PlanSnapService::room_point(
                home,
                Some(&room.id),
                Some(index),
                previous,
                requested,
                options,
            )
        }
        PlanHandleTargetKind::Polyline => {
            let polyline = home
                .polylines
                .iter()
                .find(|polyline| polyline.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let index = drag
                .point_index
                .ok_or(PlanEditControllerError::MissingHandlePoint)?;
            if index >= polyline.points.len() || polyline.points.len() < 2 {
                return Err(PlanEditControllerError::MissingHandlePoint);
            }
            let previous = polyline.points[if index == 0 { 1 } else { index - 1 }];
            let point = if options.magnetism_enabled() || options.alignment_activated {
                PlanSnapService::angle_and_length(previous, requested, options)
            } else {
                requested
            };
            (point != requested).then_some(PlanSnap {
                original_point_cm: requested,
                point_cm: point,
                target: PlanSnapTarget::AngleAndLength,
                tolerance_cm: options.pixel_length_cm(),
            })
        }
        PlanHandleTargetKind::DimensionLine if drag.point_index.is_some() => {
            let line = home
                .dimension_lines
                .iter()
                .find(|line| line.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let opposite = match drag.point_index {
                Some(0) => glam::Vec2::new(line.x_end, line.y_end),
                Some(1) => glam::Vec2::new(line.x_start, line.y_start),
                _ => return Err(PlanEditControllerError::MissingHandlePoint),
            };
            let point = if options.magnetism_enabled() || options.alignment_activated {
                PlanSnapService::angle_and_length(opposite, requested, options)
            } else {
                requested
            };
            (point != requested).then_some(PlanSnap {
                original_point_cm: requested,
                point_cm: point,
                target: PlanSnapTarget::AngleAndLength,
                tolerance_cm: options.pixel_length_cm(),
            })
        }
        _ => None,
    };
    if let Some(snapped) = &snap {
        let pointer_offset = drag.start_pointer_cm - drag.handle_position_cm;
        drag.current_pointer_cm = snapped.point_cm + pointer_offset;
    }
    Ok(snap)
}

fn magnetize_handle_result(
    home: &mut Home,
    original_home: &Home,
    drag: &PlanHandleDrag,
    options: PlanSnappingOptions,
) -> Result<Option<PlanSnap>, PlanEditControllerError> {
    if !options.magnetism_enabled() {
        return Ok(None);
    }
    let requested_point = adjusted_pointer(drag);
    match (drag.target_kind, drag.operation) {
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::Elevate) => {
            let requested = find_piece(&home.furniture, &drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?
                .elevation;
            let (elevation, target) =
                PlanSnapService::furniture_elevation_cm(home, &drag.target_id, requested, options);
            find_piece_mut(&mut home.furniture, &drag.target_id)
                .expect("the immutable lookup immediately above found this piece")
                .elevation = elevation.clamp(0.0, 10_000.0);
            Ok((elevation != requested).then_some(PlanSnap {
                original_point_cm: requested_point,
                point_cm: requested_point + glam::Vec2::new(0.0, requested - elevation),
                target: target.unwrap_or(PlanSnapTarget::AngleAndLength),
                tolerance_cm: options.pixel_length_cm(),
            }))
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::ResizeHeight) => {
            let piece = find_piece_mut(&mut home.furniture, &drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let requested = piece.height;
            let height = PlanSnapService::length_cm(requested, options).max(0.1);
            if height != requested {
                piece.height = height;
                return Ok(Some(length_feedback(
                    requested_point,
                    requested,
                    height,
                    options,
                )));
            }
            Ok(None)
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::Resize) => {
            magnetize_furniture_resize(home, original_home, drag, options)
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::Elevate) => {
            let line = home
                .dimension_lines
                .iter_mut()
                .find(|line| line.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let requested = line.elevation_start;
            let elevation = PlanSnapService::length_cm(requested, options)
                .clamp(0.0, (line.elevation_end - 0.1).max(0.0));
            line.elevation_start = elevation;
            Ok((elevation != requested).then_some(length_feedback(
                requested_point,
                requested,
                elevation,
                options,
            )))
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::ResizeHeight) => {
            let line = home
                .dimension_lines
                .iter_mut()
                .find(|line| line.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let requested = (line.elevation_end - line.elevation_start).max(0.1);
            let height = PlanSnapService::length_cm(requested, options).max(0.1);
            line.elevation_end = line.elevation_start + height;
            Ok((height != requested).then_some(length_feedback(
                requested_point,
                requested,
                height,
                options,
            )))
        }
        (PlanHandleTargetKind::Label, PlanHandleOperationKind::Elevate) => {
            let label = home
                .labels
                .iter_mut()
                .find(|label| label.id == drag.target_id)
                .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
            let requested = label.elevation;
            let elevation = PlanSnapService::length_cm(requested, options).clamp(0.0, 10_000.0);
            label.elevation = elevation;
            Ok((elevation != requested).then_some(length_feedback(
                requested_point,
                requested,
                elevation,
                options,
            )))
        }
        (PlanHandleTargetKind::Compass, PlanHandleOperationKind::Resize) => {
            let requested = home.compass.diameter;
            let diameter = PlanSnapService::length_cm(requested, options).clamp(0.1, 10_000.0);
            home.compass.diameter = diameter;
            Ok((diameter != requested).then_some(length_feedback(
                requested_point,
                requested,
                diameter,
                options,
            )))
        }
        _ => Ok(None),
    }
}

fn magnetize_furniture_resize(
    home: &mut Home,
    original_home: &Home,
    drag: &PlanHandleDrag,
    options: PlanSnappingOptions,
) -> Result<Option<PlanSnap>, PlanEditControllerError> {
    let original = find_piece(&original_home.furniture, &drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    let piece = find_piece_mut(&mut home.furniture, &drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    let requested_width = piece.width;
    let requested_depth = piece.depth;
    let width = PlanSnapService::length_cm(requested_width, options).max(0.1);
    let proportional = !original.deformable
        || original.pitch != 0.0
        || original.roll != 0.0
        || !original.transformations.is_empty()
        || options.alignment_activated;
    let width_depth_linked = door_width_depth_linked(original);
    let original_depth_bound = matches!(
        &original.kind,
        FurnitureKind::DoorOrWindow(window) if window.bound_to_wall
    );
    let depth = if proportional || width_depth_linked {
        original.depth * width / original.width.max(0.1)
    } else if original_depth_bound {
        original.depth
    } else {
        PlanSnapService::length_cm(requested_depth, options).max(0.1)
    };
    if width == requested_width && depth == requested_depth {
        return Ok(None);
    }
    let anchor = original.points()[0];
    let axis_width = glam::Vec2::from_angle(original.angle);
    let axis_depth = glam::Vec2::new(-axis_width.y, axis_width.x);
    if proportional {
        let scale = width / original.width.max(0.1);
        piece.width = width;
        piece.depth = depth;
        piece.height = original.height * scale;
        if original.width_in_plan.is_some() {
            piece.width_in_plan = Some(original.width_in_plan.unwrap_or(original.width) * scale);
        }
        if original.depth_in_plan.is_some() {
            piece.depth_in_plan = Some(original.depth_in_plan.unwrap_or(original.depth) * scale);
        }
    } else {
        piece.width = width;
        piece.depth = depth;
        if piece.width_in_plan.is_some() {
            piece.width_in_plan = Some(width);
        }
        if piece.depth_in_plan.is_some() {
            piece.depth_in_plan = Some(depth);
        }
    }
    let plan_width = piece.width_in_plan.unwrap_or(piece.width);
    let plan_depth = piece.depth_in_plan.unwrap_or(piece.depth);
    piece.x = anchor.x + (axis_width.x * plan_width + axis_depth.x * plan_depth) / 2.0;
    piece.y = anchor.y + (axis_width.y * plan_width + axis_depth.y * plan_depth) / 2.0;
    if let FurnitureKind::DoorOrWindow(window) = &mut piece.kind {
        window.bound_to_wall =
            options.magnetism_enabled() && original_depth_bound && depth == original.depth;
    }
    Ok(Some(length_feedback(
        adjusted_pointer(drag),
        requested_width,
        width,
        options,
    )))
}

fn length_feedback(
    point: glam::Vec2,
    requested: f32,
    snapped: f32,
    options: PlanSnappingOptions,
) -> PlanSnap {
    PlanSnap {
        original_point_cm: point,
        point_cm: point + glam::Vec2::new(0.0, requested - snapped),
        target: PlanSnapTarget::AngleAndLength,
        tolerance_cm: options.pixel_length_cm(),
    }
}

fn adjusted_pointer(drag: &PlanHandleDrag) -> glam::Vec2 {
    drag.current_pointer_cm - (drag.start_pointer_cm - drag.handle_position_cm)
}

fn drag_delta(drag: &PlanHandleDrag) -> glam::Vec2 {
    drag.current_pointer_cm - drag.start_pointer_cm
}

fn snapped_angle(angle: f32, step: f32, enabled: bool) -> f32 {
    if enabled {
        (angle / step).round() * step
    } else {
        angle
    }
}

fn rotated_angle(old_angle: f32, center: glam::Vec2, drag: &PlanHandleDrag) -> f32 {
    let start = drag.start_pointer_cm - center;
    let current = drag.current_pointer_cm - center;
    if start.length_squared() <= f32::EPSILON || current.length_squared() <= f32::EPSILON {
        return old_angle;
    }
    let angle = old_angle + current.to_angle() - start.to_angle();
    snapped_angle(
        angle,
        std::f32::consts::TAU / 24.0,
        drag.magnetism_enabled || drag.alignment_activated,
    )
}

fn find_piece_mut<'a>(
    furniture: &'a mut [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a mut HomePieceOfFurniture> {
    for piece in furniture {
        if &piece.id == id {
            return Some(piece);
        }
        if let Some(found) = find_piece_mut(&mut piece.children, id) {
            return Some(found);
        }
    }
    None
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

fn wall_ref_from_snap(target: &PlanSnapTarget) -> Option<WallEndpointRef> {
    let PlanSnapTarget::WallEndpoint { wall_id, endpoint } = target else {
        return None;
    };
    Some(WallEndpointRef::new(
        wall_id.clone(),
        match endpoint {
            PlanSnapEndpoint::Start => WallEndpoint::Start,
            PlanSnapEndpoint::End => WallEndpoint::End,
        },
    ))
}

fn apply_furniture_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    let Some(piece) = find_piece_mut(&mut home.furniture, &drag.target_id) else {
        return Err(PlanEditControllerError::UnknownItem(drag.target_id.clone()));
    };
    let delta = drag_delta(drag);
    match drag.operation {
        PlanHandleOperationKind::Rotate => {
            piece.angle = rotated_angle(piece.angle, glam::Vec2::new(piece.x, piece.y), drag);
        }
        PlanHandleOperationKind::Elevate => {
            piece.elevation = (piece.elevation - delta.y).clamp(0.0, 10_000.0);
        }
        PlanHandleOperationKind::Resize => resize_furniture(piece, drag),
        PlanHandleOperationKind::ResizeHeight => resize_furniture_height(piece, drag),
        PlanHandleOperationKind::RotatePitch if piece.horizontally_rotatable => {
            piece.pitch = piece.pitch - delta.y * piece.angle.cos() * std::f32::consts::PI / 360.0
                + delta.x * piece.angle.sin() * std::f32::consts::PI / 360.0;
            if piece.pitch.abs() < 1e-8 {
                piece.pitch = 0.0;
            }
        }
        PlanHandleOperationKind::RotateRoll if piece.horizontally_rotatable => {
            piece.roll = piece.roll
                + delta.y * piece.angle.sin() * std::f32::consts::PI / 360.0
                + delta.x * piece.angle.cos() * std::f32::consts::PI / 360.0;
            if piece.roll.abs() < 1e-8 {
                piece.roll = 0.0;
            }
        }
        PlanHandleOperationKind::ChangePower => {
            let FurnitureKind::Light(light) = &mut piece.kind else {
                return unsupported(drag);
            };
            light.power =
                (light.power + delta.x * drag.pixels_per_centimeter / 100.0).clamp(0.0, 1.0);
        }
        PlanHandleOperationKind::MoveText => {
            piece.name_x_offset += delta.x;
            piece.name_y_offset += delta.y;
        }
        PlanHandleOperationKind::RotateText => {
            let center =
                glam::Vec2::new(piece.x + piece.name_x_offset, piece.y + piece.name_y_offset);
            piece.name_angle = rotated_angle(piece.name_angle, center, drag);
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn resize_furniture(piece: &mut HomePieceOfFurniture, drag: &PlanHandleDrag) {
    let center = glam::Vec2::new(piece.x, piece.y);
    let anchor = center * 2.0 - drag.handle_position_cm;
    let pointer = adjusted_pointer(drag);
    let axis_width = glam::Vec2::from_angle(piece.angle);
    let axis_depth = glam::Vec2::new(-axis_width.y, axis_width.x);
    let diagonal = pointer - anchor;
    let old_plan_width = piece.width_in_plan.unwrap_or(piece.width).max(0.1);
    let old_plan_depth = piece.depth_in_plan.unwrap_or(piece.depth).max(0.1);
    let new_plan_width = diagonal.dot(axis_width).clamp(0.1, 100_000.0);
    let mut new_plan_depth = diagonal.dot(axis_depth).clamp(0.1, 100_000.0);
    let proportional = !piece.deformable
        || piece.pitch != 0.0
        || piece.roll != 0.0
        || !piece.transformations.is_empty()
        || drag.alignment_activated;
    let width_depth_linked = door_width_depth_linked(piece);
    if proportional {
        let scale = new_plan_width / old_plan_width;
        new_plan_depth = old_plan_depth * scale;
        piece.width *= scale;
        piece.depth *= scale;
        piece.height *= scale;
    } else if width_depth_linked {
        let scale = new_plan_width / old_plan_width;
        new_plan_depth = old_plan_depth * scale;
        piece.width *= scale;
        piece.depth *= scale;
    } else {
        piece.width *= new_plan_width / old_plan_width;
        piece.depth *= new_plan_depth / old_plan_depth;
    }
    if piece.width_in_plan.is_some() {
        piece.width_in_plan = Some(new_plan_width);
    }
    if piece.depth_in_plan.is_some() {
        piece.depth_in_plan = Some(new_plan_depth);
    }
    piece.x = anchor.x + (axis_width.x * new_plan_width + axis_depth.x * new_plan_depth) / 2.0;
    piece.y = anchor.y + (axis_width.y * new_plan_width + axis_depth.y * new_plan_depth) / 2.0;
    if let FurnitureKind::DoorOrWindow(window) = &mut piece.kind
        && (new_plan_depth - old_plan_depth).abs() > f32::EPSILON
    {
        window.bound_to_wall = false;
    }
}

fn door_width_depth_linked(piece: &HomePieceOfFurniture) -> bool {
    matches!(
        &piece.kind,
        FurnitureKind::DoorOrWindow(window) if !window.width_depth_deformable
    )
}

fn resize_furniture_height(piece: &mut HomePieceOfFurniture, drag: &PlanHandleDrag) {
    let old_height = piece.height.max(0.1);
    let new_height = (old_height - drag_delta(drag).y).clamp(0.1, 100_000.0);
    if piece.deformable
        && piece.pitch == 0.0
        && piece.roll == 0.0
        && piece.transformations.is_empty()
    {
        piece.height = new_height;
        return;
    }
    let scale = new_height / old_height;
    let anchor = piece.points()[0];
    piece.width *= scale;
    piece.depth *= scale;
    piece.height = new_height;
    if let Some(width) = piece.width_in_plan.as_mut() {
        *width *= scale;
    }
    if let Some(depth) = piece.depth_in_plan.as_mut() {
        *depth *= scale;
    }
    let axis_width = glam::Vec2::from_angle(piece.angle);
    let axis_depth = glam::Vec2::new(-axis_width.y, axis_width.x);
    let width = piece.width_in_plan.unwrap_or(piece.width);
    let depth = piece.depth_in_plan.unwrap_or(piece.depth);
    piece.x = anchor.x + (axis_width.x * width + axis_depth.x * depth) / 2.0;
    piece.y = anchor.y + (axis_width.y * width + axis_depth.y * depth) / 2.0;
}

fn apply_wall_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    let index = home
        .walls
        .iter()
        .position(|wall| wall.id == drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    match drag.operation {
        PlanHandleOperationKind::Resize => {
            let point = match drag.point_index {
                Some(0) => WallEndpoint::Start,
                Some(1) => WallEndpoint::End,
                _ => return Err(PlanEditControllerError::MissingHandlePoint),
            };
            let new_point = adjusted_pointer(drag);
            resize_wall_endpoint(&mut home.walls, index, point, new_point);
        }
        PlanHandleOperationKind::ArcExtent => {
            let wall = &mut home.walls[index];
            let mut extent = arc_extent_from_point(
                glam::Vec2::new(wall.x_start, wall.y_start),
                glam::Vec2::new(wall.x_end, wall.y_end),
                adjusted_pointer(drag),
            );
            extent = snapped_angle(
                extent,
                std::f32::consts::PI / 180.0,
                drag.magnetism_enabled || drag.alignment_activated,
            );
            wall.arc_extent = Some(extent);
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn resize_wall_endpoint(
    walls: &mut [Wall],
    index: usize,
    endpoint: WallEndpoint,
    new_point: glam::Vec2,
) {
    let wall_id = walls[index].id.clone();
    let neighbor = endpoint_link(&walls[index], endpoint).cloned();
    let (old_x, old_y) = endpoint_position(&walls[index], endpoint);
    set_endpoint_position(&mut walls[index], endpoint, new_point.x, new_point.y);
    if let Some(neighbor) = neighbor {
        move_joined_endpoint(
            walls,
            &neighbor,
            &wall_id,
            old_x,
            old_y,
            new_point.x,
            new_point.y,
        );
    }
}

fn arc_extent_from_point(start: glam::Vec2, end: glam::Vec2, point: glam::Vec2) -> f32 {
    let chord = end - start;
    let length = chord.length();
    if length <= f32::EPSILON {
        return 0.0;
    }
    let signed_distance = chord.perp_dot(point - start) / length;
    (4.0 * (2.0 * signed_distance / length).atan()).clamp(
        -3.0 * std::f32::consts::PI / 2.0,
        3.0 * std::f32::consts::PI / 2.0,
    )
}

fn apply_room_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    let room = home
        .rooms
        .iter_mut()
        .find(|room| room.id == drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    match drag.operation {
        PlanHandleOperationKind::Resize => {
            let index = drag
                .point_index
                .ok_or(PlanEditControllerError::MissingHandlePoint)?;
            let Some(point) = room.points.get_mut(index) else {
                return Err(PlanEditControllerError::MissingHandlePoint);
            };
            *point = adjusted_pointer(drag);
        }
        PlanHandleOperationKind::MoveText => match drag.text_target {
            Some(PlanTextTarget::Name) => {
                room.name_x_offset += drag_delta(drag).x;
                room.name_y_offset += drag_delta(drag).y;
            }
            Some(PlanTextTarget::Area) => {
                room.area_x_offset += drag_delta(drag).x;
                room.area_y_offset += drag_delta(drag).y;
            }
            None => return Err(PlanEditControllerError::MissingHandlePoint),
        },
        PlanHandleOperationKind::RotateText => {
            let center = polygon_center(&room.points);
            match drag.text_target {
                Some(PlanTextTarget::Name) => {
                    let text_center =
                        center + glam::Vec2::new(room.name_x_offset, room.name_y_offset);
                    room.name_angle = rotated_angle(room.name_angle, text_center, drag);
                }
                Some(PlanTextTarget::Area) => {
                    let text_center =
                        center + glam::Vec2::new(room.area_x_offset, room.area_y_offset);
                    room.area_angle = rotated_angle(room.area_angle, text_center, drag);
                }
                None => return Err(PlanEditControllerError::MissingHandlePoint),
            }
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn polygon_center(points: &[glam::Vec2]) -> glam::Vec2 {
    if points.is_empty() {
        return glam::Vec2::ZERO;
    }
    let (min, max) = points.iter().copied().fold(
        (
            glam::Vec2::splat(f32::INFINITY),
            glam::Vec2::splat(f32::NEG_INFINITY),
        ),
        |(min, max), point| (min.min(point), max.max(point)),
    );
    (min + max) / 2.0
}

fn apply_polyline_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    if drag.operation != PlanHandleOperationKind::Resize {
        return unsupported(drag);
    }
    let polyline = home
        .polylines
        .iter_mut()
        .find(|polyline| polyline.id == drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    let index = drag
        .point_index
        .ok_or(PlanEditControllerError::MissingHandlePoint)?;
    let Some(point) = polyline.points.get_mut(index) else {
        return Err(PlanEditControllerError::MissingHandlePoint);
    };
    *point = adjusted_pointer(drag);
    Ok(true)
}

fn apply_dimension_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    let line = home
        .dimension_lines
        .iter_mut()
        .find(|line| line.id == drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    match drag.operation {
        PlanHandleOperationKind::Rotate => {
            let center = glam::Vec2::new(line.x_start, line.y_start);
            line.pitch = rotated_angle(line.pitch, center, drag).rem_euclid(std::f32::consts::TAU);
        }
        PlanHandleOperationKind::Resize => match drag.point_index {
            Some(0) => {
                let point = glam::Vec2::new(line.x_start, line.y_start) + drag_delta(drag);
                line.x_start = point.x;
                line.y_start = point.y;
            }
            Some(1) => {
                let point = glam::Vec2::new(line.x_end, line.y_end) + drag_delta(drag);
                line.x_end = point.x;
                line.y_end = point.y;
            }
            None => {
                let direction =
                    glam::Vec2::new(line.x_end - line.x_start, line.y_end - line.y_start);
                let normal = if direction.length_squared() > f32::EPSILON {
                    glam::Vec2::new(-direction.y, direction.x).normalize()
                } else {
                    glam::Vec2::Y
                };
                line.offset += drag_delta(drag).dot(normal);
            }
            Some(_) => return Err(PlanEditControllerError::MissingHandlePoint),
        },
        PlanHandleOperationKind::Elevate => {
            line.elevation_start = (line.elevation_start - drag_delta(drag).y)
                .clamp(0.0, (line.elevation_end - 0.1).max(0.0));
        }
        PlanHandleOperationKind::ResizeHeight => {
            let old_height = (line.elevation_end - line.elevation_start).max(0.1);
            let new_height = (old_height - drag_delta(drag).y).clamp(0.1, 100_000.0);
            line.elevation_end = line.elevation_start + new_height;
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn apply_label_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    let label = home
        .labels
        .iter_mut()
        .find(|label| label.id == drag.target_id)
        .ok_or_else(|| PlanEditControllerError::UnknownItem(drag.target_id.clone()))?;
    match drag.operation {
        PlanHandleOperationKind::MoveText => {
            label.x += drag_delta(drag).x;
            label.y += drag_delta(drag).y;
        }
        PlanHandleOperationKind::RotateText | PlanHandleOperationKind::Rotate => {
            label.angle = rotated_angle(label.angle, glam::Vec2::new(label.x, label.y), drag);
        }
        PlanHandleOperationKind::Elevate => {
            label.elevation = (label.elevation - drag_delta(drag).y).clamp(0.0, 10_000.0);
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn apply_compass_handle(
    home: &mut Home,
    drag: &PlanHandleDrag,
) -> Result<bool, PlanEditControllerError> {
    if home.compass.id != drag.target_id {
        return Err(PlanEditControllerError::UnknownItem(drag.target_id.clone()));
    }
    let center = glam::Vec2::new(home.compass.x, home.compass.y);
    match drag.operation {
        PlanHandleOperationKind::Rotate => {
            let angle = rotated_angle(home.compass.north_direction, center, drag);
            home.compass.north_direction = snapped_angle(angle, std::f32::consts::PI / 180.0, true)
                .rem_euclid(std::f32::consts::TAU);
        }
        PlanHandleOperationKind::Resize => {
            home.compass.diameter =
                (center.distance(adjusted_pointer(drag)) * 2.0).clamp(0.1, 10_000.0);
        }
        _ => return unsupported(drag),
    }
    Ok(true)
}

fn unsupported<T>(drag: &PlanHandleDrag) -> Result<T, PlanEditControllerError> {
    Err(PlanEditControllerError::UnsupportedHandle {
        target: drag.target_kind,
        operation: drag.operation,
    })
}

fn handle_presentation_key(drag: &PlanHandleDrag) -> &'static str {
    match (drag.target_kind, drag.operation, drag.text_target) {
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::Rotate, _) => {
            "PlanController.undoPieceOfFurnitureRotationName"
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::Elevate, _) => {
            if drag.current_pointer_cm.y < drag.start_pointer_cm.y {
                "PlanController.undoPieceOfFurnitureRaiseName"
            } else {
                "PlanController.undoPieceOfFurnitureLowerName"
            }
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::Resize, _) => {
            "PlanController.undoPieceOfFurnitureWidthAndDepthResizeName"
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::ResizeHeight, _) => {
            "PlanController.undoPieceOfFurnitureHeightResizeName"
        }
        (
            PlanHandleTargetKind::Furniture,
            PlanHandleOperationKind::RotatePitch | PlanHandleOperationKind::RotateRoll,
            _,
        ) => "PlanController.undoPieceOfFurnitureRotationName",
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::ChangePower, _) => {
            "PlanController.undoLightPowerModificationName"
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::MoveText, _) => {
            "PlanController.undoPieceOfFurnitureNameOffsetName"
        }
        (PlanHandleTargetKind::Furniture, PlanHandleOperationKind::RotateText, _) => {
            "PlanController.undoPieceOfFurnitureNameRotationName"
        }
        (PlanHandleTargetKind::Wall, PlanHandleOperationKind::Resize, _) => {
            "PlanController.undoWallResizeName"
        }
        (PlanHandleTargetKind::Wall, PlanHandleOperationKind::ArcExtent, _) => {
            "PlanController.undoWallArcExtentName"
        }
        (PlanHandleTargetKind::Room, PlanHandleOperationKind::Resize, _) => {
            "PlanController.undoRoomResizeName"
        }
        (
            PlanHandleTargetKind::Room,
            PlanHandleOperationKind::MoveText,
            Some(PlanTextTarget::Name),
        ) => "PlanController.undoRoomNameOffsetName",
        (
            PlanHandleTargetKind::Room,
            PlanHandleOperationKind::MoveText,
            Some(PlanTextTarget::Area),
        ) => "PlanController.undoRoomAreaOffsetName",
        (
            PlanHandleTargetKind::Room,
            PlanHandleOperationKind::RotateText,
            Some(PlanTextTarget::Name),
        ) => "PlanController.undoRoomNameRotationName",
        (
            PlanHandleTargetKind::Room,
            PlanHandleOperationKind::RotateText,
            Some(PlanTextTarget::Area),
        ) => "PlanController.undoRoomAreaRotationName",
        (PlanHandleTargetKind::Polyline, PlanHandleOperationKind::Resize, _) => {
            "PlanController.undoPolylineResizeName"
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::Resize, _) => {
            if drag.point_index.is_some() {
                "PlanController.undoDimensionLineResizeName"
            } else {
                "PlanController.undoDimensionLineOffsetName"
            }
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::Rotate, _) => {
            "PlanController.undoDimensionLineRotationName"
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::Elevate, _) => {
            if drag.current_pointer_cm.y < drag.start_pointer_cm.y {
                "PlanController.undoDimensionLineRaiseName"
            } else {
                "PlanController.undoDimensionLineLowerName"
            }
        }
        (PlanHandleTargetKind::DimensionLine, PlanHandleOperationKind::ResizeHeight, _) => {
            "PlanController.undoDimensionLineHeightResizeName"
        }
        (PlanHandleTargetKind::Label, PlanHandleOperationKind::MoveText, _) => {
            PLAN_UNDO_MOVE_SELECTION_KEY
        }
        (
            PlanHandleTargetKind::Label,
            PlanHandleOperationKind::RotateText | PlanHandleOperationKind::Rotate,
            _,
        ) => "PlanController.undoLabelRotationName",
        (PlanHandleTargetKind::Label, PlanHandleOperationKind::Elevate, _) => {
            if drag.current_pointer_cm.y < drag.start_pointer_cm.y {
                "PlanController.undoLabelRaiseName"
            } else {
                "PlanController.undoLabelLowerName"
            }
        }
        (PlanHandleTargetKind::Compass, PlanHandleOperationKind::Rotate, _) => {
            "PlanController.undoCompassRotationName"
        }
        (PlanHandleTargetKind::Compass, PlanHandleOperationKind::Resize, _) => {
            "PlanController.undoCompassResizeName"
        }
        _ => PLAN_UNDO_MOVE_SELECTION_KEY,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PlanState {
    furniture: Vec<HomePieceOfFurniture>,
    walls: Vec<Wall>,
    rooms: Vec<Room>,
    polylines: Vec<Polyline>,
    dimension_lines: Vec<DimensionLine>,
    labels: Vec<Label>,
    compass: Compass,
    top_camera: Camera,
    observer_camera: Camera,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
    selected_level_id: Option<ObjectId>,
}

impl PlanState {
    fn capture(home: &Home) -> Self {
        Self {
            furniture: home.furniture.clone(),
            walls: home.walls.clone(),
            rooms: home.rooms.clone(),
            polylines: home.polylines.clone(),
            dimension_lines: home.dimension_lines.clone(),
            labels: home.labels.clone(),
            compass: home.compass.clone(),
            top_camera: home.top_camera.clone(),
            observer_camera: home.observer_camera.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
            selected_level_id: home.selected_level_id.clone(),
        }
    }

    fn apply(&self, home: &mut Home) {
        self.restore(home, true);
    }

    fn restore(&self, home: &mut Home, modified: bool) {
        apply_furniture_state(home, &self.furniture);
        home.walls = self.walls.clone();
        home.rooms = self.rooms.clone();
        home.polylines = self.polylines.clone();
        home.dimension_lines = self.dimension_lines.clone();
        home.labels = self.labels.clone();
        home.compass = self.compass.clone();
        home.top_camera = self.top_camera.clone();
        home.observer_camera = self.observer_camera.clone();
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.selected_level_id = self.selected_level_id.clone();
        home.set_selected_items(self.selection.clone());
        home.modified = modified;
    }
}

impl PlanHandleSession {
    /// Replaces transient preference/modifier state during an active gesture.
    /// Java invokes this path when Alt/Shift changes before recomputing the
    /// current mouse location.
    pub fn set_snapping_options(&mut self, options: PlanSnappingOptions) {
        self.snapping = Some(options);
    }

    pub fn update(
        &mut self,
        home: &mut Home,
        current_pointer_cm: glam::Vec2,
    ) -> Result<bool, PlanEditControllerError> {
        if current_pointer_cm == self.applied_pointer_cm && self.snapping == self.applied_snapping {
            return Ok(false);
        }
        self.drag.current_pointer_cm = current_pointer_cm;
        validate_handle_drag(&self.drag)?;
        self.before.restore(home, self.original_modified);
        if let Some(options) = self.snapping {
            let (_, feedback) = apply_handle_drag_with_snapping(home, &self.drag, options)?;
            self.last_snap = feedback;
        } else {
            apply_handle_drag(home, &self.drag)?;
        }
        self.applied_pointer_cm = current_pointer_cm;
        self.applied_snapping = self.snapping;
        Ok(true)
    }

    /// Last source-magnetized location produced by [`Self::update`].
    pub fn snap_feedback(&self) -> Option<&PlanSnap> {
        self.last_snap.as_ref()
    }

    pub fn cancel(self, home: &mut Home) {
        self.before.restore(home, self.original_modified);
    }

    pub fn commit(
        mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        current_pointer_cm: glam::Vec2,
    ) -> Result<bool, PlanEditControllerError> {
        self.drag.current_pointer_cm = current_pointer_cm;
        validate_handle_drag(&self.drag)?;
        self.before.restore(home, self.original_modified);
        let changed = if let Some(options) = self.snapping {
            let (changed, feedback) = apply_handle_drag_with_snapping(home, &self.drag, options)?;
            self.last_snap = feedback;
            changed
        } else {
            apply_handle_drag(home, &self.drag)?
        };
        if !changed {
            return Ok(false);
        }
        let after = PlanState::capture(home);
        if self.before == after {
            home.modified = self.original_modified;
            return Ok(false);
        }
        home.modified = true;
        history.post_edit(PlanStateEdit::new(
            self.before,
            after,
            handle_presentation_key(&self.drag),
        ));
        Ok(true)
    }
}

/// The stable duplicate identity created the first time duplication turns on
/// during a move drag, matching `SelectionMoveState.duplicatedItems` (which
/// is set once from `Home.duplicate(this.duplicatedItems)` and reused for
/// every subsequent mouse move while duplication stays on). Items are stored
/// pinned at their pre-drag position; [`insert_duplicate_template`]
/// re-materializes a fresh copy of them into `home` on every frame, so the
/// *ids* survive across frames but the home always starts each frame without
/// stale copies (the session restores `before` before every update).
struct DuplicationTemplate {
    /// (original id, duplicate id), in the drag's original selection order.
    /// This is also the order Java's `Home.duplicate` and `selectItems`
    /// preserve.
    id_map: Vec<(ObjectId, ObjectId)>,
    furniture: Vec<HomePieceOfFurniture>,
    walls: Vec<Wall>,
    rooms: Vec<Room>,
    polylines: Vec<Polyline>,
    dimension_lines: Vec<DimensionLine>,
    labels: Vec<Label>,
}

/// Builds the copies `Home.duplicate` would produce for `ids`, pinned at
/// their pre-drag position and levelled onto `before.selected_level_id`,
/// matching `Home.addWall` / `addRoom` / `addPolyline` / `addDimensionLine`
/// / `addPieceOfFurniture` / `addLabel`, which all assign the currently
/// selected level to every item they add regardless of the original item's
/// level. Wall joins are preserved only when both joined walls are
/// duplicated together; otherwise the reference is dropped, matching
/// `Wall.duplicate`'s `updateBoundWalls`. Compass, top camera and observer
/// camera are never duplicated: `Home.duplicate` only produces entries that
/// `toggleDuplication` recognizes for Wall, Room, Polyline, DimensionLine,
/// HomePieceOfFurniture and Label; everything else is silently dropped.
fn build_duplication_template(before: &PlanState, ids: &[ObjectId]) -> DuplicationTemplate {
    let mut template = DuplicationTemplate {
        id_map: Vec::with_capacity(ids.len()),
        furniture: Vec::new(),
        walls: Vec::new(),
        rooms: Vec::new(),
        polylines: Vec::new(),
        dimension_lines: Vec::new(),
        labels: Vec::new(),
    };
    let level = before.selected_level_id.clone();
    for id in ids {
        if let Some(piece) = find_piece(&before.furniture, id) {
            let mut duplicate = piece.duplicate();
            set_duplicate_level(&mut duplicate, level.clone());
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.furniture.push(duplicate);
        } else if let Some(wall) = before.walls.iter().find(|item| &item.id == id) {
            let mut duplicate = wall.duplicate();
            duplicate.level_id = level.clone();
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.walls.push(duplicate);
        } else if let Some(room) = before.rooms.iter().find(|item| &item.id == id) {
            let mut duplicate = room.duplicate();
            duplicate.level_id = level.clone();
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.rooms.push(duplicate);
        } else if let Some(polyline) = before.polylines.iter().find(|item| &item.id == id) {
            let mut duplicate = polyline.duplicate();
            duplicate.level_id = level.clone();
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.polylines.push(duplicate);
        } else if let Some(line) = before.dimension_lines.iter().find(|item| &item.id == id) {
            let mut duplicate = line.duplicate();
            duplicate.level_id = level.clone();
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.dimension_lines.push(duplicate);
        } else if let Some(label) = before.labels.iter().find(|item| &item.id == id) {
            let mut duplicate = label.duplicate();
            duplicate.level_id = level.clone();
            template.id_map.push((id.clone(), duplicate.id.clone()));
            template.labels.push(duplicate);
        }
    }

    let remap = template.id_map.iter().cloned().collect::<HashMap<_, _>>();
    for wall in &mut template.walls {
        wall.wall_at_start_id = wall
            .wall_at_start_id
            .as_ref()
            .and_then(|neighbor| remap.get(neighbor))
            .cloned();
        wall.wall_at_end_id = wall
            .wall_at_end_id
            .as_ref()
            .and_then(|neighbor| remap.get(neighbor))
            .cloned();
    }
    template
}

fn set_duplicate_level(piece: &mut HomePieceOfFurniture, level_id: Option<ObjectId>) {
    for child in &mut piece.children {
        set_duplicate_level(child, level_id.clone());
    }
    piece.level_id = level_id;
}

/// Inserts one materialization of `template` into `home` at its pre-drag
/// (unmoved) position, appending to each collection the same way
/// `home.addWall` / `addRoom` / ... do, and returns the duplicate ids in
/// original selection order so the caller can move and select them exactly
/// like the originals would be.
fn insert_duplicate_template(home: &mut Home, template: &DuplicationTemplate) -> Vec<ObjectId> {
    home.furniture.extend(template.furniture.iter().cloned());
    home.walls.extend(template.walls.iter().cloned());
    home.rooms.extend(template.rooms.iter().cloned());
    home.polylines.extend(template.polylines.iter().cloned());
    home.dimension_lines
        .extend(template.dimension_lines.iter().cloned());
    home.labels.extend(template.labels.iter().cloned());
    template
        .id_map
        .iter()
        .map(|(_, duplicate_id)| duplicate_id.clone())
        .collect()
}

impl PlanMoveSession {
    pub fn set_snapping_options(&mut self, options: PlanSnappingOptions) {
        self.options = options;
    }

    pub fn mouse_moved(&self) -> bool {
        self.mouse_moved
    }

    /// Toggles the duplication modifier (Ctrl on Windows/Linux, Alt on
    /// macOS) at any point during the drag, matching
    /// `SelectionMoveState.setDuplicationActivated`. Once the pointer has
    /// moved, toggling on creates the duplicate items at the original
    /// position and starts moving them instead of the originals; toggling
    /// back off discards the duplicates and resumes moving the originals,
    /// exactly like Java's `toggleDuplication`.
    pub fn set_duplication_requested(&mut self, duplication_requested: bool) {
        self.duplication_requested = duplication_requested;
    }

    /// Whether the last [`Self::update`] / [`Self::commit`] call actually
    /// duplicated the selection. Duplication can be requested but silently
    /// ineligible, matching `toggleDuplication`'s guard: an all-levels
    /// selection, or a selection of exactly one item that is the compass or
    /// a camera, never duplicates.
    pub fn is_duplicating(&self) -> bool {
        self.duplication.is_some()
    }

    /// Mirrors `toggleDuplication`'s guard:
    /// `movedItems.size() > 1 || (movedItems.size() == 1 && !(instanceof Camera) && !(instanceof Compass))`,
    /// combined with `setDuplicationActivated`'s
    /// `duplicationActivated &= !home.isAllLevelsSelection()`.
    fn duplication_eligible(&self, home: &Home) -> bool {
        if !self.duplication_requested || self.before.all_levels_selection {
            return false;
        }
        match self.before.selection.as_slice() {
            [] => false,
            [only] => is_deletable(home, only),
            _ => true,
        }
    }

    /// Builds (or reuses) the duplication template, inserts a fresh copy into
    /// `home` at the original position, then moves it by the drag delta with
    /// the same magnetism plain moves get, and selects the duplicates —
    /// matching the "duplicate original items", "put original items back to
    /// their initial location" and `selectItems(this.movedItems)` steps of
    /// `toggleDuplication`.
    fn apply_duplication(
        &mut self,
        home: &mut Home,
        current_pointer_cm: glam::Vec2,
    ) -> (Vec<ObjectId>, Option<PlanSnap>) {
        let before = &self.before;
        let selection = &before.selection;
        let template = self
            .duplication
            .get_or_insert_with(|| build_duplication_template(before, selection));
        let ids = insert_duplicate_template(home, template);
        let requested_delta = current_pointer_cm - self.drag_start_cm;
        let delta = PlanSnapService::aligned_move_delta(requested_delta, self.options);
        let feedback = apply_move_delta(
            home,
            &ids,
            self.drag_start_cm,
            delta,
            requested_delta,
            current_pointer_cm,
            self.options,
        );
        home.set_selected_items(ids.clone());
        (ids, feedback)
    }

    pub fn update(
        &mut self,
        home: &mut Home,
        current_pointer_cm: glam::Vec2,
    ) -> Result<usize, PlanEditControllerError> {
        if !current_pointer_cm.is_finite() {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        if !self.mouse_moved {
            if current_pointer_cm == self.drag_start_cm {
                return Ok(0);
            }
            self.mouse_moved = true;
        }
        self.before.restore(home, self.original_modified);
        if self.duplication_eligible(home) {
            let (ids, feedback) = self.apply_duplication(home, current_pointer_cm);
            self.last_snap = feedback;
            Ok(ids.len())
        } else {
            self.duplication = None;
            let mut preview_history = ContextUndoHistory::new();
            let (count, feedback) = PlanEditController::move_selected_items_with_snapping(
                home,
                &mut preview_history,
                self.drag_start_cm,
                current_pointer_cm,
                self.options,
            )?;
            self.last_snap = feedback;
            Ok(count)
        }
    }

    pub fn snap_feedback(&self) -> Option<&PlanSnap> {
        self.last_snap.as_ref()
    }

    /// Discards any live duplicates and puts the originals back to their
    /// pre-drag position, matching `SelectionMoveState.escape()`'s
    /// `doDeleteItems(this.movedItems); selectItems(this.duplicatedItems);`
    /// (when duplication was on) and its plain "put items back" branch
    /// (when it wasn't) — both collapse to restoring the drag-start
    /// snapshot, since duplicates are never part of it.
    pub fn cancel(self, home: &mut Home) {
        self.before.restore(home, self.original_modified);
    }

    pub fn commit(
        mut self,
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        current_pointer_cm: glam::Vec2,
    ) -> Result<(usize, Option<PlanSnap>), PlanEditControllerError> {
        if !current_pointer_cm.is_finite() {
            return Err(PlanEditControllerError::NonFiniteHandleDrag);
        }
        if !self.mouse_moved {
            self.before.restore(home, self.original_modified);
            return Ok((0, None));
        }
        self.before.restore(home, self.original_modified);
        if self.duplication_eligible(home) {
            let (ids, feedback) = self.apply_duplication(home, current_pointer_cm);
            self.last_snap = feedback;
            // Matches `postCreateWalls` / `postCreateRooms` / ... / `addFurniture`,
            // each of which unlocks the base plan if any of the items they add
            // is part of it.
            if home.base_plan_locked && ids.iter().any(|id| is_part_of_base_plan(home, id)) {
                home.base_plan_locked = false;
            }
            home.modified = true;
            let after = PlanState::capture(home);
            history.post_edit(PlanStateEdit::new(
                self.before,
                after,
                PLAN_UNDO_DUPLICATE_SELECTION_KEY,
            ));
            Ok((ids.len(), self.last_snap))
        } else {
            let (count, feedback) = PlanEditController::move_selected_items_with_snapping(
                home,
                history,
                self.drag_start_cm,
                current_pointer_cm,
                self.options,
            )?;
            self.last_snap = feedback;
            Ok((count, self.last_snap))
        }
    }
}

fn apply_furniture_state(home: &mut Home, target: &[HomePieceOfFurniture]) {
    let target_ids = target
        .iter()
        .map(|piece| piece.id.clone())
        .collect::<HashSet<_>>();
    let removed_ids = home
        .furniture
        .iter()
        .filter(|piece| !target_ids.contains(&piece.id))
        .map(|piece| piece.id.clone())
        .collect::<Vec<_>>();
    for id in removed_ids {
        home.delete_piece(&id);
    }

    for (index, piece) in target.iter().enumerate() {
        if !home.furniture.iter().any(|current| current.id == piece.id) {
            home.add_piece_at(piece.clone(), index.min(home.furniture.len()));
        }
    }
    home.furniture = target.to_vec();
}

struct PlanStateEdit {
    undo_state: PlanState,
    redo_state: PlanState,
    presentation_key: &'static str,
}

impl PlanStateEdit {
    fn new(undo_state: PlanState, redo_state: PlanState, presentation_key: &'static str) -> Self {
        Self {
            undo_state,
            redo_state,
            presentation_key,
        }
    }

    fn apply(&self, home: &mut Home, state: &PlanState) {
        let top_camera = home.top_camera.clone();
        let observer_camera = home.observer_camera.clone();
        state.apply(home);
        // Navigation after an edit is not part of that edit's undo history.
        // Keep camera changes only when the command itself edited that camera.
        if self.undo_state.top_camera == self.redo_state.top_camera {
            home.top_camera = top_camera;
        }
        if self.undo_state.observer_camera == self.redo_state.observer_camera {
            home.observer_camera = observer_camera;
        }
    }
}

impl ContextEdit<Home> for PlanStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.apply(home, &self.undo_state);
    }

    fn redo(&mut self, home: &mut Home) {
        self.apply(home, &self.redo_state);
    }

    fn presentation_key(&self) -> &str {
        self.presentation_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use sh3d_core::{DoorOrWindowData, Level, Sash};
    use sh3d_io::{read_home, read_home_xml};
    use sh3d_undo::{PresentationLookup, PresentationOperation};
    use std::cell::Cell;
    use std::fs::File;
    use std::io::BufReader;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::rc::Rc;

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn official_home() -> Home {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
        );
        read_home_xml(BufReader::new(File::open(path).unwrap()))
            .unwrap()
            .home
    }

    fn official_multilevel_home() -> Home {
        let path = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml",
        );
        read_home_xml(BufReader::new(File::open(path).unwrap()))
            .unwrap()
            .home
    }

    fn assert_plan_state(home: &Home, expected: &PlanState) {
        assert_eq!(&home.furniture, &expected.furniture);
        assert_eq!(&home.walls, &expected.walls);
        assert_eq!(&home.rooms, &expected.rooms);
        assert_eq!(&home.polylines, &expected.polylines);
        assert_eq!(&home.dimension_lines, &expected.dimension_lines);
        assert_eq!(&home.labels, &expected.labels);
        assert_eq!(&home.compass, &expected.compass);
        assert_eq!(&home.top_camera, &expected.top_camera);
        assert_eq!(&home.observer_camera, &expected.observer_camera);
        assert_eq!(home.selected_item_ids(), expected.selection);
        assert_eq!(home.base_plan_locked, expected.base_plan_locked);
        assert_eq!(home.all_levels_selection, expected.all_levels_selection);
        assert_eq!(home.selected_level_id, expected.selected_level_id);
    }

    #[test]
    fn ordered_selection_and_toggle_follow_java_list_semantics() {
        let mut home = official_home();
        let room = home.rooms[0].id.clone();
        let wall = home.walls[0].id.clone();
        let furniture = home.furniture[0].id.clone();
        PlanEditController::select_items(
            &mut home,
            vec![room.clone(), wall.clone(), furniture.clone()],
            true,
        )
        .unwrap();
        assert_eq!(
            home.selected_item_ids(),
            &[room.clone(), wall.clone(), furniture.clone()]
        );
        assert!(home.all_levels_selection);

        PlanEditController::toggle_item_selection(&mut home, wall.clone()).unwrap();
        assert_eq!(home.selected_item_ids(), &[room.clone(), furniture.clone()]);
        PlanEditController::toggle_item_selection(&mut home, wall.clone()).unwrap();
        assert_eq!(home.selected_item_ids(), &[room, furniture, wall]);
        assert!(home.all_levels_selection);
    }

    #[test]
    fn official_multilevel_select_all_uses_java_order_and_viewability() {
        let mut home = official_multilevel_home();
        assert!(home.levels.len() > 1);
        assert!(home.furniture.len() > 3);
        let hidden_level_id = home.levels.last().unwrap().id.clone();
        home.levels.last_mut().unwrap().viewable = false;
        home.walls[0].level_id = Some(hidden_level_id.clone());
        home.furniture[0].level_id = Some(hidden_level_id);
        home.furniture[1].visible = false;
        home.modified = false;

        let is_viewable = |level_id: Option<&ObjectId>| {
            level_id.is_none_or(|id| {
                home.levels
                    .iter()
                    .find(|level| level.id == *id)
                    .is_some_and(|level| level.viewable)
            })
        };
        let expected = home
            .walls
            .iter()
            .filter(|item| is_viewable(item.level_id.as_ref()))
            .map(|item| item.id.clone())
            .chain(
                home.rooms
                    .iter()
                    .filter(|item| is_viewable(item.level_id.as_ref()))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.dimension_lines
                    .iter()
                    .filter(|item| is_viewable(item.level_id.as_ref()))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.polylines
                    .iter()
                    .filter(|item| is_viewable(item.level_id.as_ref()))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.labels
                    .iter()
                    .filter(|item| is_viewable(item.level_id.as_ref()))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.furniture
                    .iter()
                    .filter(|piece| piece.visible && is_viewable(piece.level_id.as_ref()))
                    .map(|piece| piece.id.clone()),
            )
            .chain(home.compass.visible.then(|| home.compass.id.clone()))
            .collect::<Vec<_>>();

        let selected_count = PlanEditController::select_all_at_all_levels(&mut home);
        assert_eq!(selected_count, expected.len());
        assert_eq!(home.selected_item_ids(), expected);
        assert!(home.all_levels_selection);
        assert!(!home.modified);
    }

    #[test]
    fn distant_scene_resources_are_excluded_from_plan_select_all() {
        let mut home = Home::default();
        home.compass.visible = false;
        let chair = HomePieceOfFurniture::new("chair", "Chair", 40., 40., 90.);
        let mut bank = HomePieceOfFurniture::new("bank", "Bank", 80000., 46500., 1049.8);
        bank.set_plan_visible(false);
        home.furniture.extend([chair, bank]);
        assert_eq!(PlanEditController::select_all(&mut home), 1);
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("chair")]);
        assert_eq!(PlanEditController::select_all_at_all_levels(&mut home), 1);
        home.furniture[1].set_plan_visible(true);
        assert_eq!(PlanEditController::select_all_at_all_levels(&mut home), 2);
    }

    #[test]
    fn locked_base_plan_select_all_keeps_only_movable_non_door_furniture() {
        let mut home = official_multilevel_home();
        assert!(home.furniture.len() > 3);
        home.base_plan_locked = true;
        home.compass.visible = true;
        home.furniture[0].movable = false;
        home.furniture[1].door_or_window = true;
        home.furniture[2].visible = false;
        let expected = home
            .furniture
            .iter()
            .filter(|piece| {
                piece.visible
                    && piece.movable
                    && !piece.door_or_window
                    && piece.level_id.as_ref().is_none_or(|id| {
                        home.levels
                            .iter()
                            .find(|level| level.id == *id)
                            .is_some_and(|level| level.viewable)
                    })
            })
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();

        PlanEditController::select_all_at_all_levels(&mut home);
        assert_eq!(home.selected_item_ids(), expected);
        assert!(home.all_levels_selection);
        assert!(!home.selected_item_ids().contains(&home.compass.id));
        assert!(
            home.selected_item_ids()
                .iter()
                .all(|id| home.furniture.iter().any(|piece| piece.id == *id))
        );
    }

    #[test]
    fn official_fixture_move_script_propagates_wall_join_and_roundtrips() {
        let mut home = official_home();
        let (wall_id, neighbor_id) = home
            .walls
            .iter()
            .find_map(|wall| {
                wall.wall_at_start_id
                    .as_ref()
                    .or(wall.wall_at_end_id.as_ref())
                    .map(|neighbor| (wall.id.clone(), neighbor.clone()))
            })
            .expect("official fixture should contain joined walls");
        let furniture_id = home.furniture[0].id.clone();
        let room_id = home.rooms[0].id.clone();
        PlanEditController::select_items(
            &mut home,
            vec![room_id.clone(), wall_id.clone(), furniture_id.clone()],
            true,
        )
        .unwrap();
        let before = PlanState::capture(&home);
        let neighbor_before = home
            .walls
            .iter()
            .find(|wall| wall.id == neighbor_id)
            .unwrap()
            .clone();
        let furniture_before = home
            .furniture
            .iter()
            .find(|piece| piece.id == furniture_id)
            .unwrap()
            .clone();
        let room_before = home
            .rooms
            .iter()
            .find(|room| room.id == room_id)
            .unwrap()
            .clone();
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            PlanEditController::move_selected_items(&mut home, &mut history, 17.0, -9.0).unwrap(),
            3
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_MOVE_SELECTION_KEY)
        );
        let furniture_after = home
            .furniture
            .iter()
            .find(|piece| piece.id == furniture_id)
            .unwrap();
        assert_eq!(furniture_after.x, furniture_before.x + 17.0);
        assert_eq!(furniture_after.y, furniture_before.y - 9.0);
        let room_after = home.rooms.iter().find(|room| room.id == room_id).unwrap();
        assert_eq!(room_after.points[0].x, room_before.points[0].x + 17.0);
        assert_eq!(room_after.points[0].y, room_before.points[0].y - 9.0);
        assert_ne!(
            home.walls
                .iter()
                .find(|wall| wall.id == neighbor_id)
                .unwrap(),
            &neighbor_before,
            "moving one joined wall must move the shared endpoint of its unselected neighbor"
        );
        let after = PlanState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);
        history.redo(&mut home).unwrap();
        assert_plan_state(&home, &after);
    }

    #[test]
    fn official_fixture_delete_script_restores_indices_links_selection_lock_and_level() {
        let mut home = official_home();
        let room_id = home.rooms[0].id.clone();
        let wall_id = home
            .walls
            .iter()
            .find(|wall| wall.wall_at_start_id.is_some() || wall.wall_at_end_id.is_some())
            .unwrap()
            .id
            .clone();
        let furniture_id = home.furniture[0].id.clone();
        let compass_id = home.compass.id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        PlanEditController::select_items(
            &mut home,
            vec![
                room_id.clone(),
                compass_id.clone(),
                wall_id.clone(),
                furniture_id.clone(),
            ],
            true,
        )
        .unwrap();
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        let furniture_events = Rc::new(Cell::new(0));
        let furniture_events_for_listener = Rc::clone(&furniture_events);
        home.add_furniture_listener(move |_| {
            furniture_events_for_listener.set(furniture_events_for_listener.get() + 1);
        });

        assert_eq!(
            PlanEditController::delete_selection(&mut home, &mut history).unwrap(),
            3
        );
        assert_eq!(furniture_events.get(), 1);
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_DELETE_SELECTION_KEY)
        );
        assert_eq!(home.selected_item_ids(), &[compass_id]);
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
        assert!(!home.rooms.iter().any(|room| room.id == room_id));
        assert!(!home.walls.iter().any(|wall| wall.id == wall_id));
        assert!(!home.furniture.iter().any(|piece| piece.id == furniture_id));
        assert!(home.walls.iter().all(|wall| {
            wall.wall_at_start_id.as_ref() != Some(&wall_id)
                && wall.wall_at_end_id.as_ref() != Some(&wall_id)
        }));
        let after = PlanState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_eq!(furniture_events.get(), 2);
        assert_plan_state(&home, &before);
        history.redo(&mut home).unwrap();
        assert_eq!(furniture_events.get(), 3);
        assert_plan_state(&home, &after);
    }

    #[test]
    fn wall_chain_creation_and_extension_restore_reciprocal_joins() {
        let mut home = official_home();
        let mut anchor = home.walls[0].clone();
        anchor.id = "fixture-derived-anchor".into();
        anchor.x_start += 1_000.0;
        anchor.y_start += 1_000.0;
        anchor.x_end += 1_000.0;
        anchor.y_end += 1_000.0;
        anchor.wall_at_start_id = None;
        anchor.wall_at_end_id = None;
        let anchor_id = anchor.id.clone();
        let anchor_endpoint = WallEndpoint::End;
        let anchor_x = anchor.x_end;
        let anchor_y = anchor.y_end;
        home.walls.push(anchor);
        let old_selection = vec![home.rooms[0].id.clone()];
        PlanEditController::select_items(&mut home, old_selection.clone(), true).unwrap();
        home.base_plan_locked = true;
        let before = PlanState::capture(&home);
        let mut first = home.walls[0].clone();
        first.id = "created-wall-a".into();
        first.x_start = anchor_x + 3.0;
        first.y_start = anchor_y + 3.0;
        first.x_end = anchor_x + 100.0;
        first.y_end = anchor_y;
        first.wall_at_start_id = None;
        first.wall_at_end_id = None;
        let mut second = first.clone();
        second.id = "created-wall-b".into();
        second.x_start = first.x_end;
        second.y_start = first.y_end;
        second.x_end += 75.0;
        let creations = vec![
            WallCreation {
                wall: first.clone(),
                join_start_to: Some(WallEndpointRef::new(anchor_id.clone(), anchor_endpoint)),
                join_end_to: None,
            },
            WallCreation {
                wall: second,
                join_start_to: Some(WallEndpointRef::new(first.id.clone(), WallEndpoint::End)),
                join_end_to: None,
            },
        ];
        let mut history = ContextUndoHistory::new();
        let selection_events = Rc::new(Cell::new(0));
        let selection_events_for_listener = Rc::clone(&selection_events);
        home.add_selection_listener(move |_| {
            selection_events_for_listener.set(selection_events_for_listener.get() + 1);
        });
        assert_eq!(
            PlanEditController::create_walls(&mut home, &mut history, creations).unwrap(),
            2
        );
        assert_eq!(selection_events.get(), 0);
        assert_eq!(home.selected_item_ids(), old_selection);
        assert!(!home.base_plan_locked);
        let created_a = home
            .walls
            .iter()
            .find(|wall| wall.id == "created-wall-a")
            .unwrap();
        let created_b = home
            .walls
            .iter()
            .find(|wall| wall.id == "created-wall-b")
            .unwrap();
        assert_eq!((created_a.x_start, created_a.y_start), (anchor_x, anchor_y));
        assert_eq!(created_a.wall_at_start_id.as_ref(), Some(&anchor_id));
        assert_eq!(created_a.wall_at_end_id.as_ref(), Some(&created_b.id));
        assert_eq!(created_b.wall_at_start_id.as_ref(), Some(&created_a.id));
        assert_eq!(created_a.level_id, home.selected_level_id);

        history.undo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 1);
        assert_plan_state(&home, &before);
        history.redo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 2);
        assert_eq!(
            home.selected_item_ids(),
            &[
                ObjectId::from("created-wall-a"),
                ObjectId::from("created-wall-b")
            ]
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_CREATE_WALLS_KEY)
        );

        let created_b = home
            .walls
            .iter()
            .find(|wall| wall.id == "created-wall-b")
            .unwrap()
            .clone();
        let mut extension = created_b.clone();
        extension.id = "extended-wall".into();
        extension.x_start = created_b.x_end + 25.0;
        extension.y_start = created_b.y_end + 25.0;
        extension.x_end = created_b.x_end + 100.0;
        extension.y_end = created_b.y_end + 25.0;
        extension.wall_at_start_id = None;
        extension.wall_at_end_id = None;
        PlanEditController::extend_wall(
            &mut home,
            &mut history,
            extension,
            WallEndpointRef::new("created-wall-b", WallEndpoint::End),
        )
        .unwrap();
        let extended = home
            .walls
            .iter()
            .find(|wall| wall.id == "extended-wall")
            .unwrap();
        assert_eq!(
            (extended.x_start, extended.y_start),
            (created_b.x_end, created_b.y_end)
        );
        assert_eq!(extended.wall_at_start_id.as_ref(), Some(&created_b.id));
        assert_eq!(
            home.walls
                .iter()
                .find(|wall| wall.id == created_b.id)
                .unwrap()
                .wall_at_end_id
                .as_ref()
                .map(ObjectId::as_str),
            Some("extended-wall")
        );
        history.undo(&mut home).unwrap();
        assert!(!home.walls.iter().any(|wall| wall.id == "extended-wall"));
        history.redo(&mut home).unwrap();
        assert!(home.walls.iter().any(|wall| wall.id == "extended-wall"));
    }

    #[test]
    fn room_creation_redo_restores_indices_level_selection_and_lock() {
        let mut home = official_home();
        let old_selection = vec![home.walls[0].id.clone()];
        PlanEditController::select_items(&mut home, old_selection.clone(), true).unwrap();
        home.base_plan_locked = true;
        let before = PlanState::capture(&home);
        let mut first = home.rooms[0].clone();
        first.id = "created-room-a".into();
        for point in &mut first.points {
            point.x += 1_000.0;
        }
        let mut second = first.clone();
        second.id = "created-room-b".into();
        for point in &mut second.points {
            point.y += 1_000.0;
        }
        let old_count = home.rooms.len();
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::create_rooms(&mut home, &mut history, vec![first, second]).unwrap(),
            2
        );
        assert_eq!(home.rooms.len(), old_count + 2);
        assert_eq!(home.selected_item_ids(), old_selection);
        assert!(
            home.rooms[old_count..]
                .iter()
                .all(|room| room.level_id == home.selected_level_id)
        );
        assert!(!home.base_plan_locked);

        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);
        history.redo(&mut home).unwrap();
        assert_eq!(
            home.rooms[old_count..]
                .iter()
                .map(|room| room.id.as_str())
                .collect::<Vec<_>>(),
            ["created-room-a", "created-room-b"]
        );
        assert_eq!(
            home.selected_item_ids(),
            &[
                ObjectId::from("created-room-a"),
                ObjectId::from("created-room-b")
            ]
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_CREATE_ROOMS_KEY)
        );
    }

    struct TestLookup;

    impl PresentationLookup for TestLookup {
        fn lookup(&self, operation: PresentationOperation, key: &str) -> String {
            format!("{operation:?}:{key}")
        }
    }

    #[test]
    fn localized_keys_and_compound_rules_are_source_pinned() {
        let source_bytes = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java",
        ))
        .unwrap();
        let source = String::from_utf8_lossy(&source_bytes);
        for key in [
            "undoMoveSelectionName",
            "undoDuplicateSelectionName",
            "undoDeleteSelectionName",
            "undoCreateWallsName",
            "undoCreateRoomsName",
            "undoCreateDimensionLinesName",
            "undoCreatePolylinesName",
            "undoCreateLabelsName",
            "undoAddRoomPointName",
            "undoDeleteRoomPointName",
            "undoRecomputeRoomPointsName",
        ] {
            assert!(source.contains(&format!("PlanController.class, \"{key}\"")));
        }
        assert!(source.contains("this.undoSupport.beginUpdate();"));
        assert!(source.contains("this.undoSupport.endUpdate();"));
        assert!(source.contains("!items.contains(wall.getWallAtStart())"));
        assert!(source.contains("!items.contains(wall.getWallAtEnd())"));
        assert!(source.contains(
            "this.movedItems.size() > 1\n          || (this.movedItems.size() == 1\n              && !(this.movedItems.get(0) instanceof Camera)\n              && !(this.movedItems.get(0) instanceof Compass))"
        ));

        let mut home = official_home();
        let wall_id = home.walls[0].id.clone();
        PlanEditController::select_items(&mut home, vec![wall_id], false).unwrap();
        let mut history = ContextUndoHistory::new();
        PlanEditController::move_selected_items(&mut home, &mut history, 1.0, 0.0).unwrap();
        assert_eq!(
            history.undo_presentation_name(&TestLookup),
            Some(format!("Undo:{PLAN_UNDO_MOVE_SELECTION_KEY}"))
        );
        history.undo(&mut home).unwrap();
        assert_eq!(
            history.redo_presentation_name(&TestLookup),
            Some(format!("Redo:{PLAN_UNDO_MOVE_SELECTION_KEY}"))
        );
    }

    fn handle_drag(
        target_kind: PlanHandleTargetKind,
        target_id: ObjectId,
        operation: PlanHandleOperationKind,
        point_index: Option<usize>,
        handle: glam::Vec2,
        current: glam::Vec2,
    ) -> PlanHandleDrag {
        PlanHandleDrag {
            target_kind,
            target_id,
            operation,
            point_index,
            text_target: None,
            handle_position_cm: handle,
            start_pointer_cm: handle,
            current_pointer_cm: current,
            pixels_per_centimeter: 1.0,
            magnetism_enabled: false,
            alignment_activated: false,
        }
    }

    fn test_wall(id: &str, start: glam::Vec2, end: glam::Vec2) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: start.x,
            y_start: start.y,
            x_end: end.x,
            y_end: end.y,
            thickness: 10.0,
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

    fn test_room(id: &str, points: Vec<glam::Vec2>) -> Room {
        Room {
            id: id.into(),
            properties: Default::default(),
            points,
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
        }
    }

    fn rectangle_walls(home: &mut Home, prefix: &str, minimum: glam::Vec2, maximum: glam::Vec2) {
        home.walls.extend([
            test_wall(
                &format!("{prefix}-top"),
                minimum,
                glam::Vec2::new(maximum.x, minimum.y),
            ),
            test_wall(
                &format!("{prefix}-right"),
                glam::Vec2::new(maximum.x, minimum.y),
                maximum,
            ),
            test_wall(
                &format!("{prefix}-bottom"),
                maximum,
                glam::Vec2::new(minimum.x, maximum.y),
            ),
            test_wall(
                &format!("{prefix}-left"),
                glam::Vec2::new(minimum.x, maximum.y),
                minimum,
            ),
        ]);
    }

    #[allow(clippy::too_many_arguments)]
    fn test_door(
        id: &str,
        center: glam::Vec2,
        width: f32,
        depth: f32,
        angle: f32,
        elevation: f32,
        wall_thickness: f32,
        wall_distance: f32,
        both_sides: bool,
    ) -> HomePieceOfFurniture {
        let mut piece = HomePieceOfFurniture::new(id, id, width, depth, 200.0);
        piece.x = center.x;
        piece.y = center.y;
        piece.angle = angle;
        piece.elevation = elevation;
        piece.width_in_plan = Some(width);
        piece.depth_in_plan = Some(depth);
        piece.height_in_plan = Some(200.0);
        piece.door_or_window = true;
        piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            wall_thickness,
            wall_distance,
            wall_cut_out_on_both_sides: both_sides,
            ..DoorOrWindowData::default()
        });
        piece
    }

    fn room_boundary_metrics(points: &[glam::Vec2]) -> (f32, f32) {
        let room = test_room("metrics", points.to_vec());
        (room.area(), room.perimeter())
    }

    fn assert_same_boundary(left: &[glam::Vec2], right: &[glam::Vec2], tolerance: f32) {
        assert_eq!(left.len(), right.len(), "{left:?} != {right:?}");
        let matches_from = |start: usize, reversed: bool| {
            (0..left.len()).all(|index| {
                let right_index = if reversed {
                    (start + right.len() - index) % right.len()
                } else {
                    (start + index) % right.len()
                };
                left[index].distance(right[right_index]) <= tolerance
            })
        };
        assert!(
            (0..right.len()).any(|start| matches_from(start, false) || matches_from(start, true)),
            "{left:?} != {right:?}"
        );
    }

    fn room_oracle_cases() -> Vec<(&'static str, Home, glam::Vec2)> {
        let straight = |both_sides: bool, wall_distance: f32, depth: f32| {
            let mut home = Home::default();
            rectangle_walls(
                &mut home,
                "outer",
                glam::Vec2::ZERO,
                glam::Vec2::new(200.0, 120.0),
            );
            home.furniture.push(test_door(
                "door",
                glam::Vec2::new(100.0, 0.0),
                40.0,
                depth,
                0.0,
                0.0,
                1.0,
                wall_distance,
                both_sides,
            ));
            home
        };
        let mut overlap = Home::default();
        rectangle_walls(
            &mut overlap,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        overlap.furniture.extend([
            test_door(
                "overlap-a",
                glam::Vec2::new(88.0, 0.0),
                40.0,
                12.0,
                0.0,
                0.0,
                1.0,
                0.0,
                false,
            ),
            test_door(
                "overlap-b",
                glam::Vec2::new(112.0, 0.0),
                40.0,
                12.0,
                0.0,
                0.0,
                1.0,
                0.0,
                false,
            ),
        ]);
        let mut plan_dimensions = Home::default();
        rectangle_walls(
            &mut plan_dimensions,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        let mut plan_dimension_door = test_door(
            "plan-dimension-door",
            glam::Vec2::new(100.0, 0.0),
            20.0,
            20.0,
            0.0,
            0.0,
            0.5,
            0.2,
            true,
        );
        plan_dimension_door.width_in_plan = Some(40.0);
        plan_dimension_door.depth_in_plan = Some(24.0);
        let FurnitureKind::DoorOrWindow(data) = &mut plan_dimension_door.kind else {
            unreachable!()
        };
        data.bound_to_wall = false;
        plan_dimensions.furniture.push(plan_dimension_door);
        let mut adjacent = Home::default();
        rectangle_walls(
            &mut adjacent,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        adjacent.walls.push(test_wall(
            "divider",
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(100.0, 120.0),
        ));
        adjacent.furniture.push(test_door(
            "divider-door",
            glam::Vec2::new(100.0, 60.0),
            40.0,
            12.0,
            std::f32::consts::FRAC_PI_2,
            0.0,
            1.0,
            0.0,
            false,
        ));
        let adjacent_right = adjacent.clone();

        let mut nested = Home::default();
        rectangle_walls(
            &mut nested,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(240.0, 180.0),
        );
        rectangle_walls(
            &mut nested,
            "inner",
            glam::Vec2::new(70.0, 50.0),
            glam::Vec2::new(170.0, 130.0),
        );
        nested.furniture.push(test_door(
            "nested-door",
            glam::Vec2::new(120.0, 50.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        ));

        let mut curved = Home::default();
        let mut curve = test_wall("curve", glam::Vec2::ZERO, glam::Vec2::new(200.0, 0.0));
        curve.arc_extent = Some(-0.7);
        curve.symmetric = true;
        curved.walls.push(curve);
        curved.walls.extend([
            test_wall(
                "right",
                glam::Vec2::new(200.0, 0.0),
                glam::Vec2::new(200.0, 160.0),
            ),
            test_wall(
                "bottom",
                glam::Vec2::new(200.0, 160.0),
                glam::Vec2::new(0.0, 160.0),
            ),
            test_wall("left", glam::Vec2::new(0.0, 160.0), glam::Vec2::ZERO),
        ]);
        let curve_points = curved.wall_plan_points(&curved.walls[0]);
        let left_index = curve_points.len() / 4;
        let right_index = curve_points.len() - 1 - left_index;
        let center = (curve_points[left_index] + curve_points[right_index]) / 2.0;
        let circle_center = curved.walls[0].arc_circle_center();
        let angle = std::f32::consts::FRAC_PI_2
            + (circle_center.y - center.y).atan2(circle_center.x - center.x);
        curved.furniture.push(test_door(
            "curved-door",
            center,
            34.0,
            16.0,
            angle,
            0.0,
            0.625,
            0.1875,
            false,
        ));
        let mut curved_both = curved.clone();
        let FurnitureKind::DoorOrWindow(data) = &mut curved_both.furniture[0].kind else {
            unreachable!()
        };
        data.wall_cut_out_on_both_sides = true;

        let mut filtered = Home::default();
        rectangle_walls(
            &mut filtered,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        let mut visible = test_door(
            "visible",
            glam::Vec2::new(60.0, 0.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        let mut hidden = test_door(
            "hidden",
            glam::Vec2::new(100.0, 0.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        hidden.visible = false;
        let elevated = test_door(
            "elevated",
            glam::Vec2::new(140.0, 0.0),
            30.0,
            12.0,
            0.0,
            20.0,
            1.0,
            0.0,
            false,
        );
        let other_level = Level {
            id: "other".into(),
            properties: Default::default(),
            name: "Other".into(),
            elevation: 300.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        let mut other = test_door(
            "other-level",
            glam::Vec2::new(180.0, 0.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        other.level_id = Some(other_level.id.clone());
        visible.level_id = None;
        filtered.levels.push(other_level);
        filtered
            .furniture
            .extend([visible, hidden, elevated, other]);

        let mut cross_level = Home::default();
        rectangle_walls(
            &mut cross_level,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        let base = Level {
            id: "base".into(),
            properties: Default::default(),
            name: "Base".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        let selected = Level {
            id: "selected".into(),
            properties: Default::default(),
            name: "Selected".into(),
            elevation: 200.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        for wall in &mut cross_level.walls {
            wall.level_id = Some(base.id.clone());
            wall.height = Some(250.0);
        }
        let mut cross_visible = test_door(
            "cross-visible",
            glam::Vec2::new(60.0, 0.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        cross_visible.height = 201.0;
        cross_visible.height_in_plan = Some(201.0);
        cross_visible.level_id = Some(base.id.clone());
        let mut cross_exact = test_door(
            "cross-exact-top",
            glam::Vec2::new(100.0, 0.0),
            30.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        cross_exact.level_id = Some(base.id.clone());
        cross_level.levels.extend([base, selected.clone()]);
        cross_level.selected_level_id = Some(selected.id);
        cross_level.furniture.extend([cross_visible, cross_exact]);

        let mut same_elevation = Home::default();
        rectangle_walls(
            &mut same_elevation,
            "outer",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 120.0),
        );
        let lower_index = Level {
            id: "lower-index".into(),
            properties: Default::default(),
            name: "Lower index".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        let selected_index = Level {
            id: "selected-index".into(),
            properties: Default::default(),
            name: "Selected index".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 1,
            background_image: None,
            visible: true,
            viewable: true,
        };
        for wall in &mut same_elevation.walls {
            wall.level_id = Some(lower_index.id.clone());
            wall.height = Some(250.0);
        }
        let mut lower_door = test_door(
            "lower-index-door",
            glam::Vec2::new(100.0, 0.0),
            40.0,
            12.0,
            0.0,
            0.0,
            1.0,
            0.0,
            false,
        );
        lower_door.level_id = Some(lower_index.id.clone());
        same_elevation
            .levels
            .extend([lower_index, selected_index.clone()]);
        same_elevation.selected_level_id = Some(selected_index.id);
        same_elevation.furniture.push(lower_door);

        vec![
            (
                "straight-regular",
                straight(false, 0.0, 12.0),
                glam::Vec2::new(100.0, 60.0),
            ),
            (
                "straight-both-sides-centered",
                straight(true, 0.0, 20.0),
                glam::Vec2::new(100.0, 60.0),
            ),
            (
                "straight-both-sides-offset",
                straight(true, 0.1, 20.0),
                glam::Vec2::new(100.0, 60.0),
            ),
            (
                "plan-dimensions-and-unbound",
                plan_dimensions,
                glam::Vec2::new(100.0, 60.0),
            ),
            ("overlapping-doors", overlap, glam::Vec2::new(100.0, 60.0)),
            ("adjacent-left", adjacent, glam::Vec2::new(50.0, 60.0)),
            (
                "adjacent-right",
                adjacent_right,
                glam::Vec2::new(150.0, 60.0),
            ),
            ("nested-room", nested, glam::Vec2::new(120.0, 90.0)),
            ("curved-regular", curved, glam::Vec2::new(100.0, 100.0)),
            (
                "curved-both-sides",
                curved_both,
                glam::Vec2::new(100.0, 100.0),
            ),
            (
                "visibility-elevation-level-filter",
                filtered,
                glam::Vec2::new(100.0, 60.0),
            ),
            (
                "cross-level-strict-top-filter",
                cross_level,
                glam::Vec2::new(100.0, 60.0),
            ),
            (
                "same-elevation-lower-index",
                same_elevation,
                glam::Vec2::new(100.0, 60.0),
            ),
        ]
    }

    #[test]
    fn contextual_room_point_actions_roundtrip_and_recompute_wall_interior() {
        let mut home = Home::default();
        home.walls = vec![
            test_wall("top", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0)),
            test_wall(
                "right",
                glam::Vec2::new(100.0, 0.0),
                glam::Vec2::new(100.0, 100.0),
            ),
            test_wall(
                "bottom",
                glam::Vec2::new(100.0, 100.0),
                glam::Vec2::new(0.0, 100.0),
            ),
            test_wall("left", glam::Vec2::new(0.0, 100.0), glam::Vec2::ZERO),
        ];
        home.rooms.push(test_room(
            "room",
            vec![
                glam::Vec2::new(10.0, 10.0),
                glam::Vec2::new(90.0, 10.0),
                glam::Vec2::new(90.0, 90.0),
                glam::Vec2::new(10.0, 90.0),
            ],
        ));
        home.set_selected_items(vec!["room".into()]);
        let original = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert!(PlanEditController::add_point_to_selected_room(
            &mut home,
            &mut history,
            glam::Vec2::new(50.0, 10.0),
        ));
        assert_eq!(home.rooms[0].points.len(), 5);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_ADD_ROOM_POINT_KEY)
        );
        assert!(PlanEditController::is_room_point_deletable_at(
            &home,
            glam::Vec2::new(50.0, 10.0),
            1.0,
        ));
        assert!(PlanEditController::delete_point_from_selected_room(
            &mut home,
            &mut history,
            glam::Vec2::new(50.0, 10.0),
            1.0,
        ));
        assert_eq!(home.rooms[0].points.len(), 4);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_DELETE_ROOM_POINT_KEY)
        );

        assert!(PlanEditController::recompute_selected_room_points(
            &mut home,
            &mut history,
            glam::Vec2::new(50.0, 50.0),
        ));
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_RECOMPUTE_ROOM_POINTS_KEY)
        );
        assert!(
            home.rooms[0]
                .points
                .iter()
                .all(|point| (5.0..=95.0).contains(&point.x) && (5.0..=95.0).contains(&point.y))
        );

        history.undo(&mut home).unwrap();
        history.undo(&mut home).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), original);
        history.redo(&mut home).unwrap();
        history.redo(&mut home).unwrap();
        history.redo(&mut home).unwrap();
        assert_eq!(home.rooms[0].points.len(), 4);
    }

    #[test]
    fn java_room_boundary_oracle_matches_adversarial_cases() {
        let root = repository_root();
        let source = root.join("rust/oracle/java/src/sh3d/oracle/RoomBoundaryOracle.java");
        let source_text = std::fs::read_to_string(&source).unwrap();
        for fragment in [
            "\"straight-both-sides-offset\"",
            "\"overlapping-doors\"",
            "\"adjacent-right\"",
            "\"nested-room\"",
            "\"curved-both-sides\"",
            "\"visibility-elevation-level-filter\"",
            "\"cross-level-strict-top-filter\"",
            "\"same-elevation-lower-index\"",
            "computeRoomPointsAt",
        ] {
            assert!(source_text.contains(fragment), "missing {fragment}");
        }
        let plan_source_bytes = std::fs::read(root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java",
        ))
        .unwrap();
        let plan_source = String::from_utf8_lossy(&plan_source_bytes);
        for fragment in [
            "float epsilon = 0.05f;",
            "door.getWallDistance() + door.getWallThickness() / 2",
            "intersectionCount == 2",
            "getVisibleDoorsAndWindowsAtGround",
            "getPathIterator(null, 0.5f)",
            "Line2D.ptLineDistSq",
        ] {
            assert!(plan_source.contains(fragment), "missing {fragment}");
        }

        let java = root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let jar = root.join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if !java.exists() || !javac.exists() || !jar.exists() {
            return;
        }
        let classes = root.join("rust/target/room-boundary-oracle/classes");
        std::fs::create_dir_all(&classes).unwrap();
        let compiled = Command::new(javac)
            .arg("-encoding")
            .arg("UTF-8")
            .arg("-source")
            .arg("8")
            .arg("-target")
            .arg("8")
            .arg("-classpath")
            .arg(&jar)
            .arg("-d")
            .arg(&classes)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "javac failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let class_path = format!("{};{}", classes.display(), jar.display());
        let output = Command::new(java)
            .arg("-Djava.awt.headless=true")
            .arg("-cp")
            .arg(class_path)
            .arg("sh3d.oracle.RoomBoundaryOracle")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "oracle failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let java_cases: Value = serde_json::from_slice(&output.stdout).unwrap();
        let java_cases = java_cases.as_array().unwrap();
        let rust_cases = room_oracle_cases();
        assert_eq!(java_cases.len(), rust_cases.len());
        for java_case in java_cases {
            let name = java_case["name"].as_str().unwrap();
            let (_, home, point) = rust_cases
                .iter()
                .find(|(candidate, _, _)| *candidate == name)
                .unwrap();
            let rust_points = PlanEditController::room_points_at(home, *point)
                .unwrap_or_else(|| panic!("Rust returned no room for {name}"));
            let java_points = java_case["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|point| {
                    let point = point.as_array().unwrap();
                    glam::Vec2::new(
                        point[0].as_f64().unwrap() as f32,
                        point[1].as_f64().unwrap() as f32,
                    )
                })
                .collect::<Vec<_>>();
            assert_same_boundary(&rust_points, &java_points, 0.001);
            let (area, perimeter) = room_boundary_metrics(&rust_points);
            let java_area = java_case["area"].as_f64().unwrap() as f32;
            let java_perimeter = java_case["perimeter"].as_f64().unwrap() as f32;
            assert!(
                (area - java_area).abs() <= 0.05,
                "{name}: {area} != {java_area}"
            );
            assert!(
                (perimeter - java_perimeter).abs() <= 0.05,
                "{name}: {perimeter} != {java_perimeter}"
            );
        }
    }

    #[test]
    fn doorway_recomputation_after_move_resize_and_delete_is_explicit_and_undoable() {
        fn doorway_home() -> Home {
            let mut home = Home::default();
            rectangle_walls(
                &mut home,
                "outer",
                glam::Vec2::ZERO,
                glam::Vec2::new(200.0, 120.0),
            );
            home.furniture.push(test_door(
                "door",
                glam::Vec2::new(100.0, 0.0),
                40.0,
                12.0,
                0.0,
                0.0,
                1.0,
                0.0,
                false,
            ));
            let points =
                PlanEditController::room_points_at(&home, glam::Vec2::new(100.0, 60.0)).unwrap();
            home.rooms.push(test_room("room", points));
            home
        }

        let mut moved = doorway_home();
        let old_points = moved.rooms[0].points.clone();
        moved.set_selected_items(vec!["door".into()]);
        let mut history = ContextUndoHistory::new();
        PlanEditController::move_selected_items(&mut moved, &mut history, 60.0, 0.0).unwrap();
        assert_eq!(moved.rooms[0].points, old_points);
        moved.set_selected_items(vec!["room".into()]);
        assert!(PlanEditController::recompute_selected_room_points(
            &mut moved,
            &mut history,
            glam::Vec2::new(100.0, 60.0),
        ));
        let moved_points = moved.rooms[0].points.clone();
        assert_ne!(moved_points, old_points);
        history.undo(&mut moved).unwrap();
        assert_eq!(moved.rooms[0].points, old_points);
        history.undo(&mut moved).unwrap();
        assert_eq!(moved.furniture[0].x, 100.0);
        history.redo(&mut moved).unwrap();
        history.redo(&mut moved).unwrap();
        assert_eq!(moved.rooms[0].points, moved_points);

        let mut resized = doorway_home();
        let old_points = resized.rooms[0].points.clone();
        let handle = resized.furniture[0].points()[2];
        let resize = handle_drag(
            PlanHandleTargetKind::Furniture,
            "door".into(),
            PlanHandleOperationKind::Resize,
            None,
            handle,
            handle + glam::Vec2::new(20.0, 0.0),
        );
        let mut history = ContextUndoHistory::new();
        assert!(
            PlanEditController::commit_handle_drag(&mut resized, &mut history, &resize,).unwrap()
        );
        assert_eq!(resized.rooms[0].points, old_points);
        resized.set_selected_items(vec!["room".into()]);
        assert!(PlanEditController::recompute_selected_room_points(
            &mut resized,
            &mut history,
            glam::Vec2::new(100.0, 60.0),
        ));
        assert_ne!(resized.rooms[0].points, old_points);
        history.undo(&mut resized).unwrap();
        history.undo(&mut resized).unwrap();
        assert_eq!(resized.rooms[0].points, old_points);
        assert_eq!(resized.furniture[0].width, 40.0);

        let mut deleted = doorway_home();
        let old_points = deleted.rooms[0].points.clone();
        deleted.set_selected_items(vec!["door".into()]);
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::delete_selection(&mut deleted, &mut history).unwrap(),
            1
        );
        assert_eq!(deleted.rooms[0].points, old_points);
        deleted.set_selected_items(vec!["room".into()]);
        assert!(PlanEditController::recompute_selected_room_points(
            &mut deleted,
            &mut history,
            glam::Vec2::new(100.0, 60.0),
        ));
        assert_eq!(deleted.rooms[0].points.len(), 4);
        history.undo(&mut deleted).unwrap();
        history.undo(&mut deleted).unwrap();
        assert_eq!(deleted.rooms[0].points, old_points);
        assert_eq!(deleted.furniture[0].id, "door");
    }

    #[test]
    fn doorway_boundary_properties_hold_for_transform_order_and_sashes() {
        let (_, base_home, base_point) = room_oracle_cases()
            .into_iter()
            .find(|(name, _, _)| *name == "straight-both-sides-offset")
            .unwrap();
        let base =
            PlanEditController::room_points_at(&base_home, base_point).expect("base room exists");
        for quarter_turns in 0..4 {
            for translation in [
                glam::Vec2::ZERO,
                glam::Vec2::new(357.25, -91.5),
                glam::Vec2::new(-20.0, 480.0),
            ] {
                let angle = quarter_turns as f32 * std::f32::consts::FRAC_PI_2;
                let transform = |point: glam::Vec2| {
                    let (sin, cos) = angle.sin_cos();
                    translation
                        + glam::Vec2::new(
                            point.x * cos - point.y * sin,
                            point.x * sin + point.y * cos,
                        )
                };
                let mut transformed = base_home.clone();
                for wall in &mut transformed.walls {
                    let start = transform(glam::Vec2::new(wall.x_start, wall.y_start));
                    let end = transform(glam::Vec2::new(wall.x_end, wall.y_end));
                    wall.x_start = start.x;
                    wall.y_start = start.y;
                    wall.x_end = end.x;
                    wall.y_end = end.y;
                }
                for piece in &mut transformed.furniture {
                    let center = transform(glam::Vec2::new(piece.x, piece.y));
                    piece.x = center.x;
                    piece.y = center.y;
                    piece.angle += angle;
                }
                let transformed_points =
                    PlanEditController::room_points_at(&transformed, transform(base_point))
                        .unwrap();
                let expected = base.iter().copied().map(transform).collect::<Vec<_>>();
                assert_same_boundary(&transformed_points, &expected, 0.002);
                let (area, perimeter) = room_boundary_metrics(&transformed_points);
                let (expected_area, expected_perimeter) = room_boundary_metrics(&expected);
                assert!((area - expected_area).abs() <= 0.02);
                assert!((perimeter - expected_perimeter).abs() <= 0.02);
            }
        }

        let (_, mut overlap, point) = room_oracle_cases()
            .into_iter()
            .find(|(name, _, _)| *name == "overlapping-doors")
            .unwrap();
        let forward = PlanEditController::room_points_at(&overlap, point).unwrap();
        overlap.furniture.reverse();
        let reversed = PlanEditController::room_points_at(&overlap, point).unwrap();
        assert_same_boundary(&forward, &reversed, 0.001);

        let (_, mut sash_home, point) = room_oracle_cases()
            .into_iter()
            .find(|(name, _, _)| *name == "straight-regular")
            .unwrap();
        let without_sash = PlanEditController::room_points_at(&sash_home, point).unwrap();
        let FurnitureKind::DoorOrWindow(data) = &mut sash_home.furniture[0].kind else {
            unreachable!()
        };
        data.sashes.push(Sash {
            x_axis: 0.2,
            y_axis: 0.5,
            width: 0.5,
            start_angle: 0.0,
            end_angle: std::f32::consts::FRAC_PI_2,
        });
        data.bound_to_wall = false;
        data.wall_width = 0.3;
        data.wall_left = 0.4;
        data.wall_height = 0.6;
        data.wall_top = 0.2;
        let with_sash = PlanEditController::room_points_at(&sash_home, point).unwrap();
        assert_eq!(without_sash, with_sash);
    }

    #[test]
    fn polyline_dimension_and_label_creation_share_plan_snapshot_undo() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        let before = PlanState::capture(&home);
        let polyline = Polyline {
            id: "polyline".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::X * 100.0],
            thickness: 2.0,
            cap_style: Default::default(),
            join_style: Default::default(),
            dash_style: Default::default(),
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: Default::default(),
            end_arrow_style: Default::default(),
            closed_path: false,
            color: 0xFF_00_00_00,
            elevation: None,
            level_id: None,
        };
        assert_eq!(
            PlanEditController::create_polylines(&mut home, &mut history, vec![polyline]).unwrap(),
            1
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_CREATE_POLYLINES_KEY)
        );
        assert!(
            PlanEditController::create_dimension_line(
                &mut home,
                &mut history,
                DimensionLine {
                    id: "dimension".into(),
                    properties: Default::default(),
                    x_start: 0.0,
                    y_start: 0.0,
                    elevation_start: 0.0,
                    x_end: 100.0,
                    y_end: 0.0,
                    elevation_end: 0.0,
                    offset: 20.0,
                    end_mark_size: 10.0,
                    pitch: 0.0,
                    length_style: None,
                    color: None,
                    visible_in_3d: false,
                    level_id: None,
                },
            )
            .unwrap()
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_CREATE_DIMENSION_LINE_KEY)
        );
        assert!(
            PlanEditController::create_label(
                &mut home,
                &mut history,
                Label {
                    id: "label".into(),
                    properties: Default::default(),
                    text: "Text".to_owned(),
                    x: 20.0,
                    y: 30.0,
                    style: None,
                    color: None,
                    outline_color: None,
                    angle: 0.0,
                    pitch: None,
                    elevation: 0.0,
                    level_id: None,
                },
            )
            .unwrap()
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_CREATE_LABEL_KEY)
        );
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("label")]);

        history.undo(&mut home).unwrap();
        history.undo(&mut home).unwrap();
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
    }

    #[test]
    fn snapping_wall_creation_joins_endpoint_and_roundtrips_one_edit() {
        let mut home = Home::default();
        home.walls.push(test_wall(
            "existing",
            glam::Vec2::ZERO,
            glam::Vec2::new(100.0, 0.0),
        ));
        let before = PlanState::capture(&home);
        let creation = WallCreation::isolated(test_wall(
            "new",
            glam::Vec2::new(101.0, 1.0),
            glam::Vec2::new(101.0, 98.23),
        ));
        let mut history = ContextUndoHistory::new();
        let (count, feedback) = PlanEditController::create_walls_with_snapping(
            &mut home,
            &mut history,
            vec![creation],
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(!feedback.is_empty());
        assert_eq!((home.walls[1].x_start, home.walls[1].y_start), (100.0, 0.0));
        assert_eq!(
            home.walls[1]
                .wall_at_start_id
                .as_ref()
                .map(ObjectId::as_str),
            Some("existing")
        );
        assert_eq!(
            home.walls[0].wall_at_end_id.as_ref().map(ObjectId::as_str),
            Some("new")
        );
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);
    }

    #[test]
    fn room_double_click_creates_outside_joined_walls_in_one_edit() {
        let mut home = Home::default();
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                glam::Vec2::new(0.0, 0.0),
                glam::Vec2::new(100.0, 0.0),
                glam::Vec2::new(100.0, 80.0),
                glam::Vec2::new(0.0, 80.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::create_walls_around_room(
                &mut home,
                &mut history,
                &"room".into(),
                10.0,
            )
            .unwrap(),
            4
        );
        assert_eq!(history.past_len(), 1);
        assert!(home.walls.iter().all(|wall| {
            wall.x_start <= -5.0
                || wall.x_start >= 105.0
                || wall.y_start <= -5.0
                || wall.y_start >= 85.0
        }));
        assert!(
            home.walls
                .iter()
                .all(|wall| { wall.wall_at_start_id.is_some() && wall.wall_at_end_id.is_some() })
        );
        history.undo(&mut home).unwrap();
        assert!(home.walls.is_empty());
    }

    #[test]
    fn room_wall_creation_clips_sides_already_covered_by_existing_walls() {
        let mut home = Home::default();
        home.walls.push(test_wall(
            "existing",
            glam::Vec2::new(20.0, -5.0),
            glam::Vec2::new(80.0, -5.0),
        ));
        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            points: vec![
                glam::Vec2::new(0.0, 0.0),
                glam::Vec2::new(100.0, 0.0),
                glam::Vec2::new(100.0, 80.0),
                glam::Vec2::new(0.0, 80.0),
            ],
            name: None,
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::create_walls_around_room(
                &mut home,
                &mut history,
                &"room".into(),
                10.0,
            )
            .unwrap(),
            5
        );
        assert_eq!(home.walls.len(), 6);
        assert!(
            home.walls[1..].iter().all(|wall| {
                wall.y_start != -5.0 || wall.x_end <= 20.01 || wall.x_start >= 79.99
            })
        );
    }

    #[test]
    fn dimension_double_click_measures_nearby_furniture_side() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 75.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        let line = PlanEditController::measuring_dimension_line_at(
            &home,
            glam::Vec2::new(100.0, 75.5),
            4.0,
            PlanSnappingOptions {
                preference_enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            (glam::Vec2::new(line.x_start, line.y_start)
                .distance(glam::Vec2::new(line.x_end, line.y_end))
                - 100.0)
                .abs()
                < 1e-4
        );
        assert!(line.x_start <= line.x_end);
        assert_eq!(line.offset, 0.0);
    }

    #[test]
    fn snapping_handle_session_uses_imperial_length_and_exposes_feedback() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 10.0, 10.0, 3.0);
        piece.x = 20.0;
        piece.y = 20.0;
        home.furniture.push(piece);
        let drag = handle_drag(
            PlanHandleTargetKind::Furniture,
            "piece".into(),
            PlanHandleOperationKind::ResizeHeight,
            None,
            glam::Vec2::ZERO,
            glam::Vec2::new(0.0, -0.1),
        );
        let options = PlanSnappingOptions {
            unit: crate::PlanLengthUnit::InchFraction,
            pixels_per_centimeter: 10.0,
            ..Default::default()
        };
        let mut session =
            PlanEditController::begin_handle_drag_with_snapping(&home, drag, options).unwrap();
        session
            .update(&mut home, glam::Vec2::new(0.0, -0.1))
            .unwrap();
        assert!((home.furniture[0].height - 3.175).abs() < 1e-5);
        assert!(session.snap_feedback().is_some());
        session.set_snapping_options(PlanSnappingOptions {
            modifier_toggled: true,
            ..options
        });
        session
            .update(&mut home, glam::Vec2::new(0.0, -0.1))
            .unwrap();
        assert!((home.furniture[0].height - 3.1).abs() < 1e-5);
        assert!(session.snap_feedback().is_none());
        session.set_snapping_options(options);
        let mut history = ContextUndoHistory::new();
        assert!(
            session
                .commit(&mut home, &mut history, glam::Vec2::new(0.0, -0.1))
                .unwrap()
        );
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture[0].height, 3.0);
    }

    #[test]
    fn snapping_single_door_move_embeds_and_binds_it_to_wall() {
        let mut home = Home::default();
        home.walls.push(test_wall(
            "wall",
            glam::Vec2::ZERO,
            glam::Vec2::new(200.0, 0.0),
        ));
        let mut door = HomePieceOfFurniture::new("door", "Door", 80.0, 10.0, 210.0);
        door.x = 100.0;
        door.y = 50.0;
        door.door_or_window = true;
        door.kind = FurnitureKind::DoorOrWindow(Default::default());
        home.furniture.push(door);
        home.set_selected_items(vec!["door".into()]);
        let mut history = ContextUndoHistory::new();
        let (count, feedback) = PlanEditController::move_selected_items_with_snapping(
            &mut home,
            &mut history,
            glam::Vec2::new(100.0, 50.0),
            glam::Vec2::new(100.0, 2.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(matches!(
            feedback.map(|feedback| feedback.target),
            Some(PlanSnapTarget::WallSide { .. })
        ));
        let FurnitureKind::DoorOrWindow(window) = &home.furniture[0].kind else {
            panic!("door subtype was preserved");
        };
        assert!(window.bound_to_wall);
        assert!((home.furniture[0].depth - 10.00075).abs() < 1e-5);
        assert_eq!(history.past_len(), 1);
    }

    #[test]
    fn live_move_session_updates_modifiers_cancels_and_commits_one_edit() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["chair".into()]);
        let before = PlanState::capture(&home);

        let mut session = PlanEditController::begin_move_with_snapping(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();
        session.set_snapping_options(PlanSnappingOptions {
            alignment_activated: true,
            ..Default::default()
        });
        session
            .update(&mut home, glam::Vec2::new(120.0, 108.0))
            .unwrap();
        assert!((home.furniture[0].x - 120.0).abs() < 1e-4);
        assert!((home.furniture[0].y - 100.0).abs() < 1e-4);
        session.cancel(&mut home);
        assert_plan_state(&home, &before);

        let mut session = PlanEditController::begin_move_with_snapping(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions {
                alignment_activated: true,
                ..Default::default()
            },
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(120.0, 108.0))
            .unwrap();
        let mut history = ContextUndoHistory::new();
        let (count, _) = session
            .commit(&mut home, &mut history, glam::Vec2::new(120.0, 108.0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);
    }

    #[test]
    fn duplication_toggle_mid_drag_creates_stable_duplicate_then_discards_it() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["chair".into()]);
        let before = PlanState::capture(&home);
        let chair_id: ObjectId = "chair".into();

        let mut session = PlanEditController::begin_move_with_snapping(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();

        // A plain move (duplication not requested yet) only relocates the
        // original, matching the drag's initial state before any modifier
        // is pressed.
        session
            .update(&mut home, glam::Vec2::new(120.0, 100.0))
            .unwrap();
        assert!(!session.is_duplicating());
        assert_eq!(home.furniture.len(), 1);
        assert!((home.furniture[0].x - 120.0).abs() < 1e-4);

        // Turning duplication on mid-drag duplicates the original at its
        // *pre-drag* position and starts moving the duplicate instead,
        // matching `toggleDuplication(true)`'s "duplicate original items"
        // and "put original items back to their initial location" steps.
        session.set_duplication_requested(true);
        session
            .update(&mut home, glam::Vec2::new(130.0, 100.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.furniture.len(), 2);
        let original = home.furniture.iter().find(|p| p.id == chair_id).unwrap();
        assert_eq!((original.x, original.y), (100.0, 100.0));
        let duplicate = home
            .furniture
            .iter()
            .find(|p| p.id != chair_id)
            .expect("a duplicate piece should exist");
        assert!((duplicate.x - 130.0).abs() < 1e-4);
        assert_eq!(
            home.selected_item_ids(),
            std::slice::from_ref(&duplicate.id)
        );
        let first_duplicate_id = duplicate.id.clone();

        // While duplication stays on, repeated updates keep the same
        // duplicate identity and just move it further.
        session
            .update(&mut home, glam::Vec2::new(150.0, 100.0))
            .unwrap();
        assert_eq!(home.furniture.len(), 2);
        let duplicate = home
            .furniture
            .iter()
            .find(|p| p.id == first_duplicate_id)
            .expect("the duplicate identity must be stable across frames");
        assert!((duplicate.x - 150.0).abs() < 1e-4);

        // Turning duplication back off discards the duplicate and resumes
        // moving the original from the current pointer location, matching
        // `toggleDuplication(false)`.
        session.set_duplication_requested(false);
        session
            .update(&mut home, glam::Vec2::new(160.0, 100.0))
            .unwrap();
        assert!(!session.is_duplicating());
        assert_eq!(home.furniture.len(), 1);
        assert_eq!(home.furniture[0].id, chair_id);
        assert!((home.furniture[0].x - 160.0).abs() < 1e-4);

        // Toggling it on yet again must mint a brand-new duplicate identity
        // rather than resurrecting the discarded one.
        session.set_duplication_requested(true);
        session
            .update(&mut home, glam::Vec2::new(170.0, 100.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.furniture.len(), 2);
        let second_duplicate = home
            .furniture
            .iter()
            .find(|p| p.id != chair_id)
            .expect("a fresh duplicate should exist");
        assert_ne!(
            second_duplicate.id, first_duplicate_id,
            "toggling off then on again must recompute duplicated items, not reuse the old ones"
        );

        session.cancel(&mut home);
        assert_plan_state(&home, &before);
    }

    #[test]
    fn ctrl_drag_duplicates_with_exactly_one_undo_entry() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["chair".into()]);
        let before = PlanState::capture(&home);
        let chair_id: ObjectId = "chair".into();

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(140.0, 100.0))
            .unwrap();
        assert!(session.is_duplicating());

        let mut history = ContextUndoHistory::new();
        let (count, _) = session
            .commit(&mut home, &mut history, glam::Vec2::new(140.0, 100.0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_DUPLICATE_SELECTION_KEY)
        );

        assert_eq!(home.furniture.len(), 2);
        let original = home.furniture.iter().find(|p| p.id == chair_id).unwrap();
        assert_eq!((original.x, original.y), (100.0, 100.0));
        let duplicate_id = home
            .furniture
            .iter()
            .find(|p| p.id != chair_id)
            .unwrap()
            .id
            .clone();
        assert_eq!(home.selected_item_ids(), &[duplicate_id]);
        let after = PlanState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);
        history.redo(&mut home).unwrap();
        assert_plan_state(&home, &after);
    }

    #[test]
    fn ctrl_click_without_mouse_move_does_not_duplicate_or_post_undo() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["chair".into()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        let count = session
            .update(&mut home, glam::Vec2::new(100.0, 100.0))
            .unwrap();
        assert_eq!(count, 0);
        assert!(!session.mouse_moved());
        assert!(!session.is_duplicating());
        assert_eq!(home.furniture.len(), 1);

        let mut history = ContextUndoHistory::new();
        let (count, feedback) = session
            .commit(&mut home, &mut history, glam::Vec2::new(100.0, 100.0))
            .unwrap();
        assert_eq!(count, 0);
        assert!(feedback.is_none());
        assert_eq!(history.past_len(), 0);
        assert_eq!(home.furniture.len(), 1);
        assert_eq!((home.furniture[0].x, home.furniture[0].y), (100.0, 100.0));
        assert!(!home.modified);
    }

    #[test]
    fn duplication_of_joined_wall_pair_preserves_mutual_joins_and_leaves_originals_untouched() {
        let mut home = Home::default();
        let mut wall_a = test_wall("wall-a", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0));
        let mut wall_b = test_wall(
            "wall-b",
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(100.0, 100.0),
        );
        wall_a.wall_at_end_id = Some(wall_b.id.clone());
        wall_b.wall_at_start_id = Some(wall_a.id.clone());
        home.walls.extend([wall_a.clone(), wall_b.clone()]);
        home.set_selected_items(vec![wall_a.id.clone(), wall_b.id.clone()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::ZERO,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(20.0, 30.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.walls.len(), 4);

        let original_a = home.walls.iter().find(|w| w.id == wall_a.id).unwrap();
        let original_b = home.walls.iter().find(|w| w.id == wall_b.id).unwrap();
        assert_eq!(original_a.wall_at_end_id, Some(wall_b.id.clone()));
        assert_eq!(original_b.wall_at_start_id, Some(wall_a.id.clone()));
        assert_eq!((original_a.x_start, original_a.y_start), (0.0, 0.0));

        let duplicate_a = home
            .walls
            .iter()
            .find(|w| {
                w.id != wall_a.id
                    && w.id != wall_b.id
                    && (w.x_start - 20.0).abs() < 1e-4
                    && (w.y_start - 30.0).abs() < 1e-4
            })
            .expect("duplicate of wall-a");
        let duplicate_b = home
            .walls
            .iter()
            .find(|w| w.id != wall_a.id && w.id != wall_b.id && (w.x_start - 120.0).abs() < 1e-4)
            .expect("duplicate of wall-b");
        assert_eq!(duplicate_a.wall_at_end_id, Some(duplicate_b.id.clone()));
        assert_eq!(duplicate_b.wall_at_start_id, Some(duplicate_a.id.clone()));
        assert_ne!(duplicate_a.id, wall_a.id);
        assert_ne!(duplicate_b.id, wall_b.id);
    }

    #[test]
    fn duplication_of_one_wall_in_a_chain_drops_the_unduplicated_neighbor_reference() {
        let mut home = Home::default();
        let mut wall_a = test_wall("wall-a", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0));
        let mut wall_b = test_wall(
            "wall-b",
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(100.0, 100.0),
        );
        wall_a.wall_at_end_id = Some(wall_b.id.clone());
        wall_b.wall_at_start_id = Some(wall_a.id.clone());
        home.walls.extend([wall_a.clone(), wall_b.clone()]);
        // Only wall-a is selected and duplicated; wall-b stays untouched.
        home.set_selected_items(vec![wall_a.id.clone()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::ZERO,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(20.0, 0.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.walls.len(), 3);
        let duplicate = home
            .walls
            .iter()
            .find(|w| w.id != wall_a.id && w.id != wall_b.id)
            .expect("duplicate of wall-a");
        assert_eq!(
            duplicate.wall_at_end_id, None,
            "wall-b wasn't duplicated, so the duplicate must not reference the original wall-b"
        );
        let original_a = home.walls.iter().find(|w| w.id == wall_a.id).unwrap();
        let original_b = home.walls.iter().find(|w| w.id == wall_b.id).unwrap();
        assert_eq!(original_a.wall_at_end_id, Some(wall_b.id.clone()));
        assert_eq!(original_b.wall_at_start_id, Some(wall_a.id.clone()));
    }

    #[test]
    fn duplication_covers_room_polyline_dimension_line_label_and_furniture_together() {
        let mut home = Home::default();
        home.rooms.push(test_room(
            "room",
            vec![
                glam::Vec2::ZERO,
                glam::Vec2::new(100.0, 0.0),
                glam::Vec2::new(100.0, 100.0),
                glam::Vec2::new(0.0, 100.0),
            ],
        ));
        home.polylines.push(Polyline {
            id: "polyline".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::X * 50.0],
            thickness: 2.0,
            cap_style: Default::default(),
            join_style: Default::default(),
            dash_style: Default::default(),
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: Default::default(),
            end_arrow_style: Default::default(),
            closed_path: false,
            color: 0xFF_00_00_00,
            elevation: None,
            level_id: None,
        });
        home.dimension_lines.push(DimensionLine {
            id: "dimension".into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            elevation_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            elevation_end: 0.0,
            offset: 20.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        });
        home.labels.push(Label {
            id: "label".into(),
            properties: Default::default(),
            text: "Text".to_owned(),
            x: 20.0,
            y: 30.0,
            style: None,
            color: None,
            outline_color: None,
            angle: 0.0,
            pitch: None,
            elevation: 0.0,
            level_id: None,
        });
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 10.0;
        piece.y = 10.0;
        home.furniture.push(piece);

        let selection = vec![
            ObjectId::from("room"),
            ObjectId::from("polyline"),
            ObjectId::from("dimension"),
            ObjectId::from("label"),
            ObjectId::from("chair"),
        ];
        home.set_selected_items(selection.clone());

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::ZERO,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(5.0, 7.0))
            .unwrap();
        assert!(session.is_duplicating());

        assert_eq!(home.rooms.len(), 2);
        assert_eq!(home.polylines.len(), 2);
        assert_eq!(home.dimension_lines.len(), 2);
        assert_eq!(home.labels.len(), 2);
        assert_eq!(home.furniture.len(), 2);

        let selected = home.selected_item_ids().to_vec();
        assert_eq!(selected.len(), 5);
        for id in &selection {
            assert!(
                !selected.contains(id),
                "the duplicated selection must replace the originals, not include them"
            );
        }

        let new_room = home
            .rooms
            .iter()
            .find(|room| selected.contains(&room.id))
            .unwrap();
        assert_eq!(new_room.points[0], glam::Vec2::new(5.0, 7.0));
        let old_room = home
            .rooms
            .iter()
            .find(|room| !selected.contains(&room.id))
            .unwrap();
        assert_eq!(old_room.points[0], glam::Vec2::ZERO);

        let new_polyline = home
            .polylines
            .iter()
            .find(|polyline| selected.contains(&polyline.id))
            .unwrap();
        assert_eq!(new_polyline.points[0], glam::Vec2::new(5.0, 7.0));

        let new_dimension = home
            .dimension_lines
            .iter()
            .find(|line| selected.contains(&line.id))
            .unwrap();
        assert_eq!((new_dimension.x_start, new_dimension.y_start), (5.0, 7.0));

        let new_label = home
            .labels
            .iter()
            .find(|label| selected.contains(&label.id))
            .unwrap();
        assert_eq!((new_label.x, new_label.y), (25.0, 37.0));

        let new_chair = home
            .furniture
            .iter()
            .find(|piece| selected.contains(&piece.id))
            .unwrap();
        assert_eq!((new_chair.x, new_chair.y), (15.0, 17.0));
    }

    #[test]
    fn duplication_of_furniture_group_recursively_duplicates_children() {
        let mut home = Home::default();
        let mut child_a = HomePieceOfFurniture::new("child-a", "ChildA", 20.0, 20.0, 30.0);
        child_a.x = 10.0;
        child_a.y = 10.0;
        let mut child_b = HomePieceOfFurniture::new("child-b", "ChildB", 20.0, 20.0, 30.0);
        child_b.x = 30.0;
        child_b.y = 10.0;
        let mut group = HomePieceOfFurniture::new("group", "Group", 40.0, 20.0, 30.0);
        group.x = 20.0;
        group.y = 10.0;
        group.kind = FurnitureKind::Group;
        group.children = vec![child_a, child_b];
        home.furniture.push(group);
        home.set_selected_items(vec!["group".into()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::new(20.0, 10.0),
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(40.0, 10.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.furniture.len(), 2);

        let group_id: ObjectId = "group".into();
        let original = home.furniture.iter().find(|p| p.id == group_id).unwrap();
        assert_eq!((original.x, original.y), (20.0, 10.0));
        assert_eq!(original.children.len(), 2);
        assert_eq!(original.children[0].id, ObjectId::from("child-a"));
        assert_eq!(original.children[1].id, ObjectId::from("child-b"));

        let duplicate = home
            .furniture
            .iter()
            .find(|p| p.id != group_id)
            .expect("a duplicated group should exist");
        assert_ne!(duplicate.id, group_id);
        assert!((duplicate.x - 40.0).abs() < 1e-4);
        assert_eq!(duplicate.children.len(), 2);
        assert_ne!(duplicate.children[0].id, ObjectId::from("child-a"));
        assert_ne!(duplicate.children[1].id, ObjectId::from("child-b"));
        assert_ne!(duplicate.children[0].id, duplicate.children[1].id);
        // Children move along with their group by the same delta.
        assert!((duplicate.children[0].x - 30.0).abs() < 1e-4);
        assert!((duplicate.children[1].x - 50.0).abs() < 1e-4);
    }

    #[test]
    fn duplication_assigns_the_currently_selected_level_not_the_original_items_level() {
        let mut home = Home::default();
        let level_a = Level {
            id: "level-a".into(),
            properties: Default::default(),
            name: "A".into(),
            elevation: 0.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        let level_b = Level {
            id: "level-b".into(),
            properties: Default::default(),
            name: "B".into(),
            elevation: 250.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 1,
            background_image: None,
            visible: true,
            viewable: true,
        };
        home.levels.push(level_a.clone());
        home.levels.push(level_b.clone());
        let mut wall = test_wall("wall", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0));
        wall.level_id = Some(level_a.id.clone());
        home.walls.push(wall);
        home.selected_level_id = Some(level_b.id.clone());
        home.set_selected_items(vec!["wall".into()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::ZERO,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(10.0, 0.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert_eq!(home.walls.len(), 2);

        let wall_id: ObjectId = "wall".into();
        let original = home.walls.iter().find(|w| w.id == wall_id).unwrap();
        assert_eq!(original.level_id, Some(level_a.id));
        let duplicate = home.walls.iter().find(|w| w.id != wall_id).unwrap();
        assert_eq!(
            duplicate.level_id,
            Some(level_b.id),
            "the duplicate must land on the currently selected level, not the original's level"
        );
    }

    #[test]
    fn duplication_unlocks_base_plan_only_at_commit_not_during_live_preview() {
        let mut home = Home::default();
        home.walls.push(test_wall(
            "wall",
            glam::Vec2::ZERO,
            glam::Vec2::new(100.0, 0.0),
        ));
        home.base_plan_locked = true;
        home.set_selected_items(vec!["wall".into()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::ZERO,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(10.0, 0.0))
            .unwrap();
        assert!(session.is_duplicating());
        assert!(
            home.base_plan_locked,
            "live duplication preview must not unlock the base plan"
        );

        let mut history = ContextUndoHistory::new();
        let (count, _) = session
            .commit(&mut home, &mut history, glam::Vec2::new(10.0, 0.0))
            .unwrap();
        assert_eq!(count, 1);
        assert!(
            !home.base_plan_locked,
            "committing a duplicated base-plan wall must unlock the base plan, matching postCreateWalls"
        );
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert!(
            home.base_plan_locked,
            "undo must restore the previous lock state"
        );
    }

    #[test]
    fn duplication_disabled_for_all_levels_selection_falls_back_to_plain_move() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 40.0, 80.0);
        piece.x = 100.0;
        piece.y = 100.0;
        home.furniture.push(piece);
        home.set_selected_items(vec!["chair".into()]);
        home.all_levels_selection = true;

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            glam::Vec2::new(100.0, 100.0),
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, glam::Vec2::new(130.0, 100.0))
            .unwrap();
        assert!(
            !session.is_duplicating(),
            "an all-levels selection must never duplicate, matching \
             duplicationActivated &= !home.isAllLevelsSelection()"
        );
        assert_eq!(home.furniture.len(), 1);
        assert!((home.furniture[0].x - 130.0).abs() < 1e-4);
    }

    #[test]
    fn duplication_ineligible_for_lone_compass_selection() {
        let mut home = Home::default();
        let compass_start = glam::Vec2::new(home.compass.x, home.compass.y);
        home.set_selected_items(vec![home.compass.id.clone()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            compass_start,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, compass_start + glam::Vec2::new(30.0, 0.0))
            .unwrap();
        assert!(
            !session.is_duplicating(),
            "a lone compass selection must never duplicate, matching toggleDuplication's guard"
        );
        assert!((home.compass.x - (compass_start.x + 30.0)).abs() < 1e-4);
    }

    #[test]
    fn duplication_ineligible_for_lone_top_camera_selection() {
        let mut home = Home::default();
        let camera_start = glam::Vec2::new(home.top_camera.x, home.top_camera.y);
        home.set_selected_items(vec![home.top_camera.id.clone()]);

        let mut session = PlanEditController::begin_move_with_snapping_and_duplication(
            &home,
            camera_start,
            PlanSnappingOptions::default(),
            true,
        )
        .unwrap();
        session
            .update(&mut home, camera_start + glam::Vec2::new(30.0, 0.0))
            .unwrap();
        assert!(
            !session.is_duplicating(),
            "a lone camera selection must never duplicate, matching toggleDuplication's guard"
        );
        assert!((home.top_camera.x - (camera_start.x + 30.0)).abs() < 1e-4);
    }

    #[test]
    fn furniture_handles_keep_java_anchor_rotation_and_single_undo_edit() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("chair", "Chair", 100.0, 50.0, 80.0);
        piece.x = 100.0;
        piece.y = 80.0;
        let id = piece.id.clone();
        let resize_handle = piece.points()[2];
        home.furniture.push(piece);
        home.set_selected_items(vec![id.clone()]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        let resize = handle_drag(
            PlanHandleTargetKind::Furniture,
            id.clone(),
            PlanHandleOperationKind::Resize,
            Some(2),
            resize_handle,
            resize_handle + glam::Vec2::new(20.0, 10.0),
        );

        assert!(PlanEditController::commit_handle_drag(&mut home, &mut history, &resize).unwrap());
        let resized = &home.furniture[0];
        assert!((resized.width - 120.0).abs() < 1e-4);
        assert!((resized.depth - 60.0).abs() < 1e-4);
        assert!((resized.x - 110.0).abs() < 1e-4);
        assert!((resized.y - 85.0).abs() < 1e-4);
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some("PlanController.undoPieceOfFurnitureWidthAndDepthResizeName")
        );
        history.undo(&mut home).unwrap();
        assert_plan_state(&home, &before);

        let center = glam::Vec2::new(home.furniture[0].x, home.furniture[0].y);
        let mut rotate = handle_drag(
            PlanHandleTargetKind::Furniture,
            id,
            PlanHandleOperationKind::Rotate,
            Some(0),
            center + glam::Vec2::X * 20.0,
            center + glam::Vec2::Y * 20.0,
        );
        rotate.magnetism_enabled = true;
        PlanEditController::preview_handle_drag(&mut home, &rotate).unwrap();
        assert!((home.furniture[0].angle - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn fixed_open_door_resize_keeps_width_depth_ratio_without_scaling_height() {
        let mut home = Home::default();
        let mut door = HomePieceOfFurniture::new("open-door", "Open door", 91.5, 68.0, 208.5);
        door.x = 100.0;
        door.y = 100.0;
        door.width_in_plan = Some(91.5);
        door.depth_in_plan = Some(68.0);
        door.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            width_depth_deformable: false,
            bound_to_wall: false,
            ..DoorOrWindowData::default()
        });
        let original = door.clone();
        let handle = door.points()[2];
        home.furniture.push(door);

        let resize = handle_drag(
            PlanHandleTargetKind::Furniture,
            "open-door".into(),
            PlanHandleOperationKind::Resize,
            Some(2),
            handle,
            handle + glam::Vec2::new(-45.75, 20.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &resize).unwrap();

        let resized = &home.furniture[0];
        assert!((resized.width - 45.75).abs() < 1e-4);
        assert!((resized.depth - 34.0).abs() < 1e-4);
        assert!((resized.width_in_plan.unwrap() - 45.75).abs() < 1e-4);
        assert!((resized.depth_in_plan.unwrap() - 34.0).abs() < 1e-4);
        assert!((resized.height - 208.5).abs() < 1e-4);

        let mut magnetic_home = Home::default();
        let magnetic_handle = original.points()[2];
        magnetic_home.furniture.push(original);
        let mut magnetic_resize = handle_drag(
            PlanHandleTargetKind::Furniture,
            "open-door".into(),
            PlanHandleOperationKind::Resize,
            Some(2),
            magnetic_handle,
            magnetic_handle + glam::Vec2::new(-43.0, 20.0),
        );
        magnetic_resize.magnetism_enabled = true;
        PlanEditController::preview_handle_drag(&mut magnetic_home, &magnetic_resize).unwrap();

        let magnetized = &magnetic_home.furniture[0];
        assert!((magnetized.width / magnetized.depth - 91.5 / 68.0).abs() < 1e-4);
        assert!((magnetized.height - 208.5).abs() < 1e-4);
    }

    #[test]
    fn live_handle_session_restores_geometry_without_dropping_home_listeners() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 100.0, 50.0, 75.0);
        piece.x = 100.0;
        piece.y = 100.0;
        let position = piece.points()[2];
        home.furniture.push(piece);
        home.set_selected_items(vec!["piece".into()]);
        let selection_events = Rc::new(Cell::new(0));
        let listener_events = Rc::clone(&selection_events);
        home.add_selection_listener(move |_| listener_events.set(listener_events.get() + 1));

        let drag = handle_drag(
            PlanHandleTargetKind::Furniture,
            "piece".into(),
            PlanHandleOperationKind::Resize,
            Some(2),
            position,
            position,
        );
        let mut session = PlanEditController::begin_handle_drag(&home, drag).unwrap();
        session
            .update(&mut home, position + glam::Vec2::new(20.0, 10.0))
            .unwrap();
        assert_ne!(home.furniture[0].width, 100.0);
        session.cancel(&mut home);
        assert_eq!(home.furniture[0].width, 100.0);

        let event_count = selection_events.get();
        home.set_selected_items(Vec::new());
        assert_eq!(selection_events.get(), event_count + 1);
    }

    #[test]
    fn elevation_dimension_handles_rotate_and_keep_java_vertical_span_constraints() {
        let mut home = Home::default();
        home.dimension_lines.push(DimensionLine {
            id: "elevation-dimension".into(),
            properties: Default::default(),
            x_start: 10.0,
            y_start: 20.0,
            elevation_start: 100.0,
            x_end: 10.0,
            y_end: 20.0,
            elevation_end: 300.0,
            offset: 15.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        });
        let center = glam::Vec2::new(10.0, 20.0);
        let mut rotate = handle_drag(
            PlanHandleTargetKind::DimensionLine,
            "elevation-dimension".into(),
            PlanHandleOperationKind::Rotate,
            None,
            center + glam::Vec2::X,
            center + glam::Vec2::Y,
        );
        rotate.magnetism_enabled = true;
        PlanEditController::preview_handle_drag(&mut home, &rotate).unwrap();
        assert!((home.dimension_lines[0].pitch - std::f32::consts::FRAC_PI_2).abs() < 1e-5);

        let resize_height = handle_drag(
            PlanHandleTargetKind::DimensionLine,
            "elevation-dimension".into(),
            PlanHandleOperationKind::ResizeHeight,
            None,
            glam::Vec2::ZERO,
            glam::Vec2::new(0.0, 50.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &resize_height).unwrap();
        assert_eq!(home.dimension_lines[0].elevation_start, 100.0);
        assert_eq!(home.dimension_lines[0].elevation_end, 250.0);

        let elevate = handle_drag(
            PlanHandleTargetKind::DimensionLine,
            "elevation-dimension".into(),
            PlanHandleOperationKind::Elevate,
            None,
            glam::Vec2::ZERO,
            glam::Vec2::new(0.0, -500.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &elevate).unwrap();
        assert!((home.dimension_lines[0].elevation_start - 249.9).abs() < 1e-4);
    }

    #[test]
    fn wall_room_and_polyline_point_drags_preserve_pointer_offset_and_joins() {
        let mut home = Home::default();
        let mut first = Wall {
            id: "wall-a".into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            thickness: 10.0,
            height: None,
            height_at_end: None,
            arc_extent: None,
            level_id: None,
            wall_at_start_id: None,
            wall_at_end_id: Some("wall-b".into()),
            left_side_color: None,
            left_side_texture: None,
            left_side_shininess: 0.0,
            left_side_baseboard: None,
            right_side_color: None,
            right_side_texture: None,
            right_side_shininess: 0.0,
            right_side_baseboard: None,
            pattern: None,
            top_color: None,
            symmetric: false,
        };
        let mut second = first.clone();
        second.id = "wall-b".into();
        second.x_start = 100.0;
        second.x_end = 100.0;
        second.y_end = 100.0;
        second.wall_at_start_id = Some("wall-a".into());
        second.wall_at_end_id = None;
        first.wall_at_end_id = Some(second.id.clone());
        home.walls = vec![first, second];
        let mut wall_drag = handle_drag(
            PlanHandleTargetKind::Wall,
            "wall-a".into(),
            PlanHandleOperationKind::Resize,
            Some(1),
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(132.0, 27.0),
        );
        wall_drag.start_pointer_cm += glam::Vec2::new(2.0, -3.0);
        wall_drag.current_pointer_cm += glam::Vec2::new(2.0, -3.0);
        PlanEditController::preview_handle_drag(&mut home, &wall_drag).unwrap();
        assert_eq!((home.walls[0].x_end, home.walls[0].y_end), (132.0, 27.0));
        assert_eq!(
            (home.walls[1].x_start, home.walls[1].y_start),
            (132.0, 27.0)
        );

        home.rooms.push(Room {
            id: "room".into(),
            properties: Default::default(),
            name: None,
            points: vec![glam::Vec2::ZERO, glam::Vec2::X, glam::Vec2::ONE],
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
        let room_drag = handle_drag(
            PlanHandleTargetKind::Room,
            "room".into(),
            PlanHandleOperationKind::Resize,
            Some(1),
            glam::Vec2::X,
            glam::Vec2::new(4.0, 5.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &room_drag).unwrap();
        assert_eq!(home.rooms[0].points[1], glam::Vec2::new(4.0, 5.0));

        home.polylines.push(Polyline {
            id: "line".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::ONE],
            thickness: 1.0,
            cap_style: Default::default(),
            join_style: Default::default(),
            dash_style: Default::default(),
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: Default::default(),
            end_arrow_style: Default::default(),
            color: 0,
            closed_path: false,
            elevation: None,
            level_id: None,
        });
        let line_drag = handle_drag(
            PlanHandleTargetKind::Polyline,
            "line".into(),
            PlanHandleOperationKind::Resize,
            Some(1),
            glam::Vec2::ONE,
            glam::Vec2::new(8.0, 9.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &line_drag).unwrap();
        assert_eq!(home.polylines[0].points[1], glam::Vec2::new(8.0, 9.0));
    }

    #[test]
    fn label_elevation_and_compass_rotation_follow_source_clamps_and_steps() {
        let mut home = Home::default();
        home.labels.push(Label {
            id: "label".into(),
            properties: Default::default(),
            text: "Label".into(),
            x: 10.0,
            y: 20.0,
            angle: 0.0,
            elevation: 5.0,
            style: None,
            color: None,
            outline_color: None,
            pitch: Some(0.0),
            level_id: None,
        });
        let elevate = handle_drag(
            PlanHandleTargetKind::Label,
            "label".into(),
            PlanHandleOperationKind::Elevate,
            None,
            glam::Vec2::ZERO,
            glam::Vec2::new(0.0, 20.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &elevate).unwrap();
        assert_eq!(home.labels[0].elevation, 0.0);

        home.compass.x = 0.0;
        home.compass.y = 0.0;
        home.compass.north_direction = 0.0;
        let rotate = handle_drag(
            PlanHandleTargetKind::Compass,
            home.compass.id.clone(),
            PlanHandleOperationKind::Rotate,
            None,
            glam::Vec2::X,
            glam::Vec2::from_angle(46.4_f32.to_radians()),
        );
        PlanEditController::preview_handle_drag(&mut home, &rotate).unwrap();
        assert!((home.compass.north_direction.to_degrees() - 46.0).abs() < 1e-4);
    }

    #[test]
    fn handle_states_and_windows_modifiers_are_pinned_to_java_source() {
        let source_bytes = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java",
        ))
        .unwrap();
        let source = String::from_utf8_lossy(&source_bytes);
        for state in [
            "PieceOfFurnitureRotationState",
            "PieceOfFurnitureElevationState",
            "PieceOfFurnitureResizeState",
            "WallResizeState",
            "RoomResizeState",
            "PolylineResizeState",
            "DimensionLineResizeState",
            "DimensionLinePitchRotationState",
            "DimensionLineHeightState",
            "DimensionLineElevationState",
            "LabelRotationState",
            "CompassResizeState",
        ] {
            assert!(source.contains(&format!("class {state}")));
        }
        assert!(source.contains("private static final int     STEP_COUNT = 24;"));
        assert!(source.contains(
            "this.selectedDimensionLine.setElevationEnd(this.selectedDimensionLine.getElevationStart() + newHeight);"
        ));
        assert!(source.contains("postDimensionLinePitchRotation"));
        let component_bytes = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/PlanComponent.java",
        ))
        .unwrap();
        let component = String::from_utf8_lossy(&component_bytes);
        assert!(
            component.contains("OperatingSystem.isWindows()\n                  ? ev.isAltDown()")
        );
    }

    #[test]
    fn base_plan_lock_filters_selection_and_roundtrips_java_state() {
        let fixture = official_home();
        let mut home = Home::default();
        let mut movable = fixture.furniture[0].clone();
        movable.id = "movable".into();
        movable.x = 10.0;
        movable.y = 10.0;
        movable.movable = true;
        movable.kind = FurnitureKind::Piece;
        movable.door_or_window = false;
        let mut fixed = fixture.furniture[0].clone();
        fixed.id = "fixed".into();
        fixed.x = 20.0;
        fixed.y = 20.0;
        fixed.movable = false;
        fixed.kind = FurnitureKind::Piece;
        fixed.door_or_window = false;
        home.furniture = vec![movable, fixed];
        home.walls
            .push(test_wall("wall", glam::Vec2::ZERO, glam::Vec2::X));
        home.set_selected_items(vec!["movable".into(), "fixed".into(), "wall".into()]);
        home.all_levels_selection = true;
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert!(PlanEditController::lock_base_plan(&mut home, &mut history));
        assert!(home.base_plan_locked);
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("movable")]);
        assert!(home.all_levels_selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_LOCK_BASE_PLAN_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert!(home.base_plan_locked);

        assert!(PlanEditController::unlock_base_plan(
            &mut home,
            &mut history
        ));
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
    }

    #[test]
    fn join_menu_matches_java_free_end_rules_and_collinear_endpoint() {
        let mut home = Home::default();
        home.walls = vec![
            test_wall("a", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0)),
            test_wall(
                "b",
                glam::Vec2::new(150.0, 0.0),
                glam::Vec2::new(250.0, 0.0),
            ),
        ];
        home.set_selected_items(vec!["a".into(), "b".into()]);
        let mut history = ContextUndoHistory::new();
        assert!(PlanEditController::can_join_selected_walls(&home));
        assert_eq!(
            PlanEditController::join_selected_walls(&mut home, &mut history),
            2
        );
        assert_eq!(
            home.walls[0].x_end, 150.0,
            "Java joins at the other endpoint, not the midpoint"
        );
        assert!(
            !PlanEditController::can_join_selected_walls(&home),
            "already joined walls"
        );
        history.undo(&mut home).unwrap();
        home.walls
            .push(test_wall("c", glam::Vec2::Y, glam::Vec2::new(50.0, 70.0)));
        home.set_selected_items(vec!["a".into(), "b".into(), "c".into()]);
        assert!(
            !PlanEditController::can_join_selected_walls(&home),
            "three free walls"
        );
    }

    #[test]
    fn join_extends_a_free_wall_to_a_fully_connected_wall_without_breaking_links() {
        let mut home = Home::default();
        home.walls = vec![
            test_wall("a", glam::Vec2::ZERO, glam::Vec2::new(80.0, 0.0)),
            test_wall(
                "b",
                glam::Vec2::new(100.0, -50.0),
                glam::Vec2::new(100.0, 50.0),
            ),
        ];
        home.walls[1].wall_at_start_id = Some("c".into());
        home.walls[1].wall_at_end_id = Some("d".into());
        home.set_selected_items(vec!["a".into(), "b".into()]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        assert!(PlanEditController::can_join_selected_walls(&home));
        assert_eq!(
            PlanEditController::join_selected_walls(&mut home, &mut history),
            1
        );
        assert_eq!(home.walls[0].x_end, 100.0);
        assert!(home.walls[0].wall_at_end_id.is_none());
        assert_eq!(home.walls[1].wall_at_start_id, Some("c".into()));
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
    }

    #[test]
    fn plan_edit_undo_and_redo_keep_subsequent_camera_navigation() {
        let mut home = Home::default();
        home.walls.push(test_wall(
            "wall",
            glam::Vec2::ZERO,
            glam::Vec2::new(100.0, 0.0),
        ));
        home.set_selected_items(vec!["wall".into()]);
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::reverse_selected_walls(&mut home, &mut history),
            1
        );
        home.top_camera.x += 125.0;
        home.observer_camera.y += 50.0;
        let cameras = (home.top_camera.clone(), home.observer_camera.clone());
        history.undo(&mut home).unwrap();
        assert_eq!(
            (home.top_camera.clone(), home.observer_camera.clone()),
            cameras
        );
        assert_eq!(home.walls[0].x_start, 0.0);
        history.redo(&mut home).unwrap();
        assert_eq!(
            (home.top_camera.clone(), home.observer_camera.clone()),
            cameras
        );
        assert_eq!(home.walls[0].x_start, 100.0);
    }

    #[test]
    fn flips_match_java_furniture_group_and_text_semantics() {
        let mut home = Home::default();
        let mut group = HomePieceOfFurniture::new("group", "Group", 100.0, 80.0, 80.0);
        group.kind = FurnitureKind::Group;
        group.x = 50.0;
        group.y = 40.0;
        let mut child = HomePieceOfFurniture::new("child", "Child", 20.0, 10.0, 80.0);
        child.x = 20.0;
        child.y = 30.0;
        child.angle = 0.4;
        child.name_x_offset = 7.0;
        child.name_y_offset = 3.0;
        child.name_angle = 0.2;
        child.name_style = Some(TextStyle {
            font_name: None,
            font_size: 18.0,
            bold: false,
            italic: false,
            alignment: TextAlignment::Left,
        });
        group.children.push(child);
        home.furniture.push(group);
        home.set_selected_items(vec!["group".into()]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::flip_selected_items_with_text_metrics(
                &mut home,
                &mut history,
                true,
                &|_, _, _| -8.0
            ),
            1
        );
        let child = &home.furniture[0].children[0];
        assert!((child.x - 80.0).abs() < 0.001);
        assert!((child.y - 30.0).abs() < 0.001);
        assert!(
            (child.angle.rem_euclid(std::f32::consts::TAU) - (std::f32::consts::TAU - 0.4)).abs()
                < 0.001
        );
        assert!(child.model_mirrored);
        assert_eq!(child.name_x_offset, -7.0);
        assert_eq!(child.name_angle, 0.2);
        assert_eq!(
            child.name_style.as_ref().unwrap().alignment,
            TextAlignment::Right
        );
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
        PlanEditController::flip_selected_items_with_text_metrics(
            &mut home,
            &mut history,
            false,
            &|_, _, _| -8.0,
        );
        let child = &home.furniture[0].children[0];
        assert!((child.x - 20.0).abs() < 0.001);
        assert!((child.y - 50.0).abs() < 0.001);
        assert!(
            (child.angle.rem_euclid(std::f32::consts::TAU) - (std::f32::consts::PI - 0.4)).abs()
                < 0.001
        );
        assert!((child.name_x_offset - (7.0 + 8.0 * 0.2_f32.sin())).abs() < 0.001);
        assert!((child.name_y_offset - (-3.0 + 8.0 * 0.2_f32.cos())).abs() < 0.001);
        assert_eq!(
            child.name_style.as_ref().unwrap().alignment,
            TextAlignment::Left
        );
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
        home.furniture[0].kind = FurnitureKind::Piece;
        home.furniture[0].children.clear();
        home.furniture[0].resizable = false;
        home.furniture[0].roll = 0.3;
        home.furniture[0].horizontally_rotatable = true;
        PlanEditController::flip_selected_items(&mut home, &mut history, true);
        assert!(!home.furniture[0].model_mirrored);
        assert!((home.furniture[0].roll - (std::f32::consts::TAU - 0.3)).abs() < 0.001);
    }

    #[test]
    fn dimension_flip_includes_extension_bounds_and_preserves_java_direction() {
        let mut home = Home::default();
        home.dimension_lines.push(DimensionLine {
            id: "dimension".into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            elevation_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            elevation_end: 0.0,
            offset: 20.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        });
        home.set_selected_items(vec!["dimension".into()]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        PlanEditController::flip_selected_items(&mut home, &mut history, true);
        assert_eq!(home.dimension_lines[0], before.dimension_lines[0]);
        history.undo(&mut home).unwrap();
        PlanEditController::flip_selected_items(&mut home, &mut history, false);
        let line = &home.dimension_lines[0];
        assert_eq!((line.y_start, line.y_end, line.offset), (20.0, 20.0, -20.0));
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
        home.dimension_lines[0].x_end = 0.0;
        home.dimension_lines[0].elevation_end = 100.0;
        PlanEditController::flip_selected_items(&mut home, &mut history, true);
        assert_eq!(home.dimension_lines[0].pitch, std::f32::consts::PI);
        assert_eq!(home.dimension_lines[0].offset, -20.0);
    }

    #[test]
    fn flipping_wall_keeps_unselected_join_attached_and_undo_restores_both() {
        let mut home = Home::default();
        let mut a = test_wall("a", glam::Vec2::ZERO, glam::Vec2::new(100.0, 0.0));
        let mut b = test_wall(
            "b",
            glam::Vec2::new(100.0, 0.0),
            glam::Vec2::new(100.0, 100.0),
        );
        a.wall_at_end_id = Some(b.id.clone());
        b.wall_at_start_id = Some(a.id.clone());
        home.walls = vec![a, b];
        home.set_selected_items(vec!["a".into()]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        PlanEditController::flip_selected_items(&mut home, &mut history, true);
        assert_eq!(home.walls[0].x_end, home.walls[1].x_start);
        assert_eq!(home.walls[1].x_end, 100.0);
        assert_ne!(home.walls[0].x_end, before.walls[0].x_end);
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(home.walls[0].x_end, home.walls[1].x_start);
    }

    #[test]
    fn flip_keeps_arrow_ends_and_matches_label_room_and_compass_orientation() {
        let mut home = Home::default();
        home.polylines.push(Polyline {
            id: "polyline".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::X * 50.0],
            thickness: 2.0,
            cap_style: Default::default(),
            join_style: Default::default(),
            dash_style: Default::default(),
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: Default::default(),
            end_arrow_style: Default::default(),
            closed_path: false,
            color: 0xFF_00_00_00,
            elevation: None,
            level_id: None,
        });
        home.dimension_lines.push(DimensionLine {
            id: "dimension".into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            elevation_start: 0.0,
            x_end: 100.0,
            y_end: 0.0,
            elevation_end: 0.0,
            offset: 20.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: false,
            level_id: None,
        });
        home.labels.push(Label {
            id: "label".into(),
            properties: Default::default(),
            text: "Text".to_owned(),
            x: 20.0,
            y: 30.0,
            style: None,
            color: None,
            outline_color: None,
            angle: 0.0,
            pitch: None,
            elevation: 0.0,
            level_id: None,
        });

        home.polylines[0].start_arrow_style = sh3d_core::PolylineArrowStyle::Delta;
        home.polylines[0].end_arrow_style = sh3d_core::PolylineArrowStyle::Disc;
        home.labels[0].angle = 0.4;
        home.labels[0].pitch = Some(0.0);
        home.labels[0].style = Some(TextStyle {
            font_name: None,
            font_size: 18.0,
            bold: false,
            italic: false,
            alignment: TextAlignment::Left,
        });
        home.rooms.push(test_room(
            "room",
            vec![
                glam::Vec2::ZERO,
                glam::Vec2::new(100.0, 0.0),
                glam::Vec2::new(100.0, 100.0),
            ],
        ));
        home.rooms[0].name_angle = 0.2;
        home.rooms[0].name_x_offset = 7.0;
        home.rooms[0].name_y_offset = 3.0;
        home.compass.north_direction = 0.3;
        home.set_selected_items(vec![
            "polyline".into(),
            "label".into(),
            "room".into(),
            home.compass.id.clone(),
        ]);
        let before = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();
        PlanEditController::flip_selected_items_with_text_metrics(
            &mut home,
            &mut history,
            false,
            &|_, _, _| -8.0,
        );
        assert_eq!(
            home.polylines[0].start_arrow_style,
            sh3d_core::PolylineArrowStyle::Delta
        );
        assert_eq!(
            home.polylines[0].end_arrow_style,
            sh3d_core::PolylineArrowStyle::Disc
        );
        assert!((home.labels[0].angle - (std::f32::consts::PI - 0.4)).abs() < 0.001);
        assert_eq!(
            home.labels[0].style.as_ref().unwrap().alignment,
            TextAlignment::Right
        );
        assert!((home.compass.north_direction - (std::f32::consts::PI - 0.3)).abs() < 0.001);
        assert!((home.rooms[0].name_x_offset - (7.0 + 8.0 * 0.2_f32.sin())).abs() < 0.001);
        assert!((home.rooms[0].name_y_offset - (-3.0 + 8.0 * 0.2_f32.cos())).abs() < 0.001);
        assert!((home.rooms[0].name_angle - (std::f32::consts::TAU - 0.2)).abs() < 0.001);
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before);
    }

    #[test]
    fn wall_join_reverse_split_and_flip_are_single_undoable_edits() {
        let mut home = Home::default();
        let mut first = test_wall(
            "first",
            glam::Vec2::new(0.0, 0.0),
            glam::Vec2::new(100.0, 0.0),
        );
        first.left_side_color = Some(0xFF_11_22_33);
        first.right_side_color = Some(0xFF_44_55_66);
        let second = test_wall(
            "second",
            glam::Vec2::new(100.0, -100.0),
            glam::Vec2::new(100.0, 100.0),
        );
        home.walls = vec![first, second];
        home.set_selected_items(vec!["first".into(), "second".into()]);
        let before_join = PlanState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            PlanEditController::join_selected_walls(&mut home, &mut history),
            2
        );
        assert_eq!(
            home.walls[0].wall_at_end_id.as_ref(),
            Some(&ObjectId::from("second"))
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_JOIN_WALLS_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(PlanState::capture(&home), before_join);
        history.redo(&mut home).unwrap();

        home.set_selected_items(vec!["first".into()]);
        let old_start = (home.walls[0].x_start, home.walls[0].y_start);
        assert_eq!(
            PlanEditController::reverse_selected_walls(&mut home, &mut history),
            1
        );
        assert_eq!((home.walls[0].x_end, home.walls[0].y_end), old_start);
        assert_eq!(home.walls[0].left_side_color, Some(0xFF_44_55_66));

        assert_eq!(
            PlanEditController::split_selected_wall(&mut home, &mut history),
            2
        );
        assert_eq!(home.selected_item_ids().len(), 2);
        let split_ids = home.selected_item_ids().to_vec();
        assert_eq!(
            home.walls
                .iter()
                .find(|wall| wall.id == split_ids[0])
                .unwrap()
                .wall_at_end_id
                .as_ref(),
            Some(&split_ids[1])
        );

        assert_eq!(
            PlanEditController::flip_selected_items(&mut home, &mut history, true),
            2
        );
        assert_eq!(history.undo_presentation_key(), Some(PLAN_UNDO_FLIP_KEY));
    }

    #[test]
    fn text_style_action_updates_every_java_plan_text_target() {
        let mut home = Home::default();
        home.rooms.push(Room {
            id: "room-text".into(),
            properties: Default::default(),
            points: vec![glam::Vec2::ZERO, glam::Vec2::X, glam::Vec2::Y],
            name: Some("Room".into()),
            name_x_offset: 0.0,
            name_y_offset: 0.0,
            name_style: None,
            name_angle: 0.0,
            area_visible: true,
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
        home.labels.push(Label {
            id: "label-text".into(),
            properties: Default::default(),
            text: "Label".into(),
            x: 0.0,
            y: 0.0,
            style: None,
            color: None,
            outline_color: None,
            angle: 0.0,
            pitch: None,
            elevation: 0.0,
            level_id: None,
        });
        home.set_selected_items(vec!["room-text".into(), "label-text".into()]);
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            PlanEditController::modify_selected_text_style(
                &mut home,
                &mut history,
                FurnitureTextStyleOperation::ToggleBold,
            ),
            2
        );
        assert!(home.rooms[0].name_style.as_ref().unwrap().bold);
        assert!(home.rooms[0].area_style.as_ref().unwrap().bold);
        assert!(home.labels[0].style.as_ref().unwrap().bold);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_MODIFY_TEXT_STYLE_KEY)
        );
        history.undo(&mut home).unwrap();
        assert!(home.rooms[0].name_style.is_none());
        assert!(home.labels[0].style.is_none());
    }

    #[test]
    fn real_fixture_handle_preview_is_read_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let bytes_before = std::fs::read(path).unwrap();
        let mut home = read_home(File::open(path).unwrap()).unwrap().home;
        let piece = home
            .furniture
            .iter()
            .find(|piece| piece.resizable)
            .expect("real fixture contains resizable furniture")
            .clone();
        let handle = piece.points()[2];
        let drag = handle_drag(
            PlanHandleTargetKind::Furniture,
            piece.id,
            PlanHandleOperationKind::Resize,
            Some(2),
            handle,
            handle + glam::Vec2::splat(1.0),
        );
        PlanEditController::preview_handle_drag(&mut home, &drag).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), bytes_before);
    }
}
