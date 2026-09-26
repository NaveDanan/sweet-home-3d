//! Java-shaped state for desktop camera dialogs and runtime camera menus.

use sh3d_command::{Home3DCameraController, ObserverCameraModification};
use sh3d_core::{Home, ObjectId};
use sh3d_photo::{PhotoQuality, PhotoRenderOptions};

pub const JAVA_MAXIMUM_LENGTH_CM: f32 = 500_000.0;
pub const JAVA_MAXIMUM_ELEVATION_CM: f32 = 10_000.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCameraMenuEntry {
    pub id: ObjectId,
    pub name: String,
}

pub fn stored_camera_menu_entries(home: &Home) -> Vec<StoredCameraMenuEntry> {
    home.stored_cameras
        .iter()
        .map(|camera| StoredCameraMenuEntry {
            id: camera.id.clone(),
            name: camera.name.clone().unwrap_or_default(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObserverCameraDialogState {
    pub x: f32,
    pub y: f32,
    pub elevation: f32,
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    pub field_of_view_degrees: f32,
    pub elevation_adjusted: bool,
    pub elevation_adjustment_editable: bool,
    pub minimum_elevation: f32,
    selected_level_elevation: Option<f32>,
}

impl ObserverCameraDialogState {
    pub fn from_home(home: &Home, controller: Home3DCameraController) -> Self {
        let modification = controller.observer_camera_modification(home);
        Self {
            x: modification.x,
            y: modification.y,
            elevation: modification.elevation,
            yaw_degrees: modification.yaw.to_degrees().round(),
            pitch_degrees: modification.pitch.to_degrees().round(),
            field_of_view_degrees: modification.field_of_view.to_degrees().round(),
            elevation_adjusted: modification.elevation_adjusted,
            elevation_adjustment_editable: controller.observer_elevation_adjustment_editable(home),
            minimum_elevation: controller.observer_minimum_elevation(home),
            selected_level_elevation: home.selected_level_id.as_ref().and_then(|selected| {
                home.levels
                    .iter()
                    .find(|level| &level.id == selected)
                    .map(|level| level.elevation)
            }),
        }
    }

    /// Java changes the displayed elevation when the relative-to-level check
    /// box is toggled; committing later converts it back to an absolute Z.
    pub fn set_elevation_adjusted(&mut self, adjusted: bool) {
        if adjusted == self.elevation_adjusted || !self.elevation_adjustment_editable {
            return;
        }
        if let Some(level_elevation) = self.selected_level_elevation {
            if adjusted {
                self.elevation -= level_elevation;
            } else {
                self.elevation += level_elevation;
            }
        }
        self.elevation_adjusted = adjusted;
    }

    pub fn modification(&self) -> Option<ObserverCameraModification> {
        let valid = self.x.is_finite()
            && self.y.is_finite()
            && self.elevation.is_finite()
            && self.yaw_degrees.is_finite()
            && self.pitch_degrees.is_finite()
            && self.field_of_view_degrees.is_finite()
            && self.x.abs() <= JAVA_MAXIMUM_LENGTH_CM
            && self.y.abs() <= JAVA_MAXIMUM_LENGTH_CM
            && self.elevation <= JAVA_MAXIMUM_ELEVATION_CM
            && (-10_000.0..=10_000.0).contains(&self.yaw_degrees)
            && (-90.0..=90.0).contains(&self.pitch_degrees)
            && (2.0..=120.0).contains(&self.field_of_view_degrees);
        valid.then_some(ObserverCameraModification {
            x: self.x,
            y: self.y,
            elevation: self.elevation,
            elevation_adjusted: self.elevation_adjusted,
            yaw: self.yaw_degrees.to_radians(),
            pitch: self.pitch_degrees.to_radians(),
            field_of_view: self.field_of_view_degrees.to_radians(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePointOfViewDialogState {
    pub name: String,
    pub existing_names: Vec<String>,
}

impl StorePointOfViewDialogState {
    pub fn new(home: &Home, suggested_name: String) -> Self {
        Self {
            name: suggested_name,
            existing_names: home
                .stored_cameras
                .iter()
                .filter_map(|camera| camera.name.clone())
                .collect(),
        }
    }

    pub fn committed_name(&self) -> Option<String> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCameraChoice {
    pub id: ObjectId,
    pub name: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletePointsOfViewDialogState {
    pub cameras: Vec<StoredCameraChoice>,
    pub confirming: bool,
}

impl DeletePointsOfViewDialogState {
    pub fn from_home(home: &Home) -> Self {
        Self {
            cameras: stored_camera_choices(home, false),
            confirming: false,
        }
    }

    pub fn toggle(&mut self, id: &ObjectId) {
        if let Some(camera) = self.cameras.iter_mut().find(|camera| &camera.id == id) {
            camera.selected = !camera.selected;
        }
    }

    pub fn selected_ids(&self) -> Vec<ObjectId> {
        self.cameras
            .iter()
            .filter(|camera| camera.selected)
            .map(|camera| camera.id.clone())
            .collect()
    }

    pub fn begin_confirmation(&mut self) -> bool {
        self.confirming = !self.selected_ids().is_empty();
        self.confirming
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCameraPhotosDialogState {
    pub cameras: Vec<StoredCameraChoice>,
    pub width: u32,
    pub height: u32,
    pub quality: u32,
}

impl StoredCameraPhotosDialogState {
    pub fn from_home(home: &Home) -> Self {
        Self {
            cameras: stored_camera_choices(home, true),
            width: home.environment.photo_width.clamp(10, 10_000),
            height: home.environment.photo_height.clamp(10, 10_000),
            quality: home.environment.photo_quality.min(3),
        }
    }

    pub fn toggle(&mut self, id: &ObjectId) {
        if let Some(camera) = self.cameras.iter_mut().find(|camera| &camera.id == id) {
            camera.selected = !camera.selected;
        }
    }

    pub fn selected_ids(&self) -> Vec<ObjectId> {
        self.cameras
            .iter()
            .filter(|camera| camera.selected)
            .map(|camera| camera.id.clone())
            .collect()
    }

    pub fn render_options(&self) -> PhotoRenderOptions {
        let mut options = PhotoRenderOptions::for_quality(if self.quality == 3 {
            PhotoQuality::High
        } else {
            PhotoQuality::Low
        });
        if self.quality == 1 {
            options.samples_per_pixel = 4;
        }
        options.width = self.width.clamp(10, 10_000);
        options.height = self.height.clamp(10, 10_000);
        options
    }
}

fn stored_camera_choices(home: &Home, selected: bool) -> Vec<StoredCameraChoice> {
    home.stored_cameras
        .iter()
        .map(|camera| StoredCameraChoice {
            id: camera.id.clone(),
            name: camera.name.clone().unwrap_or_default(),
            selected,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{Camera, CameraKind, Level};
    use sh3d_io::{read_home, read_home_xml};
    use std::{collections::BTreeMap, fs::File, io::Cursor, path::Path};

    fn camera(id: &str, name: &str, x: f32) -> Camera {
        let mut camera = Camera::top();
        camera.id = id.into();
        camera.name = Some(name.to_owned());
        camera.x = x;
        camera
    }

    fn level(id: &str, name: &str, elevation: f32) -> Level {
        Level {
            id: id.into(),
            properties: BTreeMap::new(),
            name: name.to_owned(),
            elevation,
            floor_thickness: 20.0,
            height: 250.0,
            elevation_index: 0,
            background_image: None,
            visible: true,
            viewable: true,
        }
    }

    #[test]
    fn dynamic_menu_and_dialog_choices_preserve_source_camera_order() {
        let mut home = Home::default();
        home.stored_cameras = vec![
            camera("third", "Third", 3.0),
            camera("first", "First", 1.0),
            camera("second", "Second", 2.0),
        ];
        assert_eq!(
            stored_camera_menu_entries(&home)
                .into_iter()
                .map(|entry| (entry.id, entry.name))
                .collect::<Vec<_>>(),
            [
                (ObjectId::from("third"), "Third".to_owned()),
                (ObjectId::from("first"), "First".to_owned()),
                (ObjectId::from("second"), "Second".to_owned()),
            ]
        );
        let photos = StoredCameraPhotosDialogState::from_home(&home);
        assert!(photos.cameras.iter().all(|camera| camera.selected));
        assert_eq!(photos.render_options().width, home.environment.photo_width);
        let delete = DeletePointsOfViewDialogState::from_home(&home);
        assert!(delete.cameras.iter().all(|camera| !camera.selected));
    }

    #[test]
    fn observer_dialog_uses_degrees_and_level_relative_elevation() {
        let mut home = Home::default();
        home.levels = vec![
            level("lower", "Lower", -50.0),
            level("upper", "Upper", 300.0),
        ];
        home.selected_level_id = Some("upper".into());
        home.active_camera = CameraKind::Observer;
        home.observer_camera.x = 120.0;
        home.observer_camera.y = 220.0;
        home.observer_camera.z = 470.0;
        home.observer_camera.yaw = 45_f32.to_radians();
        home.observer_camera.pitch = -15_f32.to_radians();
        home.observer_camera.field_of_view = 63_f32.to_radians();
        home.environment.observer_camera_elevation_adjusted = false;
        let controller = Home3DCameraController::default();
        let mut dialog = ObserverCameraDialogState::from_home(&home, controller);
        assert_eq!(dialog.elevation, 470.0);
        assert_eq!(dialog.yaw_degrees, 45.0);
        assert_eq!(dialog.pitch_degrees, -15.0);
        assert_eq!(dialog.field_of_view_degrees, 63.0);
        assert_eq!(dialog.minimum_elevation, -40.0);

        dialog.set_elevation_adjusted(true);
        assert_eq!(dialog.elevation, 170.0);
        let modification = dialog.modification().unwrap();
        assert!(modification.elevation_adjusted);
        assert_eq!(modification.elevation, 170.0);
        assert!((modification.yaw - 45_f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn stored_and_delete_dialogs_trim_validate_toggle_and_confirm() {
        let mut home = Home::default();
        home.stored_cameras = vec![camera("one", "One", 1.0), camera("two", "Two", 2.0)];
        let mut store = StorePointOfViewDialogState::new(&home, " now ".to_owned());
        assert_eq!(store.existing_names, ["One", "Two"]);
        assert_eq!(store.committed_name().as_deref(), Some("now"));
        store.name = "  ".to_owned();
        assert!(store.committed_name().is_none());

        let mut delete = DeletePointsOfViewDialogState::from_home(&home);
        assert!(!delete.begin_confirmation());
        delete.toggle(&ObjectId::from("two"));
        assert!(delete.begin_confirmation());
        assert_eq!(delete.selected_ids(), [ObjectId::from("two")]);
    }

    #[test]
    fn java_sources_pin_menu_order_store_delete_and_observer_controls() {
        let home_pane = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/HomePane.java"
        ));
        let observer_panel = String::from_utf8_lossy(include_bytes!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/swing/ObserverCameraPanel.java"
        ));
        assert!(home_pane.contains("for (final Camera camera : storedCameras)"));
        assert!(home_pane.contains("new AbstractAction(camera.getName())"));
        assert!(home_pane.contains("showStoreCameraDialog(String cameraName)"));
        assert!(home_pane.contains("showDeletedCamerasDialog()"));
        assert!(
            observer_panel
                .contains("new SpinnerNumberModel(new Float(0), new Float(-90), new Float(90)")
        );
        assert!(
            observer_panel
                .contains("new SpinnerNumberModel(new Float(10), new Float(2), new Float(120)")
        );
    }

    #[test]
    fn official_multilevel_fixture_builds_relative_observer_and_runtime_camera_order() {
        let mut home = read_home_xml(Cursor::new(include_str!(
            "../../../../sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/io/resources/examples/2BedroomHouseWithBasement.xml"
        )))
        .unwrap()
        .home;
        let controller = Home3DCameraController::default();
        let first = controller.store_current_camera(&mut home, "First");
        home.top_camera.x += 25.0;
        let second = controller.store_current_camera(&mut home, "Second");
        let ordered = stored_camera_menu_entries(&home)
            .into_iter()
            .map(|camera| camera.id)
            .collect::<Vec<_>>();
        assert_eq!(&ordered[..2], &[second, first]);
        let dialog = ObserverCameraDialogState::from_home(&home, controller);
        assert!(dialog.elevation_adjustment_editable);
        assert!(dialog.modification().is_some());
    }

    #[test]
    fn immutable_real_fixture_builds_camera_dialogs_without_writes() {
        let source = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !source.is_file() {
            return;
        }
        let before = std::fs::metadata(source).unwrap().len();
        let home = read_home(File::open(source).unwrap()).unwrap().home;
        assert_eq!(
            stored_camera_menu_entries(&home).len(),
            home.stored_cameras.len()
        );
        assert!(
            ObserverCameraDialogState::from_home(&home, Home3DCameraController::default())
                .modification()
                .is_some()
        );
        assert_eq!(std::fs::metadata(source).unwrap().len(), before);
    }
}
