//! UI-independent top/observer-camera motions from Java `HomeController3D`.
//!
//! Pointer/key bindings remain view concerns. This module owns the exact model
//! deltas and clamps so every desktop backend can share the same behavior.

use crate::{ActionId, ActionStates};
use sh3d_core::terrain::TerrainTarget;
use sh3d_core::{
    Camera, CameraKind, Home, HomeObject, HomePieceOfFurniture, Label, Level, ObjectId, Polyline,
    Wall,
};
use std::collections::HashSet;
use std::error::Error;
use std::fmt;

/// Metric Sweet Home 3D units cap elevation at one tenth of the 100,000 cm
/// maximum length (`LengthUnit#getMaximumElevation`).
pub const DEFAULT_MAXIMUM_ELEVATION_CM: f32 = 10_000.0;
pub const DEFAULT_STORED_CAMERAS_MAX_COUNT: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct ObserverCameraModification {
    pub x: f32,
    pub y: f32,
    /// Absolute elevation unless `elevation_adjusted` is true and a level is
    /// selected, in which case this is relative to that level.
    pub elevation: f32,
    pub elevation_adjusted: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub field_of_view: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraControllerError {
    UnknownStoredCamera(ObjectId),
    AmbiguousStoredCamera(ObjectId),
}

impl fmt::Display for CameraControllerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownStoredCamera(id) => write!(formatter, "stored camera {id} doesn't exist"),
            Self::AmbiguousStoredCamera(id) => {
                write!(formatter, "stored camera ID {id} isn't unique")
            }
        }
    }
}

impl Error for CameraControllerError {}

/// Stored-point-of-view and active-camera workflows from Java
/// `HomeController3D`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Home3DCameraController {
    stored_cameras_max_count: usize,
    observer_camera_selected_at_change: bool,
    editing_in_3d_view_enabled: bool,
}

impl Default for Home3DCameraController {
    fn default() -> Self {
        Self::new(DEFAULT_STORED_CAMERAS_MAX_COUNT)
    }
}

impl Home3DCameraController {
    /// The default Java preference is 50, but callers may supply an overridden
    /// user-preference value, including zero.
    pub const fn new(stored_cameras_max_count: usize) -> Self {
        Self {
            stored_cameras_max_count,
            observer_camera_selected_at_change: true,
            editing_in_3d_view_enabled: false,
        }
    }

    /// Applies the two preferences consulted by Java's observer-camera state.
    /// Their source defaults are `true` and `false`, respectively.
    pub const fn with_observer_selection_preferences(
        mut self,
        observer_camera_selected_at_change: bool,
        editing_in_3d_view_enabled: bool,
    ) -> Self {
        self.observer_camera_selected_at_change = observer_camera_selected_at_change;
        self.editing_in_3d_view_enabled = editing_in_3d_view_enabled;
        self
    }

    pub const fn stored_cameras_max_count(self) -> usize {
        self.stored_cameras_max_count
    }

    /// Camera switching is transient: it isn't undoable and doesn't dirty the
    /// home.
    pub fn view_from_top(self, home: &mut Home) -> bool {
        if !set_active_camera(home, CameraKind::Top) {
            return false;
        }
        let observer_id = &home.observer_camera.id;
        if home.selected_item_ids().contains(observer_id) {
            let selection = home
                .selected_item_ids()
                .iter()
                .filter(|id| *id != observer_id)
                .cloned()
                .collect();
            home.set_selected_items(selection);
        }
        true
    }

    /// Camera switching is transient: it isn't undoable and doesn't dirty the
    /// home.
    pub fn view_from_observer(self, home: &mut Home) -> bool {
        if !set_active_camera(home, CameraKind::Observer) {
            return false;
        }
        self.select_observer_camera_if_required(home);
        true
    }

    /// Duplicates the current camera with a fresh Java-style ID, removes every
    /// stored camera with the same name or photographic attributes, puts the
    /// duplicate first, and enforces the configured maximum count.
    pub fn store_current_camera(self, home: &mut Home, name: impl Into<String>) -> ObjectId {
        let name = name.into();
        let mut camera = active_camera(home).duplicate();
        camera.name = Some(name.clone());
        let id = camera.id.clone();

        let old_stored_cameras = home.stored_cameras.clone();
        let mut stored_cameras = old_stored_cameras.clone();
        stored_cameras.retain(|stored| {
            stored.name.as_deref() != Some(name.as_str()) && !same_camera_location(&camera, stored)
        });
        stored_cameras.insert(0, camera);
        stored_cameras.truncate(self.stored_cameras_max_count);
        if stored_cameras != old_stored_cameras {
            home.stored_cameras = stored_cameras;
            home.modified = true;
        }
        id
    }

    /// Recalls one stored point of view and moves it to the front of the stored
    /// list. Position, angles, field of view, time, lens, and renderer are
    /// copied, including the reserved projection offset; identity, name, other
    /// custom properties, and observer fixed-size state
    /// remain owned by the live camera, matching `Camera#setCamera` plus the
    /// three explicit Java setters.
    pub fn go_to_stored_camera(
        self,
        home: &mut Home,
        camera_id: &ObjectId,
    ) -> Result<bool, CameraControllerError> {
        let matching_indices = home
            .stored_cameras
            .iter()
            .enumerate()
            .filter_map(|(index, camera)| (&camera.id == camera_id).then_some(index))
            .collect::<Vec<_>>();
        let index = match matching_indices.as_slice() {
            [] => {
                return Err(CameraControllerError::UnknownStoredCamera(
                    camera_id.clone(),
                ));
            }
            [index] => *index,
            _ => {
                return Err(CameraControllerError::AmbiguousStoredCamera(
                    camera_id.clone(),
                ));
            }
        };
        let stored = home.stored_cameras[index].clone();
        let active_changed = match stored.kind {
            CameraKind::Top => self.view_from_top(home),
            CameraKind::Observer => self.view_from_observer(home),
        };

        let active = active_camera_mut(home);
        let attributes_changed = !same_recalled_attributes(active, &stored);
        let time_or_lens_changed = active.time != stored.time || active.lens != stored.lens;
        copy_recalled_attributes(active, &stored);

        let order_changed = index != 0;
        if order_changed {
            let camera = home.stored_cameras.remove(index);
            home.stored_cameras.insert(0, camera);
        }
        if order_changed || time_or_lens_changed {
            home.modified = true;
        }
        Ok(active_changed || attributes_changed || order_changed)
    }

    /// Deletes cameras by model identity while retaining the order of all
    /// other stored cameras. A changed stored-camera list is non-undoable but
    /// marks the home modified in Java.
    pub fn delete_stored_cameras(self, home: &mut Home, camera_ids: &[ObjectId]) -> usize {
        let deleted_ids = camera_ids.iter().collect::<HashSet<_>>();
        let old_len = home.stored_cameras.len();
        home.stored_cameras
            .retain(|camera| !deleted_ids.contains(&camera.id));
        let deleted = old_len - home.stored_cameras.len();
        if deleted != 0 {
            home.modified = true;
        }
        deleted
    }

    /// Returns the exact values displayed by Java's observer-camera dialog.
    pub fn observer_camera_modification(self, home: &Home) -> ObserverCameraModification {
        let elevation_adjusted = home.environment.observer_camera_elevation_adjusted;
        let selected_level_elevation = selected_level_elevation(home);
        ObserverCameraModification {
            x: home.observer_camera.x,
            y: home.observer_camera.y,
            elevation: if elevation_adjusted {
                home.observer_camera.z - selected_level_elevation.unwrap_or(0.0)
            } else {
                home.observer_camera.z
            },
            elevation_adjusted,
            yaw: home.observer_camera.yaw,
            pitch: home.observer_camera.pitch,
            field_of_view: home.observer_camera.field_of_view,
        }
    }

    pub fn observer_minimum_elevation(self, home: &Home) -> f32 {
        home.levels
            .first()
            .map_or(10.0, |level| 10.0 + level.elevation)
    }

    pub fn observer_elevation_adjustment_editable(self, home: &Home) -> bool {
        home.levels.len() > 1
    }

    /// Applies the observer dialog values with no undo edit. Only changing the
    /// environment's elevation-adjustment flag marks the home modified; pose
    /// attributes themselves are transient in Java's `HomeController`.
    pub fn modify_observer_camera(
        self,
        home: &mut Home,
        modification: &ObserverCameraModification,
    ) -> bool {
        let mut elevation = modification.elevation;
        if modification.elevation_adjusted
            && let Some(selected_level_elevation) = selected_level_elevation(home)
        {
            elevation += selected_level_elevation;
            elevation = elevation.max(self.observer_minimum_elevation(home));
        }
        let before = home.observer_camera.clone();
        let elevation_adjustment_changed =
            home.environment.observer_camera_elevation_adjusted != modification.elevation_adjusted;
        home.observer_camera.x = modification.x;
        home.observer_camera.y = modification.y;
        home.observer_camera.z = elevation;
        home.observer_camera.yaw = modification.yaw;
        home.observer_camera.pitch = modification.pitch;
        home.observer_camera.field_of_view = modification.field_of_view;
        home.environment.observer_camera_elevation_adjusted = modification.elevation_adjusted;
        if elevation_adjustment_changed {
            home.modified = true;
        }
        before != home.observer_camera || elevation_adjustment_changed
    }

    fn select_observer_camera_if_required(self, home: &mut Home) {
        if !self.observer_camera_selected_at_change {
            return;
        }
        let selection = home.selected_item_ids();
        if !self.editing_in_3d_view_enabled
            || selection.is_empty()
            || selection.len() == 1 && selection[0] == home.observer_camera.id
        {
            home.set_selected_items(vec![home.observer_camera.id.clone()]);
        }
    }
}

/// Action-state bridge for the fixed camera commands and the generated stored
/// point-of-view menu container.
pub struct CameraActionStateCoordinator;

impl CameraActionStateCoordinator {
    /// The Go-to-point-of-view entry is a runtime `HomePane` menu container,
    /// not a fixed `HomeView.ActionType`, so its enabled state is exposed
    /// separately from [`ActionStates`].
    pub fn go_to_point_of_view_enabled(home: &Home) -> bool {
        !home.stored_cameras.is_empty()
    }

    pub fn synchronize(home: &Home, states: &mut ActionStates) {
        let observer_active = home.active_camera == CameraKind::Observer;
        let has_stored_cameras = !home.stored_cameras.is_empty();
        states.set_enabled(ActionId::ViewFromTop, true);
        states.set_enabled(ActionId::ViewFromObserver, true);
        states.set_enabled(ActionId::ModifyObserver, observer_active);
        states.set_enabled(ActionId::StorePointOfView, true);
        states.set_enabled(ActionId::DeletePointsOfView, has_stored_cameras);
        states.set_enabled(ActionId::CreatePhotosAtPointsOfView, has_stored_cameras);
        states.set_selected(ActionId::ViewFromTop, !observer_active);
        states.set_selected(ActionId::ViewFromObserver, observer_active);
    }
}

fn active_camera(home: &Home) -> &Camera {
    match home.active_camera {
        CameraKind::Top => &home.top_camera,
        CameraKind::Observer => &home.observer_camera,
    }
}

fn active_camera_mut(home: &mut Home) -> &mut Camera {
    match home.active_camera {
        CameraKind::Top => &mut home.top_camera,
        CameraKind::Observer => &mut home.observer_camera,
    }
}

fn set_active_camera(home: &mut Home, kind: CameraKind) -> bool {
    if home.active_camera == kind {
        false
    } else {
        home.active_camera = kind;
        true
    }
}

fn same_camera_location(left: &Camera, right: &Camera) -> bool {
    left.x == right.x
        && left.y == right.y
        && left.z == right.z
        && left.pitch == right.pitch
        && left.yaw == right.yaw
        && left.field_of_view == right.field_of_view
        && left.time == right.time
        && left.lens == right.lens
        && left.renderer == right.renderer
        && left.projection_offset() == right.projection_offset()
}

fn same_recalled_attributes(left: &Camera, right: &Camera) -> bool {
    same_camera_location(left, right)
}

fn copy_recalled_attributes(target: &mut Camera, source: &Camera) {
    target.x = source.x;
    target.y = source.y;
    target.z = source.z;
    target.yaw = source.yaw;
    target.pitch = source.pitch;
    target.field_of_view = source.field_of_view;
    target.time = source.time;
    target.lens = source.lens;
    target.renderer.clone_from(&source.renderer);
    target
        .set_projection_offset(source.projection_offset())
        .expect("projected camera metadata is finite");
}

fn selected_level_elevation(home: &Home) -> Option<f32> {
    let selected_level_id = home.selected_level_id.as_ref()?;
    home.levels
        .iter()
        .find(|level| &level.id == selected_level_id)
        .map(|level| level.elevation)
}

/// Stateless implementation of the level-display branch in Java
/// `HomeController3D`.
pub struct Home3DLevelDisplayController;

impl Home3DLevelDisplayController {
    /// Switches to displaying every level. Repeated selection of the already
    /// active mode is a no-op, just like `HomeEnvironment`'s Java setter.
    pub fn display_all_levels(home: &mut Home) -> bool {
        Self::set_all_levels_visible(home, true)
    }

    /// Switches to displaying the selected level and every level below it.
    pub fn display_selected_level(home: &mut Home) -> bool {
        Self::set_all_levels_visible(home, false)
    }

    /// Mirrors the `Home.Property.SELECTED_LEVEL` listener installed by Java
    /// `HomeController3D`. UI coordinators should call this after changing the
    /// selected level when no model event bridge is installed.
    pub fn selected_level_changed(home: &mut Home) {
        update_level_visibility(home);
    }

    fn set_all_levels_visible(home: &mut Home, all_levels_visible: bool) -> bool {
        if home.environment.all_levels_visible == all_levels_visible {
            return false;
        }
        home.environment.all_levels_visible = all_levels_visible;
        update_level_visibility(home);
        true
    }
}

/// Narrow bridge from level/controller state to the three fixed actions whose
/// state Java refreshes from `enableLevelActions` and `HomePane` listeners.
pub struct LevelActionStateCoordinator;

impl LevelActionStateCoordinator {
    pub fn synchronize(home: &Home, modification_state: bool, states: &mut ActionStates) {
        let multiple_levels = home.levels.len() > 1;
        states.set_enabled(
            ActionId::SelectAllAtAllLevels,
            !modification_state && multiple_levels,
        );
        states.set_enabled(ActionId::DisplayAllLevels, multiple_levels);
        states.set_enabled(ActionId::DisplaySelectedLevel, multiple_levels);
        states.set_selected(
            ActionId::DisplayAllLevels,
            home.environment.all_levels_visible,
        );
        states.set_selected(
            ActionId::DisplaySelectedLevel,
            !home.environment.all_levels_visible,
        );
    }
}

fn update_level_visibility(home: &mut Home) {
    let mut visible = true;
    for level in &mut home.levels {
        level.visible = visible;
        if home.selected_level_id.as_ref() == Some(&level.id)
            && !home.environment.all_levels_visible
        {
            visible = false;
        }
    }
}

/// Stateless implementation of the observer branch in `HomeController3D`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObserverCameraController {
    maximum_elevation_cm: f32,
}

impl Default for ObserverCameraController {
    fn default() -> Self {
        Self::new(DEFAULT_MAXIMUM_ELEVATION_CM)
    }
}

impl ObserverCameraController {
    pub fn new(maximum_elevation_cm: f32) -> Self {
        assert!(maximum_elevation_cm.is_finite() && maximum_elevation_cm >= 10.0);
        Self {
            maximum_elevation_cm,
        }
    }

    /// Moves in the camera yaw direction. Positive deltas match Java's
    /// `moveCamera`: `x -= sin(yaw) * delta`, `y += cos(yaw) * delta`.
    pub fn move_forward(self, home: &mut Home, delta_cm: f32) {
        let camera = &mut home.observer_camera;
        camera.x -= camera.yaw.sin() * delta_cm;
        camera.y += camera.yaw.cos() * delta_cm;
    }

    /// Strafes sideways with Java's sign convention.
    pub fn move_sideways(self, home: &mut Home, delta_cm: f32) {
        let camera = &mut home.observer_camera;
        camera.x -= camera.yaw.cos() * delta_cm;
        camera.y -= camera.yaw.sin() * delta_cm;
    }

    /// Maps a grab-style screen-plane drag to Java's observer-camera
    /// translation operations. Positive horizontal values drag the scene
    /// right, and positive vertical values drag it down.
    pub fn pan_from_drag(self, home: &mut Home, horizontal_drag_cm: f32, vertical_drag_cm: f32) {
        self.move_sideways(home, -horizontal_drag_cm);
        self.elevate(home, vertical_drag_cm);
    }

    pub fn elevate(self, home: &mut Home, delta_cm: f32) {
        let minimum = home
            .levels
            .first()
            .map_or(10.0, |level| 10.0 + level.elevation);
        home.observer_camera.z =
            (home.observer_camera.z + delta_cm).clamp(minimum, self.maximum_elevation_cm);
    }

    pub fn rotate_yaw(self, home: &mut Home, delta_radians: f32) {
        home.observer_camera.yaw += delta_radians;
    }

    pub fn rotate_pitch(self, home: &mut Home, delta_radians: f32) {
        home.observer_camera.pitch = (home.observer_camera.pitch + delta_radians)
            .clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    }

    pub fn modify_field_of_view(self, home: &mut Home, delta_radians: f32) {
        const MINIMUM: f32 = 2.0_f32.to_radians();
        const MAXIMUM: f32 = 120.0_f32.to_radians();
        home.observer_camera.field_of_view =
            (home.observer_camera.field_of_view + delta_radians).clamp(MINIMUM, MAXIMUM);
    }
}

/// Minimum plan footprint Java's `TopCameraState` enforces (its private
/// `MIN_WIDTH`/`MIN_DEPTH`/`MIN_HEIGHT` constants) once a home has walls and
/// no selection narrows the aerial view.
const AERIAL_VIEW_MIN_WIDTH_CM: f32 = 100.0;
const AERIAL_VIEW_MIN_DEPTH_CM: f32 = AERIAL_VIEW_MIN_WIDTH_CM;
const AERIAL_VIEW_MIN_HEIGHT_CM: f32 = 20.0;
// Allow close inspection inside the home bounds while keeping a positive
// orbit radius beyond the live renderers' near clipping planes.
const AERIAL_VIEW_MIN_DISTANCE_CM: f32 = 20.0;
/// Lowest elevation of the aerial camera's look-at center. The camera never
/// sits below that center because its pitch stays within `0..=PI/2`, so this
/// keeps it above the ground (elevation 0) with the same 10 cm clearance the
/// observer camera keeps, and panning can't sink the view under the ground.
const AERIAL_VIEW_MIN_CENTER_ELEVATION_CM: f32 = 10.0;

/// Explicit translation of the aerial camera's look-at center away from the
/// Java-computed home or selection bounds center.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TopCameraPan {
    offset_cm: [f32; 3],
}

impl TopCameraPan {
    pub const ZERO: Self = Self {
        offset_cm: [0.0; 3],
    };

    pub fn from_offset_cm(offset_cm: [f32; 3]) -> Self {
        assert!(offset_cm.iter().all(|component| component.is_finite()));
        Self { offset_cm }
    }

    pub const fn offset_cm(self) -> [f32; 3] {
        self.offset_cm
    }

    /// Clamps the offset to the bounds' maximum camera distance, then lifts it
    /// so panning never lowers the center below
    /// [`AERIAL_VIEW_MIN_CENTER_ELEVATION_CM`]. A home whose own center sits
    /// lower than that keeps it, so an unpanned view never jumps.
    fn clamped_to(self, bounds: &AerialViewBounds) -> Self {
        let (_, maximum) = camera_interval_to_aerial_view_center(bounds);
        let length_squared = self
            .offset_cm
            .iter()
            .map(|component| component * component)
            .sum::<f32>();
        let mut offset_cm = if length_squared <= maximum * maximum {
            self.offset_cm
        } else {
            let scale = maximum / length_squared.sqrt();
            self.offset_cm.map(|component| component * scale)
        };
        let lowest_offset = (AERIAL_VIEW_MIN_CENTER_ELEVATION_CM - bounds.center()[2]).min(0.0);
        offset_cm[2] = offset_cm[2].max(lowest_offset);
        Self { offset_cm }
    }
}

/// Axis-aligned box mirroring `TopCameraState`'s
/// `aerialViewBoundsLowerPoint`/`aerialViewBoundsUpperPoint` fields.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AerialViewBounds {
    lower: [f32; 3],
    upper: [f32; 3],
}

impl AerialViewBounds {
    fn center(self) -> [f32; 3] {
        [
            (self.lower[0] + self.upper[0]) / 2.0,
            (self.lower[1] + self.upper[1]) / 2.0,
            (self.lower[2] + self.upper[2]) / 2.0,
        ]
    }
}

/// Mirrors `TopCameraState.updateAerialViewBounds`: grows the running box (or
/// starts it) so it includes the point `(x, y)` between elevations `min_z`
/// and `max_z`.
fn extend_aerial_view_bounds(
    bounds: &mut Option<AerialViewBounds>,
    x: f32,
    y: f32,
    min_z: f32,
    max_z: f32,
) {
    match bounds {
        None => {
            *bounds = Some(AerialViewBounds {
                lower: [x, y, min_z],
                upper: [x, y, max_z],
            });
        }
        Some(bounds) => {
            bounds.lower[0] = bounds.lower[0].min(x);
            bounds.upper[0] = bounds.upper[0].max(x);
            bounds.lower[1] = bounds.lower[1].min(y);
            bounds.upper[1] = bounds.upper[1].max(y);
            bounds.lower[2] = bounds.lower[2].min(min_z);
            bounds.upper[2] = bounds.upper[2].max(max_z);
        }
    }
}

fn level_by_id<'a>(home: &'a Home, id: &ObjectId) -> Option<&'a Level> {
    home.levels.iter().find(|level| &level.id == id)
}

/// Mirrors `TopCameraState.isItemAtVisibleLevel`: an item with no level is
/// always visible; otherwise its level must be both viewable and visible.
fn is_level_visible(home: &Home, level_id: Option<&ObjectId>) -> bool {
    match level_id.and_then(|id| level_by_id(home, id)) {
        None => true,
        Some(level) => level.viewable && level.visible,
    }
}

fn level_elevation(home: &Home, level_id: Option<&ObjectId>) -> f32 {
    level_id
        .and_then(|id| level_by_id(home, id))
        .map_or(0.0, |level| level.elevation)
}

/// Mirrors `HomePieceOfFurniture.getGroundElevation()`.
fn furniture_ground_elevation(home: &Home, piece: &HomePieceOfFurniture) -> f32 {
    piece.elevation + level_elevation(home, piece.level_id.as_ref())
}

/// Mirrors `Polyline.getGroundElevation()`.
fn polyline_ground_elevation(home: &Home, polyline: &Polyline) -> f32 {
    polyline.elevation.unwrap_or(0.0) + level_elevation(home, polyline.level_id.as_ref())
}

/// Mirrors `Label.getGroundElevation()`.
fn label_ground_elevation(home: &Home, label: &Label) -> f32 {
    label.elevation + level_elevation(home, label.level_id.as_ref())
}

/// Approximates a wall's plan footprint as the unjoined rectangle around its
/// centerline: the four corners offset by half the thickness perpendicular to
/// the wall direction, without the miter joins Java's `Wall.getPoints()`
/// applies against neighboring walls and without arc rounding. The aerial
/// camera only uses this to frame the home, where being off by at most half a
/// wall's thickness at a join is imperceptible.
fn wall_plan_corners(wall: &Wall) -> [(f32, f32); 4] {
    let angle = (wall.y_end - wall.y_start).atan2(wall.x_end - wall.x_start);
    let (sin, cos) = angle.sin_cos();
    let dx = sin * wall.thickness / 2.0;
    let dy = cos * wall.thickness / 2.0;
    [
        (wall.x_start + dx, wall.y_start - dy),
        (wall.x_end + dx, wall.y_end - dy),
        (wall.x_end - dx, wall.y_end + dy),
        (wall.x_start - dx, wall.y_start + dy),
    ]
}

/// Mirrors `TopCameraState.updateAerialViewBoundsFromHomeBounds`: frames every
/// wall/piece of furniture/room/polyline/dimension line/label at a visible
/// level, restricted to the current selection when `centered_on_selection` is
/// true and at least one qualifying item is selected (Java's `selectionEmpty`
/// test). Falls back to a default 100x100x20 cm box when nothing qualifies at
/// all, and (matching Java) grows plan bounds to at least 100x100 cm and
/// height bounds to at least 20 cm whenever the unrestricted home contains
/// visible walls.
fn compute_aerial_view_bounds(home: &Home, centered_on_selection: bool) -> AerialViewBounds {
    let selected: HashSet<&ObjectId> = if centered_on_selection {
        home.selected_item_ids().iter().collect()
    } else {
        HashSet::new()
    };

    let any_selected_and_qualifying = centered_on_selection
        && (home.walls.iter().any(|wall| {
            selected.contains(&wall.id) && is_level_visible(home, wall.level_id.as_ref())
        }) || home.furniture.iter().any(|piece| {
            selected.contains(&piece.id)
                && piece.visible
                && is_level_visible(home, piece.level_id.as_ref())
        }) || home.rooms.iter().any(|room| {
            selected.contains(&room.id) && is_level_visible(home, room.level_id.as_ref())
        }) || home.polylines.iter().any(|polyline| {
            selected.contains(&polyline.id)
                && polyline.elevation.is_some()
                && is_level_visible(home, polyline.level_id.as_ref())
        }) || home.dimension_lines.iter().any(|line| {
            selected.contains(&line.id)
                && line.visible_in_3d
                && is_level_visible(home, line.level_id.as_ref())
        }) || home.labels.iter().any(|label| {
            selected.contains(&label.id)
                && label.pitch.is_some()
                && is_level_visible(home, label.level_id.as_ref())
        }));
    let selection_empty = !any_selected_and_qualifying;

    let mut bounds = None;
    let mut contains_visible_walls = false;

    for wall in &home.walls {
        if !(selection_empty || selected.contains(&wall.id))
            || !is_level_visible(home, wall.level_id.as_ref())
        {
            continue;
        }
        contains_visible_walls = true;
        let wall_elevation = level_elevation(home, wall.level_id.as_ref());
        let min_z = if selection_empty { 0.0 } else { wall_elevation };
        let mut max_z = wall_elevation + wall.height.unwrap_or(home.wall_height);
        if let Some(height_at_end) = wall.height_at_end {
            max_z = max_z.max(wall_elevation + height_at_end);
        }
        for (x, y) in wall_plan_corners(wall) {
            extend_aerial_view_bounds(&mut bounds, x, y, min_z, max_z);
        }
    }

    for piece in &home.furniture {
        if !(selection_empty || selected.contains(&piece.id))
            || !(piece.visible && is_level_visible(home, piece.level_id.as_ref()))
        {
            continue;
        }
        let ground_elevation = furniture_ground_elevation(home, piece);
        let height_in_plan = piece.height_in_plan.unwrap_or(piece.height);
        let (min_z, max_z) = if selection_empty {
            (
                ground_elevation.max(0.0),
                (ground_elevation + height_in_plan).max(0.0),
            )
        } else {
            (ground_elevation, ground_elevation + height_in_plan)
        };
        for point in piece.points() {
            extend_aerial_view_bounds(&mut bounds, point.x, point.y, min_z, max_z);
        }
    }

    for room in &home.rooms {
        if !(selection_empty || selected.contains(&room.id))
            || !is_level_visible(home, room.level_id.as_ref())
        {
            continue;
        }
        let (mut min_z, mut max_z) = (0.0, AERIAL_VIEW_MIN_HEIGHT_CM);
        if let Some(level) = room.level_id.as_ref().and_then(|id| level_by_id(home, id)) {
            min_z = level.elevation - level.floor_thickness;
            max_z = level.elevation;
            if selection_empty {
                min_z = min_z.max(0.0);
                max_z = max_z.max(AERIAL_VIEW_MIN_HEIGHT_CM);
            }
        }
        for point in &room.points {
            extend_aerial_view_bounds(&mut bounds, point.x, point.y, min_z, max_z);
        }
    }

    for polyline in &home.polylines {
        if !(selection_empty || selected.contains(&polyline.id))
            || !(polyline.elevation.is_some() && is_level_visible(home, polyline.level_id.as_ref()))
        {
            continue;
        }
        let ground_elevation = polyline_ground_elevation(home, polyline);
        let (min_z, max_z) = if selection_empty {
            (
                ground_elevation.max(0.0),
                ground_elevation.max(AERIAL_VIEW_MIN_HEIGHT_CM),
            )
        } else {
            (ground_elevation, ground_elevation)
        };
        for point in &polyline.points {
            extend_aerial_view_bounds(&mut bounds, point.x, point.y, min_z, max_z);
        }
    }

    for line in &home.dimension_lines {
        if !(selection_empty || selected.contains(&line.id))
            || !(line.visible_in_3d && is_level_visible(home, line.level_id.as_ref()))
        {
            continue;
        }
        let line_level_elevation = level_elevation(home, line.level_id.as_ref());
        let (min_z, max_z) = if selection_empty {
            (
                (line_level_elevation + line.elevation_start).max(0.0),
                (line_level_elevation + line.elevation_end).max(AERIAL_VIEW_MIN_HEIGHT_CM),
            )
        } else {
            (
                line_level_elevation + line.elevation_start,
                line_level_elevation + line.elevation_end,
            )
        };
        for (x, y) in [(line.x_start, line.y_start), (line.x_end, line.y_end)] {
            extend_aerial_view_bounds(&mut bounds, x, y, min_z, max_z);
        }
    }

    for label in &home.labels {
        if !(selection_empty || selected.contains(&label.id))
            || !(label.pitch.is_some() && is_level_visible(home, label.level_id.as_ref()))
        {
            continue;
        }
        let ground_elevation = label_ground_elevation(home, label);
        let (min_z, max_z) = if selection_empty {
            (
                ground_elevation.max(0.0),
                ground_elevation.max(AERIAL_VIEW_MIN_HEIGHT_CM),
            )
        } else {
            (ground_elevation, ground_elevation)
        };
        extend_aerial_view_bounds(&mut bounds, label.x, label.y, min_z, max_z);
    }

    if selection_empty && let Some(terrain) = home.presented_terrain() {
        let current = sh3d_terrain::evaluate_cached(terrain);
        let (evaluation, surface) = match terrain.display.active_target {
            TerrainTarget::Existing => current
                .existing
                .as_ref()
                .map(|surface| (current.clone(), surface.clone())),
            TerrainTarget::Proposed => current
                .proposed
                .as_ref()
                .map(|surface| (current.clone(), surface.clone()))
                .or_else(|| {
                    let evaluation = sh3d_terrain::last_valid_evaluation(terrain)?;
                    let surface = evaluation.proposed.clone()?;
                    Some((evaluation, surface))
                })
                .or_else(|| {
                    current
                        .existing
                        .as_ref()
                        .map(|surface| (current.clone(), surface.clone()))
                }),
        }
        .unzip();
        if let Some(surface) = surface {
            for point in &surface.mesh().vertices {
                extend_aerial_view_bounds(
                    &mut bounds,
                    point.x as f32,
                    point.y as f32,
                    point.z as f32,
                    point.z as f32,
                );
            }
            if terrain.display.edge_skirt
                && let Some(base) = terrain.display.skirt_base_cm.or_else(|| {
                    surface
                        .elevation_range()
                        .map(|(minimum, _)| minimum - 100.0)
                })
            {
                for point in &surface.mesh().vertices {
                    extend_aerial_view_bounds(
                        &mut bounds,
                        point.x as f32,
                        point.y as f32,
                        base as f32,
                        point.z as f32,
                    );
                }
            }
        }
        if terrain.display.show_retaining_walls
            && let Some(evaluation) = evaluation
        {
            for wall in &evaluation.retaining_walls {
                for triangle in &wall.body {
                    for point in triangle {
                        extend_aerial_view_bounds(
                            &mut bounds,
                            point.x as f32,
                            point.y as f32,
                            point.z as f32,
                            point.z as f32,
                        );
                    }
                }
            }
        }
    }

    let Some(mut bounds) = bounds else {
        return AerialViewBounds {
            lower: [0.0, 0.0, 0.0],
            upper: [
                AERIAL_VIEW_MIN_WIDTH_CM,
                AERIAL_VIEW_MIN_DEPTH_CM,
                AERIAL_VIEW_MIN_HEIGHT_CM,
            ],
        };
    };
    if contains_visible_walls && selection_empty {
        if AERIAL_VIEW_MIN_WIDTH_CM > bounds.upper[0] - bounds.lower[0] {
            let center = (bounds.lower[0] + bounds.upper[0]) / 2.0;
            bounds.lower[0] = center - AERIAL_VIEW_MIN_WIDTH_CM / 2.0;
            bounds.upper[0] = bounds.lower[0] + AERIAL_VIEW_MIN_WIDTH_CM;
        }
        if AERIAL_VIEW_MIN_DEPTH_CM > bounds.upper[1] - bounds.lower[1] {
            let center = (bounds.lower[1] + bounds.upper[1]) / 2.0;
            bounds.lower[1] = center - AERIAL_VIEW_MIN_DEPTH_CM / 2.0;
            bounds.upper[1] = bounds.lower[1] + AERIAL_VIEW_MIN_DEPTH_CM;
        }
        if AERIAL_VIEW_MIN_HEIGHT_CM > bounds.upper[2] - bounds.lower[2] {
            let center = (bounds.lower[2] + bounds.upper[2]) / 2.0;
            bounds.lower[2] = center - AERIAL_VIEW_MIN_HEIGHT_CM / 2.0;
            bounds.upper[2] = bounds.lower[2] + AERIAL_VIEW_MIN_HEIGHT_CM;
        }
    }
    bounds
}

/// Mirrors `TopCameraState.getCameraToAerialViewCenterDistance`.
fn camera_to_aerial_view_center_distance(camera: &Camera, bounds: &AerialViewBounds) -> f32 {
    let center = bounds.center();
    let dx = center[0] - camera.x;
    let dy = center[1] - camera.y;
    let dz = center[2] - camera.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Mirrors `TopCameraState.updateCameraIntervalToAerialViewCenter`, returning
/// `(minDistanceToAerialViewCenter, maxDistanceToAerialViewCenter)`.
fn camera_interval_to_aerial_view_center(bounds: &AerialViewBounds) -> (f32, f32) {
    let width = bounds.upper[0] - bounds.lower[0];
    let depth = bounds.upper[1] - bounds.lower[1];
    let height = bounds.upper[2] - bounds.lower[2];
    let half_diagonal = (width * width + depth * depth + height * height).sqrt() / 2.0;
    let min_distance = half_diagonal * 1.05;
    let max_distance = (5.0 * min_distance).max(5000.0);
    (min_distance, max_distance)
}

/// Stateless implementation of the aerial-view branch in Java
/// `HomeController3D` (its `TopCameraState` inner class). Java caches the
/// aerial view bounds and re-derives them incrementally behind property
/// listeners on every wall/furniture/room/polyline/dimension
/// line/label/level; this recomputes them from the live `Home` on every call
/// instead, which is equivalent as long as nothing else mutates the home
/// between an input event and applying it here -- true for every mouse-drag,
/// wheel, or "go to camera" action.
///
/// Unlike [`ObserverCameraController`], `TopCameraState` in Java doesn't
/// override `moveCameraSideways`, `elevateCamera` or `modifyFieldOfView`, so
/// those three Java actions have no effect while the aerial (top) camera is
/// active. [`TopCameraController::pan_from_drag`] is an explicit Rust UI
/// extension which translates the look-at center. Zoom extends Java's range
/// to a fixed 20 cm minimum orbit distance, independent of the home bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopCameraController {
    aerial_view_centered_on_selection_enabled: bool,
    pan: TopCameraPan,
}

impl Default for TopCameraController {
    /// `DefaultUserPreferences` ships `aerialViewCenteredOnSelectionEnabled = false`.
    fn default() -> Self {
        Self::new(false)
    }
}

impl TopCameraController {
    pub const fn new(aerial_view_centered_on_selection_enabled: bool) -> Self {
        Self {
            aerial_view_centered_on_selection_enabled,
            pan: TopCameraPan::ZERO,
        }
    }

    pub const fn with_pan(
        aerial_view_centered_on_selection_enabled: bool,
        pan: TopCameraPan,
    ) -> Self {
        Self {
            aerial_view_centered_on_selection_enabled,
            pan,
        }
    }

    /// Re-centers the top camera on the current aerial view bounds, at its
    /// current distance to that center re-clamped to the extended zoom
    /// interval. Follows the non-selection-change branch of
    /// `TopCameraState.updateCameraFromHomeBounds`, which is what Java replays
    /// from `enter()` and from every wall/furniture/room/polyline/dimension
    /// line/label/level property or collection listener.
    /// `first_piece_of_furniture_added_to_empty_home` mirrors the flag Java's
    /// furniture-collection listener passes when a single piece has just been
    /// added to a home with no walls or rooms yet, further capping the
    /// distance to 3x Java's framing distance so the whole piece remains visible.
    pub fn update_camera_from_home_bounds(
        self,
        home: &mut Home,
        first_piece_of_furniture_added_to_empty_home: bool,
    ) {
        let bounds = self.aerial_view_bounds(home);
        let distance = self.camera_to_view_center_distance(&home.top_camera, &bounds);
        self.place_camera_at(
            home,
            &bounds,
            distance,
            first_piece_of_furniture_added_to_empty_home,
        );
    }

    /// Zooms toward (`delta_cm > 0`) or away from (`delta_cm < 0`) the aerial
    /// view center. Mirrors `TopCameraState.moveCamera`, which multiplies the
    /// raw delta received by `HomeController3D.moveCamera` by 5 -- unlike the
    /// observer camera's `moveCamera`, which uses the raw delta directly.
    pub fn move_camera(self, home: &mut Home, delta_cm: f32) {
        let bounds = self.aerial_view_bounds(home);
        let distance =
            self.camera_to_view_center_distance(&home.top_camera, &bounds) - delta_cm * 5.0;
        self.place_camera_at(home, &bounds, distance, false);
    }

    /// Turns the camera around the aerial view center at a constant pitch and
    /// ground-level distance. Mirrors `TopCameraState.rotateCameraYaw`.
    pub fn rotate_yaw(self, home: &mut Home, delta_radians: f32) {
        let bounds = self.aerial_view_bounds(home);
        let camera = &home.top_camera;
        let new_yaw = camera.yaw + delta_radians;
        let distance_to_center_at_ground_level =
            self.camera_to_view_center_distance(camera, &bounds) * camera.pitch.cos();
        let center = self.view_center(&bounds);
        let camera = &mut home.top_camera;
        camera.yaw = new_yaw;
        camera.x = center[0] + new_yaw.sin() * distance_to_center_at_ground_level;
        camera.y = center[1] - new_yaw.cos() * distance_to_center_at_ground_level;
    }

    /// Tilts the camera between a horizontal view (pitch 0) and looking
    /// straight down (pitch PI/2), keeping the same 3D distance to the aerial
    /// view center and the current yaw. Mirrors
    /// `TopCameraState.rotateCameraPitch`.
    pub fn rotate_pitch(self, home: &mut Home, delta_radians: f32) {
        let bounds = self.aerial_view_bounds(home);
        let camera = &home.top_camera;
        let new_pitch = (camera.pitch + delta_radians).clamp(0.0, std::f32::consts::FRAC_PI_2);
        let distance_to_center = self.camera_to_view_center_distance(camera, &bounds);
        let distance_to_center_at_ground_level = distance_to_center * new_pitch.cos();
        let yaw = camera.yaw;
        let center = self.view_center(&bounds);
        let camera = &mut home.top_camera;
        camera.pitch = new_pitch;
        camera.x = center[0] + yaw.sin() * distance_to_center_at_ground_level;
        camera.y = center[1] - yaw.cos() * distance_to_center_at_ground_level;
        camera.z = center[2] + distance_to_center * new_pitch.sin();
    }

    /// Translates the aerial look-at center in the camera's screen plane and
    /// moves the camera by the same amount. Values use grab-style drag signs:
    /// positive horizontal drags move the scene right; positive vertical
    /// drags move it down.
    ///
    /// The returned offset is clamped to the aerial bounds' Java maximum
    /// camera distance, keeping the translated center within a finite radius
    /// of the home, and never lowers the center below
    /// [`AERIAL_VIEW_MIN_CENTER_ELEVATION_CM`], so the camera stays above the
    /// ground. Callers should retain it and construct subsequent
    /// controllers with [`TopCameraController::with_pan`].
    pub fn pan_from_drag(
        self,
        home: &mut Home,
        horizontal_drag_cm: f32,
        vertical_drag_cm: f32,
    ) -> TopCameraPan {
        let bounds = self.aerial_view_bounds(home);
        let previous = self.pan.clamped_to(&bounds);
        let camera = &home.top_camera;
        let (sin_yaw, cos_yaw) = camera.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = camera.pitch.sin_cos();
        let right = [-cos_yaw, -sin_yaw, 0.0];
        let up = [-sin_yaw * sin_pitch, cos_yaw * sin_pitch, cos_pitch];
        let translation = [
            -right[0] * horizontal_drag_cm + up[0] * vertical_drag_cm,
            -right[1] * horizontal_drag_cm + up[1] * vertical_drag_cm,
            -right[2] * horizontal_drag_cm + up[2] * vertical_drag_cm,
        ];
        let requested = TopCameraPan::from_offset_cm([
            previous.offset_cm[0] + translation[0],
            previous.offset_cm[1] + translation[1],
            previous.offset_cm[2] + translation[2],
        ]);
        let pan = requested.clamped_to(&bounds);
        let actual_translation = [
            pan.offset_cm[0] - previous.offset_cm[0],
            pan.offset_cm[1] - previous.offset_cm[1],
            pan.offset_cm[2] - previous.offset_cm[2],
        ];
        let camera = &mut home.top_camera;
        camera.x += actual_translation[0];
        camera.y += actual_translation[1];
        camera.z += actual_translation[2];
        pan
    }

    pub fn distance_to_view_center(self, home: &Home) -> f32 {
        let bounds = self.aerial_view_bounds(home);
        self.camera_to_view_center_distance(&home.top_camera, &bounds)
    }

    /// Copies the given camera's pose, time, lens and renderer onto the top
    /// camera, then re-centers it on the current aerial view bounds. Mirrors
    /// `TopCameraState.goToCamera`, which calls
    /// `updateCameraFromHomeBounds(false, false)` right after `setCamera`.
    pub fn go_to_camera(self, home: &mut Home, camera: &Camera) {
        copy_recalled_attributes(&mut home.top_camera, camera);
        self.update_camera_from_home_bounds(home, false);
    }

    fn aerial_view_bounds(self, home: &Home) -> AerialViewBounds {
        compute_aerial_view_bounds(home, self.aerial_view_centered_on_selection_enabled)
    }

    fn view_center(self, bounds: &AerialViewBounds) -> [f32; 3] {
        let center = bounds.center();
        let offset = self.pan.clamped_to(bounds).offset_cm;
        [
            center[0] + offset[0],
            center[1] + offset[1],
            center[2] + offset[2],
        ]
    }

    fn camera_to_view_center_distance(self, camera: &Camera, bounds: &AerialViewBounds) -> f32 {
        let center = self.view_center(bounds);
        if center == bounds.center() {
            return camera_to_aerial_view_center_distance(camera, bounds);
        }
        let dx = center[0] - camera.x;
        let dy = center[1] - camera.y;
        let dz = center[2] - camera.z;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// Places the camera at the current yaw/pitch with an extended zoom range.
    /// Java's bounds-based distance still controls initial furniture framing
    /// and the maximum zoom-out distance, but no longer prevents close zoom.
    fn place_camera_at(
        self,
        home: &mut Home,
        bounds: &AerialViewBounds,
        distance_to_center: f32,
        first_piece_of_furniture_added_to_empty_home: bool,
    ) {
        let (framing_distance, max_distance) = camera_interval_to_aerial_view_center(bounds);
        let mut distance_to_center =
            distance_to_center.clamp(AERIAL_VIEW_MIN_DISTANCE_CM, max_distance);
        if first_piece_of_furniture_added_to_empty_home {
            distance_to_center =
                distance_to_center.min((3.0 * framing_distance).max(AERIAL_VIEW_MIN_DISTANCE_CM));
        }
        let center = self.view_center(bounds);
        let camera = &mut home.top_camera;
        // A recalled or stored camera may look up; the aerial camera stays
        // between horizontal and straight down, so it can't dip below the
        // look-at center and therefore below the ground.
        camera.pitch = camera.pitch.clamp(0.0, std::f32::consts::FRAC_PI_2);
        let distance_to_center_at_ground_level = distance_to_center * camera.pitch.cos();
        camera.x = center[0] + camera.yaw.sin() * distance_to_center_at_ground_level;
        camera.y = center[1] - camera.yaw.cos() * distance_to_center_at_ground_level;
        camera.z = center[2] + camera.pitch.sin() * distance_to_center;
    }
}

/// The factor Java's `HomeComponent3D` (a private `ANGLE_FACTOR` local
/// constant inside `addMouseListeners()`) multiplies X/Y pixel drag deltas by
/// to get yaw/pitch deltas in radians.
pub const DRAG_ANGLE_FACTOR: f32 = 0.005;

/// What a 3D-view mouse drag does to the active camera, independent of
/// whether the top or observer camera is active: Java computes the exact
/// same deltas in `HomeComponent3D` and forwards them to whichever
/// `CameraControllerState` is current. This intentionally excludes the
/// `controller.isEditingState()` furniture-dragging branch of Java's
/// `mouseDragged`, which belongs to the plan/editing controllers, not the
/// camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragCameraEffect {
    /// Feed `delta_cm` into `TopCameraController::move_camera` or
    /// `ObserverCameraController::move_forward` (whichever camera is active).
    Zoom { delta_cm: f32 },
    /// Feed both deltas into `rotate_yaw`/`rotate_pitch` on whichever camera
    /// controller is active.
    Rotate {
        yaw_delta_radians: f32,
        pitch_delta_radians: f32,
    },
}

/// Mirrors the branch Java's `HomeComponent3D.addMouseListeners()` takes in
/// `mouseDragged` once `controller.isEditingState()` is false:
/// `ev.isAltDown() || (SwingUtilities.isMiddleMouseButton(ev) && Boolean.getBoolean("com.eteks.sweethome3d.interpretMiddleButtonAsLeftButtonWithAltKey"))`.
/// `dx_pixels`/`dy_pixels` are the raw `current - previous` pointer-position
/// deltas in pixels; `middle_button_zoom_shortcut` should be true when the
/// dragged button is the middle button and the frontend wants to honor Java's
/// optional (default-disabled) system property that treats it like
/// Alt+left-button.
pub fn drag_camera_effect(
    dx_pixels: f32,
    dy_pixels: f32,
    alt_down: bool,
    shift_down: bool,
    middle_button_zoom_shortcut: bool,
) -> DragCameraEffect {
    if alt_down || middle_button_zoom_shortcut {
        DragCameraEffect::Zoom {
            delta_cm: drag_zoom_delta(dy_pixels, shift_down),
        }
    } else {
        let (yaw_delta_radians, pitch_delta_radians) =
            drag_rotate_deltas(dx_pixels, dy_pixels, shift_down);
        DragCameraEffect::Rotate {
            yaw_delta_radians,
            pitch_delta_radians,
        }
    }
}

/// Mirrors the Alt-drag branch of Java `HomeComponent3D`'s `mouseDragged`:
/// `float delta = 1.25f * (yLastMouseMove - ev.getY()); if (shiftDown) delta *= 5;`
/// `dy_pixels` is `current.y - previous.y`; the sign flip below reproduces
/// Java's `yLastMouseMove - ev.getY()`. The result is the `delta` argument to
/// feed into `TopCameraController::move_camera` /
/// `ObserverCameraController::move_forward`.
pub fn drag_zoom_delta(dy_pixels: f32, shift_down: bool) -> f32 {
    let mut delta = 1.25 * -dy_pixels;
    if shift_down {
        delta *= 5.0;
    }
    delta
}

/// Mirrors the default (non-Alt) drag branch of Java `HomeComponent3D`'s
/// `mouseDragged`:
/// `final float ANGLE_FACTOR = 0.005f;`
/// `float yawDelta = ANGLE_FACTOR * (ev.getX() - xLastMouseMove); if (shiftDown) yawDelta *= 5;`
/// `float pitchDelta = ANGLE_FACTOR * (ev.getY() - yLastMouseMove);` (never
/// scaled by Shift, unlike yaw). `dx_pixels`/`dy_pixels` are
/// `current - previous` pointer-position deltas in pixels; the result is
/// `(yaw_delta_radians, pitch_delta_radians)`.
pub fn drag_rotate_deltas(dx_pixels: f32, dy_pixels: f32, shift_down: bool) -> (f32, f32) {
    let mut yaw_delta = DRAG_ANGLE_FACTOR * dx_pixels;
    if shift_down {
        yaw_delta *= 5.0;
    }
    let pitch_delta = DRAG_ANGLE_FACTOR * dy_pixels;
    (yaw_delta, pitch_delta)
}

/// Mirrors Java `HomeComponent3D`'s `mouseWheelListener.mouseWheelMoved`:
/// `float delta = -2.5f * ev.getWheelRotation(); if (shiftDown) delta *= 5;`
/// (the surrounding code comment claims a factor of 10, but the executed code
/// multiplies by 5). Positive `wheel_rotation` follows AWT's
/// `MouseWheelEvent.getWheelRotation()` convention (scrolling away from the
/// user / down). The result is the `delta` argument to feed into
/// `TopCameraController::move_camera` / `ObserverCameraController::move_forward`.
pub fn wheel_zoom_delta(wheel_rotation: f32, shift_down: bool) -> f32 {
    let mut delta = -2.5 * wheel_rotation;
    if shift_down {
        delta *= 5.0;
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlanEditController;
    use glam::Vec2;
    use sh3d_core::terrain::{
        ElevatedPoint, ElevationRegion, GradeSurface, GradingControl, GradingKind, PlanPath,
        PlanPoint, PlaneGrade, Profile, RetainingWall, Side, Terrain,
    };
    use sh3d_core::{CameraLens, DimensionLine, Level, PropertyValue, Room, Site};
    use sh3d_io::{read_home, read_home_xml};
    use sh3d_undo::ContextUndoHistory;
    use std::collections::BTreeMap;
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

    #[test]
    fn forward_and_sideways_match_java_yaw_signs() {
        let mut home = Home::default();
        home.observer_camera.x = 100.0;
        home.observer_camera.y = 200.0;
        home.observer_camera.yaw = std::f32::consts::FRAC_PI_2;
        let controller = ObserverCameraController::default();

        controller.move_forward(&mut home, 25.0);
        assert!((home.observer_camera.x - 75.0).abs() < 0.0001);
        assert!((home.observer_camera.y - 200.0).abs() < 0.0001);

        controller.move_sideways(&mut home, 10.0);
        assert!((home.observer_camera.x - 75.0).abs() < 0.0001);
        assert!((home.observer_camera.y - 190.0).abs() < 0.0001);
    }

    #[test]
    fn elevation_uses_first_level_and_length_unit_limits() {
        let mut home = Home::default();
        let first = Level {
            id: "level".into(),
            properties: BTreeMap::new(),
            name: "Level".into(),
            elevation: 150.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        home.levels.push(first);
        let controller = ObserverCameraController::new(500.0);

        home.observer_camera.z = 200.0;
        controller.elevate(&mut home, -1_000.0);
        assert_eq!(home.observer_camera.z, 160.0);
        controller.elevate(&mut home, 1_000.0);
        assert_eq!(home.observer_camera.z, 500.0);
    }

    #[test]
    fn observer_pan_maps_to_java_sideways_and_clamped_elevation() {
        let mut home = Home::default();
        home.levels.push(Level {
            id: "level".into(),
            properties: BTreeMap::new(),
            name: "Level".into(),
            elevation: 150.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        });
        home.observer_camera.x = 100.0;
        home.observer_camera.y = 200.0;
        home.observer_camera.z = 200.0;
        home.observer_camera.yaw = std::f32::consts::FRAC_PI_2;
        home.observer_camera.pitch = 0.3;
        let controller = ObserverCameraController::new(500.0);

        controller.pan_from_drag(&mut home, 10.0, 1_000.0);
        assert!((home.observer_camera.x - 100.0).abs() < 0.0001);
        assert!((home.observer_camera.y - 210.0).abs() < 0.0001);
        assert_eq!(home.observer_camera.z, 500.0);
        assert_eq!(home.observer_camera.yaw, std::f32::consts::FRAC_PI_2);
        assert_eq!(home.observer_camera.pitch, 0.3);

        controller.pan_from_drag(&mut home, 0.0, -1_000.0);
        assert_eq!(home.observer_camera.z, 160.0);
    }

    #[test]
    fn angles_and_field_of_view_use_java_clamps() {
        let mut home = Home::default();
        let controller = ObserverCameraController::default();

        controller.rotate_yaw(&mut home, 10.0);
        assert!(home.observer_camera.yaw > 10.0);
        controller.rotate_pitch(&mut home, 10.0);
        assert_eq!(home.observer_camera.pitch, std::f32::consts::FRAC_PI_2);
        controller.modify_field_of_view(&mut home, -10.0);
        assert_eq!(home.observer_camera.field_of_view, 2.0_f32.to_radians());
        controller.modify_field_of_view(&mut home, 10.0);
        assert_eq!(home.observer_camera.field_of_view, 120.0_f32.to_radians());
    }

    #[test]
    fn official_store_replaces_name_and_location_and_enforces_preference_limit() {
        let mut home = official_multilevel_home();
        assert_eq!(home.stored_cameras.len(), 5);
        let controller = Home3DCameraController::new(3);
        home.active_camera = CameraKind::Top;
        home.top_camera
            .properties
            .insert("camera-property".into(), PropertyValue::from("kept"));
        let replaced_id = home
            .stored_cameras
            .iter()
            .find(|camera| camera.name.as_deref() == Some("Corridor"))
            .unwrap()
            .id
            .clone();
        home.modified = false;
        let history = ContextUndoHistory::<Home>::new();

        let stored_id = controller.store_current_camera(&mut home, "Corridor");

        assert_eq!(home.stored_cameras.len(), 3);
        let stored = &home.stored_cameras[0];
        assert_eq!(stored.id, stored_id);
        assert_ne!(stored.id, home.top_camera.id);
        assert!(stored.id.as_str().starts_with("camera-"));
        assert_eq!(stored.name.as_deref(), Some("Corridor"));
        assert_eq!(stored.kind, CameraKind::Top);
        assert_eq!(stored.properties, home.top_camera.properties);
        assert!(same_camera_location(stored, &home.top_camera));
        assert!(
            !home
                .stored_cameras
                .iter()
                .any(|camera| camera.id == replaced_id)
        );
        assert!(home.modified);
        assert!(!history.can_undo());

        let same_location_id = home.stored_cameras[1].id.clone();
        let same_location = home.stored_cameras[1].clone();
        home.active_camera = same_location.kind;
        copy_recalled_attributes(active_camera_mut(&mut home), &same_location);
        home.modified = false;
        controller.store_current_camera(&mut home, "Different name");
        assert!(
            !home
                .stored_cameras
                .iter()
                .any(|camera| camera.id == same_location_id)
        );
        assert_eq!(
            home.stored_cameras[0].name.as_deref(),
            Some("Different name")
        );
        assert!(home.modified);
    }

    #[test]
    fn official_go_to_camera_copies_exact_attributes_and_reorders_by_identity() {
        let mut home = official_multilevel_home();
        let controller = Home3DCameraController::default();
        let target = home.stored_cameras[2].clone();
        assert_eq!(target.kind, CameraKind::Observer);
        let live_id = home.observer_camera.id.clone();
        let live_name = home.observer_camera.name.clone();
        let live_properties = home.observer_camera.properties.clone();
        let live_fixed_size = home.observer_camera.fixed_size;
        home.active_camera = CameraKind::Top;
        home.modified = false;

        assert!(
            controller
                .go_to_stored_camera(&mut home, &target.id)
                .unwrap()
        );
        assert_eq!(home.active_camera, CameraKind::Observer);
        assert!(same_recalled_attributes(&home.observer_camera, &target));
        assert_eq!(home.observer_camera.id, live_id);
        assert_eq!(home.observer_camera.name, live_name);
        assert_eq!(home.observer_camera.properties, live_properties);
        assert_eq!(home.observer_camera.fixed_size, live_fixed_size);
        assert_eq!(home.stored_cameras[0].id, target.id);
        assert!(home.modified);

        home.modified = false;
        assert!(
            !controller
                .go_to_stored_camera(&mut home, &target.id)
                .unwrap()
        );
        assert!(!home.modified);
    }

    #[test]
    fn stored_camera_shift_is_distinct_and_recall_preserves_unrelated_live_properties() {
        let controller = Home3DCameraController::default();
        let mut home = Home::default();
        home.active_camera = CameraKind::Observer;
        home.observer_camera.properties.insert("owner".into(), "live".into());
        let centered_id = controller.store_current_camera(&mut home, "Centered");
        home.observer_camera.set_projection_offset([0.125, -0.25]).unwrap();
        let shifted_id = controller.store_current_camera(&mut home, "Shifted");
        assert_eq!(home.stored_cameras.len(), 2);
        home.stored_cameras[0].properties.insert("owner".into(), "stored".into());
        home.observer_camera.set_projection_offset([0.0; 2]).unwrap();
        assert!(controller.go_to_stored_camera(&mut home, &shifted_id).unwrap());
        assert_eq!(home.observer_camera.projection_offset(), [0.125, -0.25]);
        assert_eq!(home.observer_camera.properties["owner"], PropertyValue::String("live".into()));
        assert!(controller.go_to_stored_camera(&mut home, &centered_id).unwrap());
        assert_eq!(home.observer_camera.projection_offset(), [0.0; 2]);
        assert!(!home.observer_camera.properties.contains_key("sh3d.camera.projection-offset-x"));
    }

    #[test]
    fn recalled_time_and_lens_dirty_but_renderer_only_does_not() {
        let mut home = official_multilevel_home();
        let controller = Home3DCameraController::default();
        let mut target = home.stored_cameras[0].clone();
        home.active_camera = target.kind;
        copy_recalled_attributes(active_camera_mut(&mut home), &target);
        target.renderer = Some("renderer-only-change".into());
        home.stored_cameras[0] = target.clone();
        home.modified = false;

        assert!(
            controller
                .go_to_stored_camera(&mut home, &target.id)
                .unwrap()
        );
        assert_eq!(active_camera(&home).renderer, target.renderer);
        assert!(!home.modified);

        target.time += 1;
        target.lens = CameraLens::Fisheye;
        home.stored_cameras[0] = target.clone();
        assert!(
            controller
                .go_to_stored_camera(&mut home, &target.id)
                .unwrap()
        );
        assert_eq!(active_camera(&home).time, target.time);
        assert_eq!(active_camera(&home).lens, CameraLens::Fisheye);
        assert!(home.modified);
    }

    #[test]
    fn delete_and_camera_actions_track_stored_list_and_active_camera() {
        let mut home = official_multilevel_home();
        let controller = Home3DCameraController::default();
        let deleted_ids = [
            home.stored_cameras[1].id.clone(),
            home.stored_cameras[3].id.clone(),
        ];
        let expected = home
            .stored_cameras
            .iter()
            .filter(|camera| !deleted_ids.contains(&camera.id))
            .map(|camera| camera.id.clone())
            .collect::<Vec<_>>();
        home.modified = false;

        assert_eq!(controller.delete_stored_cameras(&mut home, &deleted_ids), 2);
        assert_eq!(
            home.stored_cameras
                .iter()
                .map(|camera| camera.id.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(home.modified);

        let mut states = ActionStates::new();
        CameraActionStateCoordinator::synchronize(&home, &mut states);
        assert!(states[ActionId::ViewFromTop].enabled);
        assert!(states[ActionId::ViewFromTop].selected);
        assert!(!states[ActionId::ViewFromObserver].selected);
        assert!(!states[ActionId::ModifyObserver].enabled);
        assert!(states[ActionId::StorePointOfView].enabled);
        assert!(states[ActionId::DeletePointsOfView].enabled);
        assert!(states[ActionId::CreatePhotosAtPointsOfView].enabled);
        assert!(CameraActionStateCoordinator::go_to_point_of_view_enabled(
            &home
        ));

        home.modified = false;
        assert!(controller.view_from_observer(&mut home));
        assert!(!home.modified);
        CameraActionStateCoordinator::synchronize(&home, &mut states);
        assert!(states[ActionId::ViewFromObserver].selected);
        assert!(states[ActionId::ModifyObserver].enabled);

        home.stored_cameras.clear();
        CameraActionStateCoordinator::synchronize(&home, &mut states);
        assert!(!states[ActionId::DeletePointsOfView].enabled);
        assert!(!states[ActionId::CreatePhotosAtPointsOfView].enabled);
        assert!(!CameraActionStateCoordinator::go_to_point_of_view_enabled(
            &home
        ));
    }

    #[test]
    fn camera_switching_applies_observer_selection_preferences_and_exit_cleanup() {
        let mut home = official_multilevel_home();
        let room_id = home.rooms[0].id.clone();
        let wall_id = home.walls[0].id.clone();
        let observer_id = home.observer_camera.id.clone();
        home.all_levels_selection = true;
        home.set_selected_items(vec![room_id.clone()]);

        let editing_controller =
            Home3DCameraController::default().with_observer_selection_preferences(true, true);
        assert!(editing_controller.view_from_observer(&mut home));
        assert_eq!(home.selected_item_ids(), std::slice::from_ref(&room_id));

        home.set_selected_items(vec![room_id.clone(), observer_id.clone(), wall_id.clone()]);
        assert!(editing_controller.view_from_top(&mut home));
        assert_eq!(home.selected_item_ids(), &[room_id.clone(), wall_id]);
        assert!(home.all_levels_selection);

        let default_controller = Home3DCameraController::default();
        assert!(default_controller.view_from_observer(&mut home));
        assert_eq!(home.selected_item_ids(), &[observer_id]);
        assert!(home.all_levels_selection);
        assert!(!home.modified);
    }

    #[test]
    fn observer_dialog_uses_relative_elevation_and_has_no_undo_edit() {
        let mut home = official_multilevel_home();
        let controller = Home3DCameraController::default();
        let selected = home.levels.last().unwrap().clone();
        home.selected_level_id = Some(selected.id);
        home.environment.observer_camera_elevation_adjusted = true;
        home.modified = false;
        let mut modification = controller.observer_camera_modification(&home);
        assert_eq!(
            modification.elevation,
            home.observer_camera.z - selected.elevation
        );
        assert!(controller.observer_elevation_adjustment_editable(&home));
        let history = ContextUndoHistory::<Home>::new();

        modification.x += 10.0;
        modification.y -= 20.0;
        modification.elevation = -10_000.0;
        modification.yaw += 0.2;
        modification.pitch -= 0.1;
        modification.field_of_view += 0.05;
        assert!(controller.modify_observer_camera(&mut home, &modification));
        assert_eq!(home.observer_camera.x, modification.x);
        assert_eq!(home.observer_camera.y, modification.y);
        assert_eq!(
            home.observer_camera.z,
            controller.observer_minimum_elevation(&home)
        );
        assert!(!home.modified);
        assert!(!history.can_undo());

        modification.elevation_adjusted = false;
        modification.elevation = 321.0;
        assert!(controller.modify_observer_camera(&mut home, &modification));
        assert_eq!(home.observer_camera.z, 321.0);
        assert!(!home.environment.observer_camera_elevation_adjusted);
        assert!(home.modified);
        assert!(!history.can_undo());
    }

    #[test]
    fn display_modes_follow_selected_level_and_are_transient() {
        let mut home = official_multilevel_home();
        assert!(home.levels.len() > 1);
        let selected_index = home.levels.len() / 2;
        home.selected_level_id = Some(home.levels[selected_index].id.clone());
        home.environment.all_levels_visible = true;
        home.modified = false;

        assert!(Home3DLevelDisplayController::display_selected_level(
            &mut home
        ));
        assert!(!home.environment.all_levels_visible);
        assert!(
            home.levels[..=selected_index]
                .iter()
                .all(|level| level.visible)
        );
        assert!(
            home.levels[selected_index + 1..]
                .iter()
                .all(|level| !level.visible)
        );
        assert!(!home.modified);

        assert!(Home3DLevelDisplayController::display_all_levels(&mut home));
        assert!(home.levels.iter().all(|level| level.visible));
        assert!(!home.modified);
    }

    #[test]
    fn unchanged_display_mode_does_not_replay_the_java_listener() {
        let mut home = official_multilevel_home();
        home.environment.all_levels_visible = false;
        for level in &mut home.levels {
            level.visible = false;
        }

        assert!(!Home3DLevelDisplayController::display_selected_level(
            &mut home
        ));
        assert!(home.levels.iter().all(|level| !level.visible));

        Home3DLevelDisplayController::selected_level_changed(&mut home);
        assert!(home.levels.iter().any(|level| level.visible));
    }

    #[test]
    fn level_action_state_matches_java_enablement_and_radio_selection() {
        let mut home = official_multilevel_home();
        home.environment.all_levels_visible = false;
        let mut states = ActionStates::new();
        LevelActionStateCoordinator::synchronize(&home, false, &mut states);

        assert!(states[ActionId::SelectAllAtAllLevels].enabled);
        assert!(states[ActionId::DisplayAllLevels].enabled);
        assert!(states[ActionId::DisplaySelectedLevel].enabled);
        assert!(!states[ActionId::DisplayAllLevels].selected);
        assert!(states[ActionId::DisplaySelectedLevel].selected);

        LevelActionStateCoordinator::synchronize(&home, true, &mut states);
        assert!(!states[ActionId::SelectAllAtAllLevels].enabled);
        assert!(states[ActionId::DisplayAllLevels].enabled);
        assert!(states[ActionId::DisplaySelectedLevel].enabled);

        home.levels.truncate(1);
        home.environment.all_levels_visible = true;
        LevelActionStateCoordinator::synchronize(&home, false, &mut states);
        assert!(!states[ActionId::SelectAllAtAllLevels].enabled);
        assert!(!states[ActionId::DisplayAllLevels].enabled);
        assert!(!states[ActionId::DisplaySelectedLevel].enabled);
        assert!(states[ActionId::DisplayAllLevels].selected);
        assert!(!states[ActionId::DisplaySelectedLevel].selected);
    }

    #[test]
    fn source_contract_pins_display_listener_and_action_state_rules() {
        let source_root = repository_root()
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
        let controller_bytes =
            std::fs::read(source_root.join("viewcontroller/HomeController3D.java")).unwrap();
        let controller = String::from_utf8_lossy(&controller_bytes);
        for fragment in [
            "this.home.getEnvironment().setAllLevelsVisible(true)",
            "this.home.getEnvironment().setAllLevelsVisible(false)",
            "levels.get(i).setVisible(visible)",
            "&& !home.getEnvironment().isAllLevelsVisible()",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }

        let home_controller_bytes =
            std::fs::read(source_root.join("viewcontroller/HomeController.java")).unwrap();
        let home_controller = String::from_utf8_lossy(&home_controller_bytes);
        for fragment in [
            "SELECT_ALL_AT_ALL_LEVELS, !modificationState && levels.size() > 1",
            "DISPLAY_ALL_LEVELS, levels.size() > 1",
            "DISPLAY_SELECTED_LEVEL, levels.size() > 1",
        ] {
            assert!(home_controller.contains(fragment), "missing {fragment}");
        }

        let plan_controller_bytes =
            std::fs::read(source_root.join("viewcontroller/PlanController.java")).unwrap();
        let plan_controller = String::from_utf8_lossy(&plan_controller_bytes);
        for fragment in [
            "new ArrayList<Selectable>(this.home.getSelectableViewableItems())",
            "allItems = getItemsNotPartOfBasePlan(allItems)",
            "this.home.setSelectedItems(allItems)",
            "this.home.setAllLevelsSelection(true)",
        ] {
            assert!(plan_controller.contains(fragment), "missing {fragment}");
        }

        let home_model_bytes = std::fs::read(source_root.join("model/Home.java")).unwrap();
        let home_model = String::from_utf8_lossy(&home_model_bytes);
        for fragment in [
            "addViewableItems(this.walls, items)",
            "addViewableItems(this.rooms, items)",
            "addViewableItems(this.dimensionLines, items)",
            "addViewableItems(this.polylines, items)",
            "addViewableItems(this.labels, items)",
            "for (HomePieceOfFurniture piece : getFurniture())",
            "items.add(this.compass)",
        ] {
            assert!(home_model.contains(fragment), "missing {fragment}");
        }

        let home_pane_bytes = std::fs::read(source_root.join("swing/HomePane.java")).unwrap();
        let home_pane = String::from_utf8_lossy(&home_pane_bytes);
        assert!(home_pane.contains(
            "setToggleButtonModelSelected(ActionType.DISPLAY_SELECTED_LEVEL, !allLevelsVisible)"
        ));
    }

    #[test]
    fn source_contract_pins_stored_camera_attributes_dirtying_and_action_rules() {
        let source_root = repository_root()
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d");
        let controller_bytes =
            std::fs::read(source_root.join("viewcontroller/HomeController3D.java")).unwrap();
        let controller = String::from_utf8_lossy(&controller_bytes);
        for fragment in [
            "Camera camera = (Camera)this.home.getCamera().duplicate()",
            "camera.setName(name)",
            "name.equals(storedCamera.getName())",
            "storedCameras.add(0, camera)",
            "this.preferences.getStoredCamerasMaxCount()",
            "if (camera instanceof ObserverCamera)",
            "this.cameraState.goToCamera(camera)",
            "storedCameras.remove(camera)",
            "this.topCamera.setCamera(camera)",
            "this.observerCamera.setCamera(camera)",
            "setTime(camera.getTime())",
            "setLens(camera.getLens())",
            "setRenderer(camera.getRenderer())",
            "preferences.isObserverCameraSelectedAtChange()",
            "!preferences.isEditingIn3DViewEnabled()",
            "selectedItems.remove(this.observerCamera)",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }

        let observer_bytes =
            std::fs::read(source_root.join("viewcontroller/ObserverCameraController.java"))
                .unwrap();
        let observer = String::from_utf8_lossy(&observer_bytes);
        for fragment in [
            "z += selectedLevel.getElevation()",
            "z = Math.max(z, levels.size() == 0  ? 10  : 10 + levels.get(0).getElevation())",
            "// Apply modification with no undo",
            "homeEnvironment.setObserverCameraElevationAdjusted(observerCameraElevationAdjusted)",
        ] {
            assert!(observer.contains(fragment), "missing {fragment}");
        }

        let home_controller_bytes =
            std::fs::read(source_root.join("viewcontroller/HomeController.java")).unwrap();
        let home_controller = String::from_utf8_lossy(&home_controller_bytes);
        for fragment in [
            "Home.Property.STORED_CAMERAS, notUndoableModificationListener",
            "HomeEnvironment.Property.OBSERVER_CAMERA_ELEVATION_ADJUSTED, notUndoableModificationListener",
            "Camera.Property.TIME.name()",
            "Camera.Property.LENS.name()",
            "MODIFY_OBSERVER, this.home.getCamera() == this.home.getObserverCamera()",
            "DELETE_POINTS_OF_VIEW, !emptyStoredCameras",
            "CREATE_PHOTOS_AT_POINTS_OF_VIEW, !emptyStoredCameras",
        ] {
            assert!(home_controller.contains(fragment), "missing {fragment}");
        }

        let home_pane_bytes = std::fs::read(source_root.join("swing/HomePane.java")).unwrap();
        let home_pane = String::from_utf8_lossy(&home_pane_bytes);
        for fragment in [
            "VIEW_FROM_TOP, home.getCamera() == home.getTopCamera()",
            "VIEW_FROM_OBSERVER, home.getCamera() == home.getObserverCamera()",
            "goToPointOfViewMenu.setEnabled(false)",
            "goToPointOfViewMenu.setEnabled(true)",
            "new AbstractAction(camera.getName())",
        ] {
            assert!(home_pane.contains(fragment), "missing {fragment}");
        }
    }

    #[test]
    fn real_project_level_display_and_selection_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let bytes_before = std::fs::read(path).unwrap();
        let mut home = read_home(File::open(path).unwrap()).unwrap().home;
        let modified = home.modified;

        PlanEditController::select_all_at_all_levels(&mut home);
        if home.environment.all_levels_visible {
            Home3DLevelDisplayController::display_selected_level(&mut home);
        } else {
            Home3DLevelDisplayController::display_all_levels(&mut home);
        }

        assert!(home.all_levels_selection);
        assert_eq!(home.modified, modified);
        assert_eq!(std::fs::read(path).unwrap(), bytes_before);
    }

    #[test]
    fn real_project_stored_camera_workflows_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let bytes_before = std::fs::read(path).unwrap();
        let mut home = read_home(File::open(path).unwrap()).unwrap().home;
        let controller = Home3DCameraController::default();

        if let Some(camera_id) = home.stored_cameras.first().map(|camera| camera.id.clone()) {
            controller
                .go_to_stored_camera(&mut home, &camera_id)
                .unwrap();
        }
        let temporary_id = controller.store_current_camera(&mut home, "Codex memory-only camera");
        assert_eq!(
            controller.delete_stored_cameras(&mut home, &[temporary_id]),
            1
        );
        let mut modification = controller.observer_camera_modification(&home);
        modification.x += 1.0;
        controller.modify_observer_camera(&mut home, &modification);

        assert_eq!(std::fs::read(path).unwrap(), bytes_before);
    }

    fn test_wall(
        id: &str,
        x_start: f32,
        y_start: f32,
        x_end: f32,
        y_end: f32,
        thickness: f32,
    ) -> Wall {
        Wall {
            id: id.into(),
            properties: BTreeMap::new(),
            x_start,
            y_start,
            x_end,
            y_end,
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
            symmetric: true,
            pattern: None,
            top_color: None,
        }
    }

    fn test_room(id: &str, points: &[(f32, f32)]) -> Room {
        Room {
            id: id.into(),
            properties: BTreeMap::new(),
            points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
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
            ceiling_flat: false,
            level_id: None,
        }
    }

    fn test_polyline(id: &str, points: &[(f32, f32)], elevation: Option<f32>) -> Polyline {
        Polyline {
            id: id.into(),
            properties: BTreeMap::new(),
            points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
            thickness: 1.0,
            cap_style: Default::default(),
            join_style: Default::default(),
            dash_style: Default::default(),
            dash_pattern: None,
            dash_offset: 0.0,
            start_arrow_style: Default::default(),
            end_arrow_style: Default::default(),
            closed_path: false,
            color: 0,
            elevation,
            level_id: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn test_dimension_line(
        id: &str,
        x_start: f32,
        y_start: f32,
        elevation_start: f32,
        x_end: f32,
        y_end: f32,
        elevation_end: f32,
    ) -> DimensionLine {
        DimensionLine {
            id: id.into(),
            properties: BTreeMap::new(),
            x_start,
            y_start,
            elevation_start,
            x_end,
            y_end,
            elevation_end,
            offset: 0.0,
            end_mark_size: 10.0,
            pitch: 0.0,
            length_style: None,
            color: None,
            visible_in_3d: true,
            level_id: None,
        }
    }

    fn test_label(id: &str, x: f32, y: f32, elevation: f32, pitch: Option<f32>) -> Label {
        Label {
            id: id.into(),
            properties: BTreeMap::new(),
            text: "label".into(),
            x,
            y,
            style: None,
            color: None,
            outline_color: None,
            angle: 0.0,
            pitch,
            elevation,
            level_id: None,
        }
    }

    #[test]
    fn aerial_view_bounds_default_empty_home_falls_back_to_100x100x20_box() {
        let bounds = compute_aerial_view_bounds(&Home::default(), false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [100.0, 100.0, 20.0]);
        assert_eq!(bounds.center(), [50.0, 50.0, 10.0]);
    }

    #[test]
    fn aerial_view_bounds_include_presented_terrain_relief_and_skirt() {
        let mut home = Home::default();
        home.site = Some(Site {
            x: 1500.0,
            y: 2000.0,
            width: 3000.0,
            depth: 4000.0,
            ..Site::default()
        });
        let mut terrain = Terrain::default();
        let plane = PlaneGrade::from_points(
            ElevatedPoint::new(0.0, 0.0, 0.0),
            ElevatedPoint::new(0.0, 4000.0, -600.0),
        )
        .unwrap();
        terrain.existing.regions.push(ElevationRegion {
            id: "slope".into(),
            boundary: vec![
                PlanPoint::new(0.0, 0.0),
                PlanPoint::new(3000.0, 0.0),
                PlanPoint::new(3000.0, 4000.0),
                PlanPoint::new(0.0, 4000.0),
            ],
            surface: GradeSurface::Plane(plane),
            enabled: true,
        });
        home.terrain = Some(terrain);

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, -700.0]);
        assert_eq!(bounds.upper, [3000.0, 4000.0, 0.0]);
    }

    #[test]
    fn aerial_view_bounds_include_retaining_wall_body() {
        let mut home = Home::default();
        home.site = Some(Site {
            x: 500.0,
            y: 500.0,
            width: 1000.0,
            depth: 1000.0,
            ..Site::default()
        });
        let rectangle = vec![
            PlanPoint::new(0.0, 0.0),
            PlanPoint::new(1000.0, 0.0),
            PlanPoint::new(1000.0, 1000.0),
            PlanPoint::new(0.0, 1000.0),
        ];
        let mut terrain = Terrain::default();
        terrain.existing.regions.push(ElevationRegion {
            id: "flat".into(),
            boundary: rectangle.clone(),
            surface: GradeSurface::Flat { elevation: 0.0 },
            enabled: true,
        });
        terrain.grading.push(GradingControl {
            id: "limit".into(),
            name: String::new(),
            enabled: true,
            kind: GradingKind::GradeLimit {
                boundary: rectangle,
            },
        });
        terrain.grading.push(GradingControl {
            id: "wall".into(),
            name: String::new(),
            enabled: true,
            kind: GradingKind::RetainingWall(RetainingWall {
                path: PlanPath::polyline(vec![
                    PlanPoint::new(200.0, 500.0),
                    PlanPoint::new(800.0, 500.0),
                ]),
                thickness: 20.0,
                retained_side: Side::Left,
                top: Profile::constant(800.0),
                base: Profile::constant(-900.0),
                high_ground: Profile::constant(0.0),
                low_ground: Profile::constant(-100.0),
                color: None,
                cap: None,
            }),
        });
        home.terrain = Some(terrain);

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower[2], -900.0);
        assert_eq!(bounds.upper[2], 800.0);
    }

    #[test]
    fn aerial_view_bounds_single_wall_uses_home_wall_height_and_min_depth_floor() {
        let mut home = Home::default();
        assert_eq!(home.wall_height, 250.0);
        home.walls
            .push(test_wall("wall", 0.0, 0.0, 300.0, 0.0, 20.0));

        let bounds = compute_aerial_view_bounds(&home, false);
        // Raw footprint is 300 x 20 (thickness) x 250 (home.wall_height); the
        // 20 cm depth is below AERIAL_VIEW_MIN_DEPTH_CM (100) and gets
        // centered back out to 100 cm, matching TopCameraState's MIN_DEPTH
        // floor applied because the home contains a visible wall and nothing
        // is selected.
        assert_eq!(bounds.lower, [0.0, -50.0, 0.0]);
        assert_eq!(bounds.upper, [300.0, 50.0, 250.0]);
    }

    #[test]
    fn aerial_view_bounds_wall_height_at_end_and_explicit_height_override_home_wall_height() {
        let mut home = Home::default();
        let mut wall = test_wall("wall", 0.0, 0.0, 300.0, 0.0, 20.0);
        wall.height = Some(180.0);
        wall.height_at_end = Some(220.0);
        home.walls.push(wall);

        let bounds = compute_aerial_view_bounds(&home, false);
        // max_z is the greater of height and height_at_end, never home.wall_height
        // once an explicit height is set.
        assert_eq!(bounds.upper[2], 220.0);
    }

    #[test]
    fn aerial_view_bounds_furniture_clamps_ground_elevation_and_height_to_zero_and_ignores_invisible_pieces()
     {
        let mut home = Home::default();
        let mut visible = HomePieceOfFurniture::new("visible", "Visible", 200.0, 100.0, 50.0);
        visible.x = 150.0;
        visible.y = 100.0;
        visible.elevation = -5.0;
        home.furniture.push(visible);

        let mut hidden = HomePieceOfFurniture::new("hidden", "Hidden", 10.0, 10.0, 10.0);
        hidden.x = 9_000.0;
        hidden.y = 9_000.0;
        hidden.visible = false;
        home.furniture.push(hidden);

        let bounds = compute_aerial_view_bounds(&home, false);
        assert!((bounds.lower[0] - 50.0).abs() < 0.001);
        assert!((bounds.upper[0] - 250.0).abs() < 0.001);
        assert!((bounds.lower[1] - 50.0).abs() < 0.001);
        assert!((bounds.upper[1] - 150.0).abs() < 0.001);
        // Math.max(0, groundElevation) with groundElevation == -5.
        assert!((bounds.lower[2] - 0.0).abs() < 0.001);
        // Math.max(0, groundElevation + heightInPlan) with heightInPlan
        // falling back to height (50) since height_in_plan is None.
        assert!((bounds.upper[2] - 45.0).abs() < 0.001);
    }

    #[test]
    fn aerial_view_bounds_room_uses_level_floor_thickness_with_zero_and_min_height_floors() {
        let mut home = Home::default();
        let level = Level {
            id: "level".into(),
            properties: BTreeMap::new(),
            name: "Level".into(),
            elevation: 5.0,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        };
        home.levels.push(level.clone());
        let mut room = test_room(
            "room",
            &[(0.0, 0.0), (400.0, 0.0), (400.0, 300.0), (0.0, 300.0)],
        );
        room.level_id = Some(level.id);
        home.rooms.push(room);

        let bounds = compute_aerial_view_bounds(&home, false);
        // Raw floor bottom is 5 - 20 = -15, clamped up to 0; raw ceiling is
        // 5, clamped up to AERIAL_VIEW_MIN_HEIGHT_CM (20). No walls exist, so
        // the MIN_WIDTH/MIN_DEPTH plan floor never engages even though this
        // room already exceeds it.
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [400.0, 300.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_polyline_uses_ground_elevation_with_zero_and_min_height_floors() {
        let mut home = Home::default();
        home.polylines.push(test_polyline(
            "poly",
            &[(0.0, 0.0), (200.0, 0.0)],
            Some(-10.0),
        ));

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [200.0, 0.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_ignores_polylines_without_an_elevation() {
        let mut home = Home::default();
        home.polylines
            .push(test_polyline("poly", &[(0.0, 0.0), (200.0, 0.0)], None));

        // A 2D-only polyline (Java's getElevation() == null) never
        // contributes to the 3D aerial bounds, so this falls back to the
        // empty-home default box.
        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [100.0, 100.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_dimension_line_uses_ground_elevation_with_zero_and_min_height_floors() {
        let mut home = Home::default();
        home.dimension_lines
            .push(test_dimension_line("dim", 0.0, 0.0, -30.0, 250.0, 0.0, 5.0));

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [250.0, 0.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_ignores_dimension_lines_not_visible_in_3d() {
        let mut home = Home::default();
        let mut line = test_dimension_line("dim", 0.0, 0.0, -30.0, 250.0, 0.0, 5.0);
        line.visible_in_3d = false;
        home.dimension_lines.push(line);

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [100.0, 100.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_label_uses_ground_elevation_with_zero_and_min_height_floors_when_pitch_is_set()
     {
        let mut home = Home::default();
        home.labels
            .push(test_label("label", 75.0, 60.0, -8.0, Some(0.3)));

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [75.0, 60.0, 0.0]);
        assert_eq!(bounds.upper, [75.0, 60.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_ignores_labels_without_a_pitch() {
        let mut home = Home::default();
        home.labels
            .push(test_label("label", 75.0, 60.0, -8.0, None));

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [100.0, 100.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_ignores_items_at_a_hidden_level() {
        let mut home = Home::default();
        let hidden_level = Level {
            id: "hidden-level".into(),
            properties: BTreeMap::new(),
            name: "Hidden".into(),
            elevation: 0.0,
            floor_thickness: 12.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: false,
            viewable: true,
        };
        home.levels.push(hidden_level.clone());
        let mut piece = HomePieceOfFurniture::new("piece", "Piece", 20.0, 20.0, 20.0);
        piece.level_id = Some(hidden_level.id);
        home.furniture.push(piece);

        let bounds = compute_aerial_view_bounds(&home, false);
        assert_eq!(bounds.lower, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.upper, [100.0, 100.0, 20.0]);
    }

    #[test]
    fn aerial_view_bounds_centered_on_selection_restricts_to_selected_items_without_clamps() {
        let mut home = Home::default();
        let mut piece_a = HomePieceOfFurniture::new("a", "A", 20.0, 20.0, 50.0);
        piece_a.x = 10.0;
        piece_a.y = 10.0;
        piece_a.elevation = -5.0;
        home.furniture.push(piece_a);

        let mut piece_b = HomePieceOfFurniture::new("b", "B", 20.0, 20.0, 50.0);
        piece_b.x = 900.0;
        piece_b.y = 900.0;
        home.furniture.push(piece_b);

        home.set_selected_items(vec!["a".into()]);

        let bounds = compute_aerial_view_bounds(&home, true);
        // Only "a"'s 20x20 footprint at (10, 10) is framed, and because the
        // selection is not empty Java's selectionEmpty guard is false, so the
        // Math.max(0, ...) elevation floor never applies: the min Z is the
        // raw (negative) ground elevation.
        assert!((bounds.lower[0] - 0.0).abs() < 0.001);
        assert!((bounds.upper[0] - 20.0).abs() < 0.001);
        assert!((bounds.lower[1] - 0.0).abs() < 0.001);
        assert!((bounds.upper[1] - 20.0).abs() < 0.001);
        assert!((bounds.lower[2] - (-5.0)).abs() < 0.001);
        assert!((bounds.upper[2] - 45.0).abs() < 0.001);
    }

    #[test]
    fn aerial_view_bounds_centered_on_selection_falls_back_to_full_home_when_nothing_qualifies() {
        let mut home = Home::default();
        let mut piece_a = HomePieceOfFurniture::new("a", "A", 20.0, 20.0, 50.0);
        piece_a.x = 10.0;
        piece_a.y = 10.0;
        home.furniture.push(piece_a);

        let full_bounds = compute_aerial_view_bounds(&home, false);

        // Nothing selected: selectionEmpty is true even though centering is enabled.
        home.set_selected_items(vec![]);
        assert_eq!(compute_aerial_view_bounds(&home, true), full_bounds);

        // Selection targets only a non-qualifying (invisible) piece.
        let mut hidden = HomePieceOfFurniture::new("hidden", "Hidden", 20.0, 20.0, 50.0);
        hidden.visible = false;
        home.furniture.push(hidden);
        home.set_selected_items(vec!["hidden".into()]);
        assert_eq!(compute_aerial_view_bounds(&home, true), full_bounds);
    }

    #[test]
    fn camera_interval_matches_half_diagonal_times_1_05_with_5000_floor() {
        let bounds = AerialViewBounds {
            lower: [0.0, 0.0, 0.0],
            upper: [4_000.0, 3_000.0, 0.0],
        };
        let (min, max) = camera_interval_to_aerial_view_center(&bounds);
        // half diagonal of a 3-4-5 triangle scaled by 1000 is exactly 2500.
        assert!((min - 2_625.0).abs() < 0.01);
        assert!((max - 13_125.0).abs() < 0.01);

        let small = AerialViewBounds {
            lower: [0.0, 0.0, 0.0],
            upper: [100.0, 100.0, 20.0],
        };
        let (min2, max2) = camera_interval_to_aerial_view_center(&small);
        assert!((min2 - 74.985).abs() < 0.01);
        // 5x the minimum (~374.9) is below the hard 5000 cm floor.
        assert!((max2 - 5_000.0).abs() < 0.01);
    }

    #[test]
    fn camera_distance_to_center_matches_euclidean_formula() {
        let bounds = AerialViewBounds {
            lower: [0.0, 0.0, 0.0],
            upper: [200.0, 100.0, 50.0],
        };
        let mut camera = Camera::top();
        camera.x = 100.0;
        camera.y = 50.0 - 300.0;
        camera.z = 25.0;
        let distance = camera_to_aerial_view_center_distance(&camera, &bounds);
        assert!((distance - 300.0).abs() < 0.0001);
    }

    #[test]
    fn top_camera_update_from_bounds_is_idempotent_on_the_default_empty_home() {
        // Camera::top()'s constants are already exactly centered on the
        // default 100x100x20 box's distance interval, so re-centering must
        // leave the camera where it was.
        let mut home = Home::default();
        let original = home.top_camera.clone();

        TopCameraController::default().update_camera_from_home_bounds(&mut home, false);

        assert!((home.top_camera.x - original.x).abs() < 0.01);
        assert!((home.top_camera.y - original.y).abs() < 0.01);
        assert!((home.top_camera.z - original.z).abs() < 0.01);
    }

    #[test]
    fn top_camera_move_camera_scales_delta_by_five_and_recenters_ground_position() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 50.0);
        piece.x = 150.0;
        piece.y = 100.0;
        home.furniture.push(piece);

        home.top_camera.yaw = 0.0;
        home.top_camera.pitch = 0.0;
        home.top_camera.x = 150.0;
        home.top_camera.y = -400.0; // 500 cm south of the (150, 100, 25) center
        home.top_camera.z = 25.0;

        TopCameraController::default().move_camera(&mut home, 10.0);

        // TopCameraState.moveCamera multiplies the raw delta by 5 before
        // subtracting it from the current distance: 500 - 10 * 5 = 450.
        assert!((home.top_camera.x - 150.0).abs() < 0.01);
        assert!((home.top_camera.y - (-350.0)).abs() < 0.01);
        assert!((home.top_camera.z - 25.0).abs() < 0.01);
    }

    #[test]
    fn top_camera_move_camera_clamps_to_the_minimum_distance() {
        // Zoom may enter the home bounds, but must stop before crossing the
        // orbit center, even with an oversized wheel or drag delta.
        let mut home = Home::default();
        home.top_camera.yaw = 0.0;
        home.top_camera.pitch = 0.0;
        home.top_camera.x = 50.0;
        home.top_camera.y = 0.0; // 50 cm north of the (50, 50, 10) center
        home.top_camera.z = 10.0;

        TopCameraController::default().move_camera(&mut home, 1_000.0);

        assert!((home.top_camera.y - (50.0 - 20.0)).abs() < 0.01);
    }

    #[test]
    fn top_camera_close_zoom_is_independent_of_home_size_and_can_zoom_back_out() {
        for width in [100.0, 4_000.0] {
            let mut home = Home::default();
            home.furniture.push(HomePieceOfFurniture::new(
                "p",
                "P",
                width,
                width * 0.75,
                250.0,
            ));
            let controller = TopCameraController::default();
            controller.update_camera_from_home_bounds(&mut home, false);

            for _ in 0..1_000 {
                controller.move_camera(&mut home, wheel_zoom_delta(-1.0, false));
            }

            assert!(
                (controller.distance_to_view_center(&home) - 20.0).abs() < 0.01,
                "home width {width}: zoom stopped at {} cm",
                controller.distance_to_view_center(&home),
            );
            controller.move_camera(&mut home, wheel_zoom_delta(1.0, false));
            assert!((controller.distance_to_view_center(&home) - 32.5).abs() < 0.01);
        }
    }

    #[test]
    fn top_camera_close_zoom_survives_pan_rotation_recenter_and_camera_recall() {
        for centered_on_selection in [false, true] {
            let mut home = Home::default();
            home.furniture
                .push(HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 50.0));
            home.furniture
                .push(HomePieceOfFurniture::new("q", "Q", 4_000.0, 3_000.0, 250.0));
            home.set_selected_items(vec!["p".into()]);
            let controller = TopCameraController::new(centered_on_selection);
            controller.move_camera(&mut home, 10_000.0);
            let pan = controller.pan_from_drag(&mut home, 100.0, -50.0);
            let controller = TopCameraController::with_pan(centered_on_selection, pan);
            controller.rotate_yaw(&mut home, 0.3);
            controller.rotate_pitch(&mut home, -0.2);
            controller.update_camera_from_home_bounds(&mut home, false);
            let stored = home.top_camera.clone();
            controller.move_camera(&mut home, -100.0);
            controller.go_to_camera(&mut home, &stored);

            assert!((controller.distance_to_view_center(&home) - 20.0).abs() < 0.01);
            assert!((home.top_camera.x - stored.x).abs() < 0.01);
            assert!((home.top_camera.y - stored.y).abs() < 0.01);
            assert!((home.top_camera.z - stored.z).abs() < 0.01);
        }
    }

    #[test]
    fn top_camera_rotate_yaw_orbits_the_center_at_constant_pitch_and_ground_distance() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 50.0);
        piece.x = 150.0;
        piece.y = 100.0;
        home.furniture.push(piece);

        home.top_camera.yaw = 0.0;
        home.top_camera.pitch = 0.0;
        home.top_camera.x = 150.0;
        home.top_camera.y = -400.0; // 500 cm south of center
        home.top_camera.z = 25.0;

        TopCameraController::default().rotate_yaw(&mut home, std::f32::consts::FRAC_PI_2);

        assert!((home.top_camera.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((home.top_camera.x - 650.0).abs() < 0.01);
        assert!((home.top_camera.y - 100.0).abs() < 0.01);
        // rotateCameraYaw never calls setZ.
        assert!((home.top_camera.z - 25.0).abs() < 0.01);
    }

    #[test]
    fn top_camera_rotate_pitch_tilts_toward_horizontal_while_preserving_3d_distance() {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 50.0);
        piece.x = 150.0;
        piece.y = 100.0;
        home.furniture.push(piece);

        home.top_camera.yaw = 0.0;
        home.top_camera.pitch = 0.0;
        home.top_camera.x = 150.0;
        home.top_camera.y = -400.0; // 500 cm 3D distance from center
        home.top_camera.z = 25.0;

        TopCameraController::default().rotate_pitch(&mut home, std::f32::consts::FRAC_PI_4);

        assert!((home.top_camera.pitch - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
        assert!((home.top_camera.x - 150.0).abs() < 0.01);
        assert!((home.top_camera.y - (-253.5534)).abs() < 0.01);
        assert!((home.top_camera.z - 378.5534).abs() < 0.01);
    }

    #[test]
    fn top_camera_rotate_pitch_clamps_to_zero_and_half_pi() {
        let mut home = Home::default();
        home.top_camera.pitch = 0.2;
        TopCameraController::default().rotate_pitch(&mut home, -5.0);
        assert_eq!(home.top_camera.pitch, 0.0);

        home.top_camera.pitch = 1.0;
        TopCameraController::default().rotate_pitch(&mut home, 5.0);
        assert_eq!(home.top_camera.pitch, std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn top_camera_pan_translates_the_screen_plane_at_multiple_angles() {
        let cases = [
            (0.0, 0.0, [10.0, 0.0, 20.0]),
            (std::f32::consts::FRAC_PI_2, 0.0, [0.0, 10.0, 20.0]),
            (0.0, std::f32::consts::FRAC_PI_2, [10.0, 20.0, 0.0]),
        ];
        for (yaw, pitch, expected_translation) in cases {
            let mut home = Home::default();
            let center = [50.0, 50.0, 10.0];
            let distance = 400.0;
            home.top_camera.yaw = yaw;
            home.top_camera.pitch = pitch;
            home.top_camera.x = center[0] + yaw.sin() * distance * pitch.cos();
            home.top_camera.y = center[1] - yaw.cos() * distance * pitch.cos();
            home.top_camera.z = center[2] + pitch.sin() * distance;
            let original = home.top_camera.clone();

            let pan = TopCameraController::default().pan_from_drag(&mut home, 10.0, 20.0);
            let controller = TopCameraController::with_pan(false, pan);

            for (actual, expected) in pan.offset_cm().into_iter().zip(expected_translation) {
                assert!((actual - expected).abs() < 0.0001);
            }
            assert!((home.top_camera.x - original.x - expected_translation[0]).abs() < 0.0001);
            assert!((home.top_camera.y - original.y - expected_translation[1]).abs() < 0.0001);
            assert!((home.top_camera.z - original.z - expected_translation[2]).abs() < 0.0001);
            assert_eq!(home.top_camera.yaw, original.yaw);
            assert_eq!(home.top_camera.pitch, original.pitch);
            assert!((controller.distance_to_view_center(&home) - distance).abs() < 0.001);
        }
    }

    #[test]
    fn top_camera_pan_is_clamped_to_a_finite_radius() {
        let mut home = Home::default();
        let original = home.top_camera.clone();
        let original_distance = TopCameraController::default().distance_to_view_center(&home);

        let pan = TopCameraController::default().pan_from_drag(&mut home, 1_000_000.0, 0.0);
        let offset = pan.offset_cm();
        let offset_length =
            (offset[0] * offset[0] + offset[1] * offset[1] + offset[2] * offset[2]).sqrt();

        assert!((offset_length - 5_000.0).abs() < 0.01);
        assert_eq!(home.top_camera.yaw, original.yaw);
        assert_eq!(home.top_camera.pitch, original.pitch);
        assert!(
            (TopCameraController::with_pan(false, pan).distance_to_view_center(&home)
                - original_distance)
                .abs()
                < 0.01
        );
    }

    #[test]
    fn top_camera_pan_never_sinks_the_camera_below_the_ground() {
        for pitch in [0.0, 0.3, std::f32::consts::FRAC_PI_4] {
            let mut home = Home::default();
            home.furniture
                .push(HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 250.0));
            home.top_camera.pitch = pitch;
            let controller = TopCameraController::default();
            controller.update_camera_from_home_bounds(&mut home, false);
            let mut pan = TopCameraPan::ZERO;
            for _ in 0..50 {
                pan =
                    TopCameraController::with_pan(false, pan).pan_from_drag(&mut home, 0.0, -200.0);
                assert!(
                    home.top_camera.z >= AERIAL_VIEW_MIN_CENTER_ELEVATION_CM - 0.01,
                    "pitch {pitch}: camera sank to {}",
                    home.top_camera.z
                );
            }
            let bounds = compute_aerial_view_bounds(&home, false);
            let controller = TopCameraController::with_pan(false, pan);
            let center = controller.view_center(&bounds);
            assert!((center[2] - AERIAL_VIEW_MIN_CENTER_ELEVATION_CM).abs() < 0.01);

            // Orbiting around the lowered center keeps the camera above ground.
            for _ in 0..40 {
                controller.rotate_pitch(&mut home, -0.1);
                controller.rotate_yaw(&mut home, 0.2);
                assert!(home.top_camera.z >= AERIAL_VIEW_MIN_CENTER_ELEVATION_CM - 0.01);
            }
            // Raising the view again is not blocked by the floor.
            let raised = controller.pan_from_drag(&mut home, 0.0, 100.0);
            assert!(raised.offset_cm()[2] > pan.offset_cm()[2]);
        }
    }

    #[test]
    fn top_camera_pan_keeps_a_flat_home_center_without_lifting_it() {
        let mut home = Home::default();
        home.furniture
            .push(HomePieceOfFurniture::new("rug", "Rug", 200.0, 150.0, 1.0));
        home.top_camera.pitch = 0.0;
        let controller = TopCameraController::default();
        controller.update_camera_from_home_bounds(&mut home, false);
        let bounds = compute_aerial_view_bounds(&home, false);
        assert!(bounds.center()[2] < AERIAL_VIEW_MIN_CENTER_ELEVATION_CM);
        let unpanned_z = home.top_camera.z;

        // Sideways pans leave the unpanned height alone ...
        let pan = controller.pan_from_drag(&mut home, 50.0, 0.0);
        assert_eq!(pan.offset_cm()[2], 0.0);
        assert!((home.top_camera.z - unpanned_z).abs() < 0.01);
        // ... and downward pans can't take it any lower.
        let pan = TopCameraController::with_pan(false, pan).pan_from_drag(&mut home, 0.0, -500.0);
        assert_eq!(pan.offset_cm()[2], 0.0);
        assert!(home.top_camera.z >= 0.0);
    }

    #[test]
    fn top_camera_recalled_upward_pitch_is_clamped_to_a_horizontal_view() {
        let mut home = Home::default();
        let mut stored = home.top_camera.clone();
        stored.pitch = -0.6;
        let controller = TopCameraController::default();
        controller.go_to_camera(&mut home, &stored);

        assert_eq!(home.top_camera.pitch, 0.0);
        let bounds = compute_aerial_view_bounds(&home, false);
        assert!((home.top_camera.z - bounds.center()[2]).abs() < 0.01);
    }

    #[test]
    fn top_camera_recenter_keeps_pan_offset_when_selection_center_changes() {
        let mut home = Home::default();
        let mut first = HomePieceOfFurniture::new("first", "First", 20.0, 20.0, 50.0);
        first.x = 10.0;
        first.y = 20.0;
        let mut second = HomePieceOfFurniture::new("second", "Second", 20.0, 20.0, 50.0);
        second.x = 910.0;
        second.y = 720.0;
        home.furniture.extend([first, second]);
        home.set_selected_items(vec!["first".into()]);
        let controller = TopCameraController::new(true);
        controller.update_camera_from_home_bounds(&mut home, false);
        let pan = controller.pan_from_drag(&mut home, 40.0, -25.0);

        home.set_selected_items(vec!["second".into()]);
        let controller = TopCameraController::with_pan(true, pan);
        controller.update_camera_from_home_bounds(&mut home, false);

        let bounds = compute_aerial_view_bounds(&home, true);
        let base_center = bounds.center();
        let expected_center = [
            base_center[0] + pan.offset_cm()[0],
            base_center[1] + pan.offset_cm()[1],
            base_center[2] + pan.offset_cm()[2],
        ];
        let distance = controller.distance_to_view_center(&home);
        let camera = &home.top_camera;
        let implied_center = [
            camera.x - camera.yaw.sin() * distance * camera.pitch.cos(),
            camera.y + camera.yaw.cos() * distance * camera.pitch.cos(),
            camera.z - camera.pitch.sin() * distance,
        ];
        for (actual, expected) in implied_center.into_iter().zip(expected_center) {
            assert!((actual - expected).abs() < 0.01);
        }
    }

    #[test]
    fn top_camera_go_to_camera_copies_pose_and_attributes_then_reclamps_distance() {
        // Default empty-home box: center (50, 50, 10), max distance 5000.
        let mut home = Home::default();
        let mut stored = Camera::top();
        stored.yaw = 0.0;
        stored.pitch = 0.0;
        stored.x = 50.0;
        stored.y = 50.0 - 100_000.0; // absurdly far: distance clamps to max = 5000
        stored.z = 10.0;
        stored.time = 12_345;
        stored.lens = CameraLens::Fisheye;
        stored.renderer = Some("test-renderer".to_string());
        stored.field_of_view = 1.23;

        TopCameraController::default().go_to_camera(&mut home, &stored);

        assert_eq!(home.top_camera.time, 12_345);
        assert_eq!(home.top_camera.lens, CameraLens::Fisheye);
        assert_eq!(home.top_camera.renderer.as_deref(), Some("test-renderer"));
        assert!((home.top_camera.field_of_view - 1.23).abs() < 1e-6);
        assert!((home.top_camera.x - 50.0).abs() < 0.01);
        assert!((home.top_camera.y - (50.0 - 5_000.0)).abs() < 0.5);
        assert!((home.top_camera.z - 10.0).abs() < 0.01);
    }

    #[test]
    fn top_camera_update_from_bounds_caps_distance_at_3x_minimum_for_first_piece_added_to_empty_home()
     {
        let mut home = Home::default();
        let mut piece = HomePieceOfFurniture::new("p", "P", 200.0, 100.0, 50.0);
        piece.x = 150.0;
        piece.y = 100.0;
        home.furniture.push(piece);

        home.top_camera.yaw = 0.0;
        home.top_camera.pitch = 0.0;
        home.top_camera.x = 150.0;
        home.top_camera.y = -900.0; // 1000 cm from the (150, 100, 25) center
        home.top_camera.z = 25.0;

        TopCameraController::default().update_camera_from_home_bounds(&mut home, true);

        // Min distance for the 200x100x50 box is ~120.29 cm, so 3x that
        // (~360.88) caps the 1000 cm starting distance, instead of leaving it
        // untouched inside the normal [120.29, 5000] interval.
        assert!((home.top_camera.y - (100.0 - 360.8778)).abs() < 0.05);
    }

    #[test]
    fn drag_zoom_delta_matches_java_alt_drag_formula() {
        // Java: float delta = 1.25f * (yLastMouseMove - ev.getY());
        // dy_pixels here is (ev.getY() - yLastMouseMove), so the sign is flipped.
        assert!((drag_zoom_delta(-8.0, false) - 10.0).abs() < 1e-6);
        assert!((drag_zoom_delta(-8.0, true) - 50.0).abs() < 1e-6);
        assert!((drag_zoom_delta(4.0, false) - (-5.0)).abs() < 1e-6);
    }

    #[test]
    fn drag_rotate_deltas_scale_yaw_by_shift_but_never_scale_pitch() {
        let (yaw, pitch) = drag_rotate_deltas(20.0, 20.0, false);
        assert!((yaw - 0.1).abs() < 1e-6);
        assert!((pitch - 0.1).abs() < 1e-6);

        let (yaw_shift, pitch_shift) = drag_rotate_deltas(20.0, 20.0, true);
        assert!((yaw_shift - 0.5).abs() < 1e-6);
        assert!((pitch_shift - 0.1).abs() < 1e-6);
    }

    #[test]
    fn wheel_zoom_delta_matches_java_formula_and_shift_scale() {
        assert!((wheel_zoom_delta(1.0, false) - (-2.5)).abs() < 1e-6);
        assert!((wheel_zoom_delta(-1.0, false) - 2.5).abs() < 1e-6);
        assert!((wheel_zoom_delta(1.0, true) - (-12.5)).abs() < 1e-6);
    }

    #[test]
    fn drag_camera_effect_picks_zoom_for_alt_or_middle_button_shortcut_and_rotate_otherwise() {
        match drag_camera_effect(10.0, -8.0, true, false, false) {
            DragCameraEffect::Zoom { delta_cm } => assert!((delta_cm - 10.0).abs() < 1e-6),
            other => panic!("expected Zoom, got {other:?}"),
        }
        match drag_camera_effect(10.0, -8.0, false, false, true) {
            DragCameraEffect::Zoom { delta_cm } => assert!((delta_cm - 10.0).abs() < 1e-6),
            other => panic!("expected Zoom via middle-button shortcut, got {other:?}"),
        }
        match drag_camera_effect(20.0, 20.0, false, true, false) {
            DragCameraEffect::Rotate {
                yaw_delta_radians,
                pitch_delta_radians,
            } => {
                assert!((yaw_delta_radians - 0.5).abs() < 1e-6);
                assert!((pitch_delta_radians - 0.1).abs() < 1e-6);
            }
            other => panic!("expected Rotate, got {other:?}"),
        }
    }
}
