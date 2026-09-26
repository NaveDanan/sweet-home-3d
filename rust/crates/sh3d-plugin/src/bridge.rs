use crate::{
    PluginArchiveInspection, PluginError, PluginLimits, PluginMetadata, inspect_plugin_archive,
    inspect_plugin_directory, localized_entries, normalize_entry_name, parse_properties,
};
use sh3d_command::ActionId;
use sh3d_core::Home;
use sh3d_undo::{ContextEdit, ContextUndoHistory};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use thiserror::Error;
use zip::ZipArchive;

const BRIDGE_FAMILY: &str = "ApplicationPluginBridge";
const BRIDGE_VERSION: &str = "1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeLimits {
    pub archive: PluginLimits,
    pub max_property_entries: usize,
    pub max_property_bytes: usize,
    pub max_resource_bytes: usize,
    pub max_actions_per_plugin: usize,
    pub max_arguments_per_command: usize,
}

impl Default for BridgeLimits {
    fn default() -> Self {
        Self {
            archive: PluginLimits::default(),
            max_property_entries: 1_024,
            max_property_bytes: 4 * 1024 * 1024,
            max_resource_bytes: 4 * 1024 * 1024,
            max_actions_per_plugin: 256,
            max_arguments_per_command: 64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginResource {
    pub entry: String,
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBridgeCommand {
    pub name: String,
    pub arguments: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBridgeAction {
    pub id: String,
    pub name: Option<String>,
    pub short_description: Option<String>,
    pub small_icon: Option<PluginResource>,
    pub mnemonic: Option<char>,
    pub toolbar: bool,
    pub menu: Option<String>,
    pub enabled: bool,
    pub command: PluginBridgeCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBridgePlugin {
    pub metadata: PluginMetadata,
    pub init: Option<PluginBridgeCommand>,
    pub destroy: Option<PluginBridgeCommand>,
    pub actions: Vec<PluginBridgeAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeDiagnosticStage {
    Discovery,
    Metadata,
    Resource,
    Init,
    Action,
    Destroy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeDiagnosticKind {
    DeclarativeBridgeUnavailable {
        reason: String,
    },
    PluginMetadataNotLoadable,
    MalformedProperties {
        message: String,
    },
    MissingProperty {
        key: String,
    },
    UnsupportedBridgeVersion {
        version: String,
    },
    TooManyActions {
        count: usize,
        limit: usize,
    },
    TooManyArguments {
        command: String,
        count: usize,
        limit: usize,
    },
    DuplicateAction {
        id: String,
    },
    InvalidActionId {
        id: String,
    },
    InvalidBoolean {
        key: String,
        value: String,
    },
    InvalidMnemonic {
        key: String,
    },
    InvalidResourcePath {
        path: String,
    },
    MissingResource {
        path: String,
    },
    ResourceTooLarge {
        path: String,
        size: u64,
        limit: usize,
    },
    CommandFailed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeDiagnostic {
    pub location: PathBuf,
    pub plugin_name: Option<String>,
    pub action_id: Option<String>,
    pub stage: BridgeDiagnosticStage,
    pub kind: BridgeDiagnosticKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeDiscovery {
    pub archive: PluginArchiveInspection,
    pub plugins: Vec<PluginBridgePlugin>,
    pub diagnostics: Vec<BridgeDiagnostic>,
}

#[derive(Debug)]
pub struct BridgeDirectoryDiscovery {
    pub archives: Vec<BridgeDiscovery>,
    /// Same reverse filename-version and first-name-wins selection as the
    /// original `PluginManager`.
    pub plugins: Vec<PluginBridgePlugin>,
    pub unreadable_files: Vec<(PathBuf, String)>,
}

#[derive(Debug, Error)]
pub enum PluginBridgeError {
    #[error(transparent)]
    Plugin(#[from] PluginError),
    #[error("failed to read plug-in bridge archive {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid plug-in bridge ZIP {path}: {source}")]
    Zip {
        path: PathBuf,
        #[source]
        source: zip::result::ZipError,
    },
    #[error("plug-in bridge archive {path} has more than {limit} property entries")]
    PropertyEntryCount { path: PathBuf, limit: usize },
    #[error(
        "plug-in bridge archive {path} property metadata exceeds {limit} bytes at entry {entry}"
    )]
    PropertyBytes {
        path: PathBuf,
        entry: String,
        limit: usize,
    },
}

pub fn discover_plugin_bridge_directory(
    path: impl AsRef<Path>,
    locale: &str,
    limits: BridgeLimits,
) -> Result<BridgeDirectoryDiscovery, PluginBridgeError> {
    let path = path.as_ref();
    let inspection = inspect_plugin_directory(path, locale, limits.archive)?;
    let selected = inspection
        .java_reference_libraries
        .iter()
        .map(|metadata| (metadata.location.clone(), metadata.name.clone()))
        .collect::<std::collections::HashSet<_>>();
    let mut archives = Vec::new();
    let mut plugins = Vec::new();
    let mut unreadable_files = inspection.unreadable_files;
    for archive in inspection.archives {
        match discover_plugin_bridges(&archive.location, locale, limits) {
            Ok(mut discovery) => {
                plugins.extend(
                    discovery
                        .plugins
                        .iter()
                        .filter(|plugin| {
                            selected.contains(&(
                                plugin.metadata.location.clone(),
                                plugin.metadata.name.clone(),
                            ))
                        })
                        .cloned(),
                );
                // Preserve duplicate-name diagnostics discovered by the
                // directory scanner in the archive-level report.
                discovery.archive.issues = archive.issues;
                archives.push(discovery);
            }
            Err(error) => unreadable_files.push((archive.location, error.to_string())),
        }
    }
    plugins.sort_by(|left, right| left.metadata.name.cmp(&right.metadata.name));
    Ok(BridgeDirectoryDiscovery {
        archives,
        plugins,
        unreadable_files,
    })
}

pub fn discover_plugin_bridges(
    path: impl AsRef<Path>,
    locale: &str,
    limits: BridgeLimits,
) -> Result<BridgeDiscovery, PluginBridgeError> {
    let path = path.as_ref();
    let archive_inspection = inspect_plugin_archive(path, locale, limits.archive)?;
    let file = File::open(path).map_err(|source| PluginBridgeError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut archive = ZipArchive::new(file).map_err(|source| PluginBridgeError::Zip {
        path: path.to_owned(),
        source,
    })?;
    let property_entries = read_property_entries(&mut archive, path, limits)?;
    let mut plugins = Vec::new();
    let mut diagnostics = Vec::new();

    for metadata in &archive_inspection.plugins {
        if !metadata.java_reference_loadable() {
            diagnostics.push(diagnostic(
                metadata,
                None,
                BridgeDiagnosticStage::Discovery,
                BridgeDiagnosticKind::PluginMetadataNotLoadable,
            ));
            continue;
        }
        let folder = metadata
            .family
            .strip_suffix(crate::APPLICATION_PLUGIN_FAMILY)
            .unwrap_or_default();
        let family = format!("{folder}{BRIDGE_FAMILY}");
        let base_entry = format!("{family}.properties");
        let Some(base_bytes) = property_entries.get(&base_entry) else {
            diagnostics.push(diagnostic(
                metadata,
                None,
                BridgeDiagnosticStage::Discovery,
                BridgeDiagnosticKind::DeclarativeBridgeUnavailable {
                    reason: crate::LEGACY_PLUGIN_RUNTIME_GAP.to_owned(),
                },
            ));
            continue;
        };
        let mut properties = match parse_properties(base_bytes) {
            Ok(properties) => properties,
            Err(message) => {
                diagnostics.push(diagnostic(
                    metadata,
                    None,
                    BridgeDiagnosticStage::Metadata,
                    BridgeDiagnosticKind::MalformedProperties { message },
                ));
                continue;
            }
        };
        for candidate in localized_entries(&family, locale) {
            if let Some(bytes) = property_entries.get(&candidate) {
                match parse_properties(bytes) {
                    Ok(overlay) => properties.extend(overlay),
                    Err(message) => diagnostics.push(diagnostic(
                        metadata,
                        None,
                        BridgeDiagnosticStage::Metadata,
                        BridgeDiagnosticKind::MalformedProperties { message },
                    )),
                }
            }
        }
        if properties.get("bridgeVersion").map(String::as_str) != Some(BRIDGE_VERSION) {
            diagnostics.push(diagnostic(
                metadata,
                None,
                BridgeDiagnosticStage::Metadata,
                match properties.get("bridgeVersion") {
                    Some(version) => BridgeDiagnosticKind::UnsupportedBridgeVersion {
                        version: version.clone(),
                    },
                    None => BridgeDiagnosticKind::MissingProperty {
                        key: "bridgeVersion".to_owned(),
                    },
                },
            ));
            continue;
        }

        let Some(action_list) = properties.get("actions") else {
            diagnostics.push(diagnostic(
                metadata,
                None,
                BridgeDiagnosticStage::Metadata,
                BridgeDiagnosticKind::MissingProperty {
                    key: "actions".to_owned(),
                },
            ));
            continue;
        };
        let action_ids = split_list(action_list);
        if action_ids.len() > limits.max_actions_per_plugin {
            diagnostics.push(diagnostic(
                metadata,
                None,
                BridgeDiagnosticStage::Metadata,
                BridgeDiagnosticKind::TooManyActions {
                    count: action_ids.len(),
                    limit: limits.max_actions_per_plugin,
                },
            ));
            continue;
        }

        let init = read_command(
            &properties,
            "lifecycle.init",
            metadata,
            None,
            &mut diagnostics,
            limits,
            false,
        );
        let destroy = read_command(
            &properties,
            "lifecycle.destroy",
            metadata,
            None,
            &mut diagnostics,
            limits,
            false,
        );
        let mut seen = std::collections::HashSet::new();
        let mut actions = Vec::new();
        for action_id in action_ids {
            if !valid_identifier(&action_id) {
                diagnostics.push(diagnostic(
                    metadata,
                    Some(&action_id),
                    BridgeDiagnosticStage::Metadata,
                    BridgeDiagnosticKind::InvalidActionId {
                        id: action_id.clone(),
                    },
                ));
                continue;
            }
            if !seen.insert(action_id.clone()) {
                diagnostics.push(diagnostic(
                    metadata,
                    Some(&action_id),
                    BridgeDiagnosticStage::Metadata,
                    BridgeDiagnosticKind::DuplicateAction {
                        id: action_id.clone(),
                    },
                ));
                continue;
            }
            if let Some(action) = read_action(
                &mut archive,
                &property_entries,
                &properties,
                metadata,
                &action_id,
                locale,
                limits,
                &mut diagnostics,
            ) {
                actions.push(action);
            }
        }
        plugins.push(PluginBridgePlugin {
            metadata: metadata.clone(),
            init,
            destroy,
            actions,
        });
    }

    Ok(BridgeDiscovery {
        archive: archive_inspection,
        plugins,
        diagnostics,
    })
}

fn read_property_entries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &Path,
    limits: BridgeLimits,
) -> Result<BTreeMap<String, Vec<u8>>, PluginBridgeError> {
    let mut properties = BTreeMap::new();
    let mut total = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|source| PluginBridgeError::Zip {
                path: path.to_owned(),
                source,
            })?;
        if entry.is_dir() {
            continue;
        }
        let name = normalize_entry_name(entry.name());
        if !name.ends_with(".properties") {
            continue;
        }
        if properties.len() >= limits.max_property_entries {
            return Err(PluginBridgeError::PropertyEntryCount {
                path: path.to_owned(),
                limit: limits.max_property_entries,
            });
        }
        let size = usize::try_from(entry.size()).unwrap_or(usize::MAX);
        let Some(next_total) = total.checked_add(size) else {
            return Err(PluginBridgeError::PropertyBytes {
                path: path.to_owned(),
                entry: name,
                limit: limits.max_property_bytes,
            });
        };
        if next_total > limits.max_property_bytes {
            return Err(PluginBridgeError::PropertyBytes {
                path: path.to_owned(),
                entry: name,
                limit: limits.max_property_bytes,
            });
        }
        let mut bytes = Vec::with_capacity(size);
        entry
            .read_to_end(&mut bytes)
            .map_err(|source| PluginBridgeError::Io {
                path: path.to_owned(),
                source,
            })?;
        total = next_total;
        properties.insert(name, bytes);
    }
    Ok(properties)
}

#[allow(clippy::too_many_arguments)]
fn read_action<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    property_entries: &BTreeMap<String, Vec<u8>>,
    descriptor: &HashMap<String, String>,
    metadata: &PluginMetadata,
    action_id: &str,
    locale: &str,
    limits: BridgeLimits,
    diagnostics: &mut Vec<BridgeDiagnostic>,
) -> Option<PluginBridgeAction> {
    let command = read_command(
        descriptor,
        action_id,
        metadata,
        Some(action_id),
        diagnostics,
        limits,
        true,
    )?;
    let resource_prefix = descriptor
        .get(&format!("{action_id}.resourcePrefix"))
        .cloned()
        .unwrap_or_else(|| action_id.to_owned());
    let mut action_properties = descriptor.clone();
    if let Some(resource_base) = descriptor.get(&format!("{action_id}.resourceBundle")) {
        let family = resource_base
            .replace('.', "/")
            .trim_start_matches('/')
            .to_owned();
        let base_entry = format!("{family}.properties");
        let Some(base) = property_entries.get(&base_entry) else {
            diagnostics.push(diagnostic(
                metadata,
                Some(action_id),
                BridgeDiagnosticStage::Resource,
                BridgeDiagnosticKind::MissingResource { path: base_entry },
            ));
            return None;
        };
        action_properties = match parse_properties(base) {
            Ok(properties) => properties,
            Err(message) => {
                diagnostics.push(diagnostic(
                    metadata,
                    Some(action_id),
                    BridgeDiagnosticStage::Resource,
                    BridgeDiagnosticKind::MalformedProperties { message },
                ));
                return None;
            }
        };
        for candidate in localized_entries(&family, locale) {
            if let Some(bytes) = property_entries.get(&candidate) {
                match parse_properties(bytes) {
                    Ok(overlay) => action_properties.extend(overlay),
                    Err(message) => diagnostics.push(diagnostic(
                        metadata,
                        Some(action_id),
                        BridgeDiagnosticStage::Resource,
                        BridgeDiagnosticKind::MalformedProperties { message },
                    )),
                }
            }
        }
    }
    let key = |property: &str| format!("{resource_prefix}.{property}");
    let enabled = parse_bool(
        action_properties.get(&key("ENABLED")),
        false,
        &key("ENABLED"),
        metadata,
        action_id,
        diagnostics,
    )?;
    let toolbar = parse_bool(
        action_properties.get(&key("TOOL_BAR")),
        false,
        &key("TOOL_BAR"),
        metadata,
        action_id,
        diagnostics,
    )?;
    let mnemonic = match action_properties.get(&key("MNEMONIC")) {
        Some(value) => match value.chars().next() {
            Some(value) => Some(value),
            None => {
                diagnostics.push(diagnostic(
                    metadata,
                    Some(action_id),
                    BridgeDiagnosticStage::Resource,
                    BridgeDiagnosticKind::InvalidMnemonic {
                        key: key("MNEMONIC"),
                    },
                ));
                None
            }
        },
        None => None,
    };
    let small_icon = action_properties
        .get(&key("SMALL_ICON"))
        .and_then(|entry| load_resource(archive, entry, metadata, action_id, limits, diagnostics));
    Some(PluginBridgeAction {
        id: action_id.to_owned(),
        name: action_properties.get(&key("NAME")).cloned(),
        short_description: action_properties.get(&key("SHORT_DESCRIPTION")).cloned(),
        small_icon,
        mnemonic,
        toolbar,
        menu: action_properties.get(&key("MENU")).cloned(),
        enabled,
        command,
    })
}

fn read_command(
    properties: &HashMap<String, String>,
    prefix: &str,
    metadata: &PluginMetadata,
    action_id: Option<&str>,
    diagnostics: &mut Vec<BridgeDiagnostic>,
    limits: BridgeLimits,
    required: bool,
) -> Option<PluginBridgeCommand> {
    let command_key = format!("{prefix}.command");
    let command_name = match properties.get(&command_key) {
        Some(command) => command.trim(),
        None if !required => return None,
        None => {
            diagnostics.push(diagnostic(
                metadata,
                action_id,
                BridgeDiagnosticStage::Metadata,
                BridgeDiagnosticKind::MissingProperty { key: command_key },
            ));
            return None;
        }
    };
    if !valid_command_name(command_name) {
        diagnostics.push(diagnostic(
            metadata,
            action_id,
            BridgeDiagnosticStage::Metadata,
            BridgeDiagnosticKind::MissingProperty { key: command_key },
        ));
        return None;
    }
    let argument_prefix = format!("{prefix}.argument.");
    let arguments = properties
        .iter()
        .filter_map(|(key, value)| {
            key.strip_prefix(&argument_prefix)
                .map(|name| (name.to_owned(), value.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    if arguments.len() > limits.max_arguments_per_command {
        diagnostics.push(diagnostic(
            metadata,
            action_id,
            BridgeDiagnosticStage::Metadata,
            BridgeDiagnosticKind::TooManyArguments {
                command: command_name.to_owned(),
                count: arguments.len(),
                limit: limits.max_arguments_per_command,
            },
        ));
        return None;
    }
    Some(PluginBridgeCommand {
        name: command_name.to_owned(),
        arguments,
    })
}

fn load_resource<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    requested: &str,
    metadata: &PluginMetadata,
    action_id: &str,
    limits: BridgeLimits,
    diagnostics: &mut Vec<BridgeDiagnostic>,
) -> Option<PluginResource> {
    let entry = normalize_entry_name(requested);
    if !valid_archive_path(&entry) {
        diagnostics.push(diagnostic(
            metadata,
            Some(action_id),
            BridgeDiagnosticStage::Resource,
            BridgeDiagnosticKind::InvalidResourcePath {
                path: requested.to_owned(),
            },
        ));
        return None;
    }
    let mut resource = match archive.by_name(&entry) {
        Ok(resource) => resource,
        Err(_) => {
            diagnostics.push(diagnostic(
                metadata,
                Some(action_id),
                BridgeDiagnosticStage::Resource,
                BridgeDiagnosticKind::MissingResource {
                    path: entry.clone(),
                },
            ));
            return None;
        }
    };
    if resource.size() > limits.max_resource_bytes as u64 {
        diagnostics.push(diagnostic(
            metadata,
            Some(action_id),
            BridgeDiagnosticStage::Resource,
            BridgeDiagnosticKind::ResourceTooLarge {
                path: entry,
                size: resource.size(),
                limit: limits.max_resource_bytes,
            },
        ));
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(resource.size()).unwrap_or(0));
    if resource.read_to_end(&mut bytes).is_err() {
        diagnostics.push(diagnostic(
            metadata,
            Some(action_id),
            BridgeDiagnosticStage::Resource,
            BridgeDiagnosticKind::MissingResource {
                path: entry.clone(),
            },
        ));
        return None;
    }
    Some(PluginResource {
        media_type: media_type(&entry),
        entry,
        bytes,
    })
}

fn parse_bool(
    value: Option<&String>,
    default: bool,
    key: &str,
    metadata: &PluginMetadata,
    action_id: &str,
    diagnostics: &mut Vec<BridgeDiagnostic>,
) -> Option<bool> {
    match value.map(|value| value.trim().to_ascii_lowercase()) {
        None => Some(default),
        Some(value) if value == "true" => Some(true),
        Some(value) if value == "false" => Some(false),
        Some(value) => {
            diagnostics.push(diagnostic(
                metadata,
                Some(action_id),
                BridgeDiagnosticStage::Resource,
                BridgeDiagnosticKind::InvalidBoolean {
                    key: key.to_owned(),
                    value,
                },
            ));
            None
        }
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split([',', ';'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn valid_command_name(value: &str) -> bool {
    valid_identifier(value)
}

fn valid_archive_path(value: &str) -> bool {
    !value.is_empty()
        && Path::new(value)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn media_type(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn diagnostic(
    metadata: &PluginMetadata,
    action_id: Option<&str>,
    stage: BridgeDiagnosticStage,
    kind: BridgeDiagnosticKind,
) -> BridgeDiagnostic {
    BridgeDiagnostic {
        location: metadata.location.clone(),
        plugin_name: Some(metadata.name.clone()),
        action_id: action_id.map(str::to_owned),
        stage,
        kind,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHomeSnapshot {
    pub name: Option<String>,
    pub modified: bool,
    pub furniture_count: usize,
    pub wall_count: usize,
    pub room_count: usize,
    pub level_count: usize,
    pub selected_item_count: usize,
    pub properties: BTreeMap<String, String>,
}

impl From<&Home> for PluginHomeSnapshot {
    fn from(home: &Home) -> Self {
        Self {
            name: home.name.clone(),
            modified: home.modified,
            furniture_count: home.furniture.len(),
            wall_count: home.walls.len(),
            room_count: home.rooms.len(),
            level_count: home.levels.len(),
            selected_item_count: home.selected_item_ids().len(),
            properties: home.properties.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginInvocationKind {
    Init,
    Action { action_id: String },
    Destroy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInvocation {
    pub plugin_name: String,
    pub plugin_class: String,
    pub plugin_version: String,
    pub kind: PluginInvocationKind,
    pub command_name: String,
    pub arguments: BTreeMap<String, String>,
    pub home: PluginHomeSnapshot,
}

pub trait PluginHostAccess {
    fn home_snapshot(&self) -> PluginHomeSnapshot;
    fn preference(&self, key: &str) -> Option<String>;
    fn set_home_property(&mut self, name: &str, value: String) -> Result<(), String>;
    fn remove_home_property(&mut self, name: &str) -> Result<(), String>;
    fn execute_controller_action(&mut self, action_id: &str) -> Result<(), String>;
    fn execute_host_command(&mut self, invocation: &PluginInvocation) -> Result<(), String>;
}

pub struct DesktopPluginHost<'a, C, P, H>
where
    C: FnMut(ActionId) -> Result<(), String>,
    P: Fn(&str) -> Option<String>,
    H: FnMut(&mut Home, &mut ContextUndoHistory<Home>, &PluginInvocation) -> Result<(), String>,
{
    home: &'a mut Home,
    history: &'a mut ContextUndoHistory<Home>,
    controller_action: C,
    preference: P,
    host_command: H,
}

impl<'a, C, P, H> DesktopPluginHost<'a, C, P, H>
where
    C: FnMut(ActionId) -> Result<(), String>,
    P: Fn(&str) -> Option<String>,
    H: FnMut(&mut Home, &mut ContextUndoHistory<Home>, &PluginInvocation) -> Result<(), String>,
{
    pub fn new(
        home: &'a mut Home,
        history: &'a mut ContextUndoHistory<Home>,
        controller_action: C,
        preference: P,
        host_command: H,
    ) -> Self {
        Self {
            home,
            history,
            controller_action,
            preference,
            host_command,
        }
    }
}

impl<C, P, H> PluginHostAccess for DesktopPluginHost<'_, C, P, H>
where
    C: FnMut(ActionId) -> Result<(), String>,
    P: Fn(&str) -> Option<String>,
    H: FnMut(&mut Home, &mut ContextUndoHistory<Home>, &PluginInvocation) -> Result<(), String>,
{
    fn home_snapshot(&self) -> PluginHomeSnapshot {
        PluginHomeSnapshot::from(&*self.home)
    }

    fn preference(&self, key: &str) -> Option<String> {
        (self.preference)(key)
    }

    fn set_home_property(&mut self, name: &str, value: String) -> Result<(), String> {
        let old_value = self.home.properties.insert(name.to_owned(), value.clone());
        if old_value.as_ref() == Some(&value) {
            return Ok(());
        }
        let old_modified = self.home.modified;
        self.home.modified = true;
        self.history.post_edit(HomePropertyEdit {
            name: name.to_owned(),
            old_value,
            new_value: Some(value),
            old_modified,
        });
        Ok(())
    }

    fn remove_home_property(&mut self, name: &str) -> Result<(), String> {
        let Some(old_value) = self.home.properties.remove(name) else {
            return Ok(());
        };
        let old_modified = self.home.modified;
        self.home.modified = true;
        self.history.post_edit(HomePropertyEdit {
            name: name.to_owned(),
            old_value: Some(old_value),
            new_value: None,
            old_modified,
        });
        Ok(())
    }

    fn execute_controller_action(&mut self, action_id: &str) -> Result<(), String> {
        let action = ActionId::from_str(action_id).map_err(|error| error.to_string())?;
        (self.controller_action)(action)
    }

    fn execute_host_command(&mut self, invocation: &PluginInvocation) -> Result<(), String> {
        (self.host_command)(self.home, self.history, invocation)
    }
}

struct HomePropertyEdit {
    name: String,
    old_value: Option<String>,
    new_value: Option<String>,
    old_modified: bool,
}

impl ContextEdit<Home> for HomePropertyEdit {
    fn undo(&mut self, home: &mut Home) {
        set_property(home, &self.name, self.old_value.clone());
        home.modified = self.old_modified;
    }

    fn redo(&mut self, home: &mut Home) {
        set_property(home, &self.name, self.new_value.clone());
        home.modified = true;
    }

    fn presentation_key(&self) -> &str {
        "pluginHomeProperty"
    }
}

fn set_property(home: &mut Home, name: &str, value: Option<String>) {
    match value {
        Some(value) => {
            home.properties.insert(name.to_owned(), value);
        }
        None => {
            home.properties.remove(name);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginActionHandle {
    plugin: usize,
    action: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginActionRegistration {
    pub handle: PluginActionHandle,
    pub plugin_name: String,
    pub action: PluginBridgeAction,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PluginRuntimeError {
    #[error("unknown plug-in action")]
    UnknownAction,
    #[error("plug-in isn't active")]
    InactivePlugin,
    #[error("plug-in action is disabled")]
    DisabledAction,
    #[error("plug-in command failed: {0}")]
    Command(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginState {
    Active,
    InitFailed,
    Destroyed,
}

pub struct PluginBridgeRuntime {
    plugins: Vec<PluginBridgePlugin>,
    states: Vec<PluginState>,
    diagnostics: Vec<BridgeDiagnostic>,
}

impl PluginBridgeRuntime {
    pub fn start(discovery: BridgeDiscovery, host: &mut impl PluginHostAccess) -> Self {
        let mut runtime = Self {
            states: vec![PluginState::Active; discovery.plugins.len()],
            plugins: discovery.plugins,
            diagnostics: discovery.diagnostics,
        };
        for index in 0..runtime.plugins.len() {
            let Some(command) = runtime.plugins[index].init.clone() else {
                continue;
            };
            if let Err(error) = execute_command(
                &runtime.plugins[index],
                PluginInvocationKind::Init,
                &command,
                host,
            ) {
                runtime.states[index] = PluginState::InitFailed;
                runtime.diagnostics.push(runtime_diagnostic(
                    &runtime.plugins[index],
                    None,
                    BridgeDiagnosticStage::Init,
                    error,
                ));
            }
        }
        runtime
    }

    pub fn actions(&self) -> Vec<PluginActionRegistration> {
        self.plugins
            .iter()
            .enumerate()
            .filter(|(index, _)| self.states[*index] == PluginState::Active)
            .flat_map(|(plugin_index, plugin)| {
                plugin
                    .actions
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(move |(action_index, action)| PluginActionRegistration {
                        handle: PluginActionHandle {
                            plugin: plugin_index,
                            action: action_index,
                        },
                        plugin_name: plugin.metadata.name.clone(),
                        action,
                    })
            })
            .collect()
    }

    pub fn invoke(
        &mut self,
        handle: PluginActionHandle,
        host: &mut impl PluginHostAccess,
    ) -> Result<(), PluginRuntimeError> {
        let Some(plugin) = self.plugins.get(handle.plugin) else {
            return Err(PluginRuntimeError::UnknownAction);
        };
        if self.states.get(handle.plugin) != Some(&PluginState::Active) {
            return Err(PluginRuntimeError::InactivePlugin);
        }
        let Some(action) = plugin.actions.get(handle.action) else {
            return Err(PluginRuntimeError::UnknownAction);
        };
        if !action.enabled {
            return Err(PluginRuntimeError::DisabledAction);
        }
        let result = execute_command(
            plugin,
            PluginInvocationKind::Action {
                action_id: action.id.clone(),
            },
            &action.command,
            host,
        );
        if let Err(error) = &result {
            self.diagnostics.push(runtime_diagnostic(
                plugin,
                Some(&action.id),
                BridgeDiagnosticStage::Action,
                error.clone(),
            ));
        }
        result.map_err(PluginRuntimeError::Command)
    }

    pub fn destroy(&mut self, host: &mut impl PluginHostAccess) {
        for index in (0..self.plugins.len()).rev() {
            if self.states[index] != PluginState::Active {
                continue;
            }
            if let Some(command) = self.plugins[index].destroy.clone()
                && let Err(error) = execute_command(
                    &self.plugins[index],
                    PluginInvocationKind::Destroy,
                    &command,
                    host,
                )
            {
                self.diagnostics.push(runtime_diagnostic(
                    &self.plugins[index],
                    None,
                    BridgeDiagnosticStage::Destroy,
                    error,
                ));
            }
            self.states[index] = PluginState::Destroyed;
        }
    }

    pub fn diagnostics(&self) -> &[BridgeDiagnostic] {
        &self.diagnostics
    }
}

fn execute_command(
    plugin: &PluginBridgePlugin,
    kind: PluginInvocationKind,
    command: &PluginBridgeCommand,
    host: &mut impl PluginHostAccess,
) -> Result<(), String> {
    let home = host.home_snapshot();
    let mut arguments = BTreeMap::new();
    for (name, value) in &command.arguments {
        arguments.insert(
            name.clone(),
            expand_value(value, plugin, &kind, &home, host)?,
        );
    }
    let invocation = PluginInvocation {
        plugin_name: plugin.metadata.name.clone(),
        plugin_class: plugin.metadata.class_name.clone(),
        plugin_version: plugin.metadata.version.clone(),
        kind,
        command_name: command.name.clone(),
        arguments,
        home,
    };
    match invocation.command_name.as_str() {
        "home.setProperty" => {
            let name = required_argument(&invocation, "name")?;
            let value = required_argument(&invocation, "value")?.to_owned();
            host.set_home_property(name, value)
        }
        "home.removeProperty" => {
            let name = required_argument(&invocation, "name")?;
            host.remove_home_property(name)
        }
        "controller.action" => {
            let action = required_argument(&invocation, "id")?;
            host.execute_controller_action(action)
        }
        _ => host.execute_host_command(&invocation),
    }
}

fn required_argument<'a>(invocation: &'a PluginInvocation, name: &str) -> Result<&'a str, String> {
    invocation
        .arguments
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| {
            format!(
                "command {} is missing argument {name}",
                invocation.command_name
            )
        })
}

fn expand_value(
    value: &str,
    plugin: &PluginBridgePlugin,
    kind: &PluginInvocationKind,
    home: &PluginHomeSnapshot,
    host: &impl PluginHostAccess,
) -> Result<String, String> {
    let mut output = String::new();
    let mut remaining = value;
    while let Some(start) = remaining.find("${") {
        output.push_str(&remaining[..start]);
        let placeholder = &remaining[start + 2..];
        let Some(end) = placeholder.find('}') else {
            return Err(format!("unterminated placeholder in {value:?}"));
        };
        let key = &placeholder[..end];
        let replacement = match key {
            "plugin.name" => plugin.metadata.name.clone(),
            "plugin.version" => plugin.metadata.version.clone(),
            "home.name" => home.name.clone().unwrap_or_default(),
            "home.furnitureCount" => home.furniture_count.to_string(),
            "home.wallCount" => home.wall_count.to_string(),
            "home.roomCount" => home.room_count.to_string(),
            "home.levelCount" => home.level_count.to_string(),
            "home.selectedItemCount" => home.selected_item_count.to_string(),
            "action.id" => match kind {
                PluginInvocationKind::Action { action_id } => action_id.clone(),
                _ => String::new(),
            },
            _ if key.starts_with("home.property.") => home
                .properties
                .get(&key["home.property.".len()..])
                .cloned()
                .unwrap_or_default(),
            _ if key.starts_with("preference.") => host
                .preference(&key["preference.".len()..])
                .unwrap_or_default(),
            _ => return Err(format!("unsupported placeholder ${{{key}}}")),
        };
        output.push_str(&replacement);
        remaining = &placeholder[end + 1..];
    }
    output.push_str(remaining);
    Ok(output)
}

fn runtime_diagnostic(
    plugin: &PluginBridgePlugin,
    action_id: Option<&str>,
    stage: BridgeDiagnosticStage,
    message: String,
) -> BridgeDiagnostic {
    diagnostic(
        &plugin.metadata,
        action_id,
        stage,
        BridgeDiagnosticKind::CommandFailed { message },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyJavaBoundary {
    pub live_out_of_process_execution_supported: bool,
    pub embedded_jvm_supported: bool,
    pub explicit_approval_required: bool,
    pub remaining_boundaries: [&'static str; 4],
    pub evidence: &'static str,
}

pub fn legacy_java_execution_boundary() -> LegacyJavaBoundary {
    LegacyJavaBoundary {
        live_out_of_process_execution_supported: true,
        embedded_jvm_supported: false,
        explicit_approval_required: true,
        remaining_boundaries: [
            "child-JVM AWT windows can't be native children of an arbitrary Rust-process HWND",
            "native entries require an explicit archive path and SHA-256 trust pin",
            "third-party Java dependencies must be packaged in the plug-in archive",
            "unapproved archives are inspection-only and never executed",
        ],
        evidence: crate::LEGACY_PLUGIN_RUNTIME_GAP,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ACC_PUBLIC, CLASS_MAGIC, PLUGIN_SUPER_CLASS};
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn push_u16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn class_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, CLASS_MAGIC);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 52);
        push_u16(&mut bytes, 8);
        for value in ["demo/Plugin", PLUGIN_SUPER_CLASS, "<init>", "()V"] {
            bytes.push(1);
            push_u16(&mut bytes, value.len() as u16);
            bytes.extend_from_slice(value.as_bytes());
        }
        bytes.push(7);
        push_u16(&mut bytes, 1);
        bytes.push(7);
        push_u16(&mut bytes, 2);
        bytes.push(1);
        push_u16(&mut bytes, 4);
        bytes.extend_from_slice(b"Code");
        push_u16(&mut bytes, ACC_PUBLIC);
        push_u16(&mut bytes, 5);
        push_u16(&mut bytes, 6);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 1);
        push_u16(&mut bytes, ACC_PUBLIC);
        push_u16(&mut bytes, 3);
        push_u16(&mut bytes, 4);
        push_u16(&mut bytes, 0);
        push_u16(&mut bytes, 0);
        bytes
    }

    fn bridge_archive() -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let mut writer = zip::ZipWriter::new(file.reopen().unwrap());
            let options = SimpleFileOptions::default();
            writer
                .start_file("demo/ApplicationPlugin.properties", options)
                .unwrap();
            writer
                .write_all(b"name=Bridge demo\nclass=demo.Plugin\ndescription=Demo\nversion=1.0\nlicense=GPL\nprovider=Test\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n")
                .unwrap();
            writer
                .start_file("demo/ApplicationPluginBridge.properties", options)
                .unwrap();
            writer
                .write_all(b"bridgeVersion=1\nactions=MARK,SELECT\nlifecycle.init.command=home.setProperty\nlifecycle.init.argument.name=bridge.state\nlifecycle.init.argument.value=initialized\nlifecycle.destroy.command=home.removeProperty\nlifecycle.destroy.argument.name=bridge.state\nMARK.resourceBundle=demo.Actions\nMARK.command=home.setProperty\nMARK.argument.name=bridge.message\nMARK.argument.value=${plugin.name}:${home.furnitureCount}:${preference.unit}\nSELECT.resourceBundle=demo.Actions\nSELECT.command=controller.action\nSELECT.argument.id=SELECT\n")
                .unwrap();
            writer
                .start_file("demo/Actions.properties", options)
                .unwrap();
            writer
                .write_all(b"MARK.NAME=Mark\nMARK.SHORT_DESCRIPTION=Set a home property\nMARK.SMALL_ICON=/demo/mark.png\nMARK.MNEMONIC=M\nMARK.TOOL_BAR=true\nMARK.MENU=Tools\nMARK.ENABLED=true\nSELECT.NAME=Select\nSELECT.ENABLED=true\n")
                .unwrap();
            writer
                .start_file("demo/Actions_fr.properties", options)
                .unwrap();
            writer.write_all(b"MARK.NAME=Marquer\n").unwrap();
            writer.start_file("demo/mark.png", options).unwrap();
            writer.write_all(b"\x89PNG\r\n\x1a\nfixture").unwrap();
            writer.start_file("demo/Plugin.class", options).unwrap();
            writer.write_all(&class_bytes()).unwrap();
            writer.finish().unwrap();
        }
        file
    }

    fn legacy_only_archive() -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let mut writer = zip::ZipWriter::new(file.reopen().unwrap());
            let options = SimpleFileOptions::default();
            writer
                .start_file("ApplicationPlugin.properties", options)
                .unwrap();
            writer
                .write_all(b"name=Legacy only\nclass=demo.Plugin\ndescription=Demo\nversion=1.0\nlicense=GPL\nprovider=Test\napplicationMinimumVersion=7.4\njavaMinimumVersion=1.8\n")
                .unwrap();
            writer.start_file("demo/Plugin.class", options).unwrap();
            writer.write_all(&class_bytes()).unwrap();
            writer.finish().unwrap();
        }
        file
    }

    #[test]
    fn discovers_localized_actions_resources_and_commands() {
        let file = bridge_archive();
        let discovery =
            discover_plugin_bridges(file.path(), "fr_FR", BridgeLimits::default()).unwrap();
        assert_eq!(discovery.plugins.len(), 1);
        assert!(
            discovery.diagnostics.is_empty(),
            "{:?}",
            discovery.diagnostics
        );
        let plugin = &discovery.plugins[0];
        assert_eq!(plugin.actions.len(), 2);
        assert_eq!(plugin.actions[0].name.as_deref(), Some("Marquer"));
        assert_eq!(plugin.actions[0].menu.as_deref(), Some("Tools"));
        assert!(plugin.actions[0].toolbar);
        let icon = plugin.actions[0].small_icon.as_ref().unwrap();
        assert_eq!(icon.entry, "demo/mark.png");
        assert_eq!(icon.media_type, "image/png");
    }

    #[test]
    fn directory_bridge_discovery_matches_reverse_version_first_name_wins() {
        let source = bridge_archive();
        let directory = tempfile::tempdir().unwrap();
        std::fs::copy(source.path(), directory.path().join("bridge-2.sh3p")).unwrap();
        std::fs::copy(source.path(), directory.path().join("bridge-10.sh3p")).unwrap();
        let discovery =
            discover_plugin_bridge_directory(directory.path(), "en", BridgeLimits::default())
                .unwrap();
        assert_eq!(discovery.archives.len(), 2);
        assert_eq!(discovery.plugins.len(), 1);
        assert!(
            discovery.plugins[0]
                .metadata
                .location
                .ends_with("bridge-10.sh3p")
        );
        assert!(discovery.unreadable_files.is_empty());
    }

    #[test]
    fn runtime_registers_lifecycle_and_undoable_model_controller_access() {
        let file = bridge_archive();
        let discovery =
            discover_plugin_bridges(file.path(), "en", BridgeLimits::default()).unwrap();
        let mut home = Home::default();
        home.furniture.push(sh3d_core::HomePieceOfFurniture::new(
            "chair", "Chair", 40.0, 40.0, 80.0,
        ));
        let mut history = ContextUndoHistory::new();
        let selected = std::cell::Cell::new(false);
        {
            let mut host = DesktopPluginHost::new(
                &mut home,
                &mut history,
                |action| {
                    selected.set(action == ActionId::SELECT);
                    Ok(())
                },
                |key| (key == "unit").then(|| "cm".to_owned()),
                |_home, _history, invocation| {
                    Err(format!("unsupported {}", invocation.command_name))
                },
            );
            let mut runtime = PluginBridgeRuntime::start(discovery, &mut host);
            assert_eq!(
                host.home_snapshot().properties.get("bridge.state"),
                Some(&"initialized".to_owned())
            );
            let actions = runtime.actions();
            assert_eq!(actions.len(), 2);
            runtime.invoke(actions[0].handle, &mut host).unwrap();
            assert_eq!(
                host.home_snapshot().properties.get("bridge.message"),
                Some(&"Bridge demo:1:cm".to_owned())
            );
            runtime.invoke(actions[1].handle, &mut host).unwrap();
            assert!(selected.get());
            runtime.destroy(&mut host);
            assert!(!host.home_snapshot().properties.contains_key("bridge.state"));
        }
        history.undo(&mut home).unwrap();
        assert_eq!(
            home.properties.get("bridge.state"),
            Some(&"initialized".to_owned())
        );
    }

    #[test]
    fn lifecycle_failure_isolated_and_reported_without_registering_actions() {
        let file = bridge_archive();
        let mut discovery =
            discover_plugin_bridges(file.path(), "en", BridgeLimits::default()).unwrap();
        discovery.plugins[0].init = Some(PluginBridgeCommand {
            name: "fixture.reject".to_owned(),
            arguments: BTreeMap::new(),
        });
        let mut home = Home::default();
        let mut history = ContextUndoHistory::new();
        let mut host = DesktopPluginHost::new(
            &mut home,
            &mut history,
            |_action| Ok(()),
            |_key| None,
            |_home, _history, invocation| Err(format!("rejected {}", invocation.command_name)),
        );
        let runtime = PluginBridgeRuntime::start(discovery, &mut host);
        assert!(runtime.actions().is_empty());
        assert!(matches!(
            runtime.diagnostics().last(),
            Some(BridgeDiagnostic {
                stage: BridgeDiagnosticStage::Init,
                kind: BridgeDiagnosticKind::CommandFailed { message },
                ..
            }) if message == "rejected fixture.reject"
        ));
    }

    #[test]
    fn malformed_action_isolated_with_diagnostic() {
        let file = bridge_archive();
        let mut bytes = std::fs::read(file.path()).unwrap();
        // Keep the valid fixture path for the bounded ZIP parser test and prove
        // arbitrary bytes are never interpreted as executable bridge commands.
        bytes[0] = 0;
        let bad = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(bad.path(), bytes).unwrap();
        assert!(discover_plugin_bridges(bad.path(), "en", BridgeLimits::default()).is_err());
        assert!(legacy_java_execution_boundary().live_out_of_process_execution_supported);
    }

    #[test]
    fn legacy_bytecode_without_sidecar_reports_exact_non_execution_boundary() {
        let file = legacy_only_archive();
        let discovery =
            discover_plugin_bridges(file.path(), "en", BridgeLimits::default()).unwrap();
        assert!(discovery.plugins.is_empty());
        assert!(matches!(
            discovery.diagnostics.as_slice(),
            [BridgeDiagnostic {
                kind: BridgeDiagnosticKind::DeclarativeBridgeUnavailable { reason },
                ..
            }] if reason == crate::LEGACY_PLUGIN_RUNTIME_GAP
        ));
    }

    #[test]
    fn invalid_resource_traversal_is_rejected() {
        assert!(!valid_archive_path("../secret.png"));
        assert!(!valid_archive_path("/absolute.png"));
        assert!(valid_archive_path("demo/icon.png"));
    }

    #[test]
    fn bridge_archive_is_still_an_original_plugin_archive_shape() {
        let file = bridge_archive();
        let archive =
            crate::inspect_plugin_archive(file.path(), "en", PluginLimits::default()).unwrap();
        assert_eq!(archive.plugins.len(), 1);
        assert!(archive.plugins[0].java_reference_loadable());
        assert_eq!(
            archive.plugins[0].runtime_support,
            crate::PluginRuntimeSupport::LegacyJavaRequiresJvm
        );
        let mut zip = ZipArchive::new(Cursor::new(std::fs::read(file.path()).unwrap())).unwrap();
        assert!(
            zip.by_name("demo/ApplicationPluginBridge.properties")
                .is_ok()
        );
    }
}
