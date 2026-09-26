use crate::plan_object_controller::DEFAULT_PLAN_TEXT_FONT_SIZE;
use crate::{ActionId, ActionStates};
use sh3d_core::{
    Camera, Compass, DimensionLine, FurnitureKind, Home, HomeMaterial, HomeObject,
    HomePieceOfFurniture, HomeTexture, Label, ObjectId, Polyline, Room, TextAlignment, TextStyle,
    Wall,
};
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::collections::{HashMap, HashSet};

pub const HOME_UNDO_CUT_KEY: &str = "HomeController.undoCutName";
pub const HOME_UNDO_PASTE_KEY: &str = "HomeController.undoPasteName";
pub const HOME_UNDO_PASTE_TO_GROUP_KEY: &str = "HomeController.undoPasteToGroupName";
pub const HOME_UNDO_PASTE_STYLE_KEY: &str = "HomeController.undoPasteStyleName";
pub const PASTE_OFFSET_CM: f32 = 20.0;

/// The model types carried by Java's `HomeTransferableList` and accepted by
/// `PlanController.addItems`. `ObserverCamera` is carried because it is a Java
/// `Selectable`, although copy isn't enabled for a camera-only selection and
/// `addItems` doesn't insert detached camera copies into the home.
#[derive(Debug, Clone, PartialEq)]
pub enum ClipboardItem {
    Furniture(HomePieceOfFurniture),
    Wall(Wall),
    Room(Room),
    Polyline(Polyline),
    DimensionLine(DimensionLine),
    Label(Label),
    Compass(Compass),
    ObserverCamera(Camera),
}

impl ClipboardItem {
    pub fn id(&self) -> &ObjectId {
        match self {
            Self::Furniture(item) => &item.id,
            Self::Wall(item) => &item.id,
            Self::Room(item) => &item.id,
            Self::Polyline(item) => &item.id,
            Self::DimensionLine(item) => &item.id,
            Self::Label(item) => &item.id,
            Self::Compass(item) => &item.id,
            Self::ObserverCamera(item) => &item.id,
        }
    }

    pub fn is_furniture(&self) -> bool {
        matches!(self, Self::Furniture(_))
    }
}

/// Clipboard-owned snapshot. Construction duplicates once and every transfer
/// duplicates again, matching `HomeTransferableList`'s two identity barriers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeClipboard {
    items: Vec<ClipboardItem>,
}

impl HomeClipboard {
    pub fn from_items(items: Vec<ClipboardItem>) -> Self {
        Self {
            items: duplicate_items(&items),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn stored_items(&self) -> &[ClipboardItem] {
        &self.items
    }

    /// Returns a fresh identity graph for one paste / transfer-data request.
    pub fn instantiate(&self) -> Vec<ClipboardItem> {
        duplicate_items(&self.items)
    }

    pub fn contains_only_furniture(&self) -> bool {
        !self.items.is_empty() && self.items.iter().all(ClipboardItem::is_furniture)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardFocus {
    Furniture,
    Plan,
    View3D,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardActionContext {
    pub focus: ClipboardFocus,
    pub modification_state: bool,
    pub editing_in_3d_view_enabled: bool,
}

impl ClipboardActionContext {
    fn accepts_plan_clipboard(self) -> bool {
        matches!(self.focus, ClipboardFocus::Furniture | ClipboardFocus::Plan)
            || self.focus == ClipboardFocus::View3D && self.editing_in_3d_view_enabled
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardControllerError {
    SelectedFurnitureGroupRequired,
    ClipboardContainsNonFurniture,
}

impl std::fmt::Display for ClipboardControllerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SelectedFurnitureGroupRequired => {
                formatter.write_str("paste to group requires exactly one selected furniture group")
            }
            Self::ClipboardContainsNonFurniture => {
                formatter.write_str("paste to group accepts furniture clipboard items only")
            }
        }
    }
}

impl std::error::Error for ClipboardControllerError {}

pub struct ClipboardController;

impl ClipboardController {
    /// Copies the current ordered selection without changing the home or undo
    /// history. Furniture focus mirrors `FurnitureTransferHandler`; plan and 3D
    /// focus mirror their selectable transfer handlers.
    pub fn copy_selection(home: &Home, focus: ClipboardFocus) -> HomeClipboard {
        let items = selected_clipboard_items(home, focus);
        HomeClipboard::from_items(items)
    }

    /// Captures clipboard data before deleting the original selection, as Swing
    /// does during a MOVE export.
    pub fn cut_selection(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        focus: ClipboardFocus,
    ) -> HomeClipboard {
        let clipboard = Self::copy_selection(home, focus);
        let before = ClipboardHomeState::capture(home);
        let selected = home.selected_item_ids().to_vec();
        let deletable = selected
            .iter()
            .filter(|id| {
                is_deletable(home, id)
                    && match focus {
                        ClipboardFocus::Furniture => find_piece(&home.furniture, id).is_some(),
                        ClipboardFocus::Plan | ClipboardFocus::View3D => true,
                        ClipboardFocus::Other => false,
                    }
            })
            .cloned()
            .collect::<HashSet<_>>();
        if deletable.is_empty() {
            return clipboard;
        }

        let removed_base_plan_item = deletable.iter().any(|id| is_part_of_base_plan(home, id));
        prune_furniture(&mut home.furniture, &deletable);
        home.walls.retain(|item| !deletable.contains(&item.id));
        let remaining_walls = home
            .walls
            .iter()
            .map(|wall| wall.id.clone())
            .collect::<HashSet<_>>();
        for wall in &mut home.walls {
            if wall
                .wall_at_start_id
                .as_ref()
                .is_some_and(|id| !remaining_walls.contains(id))
            {
                wall.wall_at_start_id = None;
            }
            if wall
                .wall_at_end_id
                .as_ref()
                .is_some_and(|id| !remaining_walls.contains(id))
            {
                wall.wall_at_end_id = None;
            }
        }
        home.rooms.retain(|item| !deletable.contains(&item.id));
        home.polylines.retain(|item| !deletable.contains(&item.id));
        home.dimension_lines
            .retain(|item| !deletable.contains(&item.id));
        home.labels.retain(|item| !deletable.contains(&item.id));
        home.base_plan_locked &= !removed_base_plan_item;
        home.all_levels_selection = false;
        home.set_selected_items(
            selected
                .into_iter()
                .filter(|id| !deletable.contains(id))
                .collect(),
        );
        home.modified = true;

        let after = ClipboardHomeState::capture(home);
        history.post_edit(ClipboardStateEdit::new(before, after, HOME_UNDO_CUT_KEY));
        clipboard
    }

    /// Pastes a fresh clipboard instance at the selected level. If every item
    /// overlaps an item in the equally-sized current selection, Java's 20 cm
    /// distinguishing offset is applied.
    pub fn paste(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        clipboard: &HomeClipboard,
    ) -> usize {
        let mut items = clipboard.instantiate();
        if items.is_empty()
            || items.len() == 1 && matches!(items.first(), Some(ClipboardItem::Compass(_)))
        {
            return 0;
        }

        let delta = if pasted_items_overlap_selection(home, &items) {
            PASTE_OFFSET_CM
        } else {
            0.0
        };
        items.retain(|item| !matches!(item, ClipboardItem::Compass(_)));
        if items.is_empty() {
            return 0;
        }

        let before = ClipboardHomeState::capture(home);
        let selected_level_id = home.selected_level_id.clone();
        let selection = items
            .iter()
            .map(|item| item.id().clone())
            .collect::<Vec<_>>();
        let unlock_base_plan = items.iter().any(is_clipboard_item_part_of_base_plan);

        // `PlanController.addItems` dispatches by model type, independent of the
        // heterogeneous clipboard order. That original order is restored only
        // for the final selection.
        for item in &mut items {
            set_item_level(item, selected_level_id.clone());
            move_clipboard_item(item, delta, delta);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::Furniture(item) => Some(item.clone()),
            _ => None,
        }) {
            home.furniture.push(item);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::Wall(item) => Some(item.clone()),
            _ => None,
        }) {
            home.walls.push(item);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::Room(item) => Some(item.clone()),
            _ => None,
        }) {
            home.rooms.push(item);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::Polyline(item) => Some(item.clone()),
            _ => None,
        }) {
            home.polylines.push(item);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::DimensionLine(item) => Some(item.clone()),
            _ => None,
        }) {
            home.dimension_lines.push(item);
        }
        for item in items.iter().filter_map(|item| match item {
            ClipboardItem::Label(item) => Some(item.clone()),
            _ => None,
        }) {
            home.labels.push(item);
        }

        home.base_plan_locked &= !unlock_base_plan;
        home.all_levels_selection = false;
        home.set_selected_items(selection);
        home.modified = true;
        let count = items.len();
        let after = ClipboardHomeState::capture(home);
        history.post_edit(ClipboardStateEdit::new(before, after, HOME_UNDO_PASTE_KEY));
        count
    }

    pub fn paste_to_selected_group(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        clipboard: &HomeClipboard,
    ) -> Result<usize, ClipboardControllerError> {
        if !clipboard.contains_only_furniture() {
            return Err(ClipboardControllerError::ClipboardContainsNonFurniture);
        }
        let [group_id] = home.selected_item_ids() else {
            return Err(ClipboardControllerError::SelectedFurnitureGroupRequired);
        };
        let group_id = group_id.clone();
        let Some(group) = find_piece(&home.furniture, &group_id) else {
            return Err(ClipboardControllerError::SelectedFurnitureGroupRequired);
        };
        if !matches!(group.kind, FurnitureKind::Group) {
            return Err(ClipboardControllerError::SelectedFurnitureGroupRequired);
        }
        let group_level = group.level_id.clone();
        let group_visible = group.visible;
        let mut added = clipboard
            .instantiate()
            .into_iter()
            .filter_map(|item| match item {
                ClipboardItem::Furniture(piece) => Some(piece),
                _ => None,
            })
            .collect::<Vec<_>>();
        let unlock_base_plan = added
            .iter()
            .any(|piece| !piece.movable || piece.door_or_window);
        for piece in &mut added {
            set_piece_level(piece, group_level.clone());
            set_piece_visible(piece, group_visible);
        }
        let selection = added
            .iter()
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        let count = added.len();
        let before = ClipboardHomeState::capture(home);
        let appended = append_to_group(&mut home.furniture, &group_id, added);
        debug_assert!(appended, "selected group was validated before mutation");
        home.base_plan_locked &= !unlock_base_plan;
        home.all_levels_selection = false;
        home.set_selected_items(selection);
        home.modified = true;
        let after = ClipboardHomeState::capture(home);
        history.post_edit(ClipboardStateEdit::new(
            before,
            after,
            HOME_UNDO_PASTE_TO_GROUP_KEY,
        ));
        Ok(count)
    }

    /// Applies the paint/style properties of the single clipboard item onto
    /// every currently selected item of a compatible class, mirroring
    /// `HomeController.pasteStyle()`. Returns the number of items updated.
    pub fn paste_style(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        clipboard: &HomeClipboard,
    ) -> usize {
        let [clipboard_item] = clipboard.stored_items() else {
            return 0;
        };
        let selected = home.selected_item_ids().to_vec();
        let before = ClipboardHomeState::capture(home);
        let mut updated = 0usize;
        match clipboard_item {
            ClipboardItem::Furniture(source) => {
                let paint = pasted_furniture_paint(source);
                let shininess = pasted_furniture_shininess(source.shininess);
                for id in &selected {
                    if let Some(piece) = find_piece_mut(&mut home.furniture, id) {
                        apply_furniture_paste_style(piece, &paint, shininess);
                        updated += 1;
                    }
                }
            }
            ClipboardItem::Wall(source) => {
                for id in &selected {
                    if let Some(wall) = home.walls.iter_mut().find(|wall| wall.id == *id) {
                        apply_wall_paste_style(wall, source);
                        updated += 1;
                    }
                }
            }
            ClipboardItem::Room(source) => {
                for id in &selected {
                    if let Some(room) = home.rooms.iter_mut().find(|room| room.id == *id) {
                        apply_room_paste_style(room, source);
                        updated += 1;
                    }
                }
            }
            ClipboardItem::Polyline(source) => {
                for id in &selected {
                    if let Some(polyline) = home
                        .polylines
                        .iter_mut()
                        .find(|polyline| polyline.id == *id)
                    {
                        apply_polyline_paste_style(polyline, source);
                        updated += 1;
                    }
                }
            }
            ClipboardItem::Label(source) => {
                for id in &selected {
                    if let Some(label) = home.labels.iter_mut().find(|label| label.id == *id) {
                        apply_label_paste_style(label, source);
                        updated += 1;
                    }
                }
            }
            ClipboardItem::DimensionLine(_)
            | ClipboardItem::Compass(_)
            | ClipboardItem::ObserverCamera(_) => {}
        }
        if updated == 0 {
            return 0;
        }
        home.modified = true;
        let after = ClipboardHomeState::capture(home);
        history.post_edit(ClipboardStateEdit::new(
            before,
            after,
            HOME_UNDO_PASTE_STYLE_KEY,
        ));
        updated
    }
}

/// Pure action-state adapter for app/menu layers. Clipboard probing stays
/// outside the model, just as it does in Java's `HomeView`.
pub struct ClipboardActionStateCoordinator;

impl ClipboardActionStateCoordinator {
    pub fn synchronize(
        home: &Home,
        clipboard: Option<&HomeClipboard>,
        context: ClipboardActionContext,
        states: &mut ActionStates,
    ) {
        let selected = home.selected_item_ids();
        let selected_furniture = selected
            .iter()
            .filter(|id| find_piece(&home.furniture, id).is_some())
            .count();
        let has_copiable = selected.iter().any(|id| is_copiable(home, id));
        let has_deletable = selected.iter().any(|id| is_deletable(home, id));
        let enabled_focus = context.accepts_plan_clipboard();
        let (copy, cut) = if context.modification_state {
            (false, false)
        } else {
            match context.focus {
                ClipboardFocus::Furniture => (selected_furniture != 0, selected_furniture != 0),
                ClipboardFocus::Plan => (has_copiable, has_deletable),
                ClipboardFocus::View3D if context.editing_in_3d_view_enabled => {
                    (has_copiable, has_deletable)
                }
                ClipboardFocus::View3D | ClipboardFocus::Other => (false, false),
            }
        };
        let viewable_level = home.selected_level_id.as_ref().is_none_or(|id| {
            home.levels
                .iter()
                .find(|level| &level.id == id)
                .is_some_and(|level| level.viewable)
        });
        let paste = enabled_focus
            && !context.modification_state
            && viewable_level
            && clipboard.is_some_and(|clipboard| !clipboard.is_empty());
        let selected_one_group = selected.len() == 1
            && find_piece(&home.furniture, &selected[0])
                .is_some_and(|piece| matches!(piece.kind, FurnitureKind::Group));
        let paste_to_group = matches!(
            context.focus,
            ClipboardFocus::Furniture | ClipboardFocus::Plan
        ) && !context.modification_state
            && viewable_level
            && selected_one_group
            && clipboard.is_some_and(HomeClipboard::contains_only_furniture);
        let paste_style = enabled_focus
            && !context.modification_state
            && clipboard.is_some_and(|clipboard| {
                let [clipboard_item] = clipboard.stored_items() else {
                    return false;
                };
                selected
                    .iter()
                    .any(|id| paste_style_class_matches(home, id, clipboard_item))
            });

        states.set_enabled(ActionId::CUT, cut);
        states.set_enabled(ActionId::COPY, copy);
        states.set_enabled(ActionId::PASTE, paste);
        states.set_enabled(ActionId::PASTE_TO_GROUP, paste_to_group);
        states.set_enabled(ActionId::PASTE_STYLE, paste_style);
    }
}

/// Mirrors `HomeController.enablePasteStyleAction()`'s per-item class check.
/// Dimension lines, the compass, and the observer camera never match, just
/// as in Java where `pasteStyle()` has no branch for them.
fn paste_style_class_matches(home: &Home, id: &ObjectId, clipboard_item: &ClipboardItem) -> bool {
    match clipboard_item {
        ClipboardItem::Furniture(_) => find_piece(&home.furniture, id).is_some(),
        ClipboardItem::Wall(_) => home.walls.iter().any(|wall| wall.id == *id),
        ClipboardItem::Room(_) => home.rooms.iter().any(|room| room.id == *id),
        ClipboardItem::Polyline(_) => home.polylines.iter().any(|polyline| polyline.id == *id),
        ClipboardItem::Label(_) => home.labels.iter().any(|label| label.id == *id),
        ClipboardItem::DimensionLine(_)
        | ClipboardItem::Compass(_)
        | ClipboardItem::ObserverCamera(_) => false,
    }
}

fn selected_clipboard_items(home: &Home, focus: ClipboardFocus) -> Vec<ClipboardItem> {
    if focus == ClipboardFocus::Other {
        return Vec::new();
    }
    home.selected_item_ids()
        .iter()
        .filter_map(|id| clipboard_item(home, id))
        .filter(|item| focus != ClipboardFocus::Furniture || item.is_furniture())
        .collect()
}

fn clipboard_item(home: &Home, id: &ObjectId) -> Option<ClipboardItem> {
    find_piece(&home.furniture, id)
        .cloned()
        .map(ClipboardItem::Furniture)
        .or_else(|| {
            home.walls
                .iter()
                .find(|item| &item.id == id)
                .cloned()
                .map(ClipboardItem::Wall)
        })
        .or_else(|| {
            home.rooms
                .iter()
                .find(|item| &item.id == id)
                .cloned()
                .map(ClipboardItem::Room)
        })
        .or_else(|| {
            home.polylines
                .iter()
                .find(|item| &item.id == id)
                .cloned()
                .map(ClipboardItem::Polyline)
        })
        .or_else(|| {
            home.dimension_lines
                .iter()
                .find(|item| &item.id == id)
                .cloned()
                .map(ClipboardItem::DimensionLine)
        })
        .or_else(|| {
            home.labels
                .iter()
                .find(|item| &item.id == id)
                .cloned()
                .map(ClipboardItem::Label)
        })
        .or_else(|| (&home.compass.id == id).then(|| ClipboardItem::Compass(home.compass.clone())))
        .or_else(|| {
            (&home.observer_camera.id == id)
                .then(|| ClipboardItem::ObserverCamera(home.observer_camera.clone()))
        })
}

fn duplicate_items(items: &[ClipboardItem]) -> Vec<ClipboardItem> {
    let wall_id_map = items
        .iter()
        .filter_map(|item| match item {
            ClipboardItem::Wall(wall) => Some((wall.id.clone(), wall.duplicate().id)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    items
        .iter()
        .map(|item| match item {
            ClipboardItem::Furniture(item) => ClipboardItem::Furniture(item.duplicate()),
            ClipboardItem::Wall(item) => {
                let mut duplicate = item.clone();
                duplicate.id = wall_id_map[&item.id].clone();
                duplicate.wall_at_start_id = item
                    .wall_at_start_id
                    .as_ref()
                    .and_then(|id| wall_id_map.get(id))
                    .cloned();
                duplicate.wall_at_end_id = item
                    .wall_at_end_id
                    .as_ref()
                    .and_then(|id| wall_id_map.get(id))
                    .cloned();
                ClipboardItem::Wall(duplicate)
            }
            ClipboardItem::Room(item) => ClipboardItem::Room(item.duplicate()),
            ClipboardItem::Polyline(item) => ClipboardItem::Polyline(item.duplicate()),
            ClipboardItem::DimensionLine(item) => ClipboardItem::DimensionLine(item.duplicate()),
            ClipboardItem::Label(item) => ClipboardItem::Label(item.duplicate()),
            ClipboardItem::Compass(item) => ClipboardItem::Compass(item.duplicate()),
            ClipboardItem::ObserverCamera(item) => ClipboardItem::ObserverCamera(item.duplicate()),
        })
        .collect()
}

fn find_piece<'a>(
    furniture: &'a [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a HomePieceOfFurniture> {
    furniture.iter().find_map(|piece| {
        if &piece.id == id {
            Some(piece)
        } else {
            find_piece(&piece.children, id)
        }
    })
}

fn find_piece_mut<'a>(
    furniture: &'a mut [HomePieceOfFurniture],
    id: &ObjectId,
) -> Option<&'a mut HomePieceOfFurniture> {
    furniture.iter_mut().find_map(|piece| {
        if &piece.id == id {
            Some(piece)
        } else {
            find_piece_mut(&mut piece.children, id)
        }
    })
}

/// The paint precedence `HomeController.pasteStyle()` reads off the clipboard
/// furniture item: model materials, then texture, then color, then default.
enum PastedFurniturePaint {
    Default,
    Colored(Option<u32>),
    Textured(HomeTexture),
    ModelMaterials(Vec<HomeMaterial>),
}

fn pasted_furniture_paint(source: &HomePieceOfFurniture) -> PastedFurniturePaint {
    if !source.materials.is_empty() {
        PastedFurniturePaint::ModelMaterials(source.materials.clone())
    } else if let Some(texture) = source.texture.clone() {
        PastedFurniturePaint::Textured(texture)
    } else if let Some(color) = source.color {
        PastedFurniturePaint::Colored(Some(color))
    } else {
        PastedFurniturePaint::Default
    }
}

/// `HomeFurnitureController`'s three shininess radio states only ever commit
/// `null`, `0` or the fixed `0.5` value, regardless of the clipboard piece's
/// exact original shininess.
fn pasted_furniture_shininess(shininess: Option<f32>) -> Option<f32> {
    match shininess {
        None => None,
        Some(0.0) => Some(0.0),
        Some(_) => Some(0.5),
    }
}

fn apply_furniture_paste_style(
    piece: &mut HomePieceOfFurniture,
    paint: &PastedFurniturePaint,
    shininess: Option<f32>,
) {
    if matches!(piece.kind, FurnitureKind::Group) {
        for child in &mut piece.children {
            if child.texturable {
                apply_furniture_paste_style(child, paint, shininess);
            }
        }
        return;
    }
    if !piece.texturable {
        return;
    }
    match paint {
        PastedFurniturePaint::Default => {
            piece.color = None;
            piece.texture = None;
            piece.materials.clear();
        }
        PastedFurniturePaint::Colored(color) => {
            piece.color = *color;
            piece.texture = None;
            piece.materials.clear();
        }
        PastedFurniturePaint::Textured(texture) => {
            piece.color = None;
            piece.texture = Some(texture.clone());
            piece.materials.clear();
        }
        PastedFurniturePaint::ModelMaterials(materials) => {
            piece.color = None;
            piece.texture = None;
            piece.materials.clone_from(materials);
        }
    }
    piece.shininess = shininess;
}

fn apply_wall_paste_style(wall: &mut Wall, source: &Wall) {
    set_surface_paint(
        &mut wall.left_side_color,
        &mut wall.left_side_texture,
        source.left_side_color,
        source.left_side_texture.as_ref(),
    );
    wall.left_side_shininess = source.left_side_shininess;
    wall.left_side_baseboard
        .clone_from(&source.left_side_baseboard);
    set_surface_paint(
        &mut wall.right_side_color,
        &mut wall.right_side_texture,
        source.right_side_color,
        source.right_side_texture.as_ref(),
    );
    wall.right_side_shininess = source.right_side_shininess;
    wall.right_side_baseboard
        .clone_from(&source.right_side_baseboard);
    wall.pattern.clone_from(&source.pattern);
    wall.top_color = source.top_color;
}

fn apply_room_paste_style(room: &mut Room, source: &Room) {
    set_surface_paint(
        &mut room.floor_color,
        &mut room.floor_texture,
        source.floor_color,
        source.floor_texture.as_ref(),
    );
    room.floor_shininess = source.floor_shininess;
    set_surface_paint(
        &mut room.ceiling_color,
        &mut room.ceiling_texture,
        source.ceiling_color,
        source.ceiling_texture.as_ref(),
    );
    room.ceiling_shininess = source.ceiling_shininess;
}

/// Color takes precedence over texture, matching each Java `xxxPaint` setter
/// pair used by `pasteStyle()`; neither set means the default (both cleared).
fn set_surface_paint(
    color: &mut Option<u32>,
    texture: &mut Option<HomeTexture>,
    source_color: Option<u32>,
    source_texture: Option<&HomeTexture>,
) {
    if source_color.is_some() {
        *color = source_color;
        *texture = None;
    } else if let Some(source_texture) = source_texture {
        *color = None;
        *texture = Some(source_texture.clone());
    } else {
        *color = None;
        *texture = None;
    }
}

fn apply_polyline_paste_style(polyline: &mut Polyline, source: &Polyline) {
    polyline.thickness = source.thickness;
    polyline.join_style = source.join_style;
    polyline.cap_style = source.cap_style;
    polyline.start_arrow_style = source.start_arrow_style;
    polyline.end_arrow_style = source.end_arrow_style;
    polyline.dash_style = source.dash_style;
    polyline.dash_pattern.clone_from(&source.dash_pattern);
    polyline.dash_offset = source.dash_offset;
    polyline.color = source.color;
}

/// `LabelController.setFontName(null)`/`setAlignment(null)` are no-ops on a
/// freshly constructed controller (its fields already start at `null`), so an
/// unstyled clipboard label only resets the font size to the class default;
/// the destination label's own alignment, font name and bold/italic survive.
fn apply_label_paste_style(label: &mut Label, source: &Label) {
    let mut style = label
        .style
        .clone()
        .unwrap_or_else(default_pasted_label_style);
    if let Some(source_style) = source.style.as_ref() {
        style.alignment = source_style.alignment;
        style.font_name.clone_from(&source_style.font_name);
        style.font_size = source_style.font_size;
    } else {
        style.font_size = DEFAULT_PLAN_TEXT_FONT_SIZE;
    }
    label.style = Some(style);
    if let Some(color) = source.color {
        label.color = Some(color);
    }
}

fn default_pasted_label_style() -> TextStyle {
    TextStyle {
        font_name: None,
        font_size: DEFAULT_PLAN_TEXT_FONT_SIZE,
        bold: false,
        italic: false,
        alignment: TextAlignment::Center,
    }
}

fn is_copiable(home: &Home, id: &ObjectId) -> bool {
    clipboard_item(home, id).is_some_and(|item| !matches!(item, ClipboardItem::ObserverCamera(_)))
}

fn is_deletable(home: &Home, id: &ObjectId) -> bool {
    find_piece(&home.furniture, id).is_some()
        || home.walls.iter().any(|item| &item.id == id)
        || home.rooms.iter().any(|item| &item.id == id)
        || home.polylines.iter().any(|item| &item.id == id)
        || home.dimension_lines.iter().any(|item| &item.id == id)
        || home.labels.iter().any(|item| &item.id == id)
}

fn is_part_of_base_plan(home: &Home, id: &ObjectId) -> bool {
    find_piece(&home.furniture, id).map_or_else(
        || is_deletable(home, id),
        |piece| !piece.movable || piece.door_or_window,
    )
}

fn is_clipboard_item_part_of_base_plan(item: &ClipboardItem) -> bool {
    match item {
        ClipboardItem::Furniture(piece) => !piece.movable || piece.door_or_window,
        ClipboardItem::Compass(_) | ClipboardItem::ObserverCamera(_) => false,
        ClipboardItem::Wall(_)
        | ClipboardItem::Room(_)
        | ClipboardItem::Polyline(_)
        | ClipboardItem::DimensionLine(_)
        | ClipboardItem::Label(_) => true,
    }
}

fn prune_furniture(furniture: &mut Vec<HomePieceOfFurniture>, deleted: &HashSet<ObjectId>) {
    furniture.retain_mut(|piece| {
        if deleted.contains(&piece.id) {
            return false;
        }
        if matches!(piece.kind, FurnitureKind::Group) {
            prune_furniture(&mut piece.children, deleted);
            if piece.children.is_empty() {
                return false;
            }
            refresh_group(piece);
        }
        true
    });
}

fn set_piece_level(piece: &mut HomePieceOfFurniture, level_id: Option<ObjectId>) {
    for child in &mut piece.children {
        set_piece_level(child, level_id.clone());
    }
    piece.level_id = level_id;
}

fn set_piece_visible(piece: &mut HomePieceOfFurniture, visible: bool) {
    for child in &mut piece.children {
        set_piece_visible(child, visible);
    }
    piece.visible = visible;
}

fn set_item_level(item: &mut ClipboardItem, level_id: Option<ObjectId>) {
    match item {
        ClipboardItem::Furniture(piece) => set_piece_level(piece, level_id),
        ClipboardItem::Wall(item) => item.level_id = level_id,
        ClipboardItem::Room(item) => item.level_id = level_id,
        ClipboardItem::Polyline(item) => item.level_id = level_id,
        ClipboardItem::DimensionLine(item) => item.level_id = level_id,
        ClipboardItem::Label(item) => item.level_id = level_id,
        ClipboardItem::Compass(_) => {}
        ClipboardItem::ObserverCamera(_) => {}
    }
}

fn move_piece(piece: &mut HomePieceOfFurniture, dx: f32, dy: f32) {
    piece.x += dx;
    piece.y += dy;
    for child in &mut piece.children {
        move_piece(child, dx, dy);
    }
}

fn move_clipboard_item(item: &mut ClipboardItem, dx: f32, dy: f32) {
    match item {
        ClipboardItem::Furniture(piece) => move_piece(piece, dx, dy),
        ClipboardItem::Wall(item) => {
            item.x_start += dx;
            item.y_start += dy;
            item.x_end += dx;
            item.y_end += dy;
        }
        ClipboardItem::Room(item) => {
            for point in &mut item.points {
                point.x += dx;
                point.y += dy;
            }
        }
        ClipboardItem::Polyline(item) => {
            for point in &mut item.points {
                point.x += dx;
                point.y += dy;
            }
        }
        ClipboardItem::DimensionLine(item) => {
            item.x_start += dx;
            item.y_start += dy;
            item.x_end += dx;
            item.y_end += dy;
        }
        ClipboardItem::Label(item) => {
            item.x += dx;
            item.y += dy;
        }
        ClipboardItem::Compass(item) => {
            item.x += dx;
            item.y += dy;
        }
        ClipboardItem::ObserverCamera(item) => {
            item.x += dx;
            item.y += dy;
        }
    }
}

fn pasted_items_overlap_selection(home: &Home, pasted: &[ClipboardItem]) -> bool {
    pasted.len() == home.selected_item_ids().len()
        && pasted.iter().all(|pasted_item| {
            home.selected_item_ids()
                .iter()
                .filter_map(|id| clipboard_item(home, id))
                .any(|selected_item| same_points(pasted_item, &selected_item, pasted, home))
        })
}

fn same_points(
    left: &ClipboardItem,
    right: &ClipboardItem,
    pasted: &[ClipboardItem],
    home: &Home,
) -> bool {
    match (left, right) {
        (ClipboardItem::Furniture(left), ClipboardItem::Furniture(right)) => {
            furniture_points(left) == furniture_points(right)
        }
        (ClipboardItem::Wall(left), ClipboardItem::Wall(right)) => {
            same_wall_points(left, right, pasted, &home.walls)
        }
        (ClipboardItem::Room(left), ClipboardItem::Room(right)) => left.points == right.points,
        (ClipboardItem::Polyline(left), ClipboardItem::Polyline(right)) => {
            left.points == right.points
        }
        (ClipboardItem::DimensionLine(left), ClipboardItem::DimensionLine(right)) => {
            dimension_line_points(left) == dimension_line_points(right)
        }
        (ClipboardItem::Label(left), ClipboardItem::Label(right)) => {
            left.x == right.x && left.y == right.y
        }
        (ClipboardItem::Compass(left), ClipboardItem::Compass(right)) => {
            left.x == right.x
                && left.y == right.y
                && left.diameter == right.diameter
                && left.north_direction == right.north_direction
        }
        (ClipboardItem::ObserverCamera(left), ClipboardItem::ObserverCamera(right)) => {
            left.x == right.x
                && left.y == right.y
                && left.z == right.z
                && left.yaw == right.yaw
                && left.fixed_size == right.fixed_size
        }
        _ => false,
    }
}

fn dimension_line_points(line: &DimensionLine) -> [(f32, f32); 4] {
    let angle = if line.elevation_start != line.elevation_end {
        line.pitch
    } else {
        (line.y_end - line.y_start).atan2(line.x_end - line.x_start)
    };
    let dx = -angle.sin() * line.offset;
    let dy = angle.cos() * line.offset;
    [
        (line.x_start, line.y_start),
        (line.x_start + dx, line.y_start + dy),
        (line.x_end + dx, line.y_end + dy),
        (line.x_end, line.y_end),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WallJoinEnd {
    Start,
    End,
}

fn same_wall_points(
    left: &Wall,
    right: &Wall,
    left_items: &[ClipboardItem],
    right_walls: &[Wall],
) -> bool {
    left.x_start == right.x_start
        && left.y_start == right.y_start
        && left.x_end == right.x_end
        && left.y_end == right.y_end
        && left.thickness == right.thickness
        && left.arc_extent == right.arc_extent
        && left.symmetric == right.symmetric
        && same_wall_join(
            effective_clipboard_join(left, true, left_items),
            effective_home_join(right, true, right_walls),
        )
        && same_wall_join(
            effective_clipboard_join(left, false, left_items),
            effective_home_join(right, false, right_walls),
        )
}

fn effective_clipboard_join<'a>(
    wall: &Wall,
    at_start: bool,
    items: &'a [ClipboardItem],
) -> Option<(&'a Wall, WallJoinEnd)> {
    let id = if at_start {
        wall.wall_at_start_id.as_ref()
    } else {
        wall.wall_at_end_id.as_ref()
    }?;
    let neighbor = items.iter().find_map(|item| match item {
        ClipboardItem::Wall(candidate) if &candidate.id == id => Some(candidate),
        _ => None,
    })?;
    effective_wall_join(wall, at_start, neighbor)
}

fn effective_home_join<'a>(
    wall: &Wall,
    at_start: bool,
    walls: &'a [Wall],
) -> Option<(&'a Wall, WallJoinEnd)> {
    let id = if at_start {
        wall.wall_at_start_id.as_ref()
    } else {
        wall.wall_at_end_id.as_ref()
    }?;
    let neighbor = walls.iter().find(|candidate| &candidate.id == id)?;
    effective_wall_join(wall, at_start, neighbor)
}

fn effective_wall_join<'a>(
    wall: &Wall,
    at_start: bool,
    neighbor: &'a Wall,
) -> Option<(&'a Wall, WallJoinEnd)> {
    let coordinate = if at_start {
        (wall.x_start, wall.y_start)
    } else {
        (wall.x_end, wall.y_end)
    };
    let neighbor_start = neighbor.wall_at_start_id.as_ref() == Some(&wall.id);
    let neighbor_end = neighbor.wall_at_end_id.as_ref() == Some(&wall.id);
    if at_start
        && neighbor_end
        && (!neighbor_start || (neighbor.x_end, neighbor.y_end) == coordinate)
    {
        Some((neighbor, WallJoinEnd::End))
    } else if neighbor_start
        && (!neighbor_end || (neighbor.x_start, neighbor.y_start) == coordinate)
    {
        Some((neighbor, WallJoinEnd::Start))
    } else if !at_start
        && neighbor_end
        && (!neighbor_start || (neighbor.x_end, neighbor.y_end) == coordinate)
    {
        Some((neighbor, WallJoinEnd::End))
    } else {
        None
    }
}

fn same_wall_join(left: Option<(&Wall, WallJoinEnd)>, right: Option<(&Wall, WallJoinEnd)>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some((left, left_end)), Some((right, right_end))) => {
            left_end == right_end
                && left.x_start == right.x_start
                && left.y_start == right.y_start
                && left.x_end == right.x_end
                && left.y_end == right.y_end
                && left.thickness == right.thickness
                && left.arc_extent == right.arc_extent
                && left.symmetric == right.symmetric
        }
        (None, Some(_)) | (Some(_), None) => false,
    }
}

fn append_to_group(
    furniture: &mut [HomePieceOfFurniture],
    group_id: &ObjectId,
    added: Vec<HomePieceOfFurniture>,
) -> bool {
    for piece in furniture {
        if &piece.id == group_id && matches!(piece.kind, FurnitureKind::Group) {
            piece.children.extend(added);
            refresh_group(piece);
            return true;
        }
        if append_to_group(&mut piece.children, group_id, added.clone()) {
            if matches!(piece.kind, FurnitureKind::Group) {
                refresh_group(piece);
            }
            return true;
        }
    }
    false
}

fn refresh_group(group: &mut HomePieceOfFurniture) {
    if group.children.is_empty() {
        return;
    }
    for child in &mut group.children {
        if matches!(child.kind, FurnitureKind::Group) {
            refresh_group(child);
        }
    }
    let angle = group.angle;
    let (sin, cos) = (-angle).sin_cos();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    visit_leaf_pieces(&group.children, &mut |child| {
        for (x, y) in furniture_points(child) {
            let rotated_x = x * cos - y * sin;
            let rotated_y = x * sin + y * cos;
            min_x = min_x.min(rotated_x);
            min_y = min_y.min(rotated_y);
            max_x = max_x.max(rotated_x);
            max_y = max_y.max(rotated_y);
        }
    });
    let center = ((min_x + max_x) / 2.0, (min_y + max_y) / 2.0);
    let (sin, cos) = angle.sin_cos();
    group.x = center.0 * cos - center.1 * sin;
    group.y = center.0 * sin + center.1 * cos;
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
        .map(|piece| piece.elevation + piece.height_in_plan.unwrap_or(piece.height))
        .fold(f32::NEG_INFINITY, f32::max);
    group.height = top - group.elevation;
    group.height_in_plan = Some(group.height);
    group.resizable = group.children.iter().all(|piece| piece.resizable);
    group.deformable = group.children.iter().all(|piece| piece.deformable);
    group.texturable = group.children.iter().all(|piece| piece.texturable);
    group.door_or_window = group.children.iter().all(|piece| piece.door_or_window);
}

fn furniture_points(piece: &HomePieceOfFurniture) -> [(f32, f32); 4] {
    let half_width = piece.width_in_plan.unwrap_or(piece.width) / 2.0;
    let half_depth = piece.depth_in_plan.unwrap_or(piece.depth) / 2.0;
    let (sin, cos) = piece.angle.sin_cos();
    let rotate = |x: f32, y: f32| (piece.x + x * cos - y * sin, piece.y + x * sin + y * cos);
    [
        rotate(-half_width, -half_depth),
        rotate(half_width, -half_depth),
        rotate(half_width, half_depth),
        rotate(-half_width, half_depth),
    ]
}

fn visit_leaf_pieces(
    furniture: &[HomePieceOfFurniture],
    visitor: &mut impl FnMut(&HomePieceOfFurniture),
) {
    for piece in furniture {
        if matches!(piece.kind, FurnitureKind::Group) && !piece.children.is_empty() {
            visit_leaf_pieces(&piece.children, visitor);
        } else {
            visitor(piece);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ClipboardHomeState {
    furniture: Vec<HomePieceOfFurniture>,
    walls: Vec<Wall>,
    rooms: Vec<Room>,
    polylines: Vec<Polyline>,
    dimension_lines: Vec<DimensionLine>,
    labels: Vec<Label>,
    selection: Vec<ObjectId>,
    base_plan_locked: bool,
    all_levels_selection: bool,
    selected_level_id: Option<ObjectId>,
}

impl ClipboardHomeState {
    fn capture(home: &Home) -> Self {
        Self {
            furniture: home.furniture.clone(),
            walls: home.walls.clone(),
            rooms: home.rooms.clone(),
            polylines: home.polylines.clone(),
            dimension_lines: home.dimension_lines.clone(),
            labels: home.labels.clone(),
            selection: home.selected_item_ids().to_vec(),
            base_plan_locked: home.base_plan_locked,
            all_levels_selection: home.all_levels_selection,
            selected_level_id: home.selected_level_id.clone(),
        }
    }

    fn apply(&self, home: &mut Home) {
        home.furniture.clone_from(&self.furniture);
        home.walls.clone_from(&self.walls);
        home.rooms.clone_from(&self.rooms);
        home.polylines.clone_from(&self.polylines);
        home.dimension_lines.clone_from(&self.dimension_lines);
        home.labels.clone_from(&self.labels);
        home.base_plan_locked = self.base_plan_locked;
        home.all_levels_selection = self.all_levels_selection;
        home.selected_level_id.clone_from(&self.selected_level_id);
        home.set_selected_items(self.selection.clone());
        home.modified = true;
    }
}

struct ClipboardStateEdit {
    before: ClipboardHomeState,
    after: ClipboardHomeState,
    presentation_key: &'static str,
}

impl ClipboardStateEdit {
    fn new(
        before: ClipboardHomeState,
        after: ClipboardHomeState,
        presentation_key: &'static str,
    ) -> Self {
        Self {
            before,
            after,
            presentation_key,
        }
    }
}

impl ContextEdit<Home> for ClipboardStateEdit {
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
    use sh3d_core::ContentProperty;
    use sh3d_io::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::{BufReader, Cursor};
    use std::path::{Path, PathBuf};

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn read_source(path: impl AsRef<Path>) -> String {
        String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned()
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

    fn group(
        id: &str,
        children: Vec<HomePieceOfFurniture>,
        level_id: Option<ObjectId>,
        visible: bool,
    ) -> HomePieceOfFurniture {
        let mut group = children[0].clone();
        group.id = id.into();
        group.name = id.into();
        group.kind = FurnitureKind::Group;
        group.children = children;
        group.level_id = level_id;
        group.visible = visible;
        refresh_group(&mut group);
        group
    }

    #[test]
    fn official_partial_wall_copy_refreshes_identity_joins_and_suppresses_false_offset() {
        let mut home = official_home();
        let wall0 = home.walls[0].id.clone();
        let wall1 = home.walls[1].id.clone();
        let furniture = home.furniture[0].id.clone();
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        home.set_selected_items(vec![wall0.clone(), furniture, wall1.clone()]);
        let before = ClipboardHomeState::capture(&home);

        let clipboard = ClipboardController::copy_selection(&home, ClipboardFocus::Plan);
        let first_ids = clipboard
            .stored_items()
            .iter()
            .map(|item| item.id().clone())
            .collect::<HashSet<_>>();
        assert_eq!(first_ids.len(), 3);
        assert!(!first_ids.contains(&wall0));
        let transfer = clipboard.instantiate();
        assert!(transfer.iter().all(|item| !first_ids.contains(item.id())));
        let transfer_walls = transfer
            .iter()
            .filter_map(|item| match item {
                ClipboardItem::Wall(wall) => Some(wall),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(transfer_walls.len(), 2);
        assert_eq!(
            transfer_walls[0].wall_at_end_id.as_ref(),
            Some(&transfer_walls[1].id)
        );
        assert_eq!(
            transfer_walls[1].wall_at_start_id.as_ref(),
            Some(&transfer_walls[0].id)
        );
        assert!(transfer_walls[0].wall_at_start_id.is_none());
        assert!(transfer_walls[1].wall_at_end_id.is_none());

        let original_furniture_len = home.furniture.len();
        let original_wall_len = home.walls.len();
        let original_x = home.furniture[0].x;
        let original_wall_x = home.walls[0].x_start;
        let mut history = ContextUndoHistory::new();
        assert_eq!(
            ClipboardController::paste(&mut home, &mut history, &clipboard),
            3
        );
        assert_eq!(history.past_len(), 1);
        assert_eq!(history.undo_presentation_key(), Some(HOME_UNDO_PASTE_KEY));
        assert_eq!(home.furniture.len(), original_furniture_len + 1);
        assert_eq!(home.walls.len(), original_wall_len + 2);
        // wall0 and wall1 lose their joins to the unselected wall3 and wall2.
        // Their Java getPoints arrays therefore no longer all overlap the
        // current selection, so the entire paste keeps a zero delta.
        assert_eq!(home.furniture.last().unwrap().x, original_x);
        assert_eq!(home.walls[original_wall_len].x_start, original_wall_x);
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
        assert_eq!(home.selected_item_ids().len(), 3);
        let pasted_selection = home.selected_item_ids().to_vec();
        assert!(home.walls.iter().any(|wall| wall.id == pasted_selection[0]));
        assert!(
            home.furniture
                .iter()
                .any(|piece| piece.id == pasted_selection[1])
        );
        assert!(home.walls.iter().any(|wall| wall.id == pasted_selection[2]));
        let after = ClipboardHomeState::capture(&home);

        history.undo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), after);
    }

    #[test]
    fn nested_child_cut_promotes_full_group_deletion_and_restores_original_tree() {
        let mut home = official_home();
        let mut first = home.furniture[0].clone();
        first.id = "nested-cut-a".into();
        let mut second = home.furniture[1].clone();
        second.id = "nested-cut-b".into();
        let group = group(
            "nested-cut-group",
            vec![first.clone(), second.clone()],
            None,
            true,
        );
        home.furniture.push(group.clone());
        home.base_plan_locked = true;
        home.all_levels_selection = true;
        let compass_id = home.compass.id.clone();
        home.set_selected_items(vec![
            first.id.clone(),
            compass_id.clone(),
            second.id.clone(),
        ]);
        let before = ClipboardHomeState::capture(&home);
        let mut history = ContextUndoHistory::new();

        let clipboard =
            ClipboardController::cut_selection(&mut home, &mut history, ClipboardFocus::Plan);

        assert_eq!(clipboard.len(), 3);
        assert!(!home.furniture.iter().any(|piece| piece.id == group.id));
        assert_eq!(home.selected_item_ids(), &[compass_id]);
        assert!(!home.base_plan_locked);
        assert!(!home.all_levels_selection);
        assert_eq!(history.past_len(), 1);
        assert_eq!(history.undo_presentation_key(), Some(HOME_UNDO_CUT_KEY));

        history.undo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert!(!home.furniture.iter().any(|piece| piece.id == group.id));
    }

    #[test]
    fn repeated_paste_uses_fresh_ids_and_assigns_the_current_level_recursively() {
        let mut home = official_multilevel_home();
        let selected_level = home.levels.last().unwrap().id.clone();
        home.selected_level_id = Some(selected_level.clone());
        let source_id = home.furniture[0].id.clone();
        home.set_selected_items(vec![source_id]);
        let clipboard = ClipboardController::copy_selection(&home, ClipboardFocus::Plan);
        let mut history = ContextUndoHistory::new();
        let source_x = home.furniture[0].x;

        assert_eq!(
            ClipboardController::paste(&mut home, &mut history, &clipboard),
            1
        );
        let first_id = home.selected_item_ids()[0].clone();
        let first = find_piece(&home.furniture, &first_id).unwrap();
        assert_eq!(first.x, source_x + PASTE_OFFSET_CM);
        assert_eq!(first.level_id.as_ref(), Some(&selected_level));
        assert!(
            first
                .children
                .iter()
                .all(|child| child.level_id.as_ref() == Some(&selected_level))
        );

        assert_eq!(
            ClipboardController::paste(&mut home, &mut history, &clipboard),
            1
        );
        let second_id = home.selected_item_ids()[0].clone();
        assert_ne!(second_id, first_id);
        assert_ne!(second_id, clipboard.stored_items()[0].id().clone());
        assert_eq!(history.past_len(), 2);

        history.undo(&mut home).unwrap();
        assert_eq!(home.selected_item_ids(), &[first_id]);
        history.undo(&mut home).unwrap();
        assert_eq!(home.selected_item_ids(), &[home.furniture[0].id.clone()]);
    }

    #[test]
    fn paste_to_nested_group_cascades_level_visibility_selection_and_undo() {
        let mut home = official_home();
        let level_id = ObjectId::from("paste-level");
        let mut target_child = home.furniture[0].clone();
        target_child.id = "target-existing".into();
        let target = group(
            "target-nested-group",
            vec![target_child],
            Some(level_id.clone()),
            false,
        );
        let mut sibling = home.furniture[1].clone();
        sibling.id = "outer-sibling".into();
        let outer = group("outer-group", vec![target, sibling], None, true);
        home.furniture.push(outer);
        home.base_plan_locked = true;
        home.set_selected_items(vec![ObjectId::from("target-nested-group")]);

        let mut pasted_group_child = home.furniture[0].clone();
        pasted_group_child.id = "clipboard-leaf-a".into();
        pasted_group_child.movable = false;
        pasted_group_child.visible = true;
        pasted_group_child.level_id = None;
        let mut nested_leaf = home.furniture[1].clone();
        nested_leaf.id = "clipboard-leaf-b".into();
        let pasted_group = group("clipboard-group", vec![nested_leaf], None, true);
        let clipboard = HomeClipboard::from_items(vec![
            ClipboardItem::Furniture(pasted_group_child),
            ClipboardItem::Furniture(pasted_group),
        ]);
        let before = ClipboardHomeState::capture(&home);
        let mut history = ContextUndoHistory::new();

        assert_eq!(
            ClipboardController::paste_to_selected_group(&mut home, &mut history, &clipboard)
                .unwrap(),
            2
        );
        let target = find_piece(&home.furniture, &"target-nested-group".into()).unwrap();
        assert_eq!(target.children.len(), 3);
        let added_ids = home.selected_item_ids().to_vec();
        assert_eq!(added_ids.len(), 2);
        for id in &added_ids {
            let piece = find_piece(&home.furniture, id).unwrap();
            assert_eq!(piece.level_id.as_ref(), Some(&level_id));
            assert!(!piece.visible);
            assert!(
                piece
                    .children
                    .iter()
                    .all(|child| child.level_id.as_ref() == Some(&level_id) && !child.visible)
            );
        }
        assert!(!home.base_plan_locked);
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some(HOME_UNDO_PASTE_TO_GROUP_KEY)
        );

        history.undo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(home.selected_item_ids(), added_ids);
    }

    #[test]
    fn action_states_follow_focus_modification_level_and_clipboard_rules() {
        let mut home = official_home();
        let furniture = home.furniture[0].id.clone();
        let compass = home.compass.id.clone();
        home.set_selected_items(vec![compass]);
        let furniture_clipboard =
            HomeClipboard::from_items(vec![ClipboardItem::Furniture(home.furniture[0].clone())]);
        let mut states = ActionStates::new();
        let context = ClipboardActionContext {
            focus: ClipboardFocus::Plan,
            modification_state: false,
            editing_in_3d_view_enabled: false,
        };
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            context,
            &mut states,
        );
        assert!(states[ActionId::COPY].enabled);
        assert!(!states[ActionId::CUT].enabled);
        assert!(states[ActionId::PASTE].enabled);
        assert!(!states[ActionId::PASTE_TO_GROUP].enabled);

        let target = group("action-group", vec![home.furniture[0].clone()], None, true);
        let target_id = target.id.clone();
        home.furniture.push(target);
        home.set_selected_items(vec![target_id]);
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            context,
            &mut states,
        );
        assert!(states[ActionId::CUT].enabled);
        assert!(states[ActionId::PASTE_TO_GROUP].enabled);

        home.set_selected_items(vec![furniture]);
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            ClipboardActionContext {
                focus: ClipboardFocus::View3D,
                modification_state: false,
                editing_in_3d_view_enabled: false,
            },
            &mut states,
        );
        assert!(!states[ActionId::COPY].enabled);
        assert!(!states[ActionId::PASTE].enabled);

        home.set_selected_items(vec![home.observer_camera.id.clone()]);
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            context,
            &mut states,
        );
        assert!(!states[ActionId::COPY].enabled);
        assert!(!states[ActionId::CUT].enabled);

        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            ClipboardActionContext {
                focus: ClipboardFocus::Plan,
                modification_state: true,
                editing_in_3d_view_enabled: false,
            },
            &mut states,
        );
        assert!(!states[ActionId::CUT].enabled);
        assert!(!states[ActionId::COPY].enabled);
        assert!(!states[ActionId::PASTE].enabled);
    }

    #[test]
    fn paste_style_furniture_applies_paint_and_shininess_with_undo_redo() {
        let mut home = Home::default();
        let mut source = HomePieceOfFurniture::new("style-source", "Source", 10.0, 10.0, 10.0);
        source.color = Some(0x00_11_22_33);
        // Any non-zero, non-null shininess collapses to the fixed "shiny" 0.5 state.
        source.shininess = Some(0.9);
        let mut target = HomePieceOfFurniture::new("style-target", "Target", 10.0, 10.0, 10.0);
        target.texture = Some(sample_texture());
        let target_id = target.id.clone();
        home.furniture.push(source.clone());
        home.furniture.push(target);
        home.set_selected_items(vec![target_id.clone()]);
        let clipboard = HomeClipboard::from_items(vec![ClipboardItem::Furniture(source)]);
        let mut history = ContextUndoHistory::new();
        let before = ClipboardHomeState::capture(&home);

        let updated = ClipboardController::paste_style(&mut home, &mut history, &clipboard);

        assert_eq!(updated, 1);
        let piece = find_piece(&home.furniture, &target_id).unwrap();
        assert_eq!(piece.color, Some(0x00_11_22_33));
        assert_eq!(piece.texture, None);
        assert_eq!(piece.shininess, Some(0.5));
        assert_eq!(history.past_len(), 1);
        assert_eq!(
            history.undo_presentation_key(),
            Some(HOME_UNDO_PASTE_STYLE_KEY)
        );

        history.undo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), before);

        history.redo(&mut home).unwrap();
        let piece = find_piece(&home.furniture, &target_id).unwrap();
        assert_eq!(piece.color, Some(0x00_11_22_33));
        assert_eq!(piece.shininess, Some(0.5));
    }

    #[test]
    fn paste_style_only_updates_selected_items_matching_the_clipboard_items_class() {
        let mut home = official_home();
        let mut source_room = home.rooms[0].clone();
        source_room.floor_color = Some(0x00_AA_BB_CC);
        source_room.floor_texture = None;
        source_room.floor_shininess = 0.4;
        source_room.ceiling_color = Some(0x00_DD_EE_FF);
        source_room.ceiling_shininess = 0.7;
        let clipboard = HomeClipboard::from_items(vec![ClipboardItem::Room(source_room)]);

        let room_id = home.rooms[0].id.clone();
        let furniture_id = home.furniture[0].id.clone();
        let wall_id = home.walls[0].id.clone();
        let before_furniture = home.furniture[0].clone();
        let before_wall = home.walls[0].clone();
        home.set_selected_items(vec![room_id.clone(), furniture_id, wall_id]);
        let mut history = ContextUndoHistory::new();

        let updated = ClipboardController::paste_style(&mut home, &mut history, &clipboard);

        assert_eq!(updated, 1);
        let room = home.rooms.iter().find(|room| room.id == room_id).unwrap();
        assert_eq!(room.floor_color, Some(0x00_AA_BB_CC));
        assert_eq!(room.ceiling_color, Some(0x00_DD_EE_FF));
        assert_eq!(room.floor_shininess, 0.4);
        assert_eq!(room.ceiling_shininess, 0.7);
        assert_eq!(home.furniture[0], before_furniture);
        assert_eq!(home.walls[0], before_wall);
        assert_eq!(history.past_len(), 1);
    }

    #[test]
    fn paste_style_with_empty_clipboard_is_a_no_op() {
        let mut home = official_home();
        home.set_selected_items(vec![home.furniture[0].id.clone()]);
        let clipboard = HomeClipboard::default();
        let mut history = ContextUndoHistory::new();

        let updated = ClipboardController::paste_style(&mut home, &mut history, &clipboard);

        assert_eq!(updated, 0);
        assert_eq!(history.past_len(), 0);
    }

    #[test]
    fn paste_style_enablement_matches_java_focus_type_and_clipboard_size_rules() {
        let mut home = official_home();
        let furniture_id = home.furniture[0].id.clone();
        let wall_id = home.walls[0].id.clone();
        home.set_selected_items(vec![furniture_id.clone()]);
        let furniture_clipboard =
            HomeClipboard::from_items(vec![ClipboardItem::Furniture(home.furniture[0].clone())]);
        let mut states = ActionStates::new();
        let context = ClipboardActionContext {
            focus: ClipboardFocus::Plan,
            modification_state: false,
            editing_in_3d_view_enabled: false,
        };

        ClipboardActionStateCoordinator::synchronize(&home, None, context, &mut states);
        assert!(!states[ActionId::PASTE_STYLE].enabled);

        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            context,
            &mut states,
        );
        assert!(states[ActionId::PASTE_STYLE].enabled);

        home.set_selected_items(vec![wall_id]);
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            context,
            &mut states,
        );
        assert!(!states[ActionId::PASTE_STYLE].enabled);

        home.set_selected_items(vec![furniture_id]);
        let two_item_clipboard = HomeClipboard::from_items(vec![
            ClipboardItem::Furniture(home.furniture[0].clone()),
            ClipboardItem::Wall(home.walls[0].clone()),
        ]);
        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&two_item_clipboard),
            context,
            &mut states,
        );
        assert!(!states[ActionId::PASTE_STYLE].enabled);

        ClipboardActionStateCoordinator::synchronize(
            &home,
            Some(&furniture_clipboard),
            ClipboardActionContext {
                modification_state: true,
                ..context
            },
            &mut states,
        );
        assert!(!states[ActionId::PASTE_STYLE].enabled);
    }

    #[test]
    fn paste_style_label_without_style_only_resets_font_size_to_default() {
        let mut home = official_home();
        home.labels[0].style = Some(TextStyle {
            font_name: Some("Consolas".into()),
            font_size: 42.0,
            bold: true,
            italic: true,
            alignment: TextAlignment::Right,
        });
        let label_id = home.labels[0].id.clone();
        home.set_selected_items(vec![label_id.clone()]);

        let mut source_label = home.labels[0].clone();
        source_label.style = None;
        source_label.color = None;
        let clipboard = HomeClipboard::from_items(vec![ClipboardItem::Label(source_label)]);
        let mut history = ContextUndoHistory::new();

        let updated = ClipboardController::paste_style(&mut home, &mut history, &clipboard);

        assert_eq!(updated, 1);
        let label = home
            .labels
            .iter()
            .find(|label| label.id == label_id)
            .unwrap();
        let style = label.style.as_ref().unwrap();
        assert_eq!(style.font_size, DEFAULT_PLAN_TEXT_FONT_SIZE);
        assert_eq!(style.font_name.as_deref(), Some("Consolas"));
        assert_eq!(style.alignment, TextAlignment::Right);
        assert!(style.bold);
        assert!(style.italic);
    }

    fn sample_texture() -> HomeTexture {
        HomeTexture {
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
        }
    }

    #[test]
    fn source_contract_pins_clipboard_identity_offset_group_and_action_rules() {
        let source_root = repository_root()
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
        let transferable = read_source(source_root.join("swing/HomeTransferableList.java"));
        for fragment in [
            "this.transferedItems = Home.duplicate(items)",
            "return Home.duplicate(this.transferedItems)",
        ] {
            assert!(transferable.contains(fragment), "missing {fragment}");
        }
        let home_model = read_source(source_root.join("model/Home.java"));
        for fragment in [
            "List<Wall> duplicatedWalls = Wall.duplicate(getWallsSubList(items))",
            "list.add((Selectable)((HomeObject)item).duplicate())",
        ] {
            assert!(home_model.contains(fragment), "missing {fragment}");
        }
        let wall_model = read_source(source_root.join("model/Wall.java"));
        for fragment in [
            "wallsCopy.get(i).setWallAtStart(wallsCopy.get(wallAtStartIndex))",
            "wallsCopy.get(i).setWallAtEnd(wallsCopy.get(wallAtEndIndex))",
        ] {
            assert!(wall_model.contains(fragment), "missing {fragment}");
        }
        let observer_camera = read_source(source_root.join("model/ObserverCamera.java"));
        assert!(observer_camera.contains("extends Camera implements Selectable"));
        let controller = read_source(source_root.join("viewcontroller/HomeController.java"));
        for fragment in [
            "getPlanController().deleteItems(items)",
            "pastedItemsDelta = 20",
            "Arrays.deepEquals(pastedItemPoints, selectedItem.getPoints())",
            "items.removeAll(compassList)",
            "getPlanController().addItems(items)",
            "getPlanController().moveItems(items, dx, dy)",
            "\"undoPasteName\"",
            "\"undoPasteToGroupName\"",
            "selectedItems.size() == 1",
            "&& selectedItems.get(0) instanceof HomeFurnitureGroup",
            "this.preferences.isEditingIn3DViewEnabled()",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn immutable_real_project_clipboard_roundtrip_never_writes_fixture() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let fixture_bytes = std::fs::read(path).unwrap();
        let mut home = read_home(Cursor::new(&fixture_bytes)).unwrap().home;
        let selection = home
            .furniture
            .iter()
            .take(2)
            .map(|piece| piece.id.clone())
            .collect::<Vec<_>>();
        if selection.is_empty() {
            return;
        }
        home.set_selected_items(selection);
        let before = ClipboardHomeState::capture(&home);
        let clipboard = ClipboardController::copy_selection(&home, ClipboardFocus::Plan);
        let mut history = ContextUndoHistory::new();
        assert_ne!(
            ClipboardController::paste(&mut home, &mut history, &clipboard),
            0
        );
        history.undo(&mut home).unwrap();
        assert_eq!(ClipboardHomeState::capture(&home), before);
        assert_eq!(std::fs::read(path).unwrap(), fixture_bytes);
    }
}
