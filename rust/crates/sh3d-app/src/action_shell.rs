#[cfg(not(test))]
use crate::library_import::platform_default_paths;
use sh3d_catalog::{
    FileUserPreferencesPaths, PortablePreferences, PreferenceDefaults, PreferenceLengthUnit,
    SweetHomePreferenceState,
};
use sh3d_i18n::{I18nCatalog, I18nLimits};
use std::path::{Path, PathBuf};
use thiserror::Error;

const HOME_PANE_CLASS: &str = "com.eteks.sweethome3d.swing.HomePane";
const PREFERENCES_PANE_CLASS: &str = "com.eteks.sweethome3d.swing.UserPreferencesPanel";
const DEFAULT_PREFERENCES_CLASS: &str = "com.eteks.sweethome3d.io.DefaultUserPreferences";
const APPLICATION_CLASS: &str = "com.eteks.sweethome3d.SweetHome3D";
const FURNITURE_CONTROLLER_CLASS: &str = "com.eteks.sweethome3d.viewcontroller.FurnitureController";
const EDITING_IN_3D_VIEW_ENABLED: &str = "editingIn3DViewEnabled";

fn import_creation_preferences(rust: &mut PortablePreferences, java: &PortablePreferences) -> bool {
    let mut changed = false;
    for key in ["newHomeWallHeight", "newFloorThickness", "defaultFontName"] {
        if rust.get(key).is_none()
            && let Some(value) = java.get(key)
        {
            if key != "defaultFontName"
                && !value
                    .parse::<f32>()
                    .is_ok_and(|value| value.is_finite() && value > 0.0)
            {
                continue;
            }
            rust.insert(key, value);
            changed = true;
        }
    }
    changed
}

#[cfg(not(test))]
fn latest_java_creation_preferences() -> Option<PortablePreferences> {
    let mut candidates = Vec::new();
    if let Some(roaming) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(roaming).join("eTeks/Sweet Home 3D/preferences.xml"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA")
        && let Ok(packages) = std::fs::read_dir(PathBuf::from(local).join("Packages"))
    {
        for package in packages.flatten().filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("eTeks.SweetHome3D_")
        }) {
            candidates.push(
                package
                    .path()
                    .join("LocalCache/Roaming/eTeks/Sweet Home 3D/preferences.xml"),
            );
        }
    }
    candidates.sort_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
    });
    candidates
        .into_iter()
        .rev()
        .find_map(|path| PortablePreferences::read(path).ok())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeExample {
    pub name: String,
    pub xml_path: PathBuf,
    pub icon_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellStrings {
    pub preferences_title: String,
    pub language_label: String,
    pub unit_label: String,
    pub currency_label: String,
    pub no_currency: String,
    pub value_added_tax_enabled: String,
    pub furniture_catalog_view_label: String,
    pub category_folders: String,
    pub searchable_list: String,
    pub navigation_panel_label: String,
    pub navigation_panel_visible: String,
    pub magnetism_label: String,
    pub magnetism_enabled: String,
    pub rulers_label: String,
    pub rulers_visible: String,
    pub grid_label: String,
    pub grid_visible: String,
    pub editing_in_3d_view_label: String,
    pub editing_in_3d_view_enabled: String,
    pub aerial_view_centered_on_selection_label: String,
    pub aerial_view_centered_on_selection_enabled: String,
    pub observer_camera_selected_at_change_label: String,
    pub observer_camera_selected_at_change_enabled: String,
    pub default_font_name_label: String,
    pub system_default_font_name: String,
    pub furniture_icon_label: String,
    pub catalog_icons: String,
    pub top_view: String,
    pub icon_size_label: String,
    pub room_rendering_label: String,
    pub monochrome: String,
    pub floor_color_or_texture: String,
    pub new_wall_pattern_label: String,
    pub new_wall_thickness_label: String,
    pub new_wall_height_label: String,
    pub new_floor_thickness_label: String,
    pub auto_save_delay_for_recovery: String,
    pub auto_save_delay_for_recovery_unit: String,
    pub reset_displayed_action_tips: String,
    pub ok: String,
    pub cancel: String,
    pub new_example_title: String,
    pub new_example_message: String,
    pub use_selected_example: String,
    pub find_more_examples: String,
    pub find_more_examples_url: String,
    pub confirm_save_title: String,
    pub confirm_save_message: String,
    pub save: String,
    pub do_not_save: String,
    pub confirm_exit_title: String,
    pub confirm_exit_message: String,
    pub quit: String,
    pub do_not_quit: String,
    pub about_title: String,
    pub about_close: String,
    pub about_show_libraries: String,
    pub about_message: String,
    pub application_version: String,
    pub default_group_name: String,
    furniture_group_name: String,
    unit_names: Vec<(PreferenceLengthUnit, String)>,
}

impl ShellStrings {
    pub fn unit_name(&self, unit: PreferenceLengthUnit) -> &str {
        self.unit_names
            .iter()
            .find_map(|(candidate, name)| (*candidate == unit).then_some(name.as_str()))
            .unwrap_or(unit.java_name())
    }

    pub fn confirm_save_message(&self, home_name: Option<&str>) -> String {
        let presentation_name = home_name
            .filter(|name| !name.is_empty())
            .map(|name| format!("\"{name}\""))
            .unwrap_or_default();
        strip_html(&self.confirm_save_message.replace("%s", &presentation_name))
    }

    pub fn confirm_exit_message(&self) -> String {
        strip_html(&self.confirm_exit_message)
    }

    pub fn furniture_group_name(&self, number: usize) -> String {
        self.furniture_group_name.replace("%d", &number.to_string())
    }

    pub fn about_message(&self) -> String {
        strip_html(
            &self
                .about_message
                .replace("%1$s", &self.application_version)
                .replace("%2$s", env!("CARGO_PKG_VERSION"))
                .replace("%3$s", "wgpu")
                .replace("%4$s", "Rust")
                .replace("%5$s", "Sweet Home 3D Rust contributors"),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreferencesDialogState {
    pub draft: SweetHomePreferenceState,
    pub recovery_minutes: u32,
    pub error: Option<String>,
}

#[derive(Debug, Error)]
pub enum ActionShellError {
    #[cfg(not(test))]
    #[error("can't locate the Rust application preferences: {0}")]
    Paths(String),
    #[error("can't read application preferences: {0}")]
    Read(String),
    #[error("can't write application preferences: {0}")]
    Write(String),
    #[error("can't load localized application resources: {0}")]
    Localization(String),
    #[error("unsupported preference language {0:?}")]
    UnsupportedLanguage(String),
}

pub struct ActionShell {
    source_root: PathBuf,
    paths: Option<FileUserPreferencesPaths>,
    preferences: PortablePreferences,
    state: SweetHomePreferenceState,
    defaults: PreferenceDefaults,
    strings: ShellStrings,
    examples: Vec<HomeExample>,
    supported_languages: Vec<String>,
}

impl ActionShell {
    #[cfg(not(test))]
    pub fn platform(source_root: impl Into<PathBuf>) -> Result<Self, ActionShellError> {
        let paths =
            platform_default_paths().map_err(|error| ActionShellError::Paths(error.to_string()))?;
        let mut shell = Self::with_paths(
            source_root,
            paths,
            PreferenceDefaults::for_language("en_US"),
        )?;
        // Rust keeps its own preferences. Seed previously unsupported creation
        // settings from the user's latest Java installation once, retaining
        // every explicit Rust setting and never writing to Java's preferences.
        if let Some(java) = latest_java_creation_preferences() {
            let mut preferences = shell.preferences.clone();
            if import_creation_preferences(&mut preferences, &java) {
                if let Some(paths) = &shell.paths {
                    preferences
                        .write_folder_atomic(&paths.preferences_folder)
                        .map_err(|error| ActionShellError::Write(error.to_string()))?;
                }
                shell.replace_portable_preferences(preferences);
            }
        }
        Ok(shell)
    }

    pub fn transient(source_root: impl Into<PathBuf>) -> Result<Self, ActionShellError> {
        Self::from_preferences(
            source_root.into(),
            None,
            PreferenceDefaults::for_language("en_US"),
            PortablePreferences::new(),
        )
    }

    pub fn with_paths(
        source_root: impl Into<PathBuf>,
        paths: FileUserPreferencesPaths,
        defaults: PreferenceDefaults,
    ) -> Result<Self, ActionShellError> {
        let mut preferences =
            PortablePreferences::read_folder_or_default(&paths.preferences_folder)
                .map_err(|error| ActionShellError::Read(error.to_string()))?;
        let disabled_3d_editing = Self::disable_editing_in_3d_view(&mut preferences);
        let removed_detached_preferences =
            Self::remove_non_java_detached_preferences(&mut preferences);
        if disabled_3d_editing || removed_detached_preferences {
            preferences
                .write_folder_atomic(&paths.preferences_folder)
                .map_err(|error| ActionShellError::Write(error.to_string()))?;
        }
        Self::from_preferences(source_root.into(), Some(paths), defaults, preferences)
    }

    fn from_preferences(
        source_root: PathBuf,
        paths: Option<FileUserPreferencesPaths>,
        defaults: PreferenceDefaults,
        mut preferences: PortablePreferences,
    ) -> Result<Self, ActionShellError> {
        Self::remove_non_java_detached_preferences(&mut preferences);
        let state = preferences.state(&defaults);
        let (strings, examples, supported_languages) =
            load_resources(&source_root, &state.language)?;
        Ok(Self {
            source_root,
            paths,
            preferences,
            state,
            defaults,
            strings,
            examples,
            supported_languages,
        })
    }

    fn remove_non_java_detached_preferences(preferences: &mut PortablePreferences) -> bool {
        let keys = preferences
            .properties()
            .keys()
            .filter(|key| key.starts_with("detached3DView."))
            .cloned()
            .collect::<Vec<_>>();
        for key in &keys {
            preferences.remove(key);
        }
        !keys.is_empty()
    }

    /// Older Rust builds persisted Java's `false` default before 3D furniture
    /// editing was complete. Enable the finished feature once for those
    /// installations, then retain any later choice the user makes.
    fn disable_editing_in_3d_view(preferences: &mut PortablePreferences) -> bool {
        if preferences.get(EDITING_IN_3D_VIEW_ENABLED) == Some("false") {
            return false;
        }
        preferences.insert(EDITING_IN_3D_VIEW_ENABLED, "false");
        true
    }

    pub fn state(&self) -> &SweetHomePreferenceState {
        &self.state
    }

    pub fn source_root(&self) -> &Path {
        &self.source_root
    }

    pub fn paths(&self) -> Option<&FileUserPreferencesPaths> {
        self.paths.as_ref()
    }

    pub fn portable_preferences(&self) -> &PortablePreferences {
        &self.preferences
    }

    pub fn replace_portable_preferences(&mut self, preferences: PortablePreferences) {
        let state = preferences.state(&self.defaults);
        if state.language != self.state.language {
            let (strings, examples, supported_languages) =
                load_resources(&self.source_root, &state.language)
                    .expect("stored preference language must have bundled resources");
            self.strings = strings;
            self.examples = examples;
            self.supported_languages = supported_languages;
        }
        self.state = state;
        self.preferences = preferences;
    }

    pub fn strings(&self) -> &ShellStrings {
        &self.strings
    }

    pub fn examples(&self) -> &[HomeExample] {
        &self.examples
    }

    pub fn supported_languages(&self) -> &[String] {
        &self.supported_languages
    }

    pub fn preferences_dialog(&self) -> PreferencesDialogState {
        PreferencesDialogState {
            draft: self.state.clone(),
            recovery_minutes: if self.state.auto_save_delay_for_recovery_ms == 0 {
                10
            } else {
                (self.state.auto_save_delay_for_recovery_ms / 60_000).clamp(1, 60)
            },
            error: None,
        }
    }

    pub fn apply_preferences(
        &mut self,
        draft: SweetHomePreferenceState,
    ) -> Result<(), ActionShellError> {
        if !self.supported_languages.contains(&draft.language) {
            return Err(ActionShellError::UnsupportedLanguage(draft.language));
        }
        let (strings, examples, supported_languages) =
            load_resources(&self.source_root, &draft.language)?;
        let mut preferences = self.preferences.clone();
        preferences.update_state(&draft);
        if let Some(paths) = &self.paths {
            preferences
                .write_folder_atomic(&paths.preferences_folder)
                .map_err(|error| ActionShellError::Write(error.to_string()))?;
        }
        self.preferences = preferences;
        self.state = draft;
        self.strings = strings;
        self.examples = examples;
        self.supported_languages = supported_languages;
        Ok(())
    }

    /// Stores one free-form preference and persists it immediately.
    ///
    /// Used by shell settings that have no counterpart in the Java preference
    /// model — the window theme is the first of them — so they survive a
    /// restart without widening [`SweetHomePreferenceState`].
    pub fn set_preference(&mut self, key: &str, value: &str) -> Result<(), ActionShellError> {
        if self.preferences.get(key) == Some(value) {
            return Ok(());
        }
        let mut preferences = self.preferences.clone();
        preferences.insert(key, value);
        if let Some(paths) = &self.paths {
            preferences
                .write_folder_atomic(&paths.preferences_folder)
                .map_err(|error| ActionShellError::Write(error.to_string()))?;
        }
        self.preferences = preferences;
        Ok(())
    }

    pub fn set_magnetism_enabled(&mut self, enabled: bool) -> Result<(), ActionShellError> {
        if self.state.magnetism_enabled == enabled {
            return Ok(());
        }
        let mut draft = self.state.clone();
        draft.magnetism_enabled = enabled;
        self.apply_preferences(draft)
    }

    /// `HomeController.deleteRecentHomes()`: clears and persists the recent
    /// homes list.
    pub fn delete_recent_homes(&mut self) -> Result<(), ActionShellError> {
        if self.state.recent_homes.is_empty() {
            return Ok(());
        }
        let mut draft = self.state.clone();
        draft.recent_homes.clear();
        self.apply_preferences(draft)
    }
}

fn load_resources(
    source_root: &Path,
    language: &str,
) -> Result<(ShellStrings, Vec<HomeExample>, Vec<String>), ActionShellError> {
    let catalog =
        I18nCatalog::from_directory(source_root, language, Some("US"), I18nLimits::default())
            .map_err(|error| ActionShellError::Localization(error.to_string()))?;
    let localized = |class: &str, key: &str, fallback: &str| {
        catalog
            .lookup_class(class, key)
            .unwrap_or_else(|_| fallback.to_owned())
    };
    let unit_keys = [
        (
            PreferenceLengthUnit::Millimeter,
            "unitComboBox.millimeter.text",
            "Millimeter",
        ),
        (
            PreferenceLengthUnit::Centimeter,
            "unitComboBox.centimeter.text",
            "Centimeter",
        ),
        (
            PreferenceLengthUnit::Meter,
            "unitComboBox.meter.text",
            "Meter",
        ),
        (
            PreferenceLengthUnit::Inch,
            "unitComboBox.inch.text",
            "Foot/Inch/Fraction",
        ),
        (
            PreferenceLengthUnit::InchFraction,
            "unitComboBox.inchFraction.text",
            "Inch/Fraction",
        ),
        (
            PreferenceLengthUnit::InchDecimals,
            "unitComboBox.inchDecimals.text",
            "Inch/Decimals",
        ),
        (
            PreferenceLengthUnit::FootDecimals,
            "unitComboBox.footDecimals.text",
            "Foot/Decimals",
        ),
    ];
    let strings = ShellStrings {
        preferences_title: localized(PREFERENCES_PANE_CLASS, "preferences.title", "Preferences"),
        language_label: localized(PREFERENCES_PANE_CLASS, "languageLabel.text", "Language:"),
        unit_label: localized(PREFERENCES_PANE_CLASS, "unitLabel.text", "Unit:"),
        currency_label: localized(PREFERENCES_PANE_CLASS, "currencyLabel.text", "Currency:"),
        no_currency: localized(
            PREFERENCES_PANE_CLASS,
            "currencyComboBox.noCurrency.text",
            "Ignore prices",
        ),
        value_added_tax_enabled: localized(
            PREFERENCES_PANE_CLASS,
            "valueAddedTaxCheckBox.text",
            "Use sales tax",
        ),
        furniture_catalog_view_label: localized(
            PREFERENCES_PANE_CLASS,
            "furnitureCatalogViewLabel.text",
            "Furniture catalog view:",
        ),
        category_folders: localized(
            PREFERENCES_PANE_CLASS,
            "treeRadioButton.text",
            "Category folders",
        ),
        searchable_list: localized(
            PREFERENCES_PANE_CLASS,
            "listRadioButton.text",
            "Searchable list",
        ),
        navigation_panel_label: localized(
            PREFERENCES_PANE_CLASS,
            "navigationPanelLabel.text",
            "3D navigation arrows:",
        ),
        navigation_panel_visible: localized(
            PREFERENCES_PANE_CLASS,
            "navigationPanelCheckBox.text",
            "Visible",
        ),
        magnetism_label: localized(PREFERENCES_PANE_CLASS, "magnetismLabel.text", "Magnetism:"),
        magnetism_enabled: localized(PREFERENCES_PANE_CLASS, "magnetismCheckBox.text", "Enabled"),
        rulers_label: localized(PREFERENCES_PANE_CLASS, "rulersLabel.text", "Rulers:"),
        rulers_visible: localized(PREFERENCES_PANE_CLASS, "rulersCheckBox.text", "Visible"),
        grid_label: localized(PREFERENCES_PANE_CLASS, "gridLabel.text", "Grid:"),
        grid_visible: localized(PREFERENCES_PANE_CLASS, "gridCheckBox.text", "Visible"),
        editing_in_3d_view_label: localized(
            PREFERENCES_PANE_CLASS,
            "editingIn3DViewLabel.text",
            "Selection and editing in 3D view:",
        ),
        editing_in_3d_view_enabled: localized(
            PREFERENCES_PANE_CLASS,
            "editingIn3DViewCheckBox.text",
            "Enabled",
        ),
        aerial_view_centered_on_selection_label: localized(
            PREFERENCES_PANE_CLASS,
            "aerialViewCenteredOnSelectionLabel.text",
            "Aerial view centered on selection:",
        ),
        aerial_view_centered_on_selection_enabled: localized(
            PREFERENCES_PANE_CLASS,
            "aerialViewCenteredOnSelectionCheckBox.text",
            "Enabled",
        ),
        observer_camera_selected_at_change_label: localized(
            PREFERENCES_PANE_CLASS,
            "observerCameraSelectedAtChangeLabel.text",
            "Select visitor in plan at 3D move:",
        ),
        observer_camera_selected_at_change_enabled: localized(
            PREFERENCES_PANE_CLASS,
            "observerCameraSelectedAtChangeCheckBox.text",
            "Enabled",
        ),
        default_font_name_label: localized(
            PREFERENCES_PANE_CLASS,
            "defaultFontNameLabel.text",
            "Default font:",
        ),
        system_default_font_name: localized(
            "com.eteks.sweethome3d.swing.FontNameComboBox",
            "systemFontName",
            "System default",
        ),
        furniture_icon_label: localized(
            PREFERENCES_PANE_CLASS,
            "furnitureIconLabel.text",
            "Furniture icons in plan:",
        ),
        catalog_icons: localized(
            PREFERENCES_PANE_CLASS,
            "catalogIconRadioButton.text",
            "Catalog icons",
        ),
        top_view: localized(
            PREFERENCES_PANE_CLASS,
            "topViewRadioButton.text",
            "Top view",
        ),
        icon_size_label: localized(PREFERENCES_PANE_CLASS, "iconSizeLabel.text", "Icon size:"),
        room_rendering_label: localized(
            PREFERENCES_PANE_CLASS,
            "roomRenderingLabel.text",
            "Room rendering in plan:",
        ),
        monochrome: localized(
            PREFERENCES_PANE_CLASS,
            "monochromeRadioButton.text",
            "Monochrome",
        ),
        floor_color_or_texture: localized(
            PREFERENCES_PANE_CLASS,
            "floorColorOrTextureRadioButton.text",
            "Floor color or texture",
        ),
        new_wall_pattern_label: localized(
            PREFERENCES_PANE_CLASS,
            "newWallPatternLabel.text",
            "New walls pattern in plan:",
        ),
        new_wall_thickness_label: localized(
            PREFERENCES_PANE_CLASS,
            "newWallThicknessLabel.text",
            "New walls thickness:",
        ),
        new_wall_height_label: localized(
            PREFERENCES_PANE_CLASS,
            "newWallHeightLabel.text",
            "New walls height:",
        ),
        new_floor_thickness_label: localized(
            PREFERENCES_PANE_CLASS,
            "newFloorThicknessLabel.text",
            "New levels floor thickness:",
        ),
        auto_save_delay_for_recovery: localized(
            PREFERENCES_PANE_CLASS,
            "autoSaveDelayForRecoveryCheckBox.text",
            "Save home data for recovery every:",
        ),
        auto_save_delay_for_recovery_unit: localized(
            PREFERENCES_PANE_CLASS,
            "autoSaveDelayForRecoveryUnitLabel.text",
            "minutes",
        ),
        reset_displayed_action_tips: localized(
            PREFERENCES_PANE_CLASS,
            "RESET_DISPLAYED_ACTION_TIPS.Name",
            "Reset the display of tips",
        ),
        ok: "OK".to_owned(),
        cancel: localized(HOME_PANE_CLASS, "confirmSave.cancel", "Cancel"),
        new_example_title: localized(
            HOME_PANE_CLASS,
            "newHomeFromExample.title",
            "New home from demo",
        ),
        new_example_message: localized(
            HOME_PANE_CLASS,
            "newHomeFromExample.message",
            "Select a demo and confirm your choice.",
        ),
        use_selected_example: localized(
            HOME_PANE_CLASS,
            "newHomeFromExample.useSelectedExample",
            "Use selected demo",
        ),
        find_more_examples: localized(
            HOME_PANE_CLASS,
            "newHomeFromExample.findMoreExamples",
            "Find more demos",
        ),
        find_more_examples_url: localized(
            HOME_PANE_CLASS,
            "findMoreExamples.url",
            "http://www.sweethome3d.com/gallery.html",
        ),
        confirm_save_title: localized(HOME_PANE_CLASS, "confirmSave.title", "Close"),
        confirm_save_message: localized(
            HOME_PANE_CLASS,
            "confirmSave.message",
            "Do you want to save home %s? Modifications will be lost if you don't save them.",
        ),
        save: localized(HOME_PANE_CLASS, "confirmSave.save", "Save"),
        do_not_save: localized(HOME_PANE_CLASS, "confirmSave.doNotSave", "Do not save"),
        confirm_exit_title: localized(HOME_PANE_CLASS, "confirmExit.title", "Exit"),
        confirm_exit_message: localized(
            HOME_PANE_CLASS,
            "confirmExit.message",
            "Do you really want to quit? Modifications on unsaved homes will be lost if you exit now.",
        ),
        quit: localized(HOME_PANE_CLASS, "confirmExit.quit", "Quit"),
        do_not_quit: localized(HOME_PANE_CLASS, "confirmExit.doNotQuit", "Do not quit"),
        about_title: localized(HOME_PANE_CLASS, "about.title", "About Sweet Home 3D"),
        about_close: localized(HOME_PANE_CLASS, "about.close", "Close"),
        about_show_libraries: localized(HOME_PANE_CLASS, "about.showLibraries", "Libraries..."),
        about_message: localized(
            HOME_PANE_CLASS,
            "about.message",
            "Sweet Home 3D Version %1$s. Visit http://www.sweethome3d.com/ for updates and bug reports.",
        ),
        application_version: localized(APPLICATION_CLASS, "applicationVersion", "7.5"),
        default_group_name: localized(
            "com.eteks.sweethome3d.viewcontroller.HomeController",
            "defaultGroupName",
            "Group",
        ),
        furniture_group_name: localized(FURNITURE_CONTROLLER_CLASS, "groupName", "Group -%d-"),
        unit_names: unit_keys
            .into_iter()
            .map(|(unit, key, fallback)| (unit, localized(PREFERENCES_PANE_CLASS, key, fallback)))
            .collect(),
    };

    let mut examples = Vec::new();
    for index in 1.. {
        let Ok(name) = catalog.lookup_class(
            DEFAULT_PREFERENCES_CLASS,
            &format!("homeExampleName#{index}"),
        ) else {
            break;
        };
        let Ok(content) = catalog.lookup_class(
            DEFAULT_PREFERENCES_CLASS,
            &format!("homeExampleContent#{index}"),
        ) else {
            break;
        };
        let Ok(icon) = catalog.lookup_class(
            DEFAULT_PREFERENCES_CLASS,
            &format!("homeExampleIcon#{index}"),
        ) else {
            break;
        };
        examples.push(HomeExample {
            name,
            xml_path: resource_path(source_root, &content),
            icon_path: resource_path(source_root, &icon),
        });
    }
    Ok((strings, examples, catalog.supported_languages().to_vec()))
}

fn resource_path(source_root: &Path, resource: &str) -> PathBuf {
    resource
        .split('/')
        .filter(|component| !component.is_empty())
        .fold(source_root.to_owned(), |path, component| {
            path.join(component)
        })
}

fn strip_html(value: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for character in value.chars() {
        match character {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                if tag.trim_start_matches('/').eq_ignore_ascii_case("br") {
                    output.push('\n');
                }
                in_tag = false;
            }
            _ if in_tag => tag.push(character),
            _ => output.push(character),
        }
    }
    output
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&reg;", "®")
        .replace("&copy;", "©")
        .replace("&nbsp;", " ")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn java_creation_preferences_seed_missing_values_without_overwriting_rust_settings() {
        let mut java = sh3d_catalog::PortablePreferences::new();
        java.insert("newHomeWallHeight", "270.0");
        java.insert("newFloorThickness", "12.0");
        java.insert("defaultFontName", "Times New Roman");
        java.insert("unrelatedSetting", "unchanged");
        let mut rust = sh3d_catalog::PortablePreferences::new();
        rust.insert("newFloorThickness", "20.0");
        assert!(super::import_creation_preferences(&mut rust, &java));
        assert_eq!(rust.get("newHomeWallHeight"), Some("270.0"));
        assert_eq!(rust.get("newFloorThickness"), Some("20.0"));
        assert_eq!(rust.get("defaultFontName"), Some("Times New Roman"));
        assert_eq!(rust.get("unrelatedSetting"), None);
        assert!(!super::import_creation_preferences(&mut rust, &java));
    }
    use super::*;

    fn source_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/src")
    }

    #[test]
    fn replacing_stored_preferences_updates_the_typed_creation_defaults() {
        let mut shell = ActionShell::transient(source_root()).unwrap();
        let mut stored = shell.portable_preferences().clone();
        stored.insert("newWallThickness", "23.0");
        stored.insert("newHomeWallHeight", "270.0");
        stored.insert("newFloorThickness", "18.0");
        stored.insert("defaultFontName", "Arial");
        shell.replace_portable_preferences(stored);
        let dialog = shell.preferences_dialog();
        assert_eq!(dialog.draft.new_wall_thickness, 23.0);
        assert_eq!(dialog.draft.new_wall_height, 270.0);
        assert_eq!(dialog.draft.new_floor_thickness, 18.0);
        assert_eq!(dialog.draft.default_font_name.as_deref(), Some("Arial"));
    }

    #[test]
    fn examples_and_dialog_strings_come_from_java_bundles() {
        let shell = ActionShell::transient(source_root()).unwrap();
        assert_eq!(shell.examples().len(), 9);
        assert_eq!(shell.examples()[0].name, "Studio");
        assert!(shell.examples()[0].xml_path.ends_with("Studio.xml"));
        assert!(shell.examples()[0].icon_path.ends_with("Studio.png"));
        assert_eq!(shell.strings().preferences_title, "Preferences");
        assert_eq!(shell.strings().value_added_tax_enabled, "Use sales tax");
        assert_eq!(shell.strings().system_default_font_name, "System default");
        assert_eq!(
            shell.strings().reset_displayed_action_tips,
            "Reset the display of tips"
        );
        assert_eq!(shell.strings().confirm_save_title, "Close");
        assert_eq!(shell.strings().about_title, "About Sweet Home 3D");
        assert_eq!(shell.strings().application_version, "7.5");
        assert!(
            shell
                .strings()
                .confirm_save_message(Some("House.sh3d"))
                .contains("\"House.sh3d\"")
        );
    }

    #[test]
    fn preference_draft_is_cancel_safe_and_apply_is_atomic_and_lossless() {
        let directory = tempfile::tempdir().unwrap();
        let paths = FileUserPreferencesPaths::new(
            directory.path().join("preferences"),
            [directory.path().join("application")],
        );
        let mut stored = PortablePreferences::new();
        stored.insert("plugin.custom", "retained");
        stored
            .write_folder_atomic(&paths.preferences_folder)
            .unwrap();
        let defaults = PreferenceDefaults::for_language("en_US");
        let mut shell =
            ActionShell::with_paths(source_root(), paths.clone(), defaults.clone()).unwrap();

        let mut canceled = shell.preferences_dialog();
        canceled.draft.grid_visible = false;
        assert!(shell.state().grid_visible);

        let mut accepted = shell.preferences_dialog().draft;
        accepted.unit = PreferenceLengthUnit::Meter;
        accepted.currency = Some("EUR".to_owned());
        accepted.value_added_tax_enabled = true;
        accepted.furniture_catalog_viewed_in_tree = false;
        accepted.navigation_panel_visible = false;
        accepted.magnetism_enabled = false;
        accepted.rulers_visible = false;
        accepted.grid_visible = false;
        accepted.editing_in_3d_view_enabled = false;
        accepted.aerial_view_centered_on_selection_enabled = true;
        accepted.observer_camera_selected_at_change = false;
        accepted.default_font_name = Some("Arial".to_owned());
        accepted.furniture_viewed_from_top = false;
        accepted.furniture_model_icon_size = 256;
        accepted.room_floor_colored_or_textured = false;
        accepted.new_wall_pattern = "crossHatch".to_owned();
        accepted.new_wall_thickness = 12.5;
        accepted.new_wall_height = 270.0;
        accepted.new_floor_thickness = 18.0;
        accepted.auto_save_delay_for_recovery_ms = 300_000;
        shell.apply_preferences(accepted.clone()).unwrap();
        assert_eq!(shell.state(), &accepted);

        let written = PortablePreferences::read_folder(&paths.preferences_folder).unwrap();
        assert_eq!(written.get("plugin.custom"), Some("retained"));
        assert_eq!(written.state(&defaults), accepted);
    }

    #[test]
    fn persisted_3d_editing_is_disabled_on_load() {
        let directory = tempfile::tempdir().unwrap();
        let paths = FileUserPreferencesPaths::new(
            directory.path().join("preferences"),
            [directory.path().join("application")],
        );
        let defaults = PreferenceDefaults::for_language("en_US");
        let mut stored = PortablePreferences::new();
        stored.insert(EDITING_IN_3D_VIEW_ENABLED, "true");
        stored
            .write_folder_atomic(&paths.preferences_folder)
            .unwrap();

        let shell =
            ActionShell::with_paths(source_root(), paths.clone(), defaults.clone()).unwrap();
        assert!(!shell.state().editing_in_3d_view_enabled);
        let stored = PortablePreferences::read_folder(&paths.preferences_folder).unwrap();
        assert_eq!(stored.get(EDITING_IN_3D_VIEW_ENABLED), Some("false"));

        let restarted = ActionShell::with_paths(source_root(), paths, defaults).unwrap();
        assert!(!restarted.state().editing_in_3d_view_enabled);
    }

    #[test]
    fn failed_validation_does_not_mutate_live_preferences() {
        let mut shell = ActionShell::transient(source_root()).unwrap();
        let before = shell.state().clone();
        let mut invalid = before.clone();
        invalid.language = "not-a-language".to_owned();
        assert!(matches!(
            shell.apply_preferences(invalid),
            Err(ActionShellError::UnsupportedLanguage(_))
        ));
        assert_eq!(shell.state(), &before);
    }

    #[test]
    fn applying_language_reloads_all_shell_dialog_resources() {
        let mut shell = ActionShell::transient(source_root()).unwrap();
        let mut french = shell.state().clone();
        french.language = "fr".to_owned();
        shell.apply_preferences(french).unwrap();
        assert_eq!(shell.strings().preferences_title, "Préférences");
        assert_eq!(shell.strings().confirm_save_title, "Fermer");
        assert_eq!(shell.strings().cancel, "Annuler");
        assert_eq!(shell.strings().furniture_group_name(2), "Groupe -2-");
        assert_eq!(shell.examples().len(), 9);
        assert_eq!(shell.examples()[1].name, "Appartement 2 pièces");
    }

    #[test]
    fn java_shell_oracle_fragments_remain_the_behavioral_contract() {
        let source = source_root();
        let controller = std::fs::read_to_string(
            source.join("com/eteks/sweethome3d/viewcontroller/HomeController.java"),
        )
        .unwrap();
        for fragment in [
            "getView().showNewHomeFromExampleDialog()",
            "switch (getView().confirmSave(this.home.getName()))",
            "if (getView().confirmExit())",
            "new UserPreferencesController(this.preferences",
            "getView().showAboutDialog()",
        ] {
            assert!(controller.contains(fragment), "missing {fragment}");
        }

        let home_pane =
            std::fs::read_to_string(source.join("com/eteks/sweethome3d/swing/HomePane.java"))
                .unwrap();
        for fragment in [
            "new Object [] {save, doNotSave, cancel}",
            "new Object [] {quit, doNotQuit}",
            "homeExamplesList.setSelectedIndex(0)",
            "this.preferences.getLocalizedString(HomePane.class, \"about.title\")",
        ] {
            assert!(home_pane.contains(fragment), "missing {fragment}");
        }

        let preferences_panel = std::fs::read_to_string(
            source.join("com/eteks/sweethome3d/swing/UserPreferencesPanel.java"),
        )
        .unwrap();
        assert!(preferences_panel.contains("this.controller.modifyUserPreferences();"));
        assert!(preferences_panel.contains("JOptionPane.OK_OPTION"));
    }

    #[test]
    fn delete_recent_homes_clears_and_persists_the_list() {
        let directory = tempfile::tempdir().unwrap();
        let paths = FileUserPreferencesPaths::new(
            directory.path().join("preferences"),
            [directory.path().join("application")],
        );
        let defaults = PreferenceDefaults::for_language("en_US");
        let mut shell =
            ActionShell::with_paths(source_root(), paths.clone(), defaults.clone()).unwrap();
        let mut with_recent_homes = shell.state().clone();
        with_recent_homes.recent_homes = vec!["House.sh3d".to_owned(), "Studio.sh3d".to_owned()];
        shell.apply_preferences(with_recent_homes).unwrap();
        assert_eq!(shell.state().recent_homes.len(), 2);

        shell.delete_recent_homes().unwrap();

        assert!(shell.state().recent_homes.is_empty());
        let written = PortablePreferences::read_folder(&paths.preferences_folder).unwrap();
        assert!(written.state(&defaults).recent_homes.is_empty());

        // Erasing an already-empty list is a no-op, matching `deleteRecentHomes()`
        // being callable repeatedly without side effects.
        shell.delete_recent_homes().unwrap();
        assert!(shell.state().recent_homes.is_empty());
    }
}
