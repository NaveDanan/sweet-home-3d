//! UI-independent Sweet Home 3D command identifiers, presentation metadata,
//! and controller-owned state.
//!
//! The fixed registry is generated at compile time from
//! `rust/spec/home-actions.json`, which was extracted from the r9047 Java
//! sources. Runtime-created recent-home, stored-camera, additional furniture
//! property, plug-in, and context-menu actions are deliberately outside the
//! fixed registry's scope.

mod background_image_controller;
mod camera_controller;
mod clipboard_controller;
mod drawing_set_controller;
mod furniture_controller;
mod furniture_price;
mod home_furniture_controller;
mod home_settings_controller;
mod level_controller;
mod plan_edit_controller;
mod plan_object_controller;
mod plan_snapping;
mod terrain_controller;
mod wall_room_controller;

pub use background_image_controller::{
    BACKGROUND_IMAGE_UNDO_DELETE_KEY, BACKGROUND_IMAGE_UNDO_HIDE_KEY,
    BACKGROUND_IMAGE_UNDO_IMPORT_KEY, BACKGROUND_IMAGE_UNDO_MODIFY_KEY,
    BACKGROUND_IMAGE_UNDO_SHOW_KEY, BackgroundImageActionStateCoordinator,
    BackgroundImageControllerError, BackgroundImageEditController, BackgroundImageLoadDecision,
    BackgroundImageOwner, BackgroundImageRotation, BackgroundImageWizardController,
    BackgroundImageWizardStep, ImagePixelDimensions, LARGE_BACKGROUND_IMAGE_PIXEL_THRESHOLD,
    LargeBackgroundImageChoice, LoadedBackgroundImage, REDUCED_BACKGROUND_IMAGE_MAX_PIXELS,
    background_image_load_decision,
};
pub use camera_controller::{
    CameraActionStateCoordinator, CameraControllerError, DEFAULT_MAXIMUM_ELEVATION_CM,
    DEFAULT_STORED_CAMERAS_MAX_COUNT, DRAG_ANGLE_FACTOR, DragCameraEffect, Home3DCameraController,
    Home3DLevelDisplayController, LevelActionStateCoordinator, ObserverCameraController,
    ObserverCameraModification, TopCameraController, TopCameraPan, drag_camera_effect,
    drag_rotate_deltas, drag_zoom_delta, wheel_zoom_delta,
};
pub use clipboard_controller::{
    ClipboardActionContext, ClipboardActionStateCoordinator, ClipboardController,
    ClipboardControllerError, ClipboardFocus, ClipboardItem, HOME_UNDO_CUT_KEY,
    HOME_UNDO_PASTE_KEY, HOME_UNDO_PASTE_STYLE_KEY, HOME_UNDO_PASTE_TO_GROUP_KEY, HomeClipboard,
    PASTE_OFFSET_CM,
};
pub use drawing_set_controller::{DrawingSetController, validate_drawing_set};
pub use furniture_controller::{
    FURNITURE_PROPERTIES_ORDER, FurnitureAdditionEdit, FurnitureController,
    FurnitureControllerError,
};
pub use furniture_price::step_optional_decimal;
pub use home_furniture_controller::{
    DEFAULT_FURNITURE_TEXT_FONT_SIZE, EditValue, FURNITURE_UNDO_ADD_KEY, FURNITURE_UNDO_ALIGN_KEY,
    FURNITURE_UNDO_DELETE_KEY, FURNITURE_UNDO_DISTRIBUTE_KEY, FURNITURE_UNDO_GROUP_KEY,
    FURNITURE_UNDO_RESET_ELEVATION_KEY, FURNITURE_UNDO_UNGROUP_KEY, FurnitureAlignment,
    FurnitureDistributionAxis, FurnitureHorizontalRotation, FurnitureModification, FurniturePaint,
    FurnitureTextStyleOperation, HOME_FURNITURE_UNDO_MODIFY_KEY, HomeFurnitureControllerError,
    HomeFurnitureEditController, PLAN_UNDO_MODIFY_TEXT_STYLE_KEY,
};
pub use home_settings_controller::{
    COMPASS_UNDO_MODIFY_KEY, CompassController, CompassEditController, CompassModification,
    HOME_3D_ATTRIBUTES_UNDO_MODIFY_KEY, Home3DAttributesController, Home3DAttributesEditController,
    Home3DAttributesModification, PAGE_SETUP_UNDO_MODIFY_KEY, PageSetupController,
    PageSetupEditController,
};
pub use level_controller::{
    LEVEL_UNDO_ADD_KEY, LEVEL_UNDO_DELETE_KEY, LEVEL_UNDO_MODIFY_KEY, LEVEL_UNDO_VIEWABILITY_KEY,
    LevelAddition, LevelController, LevelControllerError, LevelEditController, LevelModification,
};
pub use plan_edit_controller::{
    PLAN_UNDO_ADD_ROOM_POINT_KEY, PLAN_UNDO_CREATE_DIMENSION_LINE_KEY, PLAN_UNDO_CREATE_LABEL_KEY,
    PLAN_UNDO_CREATE_POLYLINES_KEY, PLAN_UNDO_CREATE_ROOMS_KEY, PLAN_UNDO_CREATE_WALLS_KEY,
    PLAN_UNDO_DELETE_ROOM_POINT_KEY, PLAN_UNDO_DELETE_SELECTION_KEY, PLAN_UNDO_FLIP_KEY,
    PLAN_UNDO_JOIN_WALLS_KEY, PLAN_UNDO_LOCK_BASE_PLAN_KEY, PLAN_UNDO_MOVE_SELECTION_KEY,
    PLAN_UNDO_RECOMPUTE_ROOM_POINTS_KEY, PLAN_UNDO_REVERSE_WALLS_KEY, PLAN_UNDO_SPLIT_WALL_KEY,
    PLAN_UNDO_UNLOCK_BASE_PLAN_KEY, PlanEditController, PlanEditControllerError, PlanHandleDrag,
    PlanHandleOperationKind, PlanHandleSession, PlanHandleTargetKind, PlanMoveSession,
    PlanTextTarget, WallCreation, WallEndpoint, WallEndpointRef,
};
pub use plan_object_controller::{
    DEFAULT_PLAN_TEXT_FONT_SIZE, DIMENSION_LINE_UNDO_MODIFY_KEY, DimensionLineController,
    DimensionLineEditController, DimensionLineModification, LABEL_UNDO_MODIFY_KEY, LabelController,
    LabelEditController, LabelModification, POLYLINE_UNDO_MODIFY_KEY, PlanObjectControllerError,
    PolylineController, PolylineEditController, PolylineModification,
};
pub use plan_snapping::{
    FurnitureMoveSnap, JAVA_ANGLE_STEP_RADIANS, JAVA_ELEVATION_SNAP_MARGIN_PX,
    JAVA_PLAN_SNAP_MARGIN_PX, PlanLengthUnit, PlanSnap, PlanSnapEndpoint, PlanSnapService,
    PlanSnapTarget, PlanSnappingOptions, door_window_center_distance_cm,
};
pub use terrain_controller::{TerrainController, validate_terrain};
pub use wall_room_controller::{
    BaseboardPaint, NEW_WALL_BASEBOARD_HEIGHT, NEW_WALL_BASEBOARD_THICKNESS, ROOM_UNDO_MODIFY_KEY,
    RoomController, RoomEditController, RoomModification, RoomWallSide, SurfaceEditControllerError,
    SurfacePaint, WALL_UNDO_MODIFY_KEY, WallController, WallEditController, WallModification,
    WallSideKind, WallSidesBaseboardModification,
};

mod site_controller;
pub use site_controller::SiteController;

use std::ops::{Index, IndexMut};

/// An accelerator exactly as declared by the Java resource bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accelerator {
    pub platform: &'static str,
    pub value: &'static str,
}

/// A surface covered by the static main-window placement manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlacementSurface {
    MainMenu,
    Toolbar,
}

/// Relative anchors used when `HomePane` inserts an action dynamically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicSlot {
    pub after: &'static str,
    pub before: &'static str,
}

/// One static action placement from `HomePane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub surface: PlacementSurface,
    pub menu_path: &'static [&'static str],
    pub source_call_order: Option<u16>,
    pub separator_group: Option<u16>,
    pub presentation: &'static str,
    pub condition: Option<&'static str>,
    pub container_condition: Option<&'static str>,
    pub dynamic_slot: Option<DynamicSlot>,
}

/// Localized presentation metadata for one fixed action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionMetadata {
    pub id: ActionId,
    pub enabled_at_construction: bool,
    pub name: Option<&'static str>,
    pub popup_name: Option<&'static str>,
    pub short_description: Option<&'static str>,
    pub long_description: Option<&'static str>,
    pub mnemonic_key: Option<&'static str>,
    pub small_icon: Option<&'static str>,
    pub toolbar_icon: Option<&'static str>,
    pub accelerators: &'static [Accelerator],
    pub placements: &'static [Placement],
}

include!(concat!(env!("OUT_DIR"), "/home_actions.rs"));

impl ActionId {
    /// Returns this action's immutable registry metadata in enum order.
    pub const fn metadata(self) -> &'static ActionMetadata {
        &ACTION_METADATA[self.ordinal()]
    }
}

/// Returns all fixed action metadata in Java enum order.
pub const fn registry() -> &'static [ActionMetadata] {
    &ACTION_METADATA
}

/// Error returned when a string isn't a fixed `HomeView.ActionType` ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseActionIdError {
    value: String,
}

impl ParseActionIdError {
    fn new(value: &str) -> Self {
        Self {
            value: value.to_owned(),
        }
    }

    pub fn invalid_value(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Display for ParseActionIdError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "unknown Sweet Home 3D action ID {:?}",
            self.value
        )
    }
}

impl std::error::Error for ParseActionIdError {}

/// Mutable controller state associated with one action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActionState {
    pub enabled: bool,
    pub selected: bool,
}

/// Dense state storage indexed by [`ActionId`].
///
/// Separate instances are fully independent and start from each action's
/// `enabled_at_construction` value (false in the r9047 snapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionStates {
    states: Vec<ActionState>,
}

impl ActionStates {
    pub fn new() -> Self {
        let states = ActionId::ALL
            .into_iter()
            .map(|id| ActionState {
                enabled: id.metadata().enabled_at_construction,
                selected: false,
            })
            .collect();
        Self { states }
    }

    pub fn get(&self, id: ActionId) -> &ActionState {
        &self.states[id.ordinal()]
    }

    pub fn get_mut(&mut self, id: ActionId) -> &mut ActionState {
        &mut self.states[id.ordinal()]
    }

    pub fn set_enabled(&mut self, id: ActionId, enabled: bool) {
        self.get_mut(id).enabled = enabled;
    }

    pub fn set_selected(&mut self, id: ActionId, selected: bool) {
        self.get_mut(id).selected = selected;
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (ActionId, &ActionState)> {
        ActionId::ALL.into_iter().zip(self.states.iter())
    }
}

impl Default for ActionStates {
    fn default() -> Self {
        Self::new()
    }
}

impl Index<ActionId> for ActionStates {
    type Output = ActionState;

    fn index(&self, id: ActionId) -> &Self::Output {
        self.get(id)
    }
}

impl IndexMut<ActionId> for ActionStates {
    fn index_mut(&mut self, id: ActionId) -> &mut Self::Output {
        self.get_mut(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::str::FromStr;

    #[test]
    fn registry_has_exactly_158_unique_ordered_ids() {
        assert_eq!(ActionId::COUNT, 158);
        assert_eq!(ActionId::ALL.len(), 158);
        assert_eq!(registry().len(), 158);

        let ids: HashSet<_> = ActionId::ALL.into_iter().collect();
        assert_eq!(ids.len(), 158);
        for (ordinal, id) in ActionId::ALL.into_iter().enumerate() {
            assert_eq!(id.ordinal(), ordinal);
            assert_eq!(id.metadata().id, id);
        }
    }

    #[test]
    fn every_action_has_a_nonempty_name() {
        assert!(
            registry()
                .iter()
                .all(|metadata| metadata.name.is_some_and(|name| !name.is_empty()))
        );
    }

    #[test]
    fn new_home_matches_extracted_resources_and_placements() {
        let metadata = ActionId::NEW_HOME.metadata();
        assert_eq!(metadata.name, Some("New"));
        assert_eq!(metadata.short_description, Some("Create a new home"));
        assert_eq!(metadata.mnemonic_key, Some("N"));
        assert_eq!(
            metadata.small_icon,
            Some("resources/actions/document-new.png")
        );
        assert_eq!(
            metadata.accelerators,
            &[
                Accelerator {
                    platform: "default",
                    value: "control N"
                },
                Accelerator {
                    platform: "Mac OS X",
                    value: "meta N"
                }
            ]
        );
        assert_eq!(metadata.placements.len(), 2);
        assert_eq!(metadata.placements[0].surface, PlacementSurface::MainMenu);
        assert_eq!(metadata.placements[0].menu_path, &["File"]);
        assert_eq!(metadata.placements[0].source_call_order, Some(1));
        assert_eq!(metadata.placements[1].surface, PlacementSurface::Toolbar);
        assert_eq!(metadata.placements[1].separator_group, Some(0));
    }

    #[test]
    fn placement_totals_match_home_pane_scope() {
        let menu = registry()
            .iter()
            .flat_map(|metadata| metadata.placements)
            .filter(|placement| placement.surface == PlacementSurface::MainMenu)
            .count();
        let toolbar = registry()
            .iter()
            .flat_map(|metadata| metadata.placements)
            .filter(|placement| placement.surface == PlacementSurface::Toolbar)
            .count();
        assert_eq!(menu, 149);
        assert_eq!(toolbar, 28);
    }

    #[test]
    fn seven_context_scoped_actions_have_no_static_placement() {
        assert_eq!(ACTIONS_WITHOUT_SCOPED_PLACEMENT.len(), 7);
        assert_eq!(
            ACTIONS_WITHOUT_SCOPED_PLACEMENT,
            &[
                ActionId::DeleteHomeFurniture,
                ActionId::DeleteSelection,
                ActionId::RecomputeRoomPoints,
                ActionId::AddRoomPoint,
                ActionId::DeleteRoomPoint,
                ActionId::SelectObject,
                ActionId::ToggleSelection,
            ]
        );
        assert!(
            ACTIONS_WITHOUT_SCOPED_PLACEMENT
                .iter()
                .all(|id| id.metadata().placements.is_empty())
        );
    }

    #[test]
    fn state_instances_mutate_independently() {
        let mut left = ActionStates::new();
        let mut right = ActionStates::new();
        assert!(!left[ActionId::NEW_HOME].enabled);
        assert!(!left[ActionId::TOGGLE_BOLD_STYLE].selected);

        left.set_enabled(ActionId::NEW_HOME, true);
        left.set_selected(ActionId::TOGGLE_BOLD_STYLE, true);
        right.set_enabled(ActionId::OPEN, true);

        assert!(left[ActionId::NEW_HOME].enabled);
        assert!(left[ActionId::TOGGLE_BOLD_STYLE].selected);
        assert!(!left[ActionId::OPEN].enabled);
        assert!(!right[ActionId::NEW_HOME].enabled);
        assert!(!right[ActionId::TOGGLE_BOLD_STYLE].selected);
        assert!(right[ActionId::OPEN].enabled);
    }

    #[test]
    fn display_parse_and_serde_use_manifest_ids() {
        let id = ActionId::from_str("NEW_HOME").unwrap();
        assert_eq!(id, ActionId::NEW_HOME);
        assert_eq!(id.to_string(), "NEW_HOME");
        assert!(ActionId::from_str("new_home").is_err());
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"NEW_HOME\"");
        assert_eq!(
            serde_json::from_str::<ActionId>("\"NEW_HOME\"").unwrap(),
            id
        );
    }
}
