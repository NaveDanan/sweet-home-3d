//! Source-derived wall and room property edits over represented core fields.

use crate::home_furniture_controller::EditValue;
use glam::Vec2;
use sh3d_core::{Baseboard, Home, HomeTexture, ObjectId, Room, TextStyle, Wall};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::error::Error;
use std::fmt;

pub const WALL_UNDO_MODIFY_KEY: &str = "WallController.undoModifyWallsName";
pub const ROOM_UNDO_MODIFY_KEY: &str = "RoomController.undoModifyRoomsName";

#[derive(Debug, Clone, PartialEq)]
pub enum SurfacePaint {
    Default,
    Colored(Option<u32>),
    Textured(HomeTexture),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WallModification {
    pub x_start: EditValue<f32>,
    pub y_start: EditValue<f32>,
    pub x_end: EditValue<f32>,
    pub y_end: EditValue<f32>,
    pub thickness: EditValue<f32>,
    pub height: EditValue<Option<f32>>,
    pub height_at_end: EditValue<Option<f32>>,
    /// Radians, matching `Wall.arc_extent` in the core model.
    pub arc_extent: EditValue<Option<f32>>,
    pub left_side_paint: EditValue<SurfacePaint>,
    pub left_side_shininess: EditValue<f32>,
    pub left_side_baseboard: EditValue<Option<Baseboard>>,
    pub right_side_paint: EditValue<SurfacePaint>,
    pub right_side_shininess: EditValue<f32>,
    pub right_side_baseboard: EditValue<Option<Baseboard>>,
    pub symmetric: EditValue<bool>,
    pub pattern: EditValue<Option<String>>,
    pub top_color: EditValue<Option<u32>>,
    pub level_id: EditValue<Option<ObjectId>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoomModification {
    pub name: EditValue<Option<String>>,
    pub points: EditValue<Vec<Vec2>>,
    pub name_x_offset: EditValue<f32>,
    pub name_y_offset: EditValue<f32>,
    pub name_style: EditValue<Option<TextStyle>>,
    pub name_angle: EditValue<f32>,
    pub area_visible: EditValue<bool>,
    pub area_x_offset: EditValue<f32>,
    pub area_y_offset: EditValue<f32>,
    pub area_style: EditValue<Option<TextStyle>>,
    pub area_angle: EditValue<f32>,
    pub floor_visible: EditValue<bool>,
    pub floor_paint: EditValue<SurfacePaint>,
    pub floor_shininess: EditValue<f32>,
    pub ceiling_visible: EditValue<bool>,
    pub ceiling_paint: EditValue<SurfacePaint>,
    pub ceiling_shininess: EditValue<f32>,
    pub ceiling_flat: EditValue<bool>,
    pub level_id: EditValue<Option<ObjectId>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceEditControllerError {
    UnknownLevel(ObjectId),
    InvalidThickness,
    InvalidBaseboard,
    InvalidRoomPoints,
}

impl fmt::Display for SurfaceEditControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownLevel(id) => write!(formatter, "level {id} doesn't exist"),
            Self::InvalidThickness => formatter.write_str("wall thickness must be positive"),
            Self::InvalidBaseboard => {
                formatter.write_str("baseboard thickness and height must be positive")
            }
            Self::InvalidRoomPoints => {
                formatter.write_str("a room requires at least three finite points")
            }
        }
    }
}

impl Error for SurfaceEditControllerError {}

pub struct WallController;

impl WallController {
    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &WallModification,
    ) -> Result<usize, SurfaceEditControllerError> {
        validate_wall_modification(home, modification)?;
        let selected = home
            .selected_item_ids()
            .iter()
            .filter(|id| home.walls.iter().any(|wall| wall.id == **id))
            .cloned()
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Ok(0);
        }

        let before = WallState::capture(home);
        let mut walls = home.walls.clone();
        for id in &selected {
            apply_wall_modification(&mut walls, id, modification);
        }
        home.walls = walls;
        home.modified = true;
        let after = WallState::capture(home);
        history.post_edit(WallStateEdit { before, after });
        Ok(selected.len())
    }
}

pub type WallEditController = WallController;

pub struct RoomController;

impl RoomController {
    pub fn modify_selected(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &RoomModification,
    ) -> Result<usize, SurfaceEditControllerError> {
        validate_room_modification(home, modification)?;
        let selected = home
            .selected_item_ids()
            .iter()
            .filter(|id| home.rooms.iter().any(|room| room.id == **id))
            .cloned()
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Ok(0);
        }

        let before = RoomState::capture(home);
        let mut rooms = home.rooms.clone();
        for id in &selected {
            let room = rooms
                .iter_mut()
                .find(|room| room.id == *id)
                .expect("selected room came from the same collection");
            apply_room_modification(room, modification);
        }
        home.rooms = rooms;
        home.modified = true;
        let after = RoomState::capture(home);
        history.post_edit(RoomStateEdit { before, after });
        Ok(selected.len())
    }
}

pub type RoomEditController = RoomController;

fn validate_wall_modification(
    home: &Home,
    modification: &WallModification,
) -> Result<(), SurfaceEditControllerError> {
    if matches!(modification.thickness, EditValue::Set(value) if !value.is_finite() || value <= 0.0)
    {
        return Err(SurfaceEditControllerError::InvalidThickness);
    }
    for baseboard in [
        &modification.left_side_baseboard,
        &modification.right_side_baseboard,
    ] {
        if matches!(baseboard, EditValue::Set(Some(baseboard))
            if !baseboard.thickness.is_finite()
                || baseboard.thickness <= 0.0
                || !baseboard.height.is_finite()
                || baseboard.height <= 0.0)
        {
            return Err(SurfaceEditControllerError::InvalidBaseboard);
        }
    }
    validate_level(home, &modification.level_id)
}

fn validate_room_modification(
    home: &Home,
    modification: &RoomModification,
) -> Result<(), SurfaceEditControllerError> {
    if let EditValue::Set(points) = &modification.points
        && (points.len() < 3
            || points
                .iter()
                .any(|point| !point.x.is_finite() || !point.y.is_finite()))
    {
        return Err(SurfaceEditControllerError::InvalidRoomPoints);
    }
    validate_level(home, &modification.level_id)
}

fn validate_level(
    home: &Home,
    level: &EditValue<Option<ObjectId>>,
) -> Result<(), SurfaceEditControllerError> {
    if let EditValue::Set(Some(id)) = level
        && !home.levels.iter().any(|level| level.id == *id)
    {
        return Err(SurfaceEditControllerError::UnknownLevel(id.clone()));
    }
    Ok(())
}

fn apply_wall_modification(walls: &mut [Wall], id: &ObjectId, edit: &WallModification) {
    if let EditValue::Set(value) = edit.x_start {
        set_wall_coordinate(walls, id, WallPoint::Start, Coordinate::X, value);
    }
    if let EditValue::Set(value) = edit.y_start {
        set_wall_coordinate(walls, id, WallPoint::Start, Coordinate::Y, value);
    }
    if let EditValue::Set(value) = edit.x_end {
        set_wall_coordinate(walls, id, WallPoint::End, Coordinate::X, value);
    }
    if let EditValue::Set(value) = edit.y_end {
        set_wall_coordinate(walls, id, WallPoint::End, Coordinate::Y, value);
    }
    let wall = walls
        .iter_mut()
        .find(|wall| wall.id == *id)
        .expect("selected wall came from the same collection");
    if let EditValue::Set(paint) = &edit.left_side_paint {
        set_surface_paint(
            &mut wall.left_side_color,
            &mut wall.left_side_texture,
            paint,
        );
    }
    if let EditValue::Set(shininess) = edit.left_side_shininess {
        wall.left_side_shininess = shininess;
    }
    if let EditValue::Set(baseboard) = &edit.left_side_baseboard {
        wall.left_side_baseboard = baseboard.clone();
    }
    if let EditValue::Set(paint) = &edit.right_side_paint {
        set_surface_paint(
            &mut wall.right_side_color,
            &mut wall.right_side_texture,
            paint,
        );
    }
    if let EditValue::Set(shininess) = edit.right_side_shininess {
        wall.right_side_shininess = shininess;
    }
    if let EditValue::Set(baseboard) = &edit.right_side_baseboard {
        wall.right_side_baseboard = baseboard.clone();
    }
    if let EditValue::Set(pattern) = &edit.pattern {
        wall.pattern.clone_from(pattern);
    }
    if let EditValue::Set(top_color) = edit.top_color {
        wall.top_color = top_color;
    }
    if let EditValue::Set(height) = edit.height {
        wall.height = height;
    }
    if let EditValue::Set(height_at_end) = edit.height_at_end {
        wall.height_at_end = match (wall.height, height_at_end) {
            (Some(height), Some(end)) if height == end => None,
            (_, value) => value,
        };
    }
    if let EditValue::Set(thickness) = edit.thickness {
        wall.thickness = thickness;
    }
    if let EditValue::Set(arc_extent) = edit.arc_extent {
        wall.arc_extent = arc_extent.filter(|extent| *extent != 0.0);
    }
    if let EditValue::Set(symmetric) = edit.symmetric {
        wall.symmetric = symmetric;
    }
    if let EditValue::Set(level_id) = &edit.level_id {
        wall.level_id.clone_from(level_id);
    }
}

fn set_surface_paint(
    color: &mut Option<u32>,
    texture: &mut Option<HomeTexture>,
    paint: &SurfacePaint,
) {
    match paint {
        SurfacePaint::Default => {
            *color = None;
            *texture = None;
        }
        SurfacePaint::Colored(value) => {
            *color = *value;
            *texture = None;
        }
        SurfacePaint::Textured(value) => {
            *color = None;
            *texture = Some(value.clone());
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum WallPoint {
    Start,
    End,
}

#[derive(Debug, Clone, Copy)]
enum Coordinate {
    X,
    Y,
}

fn set_wall_coordinate(
    walls: &mut [Wall],
    id: &ObjectId,
    point: WallPoint,
    coordinate: Coordinate,
    value: f32,
) {
    let index = walls
        .iter()
        .position(|wall| wall.id == *id)
        .expect("selected wall came from the same collection");
    let neighbor_id = match point {
        WallPoint::Start => walls[index].wall_at_start_id.clone(),
        WallPoint::End => walls[index].wall_at_end_id.clone(),
    };
    set_coordinate(&mut walls[index], point, coordinate, value);
    let Some(neighbor_id) = neighbor_id else {
        return;
    };
    let Some(neighbor) = walls.iter_mut().find(|wall| wall.id == neighbor_id) else {
        return;
    };
    let reciprocal_point = if neighbor.wall_at_start_id.as_ref() == Some(id) {
        Some(WallPoint::Start)
    } else if neighbor.wall_at_end_id.as_ref() == Some(id) {
        Some(WallPoint::End)
    } else {
        None
    };
    if let Some(reciprocal_point) = reciprocal_point {
        set_coordinate(neighbor, reciprocal_point, coordinate, value);
    }
}

fn set_coordinate(wall: &mut Wall, point: WallPoint, coordinate: Coordinate, value: f32) {
    match (point, coordinate) {
        (WallPoint::Start, Coordinate::X) => wall.x_start = value,
        (WallPoint::Start, Coordinate::Y) => wall.y_start = value,
        (WallPoint::End, Coordinate::X) => wall.x_end = value,
        (WallPoint::End, Coordinate::Y) => wall.y_end = value,
    }
}

fn apply_room_modification(room: &mut Room, edit: &RoomModification) {
    if let EditValue::Set(name) = &edit.name {
        room.name.clone_from(name);
    }
    if let EditValue::Set(points) = &edit.points {
        room.points.clone_from(points);
    }
    if let EditValue::Set(value) = edit.name_x_offset {
        room.name_x_offset = value;
    }
    if let EditValue::Set(value) = edit.name_y_offset {
        room.name_y_offset = value;
    }
    if let EditValue::Set(value) = &edit.name_style {
        room.name_style.clone_from(value);
    }
    if let EditValue::Set(value) = edit.name_angle {
        room.name_angle = value;
    }
    if let EditValue::Set(value) = edit.area_visible {
        room.area_visible = value;
    }
    if let EditValue::Set(value) = edit.area_x_offset {
        room.area_x_offset = value;
    }
    if let EditValue::Set(value) = edit.area_y_offset {
        room.area_y_offset = value;
    }
    if let EditValue::Set(value) = &edit.area_style {
        room.area_style.clone_from(value);
    }
    if let EditValue::Set(value) = edit.area_angle {
        room.area_angle = value;
    }
    if let EditValue::Set(value) = edit.floor_visible {
        room.floor_visible = value;
    }
    if let EditValue::Set(paint) = &edit.floor_paint {
        set_surface_paint(&mut room.floor_color, &mut room.floor_texture, paint);
    }
    if let EditValue::Set(value) = edit.floor_shininess {
        room.floor_shininess = value;
    }
    if let EditValue::Set(value) = edit.ceiling_visible {
        room.ceiling_visible = value;
    }
    if let EditValue::Set(paint) = &edit.ceiling_paint {
        set_surface_paint(&mut room.ceiling_color, &mut room.ceiling_texture, paint);
    }
    if let EditValue::Set(value) = edit.ceiling_shininess {
        room.ceiling_shininess = value;
    }
    if let EditValue::Set(value) = edit.ceiling_flat {
        room.ceiling_flat = value;
    }
    if let EditValue::Set(value) = &edit.level_id {
        room.level_id.clone_from(value);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WallState {
    walls: Vec<Wall>,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
}

impl WallState {
    fn capture(home: &Home) -> Self {
        Self {
            walls: home.walls.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
        }
    }

    fn apply(&self, home: &mut Home) {
        home.walls.clone_from(&self.walls);
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.set_selected_items(self.selection.clone());
        home.modified = true;
    }
}

struct WallStateEdit {
    before: WallState,
    after: WallState,
}

impl ContextEdit<Home> for WallStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        WALL_UNDO_MODIFY_KEY
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RoomState {
    rooms: Vec<Room>,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
}

impl RoomState {
    fn capture(home: &Home) -> Self {
        Self {
            rooms: home.rooms.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
        }
    }

    fn apply(&self, home: &mut Home) {
        home.rooms.clone_from(&self.rooms);
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.set_selected_items(self.selection.clone());
        home.modified = true;
    }
}

struct RoomStateEdit {
    before: RoomState,
    after: RoomState,
}

impl ContextEdit<Home> for RoomStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        ROOM_UNDO_MODIFY_KEY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{ContentProperty, Level, TextAlignment};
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

    fn add_level(home: &mut Home) -> ObjectId {
        let id = ObjectId::from("edit-level");
        home.levels.push(Level {
            id: id.clone(),
            properties: Default::default(),
            name: "Edit level".into(),
            elevation: 300.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        id
    }

    fn texture() -> HomeTexture {
        HomeTexture {
            catalog_id: Some("surface-test".into()),
            name: "Surface test".into(),
            creator: None,
            image: ContentProperty("jar:test!/surface.png".into()),
            width: 20.0,
            height: 30.0,
            x_offset: 0.1,
            y_offset: 0.2,
            angle: 0.3,
            scale: 1.0,
            fitting_area: false,
            left_to_right_oriented: true,
        }
    }

    #[test]
    fn fixture_wall_edit_updates_reciprocal_endpoint_and_roundtrips_every_field() {
        let mut home = official_home();
        let level_id = add_level(&mut home);
        let wall = home
            .walls
            .iter()
            .find(|wall| wall.wall_at_start_id.is_some() || wall.wall_at_end_id.is_some())
            .unwrap()
            .clone();
        let (point, neighbor_id, new_x, new_y) = if let Some(neighbor) = &wall.wall_at_start_id {
            (
                WallPoint::Start,
                neighbor.clone(),
                wall.x_start + 37.0,
                wall.y_start - 19.0,
            )
        } else {
            (
                WallPoint::End,
                wall.wall_at_end_id.clone().unwrap(),
                wall.x_end + 37.0,
                wall.y_end - 19.0,
            )
        };
        let room_id = home.rooms[0].id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![room_id, wall.id.clone()]);
        let before = WallState::capture(&home);
        let patch = WallModification {
            x_start: if matches!(point, WallPoint::Start) {
                EditValue::Set(new_x)
            } else {
                EditValue::Keep
            },
            y_start: if matches!(point, WallPoint::Start) {
                EditValue::Set(new_y)
            } else {
                EditValue::Keep
            },
            x_end: if matches!(point, WallPoint::End) {
                EditValue::Set(new_x)
            } else {
                EditValue::Keep
            },
            y_end: if matches!(point, WallPoint::End) {
                EditValue::Set(new_y)
            } else {
                EditValue::Keep
            },
            thickness: EditValue::Set(17.0),
            height: EditValue::Set(Some(280.0)),
            height_at_end: EditValue::Set(Some(320.0)),
            arc_extent: EditValue::Set(Some(0.4)),
            left_side_paint: EditValue::Set(SurfacePaint::Colored(Some(0xFF_11_22_33))),
            left_side_shininess: EditValue::Set(0.25),
            left_side_baseboard: EditValue::Set(Some(Baseboard {
                thickness: 1.5,
                height: 8.0,
                color: Some(0xFF_44_55_66),
                texture: None,
            })),
            right_side_paint: EditValue::Set(SurfacePaint::Textured(texture())),
            right_side_shininess: EditValue::Set(0.5),
            right_side_baseboard: EditValue::Set(Some(Baseboard {
                thickness: 2.0,
                height: 9.0,
                color: None,
                texture: Some(texture()),
            })),
            symmetric: EditValue::Set(true),
            pattern: EditValue::Set(Some("brick-pattern".into())),
            top_color: EditValue::Set(Some(0xFF_77_88_99)),
            level_id: EditValue::Set(Some(level_id.clone())),
        };
        let selection_events = Rc::new(Cell::new(0));
        let selection_events_for_listener = Rc::clone(&selection_events);
        home.add_selection_listener(move |_| {
            selection_events_for_listener.set(selection_events_for_listener.get() + 1);
        });
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            WallEditController::modify_selected(&mut home, &mut history, &patch).unwrap(),
            1
        );
        assert_eq!(selection_events.get(), 0);
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        let edited = home.walls.iter().find(|item| item.id == wall.id).unwrap();
        assert_eq!(edited.thickness, 17.0);
        assert_eq!(
            (edited.height, edited.height_at_end),
            (Some(280.0), Some(320.0))
        );
        assert_eq!(edited.arc_extent, Some(0.4));
        assert_eq!(edited.left_side_color, Some(0xFF_11_22_33));
        assert!(edited.left_side_texture.is_none());
        assert_eq!(edited.left_side_shininess, 0.25);
        assert_eq!(edited.left_side_baseboard.as_ref().unwrap().height, 8.0);
        assert!(edited.right_side_color.is_none());
        assert_eq!(edited.right_side_texture, Some(texture()));
        assert_eq!(edited.right_side_shininess, 0.5);
        assert_eq!(edited.pattern.as_deref(), Some("brick-pattern"));
        assert_eq!(edited.top_color, Some(0xFF_77_88_99));
        assert!(edited.symmetric);
        assert_eq!(edited.level_id.as_ref(), Some(&level_id));
        let neighbor = home
            .walls
            .iter()
            .find(|item| item.id == neighbor_id)
            .unwrap();
        let reciprocal = if neighbor.wall_at_start_id.as_ref() == Some(&wall.id) {
            (neighbor.x_start, neighbor.y_start)
        } else {
            assert_eq!(neighbor.wall_at_end_id.as_ref(), Some(&wall.id));
            (neighbor.x_end, neighbor.y_end)
        };
        assert_eq!(reciprocal, (new_x, new_y));
        assert_eq!(history.undo_presentation_key(), Some(WALL_UNDO_MODIFY_KEY));
        let after = WallState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 1);
        assert_eq!(WallState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(selection_events.get(), 2);
        assert_eq!(WallState::capture(&home), after);
    }

    #[test]
    fn wall_mixed_selection_keeps_unpatched_values_independent() {
        let mut home = official_home();
        let ids = [home.walls[0].id.clone(), home.walls[1].id.clone()];
        home.walls[0].left_side_color = Some(1);
        home.walls[1].left_side_color = Some(2);
        let endpoints = home
            .walls
            .iter()
            .take(2)
            .map(|wall| (wall.x_start, wall.y_start, wall.x_end, wall.y_end))
            .collect::<Vec<_>>();
        home.set_selected_items(vec![ids[1].clone(), ids[0].clone()]);
        let mut history = ContextUndoHistory::new();
        WallEditController::modify_selected(
            &mut home,
            &mut history,
            &WallModification {
                thickness: EditValue::Set(22.0),
                ..WallModification::default()
            },
        )
        .unwrap();
        assert_eq!(home.walls[0].left_side_color, Some(1));
        assert_eq!(home.walls[1].left_side_color, Some(2));
        assert_eq!(home.walls[0].thickness, 22.0);
        assert_eq!(home.walls[1].thickness, 22.0);
        assert_eq!(
            home.walls
                .iter()
                .take(2)
                .map(|wall| (wall.x_start, wall.y_start, wall.x_end, wall.y_end))
                .collect::<Vec<_>>(),
            endpoints
        );
        assert_eq!(
            home.selected_item_ids(),
            &ids.into_iter().rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn fixture_room_edit_covers_owned_geometry_appearance_text_and_level() {
        let mut home = official_home();
        let level_id = add_level(&mut home);
        let room_id = home.rooms[0].id.clone();
        let wall_id = home.walls[0].id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![wall_id, room_id.clone()]);
        let before = RoomState::capture(&home);
        let mut shifted_points = home.rooms[0].points.clone();
        for point in &mut shifted_points {
            point.x += 10.0;
            point.y -= 5.0;
        }
        let name_style = TextStyle {
            font_name: Some("Dialog".into()),
            font_size: 18.0,
            bold: true,
            italic: false,
            alignment: TextAlignment::Left,
        };
        let area_style = TextStyle {
            font_name: None,
            font_size: 12.0,
            bold: false,
            italic: true,
            alignment: TextAlignment::Right,
        };
        let patch = RoomModification {
            name: EditValue::Set(Some("Edited room".into())),
            points: EditValue::Set(shifted_points.clone()),
            name_x_offset: EditValue::Set(11.0),
            name_y_offset: EditValue::Set(12.0),
            name_style: EditValue::Set(Some(name_style.clone())),
            name_angle: EditValue::Set(0.2),
            area_visible: EditValue::Set(true),
            area_x_offset: EditValue::Set(13.0),
            area_y_offset: EditValue::Set(14.0),
            area_style: EditValue::Set(Some(area_style.clone())),
            area_angle: EditValue::Set(0.3),
            floor_visible: EditValue::Set(false),
            floor_paint: EditValue::Set(SurfacePaint::Textured(texture())),
            floor_shininess: EditValue::Set(0.25),
            ceiling_visible: EditValue::Set(true),
            ceiling_paint: EditValue::Set(SurfacePaint::Colored(Some(0xFF_AA_BB_CC))),
            ceiling_shininess: EditValue::Set(0.5),
            ceiling_flat: EditValue::Set(true),
            level_id: EditValue::Set(Some(level_id.clone())),
        };
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            RoomEditController::modify_selected(&mut home, &mut history, &patch).unwrap(),
            1
        );
        let room = home.rooms.iter().find(|room| room.id == room_id).unwrap();
        assert_eq!(room.name.as_deref(), Some("Edited room"));
        assert_eq!(room.points, shifted_points);
        assert_eq!((room.name_x_offset, room.name_y_offset), (11.0, 12.0));
        assert_eq!(room.name_style.as_ref(), Some(&name_style));
        assert_eq!(room.name_angle, 0.2);
        assert!(room.area_visible);
        assert_eq!((room.area_x_offset, room.area_y_offset), (13.0, 14.0));
        assert_eq!(room.area_style.as_ref(), Some(&area_style));
        assert_eq!(room.area_angle, 0.3);
        assert!(!room.floor_visible);
        assert!(room.floor_color.is_none());
        assert_eq!(room.floor_texture, Some(texture()));
        assert_eq!(room.floor_shininess, 0.25);
        assert!(room.ceiling_visible);
        assert_eq!(room.ceiling_color, Some(0xFF_AA_BB_CC));
        assert!(room.ceiling_texture.is_none());
        assert_eq!(room.ceiling_shininess, 0.5);
        assert!(room.ceiling_flat);
        assert_eq!(room.level_id.as_ref(), Some(&level_id));
        assert_eq!(home.selected_item_ids(), before.selection);
        assert!(home.base_plan_locked);
        assert!(home.all_levels_selection);
        assert_eq!(history.undo_presentation_key(), Some(ROOM_UNDO_MODIFY_KEY));
        let after = RoomState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(RoomState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(RoomState::capture(&home), after);
    }

    #[test]
    fn room_mixed_selection_only_overwrites_explicit_fields() {
        let mut home = official_home();
        if home.rooms.len() == 1 {
            let mut second = home.rooms[0].clone();
            second.id = "fixture-derived-room".into();
            for point in &mut second.points {
                point.x += 1_000.0;
            }
            home.rooms.push(second);
        }
        assert!(home.rooms.len() >= 2);
        home.rooms[0].name = Some("First".into());
        home.rooms[1].name = Some("Second".into());
        home.rooms[0].floor_color = Some(1);
        home.rooms[1].floor_color = Some(2);
        let ids = [home.rooms[0].id.clone(), home.rooms[1].id.clone()];
        home.set_selected_items(vec![ids[1].clone(), ids[0].clone()]);
        let mut history = ContextUndoHistory::new();
        RoomEditController::modify_selected(
            &mut home,
            &mut history,
            &RoomModification {
                floor_visible: EditValue::Set(false),
                ..RoomModification::default()
            },
        )
        .unwrap();
        assert_eq!(home.rooms[0].name.as_deref(), Some("First"));
        assert_eq!(home.rooms[1].name.as_deref(), Some("Second"));
        assert_eq!(home.rooms[0].floor_color, Some(1));
        assert_eq!(home.rooms[1].floor_color, Some(2));
        assert!(home.rooms.iter().take(2).all(|room| !room.floor_visible));
    }

    #[test]
    fn source_keys_and_reciprocal_and_mixed_rules_are_pinned() {
        let wall_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/WallController.java",
        ))
        .unwrap();
        let wall_source = String::from_utf8_lossy(&wall_source);
        for fragment in [
            "\"undoModifyWallsName\"",
            "moveWallPoints(wall, xStart, yStart, xEnd, yEnd)",
            "wallAtStart.getWallAtStart() == wall",
            "wallAtEnd.getWallAtEnd() == wall",
            "if (leftSidePaint != null)",
            "wall.setArcExtent(null)",
            "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
        ] {
            assert!(wall_source.contains(fragment), "missing {fragment}");
        }

        let room_source = std::fs::read(repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/RoomController.java",
        ))
        .unwrap();
        let room_source = String::from_utf8_lossy(&room_source);
        for fragment in [
            "\"undoModifyRoomsName\"",
            "if (name != null)",
            "if (floorPaint != null)",
            "if (ceilingPaint != null)",
            "room.setFloorTexture(floorTexture)",
            "room.setCeilingShininess(ceilingShininess)",
            "this.home.setSelectedItems(Arrays.asList(this.oldSelection))",
        ] {
            assert!(room_source.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn real_project_surface_edits_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before_metadata = std::fs::metadata(path).unwrap();
        let mut result = read_home(File::open(path).unwrap()).unwrap();
        if let Some(wall) = result.home.walls.first() {
            let id = wall.id.clone();
            let thickness = wall.thickness;
            result.home.set_selected_items(vec![id]);
            let mut history = ContextUndoHistory::new();
            WallEditController::modify_selected(
                &mut result.home,
                &mut history,
                &WallModification {
                    thickness: EditValue::Set(thickness + 1.0),
                    ..WallModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }
        if let Some(room) = result.home.rooms.first() {
            let id = room.id.clone();
            result.home.set_selected_items(vec![id]);
            let mut history = ContextUndoHistory::new();
            RoomEditController::modify_selected(
                &mut result.home,
                &mut history,
                &RoomModification {
                    area_visible: EditValue::Set(true),
                    ..RoomModification::default()
                },
            )
            .unwrap();
            history.undo(&mut result.home).unwrap();
        }
        let after_metadata = std::fs::metadata(path).unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(
            before_metadata.modified().ok(),
            after_metadata.modified().ok()
        );
    }
}
