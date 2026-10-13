use eframe::egui::{self, Color32, Pos2, Rect, Response, Stroke, TextureHandle};
use glam::{Mat4, Vec2, Vec3};
use sh3d_catalog::CatalogItem;
use sh3d_command::{PlanLengthUnit, PlanSnappingOptions, door_window_center_distance_cm};
use sh3d_core::{
    DoorOrWindowData, FurnitureKind, Home, HomePieceOfFurniture, LightData, LightSource, ObjectId,
    Sash, Shelf, ShelfUnitData, Wall,
};
use sh3d_render::{ModelRect, PlanDisplayList, PlanViewport};
use sh3d_scene::SceneGraph;
use sh3d_undo::{ContextEdit, ContextUndoHistory};

use crate::{PlanMode, SweetHome3dApp, catalog_content_property};

const DROP_UNDO_KEY: &str = "HomeController.undoDropName";
const PLAN_SNAP_MARGIN_PX: f32 = 4.0;

#[derive(Debug, Clone)]
pub(crate) struct CatalogDragPayload {
    pub item: CatalogItem,
}

impl CatalogDragPayload {
    pub(crate) fn new(item: CatalogItem) -> Self {
        Self { item }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatalogDropTarget {
    Plan,
    FurnitureList,
    View3D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatalogDropRejection {
    BasePlanLocked,
    SelectedLevelNotViewable,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WallDimensionFeedback {
    pub wall_id: ObjectId,
    pub segments: Vec<(Vec2, Vec2)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreparedPlanDrop {
    pub piece: HomePieceOfFurniture,
    pub wall_feedback: Option<WallDimensionFeedback>,
}

pub(crate) fn home_piece_from_catalog(
    item: &CatalogItem,
    id: impl Into<ObjectId>,
    location: Vec2,
) -> HomePieceOfFurniture {
    let mut piece = HomePieceOfFurniture::new(id, &item.name, item.width, item.depth, item.height);
    piece.catalog_id = item.id.clone();
    piece.description = item.description.clone();
    piece.information = item.information.clone();
    piece.license = item.license.clone();
    piece.creator = item.creator.clone();
    piece.x = location.x;
    piece.y = location.y;
    piece.elevation = item.elevation;
    piece.movable = item.movable;
    piece.drop_on_top_elevation = item.drop_on_top_elevation_ratio;
    piece.model = Some(catalog_content_property(&item.model));
    piece.icon = Some(catalog_content_property(&item.icon));
    piece.plan_icon = item.plan_icon.as_ref().map(catalog_content_property);
    piece.model_rotation =
        item.model_rotation
            .map_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], |rotation| {
                rotation
                    .0
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .try_into()
                    .expect("a catalog model rotation always contains nine values")
            });
    piece.back_face_shown = item
        .model_flags
        .contains(sh3d_catalog::ModelFlags::SHOW_BACK_FACE);
    piece.model_flags = (item.model_flags.0 != 0).then_some(item.model_flags.0);
    piece.model_size = item.model_size;
    piece.door_or_window = item.door_or_window;
    piece.resizable = item.resizable;
    piece.deformable = item.deformable;
    piece.texturable = item.texturable;
    piece.horizontally_rotatable = item.horizontally_rotatable;
    piece.staircase_cut_out_shape = item.staircase_cut_out_shape.clone();
    piece.color = item.color;
    piece.price = item.price.as_ref().map(|value| value.as_str().to_owned());
    piece.value_added_tax_percentage = item
        .value_added_tax_percentage
        .as_ref()
        .map(|value| value.as_str().to_owned());
    piece.currency = item.currency.clone();

    if let Some(properties) = item.door_or_window_properties.as_ref() {
        let mut data = DoorOrWindowData {
            wall_thickness: properties.wall_thickness_ratio,
            wall_distance: properties.wall_distance_ratio,
            wall_cut_out_on_both_sides: properties.wall_cut_out_on_both_sides,
            width_depth_deformable: properties.width_depth_deformable,
            cut_out_shape: properties.cut_out_shape.clone(),
            ..DoorOrWindowData::default()
        };
        data.sashes = properties
            .sashes
            .iter()
            .map(|sash| Sash {
                x_axis: sash.x_axis_ratio,
                y_axis: sash.y_axis_ratio,
                width: sash.width_ratio,
                start_angle: sash.start_angle_radians,
                end_angle: sash.end_angle_radians,
            })
            .collect();
        piece.kind = FurnitureKind::DoorOrWindow(data);
    } else if let Some(properties) = item.light_properties.as_ref() {
        piece.kind = FurnitureKind::Light(LightData {
            power: 0.5,
            light_sources: properties
                .sources
                .iter()
                .map(|source| LightSource {
                    x: source.x_ratio,
                    y: source.y_ratio,
                    z: source.z_ratio,
                    color: source.color,
                    diameter: source.diameter_ratio,
                })
                .collect(),
            light_source_material_names: properties.material_names.clone(),
        });
    } else if let Some(properties) = item.shelf_properties.as_ref() {
        let mut shelves = properties
            .elevation_ratios
            .iter()
            .map(|elevation| Shelf {
                elevation: Some(*elevation),
                x_lower: None,
                y_lower: None,
                z_lower: None,
                x_upper: None,
                y_upper: None,
                z_upper: None,
            })
            .collect::<Vec<_>>();
        shelves.extend(properties.boxes.iter().map(|bounds| Shelf {
            elevation: None,
            x_lower: Some(bounds.min_x_ratio),
            y_lower: Some(bounds.min_y_ratio),
            z_lower: Some(bounds.min_z_ratio),
            x_upper: Some(bounds.max_x_ratio),
            y_upper: Some(bounds.max_y_ratio),
            z_upper: Some(bounds.max_z_ratio),
        }));
        piece.kind = FurnitureKind::ShelfUnit(ShelfUnitData { shelves });
    }
    piece
}

pub(crate) fn selected_level_accepts_drop(home: &Home) -> bool {
    home.selected_level_id.as_ref().is_none_or(|id| {
        home.levels
            .iter()
            .find(|level| &level.id == id)
            .is_some_and(|level| level.viewable)
    })
}

pub(crate) fn plan_drop_rejection(home: &Home) -> Option<CatalogDropRejection> {
    if home.base_plan_locked {
        Some(CatalogDropRejection::BasePlanLocked)
    } else if !selected_level_accepts_drop(home) {
        Some(CatalogDropRejection::SelectedLevelNotViewable)
    } else {
        None
    }
}

pub(crate) fn prepare_plan_drop(
    home: &Home,
    mut piece: HomePieceOfFurniture,
    drop_point_cm: Vec2,
    options: PlanSnappingOptions,
) -> PreparedPlanDrop {
    if options.magnetism_enabled() {
        magnetize_piece_dimensions(&mut piece, options.unit);
    }

    let recorded_x = piece.x;
    let recorded_y = piece.y;
    let recorded_angle = piece.angle;
    let recorded_depth = piece.depth;
    let recorded_elevation = piece.elevation;
    piece.x = recorded_x + drop_point_cm.x;
    piece.y = recorded_y + drop_point_cm.y;

    let mut wall_feedback = None;
    if options.magnetism_enabled() {
        piece.x = recorded_x;
        piece.y = recorded_y;
        piece.angle = recorded_angle;
        if piece.resizable {
            piece.depth = recorded_depth;
            piece.depth_in_plan = Some(recorded_depth);
        }
        piece.elevation = recorded_elevation;
        piece.x += drop_point_cm.x;
        piece.y += drop_point_cm.y;

        let elevation_adjusted = adjust_piece_elevation(home, &mut piece);
        let magnet_wall = adjust_piece_on_wall(
            home,
            &mut piece,
            drop_point_cm,
            options.pixels_per_centimeter,
        );
        let reference_piece = if elevation_adjusted {
            false
        } else {
            adjust_piece_side_by_side(
                home,
                &mut piece,
                magnet_wall.is_none(),
                magnet_wall.as_ref(),
                options.pixels_per_centimeter,
            )
        };
        if !reference_piece {
            adjust_piece_in_shelf_box(home, &mut piece, magnet_wall.is_none());
        }
        wall_feedback = magnet_wall
            .as_ref()
            .map(|wall| dimension_lines_along_wall(&piece, wall));
    }

    PreparedPlanDrop {
        piece,
        wall_feedback,
    }
}

fn magnetize_piece_dimensions(piece: &mut HomePieceOfFurniture, unit: PlanLengthUnit) {
    if piece.resizable {
        piece.width = unit.magnetized_length_cm(piece.width, 0.1);
        piece.depth = unit.magnetized_length_cm(piece.depth, 0.1);
        piece.height = unit.magnetized_length_cm(piece.height, 0.1);
        piece.width_in_plan = Some(piece.width);
        piece.depth_in_plan = Some(piece.depth);
        piece.height_in_plan = Some(piece.height);
    }
    piece.elevation = unit.magnetized_length_cm(piece.elevation, 0.1);
}

fn adjust_piece_elevation(home: &Home, piece: &mut HomePieceOfFurniture) -> bool {
    let selected_elevation = selected_level_elevation(home);
    let requested_ground = selected_elevation + piece.elevation;
    let zero_elevation = piece.elevation == 0.0;
    let mut closest: Option<(f32, f32)> = None;
    let mut highest = None::<f32>;

    for candidate in furniture_depth_first(&home.furniture) {
        if !candidate.visible
            || !piece_level_is_viewable(home, candidate)
            || !footprint_contains(candidate, piece)
        {
            continue;
        }
        let candidate_ground = piece_ground_elevation(home, candidate);
        let mut elevations = Vec::new();
        if !zero_elevation && let FurnitureKind::ShelfUnit(shelf) = &candidate.kind {
            for bounds in &shelf.shelves {
                if let Some(z_lower) = bounds.z_lower {
                    elevations.push(candidate_ground + z_lower * candidate.height);
                } else if let Some(elevation) = bounds.elevation {
                    elevations.push(candidate_ground + elevation * candidate.height);
                }
            }
        }
        if zero_elevation && candidate.drop_on_top_elevation >= 0.0 {
            elevations.push(if is_horizontally_rotated(candidate) {
                candidate_ground + candidate.height_in_plan.unwrap_or(candidate.height)
            } else {
                candidate_ground + candidate.height * candidate.drop_on_top_elevation
            });
        }
        for elevation in elevations {
            if zero_elevation {
                highest = Some(highest.map_or(elevation, |best| best.max(elevation)));
            } else {
                let distance = (requested_ground - elevation).abs();
                if closest.is_none_or(|(best, _)| distance < best) {
                    closest = Some((distance, elevation));
                }
            }
        }
    }

    if let Some(elevation) = highest.or_else(|| closest.map(|(_, elevation)| elevation)) {
        piece.elevation = (elevation - selected_elevation).max(0.0);
        true
    } else {
        false
    }
}

fn adjust_piece_on_wall(
    home: &Home,
    piece: &mut HomePieceOfFurniture,
    cursor_cm: Vec2,
    pixels_per_centimeter: f32,
) -> Option<Wall> {
    let margin = if pixels_per_centimeter > 0.0 {
        PLAN_SNAP_MARGIN_PX / pixels_per_centimeter
    } else {
        PLAN_SNAP_MARGIN_PX
    };
    let mut best: Option<(f32, &Wall, Vec2, Vec2)> = None;
    for wall in &home.walls {
        if !wall_is_visible_at_selected_level(home, wall) {
            continue;
        }
        let start = Vec2::new(wall.x_start, wall.y_start);
        let end = Vec2::new(wall.x_end, wall.y_end);
        let direction = end - start;
        if direction.length_squared() <= f32::EPSILON {
            continue;
        }
        let projection = project_to_segment(cursor_cm, start, end);
        let distance = cursor_cm.distance(projection);
        let capture =
            wall.thickness / 2.0 + piece.depth_in_plan.unwrap_or(piece.depth) / 2.0 + margin;
        if distance <= capture && best.is_none_or(|(best_distance, ..)| distance < best_distance) {
            best = Some((distance, wall, projection, direction.normalize()));
        }
    }
    let (_, source_wall, projection, direction) = best?;
    let normal = Vec2::new(-direction.y, direction.x);
    let side = if direction.perp_dot(cursor_cm - projection) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut depth = piece.depth;
    let wall_distance;
    if let FurnitureKind::DoorOrWindow(window) = &mut piece.kind {
        let depth_adjusted_to_wall = piece.resizable
            && piece.deformable
            && window.width_depth_deformable
            && piece.transformations.is_empty()
            && window.wall_thickness.abs() > f32::EPSILON;
        if depth_adjusted_to_wall {
            depth = 0.00075 + source_wall.thickness / window.wall_thickness;
            piece.depth = depth;
            piece.depth_in_plan = Some(depth);
        }
        wall_distance = door_window_center_distance_cm(
            depth,
            source_wall.thickness,
            window,
            depth_adjusted_to_wall,
        );
        window.bound_to_wall = source_wall.arc_extent.unwrap_or(0.0) == 0.0;
    } else {
        wall_distance = (source_wall.thickness + depth) / 2.0;
    }
    piece.x = projection.x + normal.x * side * wall_distance;
    piece.y = projection.y + normal.y * side * wall_distance;
    piece.angle = if side >= 0.0 {
        direction.to_angle()
    } else {
        direction.to_angle() + std::f32::consts::PI
    }
    .rem_euclid(std::f32::consts::TAU);
    Some(source_wall.clone())
}

fn adjust_piece_side_by_side(
    home: &Home,
    piece: &mut HomePieceOfFurniture,
    force_orientation: bool,
    magnet_wall: Option<&Wall>,
    pixels_per_centimeter: f32,
) -> bool {
    let margin = if pixels_per_centimeter > 0.0 {
        2.0 * PLAN_SNAP_MARGIN_PX / pixels_per_centimeter
    } else {
        2.0 * PLAN_SNAP_MARGIN_PX
    };
    let piece_bottom = piece_ground_elevation(home, piece);
    let piece_top = piece_bottom + piece.height_in_plan.unwrap_or(piece.height);
    let mut best: Option<(f32, &HomePieceOfFurniture)> = None;

    for candidate in furniture_depth_first(&home.furniture) {
        if !candidate.visible || !piece_level_is_viewable(home, candidate) {
            continue;
        }
        let candidate_bottom = piece_ground_elevation(home, candidate);
        let candidate_top = candidate_bottom + candidate.height_in_plan.unwrap_or(candidate.height);
        if piece_bottom >= candidate_top || piece_top <= candidate_bottom {
            continue;
        }
        let distance = footprint_edge_distance(candidate, piece);
        if distance <= margin && best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, candidate));
        }
    }
    let Some((_, reference)) = best else {
        return false;
    };

    if force_orientation {
        piece.angle = reference.angle;
    }
    let (sin, cos) = reference.angle.sin_cos();
    let axis_x = Vec2::new(cos, sin);
    let axis_y = Vec2::new(-sin, cos);
    let delta = Vec2::new(piece.x - reference.x, piece.y - reference.y);
    let local = Vec2::new(delta.dot(axis_x), delta.dot(axis_y));
    let reference_half = Vec2::new(
        reference.width_in_plan.unwrap_or(reference.width) / 2.0,
        reference.depth_in_plan.unwrap_or(reference.depth) / 2.0,
    );
    let piece_half = rotated_half_extents(piece, reference.angle);
    let x_gap = local.x.abs() - reference_half.x - piece_half.x;
    let y_gap = local.y.abs() - reference_half.y - piece_half.y;
    let adjusted_local = if x_gap.abs() <= y_gap.abs() {
        Vec2::new(
            if local.x >= 0.0 {
                reference_half.x + piece_half.x
            } else {
                -reference_half.x - piece_half.x
            },
            local.y,
        )
    } else {
        Vec2::new(
            local.x,
            if local.y >= 0.0 {
                reference_half.y + piece_half.y
            } else {
                -reference_half.y - piece_half.y
            },
        )
    };
    let adjusted =
        Vec2::new(reference.x, reference.y) + axis_x * adjusted_local.x + axis_y * adjusted_local.y;
    let old = Vec2::new(piece.x, piece.y);
    piece.x = adjusted.x;
    piece.y = adjusted.y;

    if let Some(wall) = magnet_wall
        && footprint_intersects_wall(piece, wall)
    {
        piece.x = old.x;
        piece.y = old.y;
        return false;
    }
    true
}

fn adjust_piece_in_shelf_box(
    home: &Home,
    piece: &mut HomePieceOfFurniture,
    force_orientation: bool,
) -> bool {
    let piece_ground = piece_ground_elevation(home, piece);
    for candidate in furniture_depth_first(&home.furniture) {
        let FurnitureKind::ShelfUnit(shelf_unit) = &candidate.kind else {
            continue;
        };
        if !candidate.visible
            || is_horizontally_rotated(candidate)
            || !piece_level_is_viewable(home, candidate)
            || !footprints_overlap(candidate, piece)
        {
            continue;
        }
        let candidate_ground = piece_ground_elevation(home, candidate);
        for shelf in &shelf_unit.shelves {
            let (
                Some(x_lower),
                Some(y_lower),
                Some(z_lower),
                Some(x_upper),
                Some(y_upper),
                Some(_),
            ) = (
                shelf.x_lower,
                shelf.y_lower,
                shelf.z_lower,
                shelf.x_upper,
                shelf.y_upper,
                shelf.z_upper,
            )
            else {
                continue;
            };
            if (candidate_ground + z_lower * candidate.height - piece_ground).abs() >= 0.1 {
                continue;
            }
            if force_orientation {
                piece.angle = candidate.angle;
            }
            let local = world_to_piece_local(candidate, Vec2::new(piece.x, piece.y));
            let half = rotated_half_extents(piece, candidate.angle);
            let min_x = -candidate.width / 2.0 + x_lower * candidate.width;
            let max_x = -candidate.width / 2.0 + x_upper * candidate.width;
            let first_y = -candidate.depth / 2.0 + (1.0 - y_upper) * candidate.depth;
            let second_y = -candidate.depth / 2.0 + (1.0 - y_lower) * candidate.depth;
            let min_y = first_y.min(second_y);
            let max_y = first_y.max(second_y);
            let clamped = Vec2::new(
                local.x.clamp(min_x + half.x, max_x - half.x),
                local.y.clamp(min_y + half.y, max_y - half.y),
            );
            let world = piece_local_to_world(candidate, clamped);
            piece.x = world.x;
            piece.y = world.y;
            return true;
        }
    }
    false
}

fn dimension_lines_along_wall(piece: &HomePieceOfFurniture, wall: &Wall) -> WallDimensionFeedback {
    let start = Vec2::new(wall.x_start, wall.y_start);
    let end = Vec2::new(wall.x_end, wall.y_end);
    let direction = (end - start).normalize_or_zero();
    let mut projections = piece
        .points()
        .map(|point| (point - start).dot(direction))
        .to_vec();
    projections.sort_by(f32::total_cmp);
    let wall_length = start.distance(end);
    let left = projections
        .first()
        .copied()
        .unwrap_or(0.0)
        .clamp(0.0, wall_length);
    let right = projections
        .last()
        .copied()
        .unwrap_or(0.0)
        .clamp(0.0, wall_length);
    let left_point = start + direction * left;
    let right_point = start + direction * right;
    WallDimensionFeedback {
        wall_id: wall.id.clone(),
        segments: vec![(start, left_point), (right_point, end)],
    }
}

#[derive(Debug, Clone)]
struct CatalogDropEdit {
    piece: HomePieceOfFurniture,
    index: usize,
    target_level_id: Option<ObjectId>,
    old_selected_level_id: Option<ObjectId>,
    old_selection: Vec<ObjectId>,
    old_all_levels_selection: bool,
    old_base_plan_locked: bool,
    new_base_plan_locked: bool,
}

impl CatalogDropEdit {
    fn apply_forward(&self, home: &mut Home) {
        home.selected_level_id = self.target_level_id.clone();
        home.add_piece_at(self.piece.clone(), self.index.min(home.furniture.len()));
        home.base_plan_locked = self.new_base_plan_locked;
        home.all_levels_selection = false;
        home.set_selected_items(vec![self.piece.id.clone()]);
        home.modified = true;
    }
}

impl ContextEdit<Home> for CatalogDropEdit {
    fn undo(&mut self, home: &mut Home) {
        home.delete_piece(&self.piece.id);
        home.selected_level_id = self.old_selected_level_id.clone();
        home.base_plan_locked = self.old_base_plan_locked;
        home.all_levels_selection = self.old_all_levels_selection;
        home.set_selected_items(self.old_selection.clone());
        home.modified = true;
    }

    fn redo(&mut self, home: &mut Home) {
        self.apply_forward(home);
    }

    fn presentation_key(&self) -> &str {
        DROP_UNDO_KEY
    }
}

pub(crate) fn commit_catalog_drop(
    home: &mut Home,
    history: &mut ContextUndoHistory<Home>,
    piece: HomePieceOfFurniture,
    index: usize,
    target_level_id: Option<ObjectId>,
) {
    let edit = CatalogDropEdit {
        new_base_plan_locked: home.base_plan_locked && piece.movable && !piece.door_or_window,
        piece,
        index,
        target_level_id,
        old_selected_level_id: home.selected_level_id.clone(),
        old_selection: home.selected_item_ids().to_vec(),
        old_all_levels_selection: home.all_levels_selection,
        old_base_plan_locked: home.base_plan_locked,
    };
    edit.apply_forward(home);
    history.post_edit(edit);
}

#[cfg(test)]
pub(crate) fn drop_piece_on_plan(
    home: &mut Home,
    history: &mut ContextUndoHistory<Home>,
    piece: HomePieceOfFurniture,
    drop_point_cm: Vec2,
    options: PlanSnappingOptions,
) -> Result<PreparedPlanDrop, CatalogDropRejection> {
    if let Some(rejection) = plan_drop_rejection(home) {
        return Err(rejection);
    }
    let prepared = prepare_plan_drop(home, piece, drop_point_cm, options);
    commit_catalog_drop(
        home,
        history,
        prepared.piece.clone(),
        home.furniture.len(),
        home.selected_level_id.clone(),
    );
    Ok(prepared)
}

#[cfg(test)]
pub(crate) fn drop_piece_on_furniture_list(
    home: &mut Home,
    history: &mut ContextUndoHistory<Home>,
    piece: HomePieceOfFurniture,
) -> Result<(), CatalogDropRejection> {
    if !selected_level_accepts_drop(home) {
        return Err(CatalogDropRejection::SelectedLevelNotViewable);
    }
    commit_catalog_drop(
        home,
        history,
        piece,
        home.furniture.len(),
        home.selected_level_id.clone(),
    );
    Ok(())
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct CatalogDragSession {
    piece: Option<HomePieceOfFurniture>,
    preview: Option<PreparedPlanDrop>,
}

#[cfg(test)]
impl CatalogDragSession {
    pub(crate) fn begin(piece: HomePieceOfFurniture) -> Self {
        Self {
            piece: Some(piece),
            preview: None,
        }
    }

    pub(crate) fn preview_plan(
        &mut self,
        home: &Home,
        point: Vec2,
        options: PlanSnappingOptions,
    ) -> Option<&PreparedPlanDrop> {
        self.preview = self
            .piece
            .as_ref()
            .map(|piece| prepare_plan_drop(home, piece.clone(), point, options));
        self.preview.as_ref()
    }

    pub(crate) fn cancel(&mut self) {
        self.piece = None;
        self.preview = None;
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.piece.is_none()
    }
}

impl SweetHome3dApp {
    pub(crate) fn handle_catalog_plan_drop(
        &mut self,
        ui: &mut egui::Ui,
        response: &Response,
        painter: &egui::Painter,
        canvas: Rect,
        transform: Option<sh3d_render::PlanTransform>,
    ) {
        let Some(payload) = egui::DragAndDrop::payload::<CatalogDragPayload>(ui.ctx()) else {
            return;
        };
        let Some(pointer) = ui.ctx().pointer_hover_pos() else {
            return;
        };
        let inside = canvas.contains(pointer) && response.rect.contains(pointer);
        let accepted = inside && transform.is_some() && plan_drop_rejection(&self.home).is_none();
        if inside {
            ui.ctx().set_cursor_icon(if accepted {
                egui::CursorIcon::Copy
            } else {
                egui::CursorIcon::NoDrop
            });
        }
        let (Some(transform), true) = (transform, inside) else {
            return;
        };
        if !accepted {
            return;
        }

        let point = transform.screen_to_model(Vec2::new(pointer.x, pointer.y));
        let mut options = self.plan_snapping_options(transform, egui::Modifiers::NONE);
        options.modifier_toggled = false;
        options.alignment_activated = false;
        let preview_piece =
            home_piece_from_catalog(&payload.item, "__catalog-drag-preview", Vec2::ZERO);
        let prepared = prepare_plan_drop(&self.home, preview_piece, point, options);
        // Doors and windows are symbolic in the plan (wall part plus sashes), so
        // their feedback must come from the furniture pass rather than from the
        // catalog thumbnail stretched over the piece footprint.
        let texture = if matches!(prepared.piece.kind, FurnitureKind::DoorOrWindow(_)) {
            None
        } else {
            self.catalog_images
                .texture(
                    ui.ctx(),
                    &crate::catalog_content_property(&payload.item.icon).0,
                )
                .cloned()
        };
        let preview = PlanDisplayList::from_dragged_furniture(
            &self.home,
            std::slice::from_ref(&prepared.piece),
            PlanViewport::new(
                ModelRect::new(Vec2::ZERO, Vec2::ZERO),
                transform.pixels_per_centimeter,
            ),
            None,
        );
        self.paint_display_list_with_selection(painter, transform, &preview, None, false);
        paint_plan_drop_feedback(painter, transform, &prepared, texture.as_ref());

        if ui.ctx().input(|input| input.pointer.any_released())
            && egui::DragAndDrop::take_payload::<CatalogDragPayload>(ui.ctx()).is_some()
        {
            let id = format!("furniture-{}", self.next_id);
            self.next_id += 1;
            let mut piece = prepared.piece.clone();
            piece.id = id.into();
            let insert_index = self.home.furniture.len();
            let target_level_id = self.home.selected_level_id.clone();
            commit_catalog_drop(
                &mut self.home,
                &mut self.undo_history,
                piece,
                insert_index,
                target_level_id,
            );
            self.finish_catalog_drop(&payload.item.name, CatalogDropTarget::Plan);
        }
    }

    pub(crate) fn handle_catalog_furniture_drop(&mut self, context: &egui::Context, rect: Rect) {
        let Some(payload) = egui::DragAndDrop::payload::<CatalogDragPayload>(context) else {
            return;
        };
        let Some(pointer) = context.pointer_hover_pos() else {
            return;
        };
        if !rect.contains(pointer) {
            return;
        }
        let accepted = selected_level_accepts_drop(&self.home);
        context.set_cursor_icon(if accepted {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NoDrop
        });
        if !accepted || !context.input(|input| input.pointer.any_released()) {
            return;
        }
        if egui::DragAndDrop::take_payload::<CatalogDragPayload>(context).is_none() {
            return;
        }
        let id = format!("furniture-{}", self.next_id);
        self.next_id += 1;
        let piece = home_piece_from_catalog(&payload.item, id, Vec2::new(600.0, 450.0));
        let insert_index = self.home.furniture.len();
        let target_level_id = self.home.selected_level_id.clone();
        commit_catalog_drop(
            &mut self.home,
            &mut self.undo_history,
            piece,
            insert_index,
            target_level_id,
        );
        self.finish_catalog_drop(&payload.item.name, CatalogDropTarget::FurnitureList);
    }

    pub(crate) fn handle_catalog_three_d_drop(&mut self, context: &egui::Context, rect: Rect) {
        let Some(payload) = egui::DragAndDrop::payload::<CatalogDragPayload>(context) else {
            return;
        };
        let Some(pointer) = context.pointer_hover_pos() else {
            return;
        };
        if !rect.contains(pointer) {
            return;
        }
        let accepted = plan_drop_rejection(&self.home).is_none();
        context.set_cursor_icon(if accepted {
            egui::CursorIcon::Copy
        } else {
            egui::CursorIcon::NoDrop
        });
        if !accepted || !context.input(|input| input.pointer.any_released()) {
            return;
        }
        if egui::DragAndDrop::take_payload::<CatalogDragPayload>(context).is_none() {
            return;
        }

        let id = format!("furniture-{}", self.next_id);
        self.next_id += 1;
        let mut piece = home_piece_from_catalog(&payload.item, id, Vec2::ZERO);
        let (point, elevation, target_level_id) =
            self.three_d_catalog_drop_location(rect, pointer, &piece);
        piece.elevation = elevation;
        let options = PlanSnappingOptions {
            unit: crate::plan_length_unit(self.shell.state().unit),
            preference_enabled: self.shell.state().magnetism_enabled,
            modifier_toggled: false,
            alignment_activated: false,
            pixels_per_centimeter: 1.0,
        };
        piece = prepare_plan_drop(&self.home, piece, point, options).piece;
        let insert_index = self.home.furniture.len();
        commit_catalog_drop(
            &mut self.home,
            &mut self.undo_history,
            piece,
            insert_index,
            target_level_id,
        );
        self.finish_catalog_drop(&payload.item.name, CatalogDropTarget::View3D);
    }

    fn three_d_catalog_drop_location(
        &self,
        rect: Rect,
        pointer: Pos2,
        piece: &HomePieceOfFurniture,
    ) -> (Vec2, f32, Option<ObjectId>) {
        let scene = SceneGraph::from_home(&self.home);
        let target_id = self.closest_scene_item_at(&scene, rect, pointer);
        let target_level_id = target_id
            .as_ref()
            .and_then(|id| item_level_id(&self.home, id))
            .or_else(|| self.home.selected_level_id.clone());
        let floor_elevation = target_level_id
            .as_ref()
            .and_then(|id| self.home.levels.iter().find(|level| &level.id == id))
            .map_or(0.0, |level| level.elevation);
        let mut point = screen_ray_floor_intersection(&scene, rect, pointer, floor_elevation)
            .unwrap_or(Vec2::new(piece.x, piece.y));
        let mut elevation = 0.0;

        if let Some(target_id) = target_id.as_ref()
            && let Some(target) = find_piece(&self.home.furniture, target_id)
        {
            point = Vec2::new(target.x, target.y);
            elevation = if is_horizontally_rotated(target) {
                target.elevation + target.height_in_plan.unwrap_or(target.height)
            } else if target.drop_on_top_elevation >= 0.0 {
                target.elevation + target.height * target.drop_on_top_elevation
            } else {
                0.0
            };
        }
        point -= Vec2::new(piece.width / 2.0, piece.depth / 2.0);
        (point, elevation.max(0.0), target_level_id)
    }

    fn finish_catalog_drop(&mut self, name: &str, target: CatalogDropTarget) {
        self.mode = PlanMode::Select;
        self.save_undo_level += 1;
        self.home.modified = true;
        self.invalidate_scene_assets();
        self.invalidate_plan_assets();
        let destination = match target {
            CatalogDropTarget::Plan => "plan",
            CatalogDropTarget::FurnitureList => "furniture list",
            CatalogDropTarget::View3D => "3D view",
        };
        self.status = format!("Dropped {name} in {destination}");
    }
}

fn paint_plan_drop_feedback(
    painter: &egui::Painter,
    transform: sh3d_render::PlanTransform,
    prepared: &PreparedPlanDrop,
    texture: Option<&TextureHandle>,
) {
    // `PlanComponent.paintDraggedItems` paints the dragged piece with the plain
    // furniture pass, so the only extra feedback is its icon (when the piece
    // isn't drawn symbolically) and the magnetized wall dimensions.
    if let Some(texture) = texture {
        let points = prepared
            .piece
            .points()
            .map(|point| transform.model_to_screen(point))
            .map(|point| Pos2::new(point.x, point.y));
        let mut mesh = egui::Mesh::with_texture(texture.id());
        let color = Color32::from_white_alpha(190);
        for (position, uv) in points.into_iter().zip([
            Pos2::new(0.0, 0.0),
            Pos2::new(1.0, 0.0),
            Pos2::new(1.0, 1.0),
            Pos2::new(0.0, 1.0),
        ]) {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: position,
                uv,
                color,
            });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(egui::Shape::mesh(mesh));
    }

    if let Some(feedback) = prepared.wall_feedback.as_ref() {
        for (start, end) in &feedback.segments {
            let start = transform.model_to_screen(*start);
            let end = transform.model_to_screen(*end);
            painter.line_segment(
                [Pos2::new(start.x, start.y), Pos2::new(end.x, end.y)],
                Stroke::new(1.0, Color32::from_rgb(56, 117, 214)),
            );
        }
    }
}

fn selected_level_elevation(home: &Home) -> f32 {
    home.selected_level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or(0.0, |level| level.elevation)
}

fn piece_ground_elevation(home: &Home, piece: &HomePieceOfFurniture) -> f32 {
    piece
        .level_id
        .as_ref()
        .and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or_else(|| selected_level_elevation(home), |level| level.elevation)
        + piece.elevation
}

fn piece_level_is_viewable(home: &Home, piece: &HomePieceOfFurniture) -> bool {
    piece.level_id.as_ref().is_none_or(|id| {
        home.levels
            .iter()
            .find(|level| &level.id == id)
            .is_some_and(|level| level.viewable)
    })
}

fn wall_is_visible_at_selected_level(home: &Home, wall: &Wall) -> bool {
    let same_level = match (&home.selected_level_id, &wall.level_id) {
        (Some(selected), Some(level)) => selected == level,
        (_, None) | (None, Some(_)) => true,
    };
    same_level
        && wall.level_id.as_ref().is_none_or(|id| {
            home.levels
                .iter()
                .find(|level| &level.id == id)
                .is_some_and(|level| level.viewable)
        })
}

fn furniture_depth_first(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    fn visit<'a>(piece: &'a HomePieceOfFurniture, result: &mut Vec<&'a HomePieceOfFurniture>) {
        result.push(piece);
        for child in &piece.children {
            visit(child, result);
        }
    }
    let mut result = Vec::new();
    for piece in furniture {
        visit(piece, &mut result);
    }
    result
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

fn item_level_id(home: &Home, id: &ObjectId) -> Option<ObjectId> {
    find_piece(&home.furniture, id)
        .and_then(|piece| piece.level_id.clone())
        .or_else(|| {
            home.walls
                .iter()
                .find(|wall| &wall.id == id)
                .and_then(|wall| wall.level_id.clone())
        })
        .or_else(|| {
            home.rooms
                .iter()
                .find(|room| &room.id == id)
                .and_then(|room| room.level_id.clone())
        })
        .or_else(|| {
            home.polylines
                .iter()
                .find(|polyline| &polyline.id == id)
                .and_then(|polyline| polyline.level_id.clone())
        })
        .or_else(|| {
            home.dimension_lines
                .iter()
                .find(|line| &line.id == id)
                .and_then(|line| line.level_id.clone())
        })
        .or_else(|| {
            home.labels
                .iter()
                .find(|label| &label.id == id)
                .and_then(|label| label.level_id.clone())
        })
}

fn is_horizontally_rotated(piece: &HomePieceOfFurniture) -> bool {
    piece.pitch.abs() > 1e-4 || piece.roll.abs() > 1e-4
}

fn footprint_contains(container: &HomePieceOfFurniture, piece: &HomePieceOfFurniture) -> bool {
    piece
        .points()
        .into_iter()
        .all(|point| point_in_piece(container, point, 1e-3))
}

fn point_in_piece(piece: &HomePieceOfFurniture, point: Vec2, margin: f32) -> bool {
    let local = world_to_piece_local(piece, point);
    local.x.abs() <= piece.width_in_plan.unwrap_or(piece.width) / 2.0 + margin
        && local.y.abs() <= piece.depth_in_plan.unwrap_or(piece.depth) / 2.0 + margin
}

fn world_to_piece_local(piece: &HomePieceOfFurniture, point: Vec2) -> Vec2 {
    let delta = point - Vec2::new(piece.x, piece.y);
    let (sin, cos) = piece.angle.sin_cos();
    Vec2::new(
        delta.x * cos + delta.y * sin,
        -delta.x * sin + delta.y * cos,
    )
}

fn piece_local_to_world(piece: &HomePieceOfFurniture, point: Vec2) -> Vec2 {
    let (sin, cos) = piece.angle.sin_cos();
    Vec2::new(
        piece.x + point.x * cos - point.y * sin,
        piece.y + point.x * sin + point.y * cos,
    )
}

fn rotated_half_extents(piece: &HomePieceOfFurniture, axes_angle: f32) -> Vec2 {
    let relative = piece.angle - axes_angle;
    let (sin, cos) = relative.sin_cos();
    let half_width = piece.width_in_plan.unwrap_or(piece.width) / 2.0;
    let half_depth = piece.depth_in_plan.unwrap_or(piece.depth) / 2.0;
    Vec2::new(
        half_width * cos.abs() + half_depth * sin.abs(),
        half_width * sin.abs() + half_depth * cos.abs(),
    )
}

fn footprint_edge_distance(a: &HomePieceOfFurniture, b: &HomePieceOfFurniture) -> f32 {
    let local = world_to_piece_local(a, Vec2::new(b.x, b.y));
    let a_half = Vec2::new(
        a.width_in_plan.unwrap_or(a.width) / 2.0,
        a.depth_in_plan.unwrap_or(a.depth) / 2.0,
    );
    let b_half = rotated_half_extents(b, a.angle);
    let gap = local.abs() - a_half - b_half;
    Vec2::new(gap.x.max(0.0), gap.y.max(0.0)).length()
}

fn footprints_overlap(a: &HomePieceOfFurniture, b: &HomePieceOfFurniture) -> bool {
    footprint_edge_distance(a, b) <= 1e-3
}

fn footprint_intersects_wall(piece: &HomePieceOfFurniture, wall: &Wall) -> bool {
    let start = Vec2::new(wall.x_start, wall.y_start);
    let end = Vec2::new(wall.x_end, wall.y_end);
    piece
        .points()
        .into_iter()
        .any(|point| point.distance(project_to_segment(point, start, end)) <= wall.thickness / 2.0)
}

fn project_to_segment(point: Vec2, start: Vec2, end: Vec2) -> Vec2 {
    let segment = end - start;
    let length_squared = segment.length_squared();
    if length_squared <= f32::EPSILON {
        return start;
    }
    start + segment * ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0)
}

fn screen_ray_floor_intersection(
    scene: &SceneGraph,
    rect: Rect,
    pointer: Pos2,
    floor_elevation: f32,
) -> Option<Vec2> {
    let focal = rect.width() * 0.5 / (scene.camera.field_of_view_radians * 0.5).tan().max(0.01);
    let direction_view = Vec3::new(
        (pointer.x - rect.center().x + scene.camera.projection_offset[0] * rect.width() * 0.5) / focal,
        (rect.center().y - pointer.y + scene.camera.projection_offset[1] * rect.height() * 0.5) / focal,
        -1.0,
    )
    .normalize();
    let camera_to_world: Mat4 = scene.camera.transform.matrix();
    let origin = camera_to_world.transform_point3(Vec3::ZERO);
    let direction = camera_to_world
        .transform_vector3(direction_view)
        .normalize_or_zero();
    if direction.y.abs() <= f32::EPSILON {
        return None;
    }
    let distance = (floor_elevation - origin.y) / direction.y;
    if distance <= 0.0 {
        return None;
    }
    let point = origin + direction * distance;
    Some(Vec2::new(point.x, point.z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::Level;

    #[test]
    fn shifted_floor_drop_ray_keeps_the_rendered_world_location_on_a_wide_viewport() {
        let mut scene = SceneGraph::from_home(&Home::default());
        scene.camera.transform = sh3d_scene::SceneTransform {
            translation_cm: Vec3::new(0.0, 100.0, 0.0),
            pitch_x_radians: -std::f32::consts::FRAC_PI_2,
            ..sh3d_scene::SceneTransform::IDENTITY
        };
        scene.camera.field_of_view_radians = std::f32::consts::FRAC_PI_2;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 200.0));
        let pointer = Pos2::new(300.0, 100.0);
        let centered = screen_ray_floor_intersection(&scene, rect, pointer, 0.0).unwrap();
        assert!((centered.x - 50.0).abs() < 0.0001);
        assert!(centered.y.abs() < 0.0001);
        scene.camera.projection_offset = [0.25, -0.4];
        let shifted = screen_ray_floor_intersection(&scene, rect, Pos2::new(250.0, 60.0), 0.0).unwrap();
        assert!(shifted.distance(centered) < 0.0001);
    }

    fn wall(id: &str) -> Wall {
        Wall {
            id: id.into(),
            properties: Default::default(),
            x_start: 0.0,
            y_start: 0.0,
            x_end: 200.0,
            y_end: 0.0,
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

    #[test]
    fn plan_drop_uses_pointer_magnetism_and_one_undo_entry() {
        let mut home = Home::default();
        home.walls.push(wall("wall"));
        let mut history = ContextUndoHistory::new();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 90.0);
        let prepared = drop_piece_on_plan(
            &mut home,
            &mut history,
            piece,
            Vec2::new(73.0, 2.0),
            PlanSnappingOptions {
                preference_enabled: true,
                pixels_per_centimeter: 1.0,
                ..PlanSnappingOptions::default()
            },
        )
        .unwrap();

        assert!((prepared.piece.x - 73.0).abs() < 1e-3);
        assert!((prepared.piece.y.abs() - 15.0).abs() < 1e-3);
        assert!(prepared.wall_feedback.is_some());
        assert_eq!(home.furniture.len(), 1);
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert!(home.furniture.is_empty());
    }

    #[test]
    fn open_door_drop_aligns_its_frame_with_the_wall() {
        let mut home = Home::default();
        home.walls.push(wall("wall"));
        let mut history = ContextUndoHistory::new();
        let mut piece = HomePieceOfFurniture::new("open-door", "Open door", 91.5, 68.0, 208.5);
        piece.door_or_window = true;
        piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            wall_thickness: 7.5 / 68.0,
            wall_distance: 1.0 / 68.0,
            width_depth_deformable: false,
            ..DoorOrWindowData::default()
        });

        let prepared = drop_piece_on_plan(
            &mut home,
            &mut history,
            piece,
            Vec2::new(100.0, 2.0),
            PlanSnappingOptions::default(),
        )
        .unwrap();

        let FurnitureKind::DoorOrWindow(door) = &prepared.piece.kind else {
            panic!("dropped piece should remain a door");
        };
        let wall_part_near = prepared.piece.y - prepared.piece.depth / 2.0
            + prepared.piece.depth * door.wall_distance;
        let wall_part_far = wall_part_near + prepared.piece.depth * door.wall_thickness;
        assert!((wall_part_far - (home.walls[0].thickness / 2.0 - 0.00075 / 2.0)).abs() < 1e-5);
        assert!(wall_part_near >= -home.walls[0].thickness / 2.0);
    }

    #[test]
    fn dragged_open_door_previews_its_wall_part_and_sashes() {
        let mut home = Home::default();
        home.walls.push(wall("wall"));
        let mut piece =
            HomePieceOfFurniture::new("__catalog-drag-preview", "Open door", 91.5, 68.0, 208.5);
        piece.door_or_window = true;
        piece.kind = FurnitureKind::DoorOrWindow(DoorOrWindowData {
            wall_thickness: 7.5 / 68.0,
            wall_distance: 1.0 / 68.0,
            width_depth_deformable: false,
            sashes: vec![Sash {
                x_axis: 0.0455,
                y_axis: 0.5,
                width: 0.909,
                start_angle: 0.0,
                end_angle: std::f32::consts::FRAC_PI_2,
            }],
            ..DoorOrWindowData::default()
        });

        let prepared = prepare_plan_drop(
            &home,
            piece,
            Vec2::new(100.0, 2.0),
            PlanSnappingOptions::default(),
        );
        let preview = PlanDisplayList::from_dragged_furniture(
            &home,
            std::slice::from_ref(&prepared.piece),
            PlanViewport::new(ModelRect::new(Vec2::ZERO, Vec2::ZERO), 1.0),
            None,
        );

        let roles = preview
            .primitives()
            .iter()
            .map(|primitive| primitive.style.role)
            .collect::<Vec<_>>();
        assert!(roles.contains(&sh3d_render::StyleRole::DoorWindowSash));
        assert!(roles.contains(&sh3d_render::StyleRole::Furniture));
        assert!(roles.contains(&sh3d_render::StyleRole::FurnitureOutline));
        assert!(
            preview
                .primitives()
                .iter()
                .all(|primitive| primitive.style.raster_fill.is_none())
        );
    }

    #[test]
    fn locked_base_plan_rejects_drop_without_an_edit() {
        let mut home = Home::default();
        home.base_plan_locked = true;
        let mut history = ContextUndoHistory::new();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 90.0);
        assert_eq!(
            drop_piece_on_plan(
                &mut home,
                &mut history,
                piece,
                Vec2::new(10.0, 10.0),
                PlanSnappingOptions::default(),
            ),
            Err(CatalogDropRejection::BasePlanLocked)
        );
        assert!(home.furniture.is_empty());
        assert_eq!(history.past_len(), 0);
    }

    #[test]
    fn furniture_list_drop_adds_and_is_undoable() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 90.0);
        drop_piece_on_furniture_list(&mut home, &mut history, piece).unwrap();
        assert_eq!(home.furniture.len(), 1);
        assert_eq!(history.past_len(), 1);
        history.undo(&mut home).unwrap();
        assert!(home.furniture.is_empty());
    }

    #[test]
    fn unviewable_level_rejects_all_catalog_targets() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "hidden".into(),
            properties: Default::default(),
            name: "Hidden".to_owned(),
            elevation: 0.0,
            floor_thickness: 10.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: false,
        });
        home.selected_level_id = Some("hidden".into());
        let mut history = ContextUndoHistory::new();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 90.0);
        assert_eq!(
            drop_piece_on_furniture_list(&mut home, &mut history, piece),
            Err(CatalogDropRejection::SelectedLevelNotViewable)
        );
        assert_eq!(history.past_len(), 0);
    }

    #[test]
    fn cancelling_drag_discards_preview_without_mutating_home_or_undo() {
        let home = Home::default();
        let history = ContextUndoHistory::<Home>::new();
        let piece = HomePieceOfFurniture::new("chair", "Chair", 40.0, 20.0, 90.0);
        let mut session = CatalogDragSession::begin(piece);
        assert!(
            session
                .preview_plan(
                    &home,
                    Vec2::new(100.0, 75.0),
                    PlanSnappingOptions::default()
                )
                .is_some()
        );
        session.cancel();
        assert!(session.is_cancelled());
        assert!(home.furniture.is_empty());
        assert_eq!(history.past_len(), 0);
    }
}
