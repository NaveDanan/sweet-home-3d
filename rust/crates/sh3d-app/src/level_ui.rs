//! Testable state used by the source-derived desktop level controls.

use sh3d_command::{EditValue, LevelModification};
use sh3d_core::{Home, Level, ObjectId};

/// `DefaultUserPreferences.newFloorThickness` in the bundled r9047 source.
pub const DEFAULT_NEW_FLOOR_THICKNESS_CM: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelTab {
    pub id: ObjectId,
    pub name: String,
    pub selected: bool,
    pub viewable: bool,
    pub same_elevation_as_previous: bool,
    pub all_levels_selected: bool,
}

/// Returns the tab descriptors displayed by Java's `MultipleLevelsPlanPanel`.
/// A one-level home uses the plain plan panel and therefore has no tab strip.
pub fn level_tabs(home: &Home) -> Vec<LevelTab> {
    if home.levels.len() < 2 || home.selected_level_id.is_none() {
        return Vec::new();
    }
    home.levels
        .iter()
        .enumerate()
        .map(|(index, level)| LevelTab {
            id: level.id.clone(),
            name: level.name.clone(),
            selected: home.selected_level_id.as_ref() == Some(&level.id),
            viewable: level.viewable,
            same_elevation_as_previous: index > 0
                && home.levels[index - 1].elevation == level.elevation,
            all_levels_selected: home.all_levels_selection,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct LevelDialogState {
    pub selected_level_id: ObjectId,
    pub name: String,
    pub viewable: bool,
    pub elevation: f32,
    pub elevation_index: i32,
    pub floor_thickness: f32,
    pub height: f32,
    pub error: Option<String>,
    levels: Vec<Level>,
}

impl LevelDialogState {
    pub fn from_home(home: &Home) -> Option<Self> {
        let selected_level_id = home.selected_level_id.clone()?;
        let selected = home
            .levels
            .iter()
            .find(|level| level.id == selected_level_id)?;
        Some(Self {
            selected_level_id,
            name: selected.name.clone(),
            viewable: selected.viewable,
            elevation: selected.elevation,
            elevation_index: selected.elevation_index,
            floor_thickness: selected.floor_thickness,
            height: selected.height,
            error: None,
            levels: home.levels.clone(),
        })
    }

    pub fn levels(&self) -> &[Level] {
        &self.levels
    }

    pub fn selected_level_index(&self) -> usize {
        self.levels
            .iter()
            .position(|level| level.id == self.selected_level_id)
            .expect("the dialog keeps its selected level in its preview")
    }

    pub fn set_name(&mut self, name: String) {
        self.name = name;
        let selected_id = self.selected_level_id.clone();
        selected_level_mut(&mut self.levels, &selected_id)
            .name
            .clone_from(&self.name);
    }

    pub fn set_viewable(&mut self, viewable: bool) {
        self.viewable = viewable;
        let selected_id = self.selected_level_id.clone();
        selected_level_mut(&mut self.levels, &selected_id).viewable = viewable;
    }

    pub fn set_elevation(&mut self, elevation: f32) {
        if !elevation.is_finite() || elevation == self.elevation {
            return;
        }
        update_level_elevation(&mut self.levels, &self.selected_level_id, elevation);
        let selected = selected_level(&self.levels, &self.selected_level_id);
        self.elevation = selected.elevation;
        self.elevation_index = selected.elevation_index;
    }

    pub fn set_floor_thickness(&mut self, floor_thickness: f32) {
        self.floor_thickness = floor_thickness;
        let selected_id = self.selected_level_id.clone();
        selected_level_mut(&mut self.levels, &selected_id).floor_thickness = floor_thickness;
    }

    pub fn set_height(&mut self, height: f32) {
        self.height = height;
        let selected_id = self.selected_level_id.clone();
        selected_level_mut(&mut self.levels, &selected_id).height = height;
    }

    pub fn floor_thickness_editable(&self) -> bool {
        self.levels.first().is_some_and(|first| {
            selected_level(&self.levels, &self.selected_level_id).elevation != first.elevation
        })
    }

    pub fn can_move_up(&self) -> bool {
        let index = self.selected_level_index();
        index + 1 < self.levels.len()
            && self.levels[index].elevation == self.levels[index + 1].elevation
    }

    pub fn can_move_down(&self) -> bool {
        let index = self.selected_level_index();
        index > 0 && self.levels[index].elevation == self.levels[index - 1].elevation
    }

    pub fn move_up(&mut self) -> bool {
        if !self.can_move_up() {
            return false;
        }
        self.set_elevation_index(self.elevation_index + 1);
        true
    }

    pub fn move_down(&mut self) -> bool {
        if !self.can_move_down() {
            return false;
        }
        self.set_elevation_index(self.elevation_index - 1);
        true
    }

    fn set_elevation_index(&mut self, elevation_index: i32) {
        update_level_elevation_index(&mut self.levels, &self.selected_level_id, elevation_index);
        self.elevation_index = elevation_index;
    }

    pub fn modification(&self) -> LevelModification {
        LevelModification {
            // Java maps an empty text field to null, and `doModifyLevel` then
            // leaves the persisted name unchanged.
            name: if self.name.trim().is_empty() {
                EditValue::Keep
            } else {
                EditValue::Set(self.name.clone())
            },
            viewable: EditValue::Set(self.viewable),
            elevation: EditValue::Set(self.elevation),
            elevation_index: EditValue::Set(self.elevation_index),
            floor_thickness: EditValue::Set(self.floor_thickness),
            height: EditValue::Set(self.height),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LevelSelectionState {
    id: Option<ObjectId>,
    elevation: Option<f32>,
}

impl LevelSelectionState {
    pub fn capture(home: &Home) -> Self {
        let id = home.selected_level_id.clone();
        let elevation = id.as_ref().and_then(|id| {
            home.levels
                .iter()
                .find(|level| level.id == *id)
                .map(|level| level.elevation)
        });
        Self { id, elevation }
    }
}

/// Selects a tab and applies the two listeners installed by Java's
/// `HomeController3D`: selected-level visibility and observer elevation.
pub fn select_level(home: &mut Home, id: &ObjectId) -> bool {
    if home.selected_level_id.as_ref() == Some(id)
        || !home.levels.iter().any(|level| level.id == *id)
    {
        return false;
    }
    let before = LevelSelectionState::capture(home);
    home.selected_level_id = Some(id.clone());
    synchronize_selected_level(home, &before);
    true
}

/// Applies Java's selected-level listeners after a controller edit or undo.
pub fn synchronize_selected_level(home: &mut Home, before: &LevelSelectionState) {
    let after = LevelSelectionState::capture(home);
    // PlanController installs this level-collection listener at construction.
    home.observer_camera.fixed_size = home.levels.len() >= 2;
    if home.environment.observer_camera_elevation_adjusted {
        let old_elevation = before.elevation.unwrap_or(0.0);
        let new_elevation = after.elevation.unwrap_or(0.0);
        if old_elevation != new_elevation {
            let minimum = home
                .levels
                .first()
                .map_or(10.0, |level| 10.0 + level.elevation);
            home.observer_camera.z =
                (home.observer_camera.z + new_elevation - old_elevation).max(minimum);
        }
    }

    let mut visible = true;
    for level in &mut home.levels {
        level.visible = visible;
        if Some(&level.id) == home.selected_level_id.as_ref()
            && !home.environment.all_levels_visible
        {
            visible = false;
        }
    }
}

fn selected_level<'a>(levels: &'a [Level], id: &ObjectId) -> &'a Level {
    levels
        .iter()
        .find(|level| level.id == *id)
        .expect("the selected preview level exists")
}

fn selected_level_mut<'a>(levels: &'a mut [Level], id: &ObjectId) -> &'a mut Level {
    levels
        .iter_mut()
        .find(|level| level.id == *id)
        .expect("the selected preview level exists")
}

fn compare_levels(left: &Level, right: &Level) -> std::cmp::Ordering {
    left.elevation
        .total_cmp(&right.elevation)
        .then(left.elevation_index.cmp(&right.elevation_index))
}

fn update_level_elevation(levels: &mut [Level], id: &ObjectId, elevation: f32) {
    let level_index = levels
        .iter()
        .position(|level| level.id == *id)
        .expect("the selected preview level exists");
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
    let selected = selected_level_mut(levels, id);
    selected.elevation = elevation;
    selected.elevation_index = new_elevation_index;
    levels.sort_by(compare_levels);
}

fn update_level_elevation_index(levels: &mut [Level], id: &ObjectId, elevation_index: i32) {
    let (elevation, old_index) = levels
        .iter()
        .find(|level| level.id == *id)
        .map(|level| (level.elevation, level.elevation_index))
        .expect("the selected preview level exists");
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
    selected_level_mut(levels, id).elevation_index = elevation_index;
    levels.sort_by(compare_levels);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_io::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::Cursor;
    use std::path::Path;

    fn official_home() -> Home {
        read_home_xml(Cursor::new(include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml"
        )))
        .unwrap()
        .home
    }

    #[test]
    fn tabs_match_java_multi_level_visibility_selection_and_same_elevation_marker() {
        let mut home = official_home();
        home.selected_level_id = Some(home.levels[1].id.clone());
        home.levels[1].viewable = false;
        home.levels[2].elevation = home.levels[1].elevation;
        home.levels[2].elevation_index = home.levels[1].elevation_index + 1;
        home.all_levels_selection = true;
        let tabs = level_tabs(&home);
        assert_eq!(tabs.len(), 3);
        assert!(tabs[1].selected);
        assert!(!tabs[1].viewable);
        assert!(tabs[2].same_elevation_as_previous);
        assert!(tabs.iter().all(|tab| tab.all_levels_selected));

        home.levels.truncate(1);
        home.selected_level_id = Some(home.levels[0].id.clone());
        assert!(level_tabs(&home).is_empty());
    }

    #[test]
    fn dialog_preview_reorders_peers_and_builds_complete_controller_patch() {
        let mut home = official_home();
        let selected = home.levels[0].id.clone();
        let target_elevation = home.levels[1].elevation;
        home.selected_level_id = Some(selected.clone());
        let mut dialog = LevelDialogState::from_home(&home).unwrap();
        dialog.set_name("Garden".into());
        dialog.set_viewable(false);
        dialog.set_elevation(target_elevation);
        assert_eq!(dialog.elevation_index, 1);
        assert!(dialog.can_move_down());
        assert!(dialog.move_down());
        assert_eq!(dialog.elevation_index, 0);
        assert!(dialog.can_move_up());
        assert!(dialog.move_up());
        dialog.set_floor_thickness(18.0);
        dialog.set_height(275.0);

        let selected_preview = dialog
            .levels()
            .iter()
            .find(|level| level.id == selected)
            .unwrap();
        assert_eq!(selected_preview.name, "Garden");
        assert!(!selected_preview.viewable);
        assert_eq!(selected_preview.elevation_index, 1);
        assert_eq!(
            dialog.modification(),
            LevelModification {
                name: EditValue::Set("Garden".into()),
                viewable: EditValue::Set(false),
                elevation: EditValue::Set(target_elevation),
                elevation_index: EditValue::Set(1),
                floor_thickness: EditValue::Set(18.0),
                height: EditValue::Set(275.0),
            }
        );
    }

    #[test]
    fn tab_selection_updates_java_3d_visibility_and_adjusted_observer_elevation() {
        let mut home = official_home();
        home.environment.all_levels_visible = false;
        home.environment.observer_camera_elevation_adjusted = true;
        let first = home.levels[0].id.clone();
        let last = home.levels.last().unwrap().id.clone();
        home.selected_level_id = Some(first);
        let old_z = home.observer_camera.z;
        let elevation_delta = home.levels.last().unwrap().elevation - home.levels[0].elevation;

        assert!(select_level(&mut home, &last));
        assert_eq!(home.observer_camera.z, old_z + elevation_delta);
        assert!(home.observer_camera.fixed_size);
        assert!(home.levels.iter().all(|level| level.visible));
        assert!(!home.modified, "tab selection is transient in Java");
    }

    #[test]
    fn java_sources_pin_dialog_table_and_tab_interactions() {
        let level_panel = include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/LevelPanel.java"
        );
        let tabs = include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/MultipleLevelsPlanPanel.java"
        );
        let home_controller = include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller/HomeController.java"
        );
        assert!(level_panel.contains("Level [] levels = controller.getLevels()"));
        assert!(level_panel.contains("levels [this.levels.length - rowIndex - 1]"));
        assert!(
            level_panel
                .contains("controller.setElevationIndex(controller.getElevationIndex() + 1)")
        );
        assert!(tabs.contains("if (levels.size() < 2 || home.getSelectedLevel() == null)"));
        assert!(tabs.contains("controller.addLevel()"));
        assert!(tabs.contains("controller.modifySelectedLevel()"));
        assert!(
            home_controller.contains("boolean homeContainsOneSelectedLevel = levels.size() > 1")
        );
    }

    #[test]
    fn immutable_real_fixture_builds_level_ui_state_without_writes() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.is_file() {
            return;
        }
        let metadata = std::fs::metadata(path).unwrap();
        let original_len = metadata.len();
        let original_modified = metadata.modified().ok();
        let home = read_home(File::open(path).unwrap()).unwrap().home;
        let tabs = level_tabs(&home);
        if home.levels.len() >= 2 && home.selected_level_id.is_some() {
            assert_eq!(tabs.len(), home.levels.len());
            let dialog = LevelDialogState::from_home(&home).unwrap();
            assert_eq!(dialog.levels().len(), home.levels.len());
        }
        let after = std::fs::metadata(path).unwrap();
        assert_eq!(after.len(), original_len);
        assert_eq!(after.modified().ok(), original_modified);
    }
}
