//! Sweet Home 3D archive reading and Java/XML-compatible writing.

mod archive;
mod asset_licence;
mod current_java;
mod export;
mod java_serialization;
mod legacy;
mod recovery;
mod xml;

/// Java-stream-only carriers. XML loading migrates them to typed model fields.
pub(crate) const TERRAIN_JAVA_PROPERTY: &str = "sh3d.terrain.json";
pub(crate) const DRAWING_SET_JAVA_PROPERTY: &str = "sh3d.drawingSet.json";
/// Internal XML recovery slots. The exporter writes their values back as typed
/// element payloads rather than leaking these implementation keys as properties.
pub(crate) const TERRAIN_UNREADABLE_PROPERTY: &str = "sh3d.terrain.unreadable";
pub(crate) const DRAWING_SET_UNREADABLE_PROPERTY: &str = "sh3d.drawingSet.unreadable";

const UNREADABLE_ELEMENT_FORMAT: &str = "sh3d-unreadable-element-v1";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct UnreadableElementEnvelope {
    format: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
}

pub(crate) fn encode_unreadable_element(attributes: &[(String, String)], text: &str) -> String {
    serde_json::to_string(&UnreadableElementEnvelope {
        format: UNREADABLE_ELEMENT_FORMAT.to_owned(),
        attributes: attributes.to_vec(),
        text: text.to_owned(),
    })
    .expect("the unreadable-element envelope must serialize")
}

pub(crate) fn decode_unreadable_element(value: &str) -> Option<UnreadableElementEnvelope> {
    let envelope = serde_json::from_str::<UnreadableElementEnvelope>(value).ok()?;
    if envelope.format != UNREADABLE_ELEMENT_FORMAT {
        return None;
    }
    let mut names = std::collections::BTreeSet::new();
    if envelope
        .attributes
        .iter()
        .any(|(name, _)| !valid_xml_attribute_name(name) || !names.insert(name))
    {
        return None;
    }
    Some(envelope)
}

fn valid_xml_attribute_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|ch| ch == '_' || ch == ':' || ch.is_alphabetic())
        && chars.all(|ch| ch == '_' || ch == ':' || ch == '-' || ch == '.' || ch.is_alphanumeric())
}

pub use archive::{
    Sh3dCompression, Sh3dContentMode, Sh3dWriteOptions, asset_manifest_sources_from_archive,
    content_sources_from_archive, replace_content_locator, restore_saved_content_locators,
    save_sh3d, save_sh3d_xml_only, write_sh3d, write_sh3d_xml_only,
};
pub use asset_licence::{
    ASSET_LICENCE_MANIFEST_ENTRY, AssetLicenceIdentity, AssetLicenceManifest,
    AssetLicenceManifestEntry, AssetProvenance, read_asset_licence_manifest,
    save_sh3d_with_asset_licence_manifest, write_sh3d_with_asset_licence_manifest,
};
pub use current_java::{
    write_camera_java_object, write_home_environment_java_object, write_home_print_java_object,
    write_level_java_object,
};
pub use export::write_home_xml;
pub use recovery::{
    ArchiveIssue, ArchiveIssueKind, CatalogContentReplacement, DamagedHomeError, HomeReadLimits,
    HomeReadOptions, HomeRecovery, InvalidContent, InvalidContentReason, ReplacedContent,
    UnrecoverableHomeError,
};
pub use sh3d_content::Sha1Digest;

pub use xml::{
    CompatibilityIssue, CompatibilityReport, HomeReadResult, HomeSource, read_home,
    read_home_with_options, read_home_xml,
};

/// Rewrites a bounded Java Object Serialization stream while preserving its
/// decoded identity graph. The output is Java-readable but intentionally isn't
/// promised to match the input bytes because descriptor signature strings may
/// receive fresh wire handles.
pub fn reencode_java_object_stream(input: &[u8]) -> Result<Vec<u8>, Sh3dError> {
    let limits = java_serialization::JavaStreamLimits::default();
    let graph = java_serialization::decode_java_stream(input, limits)?;
    java_serialization::encode_java_stream(&graph, limits)
}

use std::io::{Read, Seek};
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub uncompressed_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveManifest {
    pub entries: Vec<ArchiveEntry>,
    pub has_home_entry: bool,
}

#[derive(Debug, Error)]
pub enum Sh3dError {
    #[error("invalid SH3D ZIP container: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("failed reading SH3D container: {0}")]
    Io(#[from] std::io::Error),
    #[error("malformed Home.xml: {0}")]
    Xml(String),
    #[error("expected <home> as the XML root, found <{0}>")]
    InvalidRoot(String),
    #[error("Home.xml doesn't contain a root element")]
    MissingRoot,
    #[error("missing required attribute {attribute} on <{element}>")]
    MissingAttribute { element: String, attribute: String },
    #[error("invalid value {value:?} for attribute {attribute} on <{element}>")]
    InvalidAttribute {
        element: String,
        attribute: String,
        value: String,
    },
    #[error("SH3D archive contains neither Home.xml nor a legacy Home entry")]
    MissingHomeEntry,
    #[error("SH3D input exceeds the configured {limit} byte limit")]
    InputTooLarge { limit: usize },
    #[error(transparent)]
    DamagedHome(#[from] DamagedHomeError),
    #[error(transparent)]
    UnrecoverableHome(#[from] UnrecoverableHomeError),
    #[error("SH3D recorder operation was interrupted")]
    Interrupted,
    #[error("invalid or unsupported Java object serialization: {0}")]
    JavaSerialization(String),
    #[error("compression level {0} is outside the supported 0..=9 range")]
    InvalidCompressionLevel(u8),
    #[error("no content source was supplied for referenced locator {0:?}")]
    MissingContentSource(String),
    #[error("failed to read content for the SH3D archive: {0}")]
    Content(#[from] sh3d_content::ContentError),
    #[error("invalid asset licence manifest: {0}")]
    AssetLicenceManifest(String),
    #[error("not enough disk space to save {path}; {missing_bytes} additional bytes required")]
    NotEnoughSpace {
        path: std::path::PathBuf,
        missing_bytes: u64,
    },
    #[error("temporary or saved SH3D file has an invalid prefix: {0}")]
    InvalidSavedPrefix(std::path::PathBuf),
}

impl Sh3dError {
    pub(crate) fn normalize_interrupted(self) -> Self {
        match self {
            Self::Io(error) if error.kind() == std::io::ErrorKind::Interrupted => Self::Interrupted,
            Self::Zip(zip::result::ZipError::Io(error))
                if error.kind() == std::io::ErrorKind::Interrupted =>
            {
                Self::Interrupted
            }
            error => error,
        }
    }
}

pub fn inspect_archive<R: Read + Seek>(reader: R) -> Result<ArchiveManifest, Sh3dError> {
    let mut archive = ZipArchive::new(reader)?;
    let mut entries = Vec::with_capacity(archive.len());
    let mut has_home_entry = false;
    for index in 0..archive.len() {
        let file = archive.by_index(index)?;
        has_home_entry |= file.name() == "Home" || file.name() == "Home.xml";
        entries.push(ArchiveEntry {
            name: file.name().to_owned(),
            uncompressed_size: file.size(),
        });
    }
    Ok(ArchiveManifest {
        entries,
        has_home_entry,
    })
}
