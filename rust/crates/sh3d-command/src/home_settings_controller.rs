//! Source-derived edits for compass, 3D environment, and page setup state.

use crate::home_furniture_controller::EditValue;
use sh3d_core::{Compass, Home, HomeEnvironment, HomePrint, HomeTexture};
use sh3d_undo::{ContextEdit, ContextUndoHistory};

pub const COMPASS_UNDO_MODIFY_KEY: &str = "CompassController.undoModifyCompassName";
pub const HOME_3D_ATTRIBUTES_UNDO_MODIFY_KEY: &str =
    "Home3DAttributesController.undoModify3DAttributesName";
pub const PAGE_SETUP_UNDO_MODIFY_KEY: &str = "PageSetupController.undoPageSetupName";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompassModification {
    pub x: EditValue<f32>,
    pub y: EditValue<f32>,
    pub diameter: EditValue<f32>,
    pub visible: EditValue<bool>,
    /// Degrees, matching the controller-facing Java property.
    pub north_direction_in_degrees: EditValue<f32>,
    /// Degrees, matching the controller-facing Java property.
    pub latitude_in_degrees: EditValue<f32>,
    /// Degrees, matching the controller-facing Java property.
    pub longitude_in_degrees: EditValue<f32>,
    /// Java's controller always supplies a concrete time-zone identifier.
    /// `Keep` preserves the core model's `None = platform default` sentinel.
    pub time_zone: EditValue<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Home3DAttributesModification {
    pub realistic_sky: EditValue<sh3d_core::sky::SkySettings>,
    pub ground_color: EditValue<u32>,
    /// `Set(None)` is Java's colored ground branch.
    pub ground_texture: EditValue<Option<HomeTexture>>,
    pub background_image_visible_on_ground_3d: EditValue<bool>,
    pub sky_color: EditValue<u32>,
    /// `Set(None)` is Java's colored sky branch.
    pub sky_texture: EditValue<Option<HomeTexture>>,
    pub light_color: EditValue<u32>,
    pub walls_alpha: EditValue<f32>,
}

pub struct CompassController;

impl CompassController {
    pub fn modify(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &CompassModification,
    ) {
        let before = CompassState::capture(home);
        apply_compass_modification(&mut home.compass, modification);
        home.modified = true;
        let after = CompassState::capture(home);
        history.post_edit(CompassStateEdit { before, after });
    }
}

pub type CompassEditController = CompassController;

pub struct Home3DAttributesController;

impl Home3DAttributesController {
    /// Changes the surroundings preset and its reserved area as one undo step.
    pub fn select_surroundings(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        preset: &str,
        clear_area: [f32; 4],
    ) {
        let before = EnvironmentState::capture(home);
        if preset == "subron" {
            home.environment.properties.insert(
                sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
                "subron".into(),
            );
            home.environment.properties.insert(
                sh3d_core::SURROUNDINGS_AREA_PROPERTY.into(),
                clear_area.map(|v| v.to_string()).join(",").into(),
            );
        } else if preset == "authored" {
            home.environment.properties.insert(
                sh3d_core::SURROUNDINGS_PRESET_PROPERTY.into(),
                "authored".into(),
            );
            home.environment.properties.remove(sh3d_core::SURROUNDINGS_AREA_PROPERTY);
        } else {
            home.environment
                .properties
                .remove(sh3d_core::SURROUNDINGS_PRESET_PROPERTY);
            home.environment
                .properties
                .remove(sh3d_core::SURROUNDINGS_AREA_PROPERTY);
        }
        home.modified = true;
        let after = EnvironmentState::capture(home);
        history.post_edit(EnvironmentStateEdit { before, after });
    }

    pub fn modify(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        modification: &Home3DAttributesModification,
    ) {
        if let EditValue::Set(settings) = &modification.realistic_sky {
            if settings.validate().is_err() { return; }
        }
        let before = EnvironmentState::capture(home);
        apply_environment_modification(&mut home.environment, modification);
        home.modified = true;
        let after = EnvironmentState::capture(home);
        history.post_edit(EnvironmentStateEdit { before, after });
    }
}

pub type Home3DAttributesEditController = Home3DAttributesController;

pub struct PageSetupController;

impl PageSetupController {
    /// Replaces the complete nullable `HomePrint`, matching Java's single `PRINT` property.
    pub fn modify(
        home: &mut Home,
        history: &mut ContextUndoHistory<Home>,
        print: Option<HomePrint>,
    ) {
        let before = PrintState::capture(home);
        home.print = print;
        home.modified = true;
        let after = PrintState::capture(home);
        history.post_edit(PrintStateEdit { before, after });
    }
}

pub type PageSetupEditController = PageSetupController;

fn apply_compass_modification(compass: &mut Compass, edit: &CompassModification) {
    if let EditValue::Set(value) = edit.x {
        compass.x = value;
    }
    if let EditValue::Set(value) = edit.y {
        compass.y = value;
    }
    if let EditValue::Set(value) = edit.diameter {
        compass.diameter = value;
    }
    if let EditValue::Set(value) = edit.visible {
        compass.visible = value;
    }
    if let EditValue::Set(value) = edit.north_direction_in_degrees {
        compass.north_direction = value.to_radians();
    }
    if let EditValue::Set(value) = edit.latitude_in_degrees {
        compass.latitude = value.to_radians();
    }
    if let EditValue::Set(value) = edit.longitude_in_degrees {
        compass.longitude = value.to_radians();
    }
    if let EditValue::Set(value) = &edit.time_zone {
        compass.time_zone = Some(value.clone());
    }
}

fn apply_environment_modification(
    environment: &mut HomeEnvironment,
    edit: &Home3DAttributesModification,
) {
    if let EditValue::Set(settings) = &edit.realistic_sky {
        environment.set_sky_settings(settings).expect("validated sky authoring");
    }
    if let EditValue::Set(value) = edit.ground_color {
        environment.ground_color = value;
    }
    if let EditValue::Set(value) = &edit.ground_texture {
        environment.ground_texture.clone_from(value);
    }
    if let EditValue::Set(value) = edit.background_image_visible_on_ground_3d {
        environment.background_image_visible_on_ground_3d = value;
    }
    if let EditValue::Set(value) = edit.sky_color {
        environment.sky_color = value;
    }
    if let EditValue::Set(value) = &edit.sky_texture {
        environment.sky_texture.clone_from(value);
    }
    if let EditValue::Set(value) = edit.light_color {
        environment.light_color = value;
    }
    if let EditValue::Set(value) = edit.walls_alpha {
        environment.walls_alpha = value;
    }
}

#[derive(Debug, Clone, PartialEq)]
struct CompassState(Compass);

impl CompassState {
    fn capture(home: &Home) -> Self {
        Self(home.compass.clone())
    }

    fn apply(&self, home: &mut Home) {
        home.compass.clone_from(&self.0);
        home.modified = true;
    }
}

struct CompassStateEdit {
    before: CompassState,
    after: CompassState,
}

impl ContextEdit<Home> for CompassStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        COMPASS_UNDO_MODIFY_KEY
    }
}

#[derive(Debug, Clone, PartialEq)]
struct EnvironmentState(HomeEnvironment);

impl EnvironmentState {
    fn capture(home: &Home) -> Self {
        Self(home.environment.clone())
    }

    fn apply(&self, home: &mut Home) {
        home.environment.clone_from(&self.0);
        home.modified = true;
    }
}

struct EnvironmentStateEdit {
    before: EnvironmentState,
    after: EnvironmentState,
}

impl ContextEdit<Home> for EnvironmentStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        HOME_3D_ATTRIBUTES_UNDO_MODIFY_KEY
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PrintState(Option<HomePrint>);

impl PrintState {
    fn capture(home: &Home) -> Self {
        Self(home.print.clone())
    }

    fn apply(&self, home: &mut Home) {
        home.print.clone_from(&self.0);
        home.modified = true;
    }
}

struct PrintStateEdit {
    before: PrintState,
    after: PrintState,
}

impl ContextEdit<Home> for PrintStateEdit {
    fn undo(&mut self, home: &mut Home) {
        self.before.apply(home);
    }

    fn redo(&mut self, home: &mut Home) {
        self.after.apply(home);
    }

    fn presentation_key(&self) -> &str {
        PAGE_SETUP_UNDO_MODIFY_KEY
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::{ContentProperty, PaperOrientation};
    use sh3d_io::{read_home, read_home_xml};
    use std::fs::File;
    use std::io::BufReader;
    use std::path::{Path, PathBuf};

    fn repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn official_home() -> Home {
        read_home_xml(BufReader::new(
            File::open(repository_root().join(
                "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/homeTest.xml",
            ))
            .unwrap(),
        ))
        .unwrap()
        .home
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

    fn texture(name: &str) -> HomeTexture {
        HomeTexture {
            catalog_id: Some(format!("{name}-id")),
            name: name.into(),
            creator: Some("Controller test".into()),
            image: ContentProperty(format!("jar:test!/{name}.png")),
            width: 25.0,
            height: 35.0,
            x_offset: 0.1,
            y_offset: 0.2,
            angle: 0.3,
            scale: 1.25,
            fitting_area: false,
            left_to_right_oriented: true,
        }
    }

    #[test]
    fn official_compass_edit_converts_degrees_and_roundtrips_all_fields() {
        let mut home = official_home();
        home.compass
            .properties
            .insert("preserved".into(), "value".into());
        let before = CompassState::capture(&home);
        let selection = home.selected_item_ids().to_vec();
        let mut history = ContextUndoHistory::new();

        CompassController::modify(
            &mut home,
            &mut history,
            &CompassModification {
                x: EditValue::Set(123.0),
                y: EditValue::Set(456.0),
                diameter: EditValue::Set(78.0),
                visible: EditValue::Set(false),
                north_direction_in_degrees: EditValue::Set(90.0),
                latitude_in_degrees: EditValue::Set(45.0),
                longitude_in_degrees: EditValue::Set(-30.0),
                time_zone: EditValue::Set("Asia/Jerusalem".into()),
            },
        );

        assert_eq!((home.compass.x, home.compass.y), (123.0, 456.0));
        assert_eq!(home.compass.diameter, 78.0);
        assert!(!home.compass.visible);
        assert!((home.compass.north_direction - std::f32::consts::FRAC_PI_2).abs() < 1E-6);
        assert!((home.compass.latitude - std::f32::consts::FRAC_PI_4).abs() < 1E-6);
        assert!((home.compass.longitude.to_degrees() + 30.0).abs() < 1E-5);
        assert_eq!(home.compass.time_zone.as_deref(), Some("Asia/Jerusalem"));
        assert_eq!(home.compass.id, before.0.id);
        assert_eq!(home.compass.properties, before.0.properties);
        assert_eq!(home.selected_item_ids(), selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(COMPASS_UNDO_MODIFY_KEY)
        );
        let after = CompassState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(CompassState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(CompassState::capture(&home), after);
    }

    #[test]
    fn compass_keep_preserves_platform_default_time_zone_sentinel() {
        let mut home = official_home();
        home.compass.time_zone = None;
        let original_y = home.compass.y;
        let mut history = ContextUndoHistory::new();
        CompassController::modify(
            &mut home,
            &mut history,
            &CompassModification {
                x: EditValue::Set(10.0),
                ..CompassModification::default()
            },
        );
        assert_eq!(home.compass.x, 10.0);
        assert_eq!(home.compass.y, original_y);
        assert!(home.compass.time_zone.is_none());
    }

    #[test]
    fn official_environment_edit_handles_colored_and_textured_nullable_branches() {
        let mut home = official_home();
        home.environment.ground_texture = Some(texture("old-ground"));
        home.environment.sky_texture = None;
        let before = EnvironmentState::capture(&home);
        let selection = home.selected_item_ids().to_vec();
        let preserved_ceiling_light = home.environment.ceiling_light_color;
        let preserved_drawing_mode = home.environment.drawing_mode;
        let sky = texture("new-sky");
        let mut history = ContextUndoHistory::new();

        Home3DAttributesController::modify(
            &mut home,
            &mut history,
            &Home3DAttributesModification {
                ground_color: EditValue::Set(0xFF_11_22_33),
                realistic_sky: EditValue::Keep,
                ground_texture: EditValue::Set(None),
                background_image_visible_on_ground_3d: EditValue::Set(true),
                sky_color: EditValue::Set(0xFF_44_55_66),
                sky_texture: EditValue::Set(Some(sky.clone())),
                light_color: EditValue::Set(0xFF_77_88_99),
                walls_alpha: EditValue::Set(0.625),
            },
        );

        assert_eq!(home.environment.ground_color, 0xFF_11_22_33);
        assert!(home.environment.ground_texture.is_none());
        assert!(home.environment.background_image_visible_on_ground_3d);
        assert_eq!(home.environment.sky_color, 0xFF_44_55_66);
        assert_eq!(home.environment.sky_texture, Some(sky));
        assert_eq!(home.environment.light_color, 0xFF_77_88_99);
        assert_eq!(home.environment.walls_alpha, 0.625);
        assert_eq!(
            home.environment.ceiling_light_color,
            preserved_ceiling_light
        );
        assert_eq!(home.environment.drawing_mode, preserved_drawing_mode);
        assert_eq!(home.selected_item_ids(), selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(HOME_3D_ATTRIBUTES_UNDO_MODIFY_KEY)
        );
        let after = EnvironmentState::capture(&home);
        history.undo(&mut home).unwrap();
        assert_eq!(EnvironmentState::capture(&home), before);
        history.redo(&mut home).unwrap();
        assert_eq!(EnvironmentState::capture(&home), after);
    }

    #[test]
    fn surroundings_selection_roundtrips_and_undo_restores_only_environment() {
        let mut home = Home::default();
        let original = home.environment.clone();
        let mut history = ContextUndoHistory::new();
        Home3DAttributesController::select_surroundings(
            &mut home,
            &mut history,
            "subron",
            [250.0, -700.0, 5000.0, 6000.0],
        );
        let saved = sh3d_io::write_home_xml(&home).unwrap();
        let loaded = sh3d_io::read_home_xml(std::io::Cursor::new(saved))
            .unwrap()
            .home;
        assert_eq!(loaded.environment.surroundings_preset(), "subron");
        assert_eq!(
            loaded.environment.surroundings_clear_area(),
            [250.0, -700.0, 5000.0, 6000.0]
        );
        history.undo(&mut home).unwrap();
        assert_eq!(home.environment, original);
        history.redo(&mut home).unwrap();
        assert_eq!(home.environment.surroundings_preset(), "subron");
        Home3DAttributesController::select_surroundings(
            &mut home,
            &mut history,
            "default",
            [0.0; 4],
        );
        assert_eq!(home.environment.surroundings_preset(), "default");
        history.undo(&mut home).unwrap();
        assert_eq!(home.environment.surroundings_preset(), "subron");
    }

    #[test]
    fn authored_surroundings_roundtrips_and_preserves_placed_vegetation_on_undo() {
        let mut home = Home::default();
        let vegetation = vec![sh3d_core::SurroundingsVegetationInstance {
            id: "garden-tree".into(),
            resource_key: "broadleaf-tree-small-02".into(),
            position_cm: [-260.0, 950.0, 0.0],
            yaw_radians: 0.35,
            scale: 0.46,
        }];
        home.environment.set_surroundings_vegetation_instances(&vegetation).unwrap();
        let original = home.environment.clone();
        let mut history = ContextUndoHistory::new();
        Home3DAttributesController::select_surroundings(
            &mut home, &mut history, "authored", [0.0; 4],
        );
        let saved = sh3d_io::write_home_xml(&home).unwrap();
        let loaded = sh3d_io::read_home_xml(std::io::Cursor::new(saved)).unwrap().home;
        assert_eq!(loaded.environment.surroundings_preset(), "authored");
        assert_eq!(loaded.environment.surroundings_vegetation_instances().unwrap(), vegetation);
        history.undo(&mut home).unwrap();
        assert_eq!(home.environment, original);
        history.redo(&mut home).unwrap();
        assert_eq!(home.environment.surroundings_preset(), "authored");
        Home3DAttributesController::select_surroundings(
            &mut home, &mut history, "default", [0.0; 4],
        );
        assert_eq!(home.environment.surroundings_vegetation_instances().unwrap(), vegetation);
        history.undo(&mut home).unwrap();
        assert_eq!(home.environment.surroundings_preset(), "authored");
    }

    #[test]
    fn page_setup_replaces_complete_nullable_print_and_roundtrips_level_order() {
        let mut home = official_multilevel_home();
        assert!(home.print.is_none());
        let printed_levels = home
            .levels
            .iter()
            .rev()
            .map(|level| level.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(printed_levels.len(), 3);
        let print = HomePrint {
            paper_orientation: PaperOrientation::ReverseLandscape,
            paper_width: 612.0,
            paper_height: 792.0,
            paper_top_margin: 36.0,
            paper_left_margin: 40.0,
            paper_bottom_margin: 42.0,
            paper_right_margin: 44.0,
            furniture_printed: true,
            plan_printed: true,
            printed_level_ids: Some(printed_levels.clone()),
            view_3d_printed: false,
            plan_scale: Some(0.02),
            header_format: Some("$name".into()),
            footer_format: None,
        };
        let selection = home.selected_item_ids().to_vec();
        let mut history = ContextUndoHistory::new();

        PageSetupController::modify(&mut home, &mut history, Some(print.clone()));
        assert_eq!(home.print, Some(print.clone()));
        assert_eq!(
            home.print.as_ref().unwrap().printed_level_ids,
            Some(printed_levels)
        );
        assert_eq!(home.selected_item_ids(), selection);
        assert_eq!(
            history.undo_presentation_key(),
            Some(PAGE_SETUP_UNDO_MODIFY_KEY)
        );
        history.undo(&mut home).unwrap();
        assert!(home.print.is_none());
        history.redo(&mut home).unwrap();
        assert_eq!(home.print, Some(print));

        let mut clear_history = ContextUndoHistory::new();
        PageSetupController::modify(&mut home, &mut clear_history, None);
        assert!(home.print.is_none());
        clear_history.undo(&mut home).unwrap();
        assert!(home.print.is_some());
        clear_history.redo(&mut home).unwrap();
        assert!(home.print.is_none());
    }

    #[test]
    fn source_keys_units_nullable_texture_and_print_branches_are_pinned() {
        let source_dir = repository_root().join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/src/com/eteks/sweethome3d/viewcontroller",
        );
        for (file, fragments) in [
            (
                "CompassController.java",
                &[
                    "\"undoModifyCompassName\"",
                    "Math.toRadians(getNorthDirectionInDegrees())",
                    "Math.toRadians(getLatitudeInDegrees())",
                    "Math.toRadians(getLongitudeInDegrees())",
                    "compass.setTimeZone(timeZone)",
                ][..],
            ),
            (
                "Home3DAttributesController.java",
                &[
                    "\"undoModify3DAttributesName\"",
                    "getGroundPaint() == EnvironmentPaint.TEXTURED",
                    "getSkyPaint() == EnvironmentPaint.TEXTURED",
                    "homeEnvironment.setGroundTexture(groundTexture)",
                    "homeEnvironment.setWallsAlpha(wallsAlpha)",
                ][..],
            ),
            (
                "PageSetupController.java",
                &[
                    "public enum Property {PRINT}",
                    "\"undoPageSetupName\"",
                    "HomePrint oldHomePrint = this.home.getPrint()",
                    "this.home.setPrint(this.oldHomePrint)",
                    "this.home.setPrint(this.homePrint)",
                ][..],
            ),
        ] {
            let bytes = std::fs::read(source_dir.join(file)).unwrap();
            let source = String::from_utf8_lossy(&bytes);
            for fragment in fragments {
                assert!(source.contains(fragment), "{file} missing {fragment}");
            }
        }
    }

    #[test]
    fn real_project_global_setting_edits_are_memory_only() {
        let path = Path::new(r"C:\Users\naved\OneDrive\Documents\our-new-home-v2.sh3d");
        if !path.exists() {
            return;
        }
        let before_metadata = std::fs::metadata(path).unwrap();
        let mut result = read_home(File::open(path).unwrap()).unwrap();

        let mut compass_history = ContextUndoHistory::new();
        let compass_visible = result.home.compass.visible;
        CompassController::modify(
            &mut result.home,
            &mut compass_history,
            &CompassModification {
                visible: EditValue::Set(!compass_visible),
                ..CompassModification::default()
            },
        );
        compass_history.undo(&mut result.home).unwrap();

        let mut environment_history = ContextUndoHistory::new();
        let walls_alpha = result.home.environment.walls_alpha;
        Home3DAttributesController::modify(
            &mut result.home,
            &mut environment_history,
            &Home3DAttributesModification {
                walls_alpha: EditValue::Set(walls_alpha),
                ..Home3DAttributesModification::default()
            },
        );
        environment_history.undo(&mut result.home).unwrap();

        let original_print = result.home.print.clone();
        let mut print_history = ContextUndoHistory::new();
        PageSetupController::modify(&mut result.home, &mut print_history, None);
        print_history.undo(&mut result.home).unwrap();
        assert_eq!(result.home.print, original_print);

        let after_metadata = std::fs::metadata(path).unwrap();
        assert_eq!(before_metadata.len(), after_metadata.len());
        assert_eq!(
            before_metadata.modified().ok(),
            after_metadata.modified().ok()
        );
    }
}
