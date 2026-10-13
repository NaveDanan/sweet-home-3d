//! Portable Sweet Home 3D preferences and imported-content bookkeeping.

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::Event;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use tempfile::Builder;
use thiserror::Error;

pub const PORTABLE_PREFERENCES_FILE: &str = "preferences.xml";
pub const LANGUAGE_LIBRARY_FOLDER: &str = "languages";
pub const FURNITURE_LIBRARY_FOLDER: &str = "furniture";
pub const TEXTURES_LIBRARY_FOLDER: &str = "textures";
pub const RECENT_HOMES_MAX_COUNT: usize = 10;

const LANGUAGE: &str = "language";
const UNIT: &str = "unit";
const EXTENSIBLE_UNIT: &str = "extensibleUnit";
const CURRENCY: &str = "currency";
const VALUE_ADDED_TAX_ENABLED: &str = "valueAddedTaxEnabled";
const FURNITURE_CATALOG_VIEWED_IN_TREE: &str = "furnitureCatalogViewedInTree";
const NAVIGATION_PANEL_VISIBLE: &str = "navigationPanelVisible";
const MAGNETISM_ENABLED: &str = "magnetismEnabled";
const RULERS_VISIBLE: &str = "rulersVisible";
const GRID_VISIBLE: &str = "gridVisible";
const EDITING_IN_3D_VIEW_ENABLED: &str = "editingIn3DViewEnabled";
const AERIAL_VIEW_CENTERED_ON_SELECTION_ENABLED: &str = "aerialViewCenteredOnSelectionEnabled";
const OBSERVER_CAMERA_SELECTED_AT_CHANGE: &str = "observerCameraSelectedAtChange";
const DEFAULT_FONT_NAME: &str = "defaultFontName";
const FURNITURE_VIEWED_FROM_TOP: &str = "furnitureViewedFromTop";
const FURNITURE_MODEL_ICON_SIZE: &str = "furnitureModelIconSize";
const ROOM_FLOOR_COLORED_OR_TEXTURED: &str = "roomFloorColoredOrTextured";
const NEW_WALL_PATTERN: &str = "newWallPattern";
const NEW_WALL_THICKNESS: &str = "newWallThickness";
const NEW_WALL_HEIGHT: &str = "newHomeWallHeight";
const NEW_FLOOR_THICKNESS: &str = "newFloorThickness";
const AUTO_SAVE_DELAY_FOR_RECOVERY: &str = "autoSaveDelayForRecovery";
const RECENT_HOMES: &str = "recentHomes#";
const IGNORED_ACTION_TIP: &str = "ignoredActionTip#";
const FURNITURE_CONTENT_PREFIX: &str = "Furniture-3-";
const TEXTURE_CONTENT_PREFIX: &str = "Texture-3-";

pub const DEFAULT_SUPPORTED_LANGUAGES: &[&str] = &[
    "bg", "cs", "de", "el", "en", "es", "fr", "it", "ja", "hu", "nl", "pl", "pt", "pt_BR", "ru",
    "sv", "vi", "zh_CN", "zh_TW",
];

/// Relevant `FileUserPreferences` property keys at Java source revision r9047.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserPreferenceKey {
    Language,
    LegacyUnit,
    ExtensibleUnit,
    MagnetismEnabled,
    RulersVisible,
    GridVisible,
    EditingIn3DViewEnabled,
    RecentHome,
    IgnoredActionTip,
    FurnitureIcon,
    FurnitureModel,
    TextureImage,
    RecentTextureImage,
}

impl UserPreferenceKey {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Language => LANGUAGE,
            Self::LegacyUnit => UNIT,
            Self::ExtensibleUnit => EXTENSIBLE_UNIT,
            Self::MagnetismEnabled => MAGNETISM_ENABLED,
            Self::RulersVisible => RULERS_VISIBLE,
            Self::GridVisible => GRID_VISIBLE,
            Self::EditingIn3DViewEnabled => EDITING_IN_3D_VIEW_ENABLED,
            Self::RecentHome => RECENT_HOMES,
            Self::IgnoredActionTip => IGNORED_ACTION_TIP,
            Self::FurnitureIcon => "furnitureIcon#",
            Self::FurnitureModel => "furnitureModel#",
            Self::TextureImage => "textureImage#",
            Self::RecentTextureImage => "recentTextureImage#",
        }
    }

    pub fn indexed(self, index: usize) -> Option<String> {
        matches!(
            self,
            Self::RecentHome
                | Self::IgnoredActionTip
                | Self::FurnitureIcon
                | Self::FurnitureModel
                | Self::TextureImage
                | Self::RecentTextureImage
        )
        .then(|| format!("{}{index}", self.prefix()))
    }
}

/// Java `LengthUnit` names as persisted by `extensibleUnit` since version 4.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceLengthUnit {
    Millimeter,
    Centimeter,
    Meter,
    Inch,
    InchFraction,
    InchDecimals,
    FootDecimals,
}

impl PreferenceLengthUnit {
    pub const fn java_name(self) -> &'static str {
        match self {
            Self::Millimeter => "MILLIMETER",
            Self::Centimeter => "CENTIMETER",
            Self::Meter => "METER",
            Self::Inch => "INCH",
            Self::InchFraction => "INCH_FRACTION",
            Self::InchDecimals => "INCH_DECIMALS",
            Self::FootDecimals => "FOOT_DECIMALS",
        }
    }

    pub fn from_java_name(value: &str) -> Option<Self> {
        match value {
            "MILLIMETER" => Some(Self::Millimeter),
            "CENTIMETER" => Some(Self::Centimeter),
            "METER" => Some(Self::Meter),
            "INCH" => Some(Self::Inch),
            "INCH_FRACTION" => Some(Self::InchFraction),
            "INCH_DECIMALS" => Some(Self::InchDecimals),
            "FOOT_DECIMALS" => Some(Self::FootDecimals),
            _ => None,
        }
    }
}

/// Defaults supplied by Java's locale-sensitive `DefaultUserPreferences`.
#[derive(Debug, Clone, PartialEq)]
pub struct PreferenceDefaults {
    pub language: String,
    pub supported_languages: BTreeSet<String>,
    pub unit: PreferenceLengthUnit,
    pub currency: Option<String>,
    pub value_added_tax_enabled: bool,
    pub furniture_catalog_viewed_in_tree: bool,
    pub navigation_panel_visible: bool,
    pub magnetism_enabled: bool,
    pub rulers_visible: bool,
    pub grid_visible: bool,
    pub editing_in_3d_view_enabled: bool,
    pub aerial_view_centered_on_selection_enabled: bool,
    pub observer_camera_selected_at_change: bool,
    pub default_font_name: Option<String>,
    pub furniture_viewed_from_top: bool,
    pub furniture_model_icon_size: u32,
    pub room_floor_colored_or_textured: bool,
    pub new_wall_pattern: String,
    pub new_wall_thickness: f32,
    pub new_wall_height: f32,
    pub new_floor_thickness: f32,
    pub auto_save_delay_for_recovery_ms: u32,
}

impl Default for PreferenceDefaults {
    fn default() -> Self {
        Self {
            language: "en".to_owned(),
            supported_languages: DEFAULT_SUPPORTED_LANGUAGES
                .iter()
                .map(|language| (*language).to_owned())
                .collect(),
            unit: PreferenceLengthUnit::Centimeter,
            currency: None,
            value_added_tax_enabled: false,
            furniture_catalog_viewed_in_tree: true,
            navigation_panel_visible: true,
            magnetism_enabled: true,
            rulers_visible: true,
            grid_visible: true,
            editing_in_3d_view_enabled: false,
            aerial_view_centered_on_selection_enabled: false,
            observer_camera_selected_at_change: true,
            default_font_name: None,
            furniture_viewed_from_top: !cfg!(target_os = "linux"),
            furniture_model_icon_size: 128,
            room_floor_colored_or_textured: !cfg!(target_os = "linux"),
            new_wall_pattern: "hatchUp".to_owned(),
            new_wall_thickness: 7.5,
            new_wall_height: 250.0,
            new_floor_thickness: 12.0,
            auto_save_delay_for_recovery_ms: 600_000,
        }
    }
}

impl PreferenceDefaults {
    /// Builds defaults from a locale using Java's supported-language matching
    /// and its US-English `inch` resource override.
    pub fn for_language(language: &str) -> Self {
        let (language, country) = language
            .split_once('_')
            .map_or((language, None), |(language, country)| {
                (language, Some(country))
            });
        Self::for_locale(language, country)
    }

    pub fn for_locale(language: &str, country: Option<&str>) -> Self {
        let exact = country.map(|country| format!("{language}_{country}"));
        let selected_language = exact
            .as_deref()
            .filter(|candidate| DEFAULT_SUPPORTED_LANGUAGES.contains(candidate))
            .or_else(|| {
                DEFAULT_SUPPORTED_LANGUAGES
                    .iter()
                    .copied()
                    .find(|candidate| candidate.starts_with(language))
            })
            .unwrap_or("en");
        Self {
            language: selected_language.to_owned(),
            unit: if language == "en" && country == Some("US") {
                PreferenceLengthUnit::Inch
            } else {
                PreferenceLengthUnit::Centimeter
            },
            ..Self::default()
        }
    }
}

/// Relevant typed state projected from the otherwise lossless property map.
#[derive(Debug, Clone, PartialEq)]
pub struct SweetHomePreferenceState {
    pub language: String,
    pub unit: PreferenceLengthUnit,
    pub currency: Option<String>,
    pub value_added_tax_enabled: bool,
    pub furniture_catalog_viewed_in_tree: bool,
    pub navigation_panel_visible: bool,
    pub magnetism_enabled: bool,
    pub rulers_visible: bool,
    pub grid_visible: bool,
    pub editing_in_3d_view_enabled: bool,
    pub aerial_view_centered_on_selection_enabled: bool,
    pub observer_camera_selected_at_change: bool,
    pub default_font_name: Option<String>,
    pub furniture_viewed_from_top: bool,
    pub furniture_model_icon_size: u32,
    pub room_floor_colored_or_textured: bool,
    pub new_wall_pattern: String,
    pub new_wall_thickness: f32,
    pub new_wall_height: f32,
    pub new_floor_thickness: f32,
    pub auto_save_delay_for_recovery_ms: u32,
    pub recent_homes: Vec<String>,
    pub ignored_action_tips: BTreeSet<String>,
}

/// Java Properties XML storage. Unknown keys are retained in `properties`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortablePreferences {
    properties: BTreeMap<String, String>,
}

impl PortablePreferences {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn properties(&self) -> &BTreeMap<String, String> {
        &self.properties
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.properties.get(key).map(String::as_str)
    }

    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> Option<String> {
        self.properties.insert(key.into(), value.into())
    }

    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.properties.remove(key)
    }

    pub fn read(path: impl AsRef<Path>) -> Result<Self, PreferencesError> {
        let path = path.as_ref();
        let file = File::open(path).map_err(|source| PreferencesError::Io {
            path: path.to_owned(),
            source,
        })?;
        parse_preferences_xml(path, BufReader::new(file))
    }

    pub fn read_folder(folder: impl AsRef<Path>) -> Result<Self, PreferencesError> {
        Self::read(folder.as_ref().join(PORTABLE_PREFERENCES_FILE))
    }

    /// Mirrors Java startup: an absent portable file means an empty portable
    /// store and locale-derived defaults, while malformed existing XML is an
    /// error rather than being mistaken for absence.
    pub fn read_folder_or_default(folder: impl AsRef<Path>) -> Result<Self, PreferencesError> {
        let path = folder.as_ref().join(PORTABLE_PREFERENCES_FILE);
        match Self::read(&path) {
            Ok(preferences) => Ok(preferences),
            Err(PreferencesError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(Self::new())
            }
            Err(error) => Err(error),
        }
    }

    pub fn state(&self, defaults: &PreferenceDefaults) -> SweetHomePreferenceState {
        let language = self
            .get(LANGUAGE)
            .filter(|language| defaults.supported_languages.contains(*language))
            .unwrap_or_else(|| {
                if defaults.supported_languages.contains(&defaults.language) {
                    &defaults.language
                } else {
                    "en"
                }
            })
            .to_owned();
        let unit = self
            .get(EXTENSIBLE_UNIT)
            .or_else(|| self.get(UNIT))
            .and_then(PreferenceLengthUnit::from_java_name)
            .unwrap_or(defaults.unit);
        let mut recent_homes = Vec::new();
        for index in 1..=RECENT_HOMES_MAX_COUNT {
            if let Some(home) = self.get(&format!("{RECENT_HOMES}{index}")) {
                recent_homes.push(home.to_owned());
            }
        }
        let mut ignored_action_tips = BTreeSet::new();
        for index in 1.. {
            match self.get(&format!("{IGNORED_ACTION_TIP}{index}")) {
                Some(value) if !value.is_empty() => {
                    ignored_action_tips.insert(value.to_owned());
                }
                _ => break,
            }
        }
        SweetHomePreferenceState {
            language,
            unit,
            currency: self
                .get(CURRENCY)
                .filter(|currency| !currency.is_empty())
                .map(str::to_owned)
                .or_else(|| defaults.currency.clone()),
            value_added_tax_enabled: java_preference_boolean(
                self.get(VALUE_ADDED_TAX_ENABLED),
                defaults.value_added_tax_enabled,
            ),
            furniture_catalog_viewed_in_tree: java_preference_boolean(
                self.get(FURNITURE_CATALOG_VIEWED_IN_TREE),
                defaults.furniture_catalog_viewed_in_tree,
            ),
            navigation_panel_visible: java_preference_boolean(
                self.get(NAVIGATION_PANEL_VISIBLE),
                defaults.navigation_panel_visible,
            ),
            magnetism_enabled: java_preference_boolean(
                self.get(MAGNETISM_ENABLED),
                defaults.magnetism_enabled,
            ),
            rulers_visible: java_preference_boolean(
                self.get(RULERS_VISIBLE),
                defaults.rulers_visible,
            ),
            grid_visible: java_preference_boolean(self.get(GRID_VISIBLE), defaults.grid_visible),
            editing_in_3d_view_enabled: java_preference_boolean(
                self.get(EDITING_IN_3D_VIEW_ENABLED),
                defaults.editing_in_3d_view_enabled,
            ),
            aerial_view_centered_on_selection_enabled: java_preference_boolean(
                self.get(AERIAL_VIEW_CENTERED_ON_SELECTION_ENABLED),
                defaults.aerial_view_centered_on_selection_enabled,
            ),
            observer_camera_selected_at_change: java_preference_boolean(
                self.get(OBSERVER_CAMERA_SELECTED_AT_CHANGE),
                defaults.observer_camera_selected_at_change,
            ),
            default_font_name: self
                .get(DEFAULT_FONT_NAME)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| defaults.default_font_name.clone()),
            furniture_viewed_from_top: java_preference_boolean(
                self.get(FURNITURE_VIEWED_FROM_TOP),
                defaults.furniture_viewed_from_top,
            ),
            furniture_model_icon_size: self
                .get(FURNITURE_MODEL_ICON_SIZE)
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|value| *value > 0)
                .unwrap_or(defaults.furniture_model_icon_size),
            room_floor_colored_or_textured: java_preference_boolean(
                self.get(ROOM_FLOOR_COLORED_OR_TEXTURED),
                defaults.room_floor_colored_or_textured,
            ),
            new_wall_pattern: self
                .get(NEW_WALL_PATTERN)
                .filter(|name| !name.is_empty())
                .unwrap_or(&defaults.new_wall_pattern)
                .to_owned(),
            new_wall_thickness: java_preference_positive_f32(
                self.get(NEW_WALL_THICKNESS),
                defaults.new_wall_thickness,
            ),
            new_wall_height: java_preference_positive_f32(
                self.get(NEW_WALL_HEIGHT),
                defaults.new_wall_height,
            ),
            new_floor_thickness: java_preference_positive_f32(
                self.get(NEW_FLOOR_THICKNESS),
                defaults.new_floor_thickness,
            ),
            auto_save_delay_for_recovery_ms: self
                .get(AUTO_SAVE_DELAY_FOR_RECOVERY)
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(defaults.auto_save_delay_for_recovery_ms),
            recent_homes,
            ignored_action_tips,
        }
    }

    /// Updates only the modeled Java keys, retaining all unknown and catalog
    /// properties. Legacy `unit` is retained, matching Java's migration write.
    pub fn update_state(&mut self, state: &SweetHomePreferenceState) {
        self.insert(LANGUAGE, &state.language);
        self.insert(EXTENSIBLE_UNIT, state.unit.java_name());
        if let Some(currency) = state.currency.as_deref() {
            self.insert(CURRENCY, currency);
        } else {
            self.remove(CURRENCY);
        }
        self.insert(
            VALUE_ADDED_TAX_ENABLED,
            state.value_added_tax_enabled.to_string(),
        );
        self.insert(
            FURNITURE_CATALOG_VIEWED_IN_TREE,
            state.furniture_catalog_viewed_in_tree.to_string(),
        );
        self.insert(
            NAVIGATION_PANEL_VISIBLE,
            state.navigation_panel_visible.to_string(),
        );
        self.insert(MAGNETISM_ENABLED, state.magnetism_enabled.to_string());
        self.insert(RULERS_VISIBLE, state.rulers_visible.to_string());
        self.insert(GRID_VISIBLE, state.grid_visible.to_string());
        self.insert(
            EDITING_IN_3D_VIEW_ENABLED,
            state.editing_in_3d_view_enabled.to_string(),
        );
        self.insert(
            AERIAL_VIEW_CENTERED_ON_SELECTION_ENABLED,
            state.aerial_view_centered_on_selection_enabled.to_string(),
        );
        self.insert(
            OBSERVER_CAMERA_SELECTED_AT_CHANGE,
            state.observer_camera_selected_at_change.to_string(),
        );
        if let Some(name) = state.default_font_name.as_deref() {
            self.insert(DEFAULT_FONT_NAME, name);
        } else {
            self.remove(DEFAULT_FONT_NAME);
        }
        self.insert(
            FURNITURE_VIEWED_FROM_TOP,
            state.furniture_viewed_from_top.to_string(),
        );
        self.insert(
            FURNITURE_MODEL_ICON_SIZE,
            state.furniture_model_icon_size.to_string(),
        );
        self.insert(
            ROOM_FLOOR_COLORED_OR_TEXTURED,
            state.room_floor_colored_or_textured.to_string(),
        );
        self.insert(NEW_WALL_PATTERN, &state.new_wall_pattern);
        self.insert(NEW_WALL_THICKNESS, state.new_wall_thickness.to_string());
        self.insert(NEW_WALL_HEIGHT, state.new_wall_height.to_string());
        self.insert(NEW_FLOOR_THICKNESS, state.new_floor_thickness.to_string());
        self.insert(
            AUTO_SAVE_DELAY_FOR_RECOVERY,
            state.auto_save_delay_for_recovery_ms.to_string(),
        );

        for index in 1..=RECENT_HOMES_MAX_COUNT {
            if let Some(home) = state.recent_homes.get(index - 1) {
                self.insert(format!("{RECENT_HOMES}{index}"), home);
            } else {
                self.remove(&format!("{RECENT_HOMES}{index}"));
            }
        }

        let previous_tip_count = sequential_property_count(&self.properties, IGNORED_ACTION_TIP);
        for (position, tip) in state.ignored_action_tips.iter().enumerate() {
            self.insert(format!("{IGNORED_ACTION_TIP}{}", position + 1), tip);
        }
        for index in state.ignored_action_tips.len() + 1..=previous_tip_count {
            self.remove(&format!("{IGNORED_ACTION_TIP}{index}"));
        }
    }

    pub fn to_xml_bytes(&self) -> Result<Vec<u8>, PreferencesError> {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE properties SYSTEM \"http://java.sun.com/dtd/properties.dtd\">\n\
             <properties>\n\
             <comment>Portable user preferences 3.0</comment>\n",
        );
        for (key, value) in &self.properties {
            ensure_xml_text(key)?;
            ensure_xml_text(value)?;
            xml.push_str("<entry key=\"");
            push_xml_attribute(&mut xml, key);
            xml.push_str("\">");
            push_xml_text(&mut xml, value);
            xml.push_str("</entry>\n");
        }
        xml.push_str("</properties>\n");
        Ok(xml.into_bytes())
    }

    /// Atomically replaces `path` with deterministic, key-sorted XML.
    pub fn write_atomic(&self, path: impl AsRef<Path>) -> Result<(), PreferencesError> {
        let path = path.as_ref();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| PreferencesError::Io {
            path: parent.to_owned(),
            source,
        })?;
        let mut temporary = Builder::new()
            .prefix(".preferences-")
            .suffix(".xml.tmp")
            .tempfile_in(parent)
            .map_err(|source| PreferencesError::Io {
                path: parent.to_owned(),
                source,
            })?;
        temporary
            .write_all(&self.to_xml_bytes()?)
            .and_then(|()| temporary.flush())
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(|source| PreferencesError::Io {
                path: path.to_owned(),
                source,
            })?;
        temporary
            .persist(path)
            .map_err(|error| PreferencesError::Io {
                path: path.to_owned(),
                source: error.error,
            })?;
        Ok(())
    }

    pub fn write_folder_atomic(&self, folder: impl AsRef<Path>) -> Result<(), PreferencesError> {
        self.write_atomic(folder.as_ref().join(PORTABLE_PREFERENCES_FILE))
    }

    /// Resolves imported furniture/texture content references and computes the
    /// obsolete `.pref` candidates Java would schedule for deletion on exit.
    pub fn imported_content_bookkeeping(
        &self,
        preferences_folder: impl AsRef<Path>,
    ) -> Result<ImportedContentBookkeeping, PreferencesError> {
        imported_content_bookkeeping(&self.properties, preferences_folder.as_ref())
    }
}

#[derive(Debug, Error)]
pub enum PreferencesError {
    #[error("failed to access preferences {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid preferences XML {path}: {message}")]
    Xml { path: PathBuf, message: String },
    #[error("preferences XML contains duplicate key {key:?}")]
    DuplicateKey { key: String },
    #[error("preference key or value contains an XML 1.0 incompatible character U+{code:04X}")]
    InvalidXmlCharacter { code: u32 },
}

/// Java-derived application and plugin folder layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileUserPreferencesPaths {
    pub preferences_folder: PathBuf,
    pub application_folders: Vec<PathBuf>,
}

impl FileUserPreferencesPaths {
    pub fn new(
        preferences_folder: impl Into<PathBuf>,
        application_folders: impl IntoIterator<Item = impl Into<PathBuf>>,
    ) -> Self {
        Self {
            preferences_folder: preferences_folder.into(),
            application_folders: application_folders.into_iter().map(Into::into).collect(),
        }
    }

    pub fn preferences_file(&self) -> PathBuf {
        self.preferences_folder.join(PORTABLE_PREFERENCES_FILE)
    }

    pub fn language_library_folders(&self) -> Vec<PathBuf> {
        self.application_subfolders(LANGUAGE_LIBRARY_FOLDER)
    }

    pub fn furniture_library_folders(&self) -> Vec<PathBuf> {
        self.application_subfolders(FURNITURE_LIBRARY_FOLDER)
    }

    pub fn textures_library_folders(&self) -> Vec<PathBuf> {
        self.application_subfolders(TEXTURES_LIBRARY_FOLDER)
    }

    fn application_subfolders(&self, name: &str) -> Vec<PathBuf> {
        self.application_folders
            .iter()
            .map(|folder| folder.join(name))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportedContentKind {
    FurnitureIcon,
    FurnitureModel,
    TextureImage,
    RecentTextureImage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreferenceContentLocator {
    File(PathBuf),
    ArchiveEntry {
        archive_path: PathBuf,
        entry: String,
    },
    Url(String),
    Malformed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedContentReference {
    pub preference_key: String,
    pub item_index: usize,
    pub kind: ImportedContentKind,
    pub stored_value: String,
    pub locator: PreferenceContentLocator,
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedContentBookkeeping {
    pub references: Vec<ImportedContentReference>,
    pub referenced_preference_files: BTreeSet<PathBuf>,
    pub obsolete_preference_files: Vec<PathBuf>,
}

fn parse_preferences_xml(
    path: &Path,
    input: impl std::io::BufRead,
) -> Result<PortablePreferences, PreferencesError> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut root_seen = false;
    let mut root_closed = false;
    let mut current_key: Option<String> = None;
    let mut current_value = String::new();
    let mut in_comment = false;
    let mut properties = BTreeMap::new();

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| PreferencesError::Xml {
                path: path.to_owned(),
                message: error.to_string(),
            })? {
            Event::Start(start) if start.name().as_ref() == b"properties" => {
                if root_seen || current_key.is_some() {
                    return xml_error(path, "unexpected <properties>");
                }
                root_seen = true;
            }
            Event::Start(start) if start.name().as_ref() == b"entry" => {
                if !root_seen || root_closed || current_key.is_some() || in_comment {
                    return xml_error(path, "unexpected <entry>");
                }
                let mut key_value = None;
                for attribute in start.attributes() {
                    let attribute = attribute.map_err(|error| PreferencesError::Xml {
                        path: path.to_owned(),
                        message: error.to_string(),
                    })?;
                    if attribute.key.as_ref() == b"key" {
                        key_value = Some(
                            attribute
                                .decoded_and_normalized_value(
                                    XmlVersion::Implicit1_0,
                                    reader.decoder(),
                                )
                                .map_err(|error| PreferencesError::Xml {
                                    path: path.to_owned(),
                                    message: error.to_string(),
                                })?
                                .into_owned(),
                        );
                    } else {
                        return xml_error(path, "unexpected <entry> attribute");
                    }
                }
                current_key = Some(key_value.ok_or_else(|| PreferencesError::Xml {
                    path: path.to_owned(),
                    message: "entry is missing key attribute".to_owned(),
                })?);
                current_value.clear();
            }
            Event::Start(start) if start.name().as_ref() == b"comment" => {
                if !root_seen || root_closed || current_key.is_some() || in_comment {
                    return xml_error(path, "unexpected <comment>");
                }
                in_comment = true;
            }
            Event::Empty(start) if start.name().as_ref() == b"entry" => {
                if !root_seen || root_closed || current_key.is_some() || in_comment {
                    return xml_error(path, "unexpected empty <entry>");
                }
                let key = entry_key(path, &start, reader.decoder())?;
                if properties.insert(key.clone(), String::new()).is_some() {
                    return Err(PreferencesError::DuplicateKey { key });
                }
            }
            Event::Empty(start) if start.name().as_ref() == b"comment" => {
                if !root_seen || root_closed || current_key.is_some() || in_comment {
                    return xml_error(path, "unexpected empty <comment>");
                }
            }
            Event::End(end) if end.name().as_ref() == b"entry" => {
                let key = current_key.take().ok_or_else(|| PreferencesError::Xml {
                    path: path.to_owned(),
                    message: "closing entry without opening entry".to_owned(),
                })?;
                if properties
                    .insert(key.clone(), current_value.clone())
                    .is_some()
                {
                    return Err(PreferencesError::DuplicateKey { key });
                }
                current_value.clear();
            }
            Event::End(end) if end.name().as_ref() == b"comment" => {
                if !in_comment {
                    return xml_error(path, "closing comment without opening comment");
                }
                in_comment = false;
            }
            Event::End(end) if end.name().as_ref() == b"properties" => {
                if current_key.is_some() || in_comment {
                    return xml_error(path, "properties closed inside child element");
                }
                root_closed = true;
            }
            Event::Text(text) => {
                if current_key.is_some() {
                    let decoded = text.decode().map_err(|error| PreferencesError::Xml {
                        path: path.to_owned(),
                        message: error.to_string(),
                    })?;
                    let unescaped = quick_xml::escape::unescape(&decoded).map_err(|error| {
                        PreferencesError::Xml {
                            path: path.to_owned(),
                            message: error.to_string(),
                        }
                    })?;
                    current_value.push_str(&unescaped);
                } else {
                    let bytes: &[u8] = text.as_ref();
                    if !in_comment && !bytes.iter().all(u8::is_ascii_whitespace) {
                        return xml_error(path, "text outside entry");
                    }
                }
            }
            Event::CData(text) if current_key.is_some() => {
                current_value.push_str(&text.decode().map_err(|error| PreferencesError::Xml {
                    path: path.to_owned(),
                    message: error.to_string(),
                })?);
            }
            Event::GeneralRef(reference) if current_key.is_some() => {
                let name = reference.decode().map_err(|error| PreferencesError::Xml {
                    path: path.to_owned(),
                    message: error.to_string(),
                })?;
                let encoded = format!("&{name};");
                let unescaped = quick_xml::escape::unescape(&encoded).map_err(|error| {
                    PreferencesError::Xml {
                        path: path.to_owned(),
                        message: error.to_string(),
                    }
                })?;
                current_value.push_str(&unescaped);
            }
            Event::Eof => break,
            Event::Decl(_) | Event::DocType(_) | Event::Comment(_) | Event::PI(_) => {}
            _ => return xml_error(path, "unsupported or misplaced XML element"),
        }
        buffer.clear();
    }
    if !root_seen || !root_closed || current_key.is_some() || in_comment {
        return xml_error(path, "missing or unclosed <properties> root");
    }
    Ok(PortablePreferences { properties })
}

fn xml_error<T>(path: &Path, message: &str) -> Result<T, PreferencesError> {
    Err(PreferencesError::Xml {
        path: path.to_owned(),
        message: message.to_owned(),
    })
}

fn java_preference_boolean(value: Option<&str>, default: bool) -> bool {
    value.map_or(default, |value| {
        if value.eq_ignore_ascii_case("true") {
            true
        } else if value.eq_ignore_ascii_case("false") {
            false
        } else {
            default
        }
    })
}

fn java_preference_positive_f32(value: Option<&str>, default: f32) -> f32 {
    value
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(default)
}

fn sequential_property_count(properties: &BTreeMap<String, String>, prefix: &str) -> usize {
    (1..)
        .take_while(|index| properties.contains_key(&format!("{prefix}{index}")))
        .count()
}

fn ensure_xml_text(value: &str) -> Result<(), PreferencesError> {
    if let Some(character) = value.chars().find(|character| {
        !matches!(*character, '\u{9}' | '\u{A}' | '\u{D}' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
    }) {
        Err(PreferencesError::InvalidXmlCharacter {
            code: character as u32,
        })
    } else {
        Ok(())
    }
}

fn push_xml_attribute(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
}

fn push_xml_text(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}

fn imported_content_bookkeeping(
    properties: &BTreeMap<String, String>,
    preferences_folder: &Path,
) -> Result<ImportedContentBookkeeping, PreferencesError> {
    let mut references = Vec::new();
    let mut referenced_preference_files = BTreeSet::new();
    for (key, value) in properties {
        let Some((kind, item_index)) = imported_content_key(key) else {
            continue;
        };
        let locator = preference_content_locator(value, preferences_folder);
        let local_file = match &locator {
            PreferenceContentLocator::File(path) => Some(path),
            PreferenceContentLocator::ArchiveEntry { archive_path, .. } => Some(archive_path),
            PreferenceContentLocator::Url(_) | PreferenceContentLocator::Malformed => None,
        };
        if let Some(local_file) = local_file
            && local_file.starts_with(preferences_folder)
        {
            referenced_preference_files.insert(local_file.clone());
        }
        let exists = match &locator {
            PreferenceContentLocator::File(path) => path.exists(),
            PreferenceContentLocator::ArchiveEntry { archive_path, .. } => archive_path.exists(),
            PreferenceContentLocator::Url(_) => true,
            PreferenceContentLocator::Malformed => false,
        };
        references.push(ImportedContentReference {
            preference_key: key.clone(),
            item_index,
            kind,
            stored_value: value.clone(),
            locator,
            exists,
        });
    }

    let mut obsolete_preference_files = Vec::new();
    match fs::read_dir(preferences_folder) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|source| PreferencesError::Io {
                    path: preferences_folder.to_owned(),
                    source,
                })?;
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if entry
                    .file_type()
                    .map_err(|source| PreferencesError::Io {
                        path: path.clone(),
                        source,
                    })?
                    .is_file()
                    && (name.starts_with(FURNITURE_CONTENT_PREFIX)
                        || name.starts_with(TEXTURE_CONTENT_PREFIX))
                    && !referenced_preference_files.contains(&path)
                {
                    obsolete_preference_files.push(path);
                }
            }
        }
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(PreferencesError::Io {
                path: preferences_folder.to_owned(),
                source,
            });
        }
    }
    obsolete_preference_files.sort();
    Ok(ImportedContentBookkeeping {
        references,
        referenced_preference_files,
        obsolete_preference_files,
    })
}

fn imported_content_key(key: &str) -> Option<(ImportedContentKind, usize)> {
    [
        ("furnitureIcon#", ImportedContentKind::FurnitureIcon),
        ("furnitureModel#", ImportedContentKind::FurnitureModel),
        ("textureImage#", ImportedContentKind::TextureImage),
        (
            "recentTextureImage#",
            ImportedContentKind::RecentTextureImage,
        ),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| {
        key.strip_prefix(prefix)
            .and_then(|index| index.parse().ok())
            .map(|index| (kind, index))
    })
}

fn preference_content_locator(value: &str, preferences_folder: &Path) -> PreferenceContentLocator {
    if let Some(rest) = value.strip_prefix("jar:file:")
        && let Some((archive, entry)) = rest.split_once("!/")
    {
        return PreferenceContentLocator::ArchiveEntry {
            archive_path: resolve_preference_file(archive, preferences_folder),
            entry: entry.to_owned(),
        };
    }
    if let Some(file) = value.strip_prefix("file:") {
        return PreferenceContentLocator::File(resolve_preference_file(file, preferences_folder));
    }
    if value
        .split_once(':')
        .is_some_and(|(scheme, _)| !scheme.is_empty())
    {
        PreferenceContentLocator::Url(value.to_owned())
    } else {
        PreferenceContentLocator::Malformed
    }
}

fn resolve_preference_file(value: &str, preferences_folder: &Path) -> PathBuf {
    let decoded = percent_decode(value);
    #[cfg(windows)]
    let decoded = decoded
        .strip_prefix('/')
        .filter(|without_slash| {
            without_slash
                .as_bytes()
                .get(1)
                .is_some_and(|separator| *separator == b':')
        })
        .unwrap_or(&decoded)
        .to_owned();
    let path = PathBuf::from(decoded.replace('/', std::path::MAIN_SEPARATOR_STR));
    if path.is_absolute() {
        path
    } else {
        preferences_folder.join(path)
    }
}

fn entry_key(
    path: &Path,
    start: &quick_xml::events::BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
) -> Result<String, PreferencesError> {
    let mut key_value = None;
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| PreferencesError::Xml {
            path: path.to_owned(),
            message: error.to_string(),
        })?;
        if attribute.key.as_ref() == b"key" {
            key_value = Some(
                attribute
                    .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                    .map_err(|error| PreferencesError::Xml {
                        path: path.to_owned(),
                        message: error.to_string(),
                    })?
                    .into_owned(),
            );
        } else {
            return xml_error(path, "unexpected <entry> attribute");
        }
    }
    key_value.ok_or_else(|| PreferencesError::Xml {
        path: path.to_owned(),
        message: "entry is missing key attribute".to_owned(),
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push(high << 4 | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn java_xml(entries: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE properties SYSTEM \"http://java.sun.com/dtd/properties.dtd\">\n\
             <properties><comment>Portable user preferences 3.0</comment>{entries}</properties>"
        )
    }

    #[test]
    fn reads_java_keys_defaults_and_pre_4_unit_migration() {
        let xml = java_xml(
            "<entry key=\"language\">fr</entry>\
             <entry key=\"unit\">INCH_FRACTION</entry>\
             <entry key=\"currency\">EUR</entry>\
             <entry key=\"valueAddedTaxEnabled\">true</entry>\
             <entry key=\"furnitureCatalogViewedInTree\">false</entry>\
             <entry key=\"navigationPanelVisible\">false</entry>\
             <entry key=\"magnetismEnabled\">FALSE</entry>\
             <entry key=\"rulersVisible\">not-a-boolean</entry>\
             <entry key=\"gridVisible\">false</entry>\
             <entry key=\"editingIn3DViewEnabled\">true</entry>\
             <entry key=\"aerialViewCenteredOnSelectionEnabled\">true</entry>\
             <entry key=\"observerCameraSelectedAtChange\">false</entry>\
             <entry key=\"defaultFontName\">Arial</entry>\
             <entry key=\"furnitureViewedFromTop\">false</entry>\
             <entry key=\"furnitureModelIconSize\">256</entry>\
             <entry key=\"roomFloorColoredOrTextured\">false</entry>\
             <entry key=\"newWallPattern\">crossHatch</entry>\
             <entry key=\"newWallThickness\">12.5</entry>\
             <entry key=\"newHomeWallHeight\">270</entry>\
             <entry key=\"newFloorThickness\">18</entry>\
             <entry key=\"autoSaveDelayForRecovery\">300000</entry>\
             <entry key=\"recentHomes#1\">C:\\Homes\\one.sh3d</entry>\
             <entry key=\"recentHomes#3\">C:\\Homes\\three.sh3d</entry>\
             <entry key=\"ignoredActionTip#1\">firstTip</entry>\
             <entry key=\"ignoredActionTip#2\">secondTip</entry>\
             <entry key=\"unknown.future.key\">kept</entry>",
        );
        let parsed = parse_preferences_xml(Path::new("preferences.xml"), xml.as_bytes()).unwrap();
        let state = parsed.state(&PreferenceDefaults::default());
        assert_eq!(state.language, "fr");
        assert_eq!(state.unit, PreferenceLengthUnit::InchFraction);
        assert_eq!(state.currency.as_deref(), Some("EUR"));
        assert!(state.value_added_tax_enabled);
        assert!(!state.furniture_catalog_viewed_in_tree);
        assert!(!state.navigation_panel_visible);
        assert!(!state.magnetism_enabled);
        assert!(state.rulers_visible);
        assert!(!state.grid_visible);
        assert!(state.editing_in_3d_view_enabled);
        assert!(state.aerial_view_centered_on_selection_enabled);
        assert!(!state.observer_camera_selected_at_change);
        assert_eq!(state.default_font_name.as_deref(), Some("Arial"));
        assert!(!state.furniture_viewed_from_top);
        assert_eq!(state.furniture_model_icon_size, 256);
        assert!(!state.room_floor_colored_or_textured);
        assert_eq!(state.new_wall_pattern, "crossHatch");
        assert_eq!(state.new_wall_thickness, 12.5);
        assert_eq!(state.new_wall_height, 270.0);
        assert_eq!(state.new_floor_thickness, 18.0);
        assert_eq!(state.auto_save_delay_for_recovery_ms, 300_000);
        assert_eq!(
            state.recent_homes,
            ["C:\\Homes\\one.sh3d", "C:\\Homes\\three.sh3d"]
        );
        assert_eq!(
            state.ignored_action_tips,
            ["firstTip".to_owned(), "secondTip".to_owned()]
                .into_iter()
                .collect()
        );
        assert_eq!(parsed.get("unknown.future.key"), Some("kept"));
    }

    #[test]
    fn extensible_unit_wins_and_invalid_language_or_unit_falls_back() {
        let mut preferences = PortablePreferences::new();
        preferences.insert(UNIT, "INCH");
        preferences.insert(EXTENSIBLE_UNIT, "METER");
        preferences.insert(LANGUAGE, "unsupported");
        assert_eq!(
            preferences.state(&PreferenceDefaults::default()).unit,
            PreferenceLengthUnit::Meter
        );
        assert_eq!(
            preferences.state(&PreferenceDefaults::default()).language,
            "en"
        );

        preferences.insert(EXTENSIBLE_UNIT, "future-unit");
        assert_eq!(
            preferences
                .state(&PreferenceDefaults::for_locale("en", Some("US")))
                .unit,
            PreferenceLengthUnit::Inch
        );
        assert_eq!(
            PreferenceDefaults::for_locale("pt", Some("BR")).language,
            "pt_BR"
        );
    }

    #[test]
    fn update_is_lossless_for_unknown_keys_and_output_is_deterministic() {
        let directory = tempdir().unwrap();
        let path = directory.path().join(PORTABLE_PREFERENCES_FILE);
        let mut preferences = PortablePreferences::new();
        preferences.insert("zUnknown", "snowman ☃ & <future>");
        preferences.insert(UNIT, "INCH");
        preferences.insert("ignoredActionTip#1", "obsolete");
        preferences.insert("ignoredActionTip#2", "obsolete2");
        let state = SweetHomePreferenceState {
            language: "fr".to_owned(),
            unit: PreferenceLengthUnit::Millimeter,
            currency: Some("EUR".to_owned()),
            value_added_tax_enabled: true,
            furniture_catalog_viewed_in_tree: false,
            navigation_panel_visible: false,
            magnetism_enabled: false,
            rulers_visible: true,
            grid_visible: false,
            editing_in_3d_view_enabled: true,
            aerial_view_centered_on_selection_enabled: true,
            observer_camera_selected_at_change: false,
            default_font_name: Some("Arial".to_owned()),
            furniture_viewed_from_top: false,
            furniture_model_icon_size: 512,
            room_floor_colored_or_textured: false,
            new_wall_pattern: "hatchDown".to_owned(),
            new_wall_thickness: 15.0,
            new_wall_height: 275.0,
            new_floor_thickness: 20.0,
            auto_save_delay_for_recovery_ms: 900_000,
            recent_homes: (1..=12).map(|index| format!("home-{index}")).collect(),
            ignored_action_tips: ["zTip".to_owned(), "aTip".to_owned()].into_iter().collect(),
        };
        preferences.update_state(&state);
        assert_eq!(preferences.get(UNIT), Some("INCH"));
        assert_eq!(preferences.get(EXTENSIBLE_UNIT), Some("MILLIMETER"));
        assert_eq!(preferences.get("recentHomes#10"), Some("home-10"));
        assert_eq!(preferences.get("recentHomes#11"), None);
        assert_eq!(preferences.get("ignoredActionTip#1"), Some("aTip"));
        assert_eq!(preferences.get("ignoredActionTip#2"), Some("zTip"));
        assert_eq!(preferences.get(CURRENCY), Some("EUR"));
        assert_eq!(preferences.get(DEFAULT_FONT_NAME), Some("Arial"));
        assert_eq!(preferences.get(NEW_WALL_PATTERN), Some("hatchDown"));
        assert_eq!(
            preferences.get(AUTO_SAVE_DELAY_FOR_RECOVERY),
            Some("900000")
        );

        let expected = preferences.to_xml_bytes().unwrap();
        preferences.write_atomic(&path).unwrap();
        let first_bytes = fs::read(&path).unwrap();
        preferences.write_atomic(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), first_bytes);
        assert_eq!(first_bytes, expected);
        let reread = PortablePreferences::read(&path).unwrap();
        assert_eq!(reread, preferences);
        assert_eq!(reread.get("zUnknown"), Some("snowman ☃ & <future>"));
    }

    #[test]
    fn empty_entries_and_xml_escapes_round_trip() {
        let xml = java_xml(
            "<entry key=\"empty\"/><entry key=\"a&amp;b\">&quot;&lt;&amp;&gt;&quot;</entry>",
        );
        let parsed = parse_preferences_xml(Path::new("preferences.xml"), xml.as_bytes()).unwrap();
        assert_eq!(parsed.get("empty"), Some(""));
        assert_eq!(parsed.get("a&b"), Some("\"<&>\""));
        let reparsed = parse_preferences_xml(
            Path::new("preferences.xml"),
            parsed.to_xml_bytes().unwrap().as_slice(),
        )
        .unwrap();
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn malformed_xml_and_duplicate_keys_are_typed() {
        let missing_key = java_xml("<entry>value</entry>");
        assert!(matches!(
            parse_preferences_xml(Path::new("preferences.xml"), missing_key.as_bytes()),
            Err(PreferencesError::Xml { .. })
        ));
        let duplicate = java_xml("<entry key=\"x\">1</entry><entry key=\"x\">2</entry>");
        assert!(matches!(
            parse_preferences_xml(Path::new("preferences.xml"), duplicate.as_bytes()),
            Err(PreferencesError::DuplicateKey { ref key }) if key == "x"
        ));
        assert!(matches!(
            parse_preferences_xml(
                Path::new("preferences.xml"),
                b"<not-properties/>".as_slice()
            ),
            Err(PreferencesError::Xml { .. })
        ));
    }

    #[test]
    fn imported_pref_bookkeeping_resolves_files_jar_entries_and_obsolete_assets() {
        let directory = tempdir().unwrap();
        let furniture = directory.path().join("Furniture-3-live.pref");
        let texture = directory.path().join("Texture-3-live.pref");
        let obsolete = directory.path().join("Furniture-3-obsolete.pref");
        fs::write(&furniture, b"icon").unwrap();
        fs::write(&texture, b"archive").unwrap();
        fs::write(&obsolete, b"old").unwrap();

        let mut preferences = PortablePreferences::new();
        preferences.insert("furnitureIcon#1", "file:Furniture-3-live.pref");
        preferences.insert(
            "textureImage#1",
            "jar:file:Texture-3-live.pref!/images/wood.png",
        );
        preferences.insert("recentTextureImage#1", "file:missing.pref");
        preferences.insert("futureContent#1", "file:unknown.pref");
        let bookkeeping = preferences
            .imported_content_bookkeeping(directory.path())
            .unwrap();

        assert_eq!(bookkeeping.references.len(), 3);
        assert!(bookkeeping.references[0].exists);
        assert!(!bookkeeping.references[1].exists);
        assert!(bookkeeping.references[2].exists);
        assert_eq!(
            bookkeeping.references[2].locator,
            PreferenceContentLocator::ArchiveEntry {
                archive_path: texture.clone(),
                entry: "images/wood.png".to_owned(),
            }
        );
        assert_eq!(
            bookkeeping.referenced_preference_files,
            [furniture, texture, directory.path().join("missing.pref")]
                .into_iter()
                .collect()
        );
        assert_eq!(bookkeeping.obsolete_preference_files, [obsolete]);
    }

    #[test]
    fn derives_java_library_subfolders_from_each_application_folder() {
        assert_eq!(UserPreferenceKey::ExtensibleUnit.prefix(), "extensibleUnit");
        assert_eq!(
            UserPreferenceKey::RecentHome.indexed(7).as_deref(),
            Some("recentHomes#7")
        );
        assert_eq!(UserPreferenceKey::Language.indexed(1), None);
        let paths = FileUserPreferencesPaths::new(
            PathBuf::from("prefs"),
            [PathBuf::from("primary"), PathBuf::from("secondary")],
        );
        assert_eq!(
            paths.preferences_file(),
            PathBuf::from("prefs/preferences.xml")
        );
        assert_eq!(
            paths.language_library_folders(),
            [
                PathBuf::from("primary/languages"),
                PathBuf::from("secondary/languages")
            ]
        );
        assert_eq!(
            paths.furniture_library_folders(),
            [
                PathBuf::from("primary/furniture"),
                PathBuf::from("secondary/furniture")
            ]
        );
        assert_eq!(
            paths.textures_library_folders(),
            [
                PathBuf::from("primary/textures"),
                PathBuf::from("secondary/textures")
            ]
        );
    }
}
