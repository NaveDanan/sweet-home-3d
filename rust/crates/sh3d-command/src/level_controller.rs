//! Source-derived level creation, property editing, viewability, and deletion.

use crate::home_furniture_controller::EditValue;
use sh3d_core::{
    BackgroundImage, DimensionLine, Home, HomePieceOfFurniture, HomePrint, Label, Level, ObjectId,
    Polyline, Room, Wall,
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::error::Error;
use std::fmt;

pub const LEVEL_UNDO_ADD_KEY: &str = "PlanController.undoAddLevel";
pub const LEVEL_UNDO_MODIFY_KEY: &str = "LevelController.undoModifyLevelName";
pub const LEVEL_UNDO_VIEWABILITY_KEY: &str = "PlanController.undoModifyLevelViewabilityName";
pub const LEVEL_UNDO_DELETE_KEY: &str = "PlanController.undoDeleteSelectedLevel";

#[derive(Debug, Clone, PartialEq)]
pub struct LevelAddition {
    pub id: ObjectId,
    pub name: String,
    pub same_elevation: bool,
    /// Used only when adding to a home that doesn't have levels yet.
    pub initial_level_id: ObjectId,
    /// Localized `levelName(0)` supplied by the caller.
    pub initial_level_name: String,
    pub new_floor_thickness: f32,
    pub new_wall_height: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LevelModification {
    pub name: EditValue<String>,
    pub viewable: EditValue<bool>,
    pub elevation: EditValue<f32>,
    pub elevation_index: EditValue<i32>,
    pub floor_thickness: EditValue<f32>,
    pub height: EditValue<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LevelControllerError {
    NoSelectedLevel,
    DuplicateLevelId(ObjectId),
    InitialLevelIdConflict(ObjectId),
    CannotDeleteOnlyLevel,
    InvalidElevation,
    InvalidElevationIndex,
    InvalidFloorThickness,
    InvalidHeight,
}

impl fmt::Display for LevelControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSelectedLevel => formatter.write_str("the home has no selected level"),
            Self::DuplicateLevelId(id) => write!(formatter, "level ID {id} already exists"),
            Self::InitialLevelIdConflict(id) => {
                write!(
                    formatter,
                    "initial level ID {id} conflicts with the new level"
                )
            }
            Self::CannotDeleteOnlyLevel => {
                formatter.write_str("the only level can't be deleted through the controller")
            }
            Self::InvalidElevation => formatter.write_str("level elevation must be finite"),
            Self::InvalidElevationIndex => {
                formatter.write_str("level elevation index must not be negative")
            }
            Self::InvalidFloorThickness => {
                formatter.write_str("level floor thickness must be nonnegative and finite")
            }
            Self::InvalidHeight => formatter.write_str("level height must be positive and finite"),
        }
    }
}

impl Error for LevelControllerError {}

pub struct LevelController;

impl LevelController {
    pub fn add(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        addition: LevelAddition,
    ) -> Result<ObjectId, LevelControllerError> {
        validate_addition(home, &addition)?;
        let before = LevelState::capture(home);

        let initial_level_id = if home.levels.is_empty() {
            let mut initial_level = new_level(
                addition.initial_level_id,
                addition.initial_level_name,
                0.0,
                addition.new_floor_thickness,
                addition.new_wall_height,
            );
            initial_level.background_image = home.background_image.take();
            let initial_id = initial_level.id.clone();
            insert_level(&mut home.levels, initial_level);
            move_all_items_to_level(home, Some(initial_id.clone()));
            Some(initial_id)
        } else {
            None
        };

        let (elevation, floor_thickness, height) = if addition.same_elevation {
            let selected_id = initial_level_id
                .as_ref()
                .or(home.selected_level_id.as_ref())
                .ok_or(LevelControllerError::NoSelectedLevel)?;
            let referenced = home
                .levels
                .iter()
                .find(|level| &level.id == selected_id)
                .ok_or(LevelControllerError::NoSelectedLevel)?;
            (
                referenced.elevation,
                referenced.floor_thickness,
                referenced.height,
            )
        } else {
            (
                home.levels
                    .last()
                    .expect("an initial level was created for an empty home")
                    .elevation
                    + addition.new_wall_height
                    + addition.new_floor_thickness,
                addition.new_floor_thickness,
                addition.new_wall_height,
            )
        };
        let id = addition.id;
        insert_level(
            &mut home.levels,
            new_level(
                id.clone(),
                addition.name,
                elevation,
                floor_thickness,
                height,
            ),
        );
        home.selected_level_id = Some(id.clone());
        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(before, after, LEVEL_UNDO_ADD_KEY));
        Ok(id)
    }

    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &LevelModification,
    ) -> Result<bool, LevelControllerError> {
        validate_modification(modification)?;
        let selected_id = match home.selected_level_id.clone() {
            Some(id) if home.levels.iter().any(|level| level.id == id) => id,
            _ => return Ok(false),
        };
        let before = LevelState::capture(home);

        if let EditValue::Set(name) = &modification.name {
            selected_level_mut(home, &selected_id).name.clone_from(name);
        }
        if let EditValue::Set(viewable) = modification.viewable {
            selected_level_mut(home, &selected_id).viewable = viewable;
            let filtered = viewable_selection(home);
            home.set_selected_items(filtered);
        }
        if let EditValue::Set(elevation) = modification.elevation {
            let current = selected_level(home, &selected_id).elevation;
            if elevation != current {
                update_level_elevation(&mut home.levels, &selected_id, elevation);
            }
        }
        if let EditValue::Set(elevation_index) = modification.elevation_index {
            update_level_elevation_index(&mut home.levels, &selected_id, elevation_index);
        }
        if !home.environment.all_levels_visible {
            update_visible_through_selected(&mut home.levels, &selected_id);
        }
        if let EditValue::Set(floor_thickness) = modification.floor_thickness {
            selected_level_mut(home, &selected_id).floor_thickness = floor_thickness;
        }
        if let EditValue::Set(height) = modification.height {
            selected_level_mut(home, &selected_id).height = height;
        }

        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(before, after, LEVEL_UNDO_MODIFY_KEY));
        Ok(true)
    }

    /// Matches `PlanController.toggleSelectedLevelViewability`: unlike the dialog,
    /// this action doesn't filter the current item selection.
    pub fn toggle_selected_viewability(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<bool, LevelControllerError> {
        let selected_id = match home.selected_level_id.clone() {
            Some(id) if home.levels.iter().any(|level| level.id == id) => id,
            _ => return Ok(false),
        };
        let before = LevelState::capture(home);
        let level = selected_level_mut(home, &selected_id);
        level.viewable = !level.viewable;
        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(
            before,
            after,
            LEVEL_UNDO_VIEWABILITY_KEY,
        ));
        Ok(true)
    }

    pub fn make_selected_only_viewable(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<bool, LevelControllerError> {
        let selected_id = home
            .selected_level_id
            .clone()
            .filter(|id| home.levels.iter().any(|level| level.id == *id))
            .ok_or(LevelControllerError::NoSelectedLevel)?;
        let already_only = home
            .levels
            .iter()
            .filter(|level| level.viewable)
            .map(|level| &level.id)
            .eq(std::iter::once(&selected_id));
        if already_only {
            return Ok(false);
        }
        let before = LevelState::capture(home);
        for level in &mut home.levels {
            level.viewable = level.id == selected_id;
        }
        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(
            before,
            after,
            LEVEL_UNDO_VIEWABILITY_KEY,
        ));
        Ok(true)
    }

    pub fn make_all_levels_viewable(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> bool {
        if home.levels.iter().all(|level| level.viewable) {
            return false;
        }
        let before = LevelState::capture(home);
        for level in &mut home.levels {
            level.viewable = true;
        }
        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(
            before,
            after,
            LEVEL_UNDO_VIEWABILITY_KEY,
        ));
        true
    }

    pub fn delete_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
    ) -> Result<usize, LevelControllerError> {
        if home.levels.len() <= 1 {
            return Err(LevelControllerError::CannotDeleteOnlyLevel);
        }
        let selected_id = home
            .selected_level_id
            .clone()
            .filter(|id| home.levels.iter().any(|level| level.id == *id))
            .ok_or(LevelControllerError::NoSelectedLevel)?;
        let before = LevelState::capture(home);
        let deleted_count = delete_level_contents(home, &selected_id);
        let deleted_index = home
            .levels
            .iter()
            .position(|level| level.id == selected_id)
            .expect("selected level was validated");
        let next_selected = if deleted_index >= 1 {
            home.levels[deleted_index - 1].id.clone()
        } else {
            home.levels[deleted_index + 1].id.clone()
        };
        home.selected_level_id = Some(next_selected);
        remove_printed_level(home.print.as_mut(), &selected_id);
        home.levels.remove(deleted_index);

        if home.levels.len() == 1 {
            home.levels[0].elevation = 0.0;
            home.levels[0].viewable = true;
        }
        home.modified = true;
        let after = LevelState::capture(home);
        history.post_edit(LevelStateEdit::new(before, after, LEVEL_UNDO_DELETE_KEY));
        Ok(deleted_count)
    }
}

pub type LevelEditController = LevelController;

fn validate_addition(home: &Home, addition: &LevelAddition) -> Result<(), LevelControllerError> {
    if home.levels.iter().any(|level| level.id == addition.id) {
        return Err(LevelControllerError::DuplicateLevelId(addition.id.clone()));
    }
    if home.levels.is_empty() && addition.initial_level_id == addition.id {
        return Err(LevelControllerError::InitialLevelIdConflict(
            addition.initial_level_id.clone(),
        ));
    }
    validate_dimensions(addition.new_floor_thickness, addition.new_wall_height)
}

fn validate_modification(modification: &LevelModification) -> Result<(), LevelControllerError> {
    if matches!(modification.elevation, EditValue::Set(value) if !value.is_finite()) {
        return Err(LevelControllerError::InvalidElevation);
    }
    if matches!(modification.elevation_index, EditValue::Set(value) if value < 0) {
        return Err(LevelControllerError::InvalidElevationIndex);
    }
    if matches!(modification.floor_thickness, EditValue::Set(value)
        if !value.is_finite() || value < 0.0)
    {
        return Err(LevelControllerError::InvalidFloorThickness);
    }
    if matches!(modification.height, EditValue::Set(value)
        if !value.is_finite() || value <= 0.0)
    {
        return Err(LevelControllerError::InvalidHeight);
    }
    Ok(())
}

fn validate_dimensions(floor_thickness: f32, height: f32) -> Result<(), LevelControllerError> {
    if !floor_thickness.is_finite() || floor_thickness < 0.0 {
        return Err(LevelControllerError::InvalidFloorThickness);
    }
    if !height.is_finite() || height <= 0.0 {
        return Err(LevelControllerError::InvalidHeight);
    }
    Ok(())
}

fn new_level(
    id: ObjectId,
    name: String,
    elevation: f32,
    floor_thickness: f32,
    height: f32,
) -> Level {
    Level {
        id,
        properties: Default::default(),
        name,
        elevation,
        floor_thickness,
        height,
        elevation_index: -1,
        background_image: None,
        visible: true,
        viewable: true,
    }
}

fn insert_level(levels: &mut Vec<Level>, mut level: Level) {
    if level.elevation_index < 0 {
        level.elevation_index = levels
            .iter()
            .take_while(|existing| existing.elevation <= level.elevation)
            .filter(|existing| existing.elevation == level.elevation)
            .map(|existing| existing.elevation_index + 1)
            .last()
            .unwrap_or(0);
    }
    let index = levels
        .binary_search_by(|existing| compare_levels(existing, &level))
        .unwrap_or_else(|index| index);
    levels.insert(index, level);
}

fn compare_levels(left: &Level, right: &Level) -> Ordering {
    left.elevation
        .total_cmp(&right.elevation)
        .then(left.elevation_index.cmp(&right.elevation_index))
}

fn selected_level<'a>(home: &'a Home, id: &ObjectId) -> &'a Level {
    home.levels
        .iter()
        .find(|level| level.id == *id)
        .expect("selected level was validated")
}

fn selected_level_mut<'a>(home: &'a mut Home, id: &ObjectId) -> &'a mut Level {
    home.levels
        .iter_mut()
        .find(|level| level.id == *id)
        .expect("selected level was validated")
}

fn update_level_elevation(levels: &mut [Level], id: &ObjectId, elevation: f32) {
    let level_index = levels
        .iter()
        .position(|level| level.id == *id)
        .expect("selected level was validated");
    let old_elevation = levels[level_index].elevation;
    let mut new_elevation_index = 0;
    for (index, level) in levels.iter_mut().enumerate() {
        if level.id == *id {
            continue;
        }
        if level.elevation == elevation {
            new_elevation_index = level.elevation_index + 1;
        } else if index > level_index && level.elevation == old_elevation {
            level.elevation_index -= 1;
        }
    }
    let level = levels
        .iter_mut()
        .find(|level| level.id == *id)
        .expect("selected level was validated");
    level.elevation = elevation;
    level.elevation_index = new_elevation_index;
    levels.sort_by(compare_levels);
}

fn update_level_elevation_index(levels: &mut [Level], id: &ObjectId, elevation_index: i32) {
    let (elevation, old_index) = levels
        .iter()
        .find(|level| level.id == *id)
        .map(|level| (level.elevation, level.elevation_index))
        .expect("selected level was validated");
    let direction = (elevation_index - old_index).signum();
    if direction != 0 {
        for level in levels.iter_mut() {
            if level.id != *id
                && level.elevation == elevation
                && (level.elevation_index - old_index).signum() == direction
                && (level.elevation_index - elevation_index).signum() != direction
            {
                level.elevation_index -= direction;
            } else if level.elevation > elevation {
                break;
            }
        }
    }
    levels
        .iter_mut()
        .find(|level| level.id == *id)
        .expect("selected level was validated")
        .elevation_index = elevation_index;
    levels.sort_by(compare_levels);
}

fn update_visible_through_selected(levels: &mut [Level], selected_id: &ObjectId) {
    let mut visible = true;
    for level in levels {
        level.visible = visible;
        if level.id == *selected_id {
            visible = false;
        }
    }
}

fn move_all_items_to_level(home: &mut Home, level_id: Option<ObjectId>) {
    for piece in &mut home.furniture {
        set_piece_level_recursive(piece, &level_id);
    }
    for wall in &mut home.walls {
        wall.level_id.clone_from(&level_id);
    }
    for room in &mut home.rooms {
        room.level_id.clone_from(&level_id);
    }
    for polyline in &mut home.polylines {
        polyline.level_id.clone_from(&level_id);
    }
    for dimension_line in &mut home.dimension_lines {
        dimension_line.level_id.clone_from(&level_id);
    }
    for label in &mut home.labels {
        label.level_id.clone_from(&level_id);
    }
}

fn set_piece_level_recursive(piece: &mut HomePieceOfFurniture, level_id: &Option<ObjectId>) {
    piece.level_id.clone_from(level_id);
    for child in &mut piece.children {
        set_piece_level_recursive(child, level_id);
    }
}

fn viewable_selection(home: &Home) -> Vec<ObjectId> {
    home.selected_item_ids()
        .iter()
        .filter(|id| {
            item_level_id(home, id).is_none_or(|level_id| {
                home.levels
                    .iter()
                    .find(|level| level.id == *level_id)
                    .is_some_and(|level| level.viewable)
            })
        })
        .cloned()
        .collect()
}

fn item_level_id<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a ObjectId> {
    find_furniture_level(&home.furniture, id)
        .or_else(|| {
            home.walls
                .iter()
                .find(|item| item.id == *id)
                .and_then(|item| item.level_id.as_ref())
        })
        .or_else(|| {
            home.rooms
                .iter()
                .find(|item| item.id == *id)
                .and_then(|item| item.level_id.as_ref())
        })
        .or_else(|| {
            home.polylines
                .iter()
                .find(|item| item.id == *id)
                .and_then(|item| item.level_id.as_ref())
        })
        .or_else(|| {
            home.dimension_lines
                .iter()
                .find(|item| item.id == *id)
                .and_then(|item| item.level_id.as_ref())
        })
        .or_else(|| {
            home.labels
                .iter()
                .find(|item| item.id == *id)
                .and_then(|item| item.level_id.as_ref())
        })
}

fn find_furniture_level<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a ObjectId> {
    for piece in furniture {
        if piece.id == *id {
            return piece.level_id.as_ref();
        }
        if let Some(level) = find_furniture_level(&piece.children, id) {
            return Some(level);
        }
    }
    None
}

fn delete_level_contents(home: &mut Home, level_id: &ObjectId) -> usize {
    let mut deleted_ids = HashSet::new();
    let mut deleted_other_base_plan_item = false;
    home.furniture.retain(|piece| {
        let deleted = piece.level_id.as_ref() == Some(level_id);
        if deleted {
            deleted_ids.insert(piece.id.clone());
        }
        !deleted
    });
    home.walls.retain(|item| {
        let deleted = item.level_id.as_ref() == Some(level_id);
        if deleted {
            deleted_ids.insert(item.id.clone());
            deleted_other_base_plan_item = true;
        }
        !deleted
    });
    for wall in &mut home.walls {
        if wall
            .wall_at_start_id
            .as_ref()
            .is_some_and(|id| deleted_ids.contains(id))
        {
            wall.wall_at_start_id = None;
        }
        if wall
            .wall_at_end_id
            .as_ref()
            .is_some_and(|id| deleted_ids.contains(id))
        {
            wall.wall_at_end_id = None;
        }
    }
    retain_level_items(
        &mut home.rooms,
        level_id,
        &mut deleted_ids,
        &mut deleted_other_base_plan_item,
        |item| (&item.id, item.level_id.as_ref()),
    );
    // Java's level deletion omits polylines from its explicit base-plan deletion
    // batch, but `Home.deleteLevel` still removes them.
    home.polylines.retain(|item| {
        let deleted = item.level_id.as_ref() == Some(level_id);
        if deleted {
            deleted_ids.insert(item.id.clone());
        }
        !deleted
    });
    retain_level_items(
        &mut home.dimension_lines,
        level_id,
        &mut deleted_ids,
        &mut deleted_other_base_plan_item,
        |item| (&item.id, item.level_id.as_ref()),
    );
    retain_level_items(
        &mut home.labels,
        level_id,
        &mut deleted_ids,
        &mut deleted_other_base_plan_item,
        |item| (&item.id, item.level_id.as_ref()),
    );
    if deleted_other_base_plan_item {
        home.base_plan_locked = false;
    }
    home.all_levels_selection = false;
    home.set_selected_items(
        home.selected_item_ids()
            .iter()
            .filter(|id| !deleted_ids.contains(*id))
            .cloned()
            .collect(),
    );
    deleted_ids.len()
}

fn retain_level_items<T>(
    items: &mut Vec<T>,
    level_id: &ObjectId,
    deleted_ids: &mut HashSet<ObjectId>,
    deleted_base_plan_item: &mut bool,
    fields: impl Fn(&T) -> (&ObjectId, Option<&ObjectId>),
) {
    items.retain(|item| {
        let (id, item_level) = fields(item);
        let deleted = item_level == Some(level_id);
        if deleted {
            deleted_ids.insert(id.clone());
            *deleted_base_plan_item = true;
        }
        !deleted
    });
}

fn remove_printed_level(print: Option<&mut HomePrint>, level_id: &ObjectId) {
    if let Some(Some(ids)) = print.map(|print| print.printed_level_ids.as_mut()) {
        ids.retain(|id| id != level_id);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LevelState {
    levels: Vec<Level>,
    selected_level_id: Option<ObjectId>,
    furniture: Vec<HomePieceOfFurniture>,
    walls: Vec<Wall>,
    rooms: Vec<Room>,
    polylines: Vec<Polyline>,
    dimension_lines: Vec<DimensionLine>,
    labels: Vec<Label>,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
    background_image: Option<BackgroundImage>,
    print: Option<HomePrint>,
}

impl LevelState {
    fn capture(home: &Home) -> Self {
        Self {
            levels: home.levels.clone(),
            selected_level_id: home.selected_level_id.clone(),
            furniture: home.furniture.clone(),
            walls: home.walls.clone(),
            rooms: home.rooms.clone(),
            polylines: home.polylines.clone(),
            dimension_lines: home.dimension_lines.clone(),
            labels: home.labels.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
            background_image: home.background_image.clone(),
            print: home.print.clone(),
        }
    }

    fn apply(&self, home: &mut Home) {
        home.levels.clone_from(&self.levels);
        home.selected_level_id.clone_from(&self.selected_level_id);
        home.furniture.clone_from(&self.furniture);
        home.walls.clone_from(&self.walls);
        home.rooms.clone_from(&self.rooms);
        home.polylines.clone_from(&self.polylines);
        home.dimension_lines.clone_from(&self.dimension_lines);
        home.labels.clone_from(&self.labels);
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.background_image.clone_from(&self.background_image);
        home.print.clone_from(&self.print);
        home.set_selected_items(self.selection.clone());
        home.modified = true;
    }
}

struct LevelStateEdit {
    before: LevelState,
    after: LevelState,
    key: &'static str,
}

impl LevelStateEdit {
    fn new(before: LevelState, after: LevelState, key: &'static str) -> Self {
        Self { before, after, key }
    }
}

impl ContextEdit<Home> for LevelStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::PaperOrientation;
    use sh3d_io::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::BufReader;
    use std::path::{Path, PathBuf};

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn official_multilevel_home() -> Home {
        read_home_xml(BufReader::new(
            File::open(repository_root().join(
                "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml",
            ))
            .unwrap(),
        ))
        .unwrap()
        .home
    }

    fn official_level_free_home() -> Home {
        read_home_xml(BufReader::new(
            File::open(repository_root().join(
                "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
            ))
            .unwrap(),
        ))
        .unwrap()
        .home
    }

    fn addition(id: &str, same_elevation: bool) -> LevelAddition {
        LevelAddition {
            id: id.into(),
            name: "New level".into(),
            same_elevation,
            initial_level_id: "initial-level".into(),
            initial_level_name: "Level 0".into(),
            new_floor_thickness: 12.0,
            new_wall_height: 250.0,
        }
    }

    fn first_item_at(home: &Home, level_id: &ObjectId) -> ObjectId {
        home.furniture
            .iter()
            .find(|item| item.level_id.as_ref() == Some(level_id))
            .map(|item| item.id.clone())
            .or_else(|| {
                home.walls
                    .iter()
                    .find(|item| item.level_id.as_ref() == Some(level_id))
                    .map(|item| item.id.clone())
            })
            .expect("official example has an item at each occupied level")
    }

    #[test]
    fn same_elevation_add_copies_selected_height_and_floor_thickness() {
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        LevelController::add(&mut home, &mut history, addition("first", false)).unwrap();
        let selected = home.levels.last_mut().unwrap();
        selected.height = 315.0;
        selected.floor_thickness = 24.0;
        LevelController::add(&mut home, &mut history, addition("same", true)).unwrap();
        let added = home.levels.iter().find(|level| level.id == "same").unwrap();
        assert_eq!(added.height, 315.0);
        assert_eq!(added.floor_thickness, 24.0);
    }

    #[test]
    fn official_multilevel_add_above_and_same_elevation_follow_java_order() {
        let mut home = official_multilevel_home();
        let selected = home.levels[1].id.clone();
        home.selected_level_id = Some(selected.clone());
        let selected_item = first_item_at(&home, &selected);
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![home.compass.id.clone(), selected_item]);
        let before = LevelState::capture(&home);
        let mut history = ContextUndoHistory::new();

        let new_id =
            LevelController::add(&mut home, &mut history, addition("level-above", false)).unwrap();
        assert_eq!(new_id, ObjectId::from("level-above"));
        assert_eq!(home.levels.last().unwrap().id, new_id);
        assert_eq!(home.levels.last().unwrap().elevation, 636.0);
        assert_eq!(home.levels.last().unwrap().elevation_index, 0);
        assert_eq!(home.selected_level_id.as_ref(), Some(&new_id));
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        assert_eq!(history.undo_presentation_key(), Some(LEVEL_UNDO_ADD_KEY));
        let after = LevelState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), after);

        let mut same_history = ContextUndoHistory::new();
        home.selected_level_id = Some(selected.clone());
        LevelController::add(
            &mut home,
            &mut same_history,
            addition("same-elevation", true),
        )
        .unwrap();
        let same = home
            .levels
            .iter()
            .find(|level| level.id == "same-elevation")
            .unwrap();
        assert_eq!(same.elevation, 112.0);
        assert_eq!(same.elevation_index, 1);
        let same_position = home
            .levels
            .iter()
            .position(|level| level.id == "same-elevation")
            .unwrap();
        let selected_position = home
            .levels
            .iter()
            .position(|level| level.id == selected)
            .unwrap();
        assert_eq!(same_position, selected_position + 1);
    }

    #[test]
    fn level_free_official_fixture_gets_level_zero_item_and_background_migration() {
        let mut home = official_level_free_home();
        assert!(home.levels.is_empty());
        let old_item_ids = home
            .furniture
            .iter()
            .map(|item| item.id.clone())
            .chain(home.walls.iter().map(|item| item.id.clone()))
            .chain(home.rooms.iter().map(|item| item.id.clone()))
            .chain(home.polylines.iter().map(|item| item.id.clone()))
            .chain(home.dimension_lines.iter().map(|item| item.id.clone()))
            .chain(home.labels.iter().map(|item| item.id.clone()))
            .collect::<Vec<_>>();
        let before = LevelState::capture(&home);
        let mut history = ContextUndoHistory::new();
        LevelController::add(&mut home, &mut history, addition("level-one", false)).unwrap();

        assert_eq!(home.levels.len(), 2);
        assert_eq!(home.levels[0].id, "initial-level");
        assert_eq!(home.levels[1].id, "level-one");
        assert_eq!(home.selected_level_id, Some("level-one".into()));
        for id in old_item_ids {
            assert_eq!(
                item_level_id(&home, &id),
                Some(&ObjectId::from("initial-level"))
            );
        }
        assert!(home.background_image.is_none());
        assert_eq!(home.levels[0].background_image, before.background_image);

        history.undo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(home.levels.len(), 2);
    }

    #[test]
    fn modification_renumbers_sorts_filters_selection_and_updates_visibility() {
        let mut home = official_multilevel_home();
        let selected_id = home.levels[1].id.clone();
        let target_item = first_item_at(&home, &selected_id);
        let other_id = home.levels[0].id.clone();
        let other_item = first_item_at(&home, &other_id);
        home.selected_level_id = Some(selected_id.clone());
        home.environment.all_levels_visible = false;
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![
            target_item.clone(),
            home.compass.id.clone(),
            other_item.clone(),
        ]);
        let before = LevelState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert!(
            LevelController::modify_selected(
                &mut home,
                &mut history,
                &LevelModification {
                    name: EditValue::Set("Moved floor".into()),
                    viewable: EditValue::Set(false),
                    elevation: EditValue::Set(374.0),
                    elevation_index: EditValue::Set(0),
                    floor_thickness: EditValue::Set(18.0),
                    height: EditValue::Set(275.0),
                },
            )
            .unwrap()
        );
        let selected = selected_level(&home, &selected_id);
        assert_eq!(selected.name, "Moved floor");
        assert!(!selected.viewable);
        assert_eq!(selected.elevation, 374.0);
        assert_eq!(selected.elevation_index, 0);
        assert_eq!(selected.floor_thickness, 18.0);
        assert_eq!(selected.height, 275.0);
        let peer = home
            .levels
            .iter()
            .find(|level| level.id != selected_id && level.elevation == 374.0)
            .unwrap();
        assert_eq!(peer.elevation_index, 1);
        assert_eq!(home.levels[1].id, selected_id);
        assert!(home.levels[0].visible);
        assert!(home.levels[1].visible);
        assert!(!home.levels[2].visible);
        assert_eq!(
            home.selected_item_ids(),
            &[home.compass.id.clone(), other_item]
        );
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        assert_eq!(history.undo_presentation_key(), Some(LEVEL_UNDO_MODIFY_KEY));
        let after = LevelState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), after);
    }

    #[test]
    fn viewability_actions_use_the_plan_controller_key_without_filtering_selection() {
        let mut home = official_multilevel_home();
        let selected_id = home.levels[1].id.clone();
        home.selected_level_id = Some(selected_id.clone());
        let item = first_item_at(&home, &selected_id);
        home.set_selected_items(vec![item.clone()]);
        let mut history = ContextUndoHistory::new();
        assert!(LevelController::toggle_selected_viewability(&mut home, &mut history).unwrap());
        assert!(!selected_level(&home, &selected_id).viewable);
        assert_eq!(home.selected_item_ids(), &[item]);
        assert_eq!(
            history.undo_presentation_key(),
            Some(LEVEL_UNDO_VIEWABILITY_KEY)
        );
        history.undo(&mut home).unwrap();
        assert!(selected_level(&home, &selected_id).viewable);

        home.levels[0].viewable = true;
        home.levels[1].viewable = false;
        home.levels[2].viewable = true;
        let mut only_history = ContextUndoHistory::new();
        assert!(
            LevelController::make_selected_only_viewable(&mut home, &mut only_history).unwrap()
        );
        assert!(
            home.levels
                .iter()
                .all(|level| level.viewable == (level.id == selected_id))
        );
        let mut all_history = ContextUndoHistory::new();
        assert!(LevelController::make_all_levels_viewable(
            &mut home,
            &mut all_history
        ));
        assert!(home.levels.iter().all(|level| level.viewable));
    }

    #[test]
    fn delete_removes_every_owned_item_reassigns_selected_level_and_restores_snapshot() {
        let mut home = official_multilevel_home();
        let selected_id = home.levels[1].id.clone();
        let previous_id = home.levels[0].id.clone();
        home.selected_level_id = Some(selected_id.clone());
        let deleted_ids = home
            .furniture
            .iter()
            .filter(|item| item.level_id.as_ref() == Some(&selected_id))
            .map(|item| item.id.clone())
            .chain(
                home.walls
                    .iter()
                    .filter(|item| item.level_id.as_ref() == Some(&selected_id))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.rooms
                    .iter()
                    .filter(|item| item.level_id.as_ref() == Some(&selected_id))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.polylines
                    .iter()
                    .filter(|item| item.level_id.as_ref() == Some(&selected_id))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.dimension_lines
                    .iter()
                    .filter(|item| item.level_id.as_ref() == Some(&selected_id))
                    .map(|item| item.id.clone()),
            )
            .chain(
                home.labels
                    .iter()
                    .filter(|item| item.level_id.as_ref() == Some(&selected_id))
                    .map(|item| item.id.clone()),
            )
            .collect::<Vec<_>>();
        assert!(!deleted_ids.is_empty());
        home.print = Some(HomePrint {
            paper_orientation: PaperOrientation::Portrait,
            paper_width: 595.0,
            paper_height: 842.0,
            paper_top_margin: 18.0,
            paper_left_margin: 18.0,
            paper_bottom_margin: 18.0,
            paper_right_margin: 18.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: Some(home.levels.iter().map(|level| level.id.clone()).collect()),
            view_3d_printed: true,
            plan_scale: None,
            header_format: None,
            footer_format: None,
        });
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(
            deleted_ids
                .first()
                .cloned()
                .into_iter()
                .chain(std::iter::once(home.compass.id.clone()))
                .collect(),
        );
        let before = LevelState::capture(&home);
        let mut history = ContextUndoHistory::new();

        let deleted_count = LevelController::delete_selected(&mut home, &mut history).unwrap();
        assert_eq!(deleted_count, deleted_ids.len());
        assert_eq!(home.levels.len(), 2);
        assert_eq!(home.selected_level_id, Some(previous_id));
        assert!(home.levels.iter().all(|level| level.id != selected_id));
        assert!(
            deleted_ids
                .iter()
                .all(|id| item_level_id(&home, id).is_none())
        );
        assert_eq!(home.selected_item_ids(), &[home.compass.id.clone()]);
        assert!(!home.all_levels_selection);
        assert!(!home.base_plan_locked);
        assert!(
            !home
                .print
                .as_ref()
                .unwrap()
                .printed_level_ids
                .as_ref()
                .unwrap()
                .contains(&selected_id)
        );
        assert_eq!(history.undo_presentation_key(), Some(LEVEL_UNDO_DELETE_KEY));
        let after = LevelState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(LevelState::capture(&home), after);
    }

    #[test]
    fn deleting_to_one_level_normalizes_elevation_and_viewability() {
        let mut home = official_multilevel_home();
        home.levels.truncate(2);
        let deleted_id = home.levels[0].id.clone();
        let remaining_id = home.levels[1].id.clone();
        home.selected_level_id = Some(deleted_id);
        home.levels[1].elevation = 200.0;
        home.levels[1].viewable = false;
        let mut history = ContextUndoHistory::new();
        LevelController::delete_selected(&mut home, &mut history).unwrap();
        assert_eq!(home.levels.len(), 1);
        assert_eq!(home.levels[0].id, remaining_id);
        assert_eq!(home.levels[0].elevation, 0.0);
        assert!(home.levels[0].viewable);
    }

    #[test]
    fn source_keys_and_ordering_reassignment_policies_are_pinned() {
        let level_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/LevelController.java",
        ))
        .unwrap();
        let level_source = String::from_utf8_lossy(&level_source);
        for fragment in [
            "\"undoModifyLevelName\"",
            "updateLevelElevation(level, elevation, home.getLevels())",
            "updateLevelElevationIndex(level, elevationIndex, home.getLevels())",
            "home.setSelectedItems(getViewableSublist(selectedItems))",
            "homeLevel.setVisible(visible)",
            "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
        ] {
            assert!(level_source.contains(fragment), "missing {fragment}");
        }
        let plan_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/PlanController.java",
        ))
        .unwrap();
        let plan_source = String::from_utf8_lossy(&plan_source);
        for fragment in [
            "\"undoAddLevel\"",
            "moveHomeItemsToLevel(level0)",
            "this.home.setBackgroundImage(null)",
            "\"undoModifyLevelViewabilityName\"",
            "\"undoDeleteSelectedLevel\"",
            "this.home.deleteLevel(oldSelectedLevel)",
            "remainingLevel.setElevation(0)",
        ] {
            assert!(plan_source.contains(fragment), "missing {fragment}");
        }
        let home_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/model/Home.java",
        ))
        .unwrap();
        let home_source = String::from_utf8_lossy(&home_source);
        for fragment in [
            "setSelectedLevel(this.levels.get(index >= 1 ? index - 1 : index + 1))",
            "printedLevels.remove(level)",
            "this.levels.remove(index)",
        ] {
            assert!(home_source.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn real_project_level_edits_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before_metadata = std::fs::metadata(path).unwrap();
        let mut result = read_home(File::open(path).unwrap()).unwrap();
        if let Some(level) = result.home.levels.first() {
            let id = level.id.clone();
            let name = level.name.clone();
            result.home.selected_level_id = Some(id);
            let mut history = ContextUndoHistory::new();
            LevelController::modify_selected(
                &mut result.home,
                &mut history,
                &LevelModification {
                    name: EditValue::Set(name),
                    ..LevelModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }
        let original = LevelState::capture(&result.home);
        let mut add_history = ContextUndoHistory::new();
        LevelController::add(
            &mut result.home,
            &mut add_history,
            LevelAddition {
                id: "real-memory-only-level".into(),
                name: "Temporary".into(),
                same_elevation: false,
                initial_level_id: "real-memory-level-zero".into(),
                initial_level_name: "Level 0".into(),
                new_floor_thickness: 12.0,
                new_wall_height: 250.0,
            },
        )
        .unwrap();
        add_history.undo(&mut result.home).unwrap();
        assert_eq!(LevelState::capture(&result.home), original);

        if result.home.levels.len() > 1 {
            result.home.selected_level_id = Some(result.home.levels[0].id.clone());
            let before_delete = LevelState::capture(&result.home);
            let mut delete_history = ContextUndoHistory::new();
            LevelController::delete_selected(&mut result.home, &mut delete_history).unwrap();
            delete_history.undo(&mut result.home).unwrap();
            assert_eq!(LevelState::capture(&result.home), before_delete);
        }
        let after_metadata = std::fs::metadata(path).unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(
            before_metadata.modified().ok(),
            after_metadata.modified().ok()
        );
    }
}
