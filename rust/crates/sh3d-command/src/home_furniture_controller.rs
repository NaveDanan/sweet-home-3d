//! Source-derived furniture grouping, layout, and property edits.

use sh3d_core::finishes::{self, Finish, FinishMaps, Surface};
use sh3d_core::{
    FurnitureKind, Home, HomeMaterial, HomePieceOfFurniture, HomeTexture, ObjectId, Sash,
    TextAlignment, TextStyle,
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::collections::HashSet;
use std::error::Error;
use std::fmt;

pub const FURNITURE_UNDO_GROUP_KEY: &str = "FurnitureController.undoGroupName";
pub const FURNITURE_UNDO_UNGROUP_KEY: &str = "FurnitureController.undoUngroupName";
pub const FURNITURE_UNDO_ALIGN_KEY: &str = "FurnitureController.undoAlignName";
pub const FURNITURE_UNDO_DISTRIBUTE_KEY: &str = "FurnitureController.undoDistributeName";
pub const FURNITURE_UNDO_ADD_KEY: &str = "FurnitureController.undoAddFurnitureName";
pub const FURNITURE_UNDO_DELETE_KEY: &str = "FurnitureController.undoDeleteSelectionName";
pub const FURNITURE_UNDO_RESET_ELEVATION_KEY: &str = "FurnitureController.undoResetElevation";
pub const HOME_FURNITURE_UNDO_MODIFY_KEY: &str = "HomeFurnitureController.undoModifyFurnitureName";
pub const PLAN_UNDO_MODIFY_TEXT_STYLE_KEY: &str = "PlanController.undoModifyTextStyleName";
pub const DEFAULT_FURNITURE_TEXT_FONT_SIZE: f32 = 18.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum EditValue<T> {
    #[default]
    Keep,
    Set(T),
}

#[derive(Debug, Clone, PartialEq)]
pub enum FurniturePaint {
    Default,
    Colored(Option<u32>),
    Textured(HomeTexture),
    ModelMaterials(Vec<HomeMaterial>),
    /// A PBR finish from the Materials & Finishes library.
    Finished(Finish, FinishMaps),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FurnitureHorizontalRotation {
    Roll(f32),
    Pitch(f32),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FurnitureModification {
    pub name: EditValue<String>,
    pub name_visible: EditValue<bool>,
    pub description: EditValue<Option<String>>,
    pub price: EditValue<Option<String>>,
    /// Preferred currency assigned when a piece's price changes. Removing its
    /// price also removes its currency; an unchanged price keeps its currency.
    pub price_currency: Option<String>,
    pub value_added_tax_percentage: EditValue<Option<String>>,
    pub visible: EditValue<bool>,
    pub x: EditValue<f32>,
    pub y: EditValue<f32>,
    pub elevation: EditValue<f32>,
    pub angle: EditValue<f32>,
    pub horizontal_rotation: EditValue<FurnitureHorizontalRotation>,
    pub base_plan_item: EditValue<bool>,
    pub width: EditValue<f32>,
    pub depth: EditValue<f32>,
    pub height: EditValue<f32>,
    pub proportional: bool,
    pub model_mirrored: EditValue<bool>,
    /// Opening angles edited through the door and window deformation dialog.
    pub sashes: EditValue<Vec<Sash>>,
    /// Affine model-part transformations, independent of the plan's sash arcs.
    pub transformations: EditValue<Vec<sh3d_core::Transformation>>,
    pub paint: EditValue<FurniturePaint>,
    pub shininess: EditValue<Option<f32>>,
    /// Power of selected light furniture, expressed from 0 (off) to 1 (full power).
    pub light_power: EditValue<f32>,
    pub level_id: EditValue<Option<ObjectId>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnitureAlignment {
    Top,
    Bottom,
    Left,
    Right,
    FrontSide,
    BackSide,
    LeftSide,
    RightSide,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnitureDistributionAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FurnitureTextStyleOperation {
    ToggleBold,
    ToggleItalic,
    Scale(f32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeFurnitureControllerError {
    DuplicateId(ObjectId),
    UnknownLead(ObjectId),
    UnknownLevel(ObjectId),
    InvalidDimension,
}

impl fmt::Display for HomeFurnitureControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(formatter, "furniture ID {id} already exists"),
            Self::UnknownLead(id) => write!(formatter, "lead furniture {id} isn't selected"),
            Self::UnknownLevel(id) => write!(formatter, "level {id} doesn't exist"),
            Self::InvalidDimension => formatter.write_str("furniture dimensions must be positive"),
        }
    }
}

impl Error for HomeFurnitureControllerError {}

pub struct HomeFurnitureEditController;

impl HomeFurnitureEditController {
    pub fn add_to_group(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        group_id: &ObjectId,
        furniture: Vec<HomePieceOfFurniture>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        if furniture.is_empty() {
            return Ok(0);
        }
        for piece in &furniture {
            if find_piece(&home.furniture, &piece.id).is_some() {
                return Err(HomeFurnitureControllerError::DuplicateId(piece.id.clone()));
            }
        }
        let Some(group) = find_piece(&home.furniture, group_id) else {
            return Err(HomeFurnitureControllerError::UnknownLead(group_id.clone()));
        };
        if !matches!(group.kind, FurnitureKind::Group) {
            return Err(HomeFurnitureControllerError::UnknownLead(group_id.clone()));
        }

        let before = FurnitureState::capture(home);
        let old_base_plan_locked = home.base_plan_locked;
        let mut target = home.furniture.clone();
        let group = find_piece_mut(&mut target, group_id).expect("group was validated");
        let group_level = group.level_id.clone();
        let group_visible = group.visible;
        let ids = furniture
            .iter()
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        for mut piece in furniture {
            set_visible(&mut piece, group_visible);
            set_level(&mut piece, group_level.clone());
            group.children.push(piece);
        }
        refresh_group(group);

        let mut after = before.clone();
        after.furniture = target;
        after.selection = ids;
        after.all_levels_selection = false;
        after.base_plan_locked = old_base_plan_locked
            && find_piece(&after.furniture, group_id)
                .expect("target retains the group")
                .children
                .iter()
                .rev()
                .take(after.selection.len())
                .all(|piece| piece.movable && !piece.door_or_window);
        let count = after.selection.len();
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_ADD_KEY,
        ));
        Ok(count)
    }

    pub fn delete_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected = selected_furniture_ids(home);
        if selected.is_empty() {
            return Ok(0);
        }
        let selected_set = selected.iter().cloned().collect::<HashSet<_>>();
        let before = FurnitureState::capture(home);
        let mut target = home.furniture.clone();
        delete_selected_from_siblings(&mut target, &selected_set);
        refresh_groups(&mut target);
        let mut after = before.clone();
        after.furniture = target;
        after.selection = before
            .selection
            .iter()
            .filter(|id| {
                find_piece(&before.furniture, id).is_none()
                    || find_piece(&after.furniture, id).is_some()
            })
            .cloned()
            .collect();
        after.all_levels_selection = false;
        let count = selected
            .iter()
            .filter(|id| find_piece(&after.furniture, id).is_none())
            .count();
        if count == 0 {
            return Ok(0);
        }
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_DELETE_KEY,
        ));
        Ok(count)
    }

    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &FurnitureModification,
    ) -> Result<usize, HomeFurnitureControllerError> {
        validate_modification(home, modification)?;
        let selected = selected_furniture_ids(home);
        if selected.is_empty() {
            return Ok(0);
        }

        let before = FurnitureState::capture(home);
        let mut furniture = home.furniture.clone();
        let mut modification = modification.clone();
        for id in &selected {
            let piece = find_piece_mut(&mut furniture, id)
                .expect("selected furniture was collected from the same tree");
            apply_modification(piece, &modification);
            // Swing carries the rounded price into the next selected piece's
            // currency comparison. Groups do not consume or round the price.
            if !matches!(piece.kind, FurnitureKind::Group)
                && matches!(modification.price, EditValue::Set(_))
            {
                modification.price = EditValue::Set(piece.price.clone());
            }
        }
        refresh_groups(&mut furniture);
        home.furniture = furniture;
        home.modified = true;
        let after = FurnitureState::capture(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            HOME_FURNITURE_UNDO_MODIFY_KEY,
        ));
        Ok(selected.len())
    }

    pub fn group_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        group_id: impl Into<ObjectId>,
        group_name: impl Into<String>,
        lead_id: Option<&ObjectId>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let group_id = group_id.into();
        if find_piece(&home.furniture, &group_id).is_some() {
            return Err(HomeFurnitureControllerError::DuplicateId(group_id));
        }
        let selected_set = home
            .selected_item_ids()
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let mut selected = home
            .furniture
            .iter()
            .enumerate()
            .filter(|(_, piece)| selected_set.contains(&piece.id))
            .map(|(index, piece)| (index, piece.clone()))
            .collect::<Vec<_>>();
        if selected.len() < 2 {
            return Ok(0);
        }
        selected.sort_by_key(|(index, _)| *index);
        let lead_id = lead_id.cloned().unwrap_or_else(|| selected[0].1.id.clone());
        let Some(lead) = selected
            .iter()
            .find(|(_, piece)| piece.id == lead_id)
            .map(|(_, piece)| piece.clone())
        else {
            return Err(HomeFurnitureControllerError::UnknownLead(lead_id));
        };

        let before = FurnitureState::capture(home);
        let group_index = selected.last().expect("nonempty selection").0 + 1 - selected.len();
        let children = selected
            .iter()
            .map(|(_, piece)| piece.clone())
            .collect::<Vec<_>>();
        let group = build_group(home, group_id, group_name.into(), &lead, children);
        let selected_ids = selected
            .iter()
            .map(|(_, piece)| piece.id.clone())
            .collect::<HashSet<_>>();
        let mut target = home
            .furniture
            .iter()
            .filter(|piece| !selected_ids.contains(&piece.id))
            .cloned()
            .collect::<Vec<_>>();
        let insertion_index = group_index.min(target.len());
        let grouped_count = group.children.len();
        let new_group_id = group.id.clone();
        target.insert(insertion_index, group);
        let mut after = before.clone();
        after.furniture = target;
        after.selection = vec![new_group_id];
        after.all_levels_selection = false;
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_GROUP_KEY,
        ));
        Ok(grouped_count)
    }

    pub fn ungroup_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected_set = home
            .selected_item_ids()
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let before = FurnitureState::capture(home);
        let mut target = home.furniture.clone();
        let mut children = Vec::new();
        ungroup_selected_from_siblings(&mut target, &selected_set, &mut children);
        if children.is_empty() {
            return Ok(0);
        }
        refresh_groups(&mut target);
        let child_ids = children.iter().map(|piece| piece.id.clone()).collect();
        let mut after = before.clone();
        after.furniture = target;
        after.selection = child_ids;
        after.all_levels_selection = false;
        after.base_plan_locked = before.base_plan_locked
            && children
                .iter()
                .all(|piece| piece.movable && !piece.door_or_window);
        let count = children.len();
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_UNGROUP_KEY,
        ));
        Ok(count)
    }

    pub fn align_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        alignment: FurnitureAlignment,
        lead_id: Option<&ObjectId>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected = selected_furniture_ids(home);
        if selected.len() < 2 {
            return Ok(0);
        }
        let selected_count = selected.len();
        let lead_id = lead_id.cloned().unwrap_or_else(|| selected[0].clone());
        if !selected.contains(&lead_id) {
            return Err(HomeFurnitureControllerError::UnknownLead(lead_id));
        }

        let before = FurnitureState::capture(home);
        let mut furniture = home.furniture.clone();
        align_furniture(&mut furniture, &selected, &lead_id, alignment);
        refresh_groups(&mut furniture);
        let mut after = before.clone();
        after.furniture = furniture;
        after.selection = selected;
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_ALIGN_KEY,
        ));
        Ok(selected_count)
    }

    pub fn distribute_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        axis: FurnitureDistributionAxis,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected = selected_furniture_ids(home);
        if selected.len() < 3 {
            return Ok(0);
        }
        let selected_count = selected.len();
        let before = FurnitureState::capture(home);
        let mut furniture = home.furniture.clone();
        distribute_furniture(&mut furniture, &selected, axis);
        refresh_groups(&mut furniture);
        let mut after = before.clone();
        after.furniture = furniture;
        after.selection = selected;
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_DISTRIBUTE_KEY,
        ));
        Ok(selected_count)
    }

    pub fn reset_selected_elevation(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected = selected_furniture_ids(home);
        if selected.is_empty() {
            return Ok(0);
        }
        let selected_set = selected.iter().cloned().collect::<HashSet<_>>();
        let elevations = selected
            .iter()
            .map(|id| {
                let piece = find_piece(&home.furniture, id)
                    .expect("selected furniture was collected from the same tree");
                (id.clone(), reset_elevation(home, piece, &selected_set))
            })
            .collect::<Vec<_>>();
        let before = FurnitureState::capture(home);
        let mut target = home.furniture.clone();
        for (id, elevation) in &elevations {
            let piece =
                find_piece_mut(&mut target, id).expect("selected furniture remains in the clone");
            set_elevation(piece, *elevation);
        }
        refresh_groups(&mut target);
        let mut after = before.clone();
        after.furniture = target;
        after.selection = selected;
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            FURNITURE_UNDO_RESET_ELEVATION_KEY,
        ));
        Ok(elevations.len())
    }

    pub fn modify_selected_text_style(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        operation: FurnitureTextStyleOperation,
    ) -> Result<usize, HomeFurnitureControllerError> {
        let selected = selected_furniture_ids(home)
            .into_iter()
            .filter(|id| find_piece(&home.furniture, id).is_some_and(|piece| piece.visible))
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Ok(0);
        }
        let toggled_value = match operation {
            FurnitureTextStyleOperation::ToggleBold => {
                Some(toggled_style_value(home, &selected, |style| style.bold))
            }
            FurnitureTextStyleOperation::ToggleItalic => {
                Some(toggled_style_value(home, &selected, |style| style.italic))
            }
            FurnitureTextStyleOperation::Scale(_) => None,
        };
        let before = FurnitureState::capture(home);
        let mut target = home.furniture.clone();
        for id in &selected {
            let piece =
                find_piece_mut(&mut target, id).expect("selected furniture remains in the clone");
            let mut style = style_or_default(piece.name_style.as_ref());
            match operation {
                FurnitureTextStyleOperation::ToggleBold => {
                    style.bold = toggled_value.expect("toggle operations compute a value");
                }
                FurnitureTextStyleOperation::ToggleItalic => {
                    style.italic = toggled_value.expect("toggle operations compute a value");
                }
                FurnitureTextStyleOperation::Scale(factor) => {
                    style.font_size = (style.font_size * factor).round();
                }
            }
            piece.name_style = Some(style);
        }
        let mut after = before.clone();
        after.furniture = target;
        after.apply(home);
        history.post_edit(FurnitureStateEdit::new(
            before,
            after,
            PLAN_UNDO_MODIFY_TEXT_STYLE_KEY,
        ));
        Ok(selected.len())
    }
}

fn validate_modification(
    home: &Home,
    modification: &FurnitureModification,
) -> Result<(), HomeFurnitureControllerError> {
    for value in [
        &modification.width,
        &modification.depth,
        &modification.height,
    ] {
        if matches!(value, EditValue::Set(value) if !value.is_finite() || *value <= 0.0) {
            return Err(HomeFurnitureControllerError::InvalidDimension);
        }
    }
    if let EditValue::Set(Some(level_id)) = &modification.level_id
        && !home.levels.iter().any(|level| level.id == *level_id)
    {
        return Err(HomeFurnitureControllerError::UnknownLevel(level_id.clone()));
    }
    Ok(())
}

fn selected_furniture_ids(home: &Home) -> Vec<ObjectId> {
    home.selected_item_ids()
        .iter()
        .filter(|id| find_piece(&home.furniture, id).is_some())
        .cloned()
        .collect()
}

fn find_piece<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    for piece in furniture {
        if piece.id == *id {
            return Some(piece);
        }
        if let Some(found) = find_piece(&piece.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_piece_mut<'a>(
    furniture: &'a mut [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a mut HomePieceOfFurniture> {
    for piece in furniture {
        if piece.id == *id {
            return Some(piece);
        }
        if let Some(found) = find_piece_mut(&mut piece.children, id) {
            return Some(found);
        }
    }
    None
}

fn delete_selected_from_siblings(
    furniture: &mut Vec<HomePieceOfFurniture>,
    selected: &HashSet<ObjectId>,
) {
    let mut index = 0;
    while index < furniture.len() {
        if deletion_promotes_to_piece(&furniture[index], selected) {
            furniture.remove(index);
            continue;
        }
        if matches!(furniture[index].kind, FurnitureKind::Group) {
            delete_selected_from_siblings(&mut furniture[index].children, selected);
            refresh_group(&mut furniture[index]);
        }
        index += 1;
    }
}

fn deletion_promotes_to_piece(piece: &HomePieceOfFurniture, selected: &HashSet<ObjectId>) -> bool {
    selected.contains(&piece.id)
        || matches!(piece.kind, FurnitureKind::Group)
            && !piece.children.is_empty()
            && piece
                .children
                .iter()
                .all(|child| deletion_promotes_to_piece(child, selected))
}

fn ungroup_selected_from_siblings(
    furniture: &mut Vec<HomePieceOfFurniture>,
    selected: &HashSet<ObjectId>,
    ungrouped: &mut Vec<HomePieceOfFurniture>,
) {
    for piece in furniture.iter_mut() {
        if matches!(piece.kind, FurnitureKind::Group) && !selected.contains(&piece.id) {
            ungroup_selected_from_siblings(&mut piece.children, selected, ungrouped);
            refresh_group(piece);
        }
    }

    let selected_indices = furniture
        .iter()
        .enumerate()
        .filter(|(_, piece)| {
            selected.contains(&piece.id) && matches!(piece.kind, FurnitureKind::Group)
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if selected_indices.is_empty() {
        return;
    }
    let insertion_index = selected_indices[selected_indices.len() - 1] + 1 - selected_indices.len();
    let mut children = Vec::new();
    for &index in &selected_indices {
        let group = &furniture[index];
        for mut child in group.children.clone() {
            set_level(&mut child, group.level_id.clone());
            children.push(child);
        }
    }
    for &index in selected_indices.iter().rev() {
        furniture.remove(index);
    }
    for (offset, child) in children.iter().cloned().enumerate() {
        furniture.insert((insertion_index + offset).min(furniture.len()), child);
    }
    ungrouped.extend(children);
}

fn plan_width(piece: &HomePieceOfFurniture) -> f32 {
    piece.width_in_plan.unwrap_or(piece.width)
}

fn plan_depth(piece: &HomePieceOfFurniture) -> f32 {
    piece.depth_in_plan.unwrap_or(piece.depth)
}

fn plan_height(piece: &HomePieceOfFurniture) -> f32 {
    piece.height_in_plan.unwrap_or(piece.height)
}

fn points(piece: &HomePieceOfFurniture) -> [(f32, f32); 4] {
    let half_width = plan_width(piece) / 2.0;
    let half_depth = plan_depth(piece) / 2.0;
    let (sin, cos) = piece.angle.sin_cos();
    let rotate = |x: f32, y: f32| (piece.x + x * cos - y * sin, piece.y + x * sin + y * cos);
    [
        rotate(-half_width, -half_depth),
        rotate(half_width, -half_depth),
        rotate(half_width, half_depth),
        rotate(-half_width, half_depth),
    ]
}

fn reset_elevation(home: &Home, piece: &HomePieceOfFurniture, ignored: &HashSet<ObjectId>) -> f32 {
    let margin = plan_width(piece).min(plan_depth(piece)) * 0.05;
    let mut highest = None;
    for candidate in furniture_in_same_group(&home.furniture, &piece.id).unwrap_or(&home.furniture)
    {
        if candidate.id == piece.id
            || ignored.contains(&candidate.id)
            || candidate.drop_on_top_elevation < 0.0
            || !piece_visible_at_selected_level(home, candidate)
            || !points(piece)
                .into_iter()
                .all(|(x, y)| oriented_rectangle_intersects_square(candidate, x, y, margin))
        {
            continue;
        }
        let top = candidate.elevation + drop_on_top_height(candidate);
        if highest.is_none_or(|(_, highest_top)| top > highest_top) {
            highest = Some((candidate, top));
        }
    }
    let Some((candidate, top)) = highest else {
        return 0.0;
    };
    let candidate_level = level_elevation(home, candidate.level_id.as_ref());
    let piece_level = level_elevation(home, piece.level_id.as_ref());
    (top + candidate_level - piece_level).max(0.0)
}

fn furniture_in_same_group<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a [HomePieceOfFurniture]> {
    for piece in furniture {
        if &piece.id == id {
            return Some(furniture);
        }
        if matches!(piece.kind, FurnitureKind::Group)
            && let Some(siblings) = furniture_in_same_group(&piece.children, id)
        {
            return Some(siblings);
        }
    }
    None
}

fn piece_visible_at_selected_level(home: &Home, piece: &HomePieceOfFurniture) -> bool {
    if !piece.visible {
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
    match (piece_level, selected_level) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(piece_level), Some(selected_level)) if piece_level.id == selected_level.id => true,
        (Some(piece_level), Some(selected_level)) => {
            piece_level.elevation == selected_level.elevation
                && piece_level.elevation_index < selected_level.elevation_index
                || piece_level.elevation < selected_level.elevation
                    && piece_level.elevation + piece.elevation + plan_height(piece)
                        > selected_level.elevation
        }
        (Some(_), None) => false,
    }
}

fn level_elevation(home: &Home, id: Option<&ObjectId>) -> f32 {
    id.and_then(|id| home.levels.iter().find(|level| &level.id == id))
        .map_or(0.0, |level| level.elevation)
}

fn drop_on_top_height(piece: &HomePieceOfFurniture) -> f32 {
    if piece.pitch != 0.0 || piece.roll != 0.0 {
        plan_height(piece)
    } else {
        piece.height * piece.drop_on_top_elevation
    }
}

fn oriented_rectangle_intersects_square(
    piece: &HomePieceOfFurniture,
    x: f32,
    y: f32,
    margin: f32,
) -> bool {
    let half_width = plan_width(piece) / 2.0;
    let half_depth = plan_depth(piece) / 2.0;
    let (sin, cos) = piece.angle.sin_cos();
    let center_delta = (x - piece.x, y - piece.y);
    let axes = [(1.0, 0.0), (0.0, 1.0), (cos, sin), (-sin, cos)];
    axes.into_iter().all(|axis| {
        let center_projection = center_delta.0 * axis.0 + center_delta.1 * axis.1;
        let piece_radius = half_width * (axis.0 * cos + axis.1 * sin).abs()
            + half_depth * (axis.0 * -sin + axis.1 * cos).abs();
        let square_radius = margin * (axis.0.abs() + axis.1.abs());
        center_projection.abs() <= piece_radius + square_radius
    })
}

fn style_or_default(style: Option<&TextStyle>) -> TextStyle {
    style.cloned().unwrap_or(TextStyle {
        font_name: None,
        font_size: DEFAULT_FURNITURE_TEXT_FONT_SIZE,
        bold: false,
        italic: false,
        alignment: TextAlignment::Center,
    })
}

fn toggled_style_value(
    home: &Home,
    selected: &[ObjectId],
    value: impl Fn(&TextStyle) -> bool,
) -> bool {
    let mut values = selected.iter().map(|id| {
        let piece = find_piece(&home.furniture, id)
            .expect("selected furniture was collected from the same tree");
        value(&style_or_default(piece.name_style.as_ref()))
    });
    let first = values.next().expect("selected isn't empty");
    if values.all(|candidate| candidate == first) {
        !first
    } else {
        true
    }
}

fn apply_modification(piece: &mut HomePieceOfFurniture, edit: &FurnitureModification) {
    if let EditValue::Set(name) = &edit.name {
        piece.name.clone_from(name);
    }
    if let EditValue::Set(name_visible) = edit.name_visible {
        piece.name_visible = name_visible;
    }
    if let EditValue::Set(description) = &edit.description {
        piece.description.clone_from(description);
    }
    if !matches!(piece.kind, FurnitureKind::Group) {
        if let EditValue::Set(price) = &edit.price {
            if !crate::furniture_price::equal_price(price, &piece.price) {
                piece.currency = price.as_ref().and(edit.price_currency.clone());
            }
            piece.price = price.as_ref().map(|price| {
                crate::furniture_price::round_price(price, edit.price_currency.as_deref())
            });
        }
        if let EditValue::Set(percentage) = &edit.value_added_tax_percentage {
            piece.value_added_tax_percentage.clone_from(percentage);
        }
    }
    if let EditValue::Set(x) = edit.x {
        set_x(piece, x);
    }
    if let EditValue::Set(y) = edit.y {
        set_y(piece, y);
    }
    if let EditValue::Set(elevation) = edit.elevation {
        let delta = elevation - piece.elevation;
        set_elevation(piece, elevation);
        let mut placement = sh3d_core::terrain_placement::TerrainPlacement::read(&piece.properties);
        if placement.mode == sh3d_core::terrain_placement::TerrainPlacementMode::FollowTerrain
            && delta != 0.0
        {
            placement.offset_cm += delta;
            placement.write(&mut piece.properties);
        }
    }
    if let EditValue::Set(angle) = edit.angle {
        set_angle(piece, angle);
    }
    if let EditValue::Set(rotation) = edit.horizontal_rotation
        && piece.horizontally_rotatable
    {
        match rotation {
            FurnitureHorizontalRotation::Roll(roll) => {
                piece.roll = roll;
                piece.pitch = 0.0;
            }
            FurnitureHorizontalRotation::Pitch(pitch) => {
                piece.pitch = pitch;
                piece.roll = 0.0;
            }
        }
    }
    if let EditValue::Set(base_plan_item) = edit.base_plan_item
        && !piece.door_or_window
    {
        piece.movable = !base_plan_item;
    }
    resize_piece(piece, edit);
    if let EditValue::Set(model_mirrored) = edit.model_mirrored
        && piece.resizable
    {
        set_mirrored(piece, model_mirrored);
    }
    if let EditValue::Set(sashes) = &edit.sashes
        && let FurnitureKind::DoorOrWindow(data) = &mut piece.kind
    {
        data.sashes.clone_from(sashes);
    }
    if let EditValue::Set(transformations) = &edit.transformations {
        piece.transformations.clone_from(transformations);
    }
    if let EditValue::Set(paint) = &edit.paint
        && piece.texturable
    {
        set_paint(piece, paint);
    }
    if let EditValue::Set(shininess) = edit.shininess
        && piece.texturable
    {
        set_shininess(piece, shininess);
    }
    if let EditValue::Set(power) = edit.light_power
        && let FurnitureKind::Light(light) = &mut piece.kind
    {
        light.power = power.clamp(0.0, 1.0);
    }
    if let EditValue::Set(visible) = edit.visible {
        set_visible(piece, visible);
    }
    if let EditValue::Set(level_id) = &edit.level_id {
        set_level(piece, level_id.clone());
    }
}

fn resize_piece(piece: &mut HomePieceOfFurniture, edit: &FurnitureModification) {
    if !piece.resizable {
        return;
    }
    let width = match edit.width {
        EditValue::Keep => None,
        EditValue::Set(value) => Some(value),
    };
    let depth = match edit.depth {
        EditValue::Keep => None,
        EditValue::Set(value) => Some(value),
    };
    let height = match edit.height {
        EditValue::Keep => None,
        EditValue::Set(value) => Some(value),
    };
    let deformable =
        matches!(edit.transformations, EditValue::Set(_)) || !edit.proportional && piece.deformable;
    if deformable {
        let old_width = piece.width;
        let old_depth = piece.depth;
        let width_depth_deformable = match &piece.kind {
            FurnitureKind::DoorOrWindow(data) => data.width_depth_deformable,
            _ => true,
        };
        if let Some(width) = width {
            set_width(piece, width);
        } else if let Some(depth) = depth.filter(|_| !width_depth_deformable) {
            set_width(piece, piece.width * depth / old_depth);
        }
        if let Some(depth) = depth {
            set_depth(piece, depth);
        } else if let Some(width) = width.filter(|_| !width_depth_deformable) {
            set_depth(piece, piece.depth * width / old_width);
        }
        if let Some(height) = height {
            set_height(piece, height);
        }
    } else if let Some(scale) = width
        .map(|value| value / piece.width)
        .or_else(|| depth.map(|value| value / piece.depth))
        .or_else(|| height.map(|value| value / piece.height))
    {
        scale_piece(piece, scale);
    }
}

pub(crate) fn set_x(piece: &mut HomePieceOfFurniture, x: f32) {
    translate_piece(piece, x - piece.x, 0.0);
}

pub(crate) fn set_y(piece: &mut HomePieceOfFurniture, y: f32) {
    translate_piece(piece, 0.0, y - piece.y);
}

fn translate_piece(piece: &mut HomePieceOfFurniture, dx: f32, dy: f32) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            translate_piece(child, dx, dy);
        }
    }
    piece.x += dx;
    piece.y += dy;
}

fn set_elevation(piece: &mut HomePieceOfFurniture, elevation: f32) {
    let delta = elevation - piece.elevation;
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            set_elevation(child, child.elevation + delta);
        }
    }
    piece.elevation = elevation;
}

pub(crate) fn set_angle(piece: &mut HomePieceOfFurniture, angle: f32) {
    if !matches!(piece.kind, FurnitureKind::Group) || angle == piece.angle {
        piece.angle = angle;
        return;
    }
    let delta = angle - piece.angle;
    let (sin, cos) = delta.sin_cos();
    let center = (piece.x, piece.y);
    for child in &mut piece.children {
        let old = (child.x, child.y);
        set_angle(child, child.angle + delta);
        let new_x = center.0 + (old.0 - center.0) * cos - (old.1 - center.1) * sin;
        let new_y = center.1 + (old.0 - center.0) * sin + (old.1 - center.1) * cos;
        translate_piece(child, new_x - child.x, new_y - child.y);
    }
    piece.angle = angle;
}

fn set_width(piece: &mut HomePieceOfFurniture, width: f32) {
    let factor = width / piece.width;
    if matches!(piece.kind, FurnitureKind::Group) {
        let angle = piece.angle;
        let (sin, cos) = angle.sin_cos();
        for child in &mut piece.children {
            let delta = child.angle - angle;
            let child_width = child.width * (1.0 + (factor - 1.0) * delta.cos().abs());
            let child_depth = child.depth * (1.0 + (factor - 1.0) * delta.sin().abs());
            set_width(child, child_width);
            set_depth(child, child_depth);
            let local_x = (child.x - piece.x) * cos + (child.y - piece.y) * sin;
            let local_y = (child.x - piece.x) * -sin + (child.y - piece.y) * cos;
            let new_x = piece.x + local_x * factor * cos - local_y * sin;
            let new_y = piece.y + local_x * factor * sin + local_y * cos;
            translate_piece(child, new_x - child.x, new_y - child.y);
        }
    }
    scale_plan_dimension(&mut piece.width_in_plan, piece.width, width);
    piece.width = width;
}

fn set_depth(piece: &mut HomePieceOfFurniture, depth: f32) {
    let factor = depth / piece.depth;
    if matches!(piece.kind, FurnitureKind::Group) {
        let angle = piece.angle;
        let (sin, cos) = angle.sin_cos();
        for child in &mut piece.children {
            let delta = child.angle - angle;
            let child_width = child.width * (1.0 + (factor - 1.0) * delta.sin().abs());
            let child_depth = child.depth * (1.0 + (factor - 1.0) * delta.cos().abs());
            set_width(child, child_width);
            set_depth(child, child_depth);
            let local_x = (child.x - piece.x) * cos + (child.y - piece.y) * sin;
            let local_y = (child.x - piece.x) * -sin + (child.y - piece.y) * cos;
            let new_x = piece.x + local_x * cos - local_y * factor * sin;
            let new_y = piece.y + local_x * sin + local_y * factor * cos;
            translate_piece(child, new_x - child.x, new_y - child.y);
        }
    }
    scale_plan_dimension(&mut piece.depth_in_plan, piece.depth, depth);
    piece.depth = depth;
}

fn set_height(piece: &mut HomePieceOfFurniture, height: f32) {
    let factor = height / piece.height;
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            set_height(child, child.height * factor);
            set_elevation(
                child,
                piece.elevation + (child.elevation - piece.elevation) * factor,
            );
        }
    }
    scale_plan_dimension(&mut piece.height_in_plan, piece.height, height);
    piece.height = height;
}

fn scale_plan_dimension(dimension: &mut Option<f32>, old: f32, new: f32) {
    if let Some(dimension) = dimension {
        *dimension *= new / old;
    }
}

fn scale_piece(piece: &mut HomePieceOfFurniture, scale: f32) {
    if matches!(piece.kind, FurnitureKind::Group) {
        let center = (piece.x, piece.y, piece.elevation);
        for child in &mut piece.children {
            scale_piece(child, scale);
            let new_x = center.0 + (child.x - center.0) * scale;
            let new_y = center.1 + (child.y - center.1) * scale;
            translate_piece(child, new_x - child.x, new_y - child.y);
            set_elevation(child, center.2 + (child.elevation - center.2) * scale);
        }
    }
    scale_plan_dimension(&mut piece.width_in_plan, piece.width, piece.width * scale);
    scale_plan_dimension(&mut piece.depth_in_plan, piece.depth, piece.depth * scale);
    scale_plan_dimension(
        &mut piece.height_in_plan,
        piece.height,
        piece.height * scale,
    );
    piece.width *= scale;
    piece.depth *= scale;
    piece.height *= scale;
}

pub(crate) fn set_mirrored(piece: &mut HomePieceOfFurniture, mirrored: bool) {
    if matches!(piece.kind, FurnitureKind::Group) && piece.model_mirrored != mirrored {
        let angle = piece.angle;
        let (sin, cos) = angle.sin_cos();
        for child in &mut piece.children {
            set_mirrored(child, !child.model_mirrored);
            set_angle(child, 2.0 * angle - child.angle);
            let local_x = (child.x - piece.x) * cos + (child.y - piece.y) * sin;
            let local_y = (child.x - piece.x) * -sin + (child.y - piece.y) * cos;
            let new_x = piece.x - local_x * cos - local_y * sin;
            let new_y = piece.y - local_x * sin + local_y * cos;
            translate_piece(child, new_x - child.x, new_y - child.y);
        }
    }
    piece.model_mirrored = mirrored;
}

fn set_paint(piece: &mut HomePieceOfFurniture, paint: &FurniturePaint) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            if child.texturable {
                set_paint(child, paint);
            }
        }
        return;
    }
    match paint {
        FurniturePaint::Finished(finish, maps) => {
            finishes::write(piece, Surface::Furniture, finish, maps);
        }
        _ => finishes::clear(piece, Surface::Furniture),
    }
    match paint {
        FurniturePaint::Default => {
            piece.color = None;
            piece.texture = None;
            piece.materials.clear();
        }
        FurniturePaint::Colored(color) => {
            piece.color = *color;
            piece.texture = None;
            piece.materials.clear();
        }
        FurniturePaint::Textured(texture) => {
            piece.color = None;
            piece.texture = Some(texture.clone());
            piece.materials.clear();
        }
        FurniturePaint::ModelMaterials(materials) => {
            piece.color = None;
            piece.texture = None;
            piece.materials.clone_from(materials);
        }
        FurniturePaint::Finished(finish, maps) => {
            piece.color = None;
            piece.texture = maps.get("base").map(|base| finish.texture(base.clone()));
            piece.materials.clear();
            piece.shininess = Some(finish.glossiness);
        }
    }
}

fn set_shininess(piece: &mut HomePieceOfFurniture, shininess: Option<f32>) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            if child.texturable {
                set_shininess(child, shininess);
            }
        }
    } else {
        piece.shininess = shininess;
    }
}

fn set_visible(piece: &mut HomePieceOfFurniture, visible: bool) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            set_visible(child, visible);
        }
    }
    piece.visible = visible;
}

fn set_level(piece: &mut HomePieceOfFurniture, level_id: Option<ObjectId>) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            set_level(child, level_id.clone());
        }
    }
    piece.level_id = level_id;
}

fn align_furniture(
    furniture: &mut [HomePieceOfFurniture],
    selected: &[ObjectId],
    lead_id: &ObjectId,
    alignment: FurnitureAlignment,
) {
    let lead = find_piece(furniture, lead_id)
        .expect("lead was validated")
        .clone();
    if matches!(alignment, FurnitureAlignment::SideBySide) {
        align_side_by_side(furniture, selected, &lead);
        return;
    }
    let lead_points = points(&lead);
    let min_x = lead_points
        .iter()
        .map(|point| point.0)
        .fold(f32::INFINITY, f32::min);
    let max_x = lead_points
        .iter()
        .map(|point| point.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = lead_points
        .iter()
        .map(|point| point.1)
        .fold(f32::INFINITY, f32::min);
    let max_y = lead_points
        .iter()
        .map(|point| point.1)
        .fold(f32::NEG_INFINITY, f32::max);
    let (sin, cos) = lead.angle.sin_cos();
    let u = (cos, sin);
    let v = (-sin, cos);
    for id in selected.iter().filter(|id| *id != lead_id) {
        let piece = find_piece_mut(furniture, id).expect("selected piece was validated");
        match alignment {
            FurnitureAlignment::Top => {
                let current = points(piece)
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::INFINITY, f32::min);
                translate_piece(piece, 0.0, min_y - current);
            }
            FurnitureAlignment::Bottom => {
                let current = points(piece)
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::NEG_INFINITY, f32::max);
                translate_piece(piece, 0.0, max_y - current);
            }
            FurnitureAlignment::Left => {
                let current = points(piece)
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::INFINITY, f32::min);
                translate_piece(piece, min_x - current, 0.0);
            }
            FurnitureAlignment::Right => {
                let current = points(piece)
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::NEG_INFINITY, f32::max);
                translate_piece(piece, max_x - current, 0.0);
            }
            FurnitureAlignment::FrontSide | FurnitureAlignment::BackSide => {
                let depth = bounding_depth(piece, lead.angle);
                let desired = if alignment == FurnitureAlignment::FrontSide {
                    projection(&lead, v) + plan_depth(&lead) / 2.0 - depth / 2.0
                } else {
                    projection(&lead, v) - plan_depth(&lead) / 2.0 + depth / 2.0
                };
                let delta = desired - projection(piece, v);
                translate_piece(piece, delta * v.0, delta * v.1);
            }
            FurnitureAlignment::LeftSide | FurnitureAlignment::RightSide => {
                let width = bounding_width(piece, lead.angle);
                let desired = if alignment == FurnitureAlignment::LeftSide {
                    projection(&lead, u) - plan_width(&lead) / 2.0 + width / 2.0
                } else {
                    projection(&lead, u) + plan_width(&lead) / 2.0 - width / 2.0
                };
                let delta = desired - projection(piece, u);
                translate_piece(piece, delta * u.0, delta * u.1);
            }
            FurnitureAlignment::SideBySide => unreachable!(),
        }
    }
}

fn align_side_by_side(
    furniture: &mut [HomePieceOfFurniture],
    selected: &[ObjectId],
    lead: &HomePieceOfFurniture,
) {
    let (sin, cos) = lead.angle.sin_cos();
    let u = (cos, sin);
    let v = (-sin, cos);
    let mut sorted = selected
        .iter()
        .map(|id| {
            let piece = find_piece(furniture, id).expect("selected piece was validated");
            (projection(piece, u), id.clone())
        })
        .collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
    let lead_index = sorted
        .iter()
        .position(|(_, id)| id == &lead.id)
        .expect("lead is selected");
    let lead_u = projection(lead, u);
    let lead_v = projection(lead, v);
    let mut side_distance = plan_width(lead) / 2.0;
    for (_, id) in sorted.iter().skip(lead_index + 1) {
        let piece = find_piece_mut(furniture, id).expect("selected piece was validated");
        let width = bounding_width(piece, lead.angle);
        move_to_projection(piece, u, lead_u + side_distance + width / 2.0);
        move_to_projection(
            piece,
            v,
            lead_v - plan_depth(lead) / 2.0 + bounding_depth(piece, lead.angle) / 2.0,
        );
        side_distance += width;
    }
    side_distance = -plan_width(lead) / 2.0;
    for (_, id) in sorted[..lead_index].iter().rev() {
        let piece = find_piece_mut(furniture, id).expect("selected piece was validated");
        let width = bounding_width(piece, lead.angle);
        move_to_projection(piece, u, lead_u + side_distance - width / 2.0);
        move_to_projection(
            piece,
            v,
            lead_v - plan_depth(lead) / 2.0 + bounding_depth(piece, lead.angle) / 2.0,
        );
        side_distance -= width;
    }
}

fn distribute_furniture(
    furniture: &mut [HomePieceOfFurniture],
    selected: &[ObjectId],
    axis: FurnitureDistributionAxis,
) {
    let mut sorted = selected
        .iter()
        .map(|id| {
            let piece = find_piece(furniture, id).expect("selected piece was validated");
            let coordinate = match axis {
                FurnitureDistributionAxis::Horizontal => piece.x,
                FurnitureDistributionAxis::Vertical => piece.y,
            };
            (coordinate, id.clone())
        })
        .collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
    let sizes = sorted
        .iter()
        .map(|(_, id)| {
            let piece = find_piece(furniture, id).expect("selected piece was validated");
            match axis {
                FurnitureDistributionAxis::Horizontal => bounding_width(piece, 0.0),
                FurnitureDistributionAxis::Vertical => bounding_depth(piece, 0.0),
            }
        })
        .collect::<Vec<_>>();
    let first = sorted[0].0;
    let last = sorted[sorted.len() - 1].0;
    let interior_size = sizes[1..sizes.len() - 1].iter().sum::<f32>();
    let gap =
        ((last - first).abs() - sizes[0] / 2.0 - sizes[sizes.len() - 1] / 2.0 - interior_size)
            / (sorted.len() - 1) as f32;
    let mut coordinate = first + sizes[0] / 2.0 + gap;
    for (index, (_, id)) in sorted.iter().enumerate().take(sorted.len() - 1).skip(1) {
        coordinate += sizes[index] / 2.0;
        let piece = find_piece_mut(furniture, id).expect("selected piece was validated");
        match axis {
            FurnitureDistributionAxis::Horizontal => set_x(piece, coordinate),
            FurnitureDistributionAxis::Vertical => set_y(piece, coordinate),
        }
        coordinate += sizes[index] / 2.0 + gap;
    }
}

fn projection(piece: &HomePieceOfFurniture, axis: (f32, f32)) -> f32 {
    piece.x * axis.0 + piece.y * axis.1
}

fn move_to_projection(piece: &mut HomePieceOfFurniture, axis: (f32, f32), desired: f32) {
    let delta = desired - projection(piece, axis);
    translate_piece(piece, delta * axis.0, delta * axis.1);
}

fn bounding_width(piece: &HomePieceOfFurniture, reference_angle: f32) -> f32 {
    let delta = piece.angle - reference_angle;
    plan_width(piece) * delta.cos().abs() + plan_depth(piece) * delta.sin().abs()
}

fn bounding_depth(piece: &HomePieceOfFurniture, reference_angle: f32) -> f32 {
    let delta = piece.angle - reference_angle;
    plan_width(piece) * delta.sin().abs() + plan_depth(piece) * delta.cos().abs()
}

fn build_group(
    home: &Home,
    id: ObjectId,
    name: String,
    lead: &HomePieceOfFurniture,
    mut children: Vec<HomePieceOfFurniture>,
) -> HomePieceOfFurniture {
    let min_level = children
        .iter()
        .filter_map(|piece| {
            piece.level_id.as_ref().and_then(|id| {
                home.levels
                    .iter()
                    .find(|level| level.id == *id)
                    .map(|level| (level.elevation, level.id.clone()))
            })
        })
        .chain(home.selected_level_id.as_ref().and_then(|id| {
            home.levels
                .iter()
                .find(|level| level.id == *id)
                .map(|level| (level.elevation, level.id.clone()))
        }))
        .min_by(|left, right| left.0.total_cmp(&right.0));
    let min_level_elevation = min_level.as_ref().map_or(0.0, |level| level.0);
    for child in &mut children {
        if let Some(level) = child
            .level_id
            .as_ref()
            .and_then(|id| home.levels.iter().find(|level| level.id == *id))
        {
            child.elevation += level.elevation - min_level_elevation;
            set_level(child, None);
        }
    }
    let visible = children.iter().any(|piece| piece.visible);
    for child in &mut children {
        set_visible(child, visible);
    }
    let movable = children.iter().all(|piece| piece.movable);
    let resizable = children.iter().all(|piece| piece.resizable);
    let deformable = children.iter().all(|piece| piece.deformable);
    let texturable = children.iter().all(|piece| piece.texturable);
    let door_or_window = children.iter().all(|piece| piece.door_or_window);

    let mut group = lead.clone();
    group.id = id;
    group.name = name;
    group.catalog_id = None;
    group.description = None;
    group.information = None;
    group.creator = None;
    group.name_visible = false;
    group.name_x_offset = 0.0;
    group.name_y_offset = 0.0;
    group.name_angle = 0.0;
    group.name_style = None;
    group.icon = None;
    group.plan_icon = None;
    group.model = None;
    group.movable = movable;
    group.visible = visible;
    group.model_mirrored = false;
    group.resizable = resizable;
    group.deformable = deformable;
    group.texturable = texturable;
    group.door_or_window = door_or_window;
    group.kind = FurnitureKind::Group;
    group.children = children;
    group.level_id = min_level.map(|level| level.1);
    group.price = None;
    group.value_added_tax_percentage = None;
    group.currency = None;
    group.color = None;
    group.texture = None;
    group.materials.clear();
    group.transformations.clear();
    refresh_group(&mut group);
    group
}

fn refresh_groups(furniture: &mut [HomePieceOfFurniture]) {
    for piece in furniture {
        refresh_groups(&mut piece.children);
        if matches!(piece.kind, FurnitureKind::Group) && !piece.children.is_empty() {
            refresh_group(piece);
        }
    }
}

fn refresh_group(group: &mut HomePieceOfFurniture) {
    if group.children.is_empty() {
        return;
    }
    let angle = group.angle;
    let (sin, cos) = (-angle).sin_cos();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for child in leaf_pieces(&group.children) {
        for (x, y) in points(child) {
            let rotated_x = x * cos - y * sin;
            let rotated_y = x * sin + y * cos;
            min_x = min_x.min(rotated_x);
            min_y = min_y.min(rotated_y);
            max_x = max_x.max(rotated_x);
            max_y = max_y.max(rotated_y);
        }
    }
    let center_unrotated = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
    let (sin, cos) = angle.sin_cos();
    group.x = center_unrotated.0 * cos - center_unrotated.1 * sin;
    group.y = center_unrotated.0 * sin + center_unrotated.1 * cos;
    group.width = max_x - min_x;
    group.depth = max_y - min_y;
    group.width_in_plan = Some(group.width);
    group.depth_in_plan = Some(group.depth);
    group.elevation = group
        .children
        .iter()
        .map(|piece| piece.elevation)
        .fold(f32::INFINITY, f32::min);
    let top = group
        .children
        .iter()
        .map(|piece| piece.elevation + plan_height(piece))
        .fold(f32::NEG_INFINITY, f32::max);
    group.height = top - group.elevation;
    group.height_in_plan = Some(group.height);
    group.resizable = group.children.iter().all(|piece| piece.resizable);
    group.deformable = group.children.iter().all(|piece| piece.deformable);
    group.texturable = group.children.iter().all(|piece| piece.texturable);
    group.door_or_window = group.children.iter().all(|piece| piece.door_or_window);
}

fn leaf_pieces(furniture: &[HomePieceOfFurniture]) -> Vec<&HomePieceOfFurniture> {
    let mut leaves = Vec::new();
    for piece in furniture {
        if matches!(piece.kind, FurnitureKind::Group) && !piece.children.is_empty() {
            leaves.extend(leaf_pieces(&piece.children));
        } else {
            leaves.push(piece);
        }
    }
    leaves
}

#[derive(Debug, Clone, PartialEq)]
struct FurnitureState {
    furniture: Vec<HomePieceOfFurniture>,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
}

impl FurnitureState {
    fn capture(home: &Home) -> Self {
        Self {
            furniture: home.furniture.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
        }
    }

    fn apply(&self, home: &mut Home) {
        apply_top_level_furniture_state(home, &self.furniture);
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.set_selected_items(self.selection.clone());
        home.modified = true;
    }
}

fn apply_top_level_furniture_state(home: &mut Home, target: &[HomePieceOfFurniture]) {
    let target_ids = target
        .iter()
        .map(|piece| piece.id.clone())
        .collect::<HashSet<_>>();
    let removed = home
        .furniture
        .iter()
        .filter(|piece| !target_ids.contains(&piece.id))
        .map(|piece| piece.id.clone())
        .collect::<Vec<_>>();
    for id in removed {
        home.delete_piece(&id);
    }
    for (index, piece) in target.iter().enumerate() {
        if !home.furniture.iter().any(|current| current.id == piece.id) {
            home.add_piece_at(piece.clone(), index.min(home.furniture.len()));
        }
    }
    home.furniture = target.to_vec();
}

struct FurnitureStateEdit {
    before: FurnitureState,
    after: FurnitureState,
    presentation_key: &'static str,
}

impl FurnitureStateEdit {
    fn new(before: FurnitureState, after: FurnitureState, presentation_key: &'static str) -> Self {
        Self {
            before,
            after,
            presentation_key,
        }
    }
}

impl ContextEdit<Home> for FurnitureStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        self.presentation_key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{ContentProperty, Level};
    use sh3d_io::{read_home, read_home_xml};
    use std::cell::Cell;
    use std::fs::File;
    use std::io::BufReader;
    use std::path::{Path, PathBuf};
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

    fn add_fixture_derived_plain_furniture(home: &mut Home, count: usize) -> Vec<ObjectId> {
        let template = home.furniture[0].clone();
        let mut ids = Vec::with_capacity(count);
        for index in 0..count {
            let mut piece = template.clone();
            piece.id = format!("fixture-derived-piece-{index}").into();
            piece.name = format!("Fixture-derived piece {index}");
            piece.door_or_window = false;
            piece.kind = FurnitureKind::Piece;
            piece.movable = true;
            piece.horizontally_rotatable = true;
            piece.x += index as f32 * 150.0;
            piece.y += index as f32 * 75.0;
            ids.push(piece.id.clone());
            home.furniture.push(piece);
        }
        ids
    }

    #[test]
    fn price_changes_update_currency_and_undo_restores_both() {
        let mut home = official_home();
        let ids = add_fixture_derived_plain_furniture(&mut home, 3);
        home.set_selected_items(ids.clone());
        for (index, id) in ids.iter().enumerate() {
            let piece = home
                .furniture
                .iter_mut()
                .find(|piece| &piece.id == id)
                .unwrap();
            piece.price = Some(if index == 0 { "10.00" } else { "20.00" }.into());
            piece.currency = Some("EUR".into());
        }
        home.furniture
            .iter_mut()
            .find(|piece| piece.id == ids[2])
            .unwrap()
            .kind = FurnitureKind::Group;
        let before = FurnitureState::capture(&home);
        let mut history = ContextUndoHistory::new();
        let edit = FurnitureModification {
            price: EditValue::Set(Some("20.00".into())),
            price_currency: Some("USD".into()),
            ..FurnitureModification::default()
        };
        HomeFurnitureEditController::modify_selected(&mut home, &mut history, &edit).unwrap();
        assert_eq!(
            find_piece(&home.furniture, &ids[0])
                .unwrap()
                .currency
                .as_deref(),
            Some("USD")
        );
        assert_eq!(
            find_piece(&home.furniture, &ids[1])
                .unwrap()
                .currency
                .as_deref(),
            Some("EUR")
        );
        assert_eq!(
            find_piece(&home.furniture, &ids[2])
                .unwrap()
                .currency
                .as_deref(),
            Some("EUR")
        );
        let after = FurnitureState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), after);

        let remove = FurnitureModification {
            price: EditValue::Set(None),
            price_currency: Some("USD".into()),
            ..FurnitureModification::default()
        };
        HomeFurnitureEditController::modify_selected(&mut home, &mut history, &remove).unwrap();
        for id in &ids[..2] {
            let piece = find_piece(&home.furniture, id).unwrap();
            assert_eq!(piece.price, None);
            assert_eq!(piece.currency, None);
        }
        let group = find_piece(&home.furniture, &ids[2]).unwrap();
        assert_eq!(group.price.as_deref(), Some("20.00"));
        assert_eq!(group.currency.as_deref(), Some("EUR"));
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), after);
    }

    #[test]
    fn batch_price_rounding_preserves_currency_of_subsequent_equal_prices() {
        let mut home = official_home();
        let ids = add_fixture_derived_plain_furniture(&mut home, 3);
        home.set_selected_items(ids.clone());
        for id in &ids {
            let piece = find_piece_mut(&mut home.furniture, id).unwrap();
            piece.price = Some("1.01".into());
            piece.currency = Some("EUR".into());
        }
        find_piece_mut(&mut home.furniture, &ids[0]).unwrap().kind = FurnitureKind::Group;
        let before = FurnitureState::capture(&home);
        let mut history = ContextUndoHistory::new();
        HomeFurnitureEditController::modify_selected(
            &mut home,
            &mut history,
            &FurnitureModification {
                price: EditValue::Set(Some("1.005".into())),
                price_currency: Some("USD".into()),
                ..FurnitureModification::default()
            },
        )
        .unwrap();
        for (id, currency) in ids.iter().zip(["EUR", "USD", "EUR"]) {
            let piece = find_piece(&home.furniture, id).unwrap();
            assert_eq!(piece.price.as_deref(), Some("1.01"));
            assert_eq!(piece.currency.as_deref(), Some(currency));
        }
        let after = FurnitureState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), after);
    }

    #[test]
    fn fixture_property_edit_is_batch_undoable_and_preserves_controller_state() {
        let mut home = official_home();
        let ids = add_fixture_derived_plain_furniture(&mut home, 2);
        assert_eq!(ids.len(), 2);
        let wall_id = home.walls[0].id.clone();
        home.levels.push(Level {
            id: "fixture-level".into(),
            properties: Default::default(),
            name: "Fixture level".into(),
            elevation: 300.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        let level_id = home.levels[0].id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![wall_id.clone(), ids[1].clone(), ids[0].clone()]);
        let before = FurnitureState::capture(&home);
        let first_before = find_piece(&home.furniture, &ids[0]).unwrap().clone();
        let target_width = first_before.width * 1.5;
        let patch = FurnitureModification {
            name: EditValue::Set("Edited furniture".into()),
            name_visible: EditValue::Set(true),
            visible: EditValue::Set(false),
            x: EditValue::Set(510.0),
            y: EditValue::Set(620.0),
            elevation: EditValue::Set(17.0),
            angle: EditValue::Set(0.25),
            horizontal_rotation: EditValue::Set(FurnitureHorizontalRotation::Pitch(0.1)),
            base_plan_item: EditValue::Set(true),
            width: EditValue::Set(target_width),
            proportional: true,
            model_mirrored: EditValue::Set(true),
            paint: EditValue::Set(FurniturePaint::Colored(Some(0xFF_33_66_99))),
            shininess: EditValue::Set(Some(0.5)),
            level_id: EditValue::Set(Some(level_id.clone())),
            ..FurnitureModification::default()
        };
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            HomeFurnitureEditController::modify_selected(&mut home, &mut history, &patch).unwrap(),
            2
        );
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        for id in &ids {
            let piece = find_piece(&home.furniture, id).unwrap();
            assert_eq!(piece.name, "Edited furniture");
            assert!(piece.name_visible);
            assert!(!piece.visible);
            assert_eq!((piece.x, piece.y, piece.elevation), (510.0, 620.0, 17.0));
            assert_eq!((piece.angle, piece.pitch, piece.roll), (0.25, 0.1, 0.0));
            assert!(!piece.movable);
            assert_eq!(piece.width, target_width);
            assert!(piece.model_mirrored);
            assert_eq!(piece.color, Some(0xFF_33_66_99));
            assert_eq!(piece.shininess, Some(0.5));
            assert_eq!(piece.level_id.as_ref(), Some(&level_id));
        }
        let first_after = find_piece(&home.furniture, &ids[0]).unwrap();
        assert!(
            (first_after.depth - first_before.depth * target_width / first_before.width).abs()
                < 0.0001
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(HOME_FURNITURE_UNDO_MODIFY_KEY)
        );
        let after = FurnitureState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), after);
    }

    #[test]
    fn texture_default_and_shininess_are_distinct_from_unchanged() {
        let mut home = official_home();
        let id = add_fixture_derived_plain_furniture(&mut home, 1).remove(0);
        home.set_selected_items(vec![id.clone()]);
        let texture = HomeTexture {
            catalog_id: Some("test-texture".into()),
            name: "Test texture".into(),
            creator: None,
            image: ContentProperty("jar:test!/texture.png".into()),
            width: 10.0,
            height: 20.0,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        };
        let mut history = ContextUndoHistory::new();
        let textured = FurnitureModification {
            paint: EditValue::Set(FurniturePaint::Textured(texture.clone())),
            shininess: EditValue::Set(Some(0.5)),
            ..FurnitureModification::default()
        };
        HomeFurnitureEditController::modify_selected(&mut home, &mut history, &textured).unwrap();
        let piece = find_piece(&home.furniture, &id).unwrap();
        assert_eq!(piece.texture.as_ref(), Some(&texture));
        assert_eq!(piece.color, None);
        assert_eq!(piece.shininess, Some(0.5));

        let defaults = FurnitureModification {
            paint: EditValue::Set(FurniturePaint::Default),
            shininess: EditValue::Set(None),
            ..FurnitureModification::default()
        };
        HomeFurnitureEditController::modify_selected(&mut home, &mut history, &defaults).unwrap();
        let piece = find_piece(&home.furniture, &id).unwrap();
        assert_eq!(piece.texture, None);
        assert_eq!(piece.color, None);
        assert_eq!(piece.shininess, None);
        history.undo(&mut home).unwrap();
        assert_eq!(
            find_piece(&home.furniture, &id).unwrap().texture,
            Some(texture)
        );
    }

    #[test]
    fn add_to_group_preserves_group_visibility_level_selection_and_undo() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "ground".into(),
            properties: Default::default(),
            name: "Ground".into(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        let mut child = HomePieceOfFurniture::new("child", "Child", 10.0, 10.0, 10.0);
        child.visible = false;
        let mut group = HomePieceOfFurniture::new("group", "Group", 10.0, 10.0, 10.0);
        group.kind = FurnitureKind::Group;
        group.children.push(child);
        group.visible = false;
        group.level_id = Some("ground".into());
        home.furniture.push(group);
        home.set_selected_items(vec!["group".into()]);
        home.base_plan_locked = true;
        let before = FurnitureState::capture(&home);
        let mut added = HomePieceOfFurniture::new("added", "Added", 20.0, 20.0, 20.0);
        added.visible = true;
        added.movable = false;
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            HomeFurnitureEditController::add_to_group(
                &mut home,
                &mut history,
                &ObjectId::from("group"),
                vec![added],
            )
            .unwrap(),
            1
        );
        let added = find_piece(&home.furniture, &ObjectId::from("added")).unwrap();
        assert!(!added.visible);
        assert_eq!(
            added.level_id.as_ref().map(ObjectId::as_str),
            Some("ground")
        );
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("added")]);
        assert!(!home.base_plan_locked);
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_ADD_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
    }

    #[test]
    fn nested_deletion_promotes_complete_group_and_partial_deletion_keeps_group() {
        let mut home = Home::default();
        let mut group = HomePieceOfFurniture::new("group", "Group", 20.0, 20.0, 20.0);
        group.kind = FurnitureKind::Group;
        group.children = vec![
            HomePieceOfFurniture::new("a", "A", 10.0, 10.0, 10.0),
            HomePieceOfFurniture::new("b", "B", 10.0, 10.0, 10.0),
        ];
        home.furniture.push(group);
        let mut history = ContextUndoHistory::new();

        home.set_selected_items(vec!["a".into()]);
        assert_eq!(
            HomeFurnitureEditController::delete_selected(&mut home, &mut history).unwrap(),
            1
        );
        assert!(find_piece(&home.furniture, &ObjectId::from("group")).is_some());
        assert!(find_piece(&home.furniture, &ObjectId::from("a")).is_none());
        assert!(find_piece(&home.furniture, &ObjectId::from("b")).is_some());
        history.undo(&mut home).unwrap();

        home.set_selected_items(vec!["a".into(), "b".into()]);
        assert_eq!(
            HomeFurnitureEditController::delete_selected(&mut home, &mut history).unwrap(),
            2
        );
        assert!(home.furniture.is_empty());
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_DELETE_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(home.furniture.len(), 1);
        assert_eq!(home.furniture[0].children.len(), 2);
    }

    #[test]
    fn nested_ungroup_splices_children_at_java_index_and_restores_group_level() {
        let mut home = Home::default();
        let mut outer = HomePieceOfFurniture::new("outer", "Outer", 40.0, 40.0, 20.0);
        outer.kind = FurnitureKind::Group;
        outer.level_id = Some("level".into());
        outer
            .children
            .push(HomePieceOfFurniture::new("before", "Before", 5.0, 5.0, 5.0));
        let mut first = HomePieceOfFurniture::new("first-group", "First", 10.0, 10.0, 10.0);
        first.kind = FurnitureKind::Group;
        first.level_id = Some("level".into());
        first
            .children
            .push(HomePieceOfFurniture::new("a", "A", 5.0, 5.0, 5.0));
        outer.children.push(first);
        outer
            .children
            .push(HomePieceOfFurniture::new("middle", "Middle", 5.0, 5.0, 5.0));
        let mut second = HomePieceOfFurniture::new("second-group", "Second", 10.0, 10.0, 10.0);
        second.kind = FurnitureKind::Group;
        second.level_id = Some("level".into());
        second
            .children
            .push(HomePieceOfFurniture::new("b", "B", 5.0, 5.0, 5.0));
        outer.children.push(second);
        home.furniture.push(outer);
        home.set_selected_items(vec!["first-group".into(), "second-group".into()]);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            HomeFurnitureEditController::ungroup_selected(&mut home, &mut history).unwrap(),
            2
        );
        let outer = find_piece(&home.furniture, &ObjectId::from("outer")).unwrap();
        assert_eq!(
            outer
                .children
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            ["before", "middle", "a", "b"]
        );
        assert_eq!(
            find_piece(&home.furniture, &ObjectId::from("a"))
                .unwrap()
                .level_id
                .as_ref()
                .map(ObjectId::as_str),
            Some("level")
        );
        assert_eq!(
            home.selected_item_ids(),
            &[ObjectId::from("a"), ObjectId::from("b")]
        );
        history.undo(&mut home).unwrap();
        assert!(find_piece(&home.furniture, &ObjectId::from("first-group")).is_some());
        assert!(find_piece(&home.furniture, &ObjectId::from("second-group")).is_some());
    }

    #[test]
    fn fixture_group_and_ungroup_restore_order_levels_visibility_lock_and_selection() {
        let mut home = official_home();
        add_fixture_derived_plain_furniture(&mut home, 2);
        assert!(home.furniture.len() >= 4);
        let first_index = 1;
        let second_index = 3;
        home.furniture[first_index].movable = false;
        home.furniture[first_index].visible = false;
        home.furniture[second_index].visible = true;
        let first_id = home.furniture[first_index].id.clone();
        let second_id = home.furniture[second_index].id.clone();
        let wall_id = home.walls[0].id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![second_id.clone(), wall_id, first_id.clone()]);
        let before = FurnitureState::capture(&home);
        let expected_group_index = second_index + 1 - 2;
        let mut history = ContextUndoHistory::new();
        let collection_events = Rc::new(Cell::new(0));
        let collection_events_for_listener = Rc::clone(&collection_events);
        home.add_furniture_listener(move |_| {
            collection_events_for_listener.set(collection_events_for_listener.get() + 1);
        });

        assert_eq!(
            HomeFurnitureEditController::group_selected(
                &mut home,
                &mut history,
                "fixture-group",
                "Fixture group",
                Some(&second_id),
            )
            .unwrap(),
            2
        );
        assert_eq!(collection_events.get(), 3);
        let group = &home.furniture[expected_group_index];
        assert_eq!(group.id, "fixture-group");
        assert_eq!(group.angle, before.furniture[second_index].angle);
        assert_eq!(
            group
                .children
                .iter()
                .map(|piece| piece.id.as_str())
                .collect::<Vec<_>>(),
            [first_id.as_str(), second_id.as_str()]
        );
        assert!(group.children.iter().all(|piece| piece.visible));
        assert!(group.children.iter().all(|piece| piece.level_id.is_none()));
        assert_eq!(home.selected_item_ids(), &[ObjectId::from("fixture-group")]);
        assert!(home.base_plan_locked);
        assert!(!home.all_levels_selection);
        let grouped = FurnitureState::capture(&home);
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_GROUP_KEY)
        );

        history.undo(&mut home).unwrap();
        assert_eq!(collection_events.get(), 6);
        assert_eq!(FurnitureState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(collection_events.get(), 9);
        assert_eq!(FurnitureState::capture(&home), grouped);

        assert_eq!(
            HomeFurnitureEditController::ungroup_selected(&mut home, &mut history).unwrap(),
            2
        );
        assert_eq!(collection_events.get(), 12);
        assert_eq!(
            home.selected_item_ids(),
            &[first_id.clone(), second_id.clone()]
        );
        assert!(!home.base_plan_locked);
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_UNGROUP_KEY)
        );
        let ungrouped = FurnitureState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(collection_events.get(), 15);
        assert_eq!(FurnitureState::capture(&home), grouped);
        history.redo(&mut home).unwrap();
        assert_eq!(collection_events.get(), 18);
        assert_eq!(FurnitureState::capture(&home), ungrouped);
    }

    fn layout_home() -> (Home, Vec<ObjectId>, ObjectId) {
        let mut home = official_home();
        let ids = add_fixture_derived_plain_furniture(&mut home, 3);
        home.furniture.retain(|piece| ids.contains(&piece.id));
        for (index, piece) in home.furniture.iter_mut().enumerate() {
            piece.x = [0.0, 80.0, 220.0][index];
            piece.y = [0.0, 50.0, 100.0][index];
            piece.width = 20.0;
            piece.depth = 10.0;
            piece.width_in_plan = None;
            piece.depth_in_plan = None;
            piece.angle = 0.0;
        }
        let wall_id = home.walls[0].id.clone();
        home.set_selected_items(vec![
            wall_id.clone(),
            ids[0].clone(),
            ids[1].clone(),
            ids[2].clone(),
        ]);
        (home, ids, wall_id)
    }

    #[test]
    fn fixture_alignment_and_distribution_match_java_geometry_and_selection_rules() {
        let (mut home, ids, wall_id) = layout_home();
        let before = FurnitureState::capture(&home);
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            HomeFurnitureEditController::align_selected(
                &mut home,
                &mut history,
                FurnitureAlignment::Top,
                Some(&ids[1]),
            )
            .unwrap(),
            3
        );
        assert!(ids.iter().all(|id| {
            (find_piece(&home.furniture, id).unwrap().y - 50.0).abs() < f32::EPSILON
        }));
        assert_eq!(home.selected_item_ids(), ids);
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_ALIGN_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
        assert_eq!(home.selected_item_ids()[0], wall_id);

        HomeFurnitureEditController::align_selected(
            &mut home,
            &mut history,
            FurnitureAlignment::SideBySide,
            Some(&ids[1]),
        )
        .unwrap();
        assert_eq!(find_piece(&home.furniture, &ids[0]).unwrap().x, 60.0);
        assert_eq!(find_piece(&home.furniture, &ids[1]).unwrap().x, 80.0);
        assert_eq!(find_piece(&home.furniture, &ids[2]).unwrap().x, 100.0);
        assert!(ids.iter().all(|id| {
            (find_piece(&home.furniture, id).unwrap().y - 50.0).abs() < f32::EPSILON
        }));
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);

        assert_eq!(
            HomeFurnitureEditController::distribute_selected(
                &mut home,
                &mut history,
                FurnitureDistributionAxis::Horizontal,
            )
            .unwrap(),
            3
        );
        assert_eq!(find_piece(&home.furniture, &ids[0]).unwrap().x, 0.0);
        assert_eq!(find_piece(&home.furniture, &ids[1]).unwrap().x, 110.0);
        assert_eq!(find_piece(&home.furniture, &ids[2]).unwrap().x, 220.0);
        assert_eq!(home.selected_item_ids(), ids);
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_DISTRIBUTE_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(FurnitureState::capture(&home), before);
    }

    #[test]
    fn reset_elevation_uses_highest_unselected_surrounding_piece_and_levels() {
        let mut home = Home::default();
        home.levels = vec![
            Level {
                id: "ground".into(),
                properties: Default::default(),
                name: "Ground".into(),
                elevation: 0.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
            Level {
                id: "upper".into(),
                properties: Default::default(),
                name: "Upper".into(),
                elevation: 250.0,
                floor_thickness: 12.0,
                height: 250.0,
                elevation_index: 0,
                background_image: None,
                visible: true,
                viewable: true,
            },
        ];
        home.selected_level_id = Some("ground".into());
        let mut table = HomePieceOfFurniture::new("table", "Table", 100.0, 100.0, 70.0);
        table.level_id = Some("ground".into());
        table.drop_on_top_elevation = 0.8;
        let mut lamp = HomePieceOfFurniture::new("lamp", "Lamp", 20.0, 20.0, 40.0);
        lamp.level_id = Some("ground".into());
        lamp.elevation = 10.0;
        home.furniture = vec![table, lamp];
        home.set_selected_items(vec!["lamp".into()]);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            HomeFurnitureEditController::reset_selected_elevation(&mut home, &mut history).unwrap(),
            1
        );
        assert_eq!(
            find_piece(&home.furniture, &ObjectId::from("lamp"))
                .unwrap()
                .elevation,
            56.0
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(FURNITURE_UNDO_RESET_ELEVATION_KEY)
        );
        history.undo(&mut home).unwrap();
        assert_eq!(
            find_piece(&home.furniture, &ObjectId::from("lamp"))
                .unwrap()
                .elevation,
            10.0
        );
    }

    #[test]
    fn furniture_text_style_toggle_and_size_follow_mixed_selection_rules() {
        let mut home = Home::default();
        let mut first = HomePieceOfFurniture::new("first", "First", 10.0, 10.0, 10.0);
        first.name_style = Some(TextStyle {
            font_name: Some("Dialog".into()),
            font_size: 19.0,
            bold: true,
            italic: false,
            alignment: TextAlignment::Left,
        });
        let second = HomePieceOfFurniture::new("second", "Second", 10.0, 10.0, 10.0);
        home.furniture = vec![first, second];
        home.set_selected_items(vec!["first".into(), "second".into()]);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            HomeFurnitureEditController::modify_selected_text_style(
                &mut home,
                &mut history,
                FurnitureTextStyleOperation::ToggleBold,
            )
            .unwrap(),
            2
        );
        assert!(
            home.furniture
                .iter()
                .all(|piece| piece.name_style.as_ref().is_some_and(|style| style.bold))
        );
        HomeFurnitureEditController::modify_selected_text_style(
            &mut home,
            &mut history,
            FurnitureTextStyleOperation::Scale(1.1),
        )
        .unwrap();
        assert_eq!(
            home.furniture[0].name_style.as_ref().unwrap().font_size,
            21.0
        );
        assert_eq!(
            home.furniture[1].name_style.as_ref().unwrap().font_size,
            20.0
        );
        assert_eq!(
            history.undo_presentation_key(),
            Some(PLAN_UNDO_MODIFY_TEXT_STYLE_KEY)
        );
    }

    #[test]
    fn source_keys_and_high_value_setter_rules_are_pinned() {
        let furniture_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/FurnitureController.java",
        ))
        .unwrap();
        let furniture_source = String::from_utf8_lossy(&furniture_source);
        for fragment in [
            "\"undoGroupName\"",
            "\"undoUngroupName\"",
            "\"undoAlignName\"",
            "\"undoDistributeName\"",
            "groupedFurnitureMap.get(null)",
            "sortedMap.lastKey() + 1 - sortedMap.size()",
            "doDistributeFurnitureAlongAxis",
            "getPieceBoundingRectangleWidth",
        ] {
            assert!(furniture_source.contains(fragment), "missing {fragment}");
        }

        let edit_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeFurnitureController.java",
        ))
        .unwrap();
        let edit_source = String::from_utf8_lossy(&edit_source);
        for fragment in [
            "\"undoModifyFurnitureName\"",
            "piece.setName(name)",
            "piece.setModelMirrored(modelMirrored)",
            "piece.scale(width / piece.getWidth())",
            "piece.setColor(color)",
            "piece.setTexture(texture)",
            "piece.setShininess(shininess)",
            "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
        ] {
            assert!(edit_source.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn real_project_gate_is_read_only_when_fixture_is_available() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before_metadata = std::fs::metadata(path).unwrap();
        let mut result = read_home(File::open(path).unwrap()).unwrap();
        assert!(!result.home.furniture.is_empty());
        let id = result.home.furniture[0].id.clone();
        result.home.set_selected_items(vec![id]);
        let mut history = ContextUndoHistory::new();
        HomeFurnitureEditController::modify_selected(
            &mut result.home,
            &mut history,
            &FurnitureModification {
                visible: EditValue::Set(false),
                ..FurnitureModification::default()
            },
        )
        .unwrap();
        history.undo(&mut result.home).unwrap();
        let after_metadata = std::fs::metadata(path).unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(
            before_metadata.modified().ok(),
            after_metadata.modified().ok()
        );
    }
}
